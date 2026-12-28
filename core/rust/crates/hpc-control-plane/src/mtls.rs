//! Mutual TLS (`mTLS`) transport and X.509 certificate utilities using `rustls` (`H5`).

use crate::ControlPlaneError;
use base64::Engine as _;
use rustls::server::WebPkiClientVerifier;
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::sync::Arc;

/// Computes lowercase `sha256:<64hex>` digest of a file (e.g., cluster manifest or CA PEM).
pub fn file_sha256_digest(path: &std::path::Path) -> Result<String, ControlPlaneError> {
    let bytes = std::fs::read(path)?;
    let mut h = Sha256::new();
    h.update(&bytes);
    Ok(hpc_contracts::format_sha256_digest(&h.finalize()))
}

/// Computes lowercase `sha256:<64hex>` fingerprint of a DER-encoded X.509 certificate.
#[must_use]
pub fn cert_der_sha256(cert: &CertificateDer<'_>) -> String {
    let mut h = Sha256::new();
    h.update(cert.as_ref());
    hpc_contracts::format_sha256_digest(&h.finalize())
}

/// Decodes all PEM blocks matching `tag_contains` into raw DER byte buffers.
pub fn decode_pem_blocks(pem: &str, tag_contains: &str) -> Result<Vec<Vec<u8>>, ControlPlaneError> {
    let mut results = Vec::new();
    let mut in_block = false;
    let mut b64 = String::new();
    for line in pem.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("-----BEGIN ") {
            if rest.contains(tag_contains) {
                in_block = true;
                b64.clear();
            }
            continue;
        }
        if trimmed.starts_with("-----END ") && in_block {
            in_block = false;
            let der = base64::engine::general_purpose::STANDARD
                .decode(b64.as_bytes())
                .map_err(|e| ControlPlaneError::Mtls(format!("invalid PEM base64: {e}")))?;
            results.push(der);
            continue;
        }
        if in_block {
            b64.push_str(trimmed);
        }
    }
    if results.is_empty() {
        return Err(ControlPlaneError::Mtls(format!(
            "no PEM block containing `{tag_contains}` found"
        )));
    }
    Ok(results)
}

pub fn load_certs_from_pem(pem: &str) -> Result<Vec<CertificateDer<'static>>, ControlPlaneError> {
    let blocks = decode_pem_blocks(pem, "CERTIFICATE")?;
    Ok(blocks.into_iter().map(CertificateDer::from).collect())
}

pub fn load_private_key_from_pem(pem: &str) -> Result<PrivateKeyDer<'static>, ControlPlaneError> {
    let blocks = decode_pem_blocks(pem, "PRIVATE KEY")?;
    let der = blocks
        .into_iter()
        .next()
        .ok_or_else(|| ControlPlaneError::Mtls("missing private key PEM block".into()))?;
    Ok(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(der)))
}

#[allow(deprecated)] // Only `ring` CryptoProvider is vendored in workspace Cargo.lock
fn ring_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Builds a `rustls::ServerConfig` enforcing mandatory client X.509 mTLS certificates.
pub fn build_mtls_server_config(
    ca_cert_pem: &str,
    server_cert_pem: &str,
    server_key_pem: &str,
) -> Result<Arc<ServerConfig>, ControlPlaneError> {
    let ca_certs = load_certs_from_pem(ca_cert_pem)?;
    let mut roots = RootCertStore::empty();
    for c in ca_certs {
        roots
            .add(c)
            .map_err(|e| ControlPlaneError::Mtls(format!("invalid CA cert: {e}")))?;
    }
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), ring_provider())
        .build()
        .map_err(|e| ControlPlaneError::Mtls(format!("client verifier build failed: {e}")))?;

    let server_chain = load_certs_from_pem(server_cert_pem)?;
    let server_key = load_private_key_from_pem(server_key_pem)?;
    let cfg = ServerConfig::builder_with_provider(ring_provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| ControlPlaneError::Mtls(format!("TLS protocol setup failed: {e}")))?
        .with_client_cert_verifier(verifier)
        .with_single_cert(server_chain, server_key)
        .map_err(|e| ControlPlaneError::Mtls(format!("invalid server cert/key: {e}")))?;
    Ok(Arc::new(cfg))
}

/// Builds a `rustls::ClientConfig` presenting an agent mTLS certificate and validating the controller CA.
pub fn build_mtls_client_config(
    ca_cert_pem: &str,
    client_cert_pem: &str,
    client_key_pem: &str,
) -> Result<Arc<ClientConfig>, ControlPlaneError> {
    let ca_certs = load_certs_from_pem(ca_cert_pem)?;
    let mut roots = RootCertStore::empty();
    for c in ca_certs {
        roots
            .add(c)
            .map_err(|e| ControlPlaneError::Mtls(format!("invalid CA cert: {e}")))?;
    }
    let client_chain = load_certs_from_pem(client_cert_pem)?;
    let client_key = load_private_key_from_pem(client_key_pem)?;
    let cfg = ClientConfig::builder_with_provider(ring_provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| ControlPlaneError::Mtls(format!("TLS protocol setup failed: {e}")))?
        .with_root_certificates(roots)
        .with_client_auth_cert(client_chain, client_key)
        .map_err(|e| ControlPlaneError::Mtls(format!("invalid client cert/key: {e}")))?;
    Ok(Arc::new(cfg))
}

/// Sends a single NDJSON line request over an mTLS TCP socket and reads the JSON response line.
pub fn send_mtls_json_line(
    addr: &str,
    server_name: &str,
    client_config: Arc<ClientConfig>,
    json_line: &str,
    timeout: std::time::Duration,
) -> Result<String, ControlPlaneError> {
    let stream = std::net::TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    let sname: ServerName<'static> = ServerName::try_from(server_name.to_string())
        .map_err(|e| ControlPlaneError::Mtls(format!("invalid server DNS/IP name: {e}")))?;
    let conn = rustls::ClientConnection::new(client_config, sname)
        .map_err(|e| ControlPlaneError::Mtls(format!("ClientConnection init failed: {e}")))?;
    let mut tls = rustls::StreamOwned::new(conn, stream);
    tls.write_all(json_line.as_bytes())?;
    if !json_line.ends_with('\n') {
        tls.write_all(b"\n")?;
    }
    tls.flush()?;

    let mut reader = BufReader::new(tls);
    let mut resp = String::new();
    reader.read_line(&mut resp)?;
    Ok(resp.trim().to_string())
}
