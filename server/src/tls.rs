//! Rookery's own HTTPS certificate.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};

use crate::AppState;
use crate::db::{get_setting, set_setting};

const CERTIFICATE: &str = "tls_certificate";
const PRIVATE_KEY: &str = "tls_private_key";

pub async fn server_config(state: &AppState) -> Result<(Arc<ServerConfig>, String)> {
    let (chain, key) = match (&state.config.tls_cert, &state.config.tls_key) {
        (Some(cert), Some(key)) => from_files(cert, key)?,
        _ => own_certificate(state).await?,
    };
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let pin = pin(chain.first().context("the HTTPS certificate is missing")?)?;
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .context("the HTTPS certificate cannot be used")?;
    // With HTTP/1.1 alone, six open tabs use every connection that a browser allows.
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok((Arc::new(config), pin))
}

/// What `curl --pinnedpubkey` compares: a certificate renewed with the same key keeps it.
fn pin(certificate: &CertificateDer<'_>) -> Result<String> {
    let (_, certificate) = x509_parser::parse_x509_certificate(certificate)
        .map_err(|error| anyhow!("cannot read the HTTPS certificate: {error}"))?;
    let digest = Sha256::digest(certificate.public_key().raw);
    let text = pem::encode(&pem::Pem::new("PIN", digest.to_vec()));
    let line = text.lines().nth(1).unwrap_or_default();
    Ok(line.trim().to_owned())
}

fn from_files(
    cert: &Path,
    key: &Path,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let read = |path: &Path| {
        std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))
    };
    let chain = CertificateDer::pem_slice_iter(&read(cert)?)
        .collect::<Result<Vec<_>, _>>()
        .with_context(|| format!("{} is not a PEM certificate", cert.display()))?;
    let key = PrivateKeyDer::from_pem_slice(&read(key)?)
        .with_context(|| format!("{} is not a PEM private key", key.display()))?;
    Ok((chain, key))
}

/// The certificate is created once and kept in the database, with its key encrypted.
async fn own_certificate(
    state: &AppState,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let secrets = state.secrets.clone();
    let (cert, key) = state
        .db
        .call(move |connection| {
            let transaction = connection.transaction()?;
            let saved = (
                get_setting(&transaction, CERTIFICATE)?,
                get_setting(&transaction, PRIVATE_KEY)?,
            );
            if let (Some(cert), Some(sealed)) = saved {
                return Ok((cert, secrets.open(PRIVATE_KEY, &sealed)?));
            }
            let names = vec!["rookery".to_owned(), "localhost".to_owned()];
            let new = rcgen::generate_simple_self_signed(names)
                .map_err(|error| anyhow!("cannot create the HTTPS certificate: {error}"))?;
            let cert = new.cert.der().to_vec();
            let key = new.signing_key.serialize_der();
            set_setting(&transaction, CERTIFICATE, &cert)?;
            set_setting(&transaction, PRIVATE_KEY, &secrets.seal(PRIVATE_KEY, &key)?)?;
            transaction.commit()?;
            Ok((cert, key))
        })
        .await?;
    Ok((
        vec![CertificateDer::from(cert)],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
    ))
}
