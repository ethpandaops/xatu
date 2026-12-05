use std::{sync::Arc, time::Duration};

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use opentelemetry_http::{Bytes, HttpClient, HttpError, Request, Response};
use opentelemetry_otlp::{Compression, RetryPolicy, SpanExporter, WithExportConfig, WithHttpConfig};
use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
};

use super::config::{RetryConfig, TlsConfig, TracingConfig};

const DEFAULT_EXPORT_TIMEOUT: Duration = Duration::from_secs(10);
const BATCH_EXPORT_TIMEOUT: Duration = Duration::from_secs(30);

fn endpoint_url(config: &TracingConfig) -> Option<String> {
    let scheme = if config.insecure { "http" } else { "https" };
    let path = match config.url_path.as_str() {
        "" => "/v1/traces".to_string(),
        p if p.starts_with('/') => p.to_string(),
        p => format!("/{p}"),
    };
    if !config.endpoint.is_empty() {
        return Some(format!("{scheme}://{}{path}", config.endpoint));
    }
    let from_env = [
        "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
        "OTEL_EXPORTER_OTLP_ENDPOINT",
    ]
    .iter()
    .any(|v| std::env::var(v).is_ok_and(|s| !s.is_empty()));
    (!from_env).then(|| format!("{scheme}://localhost:4318{path}"))
}

pub(super) fn exporter(config: &TracingConfig) -> Result<SpanExporter> {
    let attempt_timeout = if config.timeout.is_zero() {
        DEFAULT_EXPORT_TIMEOUT
    } else {
        config.timeout
    };
    let mut client = reqwest::blocking::Client::builder().timeout(attempt_timeout);
    match &config.tls {
        Some(tls) if !tls.server_name.is_empty() && !tls.insecure_skip_verify => {
            client = client.use_preconfigured_tls(verifying_server_name(tls)?);
        }
        Some(tls) => {
            client = client.danger_accept_invalid_certs(tls.insecure_skip_verify);
            if let Some(v) = tls_version(tls.min_version) {
                client = client.min_tls_version(v);
            }
            if let Some(v) = tls_version(tls.max_version) {
                client = client.max_tls_version(v);
            }
        }
        None => {}
    }
    let client = std::thread::spawn(move || client.build())
        .join()
        .map_err(|_| anyhow!("failed to build the OTLP HTTP client"))??;
    let retry = config.retry.clone().filter(|r| r.enabled).unwrap_or(RetryConfig {
        enabled: true,
        initial_interval: Duration::from_secs(5),
        max_interval: Duration::from_secs(30),
        max_elapsed_time: Duration::from_secs(60),
    });
    let budget = if retry.max_elapsed_time.is_zero() {
        BATCH_EXPORT_TIMEOUT
    } else {
        retry.max_elapsed_time.min(BATCH_EXPORT_TIMEOUT)
    };
    let policy = RetryPolicy::recommended()
        .with_max_retries(usize::MAX)
        .with_initial_delay(retry.initial_interval)
        .with_max_delay(retry.max_interval)
        .with_max_jitter(retry.initial_interval / 2);
    let mut builder = SpanExporter::builder()
        .with_http()
        .with_http_client(OtlpClient(client))
        .with_timeout(budget)
        .with_retry_policy(policy);
    if let Some(url) = endpoint_url(config) {
        builder = builder.with_endpoint(url);
    }
    if !config.headers.is_empty() {
        builder = builder.with_headers(config.headers.clone().into_iter().collect());
    }
    if config.compression {
        builder = builder.with_compression(Compression::Gzip);
    }
    Ok(builder.build()?)
}

fn verifying_server_name(tls: &TlsConfig) -> Result<rustls::ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = Arc::new(rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    });
    let verifier =
        rustls::client::WebPkiServerVerifier::builder_with_provider(roots, provider.clone()).build()?;
    let name = ServerName::try_from(tls.server_name.clone())
        .map_err(|e| anyhow!("tls.servername {:?}: {e}", tls.server_name))?;
    let versions: Vec<&'static rustls::SupportedProtocolVersion> = [
        (0x0303, &rustls::version::TLS12),
        (0x0304, &rustls::version::TLS13),
    ]
    .into_iter()
    .filter(|(v, _)| tls_version(tls.min_version).is_none() || *v >= tls.min_version)
    .filter(|(v, _)| tls_version(tls.max_version).is_none() || *v <= tls.max_version)
    .map(|(_, version)| version)
    .collect();
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&versions)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(VerifyAs { name, verifier }))
        .with_no_client_auth())
}

#[derive(Debug)]
struct VerifyAs {
    name: ServerName<'static>,
    verifier: Arc<rustls::client::WebPkiServerVerifier>,
}

impl ServerCertVerifier for VerifyAs {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.verifier
            .verify_server_cert(end_entity, intermediates, &self.name, ocsp_response, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.verifier.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.verifier.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.verifier.supported_verify_schemes()
    }
}

fn tls_version(version: u16) -> Option<reqwest::tls::Version> {
    match version {
        0x0303 => Some(reqwest::tls::Version::TLS_1_2),
        0x0304 => Some(reqwest::tls::Version::TLS_1_3),
        _ => None,
    }
}

// The OTLP exporter runs on the SDK's batch thread, outside any Tokio runtime, so it needs a blocking client.
#[derive(Debug)]
struct OtlpClient(reqwest::blocking::Client);

#[async_trait]
impl HttpClient for OtlpClient {
    async fn send_bytes(&self, request: Request<Bytes>) -> Result<Response<Bytes>, HttpError> {
        let (parts, body) = request.into_parts();
        let rsp = self
            .0
            .request(parts.method, parts.uri.to_string())
            .headers(parts.headers)
            .body(body.to_vec())
            .send()
            .map_err(reqwest::Error::without_url)?;
        let mut out = Response::builder().status(rsp.status());
        if let Some(headers) = out.headers_mut() {
            headers.extend(rsp.headers().clone());
        }
        Ok(out.body(rsp.bytes()?)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn otlp_export_errors_leave_out_the_endpoint() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let request = Request::builder()
            .method("POST")
            .uri(format!(
                "http://USERSECRET:PASSSECRET@127.0.0.1:{port}/PATHSECRET?key=QUERYSECRET"
            ))
            .body(Bytes::new())
            .unwrap();
        let client = OtlpClient(reqwest::blocking::Client::new());
        let err = futures::executor::block_on(client.send_bytes(request)).unwrap_err();
        let err = format!("{:#}", anyhow!(err));
        for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET", "QUERYSECRET"] {
            assert!(!err.contains(secret), "{secret} in {err}");
        }
    }

    #[test]
    fn endpoint_scheme_and_path_rules() {
        let mut c = TracingConfig {
            endpoint: "tempo:4318".into(),
            ..TracingConfig::default()
        };
        assert_eq!(endpoint_url(&c).unwrap(), "https://tempo:4318/v1/traces");
        c.insecure = true;
        c.url_path = "otlp/v1/traces".into();
        assert_eq!(endpoint_url(&c).unwrap(), "http://tempo:4318/otlp/v1/traces");
    }
}
