use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, LazyLock},
};

use anyhow::{Result, anyhow, bail};
use base64::Engine;
use prometheus::CounterVec;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use xatu_common::filter::{EventFilter, EventFilterConfig};
use xatu_proto::xatu::DecoratedEvent;

use crate::{geoip::Precision, redact::Redacter};

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default)]
pub struct AuthorizationConfig {
    pub enabled: bool,
    pub groups: BTreeMap<String, GroupConfig>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct GroupConfig {
    pub users: BTreeMap<String, UserConfig>,
    pub event_filter: Option<EventFilterConfig>,
    pub redacter: Option<RedacterConfig>,
    pub obscure_client_names: bool,
    pub precision: Option<Precision>,
    pub asn: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct RedacterConfig {
    pub field_paths: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct UserConfig {
    pub password: String,
    pub event_filter: Option<EventFilterConfig>,
}

impl AuthorizationConfig {
    pub fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        if self.groups.is_empty() {
            bail!("no groups configured");
        }
        for (name, group) in &self.groups {
            group
                .validate()
                .map_err(|e| anyhow!("group {name} is invalid: {e}"))?;
        }
        Ok(())
    }
}

impl GroupConfig {
    fn validate(&self) -> Result<()> {
        if self.users.is_empty() {
            bail!("no users configured");
        }
        if let Some(f) = &self.event_filter {
            f.validate()
                .map_err(|e| anyhow!("event filter is invalid: {e}"))?;
        }
        for (name, user) in &self.users {
            if user.password.is_empty() {
                bail!("user {name} is invalid: password is required");
            }
        }
        Ok(())
    }
}

static FIELDS_REDACTED: LazyLock<CounterVec> = LazyLock::new(|| {
    xatu_common::metrics::counter_vec(
        "xatu_server_event_ingester_group_fields_redacted_total",
        "Number of fields redacted",
        &["group", "path"],
    )
});

pub struct User {
    pub username: String,
    password: String,
    filter: Option<EventFilter>,
}

pub struct Group {
    pub name: String,
    users: BTreeMap<String, Arc<User>>,
    filter: Option<EventFilter>,
    redacter: Option<Redacter>,
    obscure_client_names: bool,
    pub precision: Precision,
    pub include_asn: bool,
}

fn apply_filter(filter: Option<&EventFilter>, events: Vec<DecoratedEvent>) -> Result<Vec<DecoratedEvent>> {
    let Some(filter) = filter else {
        return Ok(events);
    };
    let mut kept = Vec::with_capacity(events.len());
    for e in events {
        if !filter
            .should_be_dropped(&e)
            .map_err(|e| anyhow!("failed to apply event filter: {e}"))?
        {
            kept.push(e);
        }
    }
    Ok(kept)
}

impl User {
    pub fn apply_filter(&self, events: Vec<DecoratedEvent>) -> Result<Vec<DecoratedEvent>> {
        apply_filter(self.filter.as_ref(), events).map_err(|e| anyhow!("failed to apply user filter: {e}"))
    }

    fn password_matches(&self, password: &str) -> bool {
        self.password.as_bytes().ct_eq(password.as_bytes()).into()
    }
}

/// The hash input is `salt || client_name`; existing obscured client names
/// depend on that order.
pub fn hashed_client_name(group: &str, user: &str, salt: &str, client_name: &str) -> String {
    let mut h = Sha256::new();
    h.update(salt.as_bytes());
    h.update(client_name.as_bytes());
    let digest = hex::encode(h.finalize());
    format!("{group}/{user}/hashed-{}", &digest[..8])
}

impl Group {
    pub fn apply_filter(&self, events: Vec<DecoratedEvent>) -> Result<Vec<DecoratedEvent>> {
        apply_filter(self.filter.as_ref(), events).map_err(|e| anyhow!("failed to apply group filter: {e}"))
    }

    pub fn redact(&self, events: &mut [DecoratedEvent]) -> Result<()> {
        let Some(r) = &self.redacter else {
            return Ok(());
        };
        for e in events {
            for path in r.apply(e)? {
                FIELDS_REDACTED.with_label_values(&[&self.name, &path]).inc();
            }
        }
        Ok(())
    }

    pub fn compute_client_name(&self, user: &str, salt: &str, client_name: &str) -> String {
        if self.obscure_client_names {
            hashed_client_name(&self.name, user, salt, client_name)
        } else {
            format!("{}/{user}/{client_name}", self.name)
        }
    }
}

pub struct Authorization {
    enabled: bool,
    groups: Vec<Arc<Group>>,
}

const LOG_MODULE: &str = "event-ingester/auth";

fn json_list(v: &[String]) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

impl Authorization {
    pub fn new(config: &AuthorizationConfig) -> Result<Self> {
        config
            .validate()
            .map_err(|e| anyhow!("invalid authorization config: {e}"))?;
        let mut groups = Vec::new();
        for (name, c) in &config.groups {
            let mut users = BTreeMap::new();
            for (username, u) in &c.users {
                let filter = u
                    .event_filter
                    .as_ref()
                    .map(EventFilter::new)
                    .transpose()
                    .map_err(|e| {
                        anyhow!(
                            "failed to create group {name}: failed to create user {username}: failed to create event filter: {e}"
                        )
                    })?;
                users.insert(
                    username.clone(),
                    Arc::new(User {
                        username: username.clone(),
                        password: u.password.clone(),
                        filter,
                    }),
                );
            }
            let filter = match &c.event_filter {
                Some(f) => {
                    let filter = EventFilter::new(f).map_err(|e| {
                        anyhow!("failed to create group {name}: failed to create event filter: {e}")
                    })?;
                    tracing::info!(
                        group = %name,
                        "server/module" = LOG_MODULE,
                        event_names = %json_list(&f.event_names),
                        exclude_event_names = %json_list(&f.exclude_event_names),
                        modules = %json_list(&f.modules),
                        exclude_modules = %json_list(&f.exclude_modules),
                        "Created a new event filter"
                    );
                    Some(filter)
                }
                None => None,
            };
            let redacter = match &c.redacter {
                Some(r) => {
                    let redacter = Redacter::new(r.field_paths.clone()).map_err(|e| {
                        anyhow!("failed to create group {name}: failed to create redacter: {e}")
                    })?;
                    tracing::info!(
                        group = %name,
                        "server/module" = LOG_MODULE,
                        field_paths = %json_list(&r.field_paths),
                        "Created a new redacter"
                    );
                    Some(redacter)
                }
                None => None,
            };
            let precision = if let Some(p) = c.precision {
                tracing::info!(group = %name, "server/module" = LOG_MODULE, geo_precision = p.as_str(), "Geo precision set from config");
                p
            } else {
                tracing::info!(group = %name, "server/module" = LOG_MODULE, geo_precision = "full", "Geo precision defaulting to full");
                Precision::Full
            };
            let include_asn = if let Some(a) = c.asn {
                tracing::info!(group = %name, "server/module" = LOG_MODULE, include_asn = a, "ASN inclusion set from config");
                a
            } else {
                tracing::info!(group = %name, "server/module" = LOG_MODULE, include_asn = true, "ASN inclusion defaulting to true");
                true
            };
            groups.push(Arc::new(Group {
                name: name.clone(),
                users,
                filter,
                redacter,
                obscure_client_names: c.obscure_client_names,
                precision,
                include_asn,
            }));
        }
        Ok(Self {
            enabled: config.enabled,
            groups,
        })
    }

    /// Rejects a user configured in more than one group and logs each group.
    pub fn start(&self) -> Result<()> {
        let mut seen = HashSet::new();
        for g in &self.groups {
            for username in g.users.keys() {
                if !seen.insert(username.as_str()) {
                    bail!("user {username} already exists in multiple groups");
                }
            }
            tracing::info!(
                "server/module" = LOG_MODULE,
                group = %g.name,
                users = g.users.len(),
                "Loaded group with users"
            );
        }
        Ok(())
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Validates an `Authorization` header value and returns the username.
    pub fn is_authorized(&self, token: &str) -> Result<String> {
        let Some((typ, value)) = token.split_once(' ') else {
            bail!("invalid token format");
        };
        match typ {
            "Basic" => {
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(value)
                    .map_err(|e| anyhow!("failed to decode basic auth token: {e}"))?;
                let decoded = String::from_utf8_lossy(&decoded);
                let Some((username, password)) = decoded.split_once(':') else {
                    bail!("invalid basic auth format");
                };
                let ok = !self.enabled
                    || self.groups.iter().any(|g| {
                        g.users
                            .get(username)
                            .is_some_and(|u| u.password_matches(password))
                    });
                if ok {
                    Ok(username.to_string())
                } else {
                    bail!("user {username} not authorized")
                }
            }
            "Bearer" => bail!("bearer token not supported"),
            other => bail!("unsupported token type: {other}"),
        }
    }

    pub fn user_and_group(&self, username: &str) -> Result<(Arc<User>, Arc<Group>)> {
        for g in &self.groups {
            if let Some(u) = g.users.get(username) {
                return Ok((u.clone(), g.clone()));
            }
        }
        bail!("user {username} not found")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> Authorization {
        let cfg: AuthorizationConfig = serde_yaml::from_str(
            "enabled: true\ngroups:\n  g:\n    obscureClientNames: true\n    users:\n      alice:\n        password: pw\n",
        )
        .unwrap();
        Authorization::new(&cfg).unwrap()
    }

    #[test]
    fn basic_auth_accepts_valid_credentials_only() {
        let a = auth();
        let good = base64::engine::general_purpose::STANDARD.encode("alice:pw");
        let bad = base64::engine::general_purpose::STANDARD.encode("alice:nope");
        assert_eq!(a.is_authorized(&format!("Basic {good}")).unwrap(), "alice");
        assert!(a.is_authorized(&format!("Basic {bad}")).is_err());
        assert!(a.is_authorized("Bearer x").is_err());
        assert!(a.is_authorized("nospace").is_err());
    }

    #[test]
    fn obscured_client_name_hashes_salt_then_client_name() {
        let (_, g) = auth().user_and_group("alice").unwrap();
        let name = g.compute_client_name("alice", "salt", "client");
        let mut h = Sha256::new();
        h.update(b"saltclient");
        assert_eq!(
            name,
            format!("g/alice/hashed-{}", &hex::encode(h.finalize())[..8])
        );
    }
}
