use std::sync::Arc;

use anyhow::{Result, anyhow};
use tokio_util::sync::CancellationToken;
use xatu_common::output::{Admission, is_transient_write_error};
use xatu_proto::xatu::{ClientMeta, DecoratedEvent};

use super::Sentry;
use crate::otlp;

impl Sentry {
    /// The client meta of an OTLP event, once the beacon node metadata is
    /// ready. Its timestamps come from the sender, so no clock drift applies.
    pub(crate) fn otlp_client_meta(&self) -> Result<ClientMeta> {
        self.beacon.metadata_ready()?;
        if self.config.name.is_empty() {
            self.beacon.node_id_hash()?;
        }
        let mut meta = self.client_meta(0);
        meta.clock_drift = 0;
        Ok(meta)
    }

    /// Hands an OTLP event to every sink, skipping the synced check, and
    /// combines what the sinks report into the event's admission.
    pub(crate) async fn admit_otlp_event(
        &self,
        event: DecoratedEvent,
        client: Arc<ClientMeta>,
        cancel: CancellationToken,
    ) -> otlp::Admission {
        let event_type = self.dispatcher.record(&event, Some(&client));
        let event = Arc::new(event);
        let sinks = self.dispatcher.sinks();
        let (mut admitted, mut unknown, mut rejected, mut retryable) = (false, false, false, false);
        for (i, sink) in sinks.iter().enumerate() {
            if cancel.is_cancelled() {
                (rejected, retryable) = (true, true);
                break;
            }
            let (admission, result) = sink.admit_shared_meta_event(event.clone(), client.clone()).await;
            let transient = result.as_ref().err().is_some_and(is_transient_write_error);
            if let Err(e) = &result {
                self.dispatcher.log_sink_error(i, event_type, e);
            }
            match admission {
                Admission::Admitted => admitted = true,
                Admission::Filtered => {}
                Admission::Rejected => {
                    rejected = true;
                    retryable = retryable || transient;
                }
                Admission::Unknown => unknown = true,
            }
        }
        if rejected && (admitted || unknown) {
            otlp::Admission::Incomplete
        } else if retryable {
            otlp::Admission::Unavailable
        } else if rejected {
            otlp::Admission::Rejected
        } else if unknown || sinks.is_empty() {
            otlp::Admission::Unknown
        } else if admitted {
            otlp::Admission::Admitted
        } else {
            otlp::Admission::Filtered
        }
    }

    /// Starts the OTLP receiver when `otlp.enabled` is set.
    pub(crate) async fn start_otlp_receiver(self: &Arc<Self>) -> Result<()> {
        if !self.config.otlp.enabled {
            return Ok(());
        }
        let meta = Arc::downgrade(self);
        let emit = Arc::downgrade(self);
        let receiver = otlp::Receiver::new(
            self.config.otlp.clone(),
            Arc::new(move || {
                meta.upgrade()
                    .ok_or_else(|| anyhow!("sentry is stopped"))?
                    .otlp_client_meta()
            }),
            Arc::new(move |event, client, cancel| {
                let sentry = emit.upgrade();
                Box::pin(async move {
                    match sentry {
                        Some(s) => s.admit_otlp_event(event, client, cancel).await,
                        None => otlp::Admission::Unavailable,
                    }
                })
            }),
        )?;
        receiver.start().await?;
        *self.otlp.lock() = Some(Arc::new(receiver));
        Ok(())
    }

    pub(super) async fn stop_otlp_receiver(&self) {
        let receiver = self.otlp.lock().take();
        if let Some(receiver) = receiver {
            receiver.stop().await;
        }
    }
}
