use opentelemetry_proto::tonic::{
    common::v1::{KeyValue, any_value::Value},
    logs::v1::LogRecord,
    resource::v1::Resource,
};
use prost::Message as _;
use sha2::{Digest as _, Sha256};
use xatu_proto::xatu::telemetry::Envelope;

use super::decode::{Decoder, is_uuid, key_values, quote};

pub(super) const SCHEMA_VERSION_06: &str = "eth.telemetry/0.6";

pub(crate) const ATTRIBUTE_NODE_ID: &str = "eth.node.id";
pub(crate) const ATTRIBUTE_SERVICE_NAME: &str = "service.name";
pub(crate) const ATTRIBUTE_PROCESS_ID: &str = "service.instance.id";
const ATTRIBUTE_SCHEMA_VERSION: &str = "eth.telemetry.schema_version";
const ATTRIBUTE_EVENT_SEQ: &str = "eth.telemetry.event_seq";
const ATTRIBUTE_CONTEXT_ID: &str = "eth.telemetry.context_id";
const ATTRIBUTE_MODE: &str = "eth.telemetry.mode";
const ENVELOPE_ATTRIBUTE_PREFIX: &str = "eth.telemetry.";
pub(super) const ORBIT_PREFIX: &str = "eth.orbit.";
pub(super) const ERROR_TYPE_ATTRIBUTE: &str = "error.type";

/// One OTLP log record carrying a client telemetry event.
pub(crate) struct Record<'a> {
    /// The record timestamp, the source event time, in nanoseconds since the Unix epoch.
    pub(crate) time_ns: i64,
    /// The event's identity from its resource and `eth.telemetry.*` attributes.
    pub(crate) envelope: Envelope,
    /// The log attributes outside `eth.telemetry.*`, which carry the payload in
    /// the family's own namespace.
    pub(crate) attributes: Vec<&'a KeyValue>,
}

pub(crate) fn schema_version(record: &LogRecord) -> &str {
    record
        .attributes
        .iter()
        .find(|kv| kv.key == ATTRIBUTE_SCHEMA_VERSION)
        .map_or("", |kv| match kv.value.as_ref().and_then(|v| v.value.as_ref()) {
            Some(Value::StringValue(s)) => s.as_str(),
            _ => "",
        })
}

pub(crate) fn new_record<'a>(
    resource: Option<&'a Resource>,
    record: &'a LogRecord,
) -> Result<Record<'a>, String> {
    if let Some(body) = &record.body
        && !matches!(body.value, Some(Value::StringValue(_)))
    {
        return Err("body must be absent or a display string".into());
    }
    let ns = record.time_unix_nano;
    if ns == 0 || ns > i64::MAX as u64 {
        return Err("timestamp is missing or out of range".into());
    }

    let d = Decoder::with_strict_values(schema_version(record) == SCHEMA_VERSION_06);
    let res = d.object(
        "resource".into(),
        key_values(resource.map_or(&[][..], |r| &r.attributes)),
    );
    let mut envelope = Envelope {
        node_id: res.string(ATTRIBUTE_NODE_ID, true),
        service_name: res.string(ATTRIBUTE_SERVICE_NAME, true),
        process_id: res.string(ATTRIBUTE_PROCESS_ID, true),
        ..Default::default()
    };
    if !envelope.process_id.is_empty() && !is_uuid(&envelope.process_id) {
        res.fail(
            ATTRIBUTE_PROCESS_ID,
            format_args!("{} is not a UUID", quote(&envelope.process_id)),
        );
    }

    let attrs = d.object("attributes".into(), key_values(&record.attributes));
    envelope.schema_version = attrs.string(ATTRIBUTE_SCHEMA_VERSION, true);
    envelope.event_seq = attrs.uint(ATTRIBUTE_EVENT_SEQ, true, 0);
    envelope.context_id = attrs.string(ATTRIBUTE_CONTEXT_ID, true);
    envelope.mode = attrs.enumeration(ATTRIBUTE_MODE, true, &["production", "experiment", "replay"]);

    let mut payload = Vec::with_capacity(record.attributes.len());
    for kv in &record.attributes {
        if envelope.schema_version == SCHEMA_VERSION_06
            && kv.key.starts_with(ORBIT_PREFIX)
            && !record.event_name.starts_with(ORBIT_PREFIX)
        {
            attrs.fail(
                &kv.key,
                format_args!("Orbit attribute on a different event family"),
            );
        } else if !kv.key.starts_with(ENVELOPE_ATTRIBUTE_PREFIX) {
            payload.push(kv);
        } else if !attrs.is_used(&kv.key) {
            attrs.fail(&kv.key, format_args!("unknown envelope attribute"));
        }
    }

    if let Some(err) = d.err() {
        return Err(err);
    }
    if envelope.schema_version == SCHEMA_VERSION_06 {
        envelope.record_digest = record_digest(record);
    }
    Ok(Record {
        time_ns: ns as i64,
        envelope,
        attributes: payload,
    })
}

fn record_digest(record: &LogRecord) -> String {
    let prefix = match record.event_name.as_str() {
        "eth.cl.traffic_context" | "eth.cl.traffic_object_bytes" => "eth.cl.traffic.",
        event if event.starts_with("eth.cl.") => "eth.cl.",
        event if event.starts_with(ORBIT_PREFIX) => ORBIT_PREFIX,
        _ => "pq.",
    };
    let mut attributes: Vec<_> = record
        .attributes
        .iter()
        .filter(|attr| {
            attr.key.starts_with(prefix)
                || attr.key.starts_with(ENVELOPE_ATTRIBUTE_PREFIX)
                || attr.key == ERROR_TYPE_ATTRIBUTE
        })
        .cloned()
        .collect();
    sort_map(&mut attributes);
    let core = LogRecord {
        event_name: record.event_name.clone(),
        time_unix_nano: record.time_unix_nano,
        attributes,
        ..Default::default()
    };
    hex::encode(Sha256::digest(core.encode_to_vec()))
}

fn sort_map(attributes: &mut [KeyValue]) {
    attributes.sort_unstable_by(|a, b| a.key.cmp(&b.key));
    for attr in attributes {
        if let Some(value) = attr.value.as_mut().and_then(|v| v.value.as_mut()) {
            sort_nested_maps(value);
        }
    }
}

fn sort_nested_maps(value: &mut Value) {
    match value {
        Value::KvlistValue(map) => sort_map(&mut map.values),
        Value::ArrayValue(array) => {
            for value in array.values.iter_mut().filter_map(|v| v.value.as_mut()) {
                sort_nested_maps(value);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use opentelemetry_proto::tonic::common::v1::AnyValue;

    use super::*;

    #[test]
    fn source_digest_distinguishes_error_types() {
        let record_with_error = |error: &str| LogRecord {
            event_name: "pq.operation_completed".into(),
            time_unix_nano: 1,
            attributes: vec![KeyValue {
                key: ERROR_TYPE_ATTRIBUTE.into(),
                value: Some(AnyValue {
                    value: Some(Value::StringValue(error.into())),
                }),
                ..Default::default()
            }],
            ..Default::default()
        };
        let original = record_with_error("backend_error");
        let conflict = record_with_error("dependency_timeout");
        assert_ne!(record_digest(&original), record_digest(&conflict));
    }
}
