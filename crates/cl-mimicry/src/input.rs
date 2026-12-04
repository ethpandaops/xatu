use std::path::PathBuf;

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    sync::{Semaphore, watch},
};
use tokio_util::{
    bytes::BytesMut,
    codec::{Decoder, LinesCodec, LinesCodecError},
};

/// The longest input line accepted. Longer lines are logged and skipped.
pub const MAX_LINE_BYTES: usize = 64 << 20;

/// The most TCP streams read at once. Further connections wait in the
/// listen backlog until a stream closes.
pub const MAX_STREAMS: usize = 16;

const READ_CHUNK: usize = 1 << 20;

/// Where Hermes trace events come from. This section is not part of the `pkg/clmimicry`
/// config: that library is embedded in Hermes, which calls it with its trace events in process.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InputConfig {
    /// `tcp` (listen on `address` for NDJSON streams) or `file` (read NDJSON from `path`).
    #[serde(rename = "type")]
    pub input_type: String,
    pub address: String,
    pub path: PathBuf,
    /// Concurrent event handlers, like Hermes' concurrent callbacks. 0 means one per CPU.
    pub workers: usize,
    /// Flush the sinks and exit once a file input is exhausted.
    pub exit_at_eof: bool,
    /// Wallclock and network overrides, otherwise derived from `ethereum.network`.
    pub genesis_time: i64,
    pub seconds_per_slot: u64,
    pub slots_per_epoch: u64,
    pub network_id: u64,
    /// Beacon API committees response used for attestation validator lookups.
    pub committees_file: Option<PathBuf>,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            input_type: "tcp".into(),
            address: "127.0.0.1:9600".into(),
            path: PathBuf::new(),
            workers: 0,
            exit_at_eof: false,
            genesis_time: 0,
            seconds_per_slot: 12,
            slots_per_epoch: 32,
            network_id: 0,
            committees_file: None,
        }
    }
}

impl InputConfig {
    pub fn workers(&self) -> usize {
        if self.workers > 0 {
            self.workers
        } else {
            std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get)
        }
    }
}

pub type Lines = async_channel::Receiver<String>;

async fn pump<R: AsyncRead + Unpin>(
    mut reader: R,
    tx: &async_channel::Sender<String>,
    mut stop: watch::Receiver<bool>,
) -> Result<()> {
    let mut codec = LinesCodec::new_with_max_length(MAX_LINE_BYTES);
    let mut buf = BytesMut::new();
    let mut eof = false;
    while !*stop.borrow() {
        let decoded = if eof {
            codec.decode_eof(&mut buf)
        } else {
            codec.decode(&mut buf)
        };
        let line = match decoded {
            Ok(Some(line)) => line,
            Ok(None) if eof => break,
            Ok(None) => {
                buf.reserve(READ_CHUNK);
                let read = tokio::select! {
                    _ = stop.wait_for(|stopped| *stopped) => break,
                    read = reader.read_buf(&mut buf) => read?,
                };
                eof = read == 0;
                continue;
            }
            Err(LinesCodecError::MaxLineLengthExceeded) => {
                tracing::warn!(
                    module = crate::MODULE,
                    max_bytes = MAX_LINE_BYTES,
                    "skipped an input line over the length limit"
                );
                continue;
            }
            Err(LinesCodecError::Io(e)) => return Err(e.into()),
        };
        if line.trim().is_empty() {
            continue;
        }
        if tx.send(line).await.is_err() {
            break;
        }
    }
    Ok(())
}

/// Starts the input and returns the line queue the workers drain. The returned handle
/// completes when a file input is exhausted; a TCP input runs until `stop` turns true. Once it
/// does, no more lines are read and the queue closes after the lines already read.
pub async fn start(
    cfg: &InputConfig,
    stop: watch::Receiver<bool>,
) -> Result<(Lines, tokio::task::JoinHandle<()>)> {
    let (tx, rx) = async_channel::bounded::<String>(8192);
    let handle = match cfg.input_type.as_str() {
        "file" => {
            let file = tokio::fs::File::open(&cfg.path)
                .await
                .with_context(|| format!("opening input {}", cfg.path.display()))?;
            tokio::spawn(async move {
                if let Err(e) = pump(file, &tx, stop).await {
                    tracing::error!(module = crate::MODULE, error = %e, "input file read failed");
                }
            })
        }
        "tcp" => {
            let listener = tokio::net::TcpListener::bind(&cfg.address)
                .await
                .with_context(|| format!("binding input listener {}", cfg.address))?;
            tracing::info!(module = crate::MODULE, address = %cfg.address, "Listening for Hermes trace events");
            tokio::spawn(async move {
                let mut stopped = stop.clone();
                let streams = Arc::new(Semaphore::new(MAX_STREAMS));
                loop {
                    let permit = tokio::select! {
                        _ = stopped.wait_for(|stopped| *stopped) => break,
                        permit = streams.clone().acquire_owned() => permit,
                    };
                    let Ok(permit) = permit else { break };
                    let accepted = tokio::select! {
                        _ = stopped.wait_for(|stopped| *stopped) => break,
                        accepted = listener.accept() => accepted,
                    };
                    match accepted {
                        Ok((stream, peer)) => {
                            tracing::info!(module = crate::MODULE, %peer, "Trace event stream connected");
                            let (tx, stop) = (tx.clone(), stop.clone());
                            tokio::spawn(async move {
                                let _permit = permit;
                                if let Err(e) = pump(stream, &tx, stop).await {
                                    tracing::warn!(module = crate::MODULE, error = %e, "trace event stream failed");
                                }
                                tracing::info!(module = crate::MODULE, %peer, "Trace event stream closed");
                            });
                        }
                        Err(e) => tracing::warn!(module = crate::MODULE, error = %e, "accept failed"),
                    }
                }
            })
        }
        other => bail!("unknown input type {other:?} (expected tcp or file)"),
    };
    Ok((rx, handle))
}
