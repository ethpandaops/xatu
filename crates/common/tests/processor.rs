use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use async_trait::async_trait;
use tokio::time::Instant;
use xatu_common::processor::{BatchItemProcessor, ItemExporter, Options, ShippingMethod};

struct SlowExporter {
    delay: Duration,
    exported: Mutex<Vec<(Instant, usize)>>,
}

#[async_trait]
impl ItemExporter<u64> for SlowExporter {
    async fn export_items(&self, items: &[Arc<u64>]) -> Result<()> {
        tokio::time::sleep(self.delay).await;
        self.exported
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((Instant::now(), items.len()));
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn next_batch_fills_while_the_only_worker_exports() {
    let exporter = Arc::new(SlowExporter {
        delay: Duration::from_millis(200),
        exported: Mutex::default(),
    });
    let opts = Options {
        max_queue_size: 10_000,
        batch_timeout: Duration::from_millis(200),
        export_timeout: Duration::ZERO,
        max_export_batch_size: 1_000,
        shipping_method: ShippingMethod::Async,
        workers: 1,
    };
    let proc = BatchItemProcessor::new(exporter.clone(), "test", opts).unwrap();
    proc.start().await;
    for i in 0..100 {
        proc.write(vec![Arc::new(i)]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    let exported = exporter.exported.lock().unwrap().clone();
    let total: usize = exported.iter().map(|(_, n)| n).sum();
    assert_eq!(total, 100, "batches {exported:?}");
    let longest_gap = exported.windows(2).map(|w| w[1].0 - w[0].0).max();
    assert!(
        longest_gap.is_some_and(|gap| gap <= Duration::from_millis(250)),
        "a busy worker should find its next batch ready, longest gap {longest_gap:?} in {exported:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn shutdown_exports_everything_already_written() {
    let exporter = Arc::new(SlowExporter {
        delay: Duration::from_millis(50),
        exported: Mutex::default(),
    });
    let opts = Options {
        max_queue_size: 10_000,
        batch_timeout: Duration::from_secs(5),
        export_timeout: Duration::ZERO,
        max_export_batch_size: 64,
        shipping_method: ShippingMethod::Async,
        workers: 3,
    };
    let proc = BatchItemProcessor::new(exporter.clone(), "test-shutdown", opts).unwrap();
    proc.start().await;
    proc.write((0..1_000).map(Arc::new).collect()).await.unwrap();
    proc.shutdown().await.unwrap();
    let total: usize = exporter.exported.lock().unwrap().iter().map(|(_, n)| n).sum();
    assert_eq!(total, 1_000);
    assert!(proc.write(vec![Arc::new(1)]).await.is_err());
}

#[tokio::test]
async fn batch_size_bucket_labels() {
    let proc = BatchItemProcessor::<u64>::new(
        Arc::new(SlowExporter {
            delay: Duration::ZERO,
            exported: Mutex::default(),
        }),
        "buckets",
        Options::default(),
    )
    .unwrap();
    proc.start().await;
    proc.write(vec![Arc::new(1)]).await.unwrap();
    proc.shutdown().await.unwrap();
    let text = xatu_common::metrics::gather_text();
    for le in [
        "3.3274211919892425",
        "11.071731788899111",
        "36.84031498640387",
        "122.58324480531911",
        "407.886086548024",
        "1357.2088082974535",
        "4516.005350683412",
        "15026.651907000794",
        "50000.00000000001",
    ] {
        assert!(text.contains(&format!("le=\"{le}\"")), "missing bucket {le}");
    }
}

#[tokio::test(start_paused = true)]
async fn sync_write_does_not_wait_for_the_batch_timeout() {
    let exporter = Arc::new(SlowExporter {
        delay: Duration::from_millis(10),
        exported: Mutex::default(),
    });
    let opts = Options {
        max_queue_size: 10_000,
        batch_timeout: Duration::from_secs(5),
        export_timeout: Duration::ZERO,
        max_export_batch_size: 64,
        shipping_method: ShippingMethod::Sync,
        workers: 2,
    };
    let proc = BatchItemProcessor::new(exporter.clone(), "test-sync", opts).unwrap();
    proc.start().await;
    let start = Instant::now();
    proc.write((0..300).map(Arc::new).collect()).await.unwrap();
    let elapsed = start.elapsed();
    let total: usize = exporter.exported.lock().unwrap().iter().map(|(_, n)| n).sum();
    assert_eq!(total, 300);
    assert!(
        elapsed < Duration::from_secs(1),
        "a sync write ending in a partial batch took {elapsed:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn sync_writes_share_batches_while_every_worker_is_busy() {
    let exporter = Arc::new(SlowExporter {
        delay: Duration::from_secs(1),
        exported: Mutex::default(),
    });
    let opts = Options {
        max_queue_size: 100_000,
        batch_timeout: Duration::from_millis(50),
        export_timeout: Duration::ZERO,
        max_export_batch_size: 512,
        shipping_method: ShippingMethod::Sync,
        workers: 8,
    };
    let proc = BatchItemProcessor::new(exporter.clone(), "test-sync-busy", opts).unwrap();
    proc.start().await;
    let completed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let end = Instant::now() + Duration::from_secs(10);
    for writer in 0..32u64 {
        let (proc, completed) = (proc.clone(), completed.clone());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(writer * 31)).await;
            while Instant::now() < end {
                proc.write((0..50).map(Arc::new).collect()).await.unwrap();
                completed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
    }
    tokio::time::sleep_until(end).await;
    let completed = completed.load(std::sync::atomic::Ordering::Relaxed);
    let exports = exporter.exported.lock().unwrap().len();
    assert!(
        completed >= 200,
        "32 writers against 8 one-second exports completed {completed} writes in {exports} exports"
    );
}

#[tokio::test(start_paused = true)]
async fn shutdown_cut_short_by_the_callers_deadline_counts_what_it_abandons() {
    let exporter = Arc::new(SlowExporter {
        delay: Duration::from_secs(3600),
        exported: Mutex::default(),
    });
    let opts = Options {
        max_queue_size: 1_000,
        batch_timeout: Duration::from_millis(50),
        export_timeout: Duration::ZERO,
        max_export_batch_size: 10,
        shipping_method: ShippingMethod::Async,
        workers: 2,
    };
    let proc = BatchItemProcessor::new(exporter.clone(), "test-abandoned", opts).unwrap();
    proc.start().await;
    proc.write((0..100).map(Arc::new).collect()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        tokio::time::timeout(Duration::from_secs(5), proc.shutdown())
            .await
            .is_err()
    );
    assert!(exporter.exported.lock().unwrap().is_empty());
    let text = xatu_common::metrics::gather_text();
    let dropped: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("xatu_processor_items_dropped_total{processor=\"test-abandoned\"}"))
        .collect();
    assert_eq!(
        dropped,
        ["xatu_processor_items_dropped_total{processor=\"test-abandoned\"} 100"]
    );
}

#[tokio::test]
async fn a_full_queue_counts_every_item_it_rejects() {
    let exporter = Arc::new(SlowExporter {
        delay: Duration::ZERO,
        exported: Mutex::default(),
    });
    let opts = Options {
        max_queue_size: 10,
        batch_timeout: Duration::from_secs(5),
        export_timeout: Duration::ZERO,
        max_export_batch_size: 10,
        shipping_method: ShippingMethod::Async,
        workers: 1,
    };
    let proc = BatchItemProcessor::new(exporter, "test-drop-count", opts).unwrap();
    assert!(proc.write((0..25).map(Arc::new).collect()).await.is_err());
    let dropped = xatu_common::metrics::gather_text()
        .lines()
        .find_map(|l| l.strip_prefix("xatu_processor_items_dropped_total{processor=\"test-drop-count\"} "))
        .map(str::to_string);
    assert_eq!(dropped.as_deref(), Some("15"));
}

#[tokio::test(start_paused = true)]
async fn a_batch_timeout_beyond_the_clock_never_fires() {
    let exporter = Arc::new(SlowExporter {
        delay: Duration::ZERO,
        exported: Mutex::default(),
    });
    let opts = Options {
        batch_timeout: Duration::MAX,
        export_timeout: Duration::ZERO,
        shipping_method: ShippingMethod::Sync,
        workers: 1,
        ..Options::default()
    };
    let proc = BatchItemProcessor::new(exporter.clone(), "test-endless-batch-timeout", opts).unwrap();
    proc.start().await;
    proc.write((0..3).map(Arc::new).collect()).await.unwrap();
    proc.shutdown().await.unwrap();
    let total: usize = exporter.exported.lock().unwrap().iter().map(|(_, n)| n).sum();
    assert_eq!(total, 3);
}

#[tokio::test(start_paused = true)]
async fn shutdown_exports_items_written_before_start() {
    let exporter = Arc::new(SlowExporter {
        delay: Duration::from_millis(10),
        exported: Mutex::default(),
    });
    let opts = Options {
        export_timeout: Duration::ZERO,
        ..Options::default()
    };
    let proc = BatchItemProcessor::new(exporter.clone(), "test-never-started", opts).unwrap();
    proc.write((0..10).map(Arc::new).collect()).await.unwrap();
    proc.shutdown().await.unwrap();
    let total: usize = exporter.exported.lock().unwrap().iter().map(|(_, n)| n).sum();
    assert_eq!(total, 10);
}

#[tokio::test(start_paused = true)]
async fn a_sync_write_cut_short_by_a_full_queue_returns_after_its_queued_items_are_exported() {
    let exporter = Arc::new(SlowExporter {
        delay: Duration::from_secs(1),
        exported: Mutex::default(),
    });
    let opts = Options {
        max_queue_size: 2,
        batch_timeout: Duration::from_secs(5),
        export_timeout: Duration::ZERO,
        max_export_batch_size: 2,
        shipping_method: ShippingMethod::Sync,
        workers: 2,
    };
    let proc = BatchItemProcessor::new(exporter.clone(), "test-sync-full", opts).unwrap();
    proc.start().await;
    let err = proc.write((0..4).map(Arc::new).collect()).await.unwrap_err();
    assert_eq!(err.to_string(), "queue is full");
    let total: usize = exporter.exported.lock().unwrap().iter().map(|(_, n)| n).sum();
    assert_eq!(total, 2);
}
