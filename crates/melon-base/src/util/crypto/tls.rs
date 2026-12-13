//! TLS for the connections Melon opens itself rather than through ureq (the services'
//! signaling WebSocket), set up as ureq sets up its own: aws-lc-rs and the webpki roots.

use std::sync::Arc;

use rustls::{ClientConfig, RootCertStore};

/// ureq's TLS setup: aws-lc-rs with its safe default protocol versions, the webpki roots and
/// no client certificate.
///
/// # Errors
///
/// When the provider supports none of the protocol versions.
pub fn client_config() -> Result<Arc<ClientConfig>, rustls::Error> {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config = ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(Arc::new(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_config_builds() {
        client_config().unwrap();
    }
}
