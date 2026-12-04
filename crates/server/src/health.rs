use std::{collections::HashMap, sync::Arc};

use tokio::sync::watch;
use tonic::{Request, Response, Status, codec::CompressionEncoding};

use crate::grpc::{ObservedStream, observe};

#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    unused_qualifications,
    rustdoc::bare_urls,
    reason = "tonic and prost generated code"
)]
mod pb {
    include!(concat!(env!("OUT_DIR"), "/grpc.health.v1.rs"));
}

use pb::{
    HealthCheckRequest, HealthCheckResponse, HealthListRequest, HealthListResponse,
    health_server::Health as HealthApi,
};
pub use pb::{health_check_response::ServingStatus, health_server::HealthServer};

const SERVICE: &str = "grpc.health.v1.Health";

#[derive(Default)]
struct State {
    statuses: HashMap<String, ServingStatus>,
    shut_down: bool,
}

/// The gRPC health service: `Check`, `Watch` (unknown
/// services stream `SERVICE_UNKNOWN`) and `List`, each instrumented with the
/// `grpc_server_*` metrics.
#[derive(Clone)]
pub struct Health {
    state: Arc<watch::Sender<State>>,
}

impl Default for Health {
    fn default() -> Self {
        let health = Self {
            state: Arc::new(watch::Sender::new(State::default())),
        };
        health.set("", ServingStatus::Serving);
        health
    }
}

impl Health {
    pub fn methods() -> Vec<(String, &'static str)> {
        vec![
            ("Check".into(), "unary"),
            ("List".into(), "unary"),
            ("Watch".into(), "server_stream"),
        ]
    }

    /// Sets the status of `service` (`""` is the whole server), unless the
    /// health service has shut down.
    pub fn set(&self, service: &str, status: ServingStatus) {
        self.state.send_if_modified(|s| {
            !s.shut_down && s.statuses.insert(service.to_string(), status) != Some(status)
        });
    }

    /// Marks every service `NOT_SERVING`, ends every `Watch` stream once it has
    /// sent that, and ignores later updates.
    pub fn shutdown(&self) {
        self.state.send_modify(|s| {
            s.shut_down = true;
            s.statuses
                .values_mut()
                .for_each(|status| *status = ServingStatus::NotServing);
        });
    }

    fn get(&self, service: &str) -> Option<ServingStatus> {
        self.state.borrow().statuses.get(service).copied()
    }

    pub fn service(&self) -> HealthServer<Self> {
        HealthServer::new(self.clone())
            .accept_compressed(CompressionEncoding::Gzip)
            .send_compressed(CompressionEncoding::Gzip)
    }
}

fn response(status: ServingStatus) -> HealthCheckResponse {
    HealthCheckResponse {
        status: status as i32,
    }
}

#[tonic::async_trait]
impl HealthApi for Health {
    async fn check(
        &self,
        request: Request<HealthCheckRequest>,
    ) -> Result<Response<HealthCheckResponse>, Status> {
        observe(SERVICE, "Check", async {
            self.get(&request.get_ref().service)
                .map(|s| Response::new(response(s)))
                .ok_or_else(|| Status::not_found("unknown service"))
        })
        .await
    }

    async fn list(
        &self,
        _request: Request<HealthListRequest>,
    ) -> Result<Response<HealthListResponse>, Status> {
        observe(SERVICE, "List", async {
            let statuses = self
                .state
                .borrow()
                .statuses
                .iter()
                .map(|(name, status)| (name.clone(), response(*status)))
                .collect();
            Ok(Response::new(HealthListResponse { statuses }))
        })
        .await
    }

    type WatchStream = ObservedStream<HealthCheckResponse>;

    async fn watch(
        &self,
        request: Request<HealthCheckRequest>,
    ) -> Result<Response<Self::WatchStream>, Status> {
        let watcher = Watcher {
            rx: self.state.subscribe(),
            service: request.into_inner().service,
            sent: None,
        };
        let stream = futures::stream::unfold(watcher, |mut w| async move {
            let status = w.next().await?;
            Some((Ok(response(status)), w))
        });
        Ok(Response::new(ObservedStream::new(
            SERVICE,
            "Watch",
            Box::pin(stream),
        )))
    }
}

struct Watcher {
    rx: watch::Receiver<State>,
    service: String,
    sent: Option<ServingStatus>,
}

impl Watcher {
    async fn next(&mut self) -> Option<ServingStatus> {
        loop {
            let (status, shut_down) = {
                let state = self.rx.borrow_and_update();
                let status = state.statuses.get(&self.service).copied();
                (status.unwrap_or(ServingStatus::ServiceUnknown), state.shut_down)
            };
            if self.sent != Some(status) {
                self.sent = Some(status);
                return Some(status);
            }
            if shut_down || self.rx.changed().await.is_err() {
                return None;
            }
        }
    }
}
