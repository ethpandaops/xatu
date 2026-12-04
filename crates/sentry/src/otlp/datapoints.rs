use std::collections::HashMap;

use opentelemetry_proto::tonic::{
    common::v1::{KeyValue, any_value::Value},
    metrics::v1::{
        AggregationTemporality, DataPointFlags, Metric, NumberDataPoint, metric::Data, number_data_point,
    },
    resource::v1::Resource,
};
use xatu_proto::{
    pbjson_types::{DoubleValue, UInt64Value},
    xatu::{
        ClientMeta, DecoratedEvent,
        decorated_event::Data as EventData,
        event::Name,
        telemetry::metrics::{self, gauge, sum},
    },
};

use super::{
    bandwidth::{DIRECTION_ATTRIBUTE, RPC_IO_METRIC, RPC_METHOD_ATTRIBUTE, RPC_METHODS, STREAM_IO_METRIC},
    decode::float,
    new_event,
    record::{ATTRIBUTE_NODE_ID, ATTRIBUTE_PROCESS_ID, ATTRIBUTE_SERVICE_NAME},
};

const MAX_EXACT_FLOAT_INTEGER: i64 = 1 << 53;

/// The identity of a resource's metrics: node, service and process.
pub(crate) fn resource_identity(resource: Option<&Resource>) -> metrics::Metric {
    let mut m = metrics::Metric::default();
    for kv in resource.map_or(&[][..], |r| &r.attributes) {
        let value = match kv.value.as_ref().and_then(|v| v.value.as_ref()) {
            Some(Value::StringValue(s)) => s.clone(),
            _ => String::new(),
        };
        match kv.key.as_str() {
            ATTRIBUTE_NODE_ID => m.node_id = value,
            ATTRIBUTE_SERVICE_NAME => m.service_name = value,
            ATTRIBUTE_PROCESS_ID => m.process_id = value,
            _ => {}
        }
    }
    m
}

pub(crate) fn data_point_count(m: &Metric) -> usize {
    match &m.data {
        Some(Data::Sum(d)) => d.data_points.len(),
        Some(Data::Gauge(d)) => d.data_points.len(),
        Some(Data::Histogram(d)) => d.data_points.len(),
        Some(Data::ExponentialHistogram(d)) => d.data_points.len(),
        Some(Data::Summary(d)) => d.data_points.len(),
        None => 0,
    }
}

fn identity(
    resource: &metrics::Metric,
    scope: &str,
    m: &Metric,
    attributes: &[KeyValue],
    start: u64,
    time: u64,
    flags: u32,
) -> Result<metrics::Metric, String> {
    let attributes = attribute_strings(attributes)?;
    if time == 0 || time > i64::MAX as u64 || start > time {
        return Err("time is missing, out of range or before the start time".into());
    }
    Ok(metrics::Metric {
        node_id: resource.node_id.clone(),
        service_name: resource.service_name.clone(),
        process_id: resource.process_id.clone(),
        scope_name: scope.to_string(),
        name: m.name.clone(),
        unit: m.unit.clone(),
        attributes,
        start_time_unix_ns: Some(UInt64Value { value: start }),
        time_unix_ns: Some(UInt64Value { value: time }),
        flags,
    })
}

/// The event of data point `i` of metric `m`.
pub(crate) fn data_point_event(
    meta: &ClientMeta,
    resource: &metrics::Metric,
    scope: &str,
    metric: &Metric,
    index: usize,
) -> Result<DecoratedEvent, String> {
    let (m, i) = (metric, index);
    if resource.process_id.is_empty() {
        return Err(format!("resource has no {ATTRIBUTE_PROCESS_ID}"));
    }
    let p2p_bytes = matches!(m.name.as_str(), STREAM_IO_METRIC | RPC_IO_METRIC);
    if p2p_bytes && (m.unit != "By" || !matches!(m.data, Some(Data::Sum(_)))) {
        return Err("expected a byte Sum".into());
    }
    let (name, time, data) = match &m.data {
        Some(Data::Sum(d)) => {
            let p = &d.data_points[i];
            let metric = identity(
                resource,
                scope,
                m,
                &p.attributes,
                p.start_time_unix_nano,
                p.time_unix_nano,
                p.flags,
            )?;
            let aggregation_temporality = temporality(d.aggregation_temporality)?;
            let value = if p2p_bytes {
                if !d.is_monotonic || d.aggregation_temporality != AggregationTemporality::Cumulative as i32 {
                    return Err("expected a monotonic cumulative Sum".into());
                }
                p2p_byte_value(p, &metric)?
            } else {
                Some(match number_value(p)? {
                    Number::Int(int) => sum::Value::AsInt(int),
                    Number::Double(double) => sum::Value::AsDouble(double),
                })
            };
            let time = p.time_unix_nano;
            let sum = metrics::Sum {
                metric: Some(metric),
                value,
                aggregation_temporality,
                is_monotonic: d.is_monotonic,
            };
            (Name::OtelMetricsSum, time, EventData::OtelMetricsSum(sum))
        }
        Some(Data::Gauge(d)) => {
            let p = &d.data_points[i];
            let metric = identity(
                resource,
                scope,
                m,
                &p.attributes,
                p.start_time_unix_nano,
                p.time_unix_nano,
                p.flags,
            )?;
            let value = match number_value(p)? {
                Number::Int(int) => gauge::Value::AsInt(int),
                Number::Double(double) => gauge::Value::AsDouble(double),
            };
            let gauge = metrics::Gauge {
                metric: Some(metric),
                value: Some(value),
            };
            (
                Name::OtelMetricsGauge,
                p.time_unix_nano,
                EventData::OtelMetricsGauge(gauge),
            )
        }
        Some(Data::Histogram(d)) => {
            let p = &d.data_points[i];
            let metric = identity(
                resource,
                scope,
                m,
                &p.attributes,
                p.start_time_unix_nano,
                p.time_unix_nano,
                p.flags,
            )?;
            let aggregation_temporality = temporality(d.aggregation_temporality)?;
            if !p.bucket_counts.is_empty() && p.bucket_counts.len() != p.explicit_bounds.len() + 1 {
                return Err(format!(
                    "{} bucket counts for {} bounds",
                    p.bucket_counts.len(),
                    p.explicit_bounds.len()
                ));
            }
            let histogram = metrics::Histogram {
                metric: Some(metric),
                count: p.count,
                sum: p.sum.map(|value| DoubleValue { value }),
                min: p.min.map(|value| DoubleValue { value }),
                max: p.max.map(|value| DoubleValue { value }),
                bucket_counts: p.bucket_counts.clone(),
                explicit_bounds: p.explicit_bounds.clone(),
                aggregation_temporality,
            };
            (
                Name::OtelMetricsHistogram,
                p.time_unix_nano,
                EventData::OtelMetricsHistogram(histogram),
            )
        }
        Some(Data::ExponentialHistogram(_)) => {
            return Err("*v1.Metric_ExponentialHistogram data points are not supported".into());
        }
        Some(Data::Summary(_)) => return Err("*v1.Metric_Summary data points are not supported".into()),
        None => return Err("<nil> data points are not supported".into()),
    };
    let mut event = new_event(meta, time as i64);
    if let Some(e) = event.event.as_mut() {
        e.name = name as i32;
    }
    event.data = Some(data);
    Ok(event)
}

enum Number {
    Int(i64),
    Double(f64),
}

fn number_value(p: &NumberDataPoint) -> Result<Number, String> {
    match p.value {
        Some(number_data_point::Value::AsInt(n)) => {
            if !(-MAX_EXACT_FLOAT_INTEGER..=MAX_EXACT_FLOAT_INTEGER).contains(&n) {
                return Err(format!("integer {n} is beyond the exact Float64 range"));
            }
            Ok(Number::Int(n))
        }
        Some(number_data_point::Value::AsDouble(f)) => Ok(Number::Double(f)),
        None if p.flags & DataPointFlags::NoRecordedValueMask as u32 != 0 => Ok(Number::Double(0.0)),
        None => Err("data point has no value".into()),
    }
}

fn p2p_byte_value(point: &NumberDataPoint, metric: &metrics::Metric) -> Result<Option<sum::Value>, String> {
    if point.start_time_unix_nano == 0 {
        return Err("expected a positive counter start time".into());
    }

    let attrs = &metric.attributes;
    if !matches!(
        attrs.get(DIRECTION_ATTRIBUTE).map(String::as_str),
        Some("receive" | "transmit")
    ) {
        return Err(format!("expected receive or transmit in {DIRECTION_ATTRIBUTE}"));
    }
    if metric.name == RPC_IO_METRIC {
        if attrs.len() != 2
            || !attrs
                .get(RPC_METHOD_ATTRIBUTE)
                .is_some_and(|name| RPC_METHODS.contains(&name.as_str()))
        {
            return Err(format!(
                "expected only {DIRECTION_ATTRIBUTE} and a registered {RPC_METHOD_ATTRIBUTE}"
            ));
        }
    } else if attrs.len() != 1 {
        return Err(format!("expected only {DIRECTION_ATTRIBUTE}"));
    }

    if point.flags & DataPointFlags::NoRecordedValueMask as u32 != 0 {
        return Ok(None);
    }
    match point.value {
        Some(number_data_point::Value::AsInt(n)) if n >= 0 => Ok(Some(sum::Value::AsInt(n))),
        _ => Err("expected nonnegative integer bytes".into()),
    }
}

fn temporality(t: i32) -> Result<String, String> {
    match AggregationTemporality::try_from(t) {
        Ok(AggregationTemporality::Delta) => Ok("delta".into()),
        Ok(AggregationTemporality::Cumulative) => Ok("cumulative".into()),
        _ => Err("aggregation temporality is unspecified".into()),
    }
}

fn attribute_strings(kvs: &[KeyValue]) -> Result<HashMap<String, String>, String> {
    let mut attrs = HashMap::with_capacity(kvs.len());
    for kv in kvs {
        if attrs.contains_key(&kv.key) {
            return Err(format!("duplicate attribute {}", kv.key));
        }
        let value = match kv.value.as_ref().and_then(|v| v.value.as_ref()) {
            Some(Value::StringValue(s)) => s.clone(),
            Some(Value::IntValue(n)) => n.to_string(),
            Some(Value::DoubleValue(f)) => float(*f),
            Some(Value::BoolValue(b)) => b.to_string(),
            _ => {
                return Err(format!(
                    "attribute {} is not a string, integer, double or boolean",
                    kv.key
                ));
            }
        };
        attrs.insert(kv.key.clone(), value);
    }
    Ok(attrs)
}
