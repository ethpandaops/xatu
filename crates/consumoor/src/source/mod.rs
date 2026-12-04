pub mod dlq;
pub mod lag;
pub mod output;
pub mod stream;

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow};
use rdkafka::ClientConfig;
use rdkafka::client::{ClientContext, OAuthToken};
use rdkafka::consumer::{BaseConsumer, Consumer, ConsumerContext, Rebalance};
use rdkafka::topic_partition_list::{Offset, TopicPartitionList, TopicPartitionListElem};
use regex::Regex;

use crate::config::KafkaConfig;

const METADATA_TIMEOUT: Duration = Duration::from_secs(10);
const OAUTH_TOKEN_LIFETIME: Duration = Duration::from_hours(365 * 24);

/// Client context for every Kafka client consumoor creates. With SASL
/// `OAUTHBEARER` it hands librdkafka the configured static token.
#[derive(Default)]
pub struct KafkaContext {
    oauth_token: Option<String>,
    oauth_token_served: AtomicBool,
    checkpoint: Mutex<stream::Checkpointer>,
}

impl ClientContext for KafkaContext {
    const ENABLE_REFRESH_OAUTH_TOKEN: bool = true;

    fn generate_oauth_token(
        &self,
        _oauthbearer_config: Option<&str>,
    ) -> Result<OAuthToken, Box<dyn std::error::Error>> {
        let token = self
            .oauth_token
            .clone()
            .ok_or("kafka.sasl: no OAUTHBEARER token configured")?;
        self.oauth_token_served.store(true, Ordering::Relaxed);
        let expiry = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .saturating_add(OAUTH_TOKEN_LIFETIME);
        Ok(OAuthToken {
            token,
            principal_name: String::new(),
            lifetime_ms: i64::try_from(expiry.as_millis())?,
        })
    }
}

impl ConsumerContext for KafkaContext {
    fn pre_rebalance(&self, _consumer: &BaseConsumer<Self>, rebalance: &Rebalance<'_>) {
        let mut checkpoint = self.checkpoint.lock().unwrap_or_else(PoisonError::into_inner);
        match rebalance {
            Rebalance::Assign(tpl) => {
                checkpoint.assign(tpl.elements().iter().map(TopicPartitionListElem::partition));
            }
            Rebalance::Revoke(tpl) => {
                checkpoint.revoke(tpl.elements().iter().map(TopicPartitionListElem::partition));
            }
            Rebalance::Error(_) => {}
        }
    }
}

pub fn base_client_config(cfg: &KafkaConfig) -> Result<(ClientConfig, KafkaContext)> {
    let mut context = KafkaContext::default();
    let mut c = ClientConfig::new();
    c.set("bootstrap.servers", cfg.brokers.join(","));
    if !cfg.client_id.is_empty() {
        c.set("client.id", &cfg.client_id);
    }
    if !cfg.connect_timeout.get().is_zero() {
        c.set(
            "socket.connection.setup.timeout.ms",
            cfg.connect_timeout.get().as_millis().max(1000).to_string(),
        );
    }
    let mut protocol = "plaintext";
    if cfg.tls.enabled {
        protocol = "ssl";
        if !cfg.tls.ca_file.is_empty() {
            c.set("ssl.ca.location", &cfg.tls.ca_file);
        }
        if !cfg.tls.cert_file.is_empty() {
            c.set("ssl.certificate.location", &cfg.tls.cert_file);
            c.set("ssl.key.location", &cfg.tls.key_file);
        }
        if cfg.tls.insecure_skip_verify {
            c.set("enable.ssl.certificate.verification", "false");
        }
    }
    if let Some(sasl) = &cfg.sasl_config {
        protocol = if cfg.tls.enabled {
            "sasl_ssl"
        } else {
            "sasl_plaintext"
        };
        let mechanism = sasl.mechanism.trim().to_uppercase();
        let mechanism = if mechanism.is_empty() {
            "PLAIN".to_string()
        } else {
            mechanism
        };
        if mechanism == "OAUTHBEARER" {
            context.oauth_token = Some(sasl.secret()?);
        } else {
            c.set("sasl.username", &sasl.user);
            c.set("sasl.password", sasl.secret()?);
        }
        c.set("sasl.mechanisms", mechanism);
    }
    c.set("security.protocol", protocol);
    c.set("log_level", "4");
    Ok((c, context))
}

// librdkafka requests the `OAUTHBEARER` token through an event on the main queue, which a consumer without a
// group only serves while it is polled.
fn serve_oauth_refresh(consumer: &BaseConsumer<KafkaContext>) {
    let context = consumer.context();
    if context.oauth_token.is_none() {
        return;
    }
    let deadline = std::time::Instant::now() + METADATA_TIMEOUT;
    while !context.oauth_token_served.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
        let _ = consumer.poll(Duration::from_millis(100));
    }
}

pub fn compile_topic_patterns(topics: &[String]) -> Result<Vec<Regex>> {
    topics
        .iter()
        .map(|t| Regex::new(t).map_err(|e| anyhow!("compiling topic pattern {t:?}: {e}")))
        .collect()
}

pub fn match_topics(names: impl IntoIterator<Item = String>, patterns: &[Regex]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out: Vec<String> = names
        .into_iter()
        .filter(|n| !n.is_empty() && patterns.iter().any(|p| p.is_match(n)))
        .filter(|n| seen.insert(n.clone()))
        .collect();
    out.sort();
    out
}

pub async fn discover_topics(cfg: &KafkaConfig) -> Result<Vec<String>> {
    let patterns = compile_topic_patterns(&cfg.topics)?;
    let (client_cfg, context) = base_client_config(cfg)?;
    tokio::task::spawn_blocking(move || {
        let consumer: BaseConsumer<KafkaContext> = client_cfg
            .create_with_context(context)
            .map_err(|e| anyhow!("creating discovery client: {e}"))?;
        serve_oauth_refresh(&consumer);
        let md = consumer
            .fetch_metadata(None, METADATA_TIMEOUT)
            .map_err(|e| anyhow!("fetching kafka metadata: {e}"))?;
        Ok(match_topics(
            md.topics().iter().map(|t| t.name().to_string()),
            &patterns,
        ))
    })
    .await?
}

pub async fn start_offsets(
    cfg: &KafkaConfig,
    topics: &[String],
    now: SystemTime,
) -> Result<BTreeMap<String, String>> {
    let mut offsets: BTreeMap<String, String> = topics
        .iter()
        .map(|t| (t.clone(), cfg.offset_default.clone()))
        .collect();
    if cfg.offset_default != "latest" || cfg.new_topic_max_age.get().is_zero() || topics.is_empty() {
        return Ok(offsets);
    }
    let (client_cfg, context) = base_client_config(cfg)?;
    let topics = topics.to_vec();
    let cutoff = now
        .checked_sub(cfg.new_topic_max_age.get())
        .unwrap_or(SystemTime::UNIX_EPOCH)
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let old = tokio::task::spawn_blocking(move || -> Result<HashSet<String>> {
        let consumer: BaseConsumer<KafkaContext> = client_cfg
            .create_with_context(context)
            .map_err(|e| anyhow!("creating offsets client: {e}"))?;
        serve_oauth_refresh(&consumer);
        let mut old = HashSet::new();
        for topic in &topics {
            let md = consumer
                .fetch_metadata(Some(topic), METADATA_TIMEOUT)
                .map_err(|e| anyhow!("listing start offsets: {e}"))?;
            let Some(tmd) = md.topics().first() else {
                continue;
            };
            let mut tpl = TopicPartitionList::new();
            let mut watermarks = BTreeMap::new();
            for p in tmd.partitions() {
                let (low, high) = consumer
                    .fetch_watermarks(topic, p.id(), METADATA_TIMEOUT)
                    .map_err(|e| anyhow!("listing end offsets: {e}"))?;
                watermarks.insert(p.id(), (low, high));
                tpl.add_partition_offset(topic, p.id(), Offset::Offset(cutoff))
                    .map_err(|e| anyhow!("{e}"))?;
            }
            let after = consumer
                .offsets_for_times(tpl, METADATA_TIMEOUT)
                .map_err(|e| anyhow!("listing offsets after cutoff: {e}"))?;
            for (pid, (low, high)) in watermarks {
                if low == high {
                    continue;
                }
                let after_offset = after.find_partition(topic, pid).map(|e| match e.offset() {
                    Offset::Offset(o) => o,
                    _ => -1,
                });
                if low != 0 || after_offset != Some(0) {
                    old.insert(topic.clone());
                }
            }
        }
        Ok(old)
    })
    .await??;
    for (topic, offset) in &mut offsets {
        if !old.contains(topic) {
            *offset = "earliest".into();
        }
    }
    Ok(offsets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_match_sorted_and_deduplicated() {
        let p = compile_topic_patterns(&["^general-.+".into(), "^other$".into()]).unwrap();
        let out = match_topics(
            ["general-b", "general-a", "other", "x", "general-a"].map(String::from),
            &p,
        );
        assert_eq!(out, vec!["general-a", "general-b", "other"]);
    }
}
