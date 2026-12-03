use super::enrichment::{network_name, peer_key, trace_peer_id};
use crate::route::generated::libp2p_rpc_data_column_custody_probe::Batch;
use crate::route::prelude::*;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[Name::Libp2pTraceRpcDataColumnCustodyProbe])
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        let Some(p) = payload!(event, Libp2pTraceRpcDataColumnCustodyProbe) else {
            return Err(invalid("nil libp2p_trace_rpc_data_column_custody_probe payload"));
        };
        runtime!(self, event);
        self.append_metadata(event);
        let mut slot = p.slot.as_ref().map_or(0, |v| v.value);
        let mut slot_start = p.slot_start_date_time.as_ref().map_or(0, |v| v.value as i64);
        let mut epoch = p.epoch.as_ref().map_or(0, |v| v.value);
        let mut epoch_start = p.epoch_start_date_time.as_ref().map_or(0, |v| v.value as i64);
        let mut wall_slot = p.wallclock_request_slot.as_ref().map_or(0, |v| v.value);
        let mut wall_slot_start = p
            .wallclock_request_slot_start_date_time
            .as_ref()
            .map_or(0, |v| v.value as i64);
        let mut wall_epoch = p.wallclock_request_epoch.as_ref().map_or(0, |v| v.value);
        let mut wall_epoch_start = p
            .wallclock_request_epoch_start_date_time
            .as_ref()
            .map_or(0, |v| v.value as i64);
        let a = additional_data!(event, Libp2pTraceRpcDataColumnCustodyProbe);
        if let Some(a) = a {
            if let Some(s) = a.slot.as_ref() {
                if let Some(n) = s.number.as_ref() {
                    slot = n.value as u32;
                }
                if let Some(t) = s.start_date_time.as_ref() {
                    slot_start = t.seconds;
                }
            }
            if let Some(s) = a.epoch.as_ref() {
                if let Some(n) = s.number.as_ref() {
                    epoch = n.value as u32;
                }
                if let Some(t) = s.start_date_time.as_ref() {
                    epoch_start = t.seconds;
                }
            }
            if let Some(s) = a.wallclock_slot.as_ref() {
                if let Some(n) = s.number.as_ref() {
                    wall_slot = n.value as u32;
                }
                if let Some(t) = s.start_date_time.as_ref() {
                    wall_slot_start = t.seconds;
                }
            }
            if let Some(s) = a.wallclock_epoch.as_ref() {
                if let Some(n) = s.number.as_ref() {
                    wall_epoch = n.value as u32;
                }
                if let Some(t) = s.start_date_time.as_ref() {
                    wall_epoch_start = t.seconds;
                }
            }
        }
        self.slot.push(slot);
        self.slot_start_date_time.push(slot_start);
        self.epoch.push(epoch);
        self.epoch_start_date_time.push(epoch_start);
        self.wallclock_request_slot.push(wall_slot);
        self.wallclock_request_slot_start_date_time.push(wall_slot_start);
        self.wallclock_request_epoch.push(wall_epoch);
        self.wallclock_request_epoch_start_date_time
            .push(wall_epoch_start);
        self.column_index
            .push(p.column_index.as_ref().map_or(0, |v| u64::from(v.value)));
        self.column_rows_count
            .push(p.column_rows_count.as_ref().map_or(0, |v| v.value as u16));
        self.beacon_block_root.push(strv(p.beacon_block_root.as_ref()));
        self.result.push(strv(p.result.as_ref()));
        self.response_time_ms
            .push(p.response_time_ms.as_ref().map_or(0, |v| v.value as i32));
        let err = strv(p.error.as_ref());
        self.error.push((!err.is_empty()).then_some(err));
        let peer_id = trace_peer_id(a.and_then(|a| a.metadata.as_ref()));
        self.peer_id_unique_key.push(if peer_id.is_empty() {
            0
        } else {
            peer_key(peer_id, network_name(event))
        });
        self.rows += 1;
        Ok(())
    }
}
