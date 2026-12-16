use xatu_proto::xatu::telemetry::cl::{TrafficContext, WaggleIo};

use super::{
    bandwidth::{capability, check_hook_text},
    protocol_bandwidth, wire05,
};
use crate::otlp::{decode::Object, record::Record};

pub(super) fn traffic_context(o: &Object<'_>, r: &Record<'_>) -> (TrafficContext, String) {
    let (mut c, error_type) = wire05::traffic_context(o, r);
    c.waggle_io = waggle_io(o);
    c.protocol_io = protocol_bandwidth::coverage(o);
    (c, error_type)
}

fn waggle_io(o: &Object<'_>) -> Option<WaggleIo> {
    let w = o.object("waggle_io", false)?;
    let result = WaggleIo {
        category: w.enumeration("category", true, &["aggregate"]),
        protocol: w.string("protocol", true),
        network_library_revision: w.string("network_library_revision", true),
        rx: capability(&w, "rx"),
        tx: capability(&w, "tx"),
    };
    for (field, text) in [
        ("protocol", &result.protocol),
        ("network_library_revision", &result.network_library_revision),
    ] {
        if text.chars().count() > 256 {
            w.fail(field, format_args!("want at most 256 characters"));
        }
    }
    for (key, capability) in [("rx", &result.rx), ("tx", &result.tx)] {
        if let Some(c) = capability {
            check_hook_text(&w, key, &c.hook, &c.dispatch_before_hook);
        }
    }
    w.done();
    Some(result)
}
