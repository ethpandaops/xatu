use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use prometheus::{Counter, Histogram};

use xatu_proto::xatu::{DecoratedEvent, event::Name};

use crate::route::{Route, unsupported_reason};
use crate::telemetry::{LogSampler, Metrics};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Delivered,
    Errored,
    Rejected,
}

pub struct Outcome {
    pub tables: Vec<&'static str>,
    pub status: Status,
}

struct EventRoute {
    route: Arc<dyn Route>,
    routed: OnceLock<Counter>,
}

#[derive(Default)]
struct EventRoutes {
    routes: Vec<EventRoute>,
    lag: OnceLock<Histogram>,
}

pub struct Engine {
    routes_by_event: HashMap<Name, EventRoutes>,
    disabled: HashSet<Name>,
    metrics: Option<Arc<Metrics>>,
    sampler: LogSampler,
}

pub fn event_name(event: &DecoratedEvent) -> Name {
    event
        .event
        .as_ref()
        .and_then(|e| Name::try_from(e.name).ok())
        .unwrap_or(Name::BeaconApiEthV1EventsUnknown)
}

pub fn event_name_str(event: &DecoratedEvent) -> String {
    match event.event.as_ref() {
        Some(e) => {
            Name::try_from(e.name).map_or_else(|_| e.name.to_string(), |n| n.as_str_name().to_string())
        }
        None => Name::BeaconApiEthV1EventsUnknown.as_str_name().to_string(),
    }
}

impl Engine {
    pub fn new(routes: &[Arc<dyn Route>], disabled: &[Name], metrics: Option<Arc<Metrics>>) -> Self {
        let disabled: HashSet<Name> = disabled.iter().copied().collect();
        let mut routes_by_event: HashMap<Name, EventRoutes> = HashMap::new();
        for route in routes {
            for name in route.event_names() {
                if disabled.contains(name) {
                    continue;
                }
                routes_by_event.entry(*name).or_default().routes.push(EventRoute {
                    route: route.clone(),
                    routed: OnceLock::new(),
                });
            }
        }
        tracing::info!(
            registered_events = routes_by_event.len(),
            disabled_events = disabled.len(),
            "Routing engine initialized"
        );
        Self {
            routes_by_event,
            disabled,
            metrics,
            sampler: LogSampler::new(Duration::from_secs(30)),
        }
    }

    pub fn route(&self, event: &DecoratedEvent) -> Outcome {
        let Some(ev) = event.event.as_ref() else {
            return Outcome {
                tables: Vec::new(),
                status: Status::Rejected,
            };
        };
        let name = Name::try_from(ev.name).unwrap_or(Name::BeaconApiEthV1EventsUnknown);
        let name_str = name.as_str_name();
        if self.disabled.contains(&name) {
            if let Some(m) = &self.metrics {
                m.messages_dropped
                    .with_label_values(&[name_str, "disabled"])
                    .inc();
            }
            return Outcome {
                tables: Vec::new(),
                status: Status::Delivered,
            };
        }
        let Some(routes) = self.routes_by_event.get(&name) else {
            if let Some(reason) = unsupported_reason(name) {
                if let Some(m) = &self.metrics {
                    m.messages_dropped
                        .with_label_values(&[name_str, "no_flattener"])
                        .inc();
                }
                let (ok, suppressed) = self.sampler.allow(&format!("drop:{name_str}"));
                if ok {
                    let suppressed = (suppressed > 0).then_some(suppressed);
                    tracing::debug!(
                        event_name = name_str,
                        reason,
                        suppressed,
                        "No route registered for intentionally unsupported event — dropping"
                    );
                }
                return Outcome {
                    tables: Vec::new(),
                    status: Status::Delivered,
                };
            }
            if let Some(m) = &self.metrics {
                m.messages_dropped
                    .with_label_values(&[name_str, "no_route_nack"])
                    .inc();
            }
            let (ok, suppressed) = self.sampler.allow(name_str);
            if ok {
                let suppressed = (suppressed > 0).then_some(suppressed);
                tracing::warn!(
                    event_name = name_str,
                    suppressed,
                    "No route registered for event — messages will be NAK'd until a matching route is deployed"
                );
            }
            return Outcome {
                tables: Vec::new(),
                status: Status::Errored,
            };
        };
        let mut tables = Vec::with_capacity(routes.routes.len());
        for r in &routes.routes {
            if !r.route.should_process(event) {
                if let Some(m) = &self.metrics {
                    m.messages_dropped
                        .with_label_values(&[name_str, "filtered"])
                        .inc();
                }
                continue;
            }
            tables.push(r.route.table_name());
            if let Some(m) = &self.metrics {
                r.routed
                    .get_or_init(|| {
                        m.messages_routed
                            .with_label_values(&[name_str, r.route.table_name()])
                    })
                    .inc();
            }
        }
        if let Some(m) = &self.metrics
            && let Some(ts) = ev.date_time.as_ref()
        {
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default();
            let event_secs = ts.seconds as f64 + f64::from(ts.nanos) / 1e9;
            let lag = now.as_secs_f64() - event_secs;
            if lag >= 0.0 {
                routes
                    .lag
                    .get_or_init(|| m.event_lag.with_label_values(&[name_str]))
                    .observe(lag);
            }
        }
        Outcome {
            tables,
            status: Status::Delivered,
        }
    }
}

#[cfg(test)]
mod tests {
    use xatu_proto::xatu::Event;

    use super::*;

    #[test]
    fn disabled_events_are_delivered_without_tables() {
        let routes: Vec<Arc<dyn Route>> = crate::route::all().into_iter().map(Arc::from).collect();
        let engine = Engine::new(&routes, &[Name::BeaconApiEthV1EventsHeadV2], None);
        let event = DecoratedEvent {
            event: Some(Event {
                name: Name::BeaconApiEthV1EventsHeadV2.into(),
                ..Event::default()
            }),
            ..DecoratedEvent::default()
        };

        let outcome = engine.route(&event);

        assert_eq!(outcome.status, Status::Delivered);
        assert_eq!(outcome.tables, Vec::<&str>::new());
    }
}
