use super::enrichment::{execution_geo, ip_column, parse_version, push_geo};
use crate::route::generated::node_record_execution::Batch;
use crate::route::prelude::*;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[Name::NodeRecordExecution])
}

fn parse_execution_name(name: &str) -> (String, &str) {
    if name.is_empty() {
        return (String::new(), "");
    }
    let parts: Vec<&str> = name.splitn(4, '/').collect();
    if parts.len() <= 1 {
        return (String::new(), "");
    }
    let implementation = parts[0].to_lowercase();
    let version = if implementation == "coregeth" && parts.len() > 2 {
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
        let Some(x) = payload!(event, NodeRecordExecution) else {
            return Err(invalid("nil node_record_execution payload"));
        };
        runtime!(self, event);
        self.append_metadata(event);
        self.enr.push(strv(x.enr.as_ref()));
        let name = strv(x.name.as_ref());
        self.name.push(name);
        let (implementation, version) = parse_execution_name(name);
        let (major, minor, patch) = parse_version(version);
        self.version.push(version);
        self.version_major.push(major);
        self.version_minor.push(minor);
        self.version_patch.push(patch);
        self.implementation.push(implementation);
        let caps = strv(x.capabilities.as_ref());
        self.capabilities.push(if caps.is_empty() {
            Vec::new()
        } else {
            caps.split(',').map(str::to_string).collect()
        });
        self.protocol_version.push(strv(x.protocol_version.as_ref()));
        self.total_difficulty.push(strv(x.total_difficulty.as_ref()));
        self.head.push(strv(x.head.as_ref()));
        self.genesis.push(strv(x.genesis.as_ref()));
        self.fork_id_hash.push(strv(x.fork_id_hash.as_ref()));
        self.fork_id_next.push(strv(x.fork_id_next.as_ref()));
        self.node_id.push(strv(x.node_id.as_ref()));
        self.ip.push(ip_column(strv(x.ip.as_ref())));
        self.tcp.push(x.tcp.as_ref().map(|v| v.value as u16));
        self.udp.push(x.udp.as_ref().map(|v| v.value as u16));
        self.has_ipv6.push(boolv(x.has_ipv6.as_ref()));
        push_geo!(self, execution_geo(event));
        self.rows += 1;
        Ok(())
    }
}
