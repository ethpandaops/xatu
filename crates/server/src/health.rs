use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use tokio::sync::watch;
use tonic::{Request, Response, Status, codec::CompressionEncoding};

use crate::grpc::{ObservedStream, observe};

#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    unused_qualifications,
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

type Statuses = Arc<RwLock<HashMap<String, watch::Sender<Option<ServingStatus>>>>>;

/// The gRPC health service: `Check`, `Watch` (unknown
/// services stream `SERVICE_UNKNOWN`) and `List`, each instrumented with the
/// `grpc_server_*` metrics.
#[derive(Clone)]
pub struct Health {
    statuses: Statuses,
}

impl Default for Health {
    fn default() -> Self {
        let health = Self {
            statuses: Arc::default(),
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

    pub fn set(&self, service: &str, status: ServingStatus) {
        let mut statuses = self
            .statuses
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match statuses.get(service) {
            Some(tx) => {
                tx.send_if_modified(|v| {
                    let changed = *v != Some(status);
                    *v = Some(status);
                    changed
                });
            }
            None => {
                statuses.insert(service.to_string(), watch::channel(Some(status)).0);
            }
        }
    }

    fn get(&self, service: &str) -> Option<ServingStatus> {
        self.statuses
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(service)
            .and_then(|tx| *tx.borrow())
    }

    fn subscribe(&self, service: &str) -> watch::Receiver<Option<ServingStatus>> {
        self.statuses
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(service.to_string())
            .or_insert_with(|| watch::channel(None).0)
            .subscribe()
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
                .statuses
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .filter_map(|(name, tx)| tx.borrow().map(|s| (name.clone(), response(s))))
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
        let rx = self.subscribe(&request.get_ref().service);
        let stream = futures::stream::unfold((rx, true), |(mut rx, first)| async move {
            if !first && rx.changed().await.is_err() {
                return None;
            }
            let status = rx.borrow_and_update().unwrap_or(ServingStatus::ServiceUnknown);
            Some((Ok(response(status)), (rx, false)))
        });
        Ok(Response::new(ObservedStream::new(
            SERVICE,
            "Watch",
            Box::pin(stream),
        )))
    }
}
