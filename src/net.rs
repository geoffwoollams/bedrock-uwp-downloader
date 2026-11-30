//! HTTP agents. Microsoft's update service uses a certificate from Microsoft's own root (Microsoft Root Certificate
//! Authority 2011), which Linux trust stores and webpki-roots leave out, so its agent trusts that root alone.
use std::sync::Arc;
use std::time::Duration;

pub const USER_AGENT: &str = concat!("bedrock-uwp-downloader/", env!("CARGO_PKG_VERSION"));

/// Microsoft Root Certificate Authority 2011 (DER), from microsoft.com/pki/certs; SHA-1 thumbprint
/// 8F43288AD272F3103B6FB1428485EA3014C0BCFE.
const MICROSOFT_ROOT: &[u8] = include_bytes!("../data/microsoft-root-ca-2011.der");

/// For GitHub and Microsoft's download servers (which are plain HTTP; downloads are checked against their SHA-1).
pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .user_agent(USER_AGENT)
        .try_proxy_from_env(true)
        .build()
}

/// For fe3.delivery.mp.microsoft.com: trusts Microsoft's root only.
pub fn microsoft_agent() -> ureq::Agent {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(rustls::pki_types::CertificateDer::from(MICROSOFT_ROOT)).expect("bundled Microsoft root certificate");
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .user_agent("Windows-Update-Agent/10.0.10011.16384 Client-Protocol/1.81")
        .try_proxy_from_env(true)
        .tls_config(Arc::new(config))
        .build()
}
