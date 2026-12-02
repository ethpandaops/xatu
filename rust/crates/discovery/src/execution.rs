use std::{net::SocketAddr, str::FromStr, time::Duration};

use alloy_primitives::bytes::{BufMut, Bytes, BytesMut};
use alloy_rlp::{Decodable, Encodable};
use futures::{SinkExt, StreamExt};
use reth_ecies::stream::ECIESStream;
use reth_eth_wire::{
    DisconnectReason, EthVersion, HelloMessage, HelloMessageWithProtocols, P2PStream, Status, StatusEth69,
    StatusMessage, UnauthedP2PStream,
    errors::{P2PHandshakeError, P2PStreamError},
    protocol::Protocol,
};
use reth_network_peers::{AnyNode, NodeRecord, pk2id};
use secp256k1::SecretKey;
use tokio::{net::TcpStream, time::timeout};
use xatu_common::rpcbootstrap::Bootstrap;
use xatu_proto::xatu::{ExecutionNodeStatus, execution_node_status};

const STATUS: u8 = 0x00;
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

fn hello(key: &SecretKey) -> HelloMessageWithProtocols {
    HelloMessageWithProtocols::builder(pk2id(&key.public_key()))
        .client_version(CLIENT_NAME)
        .protocols([
            Protocol::eth(EthVersion::Eth70),
            Protocol::eth(EthVersion::Eth69),
            Protocol::eth(EthVersion::Eth68),
        ])
        .port(0)
        .build()
}

fn reason_string(reason: DisconnectReason) -> String {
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

fn session_failure(e: &P2PStreamError) -> Failure {
    match e {
        P2PStreamError::Disconnected(reason)
        | P2PStreamError::HandshakeError(P2PHandshakeError::Disconnected(reason)) => {
            Failure::Disconnected(reason_string(*reason))
        }
        other => {
            tracing::debug!(error = %other, "error handling session");
            Failure::Disconnected("unknown".to_string())
        }
    }
}

fn encode<T: Encodable>(id: u8, msg: &T) -> Bytes {
    let mut buf = BytesMut::with_capacity(1 + msg.length());
    buf.put_u8(id);
    msg.encode(&mut buf);
    buf.freeze()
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
        .handshake(hello(key))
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
        send(&mut stream, encode_status(&status)).await;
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
        if id != STATUS {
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
            None => send(&mut stream, encode_status(&peer)).await,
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

fn encode_status(status: &StatusMessage) -> Bytes {
    match status {
        StatusMessage::Legacy(s) => encode(STATUS, s),
        StatusMessage::Eth69(s) => encode(STATUS, s),
    }
}

fn decode_status(
    record: &str,
    hello: &HelloMessage,
    version: EthVersion,
    body: &mut &[u8],
) -> Result<(ExecutionNodeStatus, StatusMessage), Failure> {
    let decode_err = |e: alloy_rlp::Error| {
        tracing::debug!(error = %e, "error decoding status");
        Failure::Disconnected("unknown".to_string())
    };
    let mut status = ExecutionNodeStatus {
        node_record: record.to_string(),
        name: hello.client_version.clone(),
        protocol_version: hello.protocol_version as u64,
        capabilities: hello
            .capabilities
            .iter()
            .map(|c| execution_node_status::Capability {
                name: c.name.to_string(),
                version: c.version as u32,
            })
            .collect(),
        ..Default::default()
    };
    let peer = if version < EthVersion::Eth69 {
        let s = Status::decode(body).map_err(decode_err)?;
        status.network_id = s.chain.id();
        status.head = s.blockhash.to_vec();
        status.genesis = s.genesis.to_vec();
        status.fork_id = Some(execution_node_status::ForkId {
            hash: s.forkid.hash.0.to_vec(),
            next: s.forkid.next,
        });
        StatusMessage::Legacy(s)
    } else {
        let s = StatusEth69::decode(body).map_err(decode_err)?;
        status.network_id = s.chain.id();
        status.head = s.blockhash.to_vec();
        status.genesis = s.genesis.to_vec();
        status.fork_id = Some(execution_node_status::ForkId {
            hash: s.forkid.hash.0.to_vec(),
            next: s.forkid.next,
        });
        StatusMessage::Eth69(s)
    };
    Ok((status, peer))
}
