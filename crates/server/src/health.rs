use std::{collections::HashMap, convert::Infallible, sync::Arc};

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

/// `grpc.health.v1.HealthListRequest`, which `tonic-health` does not generate.
#[derive(Clone, PartialEq, prost::Message)]
pub struct HealthListRequest {}

/// `grpc.health.v1.HealthListResponse`, which `tonic-health` does not generate.
#[derive(Clone, PartialEq, prost::Message)]
pub struct HealthListResponse {
    #[prost(map = "string, message", tag = "1")]
    pub statuses: HashMap<String, HealthCheckResponse>,
}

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

struct List(Health);

impl UnaryService<HealthListRequest> for List {
    type Response = HealthListResponse;
    type Future = BoxFuture<Response<HealthListResponse>, Status>;

    fn call(&mut self, _request: Request<HealthListRequest>) -> Self::Future {
        let health = self.0.clone();
        Box::pin(async move {
            observe(SERVICE, "List", async {
                let statuses = health
                    .state
                    .borrow()
                    .statuses
                    .iter()
                    .map(|(name, status)| (name.clone(), response(*status)))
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
