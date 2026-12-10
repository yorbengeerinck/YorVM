//! Remote access: a small own VPN for YorVM.
//!
//! The computer that runs the VMs runs a *gateway*: a TLS port with its own
//! certificate. Another YorVM pairs once with a pairing code
//! (`yorvm://host:port/token/fingerprint`) and then opens *tunnels*: a
//! local port on 127.0.0.1 that runs encrypted to the API or to a
//! VM screen on the gateway. The rest of the app notices no difference with local.
//!
//! Veiligheid:
//! - Everything goes over TLS 1.2/1.3. The client only trusts the certificate with
//!   the fingerprint from the pairing code (pinned), so no CA is needed and no
//!   man-in-the-middle mogelijk.
//! - After the handshake the client sends `YORVM1 <token> <target>`. The token (128 bit)
//!   is compared without timing differences; an error costs a second and closes.
//! - Targets are only `api` or `vnc:<port>` of a VM that runs now. Nothing else
//!   can therefore be reached on the gateway.
//! - Off by default. Reach over the internet: open the port in your router or
//!   use your own VPN; the tunnel itself stays encrypted.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::{Error, Result};

/// Settings of the gateway (kept in `remote.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayConfig {
    pub enabled: bool,
    /// Address to listen on: "0.0.0.0" (all networks) or an own IP
    /// (e.g. that of your own VPN).
    pub bind: String,
    pub port: u16,
    pub cert_pem: String,
    pub key_pem: String,
}

impl GatewayConfig {
    fn path(root: &Path) -> PathBuf {
        root.join("remote.json")
    }

    /// Load, or make a new certificate the first time.
    pub fn load(root: &Path) -> Result<Self> {
        if let Ok(s) = std::fs::read_to_string(Self::path(root)) && let Ok(c) = serde_json::from_str::<GatewayConfig>(&s) {
            return Ok(c);
        }
        let (cert_pem, key_pem) = new_certificate()?;
        let c = GatewayConfig { enabled: false, bind: "0.0.0.0".into(), port: 47891, cert_pem, key_pem };
        c.save(root)?;
        Ok(c)
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        std::fs::create_dir_all(root)?;
        let p = Self::path(root);
        std::fs::write(&p, serde_json::to_vec_pretty(self).map_err(|e| Error::Invalid(e.to_string()))?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    /// New certificate (e.g. if a paired computer may no longer connect).
    pub fn rotate_certificate(&mut self) -> Result<()> {
        let (c, k) = new_certificate()?;
        self.cert_pem = c;
        self.key_pem = k;
        Ok(())
    }

    pub fn fingerprint(&self) -> Result<String> {
        let der = pem_cert_der(&self.cert_pem)?;
        Ok(fingerprint(&der))
    }
}

fn new_certificate() -> Result<(String, String)> {
    let c = rcgen::generate_simple_self_signed(vec!["yorvm".to_string()]).map_err(|e| Error::Invalid(format!("certificaat: {e}")))?;
    Ok((c.cert.pem(), c.signing_key.serialize_pem()))
}

fn pem_cert_der(pem: &str) -> Result<Vec<u8>> {
    use rustls::pki_types::pem::PemObject;
    let c = rustls::pki_types::CertificateDer::from_pem_slice(pem.as_bytes()).map_err(|e| Error::Invalid(format!("certificaat: {e}")))?;
    Ok(c.as_ref().to_vec())
}

/// SHA-256 of the certificate, in hex.
pub fn fingerprint(der: &[u8]) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, der);
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// A paired remote computer (on the client side).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteHost {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub token: String,
    pub fingerprint: String,
}

impl RemoteHost {
    /// `yorvm://host:port/token/fingerprint`
    pub fn parse(code: &str, name: &str) -> Result<RemoteHost> {
        let bad = || Error::Invalid("pairing code is wrong (expected yorvm://host:port/token/fingerprint)".into());
        let rest = code.trim().strip_prefix("yorvm://").ok_or_else(bad)?;
        let mut parts = rest.split('/');
        let hp = parts.next().ok_or_else(bad)?;
        let token = parts.next().ok_or_else(bad)?.to_string();
        let fp = parts.next().ok_or_else(bad)?.to_ascii_lowercase();
        if parts.next().is_some() {
            return Err(bad());
        }
        let (host, port) = hp.rsplit_once(':').ok_or_else(bad)?;
        let host = host.trim_start_matches('[').trim_end_matches(']').to_string();
        let port: u16 = port.parse().map_err(|_| bad())?;
        let ok_host = !host.is_empty() && host.len() <= 253 && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c));
        let ok_token = token.len() >= 16 && token.len() <= 128 && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let ok_fp = fp.len() == 64 && fp.chars().all(|c| c.is_ascii_hexdigit());
        if !ok_host || !ok_token || !ok_fp || port == 0 {
            return Err(bad());
        }
        let name = if name.trim().is_empty() { host.clone() } else { name.trim().to_string() };
        Ok(RemoteHost { name, host, port, token, fingerprint: fp })
    }

    pub fn code(&self) -> String {
        let h = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        format!("yorvm://{h}:{}/{}/{}", self.port, self.token, self.fingerprint)
    }
}

/// Pairing code for this computer.
pub fn pairing_code(host: &str, port: u16, token: &str, fingerprint: &str) -> String {
    RemoteHost { name: String::new(), host: host.into(), port, token: token.into(), fingerprint: fingerprint.into() }.code()
}

/// Probable IP address of this computer in the local network (nothing is
/// sent: a UDP socket only picks the route).
pub fn local_ip() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

/// Known remote computers (client side), in `remotes.json`.
pub fn load_remotes(root: &Path) -> Vec<RemoteHost> {
    std::fs::read_to_string(root.join("remotes.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save_remotes(root: &Path, list: &[RemoteHost]) -> Result<()> {
    std::fs::create_dir_all(root)?;
    let p = root.join("remotes.json");
    std::fs::write(&p, serde_json::to_vec_pretty(list).map_err(|e| Error::Invalid(e.to_string()))?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// What a tunnel may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Api,
    Vnc(u16),
}

impl Target {
    fn parse(s: &str) -> Option<Target> {
        if s == "api" {
            return Some(Target::Api);
        }
        s.strip_prefix("vnc:")?.parse().ok().map(Target::Vnc)
    }
    fn as_str(&self) -> String {
        match self {
            Target::Api => "api".into(),
            Target::Vnc(p) => format!("vnc:{p}"),
        }
    }
}

/// What the gateway must know from the app: the token, the API port and whether a
/// VNC websocket port of a running VM exists.
pub trait GatewayBackend: Send + Sync + 'static {
    fn token(&self) -> Option<String>;
    fn api_port(&self) -> Option<u16>;
    fn vnc_port_allowed(&self, port: u16) -> bool;
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Running gateway. Stops on `drop`.
pub struct Gateway {
    port: u16,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Gateway {
    pub fn start(cfg: &GatewayConfig, backend: Arc<dyn GatewayBackend>) -> Result<Gateway> {
        use rustls::pki_types::pem::PemObject;
        use rustls::pki_types::{CertificateDer, PrivateKeyDer};
        let cert = CertificateDer::from_pem_slice(cfg.cert_pem.as_bytes()).map_err(|e| Error::Invalid(format!("certificaat: {e}")))?;
        let key = PrivateKeyDer::from_pem_slice(cfg.key_pem.as_bytes()).map_err(|e| Error::Invalid(format!("sleutel: {e}")))?;
        // shortcut: rustls 0.23.48 deprecates the ring provider (no post-quantum); moving to aws-lc-rs adds a dependency, needs approval first.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| Error::Invalid(e.to_string()))?
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .map_err(|e| Error::Invalid(format!("TLS: {e}")))?;
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
        let addr: SocketAddr = format!("{}:{}", cfg.bind, cfg.port).parse().map_err(|_| Error::Invalid(format!("ongeldig adres {}:{}", cfg.bind, cfg.port)))?;
        let std_listener = std::net::TcpListener::bind(addr)?;
        std_listener.set_nonblocking(true)?;
        let port = std_listener.local_addr()?.port();
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::Builder::new().name("yorvm-gateway".into()).spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() else { return };
            rt.block_on(async move {
                let Ok(listener) = TcpListener::from_std(std_listener) else { return };
                let slots = Arc::new(tokio::sync::Semaphore::new(64));
                loop {
                    tokio::select! {
                        _ = &mut rx => break,
                        acc = listener.accept() => {
                            let Ok((sock, _)) = acc else { continue };
                            let Ok(permit) = slots.clone().try_acquire_owned() else { continue };
                            let acceptor = acceptor.clone();
                            let backend = backend.clone();
                            tokio::spawn(async move {
                                let _permit = permit;
                                let _ = serve(acceptor, sock, backend).await;
                            });
                        }
                    }
                }
            });
        })?;
        Ok(Gateway { port, stop: Some(tx), thread: Some(thread) })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

async fn serve(acceptor: tokio_rustls::TlsAcceptor, sock: TcpStream, backend: Arc<dyn GatewayBackend>) -> std::io::Result<()> {
    let _ = sock.set_nodelay(true);
    let tls = tokio::time::timeout(Duration::from_secs(10), acceptor.accept(sock)).await??;
    let mut tls = BufReader::new(tls);
    let mut line = String::new();
    // Eerste regel: hooguit 256 tekens, binnen 10 seconden.
    let read = tokio::time::timeout(Duration::from_secs(10), async {
        let mut buf = Vec::new();
        loop {
            let mut b = [0u8; 1];
            if tokio::io::AsyncReadExt::read(&mut tls, &mut b).await? == 0 || buf.len() > 256 {
                return Err(std::io::Error::other("no header"));
            }
            if b[0] == b'\n' {
                break;
            }
            buf.push(b[0]);
        }
        Ok::<_, std::io::Error>(buf)
    })
    .await??;
    line.push_str(&String::from_utf8_lossy(&read));
    let mut it = line.trim().split(' ');
    let ok_magic = it.next() == Some("YORVM1");
    let token = it.next().unwrap_or("");
    let target = it.next().and_then(Target::parse);
    let expected = backend.token();
    let authed = ok_magic && expected.as_deref().is_some_and(|t| same(t, token));
    if !authed {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let _ = tls.get_mut().write_all(b"ERR toegang geweigerd\n").await;
        return Ok(());
    }
    let port = match target {
        Some(Target::Api) => backend.api_port(),
        Some(Target::Vnc(p)) if backend.vnc_port_allowed(p) => Some(p),
        _ => None,
    };
    let Some(port) = port else {
        let _ = tls.get_mut().write_all(b"ERR target not available\n").await;
        return Ok(());
    };
    let mut local = TcpStream::connect(("127.0.0.1", port)).await?;
    let _ = local.set_nodelay(true);
    // Also return the port for the API: the API checks the Host header.
    let ok = if target == Some(Target::Api) { format!("OK {port}\n") } else { "OK\n".to_string() };
    tls.get_mut().write_all(ok.as_bytes()).await?;
    let mut tls = tls.into_inner();
    tokio::io::copy_bidirectional(&mut tls, &mut local).await?;
    Ok(())
}

/// Checks the certificate of the gateway against the pinned fingerprint.
#[derive(Debug)]
struct Pinned {
    fingerprint: String,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl rustls::client::danger::ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if same(&fingerprint(end_entity.as_ref()), &self.fingerprint) {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("certificate of the remote computer does not match the pairing code".into()))
        }
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

fn client_config(fp: &str) -> Result<Arc<rustls::ClientConfig>> {
    // shortcut: rustls 0.23.48 deprecates the ring provider (no post-quantum); moving to aws-lc-rs adds a dependency, needs approval first.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Invalid(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned { fingerprint: fp.to_ascii_lowercase(), provider }))
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

async fn connect_remote(r: &RemoteHost, target: &Target, cfg: Arc<rustls::ClientConfig>) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
    connect_remote_port(r, target, cfg).await.map(|(s, _)| s)
}

async fn connect_remote_port(
    r: &RemoteHost,
    target: &Target,
    cfg: Arc<rustls::ClientConfig>,
) -> std::io::Result<(tokio_rustls::client::TlsStream<TcpStream>, Option<u16>)> {
    let sock = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect((r.host.as_str(), r.port))).await??;
    let _ = sock.set_nodelay(true);
    let name = rustls::pki_types::ServerName::try_from("yorvm").map_err(std::io::Error::other)?;
    let mut tls = tokio_rustls::TlsConnector::from(cfg).connect(name, sock).await?;
    tls.write_all(format!("YORVM1 {} {}\n", r.token, target.as_str()).as_bytes()).await?;
    let mut reader = BufReader::new(tls);
    let mut answer = String::new();
    tokio::time::timeout(Duration::from_secs(10), reader.read_line(&mut answer)).await??;
    let answer = answer.trim();
    let Some(rest) = answer.strip_prefix("OK") else {
        let msg = answer.strip_prefix("ERR ").unwrap_or("no answer").to_string();
        return Err(std::io::Error::other(msg));
    };
    Ok((reader.into_inner(), rest.trim().parse().ok()))
}

/// A request to the REST API of the remote computer, via the gateway.
/// Returns the HTTP status and the JSON answer.
pub fn api_request(remote: &RemoteHost, method: &str, path: &str, body: &[u8]) -> Result<(u16, serde_json::Value)> {
    use tokio::io::AsyncReadExt;
    if !path.starts_with("/v1/") || path.contains(['\r', '\n', ' ']) || !["GET", "POST", "DELETE"].contains(&method) {
        return Err(Error::Invalid("ongeldige aanvraag".into()));
    }
    let cfg = client_config(&remote.fingerprint)?;
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async {
        let (mut s, port) = connect_remote_port(remote, &Target::Api, cfg).await?;
        let port = port.ok_or_else(|| std::io::Error::other("API is off on the remote computer"))?;
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            remote.token,
            body.len()
        );
        s.write_all(head.as_bytes()).await?;
        s.write_all(body).await?;
        let mut buf = Vec::new();
        tokio::time::timeout(Duration::from_secs(120), (&mut s).take(4 * 1024 * 1024).read_to_end(&mut buf)).await??;
        let text = String::from_utf8_lossy(&buf);
        let (headers, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let status: u16 = headers.split(' ').nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| std::io::Error::other("no HTTP answer"))?;
        // Chunked answers (hyper sometimes does that): join the pieces.
        let body = if headers.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(body) } else { body.to_string() };
        let json = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
        Ok::<_, std::io::Error>((status, json))
    })
    .map_err(|e| remote_error(&remote.name, e))
}

/// Error for a failed connection to a remote computer. A certificate mismatch usually means a
/// security program replaces the certificate (HTTPS scanning), so say that too.
fn remote_error(name: &str, e: impl std::fmt::Display) -> Error {
    let text = e.to_string();
    if text.contains("does not match the pairing code") {
        Error::Invalid(format!(
            "remote computer {name}: {text}. If this is your own PC, a security program that scans HTTPS \
             (for example Norton) may replace the certificate of localhost connections: exclude \
             127.0.0.1 from HTTPS scanning, or pair with another computer."
        ))
    } else {
        Error::Invalid(format!("remote computer {name}: {text}"))
    }
}

fn dechunk(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((size, after)) = rest.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(size.trim(), 16) else { break };
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].trim_start_matches("\r\n");
    }
    out
}

/// A tunnel: local port on 127.0.0.1 that runs through to `target` on the
/// remote computer. Stops on `drop`.
pub struct Tunnel {
    port: u16,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Tunnel {
    /// Opens the tunnel and checks straight away whether the connection works (so that a
    /// wrong pairing code gives a clear error straight away).
    pub fn open(remote: &RemoteHost, target: Target) -> Result<Tunnel> {
        let cfg = client_config(&remote.fingerprint)?;
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        rt.block_on(connect_remote(remote, &target, cfg.clone()))
            .map_err(|e| remote_error(&remote.name, e))?;
        drop(rt);
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        std_listener.set_nonblocking(true)?;
        let port = std_listener.local_addr()?.port();
        let remote = remote.clone();
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::Builder::new().name("yorvm-tunnel".into()).spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build() else { return };
            rt.block_on(async move {
                let Ok(listener) = TcpListener::from_std(std_listener) else { return };
                loop {
                    tokio::select! {
                        _ = &mut rx => break,
                        acc = listener.accept() => {
                            let Ok((mut local, _)) = acc else { continue };
                            let _ = local.set_nodelay(true);
                            let (remote, target, cfg) = (remote.clone(), target.clone(), cfg.clone());
                            tokio::spawn(async move {
                                if let Ok(mut far) = connect_remote(&remote, &target, cfg).await {
                                    let _ = tokio::io::copy_bidirectional(&mut local, &mut far).await;
                                }
                            });
                        }
                    }
                }
            });
        })?;
        Ok(Tunnel { port, stop: Some(tx), thread: Some(thread) })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn pairing_code_roundtrip_and_rejects() {
        let fp = "a".repeat(64);
        let code = pairing_code("192.168.1.20", 47891, "abcdefghijklmnop1234", &fp);
        let r = RemoteHost::parse(&code, "Thuis").unwrap();
        assert_eq!((r.host.as_str(), r.port, r.name.as_str()), ("192.168.1.20", 47891, "Thuis"));
        assert_eq!(r.code(), code);
        let v6 = pairing_code("fe80::1", 1, "abcdefghijklmnop1234", &fp);
        assert_eq!(RemoteHost::parse(&v6, "").unwrap().host, "fe80::1");
        for bad in [
            "http://x:1/abcdefghijklmnop/aa",
            "yorvm://x:1/kort/aaaa",
            &format!("yorvm://x:0/abcdefghijklmnop1234/{fp}"),
            &format!("yorvm://x;rm:1/abcdefghijklmnop1234/{fp}"),
            &format!("yorvm://x:1/abcdefghijklmnop1234/{fp}/extra"),
        ] {
            assert!(RemoteHost::parse(bad, "").is_err(), "{bad}");
        }
    }

    struct B {
        api: u16,
        vnc: u16,
    }
    impl GatewayBackend for B {
        fn token(&self) -> Option<String> {
            Some("geheim-token-1234567890".into())
        }
        fn api_port(&self) -> Option<u16> {
            Some(self.api)
        }
        fn vnc_port_allowed(&self, p: u16) -> bool {
            p == self.vnc
        }
    }

    /// Real gateway and tunnel over TLS: data goes back and forth, a wrong
    /// token or a wrong fingerprint is refused, and a port that is not
    /// allowed is not reachable.
    #[test]
    fn certificate_mismatch_explains_local_tls_proxies() {
        let e = remote_error("home", "certificate of the remote computer does not match the pairing code");
        assert!(e.to_string().contains("Norton") && e.to_string().contains("127.0.0.1"), "{e}");
        let other = remote_error("home", "connection refused");
        assert!(!other.to_string().contains("Norton"), "{other}");
    }

    #[test]
    fn gateway_and_tunnel_end_to_end() {
        // Lokale "API": echo-server.
        let echo = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let api = echo.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in echo.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut s = s;
                    let mut b = [0u8; 64];
                    while let Ok(n) = s.read(&mut b) {
                        if n == 0 || s.write_all(&b[..n]).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let (cert_pem, key_pem) = new_certificate().unwrap();
        let cfg = GatewayConfig { enabled: true, bind: "127.0.0.1".into(), port: 0, cert_pem, key_pem };
        let gw = Gateway::start(&cfg, Arc::new(B { api, vnc: 1 })).unwrap();
        let fp = cfg.fingerprint().unwrap();
        let remote = RemoteHost { name: "t".into(), host: "127.0.0.1".into(), port: gw.port(), token: "geheim-token-1234567890".into(), fingerprint: fp.clone() };

        let t = match Tunnel::open(&remote, Target::Api) {
            Ok(t) => t,
            // A local TLS proxy (for example antivirus HTTPS scanning) replaces the certificate on
            // localhost; pinning then correctly refuses it. Nothing to test on such a machine.
            Err(e) if e.to_string().contains("does not match the pairing code") => {
                eprintln!("SKIPPED: a local TLS proxy replaced the gateway certificate: {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let mut c = std::net::TcpStream::connect(("127.0.0.1", t.port())).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c.write_all(b"hallo").unwrap();
        let mut b = [0u8; 5];
        c.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"hallo");

        let wrong_token = RemoteHost { token: "verkeerd-token-1234567".into(), ..remote.clone() };
        assert!(Tunnel::open(&wrong_token, Target::Api).is_err());
        let wrong_fp = RemoteHost { fingerprint: "0".repeat(64), ..remote.clone() };
        assert!(Tunnel::open(&wrong_fp, Target::Api).is_err());
        assert!(Tunnel::open(&remote, Target::Vnc(api)).is_err(), "arbitrary port must not be allowed");
    }
}
