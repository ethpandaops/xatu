use std::{
    collections::HashMap,
    future::poll_fn,
    net::SocketAddr,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use alloy_primitives::{
    B256,
    bytes::{BufMut, Bytes, BytesMut},
};
use alloy_rlp::{Decodable, Encodable, Header};
use anyhow::{Result, anyhow, bail};
use futures::{SinkExt, StreamExt};
use reth_ecies::stream::ECIESStream;
use reth_eth_wire::{
    BlockBodies, BlockHeaders, DisconnectReason, EthVersion, GetBlockBodies, GetBlockHeaders,
    GetPooledTransactions, GetReceipts, GetReceipts70, HelloMessage, HelloMessageWithProtocols,
    NewPooledTransactionHashes68, P2PStream, PooledTransactions, Receipts69, Receipts70, Status, StatusEth69,
    StatusMessage, UnauthedP2PStream, errors::P2PHandshakeError, errors::P2PStreamError,
    message::RequestPair, protocol::Protocol,
};
use reth_network_peers::{NodeRecord, pk2id};
use secp256k1::SecretKey;
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
    time::{Instant, sleep_until, timeout},
};

use crate::{
    bootstrap::{Bootstrap, WireReceipt},
    events::{BroadcastTransaction, PooledTransaction, Received},
};

const DIAL_TIMEOUT: Duration = Duration::from_secs(5);
const STATUS_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

const STATUS: u8 = 0x00;
const TRANSACTIONS: u8 = 0x02;
const GET_BLOCK_HEADERS: u8 = 0x03;
const BLOCK_HEADERS: u8 = 0x04;
const GET_BLOCK_BODIES: u8 = 0x05;
const BLOCK_BODIES: u8 = 0x06;
const NEW_POOLED_TRANSACTION_HASHES: u8 = 0x08;
const GET_POOLED_TRANSACTIONS: u8 = 0x09;
const POOLED_TRANSACTIONS: u8 = 0x0a;
const GET_RECEIPTS: u8 = 0x0f;
const RECEIPTS: u8 = 0x10;
const BLOCK_RANGE_UPDATE: u8 = 0x11;

type Stream = P2PStream<ECIESStream<TcpStream>>;
type PooledResult = std::result::Result<Vec<Received<PooledTransaction>>, String>;
type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<PooledResult>>>>;

pub(crate) trait SessionHandler: Send + Sync {
    fn on_hello(&self, hello: &HelloMessage);
    fn on_status(&self, status: &StatusMessage) -> impl Future<Output = ()> + Send;
    fn on_announcement(&self, hashes: NewPooledTransactionHashes68) -> impl Future<Output = ()> + Send;
    fn on_transactions(&self, txs: Vec<Received<BroadcastTransaction>>) -> impl Future<Output = ()> + Send;
}

#[derive(Debug)]
pub(crate) struct DecodeError(String);

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DecodeError {}

#[derive(Clone)]
pub(crate) struct ClientHandle {
    outbound: mpsc::Sender<Bytes>,
    pending: Pending,
}

impl ClientHandle {
    pub(crate) async fn request_pooled_transactions(&self, hashes: Vec<B256>) -> PooledRequest {
        let request_id: u64 = rand::random();
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(request_id, tx);
        let msg = encode(
            GET_POOLED_TRANSACTIONS,
            &RequestPair {
                request_id,
                message: GetPooledTransactions(hashes),
            },
        );
        let sent = self.outbound.send(msg).await.is_ok();
        PooledRequest {
            request_id,
            pending: self.pending.clone(),
            response: sent.then_some(rx),
        }
    }
}

pub(crate) struct PooledRequest {
    request_id: u64,
    pending: Pending,
    response: Option<oneshot::Receiver<PooledResult>>,
}

impl PooledRequest {
    pub(crate) async fn response(mut self) -> Result<Vec<Received<PooledTransaction>>> {
        let Some(rx) = self.response.take() else {
            return Err(anyhow!("connection closed"));
        };
        match timeout(REQUEST_TIMEOUT, rx).await {
            Ok(Ok(Ok(txs))) => Ok(txs),
            Ok(Ok(Err(e))) => Err(DecodeError(e).into()),
            Ok(Err(_)) => Err(anyhow!("connection closed")),
            Err(_) => Err(anyhow!("timeout")),
        }
    }
}

impl Drop for PooledRequest {
    fn drop(&mut self) {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.request_id);
    }
}

pub(crate) struct Connection {
    stream: ECIESStream<TcpStream>,
    outbound_rx: mpsc::Receiver<Bytes>,
    pending: Pending,
}

pub(crate) async fn dial(node: &NodeRecord, key: &SecretKey) -> Result<(Connection, ClientHandle)> {
    let addr = SocketAddr::new(node.address, node.tcp_port);
    let tcp = timeout(DIAL_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| anyhow!("dial tcp {addr}: i/o timeout"))??;
    tcp.set_nodelay(true)?;
    let stream = ECIESStream::connect_with_timeout(tcp, *key, node.id, DIAL_TIMEOUT).await?;
    let (outbound, outbound_rx) = mpsc::channel(1024);
    let pending = Pending::default();
    Ok((
        Connection {
            stream,
            outbound_rx,
            pending: pending.clone(),
        },
        ClientHandle { outbound, pending },
    ))
}

pub(crate) fn hello(key: &SecretKey, client_name: &str) -> HelloMessageWithProtocols {
    HelloMessageWithProtocols::builder(pk2id(&key.public_key()))
        .client_version(client_name)
        .protocols([
            Protocol::eth(EthVersion::Eth70),
            Protocol::eth(EthVersion::Eth69),
            Protocol::eth(EthVersion::Eth68),
        ])
        .port(0)
        .build()
}

pub(crate) fn reason_string(reason: DisconnectReason) -> String {
    match reason {
        DisconnectReason::DisconnectRequested => "disconnect requested",
        DisconnectReason::TcpSubsystemError => "network error",
        DisconnectReason::ProtocolBreach => "breach of protocol",
        DisconnectReason::UselessPeer => "useless peer",
        DisconnectReason::TooManyPeers => "too many peers",
        DisconnectReason::AlreadyConnected => "already connected",
        DisconnectReason::IncompatibleP2PProtocolVersion => "incompatible p2p protocol version",
        DisconnectReason::NullNodeIdentity => "invalid node identity",
        DisconnectReason::ClientQuitting => "client quitting",
        DisconnectReason::UnexpectedHandshakeIdentity => "unexpected identity",
        DisconnectReason::ConnectedToSelf => "connected to self",
        DisconnectReason::PingTimeout => "read timeout",
        DisconnectReason::SubprotocolSpecific => "subprotocol error",
    }
    .to_string()
}

fn encode<T: Encodable>(id: u8, msg: &T) -> Bytes {
    let mut buf = BytesMut::with_capacity(1 + msg.length());
    buf.put_u8(id);
    msg.encode(&mut buf);
    buf.freeze()
}

fn encode_status(status: &StatusMessage) -> Bytes {
    match status {
        StatusMessage::Legacy(s) => encode(STATUS, s),
        StatusMessage::Eth69(s) => encode(STATUS, s),
    }
}

enum Ended {
    Disconnected(String),
    Error(anyhow::Error),
}

impl From<anyhow::Error> for Ended {
    fn from(e: anyhow::Error) -> Self {
        Self::Error(e)
    }
}

impl From<P2PStreamError> for Ended {
    fn from(e: P2PStreamError) -> Self {
        match e {
            P2PStreamError::Disconnected(reason)
            | P2PStreamError::HandshakeError(P2PHandshakeError::Disconnected(reason)) => {
                Self::Disconnected(reason_string(reason))
            }
            other => Self::Error(other.into()),
        }
    }
}

impl Connection {
    pub(crate) async fn run<H: SessionHandler>(
        self,
        hello: HelloMessageWithProtocols,
        handler: &H,
        bootstrap: Option<Arc<Bootstrap>>,
    ) -> Option<String> {
        let pending = self.pending.clone();
        let res = self.session(hello, handler, bootstrap).await;
        pending.lock().unwrap_or_else(PoisonError::into_inner).clear();
        match res {
            Ok(()) => None,
            Err(Ended::Disconnected(reason)) => Some(reason),
            Err(Ended::Error(e)) => {
                tracing::debug!(error = %e, "error handling session");
                None
            }
        }
    }

    async fn session<H: SessionHandler>(
        self,
        hello: HelloMessageWithProtocols,
        handler: &H,
        bootstrap: Option<Arc<Bootstrap>>,
    ) -> std::result::Result<(), Ended> {
        let Self {
            stream,
            mut outbound_rx,
            pending,
        } = self;
        let (mut stream, their_hello) = UnauthedP2PStream::new(stream).handshake(hello).await?;
        let version = stream.shared_capabilities().eth_version()?;
        handler.on_hello(&their_hello);
        let mut session = Session {
            version,
            status_sent: false,
            status_received: false,
            pending,
            bootstrap,
        };
        if let Some(bootstrap) = &session.bootstrap {
            let status = bootstrap
                .status(version, None)
                .await
                .map_err(|e| anyhow!("failed to build initial provided Status: {e:#}"))?;
            stream.send(encode_status(&status)).await?;
            session.status_sent = true;
        }
        let status_deadline = Instant::now() + STATUS_TIMEOUT;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                msg = stream.next() => {
                    let Some(msg) = msg else {
                        return Err(anyhow!("connection closed").into());
                    };
                    let msg = msg?;
                    session.handle(&mut stream, &msg, handler).await?;
                    drive(&mut stream).await?;
                }
                Some(out) = outbound_rx.recv() => {
                    stream.send(out).await?;
                }
                _ = tick.tick() => {
                    drive(&mut stream).await?;
                }
                () = sleep_until(status_deadline), if !session.status_received => {
                    return Err(anyhow!("error reading rlpx connection: i/o timeout").into());
                }
            }
        }
    }
}

async fn drive(stream: &mut Stream) -> std::result::Result<(), P2PStreamError> {
    poll_fn(|cx| stream.poll_ready_unpin(cx)).await?;
    stream.flush().await
}

struct Session {
    version: EthVersion,
    status_sent: bool,
    status_received: bool,
    pending: Pending,
    bootstrap: Option<Arc<Bootstrap>>,
}

impl Session {
    async fn handle<H: SessionHandler>(
        &mut self,
        stream: &mut Stream,
        msg: &[u8],
        handler: &H,
    ) -> std::result::Result<(), Ended> {
        let Some((&id, mut body)) = msg.split_first() else {
            return Ok(());
        };
        let buf = &mut body;
        match id {
            STATUS => {
                let status = if self.version < EthVersion::Eth69 {
                    StatusMessage::Legacy(
                        Status::decode(buf).map_err(|e| anyhow!("error decoding status: {e}"))?,
                    )
                } else {
                    StatusMessage::Eth69(
                        StatusEth69::decode(buf).map_err(|e| anyhow!("error decoding status: {e}"))?,
                    )
                };
                let response = match &self.bootstrap {
                    Some(bootstrap) => bootstrap
                        .status(self.version, Some(&status))
                        .await
                        .map_err(|e| anyhow!("failed to build provided Status: {e:#}"))?,
                    None => status,
                };
                self.status_received = true;
                handler.on_status(&status).await;
                if !self.status_sent {
                    stream.send(encode_status(&response)).await?;
                    self.status_sent = true;
                }
            }
            TRANSACTIONS => match decode_transactions::<BroadcastTransaction>(buf) {
                Ok(txs) => handler.on_transactions(txs).await,
                Err(e) => tracing::error!(error = %e, "failed to decode transactions"),
            },
            NEW_POOLED_TRANSACTION_HASHES => {
                let hashes = NewPooledTransactionHashes68::decode(buf)
                    .map_err(|e| anyhow!("error decoding new pooled transaction hashes: {e}"))?;
                handler.on_announcement(hashes).await;
            }
            GET_POOLED_TRANSACTIONS => {
                let req = RequestPair::<GetPooledTransactions>::decode(buf)
                    .map_err(|e| anyhow!("error decoding get pooled transactions: {e}"))?;
                let res = RequestPair {
                    request_id: req.request_id,
                    message: PooledTransactions::<PooledTransaction>(Vec::new()),
                };
                stream.send(encode(POOLED_TRANSACTIONS, &res)).await?;
            }
            POOLED_TRANSACTIONS => self.pooled_transactions(body),
            GET_BLOCK_HEADERS => {
                let req = RequestPair::<GetBlockHeaders>::decode(buf)
                    .map_err(|e| anyhow!("error decoding get block headers: {e}"))?;
                let headers = match &self.bootstrap {
                    Some(bootstrap) => bootstrap.headers(&req.message).await.unwrap_or_else(|e| {
                        tracing::debug!(error = %format!("{e:#}"), "failed to provide block headers");
                        Vec::new()
                    }),
                    None => Vec::new(),
                };
                let res = RequestPair {
                    request_id: req.request_id,
                    message: BlockHeaders::<alloy_consensus::Header>(headers),
                };
                stream.send(encode(BLOCK_HEADERS, &res)).await?;
            }
            GET_BLOCK_BODIES => {
                let req = RequestPair::<GetBlockBodies>::decode(buf)
                    .map_err(|e| anyhow!("error decoding get block bodies: {e}"))?;
                let bodies = match &self.bootstrap {
                    Some(bootstrap) => bootstrap
                        .bodies(&req.message.0)
                        .await
                        .map_err(|e| anyhow!("fetch block bodies: {e:#}"))?,
                    None => Vec::new(),
                };
                let res = RequestPair {
                    request_id: req.request_id,
                    message: BlockBodies::<alloy_consensus::BlockBody<BroadcastTransaction>>(bodies),
                };
                stream.send(encode(BLOCK_BODIES, &res)).await?;
            }
            GET_RECEIPTS => {
                let out = if self.version >= EthVersion::Eth70 {
                    let req = RequestPair::<GetReceipts70>::decode(buf)
                        .map_err(|e| anyhow!("error decoding eth/70 get block receipts: {e}"))?;
                    let receipts = self
                        .receipts(&req.message.block_hashes, req.message.first_block_receipt_index)
                        .await?;
                    encode(
                        RECEIPTS,
                        &RequestPair {
                            request_id: req.request_id,
                            message: Receipts70::<WireReceipt> {
                                last_block_incomplete: false,
                                receipts,
                            },
                        },
                    )
                } else {
                    let req = RequestPair::<GetReceipts>::decode(buf)
                        .map_err(|e| anyhow!("error decoding get block receipts: {e}"))?;
                    let receipts = self.receipts(&req.message.0, 0).await?;
                    encode(
                        RECEIPTS,
                        &RequestPair {
                            request_id: req.request_id,
                            message: Receipts69::<WireReceipt>(receipts),
                        },
                    )
                };
                stream.send(out).await?;
            }
            BLOCK_HEADERS | BLOCK_RANGE_UPDATE => {
                tracing::trace!(code = u64::from(id) + 0x10, "received message");
            }
            other => tracing::debug!(code = u64::from(other) + 0x10, "received unhandled message code"),
        }
        Ok(())
    }

    async fn receipts(
        &self,
        hashes: &[B256],
        first_block_receipt_index: u64,
    ) -> Result<Vec<Vec<WireReceipt>>> {
        match &self.bootstrap {
            Some(bootstrap) => bootstrap
                .receipts(hashes, first_block_receipt_index)
                .await
                .map_err(|e| anyhow!("fetch receipts: {e:#}")),
            None => Ok(Vec::new()),
        }
    }

    fn pooled_transactions(&self, body: &[u8]) {
        let decoded = RequestPair::decode_with(&mut &body[..], decode_transactions::<PooledTransaction>);
        let (request_id, result) = match decoded {
            Ok(pair) => (pair.request_id, Ok(pair.message)),
            Err(e) => {
                let Ok(id) = request_id(body) else {
                    tracing::warn!(error = %e, "failed to decode pooled transactions");
                    return;
                };
                (id, Err(e.to_string()))
            }
        };
        let waiter = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&request_id);
        if let Some(waiter) = waiter {
            let _ = waiter.send(result);
        }
    }
}

fn decode_transactions<T: Decodable>(buf: &mut &[u8]) -> alloy_rlp::Result<Vec<Received<T>>> {
    let mut list = Header::decode_bytes(buf, true)?;
    let mut transactions = Vec::new();
    while !list.is_empty() {
        let item = match next_item(&mut list) {
            Ok(item) => item,
            Err(e) => {
                tracing::warn!(error = %e, "Failed to decode transaction list");
                break;
            }
        };
        let mut rest = item;
        match T::decode(&mut rest) {
            Ok(tx) if rest.is_empty() => transactions.push(Received::Transaction(tx)),
            decoded => {
                if let Some(frame) = frame_transaction(item) {
                    transactions.push(frame);
                } else {
                    let e = decoded.err().unwrap_or(alloy_rlp::Error::UnexpectedLength);
                    tracing::warn!(error = %e, "Failed to decode transaction");
                }
            }
        }
    }
    Ok(transactions)
}

fn frame_transaction<T>(mut item: &[u8]) -> Option<Received<T>> {
    let envelope = Header::decode_bytes(&mut item, false).ok()?;
    let tx = xatu_frametx::decode(envelope).ok()?;
    Some(Received::Frame {
        tx: Box::new(tx),
        raw: alloy_primitives::Bytes::copy_from_slice(envelope),
    })
}

fn next_item<'a>(buf: &mut &'a [u8]) -> alloy_rlp::Result<&'a [u8]> {
    let start = *buf;
    let header = Header::decode(buf)?;
    if buf.len() < header.payload_length {
        return Err(alloy_rlp::Error::InputTooShort);
    }
    *buf = &buf[header.payload_length..];
    Ok(&start[..start.len() - buf.len()])
}

fn request_id(mut body: &[u8]) -> Result<u64> {
    let header = Header::decode(&mut body)?;
    if !header.list {
        bail!("expected list");
    }
    Ok(u64::decode(&mut body)?)
}

#[cfg(test)]
mod tests {
    use xatu_proto::xatu::{
        ClientMeta,
        client_meta::{AdditionalData, AdditionalMempoolTransactionV2Data},
    };

    use super::*;

    #[test]
    fn hello_advertises_eth_68_to_70_without_listen_port() {
        let key = SecretKey::from_secret_bytes([7; 32]).unwrap_or_else(|_| unreachable!());
        let hello = hello(&key, "xatu/test");
        let msg = hello.message();
        assert_eq!(msg.port, 0);
        let versions: Vec<u8> = msg.capabilities.iter().map(|c| c.version as u8).collect();
        assert_eq!(versions, vec![70, 69, 68]);
    }

    const DYNAMIC_FEE_TX: &str = "02f8798429d103d804847735940085010642ac07825b25947318bd88bfce048a0cab9bd0a8cd54214a8574918a14f6ccfe33851800000080c001a0a4e516cfd1ffb8329327cde8acfdc1b3b8faf8bcaf0cb56aeb0dea85add41c96a0547c78bf95f47b0d8f42da0f0e144d12d9eb2b2a806c1af44139fdeda1445d89";
    const FRAME_TX: &str = "06f9012b8429d103d8c584ccbd53ec809405a20b6083bd71c58c10cbfa9db8036bf5a8e206f89bce010380c8830186a083017e808080f86b048080c48275308080b860000000000000000000000000000000000000000000000000000000000000001100000000000000000000000000000000000000000000000000000000000000004f0922a927365fec2cf13867145a3de76b3d26385681cd100c9b3d23c3c03d46de028094000000000000000000000000000000000000deadc482c350807b80f85cf85a019405a20b6083bd71c58c10cbfa9db8036bf5a8e20680b84101f9e4f70b43dcfddbd1ce7062d64373a45945d6772d68e28c35ca070c0fef77137420ebe89837279324ab8195934169a2b9f04542de1ec4eff441471a78c959c6cd8762bcad3f9900008477359400c0";

    fn hex(s: &str) -> Vec<u8> {
        alloy_primitives::hex::decode(s).unwrap_or_else(|e| unreachable!("{e}"))
    }

    fn rlp_list(items: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        Header {
            list: true,
            payload_length: items.iter().map(Vec::len).sum(),
        }
        .encode(&mut out);
        for item in items {
            out.extend_from_slice(item);
        }
        out
    }

    fn rlp_items(mut list: &[u8]) -> Vec<Vec<u8>> {
        let mut payload = Header::decode_bytes(&mut list, true).unwrap_or_else(|e| unreachable!("{e}"));
        let mut items = Vec::new();
        while !payload.is_empty() {
            items.push(
                next_item(&mut payload)
                    .unwrap_or_else(|e| unreachable!("{e}"))
                    .to_vec(),
            );
        }
        items
    }

    fn mempool(event: &xatu_proto::xatu::DecoratedEvent) -> AdditionalMempoolTransactionV2Data {
        match event
            .meta
            .as_ref()
            .and_then(|m| m.client.as_ref())
            .and_then(|c| c.additional_data.clone())
        {
            Some(AdditionalData::MempoolTransactionV2(data)) => data,
            _ => unreachable!("mempool transaction event"),
        }
    }

    #[test]
    fn pooled_transactions_carry_frame_transactions() {
        let frame = hex(FRAME_TX);
        let mut fields = rlp_items(&frame[1..]);
        let blob_hash = B256::left_padding_from(&[0x01, 0xaa]);
        *fields.last_mut().unwrap_or_else(|| unreachable!()) = rlp_list(&[alloy_rlp::encode(blob_hash)]);
        let blob_payload = rlp_list(&fields);
        let mut blob = vec![0u8; 131_072];
        blob[0] = 1;
        let mut wrapped = vec![xatu_frametx::TX_TYPE];
        wrapped.extend(rlp_list(&[
            blob_payload.clone(),
            alloy_rlp::encode(1u64),
            rlp_list(&[alloy_rlp::encode(&blob[..])]),
            rlp_list(&[alloy_rlp::encode(&[0u8; 48][..])]),
            rlp_list(&[]),
        ]));
        let envelopes = [
            hex(DYNAMIC_FEE_TX),
            frame.clone(),
            vec![0x7f, 0xc0],
            wrapped.clone(),
        ];
        let list = rlp_list(
            &envelopes
                .iter()
                .map(|e| alloy_rlp::encode(&e[..]))
                .collect::<Vec<_>>(),
        );
        let body = rlp_list(&[alloy_rlp::encode(1u64), list]);

        let pair = RequestPair::decode_with(&mut &body[..], decode_transactions::<PooledTransaction>)
            .unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(pair.message.len(), 3);
        let events: Vec<_> = pair
            .message
            .iter()
            .map(|tx| crate::events::transaction_event(tx, ClientMeta::default(), 0x29d1_03d8))
            .collect();
        assert!(events.iter().all(|(_, err)| err.is_none()));

        let dynamic_fee = mempool(&events[0].0);
        assert_eq!(
            dynamic_fee.hash,
            "0x37077c661934ede49d96c490e50a511949de213c33e958936067ce16c744601e"
        );
        assert_eq!(dynamic_fee.r#type.map(|t| t.value), Some(2));

        let tx = mempool(&events[1].0);
        assert_eq!(
            tx.hash,
            "0x576438a5eff9cac236779606800c9ed4b172faf3e760557eef527c3739477f38"
        );
        assert_eq!(tx.r#type.map(|t| t.value), Some(6));
        assert_eq!(
            tx.from.to_lowercase(),
            "0x05a20b6083bd71c58c10cbfa9db8036bf5a8e206"
        );
        assert_eq!(tx.nonce.map(|n| n.value), Some(0));
        assert_eq!(tx.gas.map(|g| g.value), Some(0x43da0));
        assert_eq!(tx.gas_tip_cap, "2000000000");
        assert_eq!(
            (tx.gas_price.as_str(), tx.gas_fee_cap.as_str(), tx.to.as_str()),
            ("", "", "")
        );
        assert_eq!((tx.value.as_str(), tx.call_data_size.as_str()), ("", ""));
        assert_eq!(tx.size, "303");
        assert_eq!(
            events[1].0.data,
            Some(xatu_proto::xatu::decorated_event::Data::MempoolTransactionV2(
                format!("0x{FRAME_TX}")
            ))
        );

        let with_blob = mempool(&events[2].0);
        let mut typed = vec![xatu_frametx::TX_TYPE];
        typed.extend_from_slice(&blob_payload);
        assert_eq!(
            with_blob.hash,
            format!("{:#x}", alloy_primitives::keccak256(&typed))
        );
        assert_eq!(with_blob.blob_hashes, vec![format!("{blob_hash:#x}")]);
        assert_eq!(with_blob.blob_gas.map(|g| g.value), Some(131_072));
        assert_eq!(with_blob.blob_sidecars_size, "131072");
        assert_eq!(with_blob.blob_sidecars_empty_size, "131071");
        assert_eq!(with_blob.size, wrapped.len().to_string());
    }

    #[test]
    fn reasons_use_geth_wording() {
        assert_eq!(reason_string(DisconnectReason::TooManyPeers), "too many peers");
        assert_eq!(reason_string(DisconnectReason::ClientQuitting), "client quitting");
    }
}
