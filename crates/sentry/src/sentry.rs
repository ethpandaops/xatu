mod dispatch;
mod fetchers;
mod lifecycle;
mod otlp;

use std::sync::Arc;

use xatu_common::output::Sink;

use self::{dispatch::Dispatcher, fetchers::Fetchers, lifecycle::Lifecycle};
use crate::{beacon::BeaconNode, config::Config, forkchoice::ForkChoice};

pub(crate) struct Sentry {
    pub(crate) config: Config,
    pub(crate) beacon: Arc<BeaconNode>,
    pub(crate) fork_choice: ForkChoice,
    pub(crate) execution: crate::execution::Execution,
    dispatcher: Dispatcher,
    fetchers: Fetchers,
    lifecycle: Lifecycle,
    otlp: parking_lot::Mutex<Option<Arc<crate::otlp::Receiver>>>,
}

impl Sentry {
    pub(crate) fn new(
        config: Config,
        preset_name: String,
        beacon: Arc<BeaconNode>,
        sinks: Vec<Arc<dyn Sink>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            config,
            beacon,
            dispatcher: Dispatcher::new(sinks),
            fetchers: Fetchers::default(),
            lifecycle: Lifecycle::new(preset_name),
            fork_choice: ForkChoice::new(),
            execution: crate::execution::Execution::default(),
            otlp: parking_lot::Mutex::new(None),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::atomic::Ordering, time::Duration};

    use anyhow::{Result, anyhow};
    use parking_lot::Mutex;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;
    use types::Hash256;
    use xatu_common::{
        filter::EventFilterConfig,
        output::{Admission, BatchSink},
        processor::{ItemExporter, Options, ShippingMethod},
    };

    use xatu_proto::xatu::{DecoratedEvent, decorated_event::Data};

    use crate::{
        config::{EnabledConfig, EthereumConfig},
        otlp,
    };

    use super::{
        dispatch::{Attempt, Overflow},
        lifecycle::TASK_DRAIN,
        *,
    };

    #[derive(Default)]
    struct Recorder(Mutex<Vec<xatu_common::output::Event>>);

    #[async_trait::async_trait]
    impl Sink for Recorder {
        async fn start(&self) -> Result<()> {
            Ok(())
        }
        async fn stop(&self) -> Result<()> {
            Ok(())
        }
        fn sink_type(&self) -> &'static str {
            "recorder"
        }
        fn name(&self) -> &'static str {
            "recorder"
        }
        async fn handle_new_decorated_events(&self, events: Vec<xatu_common::output::Event>) -> Result<()> {
            self.0.lock().extend(events);
            Ok(())
        }
    }

    struct Admits(Admission, Option<xatu_common::processor::WriteError>);

    #[async_trait::async_trait]
    impl Sink for Admits {
        async fn start(&self) -> Result<()> {
            Ok(())
        }
        async fn stop(&self) -> Result<()> {
            Ok(())
        }
        fn sink_type(&self) -> &'static str {
            "admits"
        }
        fn name(&self) -> &'static str {
            "admits"
        }
        async fn handle_new_decorated_events(&self, _: Vec<xatu_common::output::Event>) -> Result<()> {
            Ok(())
        }
        async fn admit_decorated_event(&self, _: xatu_common::output::Event) -> (Admission, Result<()>) {
            let result = match (self.0, self.1) {
                (_, Some(e)) => Err(e.into()),
                (Admission::Rejected, None) => Err(anyhow!("export failed")),
                _ => Ok(()),
            };
            (self.0, result)
        }
    }

    #[tokio::test]
    async fn otlp_admission_combines_every_sink() {
        use xatu_common::processor::WriteError::{QueueFull, ShuttingDown};
        let config = Config {
            ethereum: EthereumConfig {
                beacon_node_address: "http://127.0.0.1:1".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let (beacon, _) = BeaconNode::new(&config.ethereum, false, false).unwrap();
        let sink = |a, e| Arc::new(Admits(a, e)) as Arc<dyn Sink>;
        let cases = [
            (vec![], otlp::Admission::Unknown),
            (vec![sink(Admission::Admitted, None)], otlp::Admission::Admitted),
            (
                vec![sink(Admission::Admitted, None), sink(Admission::Filtered, None)],
                otlp::Admission::Admitted,
            ),
            (vec![sink(Admission::Filtered, None)], otlp::Admission::Filtered),
            (
                vec![sink(Admission::Admitted, None), sink(Admission::Unknown, None)],
                otlp::Admission::Unknown,
            ),
            (vec![sink(Admission::Rejected, None)], otlp::Admission::Rejected),
            (
                vec![
                    sink(Admission::Rejected, Some(QueueFull)),
                    sink(Admission::Filtered, None),
                ],
                otlp::Admission::Unavailable,
            ),
            (
                vec![sink(Admission::Rejected, Some(ShuttingDown))],
                otlp::Admission::Unavailable,
            ),
            (
                vec![
                    sink(Admission::Rejected, Some(QueueFull)),
                    sink(Admission::Admitted, None),
                ],
                otlp::Admission::Incomplete,
            ),
            (
                vec![sink(Admission::Unknown, None), sink(Admission::Rejected, None)],
                otlp::Admission::Incomplete,
            ),
        ];
        for (sinks, want) in cases {
            let n = sinks.len();
            let sentry = Sentry::new(config.clone(), String::new(), beacon.clone(), sinks);
            let got = sentry
                .admit_otlp_event(
                    DecoratedEvent::default(),
                    Arc::default(),
                    CancellationToken::new(),
                )
                .await;
            assert_eq!(got, want, "{n} sinks");
        }
        let sentry = Sentry::new(
            config.clone(),
            String::new(),
            beacon.clone(),
            vec![sink(Admission::Admitted, None)],
        );
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert_eq!(
            sentry
                .admit_otlp_event(DecoratedEvent::default(), Arc::default(), cancelled)
                .await,
            otlp::Admission::Unavailable
        );
    }

    async fn serve(reply: &'static [u8]) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let _ = stream.read(&mut [0u8; 4096]).await;
                let _ = stream.write_all(reply).await;
            }
        });
        port
    }

    fn assert_no_secrets(err: &str) {
        for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET", "QUERYSECRET"] {
            assert!(!err.contains(secret), "{secret} in {err}");
        }
    }

    #[tokio::test]
    async fn beacon_request_errors_leave_out_the_address() {
        let closed = xatu_testutil::RefusedPort::bind().unwrap();
        let refused = closed.port();
        let unauthorized = serve(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n").await;
        for port in [refused, unauthorized] {
            let config = Config {
                ethereum: EthereumConfig {
                    beacon_node_address: format!(
                        "http://USERSECRET:PASSSECRET@127.0.0.1:{port}/PATHSECRET?key=QUERYSECRET"
                    ),
                    ..Default::default()
                },
                ..Default::default()
            };
            let (beacon, _) = BeaconNode::new(&config.ethereum, false, false).unwrap();
            let sentry = Sentry::new(config, String::new(), beacon.clone(), Vec::new());
            let (queue, _received) = mpsc::channel(1);
            let url = beacon.url("/eth/v1/events?topics=head");
            let Attempt::Failed(err) = sentry
                .stream_events(&url, "head", &queue, &mut Overflow::new())
                .await
            else {
                unreachable!("event stream from port {port} did not fail");
            };
            assert_no_secrets(&err);
            if port == refused {
                let Err(err) = crate::produce_block_v4::produce(&beacon, 1, "0x00", "gloas").await else {
                    unreachable!("block proposal from port {port} did not fail");
                };
                assert_no_secrets(&format!("{err:#}"));
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn blocks_are_emitted_in_the_first_slots_after_genesis() {
        let (clock, genesis_time) = crate::beacon::tests::clock_after_genesis(Duration::from_secs(1));
        let config = Config {
            ethereum: EthereumConfig {
                beacon_node_address: crate::beacon::tests::mock_beacon(genesis_time).await,
                override_network_name: "mocknet".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let (beacon, _) = BeaconNode::with_clock(&config.ethereum, false, false, clock).unwrap();
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        beacon.start_services().await.unwrap();
        let recorder = Arc::new(Recorder::default());
        let sentry = Sentry::new(config, String::new(), beacon, vec![recorder.clone()]);

        Box::pin(sentry.fetch_and_emit_block(Hash256::ZERO, sentry.stamp())).await;

        let blocks: Vec<_> = recorder
            .0
            .lock()
            .iter()
            .filter_map(|e| match &e.data {
                Some(Data::EthV2BeaconBlockV2(b)) => Some(b.message.is_some()),
                _ => None,
            })
            .collect();
        assert_eq!(blocks, [true]);
    }

    #[tokio::test(start_paused = true)]
    async fn heze_blocks_are_emitted_without_eth1_data() {
        let (clock, genesis_time) = crate::beacon::tests::clock_after_genesis(Duration::from_secs(1));
        let config = Config {
            ethereum: EthereumConfig {
                beacon_node_address: crate::beacon::tests::mock_beacon(genesis_time).await,
                override_network_name: "mocknet".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let (beacon, _) = BeaconNode::with_clock(&config.ethereum, false, false, clock).unwrap();
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        beacon.start_services().await.unwrap();
        let recorder = Arc::new(Recorder::default());
        let sentry = Sentry::new(config, String::new(), beacon, vec![recorder.clone()]);
        let fixture = crate::beacon::tests::heze_block_json(1);
        let want = |pointer: &str| {
            fixture["data"]
                .pointer(pointer)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        };

        for root in [
            crate::beacon::tests::HEZE_BLOCK_WITH_HEADER,
            crate::beacon::tests::HEZE_BLOCK_WITHOUT_HEADER,
        ] {
            Box::pin(sentry.fetch_and_emit_block(root.parse().unwrap(), sentry.stamp())).await;
        }

        let events = recorder.0.lock();
        let blocks: Vec<_> = events
            .iter()
            .filter_map(|e| {
                match (
                    &e.data,
                    e.meta.as_ref()?.client.as_ref()?.additional_data.as_ref()?,
                ) {
                    (
                        Some(Data::EthV2BeaconBlockV2(b)),
                        xatu_proto::xatu::client_meta::AdditionalData::EthV2BeaconBlockV2(extra),
                    ) => Some((b, extra)),
                    _ => None,
                }
            })
            .collect();
        let slots: Vec<_> = blocks
            .iter()
            .map(|(_, extra)| extra.slot.as_ref().unwrap().number.unwrap().value)
            .collect();
        assert_eq!(slots, [1, 2], "with and without the consensus version header");
        let (block, extra) = blocks[0];
        assert_eq!(
            block.version,
            xatu_proto::xatu::eth::v2::BlockVersion::Heze as i32
        );
        assert_eq!(extra.version, "heze");
        assert_eq!(block.signature, want("/signature"));
        let Some(xatu_proto::xatu::eth::v2::event_block_v2::Message::GloasBlock(message)) = &block.message
        else {
            panic!("heze blocks use the gloas message");
        };
        assert_eq!(message.state_root, want("/message/state_root"));
        let body = message.body.as_ref().unwrap();
        assert_eq!(body.eth1_data, None);
        assert_eq!(body.graffiti, want("/message/body/graffiti"));
    }

    #[tokio::test(start_paused = true)]
    async fn each_beacon_committee_is_emitted_once_per_epoch() {
        let (clock, genesis_time) = crate::beacon::tests::clock_after_genesis(Duration::from_secs(1000));
        let config = Config {
            ethereum: EthereumConfig {
                beacon_node_address: crate::beacon::tests::mock_beacon(genesis_time).await,
                override_network_name: "mocknet".to_string(),
                ..Default::default()
            },
            beacon_committees: EnabledConfig { enabled: true },
            proposer_duty: EnabledConfig { enabled: false },
            ..Default::default()
        };
        let (beacon, duties) = BeaconNode::with_clock(&config.ethereum, true, false, clock).unwrap();
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        beacon.start_services().await.unwrap();
        let recorder = Arc::new(Recorder::default());
        let sentry = Sentry::new(config, String::new(), beacon.clone(), vec![recorder.clone()]);
        sentry.spawn_duty_watcher(duties, Arc::new(std::sync::atomic::AtomicBool::new(true)));
        let w = beacon.wallclock().unwrap().clone();
        let first = w.current_epoch();
        sentry
            .emit_committees(first, &beacon.attestation_duties(first).unwrap())
            .await;
        let after_two_refetches = w
            .epoch_start(first + 2)
            .duration_since(w.now())
            .unwrap_or_default()
            + Duration::from_secs(1);
        tokio::time::sleep(after_two_refetches).await;

        let mut emitted: HashMap<(u64, u64, u64), usize> = HashMap::new();
        for event in recorder.0.lock().iter() {
            let Some(Data::EthV1BeaconCommittee(c)) = &event.data else {
                continue;
            };
            let slot = c.slot.unwrap().value;
            *emitted
                .entry((w.epoch_of_slot(slot), slot, c.index.unwrap().value))
                .or_default() += 1;
        }
        let epochs: std::collections::BTreeSet<u64> = emitted.keys().map(|k| k.0).collect();
        assert!(
            (first..=first + 2).all(|e| epochs.contains(&e)),
            "epochs {epochs:?} from {first}"
        );
        assert!(
            emitted.values().all(|n| *n == 1),
            "{:?}",
            emitted.iter().filter(|(_, n)| **n > 1).collect::<Vec<_>>()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn blinded_proposals_are_skipped() {
        let (clock, genesis_time) = crate::beacon::tests::clock_after_genesis(Duration::from_secs(1000));
        let config = Config {
            ethereum: EthereumConfig {
                beacon_node_address: crate::beacon::tests::mock_beacon(genesis_time).await,
                override_network_name: "mocknet".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let (beacon, _) = BeaconNode::with_clock(&config.ethereum, false, false, clock).unwrap();
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        beacon.start_services().await.unwrap();
        let recorder = Arc::new(Recorder::default());
        let sentry = Sentry::new(config, String::new(), beacon.clone(), vec![recorder.clone()]);
        let slot = beacon.wallclock().unwrap().current_slot();

        sentry
            .clone()
            .fetch_decorated_validator_block(slot)
            .await
            .unwrap();

        assert!(recorder.0.lock().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn current_epoch_proposer_duties_are_emitted_once_at_startup() {
        let (clock, genesis_time) = crate::beacon::tests::clock_after_genesis(Duration::from_secs(1000));
        let config = Config {
            ethereum: EthereumConfig {
                beacon_node_address: crate::beacon::tests::mock_beacon(genesis_time).await,
                override_network_name: "mocknet".to_string(),
                ..Default::default()
            },
            beacon_committees: EnabledConfig { enabled: false },
            proposer_duty: EnabledConfig { enabled: true },
            ..Default::default()
        };
        let (beacon, duties) = BeaconNode::with_clock(&config.ethereum, false, true, clock).unwrap();
        let recorder = Arc::new(Recorder::default());
        let sentry = Sentry::new(config, String::new(), beacon.clone(), vec![recorder.clone()]);
        let is_ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
        sentry.spawn_duty_watcher(duties, is_ready.clone());
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        beacon.start_services().await.unwrap();
        is_ready.store(true, Ordering::Relaxed);
        let epoch = beacon.wallclock().unwrap().current_epoch();
        sentry.on_ready().await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;

        let w = beacon.wallclock().unwrap().clone();
        let mut emitted: HashMap<u64, usize> = HashMap::new();
        for event in recorder.0.lock().iter() {
            if let Some(Data::EthV1ProposerDuty(d)) = &event.data {
                let slot = d.slot.unwrap().value;
                assert_eq!(d.pubkey, crate::beacon::tests::mock_proposer_pubkey(slot));
                *emitted.entry(slot).or_default() += 1;
            }
        }
        let current: Vec<_> = emitted
            .iter()
            .filter(|(slot, _)| w.epoch_of_slot(**slot) == epoch)
            .map(|(_, n)| *n)
            .collect();
        assert_eq!(current, vec![1; 16], "{emitted:?}");
        sentry.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_finishes_in_flight_tasks_abandons_stuck_ones_and_stops_pollers() {
        struct Dropped(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let config = Config {
            ethereum: EthereumConfig {
                beacon_node_address: "http://127.0.0.1:1".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let (beacon, _) = BeaconNode::new(&config.ethereum, false, false).unwrap();
        beacon.spawn_pollers();
        let sentry = Sentry::new(config, String::new(), beacon.clone(), Vec::new());
        let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done = finished.clone();
        sentry.spawn_task(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            done.store(true, Ordering::SeqCst);
        });
        let stuck = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let guard = Dropped(stuck.clone());
        sentry.spawn_task(async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        });

        let started = tokio::time::Instant::now();
        sentry.shutdown().await.unwrap();

        assert!(finished.load(Ordering::SeqCst));
        assert!(stuck.load(Ordering::SeqCst));
        assert_eq!(Arc::strong_count(&beacon), 2, "beacon pollers outlived shutdown");
        assert!(started.elapsed() < TASK_DRAIN + Duration::from_secs(5));
    }

    struct Unavailable;

    #[async_trait::async_trait]
    impl ItemExporter<DecoratedEvent> for Unavailable {
        async fn export_items(&self, _: &[Arc<DecoratedEvent>]) -> Result<()> {
            Err(anyhow!("ingester unavailable"))
        }
    }

    #[tokio::test]
    async fn summary_reports_each_failed_export_once() {
        let opts = Options {
            max_queue_size: 100,
            batch_timeout: Duration::from_secs(5),
            export_timeout: Duration::ZERO,
            max_export_batch_size: 10,
            shipping_method: ShippingMethod::Sync,
            workers: 1,
        };
        let failing = Arc::new(
            BatchSink::new(
                "summary",
                "unavailable",
                &EventFilterConfig::default(),
                Arc::new(Unavailable),
                opts,
            )
            .unwrap(),
        );
        let config = Config {
            ethereum: EthereumConfig {
                beacon_node_address: "http://127.0.0.1:1".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let (beacon, _) = BeaconNode::new(&config.ethereum, false, false).unwrap();
        let sentry = Sentry::new(
            config,
            String::new(),
            beacon,
            vec![failing.clone(), Arc::new(Recorder::default())],
        );
        failing.start().await.unwrap();
        let write = |n: usize| {
            failing.handle_new_decorated_events((0..n).map(|_| Arc::new(DecoratedEvent::default())).collect())
        };

        assert!(write(4).await.is_err());
        assert_eq!(sentry.dispatcher.failed_since_last_summary(), 4);
        assert!(write(3).await.is_err());
        assert_eq!(sentry.dispatcher.failed_since_last_summary(), 3);
        assert_eq!(sentry.dispatcher.failed_since_last_summary(), 0);
        let failed: Vec<String> = xatu_common::metrics::gather_text()
            .lines()
            .filter(|l| {
                l.starts_with("xatu_processor_items_failed_total") && l.contains("_unavailable_summary")
            })
            .map(str::to_string)
            .collect();
        assert_eq!(
            failed,
            ["xatu_processor_items_failed_total{processor=\"xatu_output_unavailable_summary\"} 7"]
        );
    }
}
