use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Result, bail};
use async_trait::async_trait;
use opentelemetry::Context;
use prost::Message;
use rdkafka::{
    ClientConfig,
    error::{KafkaError, RDKafkaErrorCode},
    message::{Header, OwnedHeaders},
    producer::{FutureProducer, FutureRecord, Producer},
};
use serde::{Deserialize, Serialize};
use xatu_proto::xatu::DecoratedEvent;

use super::{BatchSink, opts};
use crate::{
    filter::EventFilterConfig,
    observability::{self, ExportSpan},
    processor::{ItemExporter, Options, ShippingMethod},
};

pub const SINK_TYPE: &str = "kafka";

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Encoding {
    #[default]
    Json,
    Protobuf,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct TlsClientConfig {
    pub certificate_path: String,
    pub key_path: String,
    pub ca_certificate: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SaslConfig {
    pub mechanism: String,
    pub version: i16,
    pub user: String,
    pub password: String,
    pub password_file: String,
}

impl Default for SaslConfig {
    fn default() -> Self {
        Self {
            mechanism: "PLAIN".into(),
            version: 1,
            user: String::new(),
            password: String::new(),
            password_file: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProducerConfig {
    pub brokers: String,
    pub tls: bool,
    pub tls_client_config: Option<TlsClientConfig>,
    #[serde(rename = "sasl")]
    pub sasl_config: Option<SaslConfig>,
    #[serde(with = "crate::duration")]
    pub flush_frequency: Duration,
    pub flush_bytes: usize,
    pub max_message_bytes: usize,
    pub max_retries: u32,
    pub compression: String,
    pub required_acks: String,
    pub partitioning: String,
    pub encoding: Encoding,
    pub version: String,
}

impl Default for ProducerConfig {
    fn default() -> Self {
        Self {
            brokers: String::new(),
            tls: false,
            tls_client_config: None,
            sasl_config: None,
            flush_frequency: LINGER,
            flush_bytes: 1_000_000,
            max_message_bytes: 1_000_000,
            max_retries: 3,
            compression: "none".into(),
            required_acks: "leader".into(),
            partitioning: "none".into(),
            encoding: Encoding::Json,
            version: String::new(),
        }
    }
}

impl ProducerConfig {
    pub fn validate(&self) -> Result<()> {
        if self.brokers.is_empty() {
            bail!("brokers is required");
        }
        if self.tls_client_config.is_some() && self.sasl_config.is_some() {
            bail!("only one of 'tlsClientConfig' and 'sasl' can be specified");
        }
        if let Some(s) = &self.sasl_config {
            if s.user.is_empty() {
                bail!("'user' is required");
            }
            if !s.password.is_empty() && !s.password_file.is_empty() {
                bail!("either 'password' or 'passwordFile' can be specified");
            }
            if s.password.is_empty() && s.password_file.is_empty() {
                bail!("'password' or 'passwordFile' is required");
            }
        }
        Ok(())
    }

    pub fn marshal_event(&self, e: &DecoratedEvent, capacity: usize) -> Result<Vec<u8>> {
        Ok(match self.encoding {
            Encoding::Protobuf => e.encode_to_vec(),
            Encoding::Json => {
                let mut out = Vec::with_capacity(capacity);
                serde_json::to_writer(&mut out, e)?;
                out
            }
        })
    }

    pub fn client_config(&self, max_export_batch_size: usize) -> Result<ClientConfig> {
        let mut c = ClientConfig::new();
        c.set("bootstrap.servers", &self.brokers)
            .set(
                "linger.ms",
                self.flush_frequency.min(LINGER).as_millis().to_string(),
            )
            .set("batch.size", self.flush_bytes.to_string())
            .set("batch.num.messages", max_export_batch_size.max(1).to_string())
            .set("message.max.bytes", self.max_message_bytes.max(1000).to_string())
            .set("message.send.max.retries", self.max_retries.to_string())
            .set(
                "acks",
                match self.required_acks.as_str() {
                    "none" => "0",
                    "all" => "-1",
                    _ => "1",
                },
            )
            .set(
                "compression.codec",
                match self.compression.as_str() {
                    "gzip" | "snappy" | "lz4" | "zstd" => self.compression.as_str(),
                    _ => "none",
                },
            )
            .set(
                "partitioner",
                if self.partitioning == "random" {
                    "random"
                } else {
                    "murmur2_random"
                },
            );
        let mut protocol = if self.tls { "ssl" } else { "plaintext" };
        if let Some(t) = &self.tls_client_config {
            protocol = "ssl";
            c.set("ssl.certificate.location", &t.certificate_path)
                .set("ssl.key.location", &t.key_path);
            if !t.ca_certificate.is_empty() {
                c.set("ssl.ca.pem", &t.ca_certificate);
            }
        }
        if let Some(s) = &self.sasl_config {
            protocol = if self.tls { "sasl_ssl" } else { "sasl_plaintext" };
            let password = if s.password.is_empty() {
                std::fs::read_to_string(&s.password_file)?.trim().to_string()
            } else {
                s.password.clone()
            };
            c.set("sasl.mechanism", &s.mechanism)
                .set("sasl.username", &s.user)
                .set("sasl.password", password);
        }
        c.set("security.protocol", protocol);
        Ok(c)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    #[serde(flatten)]
    pub producer: ProducerConfig,
    pub topic: String,
    pub topic_pattern: String,
    pub max_queue_size: usize,
    #[serde(with = "crate::duration")]
    pub batch_timeout: Duration,
    pub max_export_batch_size: usize,
    pub workers: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            producer: ProducerConfig::default(),
            topic: String::new(),
            topic_pattern: String::new(),
            max_queue_size: 51200,
            batch_timeout: Duration::from_secs(5),
            max_export_batch_size: 2048,
            workers: 5,
        }
    }
}

pub fn resolve_topic(pattern: &str, event: &DecoratedEvent) -> String {
    let raw = event
        .event
        .as_ref()
        .and_then(|e| xatu_proto::xatu::event::Name::try_from(e.name).ok())
        .map_or("BEACON_API_ETH_V1_EVENTS_UNKNOWN", |n| n.as_str_name());
    let kebab = raw.replace('_', "-").to_lowercase();
    pattern
        .replace("${EVENT_NAME}", raw)
        .replace("${event-name}", &kebab)
}

struct Exporter {
    config: Config,
    producer: FutureProducer,
    queue_wait: Duration,
}

fn topic_not_ready(e: &KafkaError) -> bool {
    matches!(
        e.rdkafka_error_code(),
        Some(
            RDKafkaErrorCode::LeaderNotAvailable
                | RDKafkaErrorCode::UnknownTopicOrPartition
                | RDKafkaErrorCode::UnknownTopic
        )
    )
}

impl Exporter {
    async fn export(&self, items: &[Arc<DecoratedEvent>], contexts: &[Context]) -> Result<()> {
        let span = ExportSpan::start("KafkaItemExporter.ExportItems", items.len());
        let res = span.active(self.send(items, contexts)).await;
        span.record(&res);
        res
    }

    async fn send(&self, items: &[Arc<DecoratedEvent>], contexts: &[Context]) -> Result<()> {
        let deadline = tokio::time::Instant::now() + self.queue_wait;
        let mut msgs = Vec::with_capacity(items.len());
        let mut topics: HashMap<i32, Arc<str>> = HashMap::new();
        let fixed_topic: Arc<str> = Arc::from(self.config.topic.as_str());
        let mut capacity = 0;
        for (i, e) in items.iter().enumerate() {
            let payload = self.config.producer.marshal_event(e, capacity)?;
            capacity = payload.len();
            let id = e.event.as_ref().map_or("", |e| e.id.as_str());
            let key = (!id.is_empty()).then(|| id.to_string());
            let trace_headers = contexts.get(i).map_or_default(observability::injected);
            let header_bytes: usize = trace_headers.iter().map(|(k, v)| k.len() + v.len() + 10).sum();
            if payload.len() + id.len() + header_bytes > self.config.producer.max_message_bytes {
                tracing::warn!(event_id = %id, msg_size = payload.len(), "Message exceeds max_message_bytes, dropping");
                continue;
            }
            let topic = if self.config.topic_pattern.is_empty() {
                fixed_topic.clone()
            } else {
                topics
                    .entry(e.event.as_ref().map_or(i32::MIN, |e| e.name))
                    .or_insert_with(|| Arc::from(resolve_topic(&self.config.topic_pattern, e)))
                    .clone()
            };
            let headers = (!trace_headers.is_empty()).then(|| {
                trace_headers.iter().fold(OwnedHeaders::new(), |h, (k, v)| {
                    h.insert(Header {
                        key: k,
                        value: Some(v.as_bytes()),
                    })
                })
            });
            msgs.push((topic, key, payload, headers));
        }
        let mut backoff = Duration::from_millis(250);
        loop {
            let start = tokio::time::Instant::now();
            let queue_timeout = deadline.saturating_duration_since(start);
            let mut deliveries = Vec::with_capacity(msgs.len());
            for (topic, key, payload, headers) in &msgs {
                let mut record = FutureRecord::<[u8], [u8]>::to(topic).payload(payload.as_slice());
                if let Some(key) = key {
                    record = record.key(key.as_bytes());
                }
                if let Some(h) = headers {
                    record = record.headers(h.clone());
                }
                deliveries.push(loop {
                    match self.producer.send_result(record) {
                        Ok(delivery) => break Ok(delivery),
                        Err((KafkaError::MessageProduction(RDKafkaErrorCode::QueueFull), queued))
                            if start.elapsed() < queue_timeout =>
                        {
                            record = queued;
                            tokio::time::sleep(QUEUE_FULL_BACKOFF).await;
                        }
                        Err((e, _)) => break Err(e),
                    }
                });
            }
            let mut results = Vec::with_capacity(deliveries.len());
            for delivery in deliveries {
                results.push(match delivery {
                    Ok(delivery) => match delivery.await {
                        Ok(Ok(_)) => Ok(()),
                        Ok(Err((e, _))) => Err(e),
                        Err(_) => Err(KafkaError::Canceled),
                    },
                    Err(e) => Err(e),
                });
            }
            let mut retry = Vec::new();
            for (res, msg) in results.into_iter().zip(msgs) {
                if let Err(err) = res {
                    if !topic_not_ready(&err) {
                        return Err(err.into());
                    }
                    retry.push(msg);
                }
            }
            if retry.is_empty() {
                return Ok(());
            }
            if tokio::time::Instant::now() + backoff > deadline {
                bail!("kafka topic not ready");
            }
            tracing::warn!(events = retry.len(), ?backoff, "Kafka topic not ready, retrying");
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(5));
            msgs = retry;
        }
    }
}

#[async_trait]
impl ItemExporter<DecoratedEvent> for Exporter {
    async fn export_items(&self, items: &[Arc<DecoratedEvent>]) -> Result<()> {
        self.export(items, &[]).await
    }

    async fn export_traceable_items(
        &self,
        items: &[Arc<DecoratedEvent>],
        contexts: &[Context],
    ) -> Result<()> {
        self.export(items, contexts).await
    }

    async fn shutdown(&self) -> Result<()> {
        let producer = self.producer.clone();
        tokio::task::spawn_blocking(crate::logging::in_task_context_blocking(move || {
            producer.flush(SHUTDOWN_FLUSH_TIMEOUT)
        }))
        .await??;
        Ok(())
    }
}

// librdkafka lingers and caps batches per partition, where sarama's flush triggers counted every
// partition of a broker together, so a partition that receives few messages would wait out the whole
// `flushFrequency`. The batch processor already batches by count and timeout, so the producer lingers
// only long enough to group the messages of one export.
const LINGER: Duration = Duration::from_millis(5);

// librdkafka keeps an undelivered message queued until `message.timeout.ms` (5 minutes by default) and
// delivers it once a broker is back, so a batch the processor had already failed at its export timeout
// would still land in Kafka next to the caller's retry. librdkafka only has that one timeout, counted
// from enqueueing, so a batch stops enqueueing (waiting for queue room or retrying a topic that is not
// ready) once less than the delivery timeout is left before the export timeout, keeping every reported
// failure definitive. The export timeout is split evenly between the two.
// The same bound empties a batch out of librdkafka's queue before its worker exports another one, so
// the queue holds at most `workers` batches and is sized for that, never below librdkafka's defaults.
const DELIVERY_TIMEOUT_MARGIN: Duration = Duration::from_secs(5);
const LIBRDKAFKA_DEFAULT_QUEUE_MESSAGES: usize = 100_000;
const LIBRDKAFKA_DEFAULT_QUEUE_KBYTES: usize = 1 << 20;
const LIBRDKAFKA_MAX_QUEUE_LIMIT: usize = i32::MAX as usize;
const SHUTDOWN_FLUSH_TIMEOUT: Duration = Duration::from_secs(10);

const QUEUE_FULL_BACKOFF: Duration = Duration::from_millis(100);

pub fn new(
    name: &str,
    config: Config,
    filter: &EventFilterConfig,
    shipping: ShippingMethod,
) -> Result<BatchSink> {
    config.producer.validate()?;
    if config.topic.is_empty() && config.topic_pattern.is_empty() {
        bail!("exactly one of topic or topicPattern is required");
    }
    if !config.topic.is_empty() && !config.topic_pattern.is_empty() {
        bail!("topic and topicPattern are mutually exclusive");
    }
    if config.producer.flush_frequency > LINGER {
        tracing::warn!(
            output_name = name,
            output_type = SINK_TYPE,
            flush_frequency = crate::duration::format(config.producer.flush_frequency),
            "flushFrequency no longer delays sends; batching is done by maxExportBatchSize and batchTimeout"
        );
    }
    let export_timeout = Options::default().export_timeout;
    let budget = export_timeout.saturating_sub(DELIVERY_TIMEOUT_MARGIN);
    let queue_wait = budget / 2;
    let delivery_timeout = budget.saturating_sub(queue_wait);
    let in_flight = config.workers.saturating_mul(config.max_export_batch_size);
    let in_flight_kbytes = in_flight.saturating_mul(config.producer.max_message_bytes) / 1024;
    let producer: FutureProducer = config
        .producer
        .client_config(config.max_export_batch_size)?
        .set("message.timeout.ms", delivery_timeout.as_millis().to_string())
        .set(
            "queue.buffering.max.messages",
            in_flight
                .clamp(LIBRDKAFKA_DEFAULT_QUEUE_MESSAGES, LIBRDKAFKA_MAX_QUEUE_LIMIT)
                .to_string(),
        )
        .set(
            "queue.buffering.max.kbytes",
            in_flight_kbytes
                .clamp(LIBRDKAFKA_DEFAULT_QUEUE_KBYTES, LIBRDKAFKA_MAX_QUEUE_LIMIT)
                .to_string(),
        )
        .create()?;
    let o = opts(
        config.max_queue_size,
        config.batch_timeout,
        export_timeout,
        config.max_export_batch_size,
        config.workers,
        shipping,
    );
    BatchSink::new(
        name,
        SINK_TYPE,
        filter,
        Arc::new(Exporter {
            config,
            producer,
            queue_wait,
        }),
        o,
    )
}
