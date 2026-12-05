use alloy_primitives::bytes::{BufMut, Bytes, BytesMut};
use alloy_rlp::{Decodable, Encodable};
use reth_eth_wire::{
    EthMessageID, EthVersion, HelloMessage, Status, StatusEth69, StatusMessage,
    errors::{P2PHandshakeError, P2PStreamError},
};
use xatu_proto::xatu::{ExecutionNodeStatus, execution_node_status};

use crate::rpcbootstrap;

/// An eth sub-protocol message as a `P2PStream` sends it: the message id
/// followed by the RLP of `msg`.
pub fn encode<T: Encodable>(id: EthMessageID, msg: &T) -> Bytes {
    let mut buf = BytesMut::with_capacity(1 + msg.length());
    buf.put_u8(id.to_u8());
    msg.encode(&mut buf);
    buf.freeze()
}

/// Decodes a Status message body in the layout of the negotiated eth `version`.
pub fn decode_status(version: EthVersion, body: &mut &[u8]) -> alloy_rlp::Result<StatusMessage> {
    Ok(if version < EthVersion::Eth69 {
        StatusMessage::Legacy(Status::decode(body)?)
    } else {
        StatusMessage::Eth69(StatusEth69::decode(body)?)
    })
}

/// The go-ethereum wording of the disconnect reason when `e` is a disconnect,
/// during or after the p2p handshake.
pub fn disconnect_reason(e: &P2PStreamError) -> Option<&'static str> {
    match e {
        P2PStreamError::Disconnected(reason)
        | P2PStreamError::HandshakeError(P2PHandshakeError::Disconnected(reason)) => {
            Some(rpcbootstrap::disconnect_reason(*reason))
        }
        _ => None,
    }
}

/// The status of the node at `node_record` from its Hello and Status messages.
pub fn node_status(node_record: &str, hello: &HelloMessage, status: &StatusMessage) -> ExecutionNodeStatus {
    ExecutionNodeStatus {
        node_record: node_record.to_string(),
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
        network_id: status.chain().id(),
        head: status.blockhash().to_vec(),
        genesis: status.genesis().to_vec(),
        fork_id: Some(execution_node_status::ForkId {
            hash: status.forkid().hash.0.to_vec(),
            next: status.forkid().next,
        }),
        ..Default::default()
    }
}
