use anyhow::{anyhow, Context, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, Error as RustlsError, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::net::TcpStream;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};
use url::Url;

/// Custom rustls verifier that checks an exact SHA-256 leaf certificate fingerprint
/// (or optionally skips verification in local development mode).
#[derive(Debug)]
struct PinnedFingerprintVerifier {
    expected_hex_upper: Option<String>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl PinnedFingerprintVerifier {
    fn new(fingerprint: Option<&str>) -> Self {
        let normalized = fingerprint.map(|fp| {
            fp.chars()
                .filter(|c| c.is_ascii_hexdigit())
                .collect::<String>()
                .to_ascii_uppercase()
        });
        Self {
            expected_hex_upper: normalized,
            provider: Arc::new(rustls::crypto::ring::default_provider()),
        }
    }
}

impl ServerCertVerifier for PinnedFingerprintVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        if let Some(expected) = &self.expected_hex_upper {
            let actual = hex::encode_upper(Sha256::digest(end_entity.as_ref()));
            if &actual != expected {
                return Err(RustlsError::General(format!(
                    "TLS certificate SHA-256 fingerprint mismatch: expected {}, got {}",
                    expected, actual
                )));
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub fn build_tls_connector(
    cert_fingerprint: Option<&str>,
    insecure_tls: bool,
) -> Result<Connector> {
    let config = if let Some(fp) = cert_fingerprint.filter(|s| !s.trim().is_empty()) {
        ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(PinnedFingerprintVerifier::new(Some(fp))))
            .with_no_client_auth()
    } else if insecure_tls {
        ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(PinnedFingerprintVerifier::new(None)))
            .with_no_client_auth()
    } else {
        let mut root_store = RootCertStore::empty();
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        ClientConfig::builder()
            .with_root_certificates(root_store)
            .with_no_client_auth()
    };

    Ok(Connector::Rustls(Arc::new(config)))
}

pub async fn connect_signaling_ws(
    server_url: &str,
    cert_fingerprint: Option<&str>,
    insecure_tls: bool,
) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>> {
    let parsed = Url::parse(server_url)
        .with_context(|| format!("invalid signaling server URL: {}", server_url))?;
    let scheme = parsed.scheme();

    if scheme == "ws" {
        let (ws, _) = tokio_tungstenite::connect_async(server_url)
            .await
            .with_context(|| format!("failed connecting to {}", server_url))?;
        return Ok(ws);
    }

    if scheme != "wss" {
        return Err(anyhow!("unsupported URL scheme '{}', expected ws:// or wss://", scheme));
    }

    let connector = build_tls_connector(cert_fingerprint, insecure_tls)?;
    let (ws, _) = tokio_tungstenite::connect_async_tls_with_config(
        server_url,
        None,
        false,
        Some(connector),
    )
    .await
    .with_context(|| format!("failed TLS connecting to {}", server_url))?;
    Ok(ws)
}
