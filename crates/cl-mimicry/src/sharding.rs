use std::{
    borrow::Cow,
    collections::HashMap,
    hash::Hasher,
    sync::{Arc, RwLock},
};

use anyhow::{Result, anyhow};
use regex::Regex;
use siphasher::sip::SipHasher24;
use xatu_proto::xatu::event::Name;

use crate::config::{ShardingConfig, TopicShardingConfig};

pub const DEFAULT_TOTAL_SHARDS: u64 = 512;
const MAX_TOPIC_CONFIG_CACHE_ENTRIES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShardingGroup {
    A,
    B,
    C,
    D,
}

pub fn sharding_group(name: Name) -> Option<ShardingGroup> {
    use Name as N;
    use ShardingGroup::{A, B, C, D};
    Some(match name {
        N::Libp2pTracePublishMessage
        | N::Libp2pTraceDeliverMessage
        | N::Libp2pTraceDuplicateMessage
        | N::Libp2pTraceRejectMessage
        | N::Libp2pTraceGossipsubBeaconBlock
        | N::Libp2pTraceGossipsubBeaconAttestation
        | N::Libp2pTraceGossipsubBlobSidecar
        | N::Libp2pTraceGossipsubDataColumnSidecar
        | N::Libp2pTraceGossipsubExecutionPayloadEnvelope
        | N::Libp2pTraceGossipsubExecutionPayloadBid
        | N::Libp2pTraceGossipsubPayloadAttestationMessage
        | N::Libp2pTraceGossipsubProposerPreferences
        | N::Libp2pTraceGossipsubMessagePayload
        | N::Libp2pTraceRpcMetaMessage
        | N::Libp2pTraceRpcMetaControlIhave => A,
        N::Libp2pTraceJoin
        | N::Libp2pTraceLeave
        | N::Libp2pTraceGraft
        | N::Libp2pTracePrune
        | N::Libp2pTraceRpcMetaControlGraft
        | N::Libp2pTraceRpcMetaControlPrune
        | N::Libp2pTraceRpcMetaSubscription
        | N::Libp2pTraceGossipsubPartialDataColumn
        | N::Libp2pTraceGossipsubPartialDataColumnOutcome
        | N::Libp2pTraceDataColumnCompleted => B,
        N::Libp2pTraceRpcMetaControlIwant | N::Libp2pTraceRpcMetaControlIdontwant => C,
        N::Libp2pTraceRecvRpc
        | N::Libp2pTraceSendRpc
        | N::Libp2pTraceDropRpc
        | N::Libp2pTraceConnected
        | N::Libp2pTraceDisconnected
        | N::Libp2pTraceSyntheticHeartbeat
        | N::Libp2pTraceHandleMetadata
        | N::Libp2pTraceHandleStatus
        | N::Libp2pTraceGoodbye
        | N::BeaconSyntheticPayloadStatusResolved
        | N::BeaconSyntheticBuilderPendingPaymentSettlement
        | N::BeaconSyntheticPayloadAttestationProcessed => D,
        _ => return None,
    })
}

/// SipHash-2-4 with the fixed key `00..0f`, matching `ClickHouse` `sipHash64Keyed`.
pub fn sip_hash(key: [u8; 16], data: &[u8]) -> u64 {
    let mut k0 = [0u8; 8];
    let mut k1 = [0u8; 8];
    k0.copy_from_slice(&key[..8]);
    k1.copy_from_slice(&key[8..]);
    let mut hasher = SipHasher24::new_with_keys(u64::from_le_bytes(k0), u64::from_le_bytes(k1));
    hasher.write(data);
    hasher.finish()
}

pub fn get_shard(sharding_key: &str, total_shards: u64) -> u64 {
    const KEY: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    sip_hash(KEY, sharding_key.as_bytes()) % total_shards
}

struct CompiledPattern {
    pattern: Regex,
    config: Arc<TopicShardingConfig>,
    event_type_constraint: String,
}

type TopicConfigCache = RwLock<HashMap<(Name, String), Option<Arc<TopicShardingConfig>>>>;

/// Sharding decision reason, the `reason` label of the sharding decisions metric.
pub type Reason = Cow<'static, str>;

/// The topic config of the last lookup, so a run of messages on one topic reads the shared cache once.
#[derive(Default)]
pub struct TopicConfigMemo {
    last: Option<(Name, String, Option<Arc<TopicShardingConfig>>)>,
}

impl TopicConfigMemo {
    fn get(
        &mut self,
        sharder: &UnifiedSharder,
        event_type: Name,
        topic: &str,
    ) -> Option<&TopicShardingConfig> {
        let hit = matches!(&self.last, Some((name, t, _)) if *name == event_type && t == topic);
        if !hit {
            self.last = Some((
                event_type,
                topic.to_string(),
                sharder.find_topic_config(topic, event_type),
            ));
        }
        self.last.as_ref().and_then(|(_, _, config)| config.as_deref())
    }
}

pub struct UnifiedSharder {
    topics: HashMap<String, Arc<TopicShardingConfig>>,
    no_sharding_key_enabled: bool,
    compiled: Vec<CompiledPattern>,
    enabled: bool,
    cache: TopicConfigCache,
}

impl UnifiedSharder {
    pub fn new(config: &ShardingConfig, enabled: bool) -> Result<Self> {
        let topics: HashMap<String, Arc<TopicShardingConfig>> = config
            .topics
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|(k, v)| (k, Arc::new(v)))
            .collect();
        let mut compiled = Vec::with_capacity(topics.len());
        for (pattern, cfg) in &topics {
            let (constraint, topic_pattern) = match pattern.split_once(':') {
                Some((before, after))
                    if before.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                        && before.contains('_') =>
                {
                    (before.to_string(), after.to_string())
                }
                _ => (String::new(), pattern.clone()),
            };
            let regex = Regex::new(&topic_pattern).map_err(|e| {
                anyhow!("failed to compile patterns: invalid regex pattern '{topic_pattern}': {e}")
            })?;
            compiled.push(CompiledPattern {
                pattern: regex,
                config: cfg.clone(),
                event_type_constraint: constraint,
            });
        }
        for (pattern, cfg) in &topics {
            cfg.validate(pattern)
                .map_err(|e| anyhow!("invalid sharding config: {e}"))?;
        }
        Ok(Self {
            topics,
            no_sharding_key_enabled: config.no_sharding_key_events.as_ref().is_none_or(|c| c.enabled),
            compiled,
            enabled,
            cache: RwLock::new(HashMap::new()),
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn should_process(&self, event_type: Name, msg_id: &str, topic: &str) -> (bool, Reason) {
        let config = self
            .config_topic(event_type, topic)
            .and_then(|t| self.find_topic_config(t, event_type));
        self.decide(event_type, msg_id, topic, config.as_deref())
    }

    /// `should_process` for callers checking many messages in a row, which mostly share a topic.
    pub fn should_process_memo(
        &self,
        event_type: Name,
        msg_id: &str,
        topic: &str,
        memo: &mut TopicConfigMemo,
    ) -> (bool, Reason) {
        let config = match self.config_topic(event_type, topic) {
            Some(t) => memo.get(self, event_type, t),
            None => None,
        };
        self.decide(event_type, msg_id, topic, config)
    }

    fn config_topic<'t>(&self, event_type: Name, topic: &'t str) -> Option<&'t str> {
        if !self.enabled {
            return None;
        }
        match sharding_group(event_type)? {
            ShardingGroup::A | ShardingGroup::B if !topic.is_empty() => Some(topic),
            ShardingGroup::C => Some(""),
            _ => None,
        }
    }

    fn decide(
        &self,
        event_type: Name,
        msg_id: &str,
        topic: &str,
        config: Option<&TopicShardingConfig>,
    ) -> (bool, Reason) {
        if !self.enabled {
            return (true, Reason::Borrowed("sharding_disabled"));
        }
        let Some(group) = sharding_group(event_type) else {
            return (true, Reason::Borrowed("unknown_event"));
        };
        match group {
            ShardingGroup::A => {
                if let Some(config) = config {
                    let shard = get_shard(msg_id, config.total_shards);
                    let ok = config.active_shards.contains(&shard);
                    let reason = if ok {
                        "group_a_topic_match_true"
                    } else {
                        "group_a_topic_match_false"
                    };
                    return (ok, Reason::Borrowed(reason));
                }
                if !msg_id.is_empty() {
                    let shard = get_shard(msg_id, DEFAULT_TOTAL_SHARDS);
                    return (shard == 0, Reason::Borrowed("group_a_no_topic_config"));
                }
                (false, Reason::Borrowed("group_a_no_keys"))
            }
            ShardingGroup::B => {
                if topic.is_empty() {
                    return (false, Reason::Borrowed("group_b_no_topic"));
                }
                if let Some(config) = config {
                    let shard = get_shard(&format!("topic:{topic}"), config.total_shards);
                    let ok = config.active_shards.contains(&shard);
                    let reason = if ok {
                        "group_b_topic_match_true"
                    } else {
                        "group_b_topic_match_false"
                    };
                    return (ok, Reason::Borrowed(reason));
                }
                (false, Reason::Borrowed("group_b_no_config"))
            }
            ShardingGroup::C => {
                if msg_id.is_empty() {
                    return (false, Reason::Borrowed("group_c_no_msgid"));
                }
                if let Some(config) = config {
                    let shard = get_shard(msg_id, config.total_shards);
                    let ok = config.active_shards.contains(&shard);
                    let reason = if ok {
                        "group_c_configured_true"
                    } else {
                        "group_c_configured_false"
                    };
                    return (ok, Reason::Borrowed(reason));
                }
                let ok = get_shard(msg_id, DEFAULT_TOTAL_SHARDS) == 0;
                let reason = if ok {
                    "group_c_no_config_true"
                } else {
                    "group_c_no_config_false"
                };
                (ok, Reason::Borrowed(reason))
            }
            ShardingGroup::D => {
                if self.no_sharding_key_enabled {
                    (true, Reason::Borrowed("group_d_enabled"))
                } else {
                    (false, Reason::Borrowed("group_d_disabled"))
                }
            }
        }
    }

    fn find_topic_config(&self, topic: &str, event_type: Name) -> Option<Arc<TopicShardingConfig>> {
        let key = (event_type, topic.to_string());
        if let Some(cached) = self
            .cache
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
        {
            return cached.clone();
        }
        let config = self.match_topic_config(topic, event_type);
        let mut cache = self
            .cache
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.len() < MAX_TOPIC_CONFIG_CACHE_ENTRIES {
            cache.entry(key).or_insert_with(|| config.clone());
        }
        config
    }

    fn match_topic_config(&self, topic: &str, event_type: Name) -> Option<Arc<TopicShardingConfig>> {
        let event_type_name = event_type.as_str_name();
        if topic.is_empty()
            && let Some(cfg) = self.topics.get(event_type_name)
        {
            return Some(cfg.clone());
        }
        let mut best: Option<&Arc<TopicShardingConfig>> = None;
        let mut best_rate = 0.0;
        for compiled in &self.compiled {
            if !compiled.pattern.is_match(topic) {
                continue;
            }
            if !compiled.event_type_constraint.is_empty() {
                if let Some(prefix) = compiled.event_type_constraint.strip_suffix('*') {
                    if !event_type_name.starts_with(prefix) {
                        continue;
                    }
                } else if event_type_name != compiled.event_type_constraint {
                    continue;
                }
            }
            let rate = compiled.config.sampling_rate();
            if best.is_none() || rate > best_rate {
                best = Some(&compiled.config);
                best_rate = rate;
            }
        }
        best.cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::NoShardingKeyConfig;

    #[test]
    fn siphash_matches_reference_vectors() {
        let key = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        assert_eq!(sip_hash(key, &[]), 0x726f_db47_dd0e_0e31);
        let data: Vec<u8> = (0u8..15).collect();
        assert_eq!(sip_hash(key, &data), 0xa129_ca61_49be_45e5);
    }

    fn sharder(yaml: &str) -> UnifiedSharder {
        let mut cfg: ShardingConfig = serde_yaml::from_str(yaml).unwrap();
        cfg.no_sharding_key_events
            .get_or_insert(NoShardingKeyConfig { enabled: true });
        UnifiedSharder::new(&cfg, true).unwrap()
    }

    #[test]
    fn group_a_without_config_samples_shard_zero() {
        let s = sharder("topics: {}\n");
        let (ok, reason) = s.should_process(
            Name::Libp2pTraceGossipsubBeaconBlock,
            "abc",
            "/eth2/x/beacon_block/ssz",
        );
        assert_eq!(reason, "group_a_no_topic_config");
        assert_eq!(ok, get_shard("abc", 512) == 0);
    }

    #[test]
    fn event_constraint_prefers_highest_sampling_rate() {
        let s = sharder(
            "topics:\n  \"LIBP2P_TRACE_RPC_META_*:.*beacon_block.*\":\n    totalShards: 4\n    activeShards: [0]\n  \".*beacon_block.*\":\n    totalShards: 4\n    activeShards: [\"0-3\"]\n",
        );
        let (ok, reason) = s.should_process(Name::Libp2pTraceRpcMetaMessage, "m", "/eth2/x/beacon_block/ssz");
        assert!(ok);
        assert_eq!(reason, "group_a_topic_match_true");
        let (ok, reason) = s.should_process(Name::Libp2pTraceRpcMetaControlIwant, "m", "");
        assert_eq!(reason, format!("group_c_no_config_{ok}"));
    }

    #[test]
    fn group_c_reasons_leave_out_the_shard() {
        for yaml in [
            "topics: {}\n",
            "topics:\n  \".*\":\n    totalShards: 64\n    activeShards: [\"0-31\"]\n",
        ] {
            let s = sharder(yaml);
            let reasons: std::collections::HashSet<Reason> = (0..1_000)
                .map(|i| {
                    s.should_process(Name::Libp2pTraceRpcMetaControlIwant, &format!("m{i}"), "")
                        .1
                })
                .collect();
            assert_eq!(reasons.len(), 2, "{reasons:?}");
        }
    }
}
