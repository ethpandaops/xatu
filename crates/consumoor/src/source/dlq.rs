use std::time::Duration;

use anyhow::{Result, anyhow};
use base64::Engine as _;
use rdkafka::producer::{FutureProducer, FutureRecord};

use super::{KafkaContext, base_client_config};
use crate::config::KafkaConfig;

#[derive(Debug, Clone)]
pub struct KafkaMeta {
    pub topic: String,
    pub partition: i32,
    pub offset: i64,
}

pub struct RejectedRecord<'a> {
    pub reason: &'static str,
    pub err: String,
    pub payload: &'a [u8],
    pub event_name: String,
    pub kafka: &'a KafkaMeta,
}

pub struct RejectSink {
    topic: String,
    producer: FutureProducer<KafkaContext>,
}

impl RejectSink {
    pub fn new(cfg: &KafkaConfig) -> Result<Option<Self>> {
        if cfg.rejected_topic.trim().is_empty() {
            return Ok(None);
        }
        let (mut c, context) = base_client_config(cfg)?;
        c.set("queue.buffering.max.messages", "256");
        let producer = c
            .create_with_context(context)
            .map_err(|e| anyhow!("creating dlq kafka client: {e}"))?;
        Ok(Some(Self {
            topic: cfg.rejected_topic.clone(),
            producer,
        }))
    }

    pub async fn write(&self, record: &RejectedRecord<'_>) -> Result<()> {
        let value = serde_json::json!({
            "rejected_at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
            "reason": record.reason,
            "error": record.err,
            "event_name": record.event_name,
            "source_topic": record.kafka.topic,
            "source_partition": record.kafka.partition,
            "source_offset": record.kafka.offset,
            "payload_base64": base64::engine::general_purpose::STANDARD.encode(record.payload),
            "payload_bytes_count": record.payload.len(),
        });
        let value = serde_json::to_vec(&value)?;
        let key = format!(
            "{}:{}:{}",
            record.kafka.topic, record.kafka.partition, record.kafka.offset
        );
        self.producer
            .send(
                FutureRecord::to(&self.topic).key(&key).payload(&value),
                Duration::from_secs(30),
            )
            .await
            .map_err(|(e, _)| anyhow!("producing dlq record: {e}"))?;
        Ok(())
    }
}
