//! Shared AD Gateway protocol. Credentials never belong in arguments or audit logs.
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use zeroize::Zeroize;
pub const ALPN: &[u8] = b"vnc-ad/1";
pub const MAGIC: &[u8; 8] = b"VNAD001\n";
pub const MAX_FRAME: usize = 65536;
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Credentials {
    pub id: String,
    pub token: String,
}
impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("id", &self.id)
            .field("token", &"[redacted]")
            .finish()
    }
}
impl Drop for Credentials {
    fn drop(&mut self) {
        self.token.zeroize();
    }
}
impl Credentials {
    pub fn from_sso(value: &serde_json::Value) -> Result<Self, String> {
        let id = value["MemID"]
            .as_str()
            .filter(|v| valid_id(v))
            .ok_or("SSO missing valid MemID")?;
        let token = value["SSOToken"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 32768 && !v.chars().any(char::is_control))
            .ok_or("SSO missing valid token")?;
        Ok(Self {
            id: id.trim().into(),
            token: token.into(),
        })
    }
}
pub fn valid_id(id: &str) -> bool {
    let id = id.trim();
    !id.is_empty()
        && id.len() <= 128
        && !id.contains('*')
        && !id.chars().any(|c| c.is_control() || c.is_whitespace())
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u32,
    pub client: String,
    pub credentials: Credentials,
    pub host: String,
    pub port: u16,
    pub channel: String,
}
impl Request {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 || self.client != "VncADViewer" {
            return Err("unsupported_client".into());
        }
        if !valid_id(&self.credentials.id)
            || self.credentials.token.is_empty()
            || self.credentials.token.len() > 32768
        {
            return Err("invalid_credentials".into());
        }
        if self.host.is_empty()
            || self.host.len() > 200
            || !self
                .host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c))
            || self.port == 0
        {
            return Err("invalid_target".into());
        }
        if !["desktop", "audio"].contains(&self.channel.as_str()) {
            return Err("invalid_channel".into());
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    pub code: String,
}
pub fn write_frame<T: Serialize>(stream: &mut impl Write, value: &T) -> Result<(), String> {
    let bytes = zeroize::Zeroizing::new(serde_json::to_vec(value).map_err(|_| "invalid_frame")?);
    if bytes.len() > MAX_FRAME {
        return Err("frame_too_large".into());
    }
    stream
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .and_then(|_| stream.write_all(&bytes))
        .and_then(|_| stream.flush())
        .map_err(|_| "frame_write_failed".into())
}
pub fn read_frame<T: serde::de::DeserializeOwned>(stream: &mut impl Read) -> Result<T, String> {
    let mut size = [0; 4];
    stream
        .read_exact(&mut size)
        .map_err(|_| "frame_read_failed")?;
    let size = u32::from_be_bytes(size) as usize;
    if size == 0 || size > MAX_FRAME {
        return Err("invalid_frame_size".into());
    }
    let mut data = zeroize::Zeroizing::new(vec![0; size]);
    stream
        .read_exact(&mut data)
        .map_err(|_| "frame_read_failed")?;
    serde_json::from_slice(&data).map_err(|_| "invalid_frame_json".into())
}
pub fn fingerprint(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect()
}

#[derive(Debug)]
struct Pinned(Vec<String>);
impl rustls::client::danger::ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        cert: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        let actual = fingerprint(cert.as_ref());
        if self.0.iter().any(|pin| pin.eq_ignore_ascii_case(&actual)) {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "AD Gateway identity mismatch".into(),
            ))
        }
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &rustls::pki_types::CertificateDer<'_>,
        s: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            m,
            c,
            s,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &rustls::pki_types::CertificateDer<'_>,
        s: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            m,
            c,
            s,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
pub fn client_config(pins: Vec<String>) -> Result<rustls::ClientConfig, String> {
    if pins.is_empty()
        || pins
            .iter()
            .any(|p| p.len() != 64 || !p.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("缺少 AD Gateway 信任設定 ad-gateway-trust.json".into());
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut cfg = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(std::sync::Arc::new(Pinned(pins)))
        .with_no_client_auth();
    cfg.alpn_protocols = vec![ALPN.to_vec()];
    Ok(cfg)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_oversize_frames_and_invalid_ids_without_reading_payload() {
        assert!(read_frame::<Reply>(&mut &u32::MAX.to_be_bytes()[..]).is_err());
        for id in ["", "*", "a b", "a\nb"] {
            assert!(!valid_id(id));
        }
        assert!(valid_id("000123"));
        let c = Credentials {
            id: "000123".into(),
            token: "private-value".into(),
        };
        assert!(!format!("{c:?}").contains("private-value"));
    }
}
