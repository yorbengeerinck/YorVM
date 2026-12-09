//! Shared folders via WebDAV: works with every guest (Windows, Linux, macOS)
//! and on every host, also where virtio-9p does not exist (Windows host) or the guest
//! has no 9p driver (Windows guest).
//!
//! Security:
//!   - The server listens on 127.0.0.1 only. The VM reaches it via the NAT
//!     address of the host (10.0.2.2); other computers on your network cannot.
//!   - Every URL starts with a long, secret token per VM (128 bit). Without that
//!     token the server reveals nothing, also not to other programs on your PC.
//!   - Read-only folders accept no write requests (only GET/PROPFIND).
//!
//! In the guest:
//!   - Windows: `net use Z: http://10.0.2.2:<port>/<token>/<name>` (WebClient service)
//!   - Linux:   `gio mount dav://10.0.2.2:<port>/<token>/<name>` or davfs2
//!   - macOS:   Finder → Connect to Server → `http://10.0.2.2:<port>/<token>/<name>`

use std::collections::HashMap;
use std::convert::Infallible;
use std::path::Path;
use std::sync::Arc;

use dav_server::localfs::LocalFs;
use dav_server::memls::MemLs;
use dav_server::{body::Body, DavHandler, DavMethodSet};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;

use crate::vm::SharedFolder;
use crate::{Error, Result};

/// Running WebDAV server for one VM. Stops on `drop`.
pub struct ShareServer {
    port: u16,
    token: String,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// New secret token (32 hex characters = 128 bit).
pub fn new_token() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("no random numbers from the OS");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Token of a VM: kept in the VM folder, so the URL in the guest stays the same
/// after a restart (a mapped network drive keeps working).
pub fn token_for(vm_dir: &Path) -> Result<String> {
    let f = vm_dir.join("share-token");
    if let Ok(t) = std::fs::read_to_string(&f) {
        let t = t.trim().to_string();
        if t.len() == 32 && t.chars().all(|c| c.is_ascii_hexdigit()) {
            return Ok(t);
        }
    }
    let t = new_token();
    std::fs::write(&f, &t)?;
    Ok(t)
}

/// Fixed port per VM (derived from the id), so the URL stays stable.
pub fn preferred_port(vm_id: &str) -> u16 {
    let h = vm_id.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    41_000 + (h % 8_000) as u16
}

impl ShareServer {
    pub fn start(shares: &[SharedFolder], preferred_port: u16, token: String) -> Result<ShareServer> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", preferred_port))
            .or_else(|_| std::net::TcpListener::bind("127.0.0.1:0"))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();

        let mut handlers: HashMap<String, DavHandler> = HashMap::new();
        for sf in shares {
            if !sf.path.is_dir() {
                return Err(Error::Invalid(format!("shared folder '{}' does not exist: {}", sf.name, sf.path.display())));
            }
            let methods = if sf.read_only { DavMethodSet::WEBDAV_RO } else { DavMethodSet::WEBDAV_RW };
            let h = DavHandler::builder()
                .filesystem(LocalFs::new(&sf.path, false, false, cfg!(target_os = "macos")))
                .locksystem(MemLs::new())
                .strip_prefix(format!("/{token}/{}", sf.name))
                .methods(methods)
                .build_handler();
            handlers.insert(sf.name.to_lowercase(), h);
        }
        let handlers = Arc::new(handlers);
        let tok = token.clone();
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::Builder::new().name(format!("yorvm-share-{port}")).spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_io().build() {
                Ok(rt) => rt,
                Err(_) => return,
            };
            rt.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
                loop {
                    tokio::select! {
                        _ = &mut rx => break,
                        acc = listener.accept() => {
                            let Ok((stream, _)) = acc else { continue };
                            let (handlers, tok) = (handlers.clone(), tok.clone());
                            tokio::spawn(async move {
                                let svc = service_fn(move |req| {
                                    let (handlers, tok) = (handlers.clone(), tok.clone());
                                    async move { Ok::<_, Infallible>(route(req, &handlers, &tok).await) }
                                });
                                let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), svc).await;
                            });
                        }
                    }
                }
            });
        })?;
        Ok(ShareServer { port, token, stop: Some(tx), thread: Some(thread) })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// URL of a shared folder, seen from the VM (`host_ip` = 10.0.2.2 with NAT).
    pub fn url(&self, host_ip: &str, share: &str) -> String {
        format!("http://{host_ip}:{}/{}/{share}", self.port, self.token)
    }
}

impl Drop for ShareServer {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Compare without stopping early (no timing leak of the token).
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn route(req: Request<hyper::body::Incoming>, handlers: &HashMap<String, DavHandler>, token: &str) -> Response<Body> {
    let path = req.uri().path().to_string();
    let mut parts = path.trim_start_matches('/').splitn(3, '/');
    let (t, share) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));

    // Windows' WebDAV client first asks for OPTIONS (and sometimes PROPFIND) on the
    // parent folders. We answer minimally there, without giving anything away.
    if req.method() == hyper::Method::OPTIONS {
        return Response::builder()
            .status(StatusCode::OK)
            .header("DAV", "1, 2")
            .header("MS-Author-Via", "DAV")
            .header("Allow", "OPTIONS, GET, HEAD, PROPFIND, PUT, DELETE, MKCOL, COPY, MOVE, LOCK, UNLOCK, PROPPATCH")
            .body(Body::empty())
            .unwrap();
    }
    // Windows also shows the server under "Network" (\10.0.2.2@port). Whoever
    // opens it gets an explanation instead of an error; the token and the folders stay secret.
    if t.is_empty() || t == HINT_FILE_URL {
        return root_hint(req.method(), t.is_empty());
    }
    if !same(t, token) {
        return status(StatusCode::NOT_FOUND);
    }
    match handlers.get(&share.to_lowercase()) {
        Some(h) => h.handle(req).await,
        None => status(StatusCode::NOT_FOUND),
    }
}

const HINT_FILE_URL: &str = "Shared%20folders%20are%20under%20This%20PC.txt";
const HINT_TEXT: &str = "The shared folders of YorVM are in File Explorer under \"This PC\", as network drives named after the folder.\r\n\r\nAre they not there? Run \"Check YorVM.cmd\" on the YORVMTOOLS station; it says what is missing.\r\n";

/// Answer for the root of the server: a folder with only an explanation file.
fn root_hint(method: &hyper::Method, is_root: bool) -> Response<Body> {
    match method.as_str() {
        "PROPFIND" => {
            let file = format!(
                "<D:response><D:href>/{HINT_FILE_URL}</D:href><D:propstat><D:prop><D:displayname>Shared folders are under This PC.txt</D:displayname><D:resourcetype/><D:getcontentlength>{}</D:getcontentlength><D:getcontenttype>text/plain</D:getcontenttype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
                HINT_TEXT.len()
            );
            let root = "<D:response><D:href>/</D:href><D:propstat><D:prop><D:displayname>YorVM</D:displayname><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>";
            let body = format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">{}</D:multistatus>",
                if is_root { format!("{root}{file}") } else { file }
            );
            Response::builder()
                .status(StatusCode::MULTI_STATUS)
                .header("Content-Type", "application/xml; charset=utf-8")
                .body(Body::from(body))
                .unwrap()
        }
        "GET" | "HEAD" if !is_root => Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "text/plain; charset=utf-8")
            .header("Content-Length", HINT_TEXT.len())
            .body(if method == hyper::Method::HEAD { Body::empty() } else { Body::from(HINT_TEXT) })
            .unwrap(),
        "GET" | "HEAD" => Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(Body::from(HINT_TEXT))
            .unwrap(),
        _ => status(StatusCode::FORBIDDEN),
    }
}

fn status(code: StatusCode) -> Response<Body> {
    Response::builder().status(code).body(Body::empty()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn http(port: u16, req: &str) -> String {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn serves_files_with_token_and_respects_read_only() {
        let rw = tempfile::tempdir().unwrap();
        let ro = tempfile::tempdir().unwrap();
        std::fs::write(rw.path().join("hallo.txt"), "dag VM").unwrap();
        std::fs::write(ro.path().join("geheim.txt"), "x").unwrap();
        let shares = vec![
            SharedFolder { name: "werk".into(), path: rw.path().into(), read_only: false },
            SharedFolder { name: "Lezen".into(), path: ro.path().into(), read_only: true },
        ];
        let token = new_token();
        let srv = ShareServer::start(&shares, 0, token.clone()).unwrap();
        let p = srv.port();
        assert!(srv.url("10.0.2.2", "werk").ends_with(&format!(":{p}/{token}/werk")));

        // Lezen met token
        let r = http(p, &format!("GET /{token}/werk/hallo.txt HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"));
        assert!(r.starts_with("HTTP/1.1 200") && r.ends_with("dag VM"), "{r}");
        // Without a token (or with a wrong one): nothing
        let r = http(p, "GET /00000000000000000000000000000000/werk/hallo.txt HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 404"), "{r}");
        // Schrijven in de gewone map
        let r = http(p, &format!("PUT /{token}/werk/nieuw.txt HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc"));
        assert!(r.starts_with("HTTP/1.1 201") || r.starts_with("HTTP/1.1 204"), "{r}");
        assert_eq!(std::fs::read_to_string(rw.path().join("nieuw.txt")).unwrap(), "abc");
        // Writing to the read-only folder is refused
        let r = http(p, &format!("PUT /{token}/lezen/nieuw.txt HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc"));
        assert!(r.starts_with("HTTP/1.1 405"), "{r}");
        assert!(!ro.path().join("nieuw.txt").exists());
        // Breaking out of the folder does not work
        let r = http(p, &format!("GET /{token}/werk/../../../../etc/passwd HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"));
        assert!(!r.contains("root:"), "{r}");
        // The root (Windows: Network, \10.0.2.2@port) gives an explanation, no folders or token.
        let r = http(p, "PROPFIND / HTTP/1.1\r\nHost: x\r\nDepth: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 207") && r.contains("This PC") && !r.contains(&token) && !r.contains("work"), "{r}");
        let r = http(p, &format!("GET /{HINT_FILE_URL} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"));
        assert!(r.starts_with("HTTP/1.1 200") && r.contains("This PC"), "{r}");
        let r = http(p, "PUT /nieuw.txt HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc");
        assert!(r.starts_with("HTTP/1.1 404"), "writing to the root is not possible: {r}");
        // PROPFIND (folder listing) works
        let r = http(p, &format!("PROPFIND /{token}/werk/ HTTP/1.1\r\nHost: x\r\nDepth: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
        assert!(r.starts_with("HTTP/1.1 207") && r.contains("hallo.txt"), "{r}");
        drop(srv);
        assert!(std::net::TcpStream::connect(("127.0.0.1", p)).is_err());
    }

    #[test]
    fn token_is_stable_per_vm() {
        let d = tempfile::tempdir().unwrap();
        let a = token_for(d.path()).unwrap();
        assert_eq!(a, token_for(d.path()).unwrap());
        assert_eq!(a.len(), 32);
        assert_ne!(a, new_token());
        assert_eq!(preferred_port("ubuntu"), preferred_port("ubuntu"));
    }
}
