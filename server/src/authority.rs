//! The public certificate of an authority that the user already has. Rookery only keeps it
//! and shows how to make a container trust it.

use serde::Serialize;
use sha2::{Digest, Sha256};
use x509_parser::prelude::{FromDer, X509Certificate};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Authority {
    /// Written again from its bytes, so nothing else that was pasted is in it.
    pub pem: String,
    pub name: String,
    pub expires: i64,
    pub fingerprint: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AuthorityError {
    #[error("This text has a private key. Paste only the certificate")]
    PrivateKey,
    #[error("Paste exactly one certificate")]
    NotOne,
    #[error("This certificate cannot sign others")]
    NotAuthority,
    #[error("This certificate has expired")]
    Expired,
}

pub fn read(text: &str, now: i64) -> Result<Authority, AuthorityError> {
    if text.contains("PRIVATE KEY") {
        return Err(AuthorityError::PrivateKey);
    }
    let found = pem::parse_many(text).map_err(|_| AuthorityError::NotOne)?;
    let [one] = found.as_slice() else {
        return Err(AuthorityError::NotOne);
    };
    if one.tag() != "CERTIFICATE" {
        return Err(AuthorityError::NotOne);
    }
    let der = one.contents();
    let (rest, certificate) = X509Certificate::from_der(der).map_err(|_| AuthorityError::NotOne)?;
    if !rest.is_empty() {
        return Err(AuthorityError::NotOne);
    }
    let signs = certificate.key_usage().ok().flatten();
    let signs = signs.is_none_or(|usage| usage.value.key_cert_sign());
    if !certificate.is_ca() || !signs {
        return Err(AuthorityError::NotAuthority);
    }
    let expires = certificate.validity().not_after.timestamp();
    if expires <= now {
        return Err(AuthorityError::Expired);
    }
    let subject = certificate.subject();
    let name = subject.iter_common_name().next();
    let name = name.and_then(|name| name.as_str().ok()).map(str::to_owned);
    let digest = Sha256::digest(der);
    let pairs: Vec<_> = digest.iter().map(|byte| format!("{byte:02X}")).collect();
    let config = pem::EncodeConfig::new().set_line_ending(pem::LineEnding::LF);
    Ok(Authority {
        pem: pem::encode_config(&pem::Pem::new("CERTIFICATE", der), config),
        name: name.unwrap_or_else(|| subject.to_string()),
        expires,
        fingerprint: pairs.join(":"),
    })
}

#[cfg(test)]
mod tests {
    use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair, KeyUsagePurpose};

    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn authority(change: impl FnOnce(&mut CertificateParams)) -> (String, String) {
        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(DnType::CommonName, "Example authority");
        params.not_after = rcgen::date_time_ymd(2040, 1, 1);
        change(&mut params);
        let key = KeyPair::generate().unwrap();
        (params.self_signed(&key).unwrap().pem(), key.serialize_pem())
    }

    #[test]
    fn authority_is_read() {
        let (text, _) = authority(|_| {});
        let noise = format!(
            "subject=CN = x\r\nsecret note\r\n{}\r\nmore",
            text.replace('\n', "\r\n")
        );
        let found = read(&noise, NOW).unwrap();
        assert_eq!(found.name, "Example authority");
        assert_eq!(found.expires, 2_208_988_800);
        assert_eq!(found.fingerprint.len(), 95);
        assert!(found.pem.starts_with("-----BEGIN CERTIFICATE-----\n"));
        assert!(found.pem.ends_with("-----END CERTIFICATE-----\n"));
        assert!(!found.pem.contains("note") && !found.pem.contains('\r'));
        assert_eq!(read(&found.pem, NOW).unwrap(), found);
        let usage = |usages: Vec<_>| authority(|params| params.key_usages = usages).0;
        assert!(read(&usage(vec![KeyUsagePurpose::KeyCertSign]), NOW).is_ok());
        let other = usage(vec![KeyUsagePurpose::DigitalSignature]);
        assert_eq!(read(&other, NOW), Err(AuthorityError::NotAuthority));
    }

    #[test]
    fn authority_refuses_the_rest() {
        let (text, key) = authority(|_| {});
        let with_key = format!("{text}{key}");
        assert_eq!(read(&with_key, NOW), Err(AuthorityError::PrivateKey));
        assert_eq!(read(&key, NOW), Err(AuthorityError::PrivateKey));
        let two = format!("{text}{}", authority(|_| {}).0);
        for text in [
            two.as_str(),
            "",
            "x",
            "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----",
        ] {
            assert_eq!(read(text, NOW), Err(AuthorityError::NotOne), "{text}");
        }
        let server = authority(|params| params.is_ca = IsCa::ExplicitNoCa).0;
        assert_eq!(read(&server, NOW), Err(AuthorityError::NotAuthority));
        let server = authority(|params| params.is_ca = IsCa::NoCa).0;
        assert_eq!(read(&server, NOW), Err(AuthorityError::NotAuthority));
        let old = authority(|params| params.not_after = rcgen::date_time_ymd(2020, 1, 1)).0;
        assert_eq!(read(&old, NOW), Err(AuthorityError::Expired));
    }
}
