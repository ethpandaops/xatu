use std::{net::SocketAddr, str::FromStr, time::Duration};

use alloy_primitives::bytes::Bytes;
use futures::{SinkExt, StreamExt};
use reth_ecies::stream::ECIESStream;
use reth_eth_wire::{
    DisconnectReason, EthMessageID, EthVersion, HelloMessage, P2PStream, StatusMessage, UnauthedP2PStream,
    errors::P2PStreamError,
};
use reth_network_peers::{AnyNode, NodeRecord, pk2id};
use secp256k1::SecretKey;
use tokio::{net::TcpStream, time::timeout};
use xatu_ethereum::{
    devp2p,
    rpcbootstrap::{self, Bootstrap, hello},
};
use xatu_proto::xatu::ExecutionNodeStatus;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const CLIENT_NAME: &str = "xatu";

#[derive(Debug)]
pub(crate) enum Failure {
    Parse(String),
    Dial(String),
    Disconnected(String),
    Timeout,
}

impl Failure {
    pub(crate) fn is_full_peer(&self) -> bool {
        matches!(self, Self::Disconnected(r) if r == rpcbootstrap::disconnect_reason(DisconnectReason::TooManyPeers))
    }

    pub(crate) fn reason(&self) -> &str {
        match self {
            Self::Parse(_) | Self::Dial(_) => "dial_error",
            Self::Disconnected(r) => r,
            Self::Timeout => "timeout",
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(e) | Self::Dial(e) => f.write_str(e),
            Self::Disconnected(r) => write!(f, "disconnected from peer (reason {r})"),
            Self::Timeout => f.write_str("timeout"),
        }
    }
}

fn parse_record(record: &str) -> Result<NodeRecord, Failure> {
    let node = AnyNode::from_str(record).map_err(Failure::Parse)?;
    match node {
        AnyNode::NodeRecord(n) => Ok(n),
        AnyNode::Enr(enr) => NodeRecord::try_from(&enr).map_err(|e| Failure::Parse(e.to_string())),
        _ => Err(Failure::Parse(format!("node record {record} has no endpoint"))),
    }
}

fn session_failure(e: &P2PStreamError) -> Failure {
    if let Some(reason) = devp2p::disconnect_reason(e) {
        Failure::Disconnected(reason.to_string())
    } else {
        tracing::debug!(error = %e, "error handling session");
        Failure::Disconnected("unknown".to_string())
    }
}

pub(crate) async fn request_status(
    record: &str,
    key: &SecretKey,
    wait: Duration,
    bootstrap: Option<&Bootstrap>,
) -> Result<ExecutionNodeStatus, Failure> {
    let node = parse_record(record)?;
    let addr = SocketAddr::new(node.address, node.tcp_port);
    let tcp = timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| Failure::Dial(format!("dial tcp {addr}: i/o timeout")))?
        .map_err(|e| Failure::Dial(format!("dial tcp {addr}: {e}")))?;
    let _ = tcp.set_nodelay(true);
    let ecies = ECIESStream::connect_with_timeout(tcp, *key, node.id, CONNECT_TIMEOUT)
        .await
        .map_err(|e| Failure::Dial(e.to_string()))?;

    match Box::pin(timeout(wait, session(ecies, key, record, bootstrap))).await {
        Ok(res) => res,
        Err(_) => Err(Failure::Timeout),
    }
}

async fn session(
    ecies: ECIESStream<TcpStream>,
    key: &SecretKey,
    record: &str,
    bootstrap: Option<&Bootstrap>,
) -> Result<ExecutionNodeStatus, Failure> {
    let (mut stream, their_hello) = UnauthedP2PStream::new(ecies)
        .handshake(hello(pk2id(&key.public_key()), CLIENT_NAME))
        .await
        .map_err(|e| session_failure(&e))?;
    let version = stream
        .shared_capabilities()
        .eth_version()
        .map_err(|e| session_failure(&e))?;
    if let Some(bootstrap) = bootstrap {
        let status = bootstrap
            .status(version, None)
            .await
            .map_err(|e| provided_status_failure("failed to build initial provided Status", &e))?;
        send(&mut stream, devp2p::encode(EthMessageID::Status, &status)).await;
    }
    loop {
        let msg = match timeout(READ_TIMEOUT, stream.next()).await {
            Ok(Some(Ok(msg))) => msg,
            Ok(Some(Err(e))) => return Err(session_failure(&e)),
            Ok(None) | Err(_) => return Err(Failure::Disconnected("unknown".to_string())),
        };
        let Some((&id, mut body)) = msg.split_first() else {
            continue;
        };
        if id != EthMessageID::Status.to_u8() {
            continue;
        }
        let (status, peer) = decode_status(record, &their_hello, version, &mut body)?;
        match bootstrap {
            Some(bootstrap) => {
                bootstrap
                    .status(version, Some(&peer))
                    .await
                    .map_err(|e| provided_status_failure("failed to build provided Status", &e))?;
            }
            None => send(&mut stream, devp2p::encode(EthMessageID::Status, &peer)).await,
        }
        return Ok(status);
    }
}

async fn send(stream: &mut P2PStream<ECIESStream<TcpStream>>, msg: Bytes) {
    if let Err(e) = stream.send(msg).await {
        tracing::debug!(error = %e, "failed to echo status");
    }
}

fn provided_status_failure(context: &str, e: &anyhow::Error) -> Failure {
    tracing::debug!(error = format!("{context}: {e:#}"), "error handling session");
    Failure::Disconnected("unknown".to_string())
}

fn decode_status(
    record: &str,
    hello: &HelloMessage,
    version: EthVersion,
    body: &mut &[u8],
) -> Result<(ExecutionNodeStatus, StatusMessage), Failure> {
    let peer = devp2p::decode_status(version, body).map_err(|e| {
        tracing::debug!(error = %e, "error decoding status");
        Failure::Disconnected("unknown".to_string())
    })?;
    Ok((devp2p::node_status(record, hello, &peer), peer))
}
