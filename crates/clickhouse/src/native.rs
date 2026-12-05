use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;

use clickhouse_c::{
    Allocator, AsyncClient, BlockBuilder, BoxedAsyncClient, ClientOpts, ColumnBuilder, Compression,
    ErrorKind, Event, PreparedBlock, QueryOpts, QuerySetting, TypeAst,
};

use crate::WriteError;
use crate::route::column::{NativeBlock, NativeColumn, NativeData};

const CLIENT_NAME: &str = "xatu";

/// Where and how to open native protocol connections.
#[derive(Clone)]
pub(crate) struct Connector {
    pub(crate) address: String,
    pub(crate) host: String,
    pub(crate) tls: Option<Arc<rustls::ClientConfig>>,
    pub(crate) database: String,
    pub(crate) user: String,
    pub(crate) password: String,
    pub(crate) dial_timeout: Duration,
    pub(crate) read_timeout: Duration,
}

pub(crate) struct Conn {
    client: BoxedAsyncClient,
    address: String,
    read_timeout: Duration,
}

fn client_error(e: &clickhouse_c::Error) -> WriteError {
    match e.kind {
        ErrorKind::Io | ErrorKind::Eof => WriteError::Transport(e.to_string()),
        _ => WriteError::Other(e.to_string()),
    }
}

fn exception(e: &clickhouse_c::Exception) -> WriteError {
    WriteError::ClickHouse {
        code: Some(e.code()),
        message: format!(
            "Code: {}. {}",
            e.code(),
            String::from_utf8_lossy(e.display_text())
        ),
    }
}

impl Connector {
    pub(crate) async fn connect(&self) -> Result<Conn, WriteError> {
        let opts = ClientOpts::new()
            .client_name(CLIENT_NAME)
            .database(&self.database)
            .user(&self.user)
            .password(&self.password);
        let connect = async {
            let client = match &self.tls {
                None => AsyncClient::connect(self.address.as_str(), &opts, Allocator::stdlib(), None)
                    .await
                    .map(AsyncClient::boxed),
                Some(config) => AsyncClient::connect_tls(
                    self.address.as_str(),
                    &self.host,
                    &opts,
                    Allocator::stdlib(),
                    None,
                    config.clone(),
                )
                .await
                .map(AsyncClient::boxed),
            };
            client.map_err(|e| match e.kind {
                ErrorKind::Io | ErrorKind::Eof => {
                    WriteError::Transport(format!("dial tcp {}: {e}", self.address))
                }
                ErrorKind::Server => WriteError::ClickHouse {
                    code: Some(e.server_code),
                    message: format!("Code: {}. {}", e.server_code, e.message),
                },
                _ => WriteError::Other(format!("handshake with {}: {e}", self.address)),
            })
        };
        let client = tokio::time::timeout(self.dial_timeout, connect)
            .await
            .map_err(|_| WriteError::Transport(format!("dial tcp {}: i/o timeout", self.address)))??;
        Ok(Conn {
            client,
            address: self.address.clone(),
            read_timeout: self.read_timeout,
        })
    }
}

impl Conn {
    async fn recv(&mut self) -> Result<Event, WriteError> {
        tokio::time::timeout(self.read_timeout, self.client.recv_event())
            .await
            .map_err(|_| WriteError::Transport(format!("read tcp {}: i/o timeout", self.address)))?
            .map_err(|e| client_error(&e))
    }

    async fn send_query(
        &mut self,
        sql: &str,
        query_id: Option<&str>,
        settings: &[(String, String)],
    ) -> Result<(), WriteError> {
        let settings: Vec<QuerySetting<'_>> = settings.iter().map(|(k, v)| QuerySetting::new(k, v)).collect();
        let mut opts = QueryOpts::new().settings(&settings);
        if let Some(id) = query_id {
            opts = opts.query_id(id);
        }
        self.client
            .send_query(sql, &opts)
            .await
            .map_err(|e| client_error(&e))
    }

    /// Runs `sql` and returns the blocks of its result.
    pub(crate) async fn query(&mut self, sql: &str) -> Result<Vec<clickhouse_c::Block>, WriteError> {
        self.send_query(sql, None, &[]).await?;
        let mut blocks = Vec::new();
        loop {
            match self.recv().await? {
                Event::Data(block) => blocks.push(block),
                Event::Exception(e) => return Err(exception(&e)),
                Event::EndOfStream => return Ok(blocks),
                _ => {}
            }
        }
    }

    /// Whether the connection can run another query: the server has neither
    /// sent anything since the last query ended nor closed the connection.
    pub(crate) fn is_idle(&mut self) -> bool {
        self.client.recv_event().now_or_never().is_none()
    }

    /// Runs `sql`, an `INSERT` of `columns` without inline data, sending `block`
    /// as its data. It succeeds only when the server answers with the structure
    /// of exactly these columns and then ends the query.
    pub(crate) async fn insert(
        &mut self,
        sql: &str,
        query_id: &str,
        settings: &[(String, String)],
        columns: &[&str],
        block: &PreparedBlock,
    ) -> Result<(), WriteError> {
        self.send_query(sql, Some(query_id), settings).await?;
        loop {
            match self.recv().await? {
                Event::Data(header) if has_columns(&header, columns) => break,
                Event::Exception(e) => return Err(exception(&e)),
                Event::EndOfStream => {
                    return Err(WriteError::Other(
                        "insert ended before the server asked for data".into(),
                    ));
                }
                Event::Data(_) | Event::Totals(_) | Event::Extremes(_) => {
                    return Err(self.out_of_sync("asked for data of other columns"));
                }
                _ => {}
            }
        }
        self.client
            .send_prepared(block)
            .await
            .map_err(|e| client_error(&e))?;
        self.client.send_data_end().await.map_err(|e| client_error(&e))?;
        loop {
            match self.recv().await? {
                Event::Exception(e) => return Err(exception(&e)),
                Event::EndOfStream => return Ok(()),
                Event::Data(_) | Event::Totals(_) | Event::Extremes(_) => {
                    return Err(self.out_of_sync("sent result rows"));
                }
                _ => {}
            }
        }
    }

    fn out_of_sync(&self, what: &str) -> WriteError {
        WriteError::Transport(format!(
            "connection to {} is out of sync: the server {what} in answer to an insert",
            self.address
        ))
    }
}

fn has_columns(block: &clickhouse_c::Block, columns: &[&str]) -> bool {
    block.n_columns() == columns.len()
        && columns
            .iter()
            .enumerate()
            .all(|(i, c)| block.column_name(i) == Some(c.as_bytes()))
}

/// Serializes `block` once as an uncompressed Data packet body; retries resend
/// the same bytes.
pub(crate) fn prepare(block: &NativeBlock) -> Result<PreparedBlock, WriteError> {
    let types = block
        .columns
        .iter()
        .map(|c| TypeAst::parse(&c.data_type, Allocator::stdlib()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| build_error(&e))?;
    append(&block.columns, &types, BlockBuilder::new())
}

fn build_error(e: &clickhouse_c::Error) -> WriteError {
    WriteError::Other(format!("building native block: {e}"))
}

type Next<'n> = dyn FnMut(ColumnBuilder<'_>) -> Result<PreparedBlock, WriteError> + 'n;

fn moved<T>(slot: &mut Option<T>) -> Result<T, WriteError> {
    slot.take()
        .ok_or_else(|| WriteError::Other("building native block: column builder continued twice".into()))
}

// clickhouse-c's builders borrow their data and child builders until the block is serialized, so each column is
// built in a nested call that serializes the whole block before it returns.
fn append(
    columns: &[NativeColumn],
    types: &[TypeAst],
    block: BlockBuilder<'_>,
) -> Result<PreparedBlock, WriteError> {
    let (Some((column, columns)), Some((ty, types))) = (columns.split_first(), types.split_first()) else {
        return block
            .prepare(Compression::None, None, Allocator::stdlib())
            .map_err(|e| build_error(&e));
    };
    let mut block = Some(block);
    with_column(&column.data, &mut |builder| {
        let mut block = moved(&mut block)?;
        block
            .append(&column.name, ty.view(), &builder)
            .map_err(|e| build_error(&e))?;
        append(columns, types, block)
    })
}

fn with_column(data: &NativeData, next: &mut Next<'_>) -> Result<PreparedBlock, WriteError> {
    match data {
        NativeData::Fixed { width, rows, data } => {
            next(ColumnBuilder::fixed(data, *width, *rows).map_err(|e| build_error(&e))?)
        }
        NativeData::Strings { ends, data } => {
            next(ColumnBuilder::string(ends, data, ends.len()).map_err(|e| build_error(&e))?)
        }
        NativeData::Nullable { nulls, inner } => with_column(inner, &mut |inner| {
            next(inner.nullable(nulls).map_err(|e| build_error(&e))?)
        }),
        NativeData::Array { ends, inner } => with_column(inner, &mut |inner| {
            next(inner.array(ends, ends.len()).map_err(|e| build_error(&e))?)
        }),
        NativeData::Tuple(children) => with_tuple(children, Vec::new(), next),
    }
}

fn with_tuple(
    children: &[NativeData],
    built: Vec<ColumnBuilder<'_>>,
    next: &mut Next<'_>,
) -> Result<PreparedBlock, WriteError> {
    let Some((child, children)) = children.split_first() else {
        return next(ColumnBuilder::tuple(&built).map_err(|e| build_error(&e))?);
    };
    let mut built = Some(built);
    with_column(child, &mut |child| {
        let mut built = moved(&mut built)?;
        built.push(child);
        with_tuple(children, built, next)
    })
}

/// A value read from a column of a native protocol result.
pub trait Value: Sized {
    fn column(column: &clickhouse_c::Column<'_>) -> Option<Vec<Self>>;
}

impl Value for String {
    fn column(column: &clickhouse_c::Column<'_>) -> Option<Vec<Self>> {
        let (ends, data) = column.string()?;
        let mut start = 0usize;
        ends.iter()
            .map(|end| {
                let end = usize::try_from(*end).ok()?;
                let s = String::from_utf8_lossy(data.get(start..end)?).into_owned();
                start = end;
                Some(s)
            })
            .collect()
    }
}

fn fixed_column<T, const N: usize>(
    column: clickhouse_c::Column<'_>,
    from_le_bytes: fn([u8; N]) -> T,
) -> Option<Vec<T>> {
    let (width, data) = column.fixed()?;
    if width != N {
        return None;
    }
    data.chunks_exact(width)
        .map(|b| b.try_into().ok().map(from_le_bytes))
        .collect()
}

impl Value for u8 {
    fn column(column: &clickhouse_c::Column<'_>) -> Option<Vec<Self>> {
        fixed_column(*column, Self::from_le_bytes)
    }
}

impl Value for u16 {
    fn column(column: &clickhouse_c::Column<'_>) -> Option<Vec<Self>> {
        fixed_column(*column, Self::from_le_bytes)
    }
}

impl Value for u32 {
    fn column(column: &clickhouse_c::Column<'_>) -> Option<Vec<Self>> {
        fixed_column(*column, Self::from_le_bytes)
    }
}

impl Value for u64 {
    fn column(column: &clickhouse_c::Column<'_>) -> Option<Vec<Self>> {
        fixed_column(*column, Self::from_le_bytes)
    }
}

impl Value for i8 {
    fn column(column: &clickhouse_c::Column<'_>) -> Option<Vec<Self>> {
        fixed_column(*column, Self::from_le_bytes)
    }
}

impl Value for i16 {
    fn column(column: &clickhouse_c::Column<'_>) -> Option<Vec<Self>> {
        fixed_column(*column, Self::from_le_bytes)
    }
}

impl Value for i32 {
    fn column(column: &clickhouse_c::Column<'_>) -> Option<Vec<Self>> {
        fixed_column(*column, Self::from_le_bytes)
    }
}

impl Value for i64 {
    fn column(column: &clickhouse_c::Column<'_>) -> Option<Vec<Self>> {
        fixed_column(*column, Self::from_le_bytes)
    }
}

/// A row of a query result, read from the HTTP interface with the `clickhouse`
/// crate or from native protocol blocks.
pub trait Row: clickhouse::RowOwned + clickhouse::RowRead {
    fn from_block(block: &clickhouse_c::Block) -> Option<Vec<Self>>;
}

fn column<V: Value>(block: &clickhouse_c::Block, i: usize) -> Option<Vec<V>> {
    V::column(&block.column(i)?)
}

impl Row for String {
    fn from_block(block: &clickhouse_c::Block) -> Option<Vec<Self>> {
        column(block, 0)
    }
}

impl<A: Value, B: Value> Row for (A, B)
where
    (A, B): clickhouse::RowOwned + clickhouse::RowRead,
{
    fn from_block(block: &clickhouse_c::Block) -> Option<Vec<Self>> {
        Some(
            column::<A>(block, 0)?
                .into_iter()
                .zip(column::<B>(block, 1)?)
                .collect(),
        )
    }
}

impl<A: Value, B: Value, C: Value> Row for (A, B, C)
where
    (A, B, C): clickhouse::RowOwned + clickhouse::RowRead,
{
    fn from_block(block: &clickhouse_c::Block) -> Option<Vec<Self>> {
        Some(
            column::<A>(block, 0)?
                .into_iter()
                .zip(column::<B>(block, 1)?)
                .zip(column::<C>(block, 2)?)
                .map(|((a, b), c)| (a, b, c))
                .collect(),
        )
    }
}

/// Decodes every row of `blocks`.
pub(crate) fn rows<T: Row>(blocks: &[clickhouse_c::Block]) -> Result<Vec<T>, WriteError> {
    let mut out = Vec::new();
    for block in blocks {
        if block.n_rows() == 0 {
            continue;
        }
        out.extend(T::from_block(block).ok_or_else(|| {
            WriteError::Other(format!(
                "decoding {} result: unexpected column types",
                std::any::type_name::<T>()
            ))
        })?);
    }
    Ok(out)
}
