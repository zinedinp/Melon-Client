//! TLS, one setup for every connection Melon makes: aws-lc-rs as the provider and Mozilla's
//! roots from webpki-roots, which is what ureq picks by itself. [`client_config`] is it for the
//! connections Melon opens itself (the services' signaling WebSocket), [`ureq_config`] the same
//! for a ureq agent (the services' HTTP client).

use std::sync::Arc;

use rustls::crypto::CryptoProvider;
use rustls::{ClientConfig, RootCertStore};

/// The crypto provider: aws-lc-rs, ureq's default.
#[must_use]
pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// The roots: webpki-roots' Mozilla set (ureq's `RootCerts::WebPki`).
#[must_use]
pub fn root_store() -> RootCertStore {
    RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    }
}

/// A rustls client: [`provider`] with its safe default protocol versions (TLS 1.2 and 1.3),
/// [`root_store`] and no client certificate.
///
/// # Errors
///
/// When the provider supports none of the protocol versions.
pub fn client_config() -> Result<Arc<ClientConfig>, rustls::Error> {
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        .with_root_certificates(root_store())
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// The same for a ureq agent (`ConfigBuilder::tls_config`): rustls over [`provider`], with the
/// webpki roots of [`root_store`] (ureq builds that store itself from the same crate).
#[must_use]
pub fn ureq_config() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(provider())
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_config_builds() {
        client_config().unwrap();
        assert!(!root_store().is_empty());
    }

    #[test]
    fn ureq_config_is_rustls_over_the_webpki_roots() {
        let config = ureq_config();
        assert_eq!(config.provider(), ureq::tls::TlsProvider::Rustls);
        assert!(matches!(
            config.root_certs(),
            ureq::tls::RootCerts::WebPki
        ));
        assert!(config.unversioned_rustls_crypto_provider().is_some());
    }
}
