//! Gedeelde mappen via WebDAV: werkt met elke guest (Windows, Linux, macOS)
//! en op elke host, ook waar virtio-9p niet bestaat (Windows-host) of de guest
//! geen 9p-driver heeft (Windows-guest).
//!
//! Veiligheid:
//! - De server luistert alleen op 127.0.0.1. De VM bereikt hem via het
//!   NAT-adres van de host (10.0.2.2), andere computers op je netwerk niet.
//! - Elke URL begint met een lang, geheim token per VM (128 bit). Zonder dat
//!   token geeft de server niets prijs, ook niet aan andere programma's op je pc.
//! - Alleen-lezen mappen accepteren geen schrijfopdrachten (alleen GET/PROPFIND).
//!
//! In de guest:
//! - Windows: `net use Z: http://10.0.2.2:<poort>/<token>/<naam>` (WebClient-dienst)
//! - Linux:   `gio mount dav://10.0.2.2:<poort>/<token>/<naam>` of davfs2
//! - macOS:   Finder → Verbind met server → `http://10.0.2.2:<poort>/<token>/<naam>`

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

/// Draaiende WebDAV-server voor één VM. Stopt bij `drop`.
pub struct ShareServer {
    port: u16,
    token: String,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// Nieuw geheim token (32 hex-tekens = 128 bit).
pub fn new_token() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("geen willekeurige getallen van het OS");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Token van een VM: bewaard in de VM-map, zodat de URL in de guest na een
/// herstart dezelfde blijft (een gekoppelde netwerkschijf blijft werken).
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

/// Vaste poort per VM (afgeleid van de id), zodat de URL stabiel blijft.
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
                return Err(Error::Invalid(format!("gedeelde map '{}' bestaat niet: {}", sf.name, sf.path.display())));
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

    /// URL van een gedeelde map, gezien vanuit de VM (`host_ip` = 10.0.2.2 bij NAT).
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

/// Vergelijk zonder vroeg te stoppen (geen timing-lek van het token).
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn route(req: Request<hyper::body::Incoming>, handlers: &HashMap<String, DavHandler>, token: &str) -> Response<Body> {
    let path = req.uri().path().to_string();
    let mut parts = path.trim_start_matches('/').splitn(3, '/');
    let (t, share) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));

    // Windows' WebDAV-client vraagt eerst OPTIONS (en soms PROPFIND) op de
    // bovenliggende mappen. Daar antwoorden we minimaal, zonder iets te verraden.
    if req.method() == hyper::Method::OPTIONS {
        return Response::builder()
            .status(StatusCode::OK)
            .header("DAV", "1, 2")
            .header("MS-Author-Via", "DAV")
            .header("Allow", "OPTIONS, GET, HEAD, PROPFIND, PUT, DELETE, MKCOL, COPY, MOVE, LOCK, UNLOCK, PROPPATCH")
            .body(Body::empty())
            .unwrap();
    }
    // Windows toont de server ook onder "Netwerk" (\\10.0.2.2@poort). Wie die
    // opent, krijgt geen fout maar een uitleg; het token en de mappen blijven geheim.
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

const HINT_FILE_URL: &str = "Gedeelde%20mappen%20staan%20onder%20Deze%20pc.txt";
const HINT_TEXT: &str = "De gedeelde mappen van YorVM staan in de Verkenner onder \"Deze pc\", als netwerkstation met de naam van de map.\r\n\r\nStaan ze er niet? Voer op het station YORVMTOOLS \"Controleer YorVM.cmd\" uit; dat zegt wat er ontbreekt.\r\n";

/// Antwoord op de wortel van de server: een map met alleen een uitlegbestand.
fn root_hint(method: &hyper::Method, is_root: bool) -> Response<Body> {
    match method.as_str() {
        "PROPFIND" => {
            let file = format!(
                "<D:response><D:href>/{HINT_FILE_URL}</D:href><D:propstat><D:prop><D:displayname>Gedeelde mappen staan onder Deze pc.txt</D:displayname><D:resourcetype/><D:getcontentlength>{}</D:getcontentlength><D:getcontenttype>text/plain</D:getcontenttype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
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
        // Zonder (of met fout) token: niets
        let r = http(p, "GET /00000000000000000000000000000000/werk/hallo.txt HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 404"), "{r}");
        // Schrijven in de gewone map
        let r = http(p, &format!("PUT /{token}/werk/nieuw.txt HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc"));
        assert!(r.starts_with("HTTP/1.1 201") || r.starts_with("HTTP/1.1 204"), "{r}");
        assert_eq!(std::fs::read_to_string(rw.path().join("nieuw.txt")).unwrap(), "abc");
        // Schrijven in de alleen-lezen map wordt geweigerd
        let r = http(p, &format!("PUT /{token}/lezen/nieuw.txt HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc"));
        assert!(r.starts_with("HTTP/1.1 405"), "{r}");
        assert!(!ro.path().join("nieuw.txt").exists());
        // Uit de map breken lukt niet
        let r = http(p, &format!("GET /{token}/werk/../../../../etc/passwd HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"));
        assert!(!r.contains("root:"), "{r}");
        // De wortel (Windows: Netwerk, \\10.0.2.2@poort) geeft een uitleg, geen mappen of token.
        let r = http(p, "PROPFIND / HTTP/1.1\r\nHost: x\r\nDepth: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 207") && r.contains("Deze pc") && !r.contains(&token) && !r.contains("werk"), "{r}");
        let r = http(p, &format!("GET /{HINT_FILE_URL} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"));
        assert!(r.starts_with("HTTP/1.1 200") && r.contains("Deze pc"), "{r}");
        let r = http(p, "PUT /nieuw.txt HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc");
        assert!(r.starts_with("HTTP/1.1 404"), "schrijven in de wortel kan niet: {r}");
        // PROPFIND (mappenlijst) werkt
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
