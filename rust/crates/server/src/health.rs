use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{Arc, RwLock},
};

use tokio::sync::watch;
use tonic::{
    Request, Response, Status,
    body::Body,
    codec::CompressionEncoding,
    codegen::{BoxFuture, Context, EnabledCompressionEncodings, Poll, Service, StdError, http},
    server::{NamedService, UnaryService},
};
use tonic_health::pb::{
    HealthCheckRequest, HealthCheckResponse,
    health_check_response::ServingStatus,
    health_server::{Health as HealthApi, HealthServer},
};

use crate::grpc::{ObservedStream, observe};

const SERVICE: &str = "grpc.health.v1.Health";

type Statuses = Arc<RwLock<HashMap<String, watch::Sender<Option<ServingStatus>>>>>;

/// `grpc.health.v1.HealthListRequest`, which `tonic-health` does not generate.
#[derive(Clone, PartialEq, prost::Message)]
pub struct HealthListRequest {}

/// `grpc.health.v1.HealthListResponse`, which `tonic-health` does not generate.
#[derive(Clone, PartialEq, prost::Message)]
pub struct HealthListResponse {
    #[prost(map = "string, message", tag = "1")]
    pub statuses: HashMap<String, HealthCheckResponse>,
}

/// The gRPC health service with grpc-go's semantics: `Check`, `Watch` (unknown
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

    pub fn service(&self) -> HealthService {
        HealthService {
            server: HealthServer::new(self.clone())
                .accept_compressed(CompressionEncoding::Gzip)
                .send_compressed(CompressionEncoding::Gzip),
            health: self.clone(),
        }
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

struct List(Health);

impl UnaryService<HealthListRequest> for List {
    type Response = HealthListResponse;
    type Future = BoxFuture<Response<HealthListResponse>, Status>;

    fn call(&mut self, _request: Request<HealthListRequest>) -> Self::Future {
        let health = self.0.clone();
        Box::pin(async move {
            observe(SERVICE, "List", async {
                let statuses = health
                    .statuses
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .iter()
                    .filter_map(|(name, tx)| tx.borrow().map(|s| (name.clone(), response(s))))
                    .collect();
                Ok(Response::new(HealthListResponse { statuses }))
            })
            .await
        })
    }
}

/// `HealthServer` plus the `List` method.
#[derive(Clone)]
pub struct HealthService {
    server: HealthServer<Health>,
    health: Health,
}

impl NamedService for HealthService {
    const NAME: &'static str = SERVICE;
}

impl<B> Service<http::Request<B>> for HealthService
where
    B: tonic::codegen::Body + Send + 'static,
    B::Error: Into<StdError> + Send + 'static,
{
    type Response = http::Response<Body>;
    type Error = Infallible;
    type Future = BoxFuture<Self::Response, Self::Error>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: http::Request<B>) -> Self::Future {
        if req.uri().path() != "/grpc.health.v1.Health/List" {
            return self.server.call(req);
        }
        let list = List(self.health.clone());
        Box::pin(async move {
            let mut gzip = EnabledCompressionEncodings::default();
            gzip.enable(CompressionEncoding::Gzip);
            let mut grpc = tonic::server::Grpc::new(tonic_prost::ProstCodec::default())
                .apply_compression_config(gzip, gzip);
            Ok(grpc.unary(list, req).await)
        })
    }
}
