use xatu_common::bytes::hex0x;
use xatu_proto::{
    Timestamp,
    pbjson_types::{Int64Value, UInt64Value},
    wrappers::sv,
    xatu::noderecord::{Consensus, Execution},
    xatu::{
        ClientMeta, ConsensusNodeStatus, DecoratedEvent, Event, ExecutionNodeStatus, Meta, ModuleName,
        client_meta::{Ethereum, ethereum::Network},
        decorated_event::Data,
        event::Name,
    },
};

fn u64_from_be(b: &[u8]) -> u64 {
    <[u8; 8]>::try_from(b).map_or(0, u64::from_be_bytes)
}

pub(crate) struct EventBuilder {
    pub(crate) id: String,
    pub(crate) network_override: String,
}

impl EventBuilder {
    fn meta(&self, network_id: u64) -> ClientMeta {
        let mut name = xatu_common::networks::name(network_id)
            .unwrap_or("unknown")
            .to_string();
        if !self.network_override.is_empty() {
            name.clone_from(&self.network_override);
        }
        ClientMeta {
            name: "xatu-discovery".to_string(),
            version: xatu_common::version::short(),
            id: self.id.clone(),
            implementation: xatu_common::version::IMPLEMENTATION.to_string(),
            module_name: ModuleName::Discovery as i32,
            os: xatu_common::version::os().to_string(),
            ethereum: Some(Ethereum {
                network: Some(Network { name, id: network_id }),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[expect(
        deprecated,
        reason = "the event still carries the deprecated total_difficulty field"
    )]
    pub(crate) fn execution(&self, status: &ExecutionNodeStatus) -> DecoratedEvent {
        let now = Timestamp::now();
        let capabilities: Vec<String> = status
            .capabilities
            .iter()
            .map(|c| format!("{}/{}", c.name, c.version))
            .collect();
        let fork = status.fork_id.clone().unwrap_or_default();
        let data = Execution {
            enr: sv(&status.node_record),
            timestamp: Some(now),
            name: sv(&status.name),
            capabilities: sv(capabilities.join(",")),
            protocol_version: sv(status.protocol_version.to_string()),
            total_difficulty: sv(&status.total_difficulty),
            head: sv(hex0x(&status.head)),
            genesis: sv(hex0x(&status.genesis)),
            fork_id_hash: sv(hex0x(&fork.hash)),
            fork_id_next: sv(fork.next.to_string()),
            ..Default::default()
        };
        DecoratedEvent {
            event: Some(Event {
                name: Name::NodeRecordExecution as i32,
                date_time: Some(now),
                id: uuid::Uuid::new_v4().to_string(),
            }),
            meta: Some(Meta {
                client: Some(self.meta(status.network_id)),
                server: None,
            }),
            data: Some(Data::NodeRecordExecution(data)),
        }
    }

    pub(crate) fn consensus(&self, status: &ConsensusNodeStatus) -> DecoratedEvent {
        let now = Timestamp::now();
        let data = Consensus {
            enr: sv(&status.node_record),
            node_id: sv(&status.node_id),
            peer_id: sv(&status.peer_id),
            timestamp: Some(Int64Value { value: now.seconds }),
            name: sv(&status.name),
            fork_digest: sv(hex0x(&status.fork_digest)),
            next_fork_digest: (!status.next_fork_digest.is_empty())
                .then(|| hex0x(&status.next_fork_digest))
                .and_then(sv),
            finalized_root: sv(hex0x(&status.finalized_root)),
            finalized_epoch: Some(UInt64Value {
                value: u64_from_be(&status.finalized_epoch),
            }),
            finalized_epoch_start_date_time: status.finalized_epoch_start_date_time,
            head_root: sv(hex0x(&status.head_root)),
            head_slot: Some(UInt64Value {
                value: u64_from_be(&status.head_slot),
            }),
            head_slot_start_date_time: status.head_slot_start_date_time,
            cgc: (!status.cgc.is_empty()).then(|| hex0x(&status.cgc)).and_then(sv),
            ..Default::default()
        };
        DecoratedEvent {
            event: Some(Event {
                name: Name::NodeRecordConsensus as i32,
                date_time: Some(now),
                id: uuid::Uuid::new_v4().to_string(),
            }),
            meta: Some(Meta {
                client: Some(self.meta(status.network_id)),
                server: None,
            }),
            data: Some(Data::NodeRecordConsensus(data)),
        }
    }
}
