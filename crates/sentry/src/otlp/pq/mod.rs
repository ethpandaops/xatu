//! Converts `pq.*` client telemetry events (wire 0.4 to 0.6) from
//! OTLP log records into typed Xatu events.

mod events;
mod types;
mod wap;
mod wire05;
mod wire06;

use xatu_proto::xatu::{DecoratedEvent, decorated_event::Data, event::Name};

use super::{
    Converter,
    decode::{Decoder, Object},
    record::{Record, SCHEMA_VERSION_06},
};

/// Uses explicit publication targets and abandonment cutoffs.
pub(crate) const SCHEMA_VERSION_04: &str = "eth.telemetry/0.4";
/// Renames `aggregate_published` to `aggregate_publication` and separates
/// submission, admission, decision, pool resolution and closure.
pub(crate) const SCHEMA_VERSION_05: &str = "eth.telemetry/0.5";

const ATTRIBUTE_PREFIX: &str = "pq.";

macro_rules! converters {
    ($name:literal, $variant:ident, $($decode:path => [$($version:ident),+]),+ $(,)?) => {
        [$(
            $(Converter {
                event_name: $name,
                schema_version: $version,
                convert: |r, e| convert($name, Name::$variant, r, e, |o, r| Data::$variant($decode(o, r))),
            },)+
        )+]
    };
}

/// The supported PQ event and version pairs.
pub(super) fn converters() -> Vec<Converter> {
    let by_event: &[&[Converter]] = &[
        &converters!(
            "pq.context",
            OtelPqContext,
            events::context => [SCHEMA_VERSION_04, SCHEMA_VERSION_05],
            wire06::context => [SCHEMA_VERSION_06],
        ),
        &converters!(
            "pq.aggregate_received",
            OtelPqAggregateReceived,
            events::aggregate_received => [SCHEMA_VERSION_04, SCHEMA_VERSION_05],
            wire06::aggregate_received => [SCHEMA_VERSION_06],
        ),
        &converters!(
            "pq.aggregate_processed",
            OtelPqAggregateProcessed,
            events::aggregate_processed => [SCHEMA_VERSION_04],
            wire05::aggregate_processed => [SCHEMA_VERSION_05],
            wire06::aggregate_processed => [SCHEMA_VERSION_06],
        ),
        &converters!(
            "pq.aggregate_published",
            OtelPqAggregatePublished,
            events::aggregate_published => [SCHEMA_VERSION_04],
        ),
        &converters!(
            "pq.aggregate_publication",
            OtelPqAggregatePublication,
            wire05::aggregate_publication => [SCHEMA_VERSION_05],
            wire06::aggregate_publication => [SCHEMA_VERSION_06],
        ),
        &converters!(
            "pq.aggregate_receive_incomplete",
            OtelPqAggregateReceiveIncomplete,
            wire06::aggregate_receive_incomplete => [SCHEMA_VERSION_06],
        ),
        &converters!(
            "pq.wap_service",
            OtelPqWapService,
            wap::service => [SCHEMA_VERSION_06],
        ),
        &converters!(
            "pq.validation_batch",
            OtelPqValidationBatch,
            events::validation_batch => [SCHEMA_VERSION_04, SCHEMA_VERSION_05, SCHEMA_VERSION_06],
        ),
        &converters!(
            "pq.operation_admitted",
            OtelPqOperationAdmitted,
            events::operation_admitted => [SCHEMA_VERSION_04],
            wire05::operation_admitted => [SCHEMA_VERSION_05, SCHEMA_VERSION_06],
        ),
        &converters!(
            "pq.operation_completed",
            OtelPqOperationCompleted,
            events::operation_completed => [SCHEMA_VERSION_04],
            wire05::operation_completed => [SCHEMA_VERSION_05, SCHEMA_VERSION_06],
        ),
        &converters!(
            "pq.duty_scheduled",
            OtelPqDutyScheduled,
            events::duty_scheduled => [SCHEMA_VERSION_04, SCHEMA_VERSION_05, SCHEMA_VERSION_06],
        ),
        &converters!(
            "pq.duty_completed",
            OtelPqDutyCompleted,
            events::duty_completed => [SCHEMA_VERSION_04, SCHEMA_VERSION_05],
            wire06::duty_completed => [SCHEMA_VERSION_06],
        ),
        &converters!(
            "pq.aggregate_traffic",
            OtelPqAggregateTraffic,
            events::aggregate_traffic => [SCHEMA_VERSION_04, SCHEMA_VERSION_05, SCHEMA_VERSION_06],
        ),
    ];
    by_event
        .iter()
        .flat_map(|entries| entries.iter().copied())
        .collect()
}

fn convert(
    name: &str,
    event_name: Name,
    r: &Record<'_>,
    e: &mut DecoratedEvent,
    decode: impl FnOnce(&Object<'_>, &Record<'_>) -> Data,
) -> Result<(), String> {
    let d = Decoder::with_strict_values(r.envelope.schema_version == SCHEMA_VERSION_06);
    let payload = d.object(
        "pq".into(),
        r.attributes.iter().filter_map(|kv| {
            kv.key
                .strip_prefix(ATTRIBUTE_PREFIX)
                .map(|key| (key, kv.value.as_ref()))
        }),
    );
    let data = decode(&payload, r);
    payload.done();
    if r.envelope.schema_version == SCHEMA_VERSION_06 && d.err().is_none() {
        wire06::check_attributes(&d, r, &data);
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
