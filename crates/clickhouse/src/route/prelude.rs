pub(crate) use xatu_proto::Timestamp;
pub(crate) use xatu_proto::xatu::{
    DecoratedEvent, client_meta::AdditionalData, decorated_event::Data, event::Name,
};

pub(crate) use crate::route::column::{Column, Push};
pub(crate) use crate::route::convert::{
    boolv, decode_graffiti, i64v, normalize_ip_to_ipv6, nullable_builder_index, parse_u64_strict, parse_u128,
    parse_u256, seahash_i64, seahash64, strv, u32v, u64v,
};
pub(crate) use crate::route::transform::*;
pub(crate) use crate::route::{Flatten, FlattenError, Route, StaticRoute, invalid};

pub(crate) fn additional(event: &DecoratedEvent) -> Option<&AdditionalData> {
    event
        .meta
        .as_ref()
        .and_then(|m| m.client.as_ref())
        .and_then(|c| c.additional_data.as_ref())
}

pub(crate) fn has_client(event: &DecoratedEvent) -> bool {
    event.meta.as_ref().is_some_and(|m| m.client.is_some())
}

pub(crate) fn event_ts(event: &DecoratedEvent) -> Option<&Timestamp> {
    event.event.as_ref().and_then(|e| e.date_time.as_ref())
}

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

macro_rules! additional_data {
    ($event:expr, $variant:ident) => {
        match $crate::route::prelude::additional($event) {
            Some($crate::route::prelude::AdditionalData::$variant(a)) => Some(a),
            _ => None,
        }
    };
}

macro_rules! payload {
    ($event:expr, $variant:ident) => {
        match &$event.data {
            Some($crate::route::prelude::Data::$variant(p)) => Some(p),
            _ => None,
        }
    };
}

macro_rules! server_data {
    ($event:expr, $variant:ident) => {
        match $event
            .meta
            .as_ref()
            .and_then(|m| m.server.as_ref())
            .and_then(|s| s.additional_data.as_ref())
        {
            Some(::xatu_proto::xatu::server_meta::AdditionalData::$variant(a)) => Some(a),
            _ => None,
        }
    };
}

pub(crate) use additional_data;
pub(crate) use payload;
pub(crate) use server_data;

pub(crate) fn slot_v2(slot: Option<&xatu_proto::xatu::SlotV2>) -> (u64, i64) {
    slot.map_or((0, 0), |s| {
        (
            u64v(s.number.as_ref()),
            s.start_date_time.as_ref().map_or(0, |t| t.seconds),
        )
    })
}

pub(crate) fn epoch_v2(epoch: Option<&xatu_proto::xatu::EpochV2>) -> (u64, i64) {
    epoch.map_or((0, 0), |s| {
        (
            u64v(s.number.as_ref()),
            s.start_date_time.as_ref().map_or(0, |t| t.seconds),
        )
    })
}

macro_rules! runtime {
    ($batch:expr, $event:expr) => {{
        $batch.updated_date_time.push($crate::route::prelude::now_secs());
        $batch
            .event_date_time
            .push($crate::route::prelude::event_ts($event));
    }};
}

pub(crate) use runtime;

pub(crate) fn network_name(event: &DecoratedEvent) -> &str {
    event
        .meta
        .as_ref()
        .and_then(|m| m.client.as_ref())
        .and_then(|c| c.ethereum.as_ref())
        .and_then(|e| e.network.as_ref())
        .map_or("", |n| n.name.as_str())
}

macro_rules! require {
    ($($cond:expr => $msg:expr),* $(,)?) => {
        $(
            if $cond {
                return Err($crate::route::invalid($msg));
            }
        )*
    };
}

pub(crate) use require;
