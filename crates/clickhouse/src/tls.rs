use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::connect::HttpConnector;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};

use crate::config::TlsConfig;

const TCP_KEEPALIVE: std::time::Duration = std::time::Duration::from_secs(60);

pub(crate) fn client_config(tls: &TlsConfig) -> Result<ClientConfig> {
    let provider = Arc::new(ring::default_provider());
    let mut roots = RootCertStore::empty();
    if tls.ca_file.is_empty() {
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    } else {
        let pem = std::fs::read(&tls.ca_file).map_err(|e| anyhow!("tls: reading CA file: {e}"))?;
        let certs = CertificateDer::pem_slice_iter(&pem).filter_map(Result::ok);
        let (added, _) = roots.add_parsable_certificates(certs);
        if added == 0 {
            bail!("tls: CA file {:?} contains no valid certificates", tls.ca_file);
        }
    }
    let builder =
        ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions()?;
    let builder = if tls.insecure_skip_verify {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(SkipVerify(provider)))
    } else {
        builder.with_root_certificates(roots)
    };
    if !tls.cert_file.is_empty() && !tls.key_file.is_empty() {
        let load = || -> Result<ClientConfig> {
            let chain = CertificateDer::pem_file_iter(&tls.cert_file)?.collect::<Result<Vec<_>, _>>()?;
            let key = PrivateKeyDer::from_pem_file(&tls.key_file)?;
            Ok(builder.with_client_auth_cert(chain, key)?)
        };
        return load().map_err(|e| anyhow!("tls: loading client certificate: {e}"));
    }
    Ok(builder.with_no_client_auth())
}

pub(crate) fn connector(tls: &TlsConfig) -> Result<HttpsConnector<HttpConnector>> {
    let mut http = HttpConnector::new();
    http.set_keepalive(Some(TCP_KEEPALIVE));
    http.enforce_http(false);
    Ok(hyper_rustls::HttpsConnectorBuilder::new()
        .with_tls_config(client_config(tls)?)
        .https_or_http()
        .enable_http1()
        .wrap_connector(http))
}

#[derive(Debug)]
struct SkipVerify(Arc<CryptoProvider>);

impl ServerCertVerifier for SkipVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use crate::Writer;
    use crate::config::ClickHouseConfig;
    use crate::telemetry::Metrics;

    #[test]
    fn tls_files_apply_when_the_dsn_turns_tls_on() {
        for dsn in [
            "clickhouses://h/db",
            "https://h/db",
            "clickhouse://h/db?secure=true",
        ] {
            let cfg: ClickHouseConfig =
                serde_yaml::from_str(&format!("dsn: {dsn}\ntls: {{caFile: /nonexistent/ca.pem}}")).unwrap();

            let err = Writer::new(&cfg, Metrics::new("xatu", "dsn_tls_test")).err();

            assert!(
                err.as_ref()
                    .is_some_and(|e| format!("{e:#}").contains("reading CA file")),
                "{dsn}: {err:?}"
            );
        }
    }
}
