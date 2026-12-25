use anyhow::{anyhow, Context, Result};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;
use std::sync::Arc;
use tokio_rustls::TlsAcceptor;
use tracing::info;

pub struct TlsMaterial {
    pub acceptor: TlsAcceptor,
    pub sha256_fingerprint: String,
}

/// Loads existing TLS cert/key PEM files, or generates a self-signed certificate automatically
/// (so users without a domain can connect securely to a raw VPS IP with fingerprint pinning).
pub fn load_or_generate_tls(
    cert_path: &Path,
    key_path: &Path,
    public_host: Option<&str>,
) -> Result<TlsMaterial> {
    if !cert_path.exists() || !key_path.exists() {
        generate_self_signed(cert_path, key_path, public_host)?;
    }

    let certs = load_certs(cert_path)?;
    let key = load_private_key(key_path)?;
    let leaf = certs
        .first()
        .ok_or_else(|| anyhow!("certificate file {} contains no certs", cert_path.display()))?;
    let fingerprint = format_sha256_fingerprint(leaf.as_ref());

    let server_config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("failed building rustls ServerConfig")?;

    Ok(TlsMaterial {
        acceptor: TlsAcceptor::from(Arc::new(server_config)),
        sha256_fingerprint: fingerprint,
    })
}

fn generate_self_signed(
    cert_path: &Path,
    key_path: &Path,
    public_host: Option<&str>,
) -> Result<()> {
    let mut sans = vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ];
    if let Some(host) = public_host {
        if !host.is_empty() && !sans.iter().any(|s| s == host) {
            sans.push(host.to_string());
        }
    }

    let certified = rcgen::generate_simple_self_signed(sans)
        .context("failed generating self-signed TLS certificate")?;

    if let Some(parent) = cert_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    if let Some(parent) = key_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    fs::write(cert_path, certified.cert.pem())
        .with_context(|| format!("failed writing {}", cert_path.display()))?;
    fs::write(key_path, certified.key_pair.serialize_pem())
        .with_context(|| format!("failed writing {}", key_path.display()))?;

    info!(
        cert = %cert_path.display(),
        key = %key_path.display(),
        "Generated new self-signed TLS certificate"
    );
    Ok(())
}

fn load_certs(path: &Path) -> Result<Vec<CertificateDer<'static>>> {
    let f = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let mut reader = BufReader::new(f);
    let certs = rustls_pemfile::certs(&mut reader)
        .collect::<std::result::Result<Vec<_>, _>>()
        .with_context(|| format!("invalid PEM cert in {}", path.display()))?;
    Ok(certs)
}

fn load_private_key(path: &Path) -> Result<PrivateKeyDer<'static>> {
    let f = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let mut reader = BufReader::new(f);
    rustls_pemfile::private_key(&mut reader)
        .with_context(|| format!("invalid PEM private key in {}", path.display()))?
        .ok_or_else(|| anyhow!("no private key found in {}", path.display()))
}

pub fn format_sha256_fingerprint(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    let upper = hex::encode_upper(digest);
    upper
        .as_bytes()
        .chunks(2)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect::<Vec<_>>()
        .join(":")
}
