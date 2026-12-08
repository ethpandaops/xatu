//! Converts `eth.cl.*` client telemetry events (wire 0.4 to 0.6)
//! from OTLP log records into typed Xatu events.

mod bandwidth;
mod events;
mod object_bandwidth;
mod protocol_bandwidth;
mod votes;
mod wire05;
mod wire06;

use opentelemetry_proto::tonic::common::v1::AnyValue;
use xatu_proto::xatu::{DecoratedEvent, decorated_event::Data, event::Name};

use super::{
    Converter,
    decode::{Decoder, Object, quote},
    record::{ERROR_TYPE_ATTRIBUTE, Record, SCHEMA_VERSION_06},
};

/// Uses explicit publication targets and abandonment cutoffs.
pub(crate) const SCHEMA_VERSION_04: &str = "eth.telemetry/0.4";
/// Renames `object_published` to `object_publication`, separates submission,
/// admission and closure, and moves readiness to native stages.
pub(crate) const SCHEMA_VERSION_05: &str = "eth.telemetry/0.5";

const OBJECT_PREFIX: &str = "eth.cl.";
const TRAFFIC_PREFIX: &str = "eth.cl.traffic.";
const PQ_PREFIX: &str = "pq.";

macro_rules! converters {
    ($name:literal, $prefix:expr, $variant:ident, $($decode:path => [$($version:ident),+]),+ $(,)?) => {
        [$(
            $(Converter {
                event_name: $name,
                schema_version: $version,
                convert: |r, e| convert($name, $prefix, Name::$variant, r, e, |o, r| {
                        let (data, error_type) = $decode(o, r);
                        (Data::$variant(data), error_type)
                    }),
            },)+
        )+]
    };
}

/// The supported CL and traffic event and version pairs.
pub(super) fn converters() -> Vec<Converter> {
    let by_event: &[&[Converter]] = &[
        &converters!(
            "eth.cl.context",
            OBJECT_PREFIX, OtelClContext,
            events::context => [SCHEMA_VERSION_04, SCHEMA_VERSION_05, SCHEMA_VERSION_06],
        ),
        &converters!(
            "eth.cl.object_published",
            OBJECT_PREFIX, OtelClObjectPublished,
            events::object_published => [SCHEMA_VERSION_04],
        ),
        &converters!(
            "eth.cl.object_publication",
            OBJECT_PREFIX, OtelClObjectPublication,
            wire05::object_publication => [SCHEMA_VERSION_05, SCHEMA_VERSION_06],
        ),
        &converters!(
            "eth.cl.object_received",
            OBJECT_PREFIX, OtelClObjectReceived,
            events::object_received => [SCHEMA_VERSION_04, SCHEMA_VERSION_05, SCHEMA_VERSION_06],
        ),
        &converters!(
            "eth.cl.attestation_subscription",
            OBJECT_PREFIX, OtelClAttestationSubscription,
            votes::attestation_subscription => [SCHEMA_VERSION_06],
        ),
        &converters!(
            "eth.cl.object_processed",
            OBJECT_PREFIX, OtelClObjectProcessed,
            events::object_processed => [SCHEMA_VERSION_04, SCHEMA_VERSION_05, SCHEMA_VERSION_06],
        ),
        &converters!(
            "eth.cl.object_stage",
            OBJECT_PREFIX, OtelClObjectStage,
            events::object_stage => [SCHEMA_VERSION_04, SCHEMA_VERSION_05, SCHEMA_VERSION_06],
        ),
        &converters!(
            "eth.cl.traffic_context",
            TRAFFIC_PREFIX, OtelClTrafficContext,
            events::traffic_context => [SCHEMA_VERSION_04],
            wire05::traffic_context => [SCHEMA_VERSION_05],
            wire06::traffic_context => [SCHEMA_VERSION_06],
        ),
        &converters!(
            "eth.cl.traffic_object_bytes",
            TRAFFIC_PREFIX, OtelClTrafficObjectBytes,
            object_bandwidth::convert => [SCHEMA_VERSION_06],
        ),
    ];
    by_event
        .iter()
        .flat_map(|entries| entries.iter().copied())
        .collect()
}

fn convert(
    name: &str,
    prefix: &str,
    event_name: Name,
    r: &Record<'_>,
    e: &mut DecoratedEvent,
    decode: impl FnOnce(&Object<'_>, &Record<'_>) -> (Data, String),
) -> Result<(), String> {
    let d = Decoder::with_strict_values(r.envelope.schema_version == SCHEMA_VERSION_06);
    let (attrs, error_type) = payload_attributes(&d, r, prefix);
    let payload = d.object("cl".into(), attrs);
    let (data, want_error_type) = decode(&payload, r);
    payload.done();
    if d.err().is_none() && error_type != want_error_type {
        d.fail(
            ERROR_TYPE_ATTRIBUTE,
            format_args!(
                "{} does not match the outcome, want {}",
                quote(&error_type),
                quote(&want_error_type)
            ),
        );
    }
    if let Some(err) = d.err() {
        return Err(format!("{name}: {err}"));
    }
    if let Some(event) = e.event.as_mut() {
        event.name = event_name as i32;
    }
    e.data = Some(data);
    Ok(())
}

/// The attributes in `prefix` with the prefix removed, and the `error.type`
/// attribute. `eth.cl.*` attributes outside `prefix` and `pq.*` attributes fail.
fn payload_attributes<'a>(
    d: &Decoder,
    r: &Record<'a>,
    prefix: &str,
) -> (Vec<(&'a str, Option<&'a AnyValue>)>, String) {
    let mut kvs = Vec::new();
    let mut error_type = String::new();
    for kv in &r.attributes {
        let key = kv.key.as_str();
        if key == ERROR_TYPE_ATTRIBUTE {
            error_type = d.string_value(key, kv.value.as_ref());
        } else if key.starts_with(PQ_PREFIX) {
            d.fail(key, format_args!("pq attribute on an eth.cl record"));
        } else if let Some(rest) = key.strip_prefix(prefix)
            && (prefix == TRAFFIC_PREFIX || !key.starts_with(TRAFFIC_PREFIX))
        {
            kvs.push((rest, kv.value.as_ref()));
        } else if key.starts_with(OBJECT_PREFIX) {
            d.fail(
                key,
                format_args!("attribute outside the {prefix}* namespace of this event"),
            );
        }
    }
    (kvs, error_type)
}

/// The `error.type` an outcome requires, or "" when it must be absent.
fn error_type(outcome: &str, reason: &str, failures: &[&str]) -> String {
    if failures.contains(&outcome) {
        if !reason.is_empty() && reason != "none" {
            return reason.to_string();
        }
        return outcome.to_string();
    }
    String::new()
}
