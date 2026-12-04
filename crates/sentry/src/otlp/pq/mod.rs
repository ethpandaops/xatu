//! Converts `pq.*` client telemetry events (wire 0.4 to 0.6) from
//! OTLP log records into typed Xatu events.

mod events;
mod types;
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

macro_rules! converter {
    ($name:literal, $variant:ident, $decode:path) => {
        Converter {
            event_name: $name,
            schema_version: SCHEMA_VERSION_04,
            convert: |r, e| convert($name, Name::$variant, r, e, |o, r| Data::$variant($decode(o, r))),
        }
    };
}

/// The supported PQ event and version pairs.
pub(super) fn converters() -> Vec<Converter> {
    let wire04 = [
        converter!("pq.context", OtelPqContext, events::context),
        converter!(
            "pq.aggregate_received",
            OtelPqAggregateReceived,
            events::aggregate_received
        ),
        converter!(
            "pq.aggregate_processed",
            OtelPqAggregateProcessed,
            events::aggregate_processed
        ),
        converter!(
            "pq.aggregate_published",
            OtelPqAggregatePublished,
            events::aggregate_published
        ),
        converter!(
            "pq.validation_batch",
            OtelPqValidationBatch,
            events::validation_batch
        ),
        converter!(
            "pq.operation_admitted",
            OtelPqOperationAdmitted,
            events::operation_admitted
        ),
        converter!(
            "pq.operation_completed",
            OtelPqOperationCompleted,
            events::operation_completed
        ),
        converter!("pq.duty_scheduled", OtelPqDutyScheduled, events::duty_scheduled),
        converter!("pq.duty_completed", OtelPqDutyCompleted, events::duty_completed),
        converter!(
            "pq.aggregate_traffic",
            OtelPqAggregateTraffic,
            events::aggregate_traffic
        ),
    ];
    let wire05 = wire04
        .iter()
        .filter(|c| c.event_name != "pq.aggregate_published")
        .map(|c| Converter {
            schema_version: SCHEMA_VERSION_05,
            ..*c
        });
    let publication = Converter {
        schema_version: SCHEMA_VERSION_05,
        ..converter!(
            "pq.aggregate_publication",
            OtelPqAggregatePublication,
            wire05::aggregate_publication
        )
    };
    let wire06 = wire05
        .clone()
        .chain([
            publication,
            converter!(
                "pq.aggregate_receive_incomplete",
                OtelPqAggregateReceiveIncomplete,
                wire06::aggregate_receive_incomplete
            ),
        ])
        .map(|c| Converter {
            schema_version: SCHEMA_VERSION_06,
            ..c
        });
    wire04
        .iter()
        .copied()
        .chain(wire05)
        .chain([publication])
        .chain(wire06)
        .collect()
}

fn convert(
    name: &str,
    event_name: Name,
    r: &Record<'_>,
    e: &mut DecoratedEvent,
    decode: impl FnOnce(&Object<'_>, &Record<'_>) -> Data,
) -> Result<(), String> {
    let d = Decoder::with_strict_integers(r.envelope.schema_version == SCHEMA_VERSION_06);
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
