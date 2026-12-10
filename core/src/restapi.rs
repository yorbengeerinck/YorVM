//! Local REST API to control YorVM from scripts (like `vmrest` in
//! VMware). Off by default; you turn it on yourself in the preferences.
//!
//! Security:
//! - Listens on 127.0.0.1 only, never on the network.
//! - Every request needs `Authorization: Bearer <token>` (128 bit,
//!   compared without timing differences). The token is in `api.json` in the
//!   data folder of YorVM, which only your account can reach.
//! - The `Host` header must be 127.0.0.1 or localhost with the right port, and an
//!   `Origin` header is refused. That way a web page in your browser cannot reach the
//!   API, also not via DNS rebinding.
//! - Requests are small (64 KiB) and every VM name is checked.
//!
//! Endpoints (JSON):
//! - `GET  /v1/vms`, `GET /v1/vms/{id}`
//! - `POST /v1/vms/{id}/start|stop|force-stop|pause|resume|reset`
//! - `GET  /v1/vms/{id}/snapshots`, `POST /v1/vms/{id}/snapshots` met `{"name":"x"}`
//! - `POST /v1/vms/{id}/snapshots/{name}/apply`, `DELETE /v1/vms/{id}/snapshots/{name}`
//! - `GET  /v1/vms/{id}/screen` (VNC ports and password; for remote access)

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{Error, Result};

pub const DEFAULT_PORT: u16 = 47890;
const MAX_BODY: usize = 64 * 1024;

/// What the app must provide for the API. All functions may block.
pub trait ApiBackend: Send + Sync + 'static {
    fn list(&self) -> std::result::Result<Value, ApiError>;
    fn get(&self, id: &str) -> std::result::Result<Value, ApiError>;
    /// start, stop, force-stop, pause, resume, reset
    fn action(&self, id: &str, action: &str, body: &Value) -> std::result::Result<Value, ApiError>;
    fn snapshots(&self, id: &str) -> std::result::Result<Value, ApiError>;
    /// create, apply, delete
    fn snapshot(&self, id: &str, action: &str, name: &str) -> std::result::Result<Value, ApiError>;
    /// Screens of a running VM: `{ws_port, password, extra_ws_ports}`.
    /// Needed for remote access (the tunnel runs to those ports).
    fn screen(&self, _id: &str) -> std::result::Result<Value, ApiError> {
        Err(ApiError::NotFound("no screen".into()))
    }
}

#[derive(Debug, Clone)]
pub enum ApiError {
    NotFound(String),
    Bad(String),
}

/// Settings of the API, kept in `api.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiConfig {
    pub enabled: bool,
    pub port: u16,
    pub token: String,
}

impl ApiConfig {
    /// Reads the settings; creates them (disabled, with a new token) if they are missing.
    pub fn load(root: &Path) -> Result<Self> {
        let f = root.join("api.json");
        if let Ok(s) = std::fs::read_to_string(&f) && let Ok(c) = serde_json::from_str::<ApiConfig>(&s) && c.token.len() == 32 && c.port >= 1024 {
            return Ok(c);
        }
        let c = ApiConfig { enabled: false, port: DEFAULT_PORT, token: crate::share::new_token() };
        c.save(root)?;
        Ok(c)
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let f: PathBuf = root.join("api.json");
        std::fs::create_dir_all(root)?;
        std::fs::write(&f, serde_json::to_string_pretty(self)?)?;
        restrict_to_owner(&f);
        Ok(())
    }

    /// New token (the old one then no longer works).
    pub fn rotate(&mut self) {
        self.token = crate::share::new_token();
    }
}

#[cfg(unix)]
fn restrict_to_owner(f: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_to_owner(_f: &Path) {
    // On Windows the file inherits the rights of the user folder (AppData).
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Checks Host, Origin and token. Returns the HTTP status on a refusal.
pub fn check_headers(host: Option<&str>, origin: Option<&str>, auth: Option<&str>, port: u16, token: &str) -> std::result::Result<(), (u16, &'static str)> {
    let host_ok = host.is_some_and(|h| {
        let h = h.to_ascii_lowercase();
        h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}")
    });
    if !host_ok {
        return Err((403, "verkeerde Host"));
    }
    if origin.is_some() {
        return Err((403, "requests from a web page are refused"));
    }
    let given = auth.and_then(|a| a.strip_prefix("Bearer ")).unwrap_or("");
    if !same(given, token) {
        return Err((401, "token missing or wrong"));
    }
    Ok(())
}

/// Only letters, digits and - _ . in names and ids.
fn safe_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 80 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Handles one request. Separate from HTTP, so easy to test.
pub fn handle(backend: &dyn ApiBackend, method: &str, path: &str, body: &[u8]) -> (u16, Value) {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let body_json = || -> std::result::Result<Value, (u16, Value)> {
        if body.is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_slice(body).map_err(|_| (400, json!({ "error": "ongeldige JSON" })))
    };
    let out = |r: std::result::Result<Value, ApiError>| match r {
        Ok(v) => (200, v),
        Err(ApiError::NotFound(m)) => (404, json!({ "error": m })),
        Err(ApiError::Bad(m)) => (400, json!({ "error": m })),
    };
    match (method, parts.as_slice()) {
        ("GET", ["v1", "vms"]) => out(backend.list()),
        ("GET", ["v1", "vms", id]) if safe_name(id) => out(backend.get(id)),
        ("POST", ["v1", "vms", id, act @ ("start" | "stop" | "force-stop" | "pause" | "resume" | "reset")]) if safe_name(id) => {
            match body_json() {
                Ok(b) => out(backend.action(id, act, &b)),
                Err(e) => e,
            }
        }
        ("GET", ["v1", "vms", id, "snapshots"]) if safe_name(id) => out(backend.snapshots(id)),
        ("GET", ["v1", "vms", id, "screen"]) if safe_name(id) => out(backend.screen(id)),
        ("POST", ["v1", "vms", id, "snapshots"]) if safe_name(id) => match body_json() {
            Ok(b) => match b["name"].as_str().filter(|n| safe_name(n)) {
                Some(n) => out(backend.snapshot(id, "create", n)),
                None => (400, json!({ "error": "give a valid name" })),
            },
            Err(e) => e,
        },
        ("POST", ["v1", "vms", id, "snapshots", name, "apply"]) if safe_name(id) && safe_name(name) => out(backend.snapshot(id, "apply", name)),
        ("DELETE", ["v1", "vms", id, "snapshots", name]) if safe_name(id) && safe_name(name) => out(backend.snapshot(id, "delete", name)),
        _ => (404, json!({ "error": "onbekend eindpunt" })),
    }
}

/// Running API server. Stops on `drop`.
pub struct ApiServer {
    port: u16,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ApiServer {
    pub fn start(port: u16, token: String, backend: Arc<dyn ApiBackend>) -> Result<ApiServer> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| Error::Invalid(format!("API port {port} is not available: {e}")))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::Builder::new().name(format!("yorvm-api-{port}")).spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_io().build() else { return };
            rt.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
                loop {
                    tokio::select! {
                        _ = &mut rx => break,
                        acc = listener.accept() => {
                            let Ok((stream, _)) = acc else { continue };
                            let (backend, token) = (backend.clone(), token.clone());
                            tokio::spawn(async move {
                                let svc = service_fn(move |req| {
                                    let (backend, token) = (backend.clone(), token.clone());
                                    async move { Ok::<_, Infallible>(serve(req, backend, port, &token).await) }
                                });
                                let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), svc).await;
                            });
                        }
                    }
                }
            });
        })?;
        Ok(ApiServer { port, stop: Some(tx), thread: Some(thread) })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for ApiServer {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn reply(code: u16, v: Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(code)
        .header("Content-Type", "application/json")
        .header("Cache-Control", "no-store")
        .body(Full::new(Bytes::from(v.to_string())))
        .unwrap()
}

async fn serve(req: Request<hyper::body::Incoming>, backend: Arc<dyn ApiBackend>, port: u16, token: &str) -> Response<Full<Bytes>> {
    let h = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok()).map(String::from);
    if let Err((code, msg)) = check_headers(h("host").as_deref(), h("origin").as_deref(), h("authorization").as_deref(), port, token) {
        return reply(code, json!({ "error": msg }));
    }
    let method = req.method().as_str().to_string();
    let path = req.uri().path().to_string();
    let body = match Limited::new(req.into_body(), MAX_BODY).collect().await {
        Ok(b) => b.to_bytes(),
        Err(_) => return reply(413, json!({ "error": "request too large" })),
    };
    let result = tokio::task::spawn_blocking(move || handle(backend.as_ref(), &method, &path, &body)).await;
    match result {
        Ok((code, v)) => reply(code, v),
        Err(_) => reply(500, json!({ "error": "internal error" })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Mock {
        calls: Mutex<Vec<String>>,
    }

    impl ApiBackend for Mock {
        fn list(&self) -> std::result::Result<Value, ApiError> {
            Ok(json!([{ "id": "a", "running": false }]))
        }
        fn get(&self, id: &str) -> std::result::Result<Value, ApiError> {
            if id == "weg" { Err(ApiError::NotFound("VM not found".into())) } else { Ok(json!({ "id": id })) }
        }
        fn action(&self, id: &str, action: &str, body: &Value) -> std::result::Result<Value, ApiError> {
            self.calls.lock().unwrap().push(format!("{id}:{action}:{body}"));
            Ok(json!({ "ok": true }))
        }
        fn snapshots(&self, _id: &str) -> std::result::Result<Value, ApiError> {
            Ok(json!([]))
        }
        fn snapshot(&self, id: &str, action: &str, name: &str) -> std::result::Result<Value, ApiError> {
            self.calls.lock().unwrap().push(format!("{id}:snap-{action}:{name}"));
            Ok(json!({ "ok": true }))
        }
    }

    /// The API via the gateway of remote access (TLS, token, Host header).
    #[test]
    fn api_over_remote_gateway() {
        use crate::remote::*;
        let token = "a1b2c3d4e5f6a7b8c9d0e1f2".to_string();
        let api = ApiServer::start(0, token.clone(), Arc::new(Mock::default())).unwrap();
        struct G(String, u16);
        impl GatewayBackend for G {
            fn token(&self) -> Option<String> { Some(self.0.clone()) }
            fn api_port(&self) -> Option<u16> { Some(self.1) }
            fn vnc_port_allowed(&self, _: u16) -> bool { false }
        }
        let mut cfg = GatewayConfig::load(&std::env::temp_dir().join(format!("yorvm-gw-{}", std::process::id()))).unwrap();
        cfg.bind = "127.0.0.1".into();
        cfg.port = 0;
        let gw = Gateway::start(&cfg, Arc::new(G(token.clone(), api.port()))).unwrap();
        let r = RemoteHost { name: "t".into(), host: "127.0.0.1".into(), port: gw.port(), token, fingerprint: cfg.fingerprint().unwrap() };
        let (status, body) = match api_request(&r, "GET", "/v1/vms", b"") {
            Ok(v) => v,
            // A local TLS proxy (for example antivirus HTTPS scanning) replaces the certificate on
            // localhost; pinning then correctly refuses it. Nothing to test on such a machine.
            Err(e) if e.to_string().contains("does not match the pairing code") => {
                eprintln!("SKIPPED: a local TLS proxy replaced the gateway certificate: {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        assert_eq!(status, 200, "{body}");
        assert_eq!(body[0]["id"], "a");
        let (status, _) = api_request(&r, "POST", "/v1/vms/a/start", b"{}").unwrap();
        assert_eq!(status, 200);
        assert!(api_request(&r, "GET", "/etc/passwd", b"").is_err());
    }

    #[test]
    fn routes_and_validates_names() {
        let m = Mock::default();
        assert_eq!(handle(&m, "GET", "/v1/vms", b"").0, 200);
        assert_eq!(handle(&m, "GET", "/v1/vms/weg", b"").0, 404);
        assert_eq!(handle(&m, "POST", "/v1/vms/a/start", br#"{"window":true}"#).0, 200);
        assert_eq!(handle(&m, "POST", "/v1/vms/a/start", b"{kapot").0, 400);
        assert_eq!(handle(&m, "POST", "/v1/vms/a/snapshots", br#"{"name":"before-update"}"#).0, 200);
        assert_eq!(handle(&m, "POST", "/v1/vms/a/snapshots", br#"{"name":"../x"}"#).0, 400);
        assert_eq!(handle(&m, "POST", "/v1/vms/a/snapshots/s1/apply", b"").0, 200);
        assert_eq!(handle(&m, "DELETE", "/v1/vms/a/snapshots/s1", b"").0, 200);
        // Unknown or unsafe.
        assert_eq!(handle(&m, "GET", "/v1/vms/..%2Fx", b"").0, 404);
        assert_eq!(handle(&m, "GET", "/v1/vms/a%20b", b"").0, 404);
        assert_eq!(handle(&m, "PUT", "/v1/vms/a/start", b"").0, 404);
        assert_eq!(handle(&m, "POST", "/v1/vms/a/formatteer", b"").0, 404);
        let calls = m.calls.lock().unwrap().clone();
        assert_eq!(calls, vec![r#"a:start:{"window":true}"#, "a:snap-create:before-update", "a:snap-apply:s1", "a:snap-delete:s1"]);
    }

    #[test]
    fn rejects_bad_host_origin_and_token() {
        let t = "0123456789abcdef0123456789abcdef";
        let ok = |h, o, a| check_headers(h, o, a, 47890, t);
        let auth = format!("Bearer {t}");
        assert!(ok(Some("127.0.0.1:47890"), None, Some(&auth)).is_ok());
        assert!(ok(Some("localhost:47890"), None, Some(&auth)).is_ok());
        assert_eq!(ok(Some("evil.example:47890"), None, Some(&auth)), Err((403, "verkeerde Host")));
        assert_eq!(ok(Some("127.0.0.1:1"), None, Some(&auth)).unwrap_err().0, 403);
        assert_eq!(ok(None, None, Some(&auth)).unwrap_err().0, 403);
        assert_eq!(ok(Some("127.0.0.1:47890"), Some("https://evil.example"), Some(&auth)).unwrap_err().0, 403);
        assert_eq!(ok(Some("127.0.0.1:47890"), None, None).unwrap_err().0, 401);
        assert_eq!(ok(Some("127.0.0.1:47890"), None, Some("Bearer wrong")).unwrap_err().0, 401);
        assert_eq!(ok(Some("127.0.0.1:47890"), None, Some(t)).unwrap_err().0, 401);
    }

    #[test]
    fn config_is_created_disabled_and_rotates() {
        let d = tempfile::tempdir().unwrap();
        let mut c = ApiConfig::load(d.path()).unwrap();
        assert!(!c.enabled);
        assert_eq!(c.token.len(), 32);
        let old = c.token.clone();
        c.rotate();
        c.save(d.path()).unwrap();
        assert_ne!(ApiConfig::load(d.path()).unwrap().token, old);
    }

    #[test]
    fn serves_over_real_http_with_auth() {
        let token = crate::share::new_token();
        let srv = ApiServer::start(0, token.clone(), Arc::new(Mock::default())).unwrap();
        let url = format!("http://127.0.0.1:{}/v1/vms", srv.port());
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let no_auth = agent.get(&url).call().unwrap();
        assert_eq!(no_auth.status().as_u16(), 401);
        let mut ok = agent.get(&url).header("Authorization", format!("Bearer {token}")).call().unwrap();
        assert_eq!(ok.status().as_u16(), 200);
        let body: Value = serde_json::from_str(&ok.body_mut().read_to_string().unwrap()).unwrap();
        assert_eq!(body[0]["id"], "a");
        let with_origin = agent.get(&url).header("Authorization", format!("Bearer {token}")).header("Origin", "https://evil.example").call().unwrap();
        assert_eq!(with_origin.status().as_u16(), 403);
        drop(srv);
    }
}
