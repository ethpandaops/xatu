use std::{
    net::IpAddr,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, SystemTime},
};

use anyhow::{Result, anyhow, bail};
use prometheus::CounterVec;
use serde::{Deserialize, Serialize};
use xatu_common::{
    output::{self, Sink},
    processor::ShippingMethod,
};
use xatu_proto::{
    Timestamp,
    xatu::{
        ClientMeta, DecoratedEvent, Meta, ServerMeta,
        server_meta::{Client, Event as ServerEvent, Geo},
    },
};

use crate::{
    auth::{Authorization, AuthorizationConfig, Group, User},
    events::{self, Verdict},
    geoip::{self, Precision, Provider},
    store::Cache,
};

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub enabled: bool,
    pub outputs: Vec<output::Config>,
    pub authorization: AuthorizationConfig,
    pub client_name_salt: String,
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        if self.outputs.is_empty() {
            bail!("no outputs configured");
        }
        self.authorization
            .validate()
            .map_err(|e| anyhow!("authorization config is invalid: {e}"))?;
        if self.client_name_salt.is_empty() {
            bail!("clientNameSalt is required");
        }
        Ok(())
    }
}

fn log_context(module: &'static str) -> tracing::Span {
    xatu_common::log_context!("server/module" = module, component = "pipeline")
}

struct Metrics {
    events: CounterVec,
    from_user: CounterVec,
}

static METRICS: LazyLock<Metrics> = LazyLock::new(|| Metrics {
    events: xatu_common::metrics::counter_vec(
        "xatu_server_event_ingester_decorated_events_received_total",
        "Total number of decorated events received",
        &["event", "group"],
    ),
    from_user: xatu_common::metrics::counter_vec(
        "xatu_server_event_ingester_decorated_events_from_user_total",
        "Total number of decorated events from user",
        &["user", "group"],
    ),
});

/// Shared clock drift (nanoseconds) applied to server receive timestamps.
pub type ClockDrift = Arc<AtomicI64>;

/// Where a request came from, as seen by the transport.
#[derive(Debug, Clone, Default)]
pub struct Origin {
    pub real_ip: Option<String>,
    pub forwarded_for: Option<String>,
    pub peer: Option<IpAddr>,
}

pub struct Identity {
    pub user: Arc<User>,
    pub group: Arc<Group>,
}

/// Block cache keys a request claimed and has not stored yet.
struct Claims {
    cache: Arc<Cache>,
    keys: Vec<String>,
}

async fn release(cache: &Cache, keys: &mut Vec<String>) {
    while let Some(key) = keys.last() {
        if let Err(e) = cache.delete(key).await {
            tracing::error!(error = %e, key, "failed to release block claim");
        }
        keys.pop();
    }
}

impl Drop for Claims {
    fn drop(&mut self) {
        if self.keys.is_empty() {
            return;
        }
        let (cache, mut keys) = (self.cache.clone(), std::mem::take(&mut self.keys));
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(xatu_common::logging::in_task_context(async move {
                release(&cache, &mut keys).await;
            }));
        }
    }
}

/// The authorization, decoration and sink fan-out shared by the gRPC and HTTP ingesters.
pub struct Pipeline {
    module: &'static str,
    auth: Authorization,
    sinks: Vec<Arc<dyn Sink>>,
    salt: String,
    drift: ClockDrift,
    geo: Option<Arc<Provider>>,
    cache: Arc<Cache>,
}

#[derive(Debug)]
pub enum AuthError {
    Missing,
    Failed(String),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => write!(f, "no authorization header provided"),
            Self::Failed(e) => write!(f, "{e}"),
        }
    }
}

impl Pipeline {
    /// `module` is the `server/module` log field of the pipeline's sinks.
    pub fn new(
        module: &'static str,
        config: &Config,
        drift: ClockDrift,
        geo: Option<Arc<Provider>>,
        cache: Arc<Cache>,
    ) -> Result<Self> {
        let auth = Authorization::new(&config.authorization)
            .map_err(|e| anyhow!("failed to create authorization: {e}"))?;
        let sinks = log_context(module)
            .in_scope(|| output::new_sinks(&config.outputs, ShippingMethod::Sync))
            .map_err(|e| anyhow!("failed to create sinks: {e}"))?;
        Ok(Self {
            module,
            auth,
            sinks,
            salt: config.client_name_salt.clone(),
            drift,
            geo,
            cache,
        })
    }

    pub async fn start(&self) -> Result<()> {
        use tracing::Instrument as _;
        self.auth
            .start()
            .map_err(|e| anyhow!("failed to start authorization: {e}"))?;
        for s in &self.sinks {
            s.start()
                .instrument(log_context(self.module))
                .await
                .map_err(|e| anyhow!("failed to start sink {}: {e}", s.name()))?;
        }
        Ok(())
    }

    /// Stops every sink, even when one fails to stop, and returns their errors joined.
    pub async fn stop(&self) -> Result<()> {
        use tracing::Instrument as _;
        let mut errs = Vec::new();
        for s in &self.sinks {
            if let Err(e) = s.stop().instrument(log_context(self.module)).await {
                errs.push(format!("failed to stop sink {}: {e}", s.name()));
            }
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(anyhow!(errs.join("\n")))
        }
    }

    /// Resolves the caller from an `Authorization` header when authorization is enabled.
    pub fn authenticate(&self, header: Option<&str>) -> Result<Option<Identity>, AuthError> {
        if !self.auth.enabled() {
            return Ok(None);
        }
        let Some(header) = header else {
            return Err(AuthError::Missing);
        };
        let username = self
            .auth
            .is_authorized(header)
            .map_err(|e| AuthError::Failed(format!("failed to authorize user: {e}")))?;
        if username.is_empty() {
            return Err(AuthError::Failed("unauthorized".into()));
        }
        let (user, group) = self
            .auth
            .user_and_group(&username)
            .map_err(|e| AuthError::Failed(format!("failed to get user and group: {e}")))?;
        Ok(Some(Identity { user, group }))
    }

    fn client_ip(&self, module: &str, origin: &Origin, group: Option<&Group>) -> (String, Option<Geo>) {
        let mut ip = origin.real_ip.clone().unwrap_or_default();
        if let Some(f) = &origin.forwarded_for {
            ip.clone_from(f);
        }
        if ip.is_empty()
            && let Some(peer) = origin.peer
        {
            ip = peer.to_canonical().to_string();
        }
        if ip.is_empty() {
            return (ip, None);
        }
        let ip = ip.split(',').next().unwrap_or_default().trim().to_string();
        let Some(parsed) = geoip::parse_ip(&ip) else {
            return (String::new(), None);
        };
        let Some(provider) = &self.geo else {
            return (ip, None);
        };
        let precision = group.map_or(Precision::Full, |g| g.precision);
        match provider.lookup_ip(parsed, precision) {
            Ok(r) => {
                let geo = r.to_geo(group.is_some_and(|g| g.include_asn));
                (ip, Some(geo))
            }
            Err(e) => {
                tracing::warn!("server/module" = module, ip = %ip, error = %e, "failed to lookup geoip data");
                (ip, None)
            }
        }
    }

    async fn decorate(
        &self,
        module: &str,
        events: Vec<DecoratedEvent>,
        identity: Option<&Identity>,
        origin: &Origin,
        claims: &mut Claims,
    ) -> Result<Vec<DecoratedEvent>> {
        let group = identity.map(|i| &*i.group);
        let user = identity.map(|i| &*i.user);
        let group_name = group.map_or("unknown", |g| g.name.as_str());
        let username = user.map_or("unknown", |u| u.username.as_str());

        let mut events = events;
        if let Some(u) = user {
            events = u
                .apply_filter(events)
                .map_err(|e| anyhow!("failed to filter events: {e}"))?;
        }
        if let Some(g) = group {
            events = g
                .apply_filter(events)
                .map_err(|e| anyhow!("failed to filter events: {e}"))?;
            g.redact(&mut events)
                .map_err(|e| anyhow!("failed to apply group redacter: {e}"))?;
        }

        let drift = self.drift.load(Ordering::Relaxed);
        let now = if drift >= 0 {
            SystemTime::now() + Duration::from_nanos(drift as u64)
        } else {
            SystemTime::now() - Duration::from_nanos(drift.unsigned_abs())
        };
        let received = Timestamp::from(now);
        let (ip, geo) = self.client_ip(module, origin, group);

        let mut out = Vec::with_capacity(events.len());
        let mut per_event: Vec<(std::borrow::Cow<'static, str>, u64)> = Vec::new();
        for mut ev in events {
            let Some(event) = ev.event.as_ref() else {
                continue;
            };
            let name = events::event_name(event);
            if ev.meta.is_none() {
                ev.meta = Some(Meta::default());
            }
            if let Err(e) = events::validate(&name, &ev) {
                tracing::warn!("server/module" = module, event = %name, error = %e, "failed to validate event");
                return Err(anyhow!("{e}"));
            }
            match events::filter(&ev, &self.cache).await {
                Verdict::Drop => {
                    tracing::debug!("server/module" = module, event = %name, "event filtered");
                    continue;
                }
                Verdict::KeepClaimed(key) => claims.keys.push(key),
                Verdict::Keep => {}
            }
            match per_event.iter_mut().find(|(n, _)| *n == name) {
                Some((_, c)) => *c += 1,
                None => per_event.push((name, 1)),
            }

            let mut meta = ServerMeta {
                event: Some(ServerEvent {
                    received_date_time: Some(received),
                }),
                client: Some(Client {
                    ip: ip.clone(),
                    geo: geo.clone(),
                    group: String::new(),
                    user: String::new(),
                }),
                additional_data: None,
            };
            if let Some(g) = group {
                if let Some(c) = meta.client.as_mut() {
                    c.group.clone_from(&g.name);
                }
                if user.is_some() {
                    let m = ev.meta.get_or_insert_with(Meta::default);
                    let client = m.client.get_or_insert_with(ClientMeta::default);
                    client.name = g.compute_client_name(username, &self.salt, &client.name);
                }
            }
            if user.is_some()
                && let Some(c) = meta.client.as_mut()
            {
                c.user = username.to_string();
            }
            events::append_server_meta(&mut ev, &mut meta, self.geo.as_deref());
            if let Some(m) = ev.meta.as_mut() {
                m.server = Some(meta);
            }
            out.push(ev);
        }

        for (name, count) in &per_event {
            METRICS
                .events
                .with_label_values(&[name.as_ref(), group_name])
                .inc_by(*count as f64);
        }
        if !out.is_empty() {
            METRICS
                .from_user
                .with_label_values(&[username, group_name])
                .inc_by(out.len() as f64);
        }
        if let Some(g) = group {
            g.redact(&mut out)
                .map_err(|e| anyhow!("failed to apply group redacter: {e}"))?;
        }
        Ok(out)
    }

    /// Filters, decorates and ships events to every sink; returns how many were accepted.
    /// When they are not all shipped, the blocks among them are not remembered as seen.
    /// `module` is the `server/module` log field of the transport that received them.
    pub async fn process_and_send(
        &self,
        module: &str,
        events: Vec<DecoratedEvent>,
        identity: Option<&Identity>,
        origin: &Origin,
    ) -> Result<u64> {
        let mut claims = Claims {
            cache: self.cache.clone(),
            keys: Vec::new(),
        };
        let res = self.send(module, events, identity, origin, &mut claims).await;
        if res.is_ok() {
            claims.keys.clear();
        } else {
            release(&self.cache, &mut claims.keys).await;
        }
        res
    }

    async fn send(
        &self,
        module: &str,
        events: Vec<DecoratedEvent>,
        identity: Option<&Identity>,
        origin: &Origin,
        claims: &mut Claims,
    ) -> Result<u64> {
        let decorated = self
            .decorate(module, events, identity, origin, claims)
            .await
            .map_err(|e| anyhow!("failed to process events: {e}"))?;
        let count = decorated.len() as u64;
        let shared: Vec<output::Event> = decorated.into_iter().map(Arc::new).collect();
        for s in &self.sinks {
            s.handle_new_decorated_events(shared.clone())
                .await
                .map_err(|e| anyhow!("failed to send events to sink {}: {e}", s.name()))?;
        }
        Ok(count)
    }
}
