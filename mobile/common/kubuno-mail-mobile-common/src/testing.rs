//! Test support: a tiny in-process HTTP server standing in for the Kubuno core + Mail module, and a signed-in session
//! against it. It speaks just enough HTTP/1.1 for the real API client (rustls / reqwest) to talk to it over a local
//! socket, so the tests exercise the real request building (paths, query encoding, the bearer token) and the real
//! response parsing, with no network and no new dependency.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kubuno_mobile_account::{MemorySecretStore, NativeTokens, Session, User};

/// An access token whose `exp` is in the year 2100, so the session never tries to refresh it. (Header
/// `{"alg":"HS256","typ":"JWT"}`, payload `{"sub":"u-test","iat":1700000000,"exp":4102444800}`, a dummy signature.)
const LONG_LIVED_JWT: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJ1LXRlc3QiLCJpYXQiOjE3MDAwMDAwMDAsImV4cCI6NDEwMjQ0NDgwMH0.sig";

/// What the mock saw of one request.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    /// The HTTP method (`GET`, `POST`).
    pub method: String,
    /// Path and query, as sent (`/api/v1/mail/threads?folder=inbox&limit=30`).
    pub target: String,
    /// Whether the request carried a bearer token.
    pub bearer: bool,
    /// Whether it carried the device key header.
    pub device_key: bool,
    /// The `Idempotency-Key` header, when there was one.
    pub idempotency_key: Option<String>,
    /// The request body (empty for a `GET`).
    pub body: String,
}

impl Seen {
    /// The body parsed as JSON (`Null` when it is empty or not JSON).
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or(serde_json::Value::Null)
    }
}

/// `(status, JSON body)` the mock answers with for a request `(path, query)`.
type Handler = dyn Fn(&str, &str) -> (u16, String) + Send + Sync + 'static;

/// A running mock server; it stops when dropped.
pub struct Mock {
    pub base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    stop: Arc<AtomicBool>,
    addr: std::net::SocketAddr,
}

impl Mock {
    /// Every request received so far, oldest first.
    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the blocking `accept` so the server thread can see the flag and end.
        let _ = TcpStream::connect(self.addr);
    }
}

/// Start a mock server on a free local port; `handler` answers `(path, query)` with `(status, json)`. Authenticated
/// calls without a bearer token get a 401 before the handler is asked, like the real core.
pub fn serve(handler: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
    let addr = listener.local_addr().expect("local address");
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let stop = Arc::new(AtomicBool::new(false));
    let handler: Arc<Handler> = Arc::new(handler);
    {
        let (seen, stop) = (seen.clone(), stop.clone());
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                let (seen, handler) = (seen.clone(), handler.clone());
                std::thread::spawn(move || handle(conn, &seen, handler.as_ref()));
            }
        });
    }
    Mock { base: format!("http://{addr}"), seen, stop, addr }
}

/// Answer one request on `conn` (`Connection: close`: one request per connection keeps the mock trivial).
fn handle(mut conn: TcpStream, seen: &Mutex<Vec<Seen>>, handler: &Handler) {
    let _ = conn.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    let head_end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
        match conn.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next().unwrap_or("").split(' ');
    let method = request_line.next().unwrap_or("").to_string();
    let target = request_line.next().unwrap_or("/").to_string();
    let header = |name: &str| {
        lines.clone().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    };
    let bearer = header("authorization").is_some_and(|v| v.starts_with("Bearer "));
    let device_key = header("x-kubuno-device-key").is_some();
    let idempotency_key = header("idempotency-key");
    // The body: as many bytes as `Content-Length` says, some of which may already be in the buffer.
    let wanted = header("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    while buf.len() < head_end + wanted {
        match conn.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let body = String::from_utf8_lossy(&buf[head_end..(head_end + wanted).min(buf.len())]).to_string();
    if let Ok(mut s) = seen.lock() {
        s.push(Seen { method, target: target.clone(), bearer, device_key, idempotency_key, body });
    }
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let (status, body) = if bearer { handler(path, query) } else { (401, r#"{"error":"UNAUTHORIZED"}"#.to_string()) };
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        404 => "Not Found",
        422 => "Unprocessable Entity",
        _ => "Error",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = conn.write_all(response.as_bytes());
    let _ = conn.flush();
}

/// Held by a test for as long as it relies on the UI queue ([`wait_until`]): the queue is process-wide while the app
/// state is per thread, so two such tests at once would run each other's posted results.
pub fn ui_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Run `fut` on the app's background runtime (where the real calls run) and wait for its result.
pub fn block_on<T: Send + 'static>(fut: impl std::future::Future<Output = T> + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    kubuno_mobile_account::spawn(async move {
        let _ = tx.send(fut.await);
    });
    rx.recv_timeout(Duration::from_secs(20)).expect("the call finished in time")
}

/// Let the UI thread's queue run (the results the background calls posted) until `done` holds, or fail after 20 s.
/// Only one test at a time may rely on this (the queue is process-wide, the app state is per thread).
pub fn wait_until(mut done: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    loop {
        kubuno_mobile_render::run_ui_tasks();
        if done() {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "the condition was not reached in time");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A session signed in on `base` (the mock), with a token that never needs refreshing.
pub fn test_session(base: &str) -> Session {
    let tokens = NativeTokens {
        access_token: LONG_LIVED_JWT.to_string(),
        refresh_token: "refresh-1".to_string(),
        refresh_expires_at: None,
        user: User {
            id: "u-test".to_string(),
            email: Some("zoe@kubuno.test".to_string()),
            display_name: Some("Zoé Test".to_string()),
            username: Some("zoe".to_string()),
        },
    };
    Session::adopt(Arc::new(MemorySecretStore::new()), base, "device-1", tokens).expect("open the test session")
}
