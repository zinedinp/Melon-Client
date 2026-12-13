//! `Crypt`'s PEM reading: the services' RSA keys as text, up to their DER bytes.

use std::fmt;

/// `Crypt.PEM_RSA_PRIVATE_KEY_HEADER`.
pub const PEM_RSA_PRIVATE_KEY_HEADER: &str = "-----BEGIN RSA PRIVATE KEY-----";
/// `Crypt.PEM_RSA_PRIVATE_KEY_FOOTER`.
pub const PEM_RSA_PRIVATE_KEY_FOOTER: &str = "-----END RSA PRIVATE KEY-----";
/// `Crypt.RSA_PUBLIC_KEY_HEADER`.
pub const RSA_PUBLIC_KEY_HEADER: &str = "-----BEGIN RSA PUBLIC KEY-----";
/// `Crypt.RSA_PUBLIC_KEY_FOOTER`.
pub const RSA_PUBLIC_KEY_FOOTER: &str = "-----END RSA PUBLIC KEY-----";

/// A PEM body that isn't MIME base64 (`CryptException`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PemError(String);

impl fmt::Display for PemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PemError {}

/// `Crypt.rsaStringToKey` up to the key bytes: the text between header and footer, MIME base64-decoded.
///
/// # Errors
///
/// When the footer is missing after a header, or the body isn't base64.
pub fn pem_to_der(input: &str, header: &str, footer: &str) -> Result<Vec<u8>, PemError> {
    let body = match input.find(header) {
        Some(begin) => {
            let begin = begin + header.len();
            let end = input[begin..]
                .find(footer)
                .ok_or_else(|| PemError(format!("Missing {footer}")))?;
            &input[begin..begin + end]
        }
        None => input,
    };
    mime_decode(body)
}

/// `Crypt.stringToPemRsaPrivateKey` up to the PKCS#8 DER bytes.
///
/// # Errors
///
/// See [`pem_to_der`].
pub fn private_key_der(pem: &str) -> Result<Vec<u8>, PemError> {
    pem_to_der(pem, PEM_RSA_PRIVATE_KEY_HEADER, PEM_RSA_PRIVATE_KEY_FOOTER)
}

/// `Crypt.stringToRsaPublicKey` up to the X.509 `SubjectPublicKeyInfo` DER bytes.
///
/// # Errors
///
/// See [`pem_to_der`].
pub fn public_key_der(pem: &str) -> Result<Vec<u8>, PemError> {
    pem_to_der(pem, RSA_PUBLIC_KEY_HEADER, RSA_PUBLIC_KEY_FOOTER)
}

/// `Base64.getMimeDecoder().decode`: characters outside the alphabet are skipped.
fn mime_decode(text: &str) -> Result<Vec<u8>, PemError> {
    let mut clean: String = text
        .chars()
        .filter(|&c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
        .collect();
    // The MIME decoder stops at the first padding character.
    if let Some(pad) = clean.find('=') {
        let end = clean[pad..]
            .find(|c| c != '=')
            .map_or(clean.len(), |len| pad + len);
        clean.truncate(end);
    }
    crate::util::base64::decode(&clean).ok_or_else(|| PemError("Invalid base64".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pem_strips_header_and_footer() {
        let pem = "-----BEGIN RSA PUBLIC KEY-----\nAAEC\nAwQ=\n-----END RSA PUBLIC KEY-----\n";
        assert_eq!(public_key_der(pem).unwrap(), vec![0, 1, 2, 3, 4]);
        let private =
            "-----BEGIN RSA PRIVATE KEY-----\r\nAAECAwQF\r\n-----END RSA PRIVATE KEY-----";
        assert_eq!(private_key_der(private).unwrap(), vec![0, 1, 2, 3, 4, 5]);
        // Without a header the whole text is the body, as in `rsaStringToKey`.
        assert_eq!(public_key_der("AAEC").unwrap(), vec![0, 1, 2]);
        assert!(public_key_der("-----BEGIN RSA PUBLIC KEY-----\nAAEC").is_err());
        assert!(
            private_key_der("-----BEGIN RSA PRIVATE KEY-----\nA\n-----END RSA PRIVATE KEY-----")
                .is_err()
        );
    }
}
