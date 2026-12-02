use super::enrichment::{consensus_geo, ip_column, parse_version, push_geo};
use crate::route::generated::node_record_consensus::Batch;
use crate::route::prelude::*;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[Name::NodeRecordConsensus])
}

fn parse_consensus_name(name: &str) -> (String, &str) {
    if name.is_empty() {
        return (String::new(), "");
    }
    let parts: Vec<&str> = name.splitn(4, '/').collect();
    if parts.len() <= 1 {
        return (String::new(), "");
    }
    let implementation = parts[0].to_lowercase();
    let version = if parts.len() > 2 && parts[0] == parts[1] {
        parts[2]
    } else {
        parts[1]
    };
    (implementation, version)
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        let Some(c) = payload!(event, NodeRecordConsensus) else {
            return Err(invalid("nil node_record_consensus payload"));
        };
        if c.timestamp.is_none() {
            return Err(invalid("nil Timestamp"));
        }
        if c.finalized_epoch.is_none() {
            return Err(invalid("nil FinalizedEpoch"));
        }
        if c.head_slot.is_none() {
            return Err(invalid("nil HeadSlot"));
        }
        runtime!(self, event);
        self.append_metadata(event);
        self.enr.push(strv(c.enr.as_ref()));
        self.node_id.push(strv(c.node_id.as_ref()));
        let peer_id = strv(c.peer_id.as_ref());
        let network = event
            .meta
            .as_ref()
            .and_then(|m| m.client.as_ref())
            .and_then(|c| c.ethereum.as_ref())
            .and_then(|e| e.network.as_ref())
            .map_or("", |n| n.name.as_str());
        self.peer_id_unique_key
            .push((!peer_id.is_empty()).then(|| seahash_i64(&format!("{peer_id}{network}"))));
        self.timestamp.push(i64v(c.timestamp.as_ref()));
        let name = strv(c.name.as_ref());
        self.name.push(name);
        let (implementation, version) = parse_consensus_name(name);
        let (major, minor, patch) = parse_version(version);
        self.version.push(version);
        self.version_major.push(major);
        self.version_minor.push(minor);
        self.version_patch.push(patch);
        self.implementation.push(implementation);
        self.fork_digest.push(strv(c.fork_digest.as_ref()));
        let next = strv(c.next_fork_digest.as_ref());
        self.next_fork_digest.push((!next.is_empty()).then_some(next));
        self.finalized_root.push(strv(c.finalized_root.as_ref()));
        self.finalized_epoch.push(u64v(c.finalized_epoch.as_ref()));
        self.head_root.push(strv(c.head_root.as_ref()));
        self.head_slot.push(u64v(c.head_slot.as_ref()));
        let cgc = strv(c.cgc.as_ref());
        self.cgc.push((!cgc.is_empty()).then_some(cgc));
        let mut finalized_start = c.finalized_epoch_start_date_time.as_ref().map(|t| t.seconds);
        let mut head_start = c.head_slot_start_date_time.as_ref().map(|t| t.seconds);
        if let Some(a) = additional_data!(event, NodeRecordConsensus) {
            if let Some(t) = a
                .finalized_epoch
                .as_ref()
                .and_then(|e| e.start_date_time.as_ref())
            {
                finalized_start = Some(t.seconds);
            }
            if let Some(t) = a.head_slot.as_ref().and_then(|s| s.start_date_time.as_ref()) {
                head_start = Some(t.seconds);
            }
        }
        self.finalized_epoch_start_date_time.push(finalized_start);
        self.head_slot_start_date_time.push(head_start);
        self.ip.push(ip_column(strv(c.ip.as_ref())));
        self.tcp.push(c.tcp.as_ref().map(|v| v.value as u16));
        self.udp.push(c.udp.as_ref().map(|v| v.value as u16));
        self.quic.push(c.quic.as_ref().map(|v| v.value as u16));
        self.has_ipv6.push(boolv(c.has_ipv6.as_ref()));
        push_geo!(self, consensus_geo(event));
        self.rows += 1;
        Ok(())
    }
}
