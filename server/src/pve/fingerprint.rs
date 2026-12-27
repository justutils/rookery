//! Proxmox nodes sign their own certificates, so Rookery trusts one fingerprint per node.

use std::sync::{Arc, Mutex, PoisonError};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error, OtherError, SignatureScheme,
};
use sha2::{Digest, Sha256};

use super::client::{describe, http_client};
use super::{Endpoint, PveError};

/// Reads the SHA-256 fingerprint of a node's certificate, as "AA:BB:...".
/// The connection stops there: nothing is sent to the node.
pub async fn read_fingerprint(endpoint: &Endpoint) -> Result<String, PveError> {
    let pin = Pin::new(None);
    let http = http_client(&pin)?;
    let result = http.get(endpoint.url()).send().await;
    match (pin.refused(), result) {
        (Some(found), _) => Ok(found),
        (None, Err(error)) => Err(PveError::Unreachable(describe(&error))),
        (None, Ok(_)) => Err(PveError::Invalid("no certificate".to_owned())),
    }
}

/// Accepts only the expected certificate, and remembers any other one it saw.
#[derive(Debug)]
pub(super) struct Pin {
    expected: Option<String>,
    refused: Mutex<Option<String>>,
    provider: Arc<CryptoProvider>,
}

#[derive(Debug, thiserror::Error)]
#[error("the certificate fingerprint is not the expected one")]
struct WrongFingerprint;

impl Pin {
    pub fn new(expected: Option<&str>) -> Arc<Pin> {
        Arc::new(Pin {
            expected: expected.map(str::to_owned),
            refused: Mutex::default(),
            provider: Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        })
    }

    /// Takes the fingerprint of the last certificate that was refused.
    pub fn refused(&self) -> Option<String> {
        self.refused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    pub fn tls_config(self: &Arc<Self>) -> Result<ClientConfig, PveError> {
        Ok(ClientConfig::builder_with_provider(self.provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|error| PveError::Invalid(error.to_string()))?
            .dangerous()
            .with_custom_certificate_verifier(self.clone())
            .with_no_client_auth())
    }
}

impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let found = format_fingerprint(&Sha256::digest(end_entity));
        if self.expected.as_ref() == Some(&found) {
            return Ok(ServerCertVerified::assertion());
        }
        *self.refused.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
        let reason = OtherError(Arc::new(WrongFingerprint));
        Err(Error::InvalidCertificate(CertificateError::Other(reason)))
    }

    // The signature proves that the node holds the key of that certificate.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn format_fingerprint(digest: &[u8]) -> String {
    let pairs: Vec<_> = digest.iter().map(|byte| format!("{byte:02X}")).collect();
    pairs.join(":")
}
