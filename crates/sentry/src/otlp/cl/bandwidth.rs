use std::collections::HashSet;

use xatu_proto::xatu::telemetry::cl::{
    RpcIo, RpcIoHook, RpcMethodCoverage, StreamIo, TrafficCapability, WaggleIo,
};

use crate::otlp::decode::Object;

const STATUSES: &[&str] = &["observed", "not_exposed", "not_applicable"];

// https://github.com/ethDreamer/pq-measurement-spec/blob/d1dad191fcf5c50bc1eddf3e9942eafc94163f1f/registry/bandwidth_metrics.yaml
const RPC_METHODS: &[&str] = &[
    "status",
    "goodbye",
    "ping",
    "metadata",
    "beacon_blocks_by_range",
    "beacon_blocks_by_root",
    "beacon_blocks_by_head",
    "blob_sidecars_by_range",
    "blob_sidecars_by_root",
    "data_column_sidecars_by_range",
    "data_column_sidecars_by_root",
    "execution_payload_envelopes_by_range",
    "execution_payload_envelopes_by_root",
    "light_client_bootstrap",
    "light_client_optimistic_update",
    "light_client_finality_update",
    "light_client_updates_by_range",
];

pub(super) fn capability(o: &Object<'_>, key: &str) -> Option<TrafficCapability> {
    let c = o.object(key, true)?;
    let result = TrafficCapability {
        status: c.enumeration("status", true, STATUSES),
        hook: c.string("hook", true),
        dispatch_before_hook: c.string("dispatch_before_hook", true),
    };
    c.done();
    Some(result)
}

pub(super) fn stream_io(o: &Object<'_>) -> Option<StreamIo> {
    let s = o.object("stream_io", false)?;
    let rx = capability(&s, "rx");
    let tx = capability(&s, "tx");
    for (key, capability) in [("rx", &rx), ("tx", &tx)] {
        if let Some(c) = capability {
            check_hook_text(&s, key, &c.hook, &c.dispatch_before_hook);
        }
    }
    s.done();
    Some(StreamIo { rx, tx })
}

pub(super) fn rpc_io(o: &Object<'_>) -> Option<RpcIo> {
    let r = o.object("rpc_io", false)?;
    let mut result = RpcIo {
        rx: rpc_hook(&r, "rx"),
        tx: rpc_hook(&r, "tx"),
        methods: Vec::new(),
    };
    let (methods, _) = r.list("methods", true);
    if !(1..=RPC_METHODS.len()).contains(&methods.len()) {
        r.fail(
            "methods",
            format_args!("want 1 to {} methods, got {}", RPC_METHODS.len(), methods.len()),
        );
        return Some(result);
    }

    let mut seen = HashSet::with_capacity(methods.len());
    for (i, method) in methods.iter().enumerate() {
        let entry = r
            .decoder()
            .object_value(format!("{}.{i}", r.path("methods")), Some(method));
        let method = entry.enumeration("method", true, RPC_METHODS);
        if !seen.insert(method.clone()) {
            entry.fail("method", format_args!("duplicate Req/Resp method {method:?}"));
        }
        result.methods.push(RpcMethodCoverage {
            method,
            rx: entry.enumeration("rx", true, STATUSES),
            tx: entry.enumeration("tx", true, STATUSES),
        });
        entry.done();
    }
    r.done();
    Some(result)
}

fn rpc_hook(o: &Object<'_>, key: &str) -> Option<RpcIoHook> {
    let h = o.object(key, true)?;
    let hook = h.string("hook", true);
    let dispatch_before_hook = h.string("dispatch_before_hook", true);
    check_hook_text(o, key, &hook, &dispatch_before_hook);
    h.done();
    Some(RpcIoHook {
        hook,
        dispatch_before_hook,
    })
}

fn check_hook_text(o: &Object<'_>, direction: &str, hook: &str, dispatch: &str) {
    for (field, text) in [("hook", hook), ("dispatch_before_hook", dispatch)] {
        if text.chars().count() > 256 {
            o.fail(
                &format!("{direction}.{field}"),
                format_args!("want at most 256 characters"),
            );
        }
    }
}

pub(super) fn waggle_io(o: &Object<'_>) -> Option<WaggleIo> {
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
