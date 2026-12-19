//! The pack's HTTP server: an accept thread, a bounded queue and a pool of worker threads.
//!
//! `GET|HEAD /pack-<8hex>.zip` serves any kept version (the current one and recent replaced
//! ones). Responses carry an ETag and immutable caching; `If-None-Match` answers `304`. Anything
//! else is `404`, other methods `405`. Slow clients only hold their own worker, and every read
//! and write checks the stop flag so disabling the plugin doesn't wait out their timeouts.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::lock;
use crate::pack::prune_retired;

const QUEUE: usize = 64;
const MAX_HEAD: usize = 8192;
const READ_DEADLINE: Duration = Duration::from_secs(5);
const WRITE_DEADLINE: Duration = Duration::from_secs(30);
const SLICE: Duration = Duration::from_millis(200);
const CHUNK: usize = 16 * 1024;
const CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

/// The threads of a running HTTP server.
pub struct HttpHandles {
    handles: Vec<JoinHandle<()>>,
}

impl HttpHandles {
    /// Waits for the accept thread and every worker to finish (after `stop` is set and the
    /// accept thread exits, closing the queue).
    pub fn join(self) {
        for handle in self.handles {
            let _ = handle.join();
        }
    }
}

/// Binds the listening socket on `bind:port`.
pub fn bind(shared: &crate::Shared) -> std::io::Result<TcpListener> {
    let addr = format!("{}:{}", shared.settings.bind, shared.settings.port);
    let listener = TcpListener::bind(&addr)?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Starts the accept thread and `threads` workers for a bound listener.
pub fn start(shared: &Arc<crate::Shared>, listener: TcpListener) -> std::io::Result<HttpHandles> {
    listener.set_nonblocking(true)?;
    let (tx, rx) = sync_channel::<TcpStream>(QUEUE);
    let rx = Arc::new(Mutex::new(rx));
    let mut handles = Vec::with_capacity(1 + shared.settings.threads);
    let accept_shared = Arc::clone(shared);
    let accept = thread::Builder::new()
        .name("hud-accept".into())
        .spawn(move || accept_loop(accept_shared, listener, tx))?;
    handles.push(accept);
    for index in 0..shared.settings.threads {
        let worker_shared = Arc::clone(shared);
        let worker_rx = Arc::clone(&rx);
        match thread::Builder::new()
            .name(format!("hud-http-{index}"))
            .spawn(move || worker_loop(worker_shared, worker_rx))
        {
            Ok(handle) => handles.push(handle),
            Err(e) => {
                shared
                    .stop
                    .store(true, std::sync::atomic::Ordering::Release);
                for handle in handles {
                    let _ = handle.join();
                }
                return Err(e);
            }
        }
    }
    Ok(HttpHandles { handles })
}

fn stopped(shared: &crate::Shared) -> bool {
    shared.stop.load(std::sync::atomic::Ordering::Acquire)
}

fn accept_loop(
    shared: Arc<crate::Shared>,
    listener: TcpListener,
    tx: std::sync::mpsc::SyncSender<TcpStream>,
) {
    while !stopped(&shared) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_nodelay(true);
                match tx.try_send(stream) {
                    Ok(()) => {}
                    // The queue is full or workers are gone: close this connection; the client
                    // retries on its own.
                    Err(TrySendError::Full(stream)) | Err(TrySendError::Disconnected(stream)) => {
                        drop(stream);
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20))
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn worker_loop(shared: Arc<crate::Shared>, rx: Arc<Mutex<std::sync::mpsc::Receiver<TcpStream>>>) {
    loop {
        if stopped(&shared) {
            return;
        }
        let next = {
            let guard = lock(&rx);
            guard.recv()
        };
        match next {
            Ok(stream) => {
                if stopped(&shared) {
                    return;
                }
                let _ = handle_conn(&shared, stream);
            }
            Err(_) => return,
        }
    }
}

/// Parses the request line and headers; returns `(method, target, headers)`.
fn parse_request(head: &[u8]) -> Option<(String, String, Vec<(String, String)>)> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split(' ');
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let version = parts.next()?;
    if !version.starts_with("HTTP/") || parts.next().is_some() {
        return None;
    }
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    Some((method, target, headers))
}

/// The 8 lowercase hex digits of `/pack-<8hex>.zip`, if the path has that shape.
fn pack_prefix(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/pack-")?.strip_suffix(".zip")?;
    if rest.len() != 8 || !rest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(rest.to_ascii_lowercase())
}

fn etag_matches(headers: &[(String, String)], sha1: &str) -> bool {
    let quoted = format!("\"{sha1}\"");
    headers
        .iter()
        .filter(|(name, _)| name == "if-none-match")
        .flat_map(|(_, value)| value.split(','))
        .map(str::trim)
        .any(|token| {
            let token = token.strip_prefix("W/").unwrap_or(token);
            token == "*" || token == quoted
        })
}

fn handle_conn(shared: &crate::Shared, mut stream: TcpStream) -> std::io::Result<()> {
    let _ = stream.set_nonblocking(false);
    let deadline = Instant::now() + READ_DEADLINE;
    let mut request = Vec::with_capacity(1024);
    let mut buf = [0u8; 1024];
    loop {
        if stopped(shared) {
            return Ok(());
        }
        if request.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if request.len() >= MAX_HEAD {
            return Ok(());
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(());
        }
        let wait = (deadline - now).min(SLICE);
        let _ = stream.set_read_timeout(Some(wait));
        match stream.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                request.extend_from_slice(&buf[..n]);
                if request.len() > MAX_HEAD && !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    return Ok(());
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => return Ok(()),
        }
    }
    let Some((method, target, headers)) = parse_request(&request) else {
        let _ = write_response(
            shared,
            &mut stream,
            b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return Ok(());
    };
    if method != "GET" && method != "HEAD" {
        let _ = write_response(
            shared,
            &mut stream,
            b"HTTP/1.1 405 Method Not Allowed\r\nAllow: GET, HEAD\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return Ok(());
    }
    let path = target.split(['?', '#']).next().unwrap_or(&target);
    let Some(prefix) = pack_prefix(path) else {
        write_response(
            shared,
            &mut stream,
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return Ok(());
    };
    let pack = {
        let mut built = lock(&shared.built);
        prune_retired(
            &mut built.retired,
            shared.settings.keep_versions,
            Instant::now(),
        );
        built.find(&prefix)
    };
    let Some(pack) = pack else {
        write_response(
            shared,
            &mut stream,
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return Ok(());
    };
    let etag = format!("\"{}\"", pack.sha1);
    if etag_matches(&headers, &pack.sha1) {
        let head = format!(
            "HTTP/1.1 304 Not Modified\r\nETag: {etag}\r\nCache-Control: {CACHE_CONTROL}\r\nConnection: close\r\n\r\n"
        );
        write_response(shared, &mut stream, head.as_bytes());
        return Ok(());
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nETag: {etag}\r\nCache-Control: {CACHE_CONTROL}\r\nConnection: close\r\n\r\n",
        pack.zip.len()
    );
    if !write_response(shared, &mut stream, head.as_bytes()) {
        return Ok(());
    }
    if method == "HEAD" {
        return Ok(());
    }
    for chunk in pack.zip.chunks(CHUNK) {
        if stopped(shared) {
            return Ok(());
        }
        if !write_chunk(shared, &mut stream, chunk) {
            return Ok(());
        }
    }
    Ok(())
}

/// Writes a full small response (headers, error pages) within the write deadline.
fn write_response(shared: &crate::Shared, stream: &mut TcpStream, bytes: &[u8]) -> bool {
    let deadline = Instant::now() + READ_DEADLINE;
    let mut offset = 0;
    while offset < bytes.len() {
        if stopped(shared) {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let _ = stream.set_write_timeout(Some((deadline - now).min(SLICE)));
        match stream.write(&bytes[offset..]) {
            Ok(0) => return false,
            Ok(n) => offset += n,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => return false,
        }
    }
    true
}

/// Writes one body chunk within 30 seconds; returns whether the whole chunk went out.
fn write_chunk(shared: &crate::Shared, stream: &mut TcpStream, bytes: &[u8]) -> bool {
    let deadline = Instant::now() + WRITE_DEADLINE;
    let mut offset = 0;
    while offset < bytes.len() {
        if stopped(shared) {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let _ = stream.set_write_timeout(Some((deadline - now).min(SLICE)));
        match stream.write(&bytes[offset..]) {
            Ok(0) => return false,
            Ok(n) => offset += n,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::testutil::test_shared;

    fn test_settings() -> Settings {
        let s = Settings::parse(|_| None, |_| None, |_| None);
        Settings {
            port: 25565,
            rebuild_delay_ms: 0,
            ..s
        }
    }

    fn raw(addr: std::net::SocketAddr, request: &str) -> Vec<u8> {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut out = Vec::new();
        stream.read_to_end(&mut out).unwrap();
        out
    }

    fn text(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    fn split_head(bytes: &[u8]) -> (String, Vec<u8>) {
        let pos = bytes
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("header end");
        (
            String::from_utf8_lossy(&bytes[..pos + 4]).into_owned(),
            bytes[pos + 4..].to_vec(),
        )
    }

    #[test]
    fn serves_pack_with_headers_and_versions() {
        let shared = test_shared(test_settings());
        shared
            .pack_put("plug", &[("assets/plug/a.txt", &b"hello"[..])])
            .eq(&0)
            .then_some(())
            .expect("put ok");
        assert!(shared.rebuild_once());
        let first = shared.current_pack().unwrap();
        let first_sha = first.sha1.clone();
        let first_zip = first.zip.clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handles = start(&shared, listener).unwrap();

        // GET: 200 with headers and the zip bytes.
        let resp = raw(
            addr,
            &format!(
                "GET /pack-{}.zip HTTP/1.1\r\nHost: x\r\n\r\n",
                &first_sha[..8]
            ),
        );
        let (head, body) = split_head(&resp);
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
        assert!(head.contains(&format!("ETag: \"{first_sha}\"\r\n")));
        assert!(head.contains("Cache-Control: public, max-age=31536000, immutable\r\n"));
        assert!(head.contains(&format!("Content-Length: {}\r\n", first_zip.len())));
        assert!(head.contains("Content-Type: application/zip\r\n"));
        assert!(head.contains("Connection: close\r\n"));
        assert_eq!(body, first_zip);

        // HEAD: same headers, no body.
        let resp = raw(
            addr,
            &format!(
                "HEAD /pack-{}.zip HTTP/1.1\r\nHost: x\r\n\r\n",
                &first_sha[..8]
            ),
        );
        let (head, body) = split_head(&resp);
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(head.contains(&format!("Content-Length: {}\r\n", first_zip.len())));
        assert!(body.is_empty());

        // If-None-Match: quoted hash or star → 304 without a body.
        let resp = raw(
            addr,
            &format!(
                "GET /pack-{}.zip HTTP/1.1\r\nIf-None-Match: \"{first_sha}\"\r\n\r\n",
                &first_sha[..8]
            ),
        );
        let (head, body) = split_head(&resp);
        assert!(head.starts_with("HTTP/1.1 304 Not Modified\r\n"), "{head}");
        assert!(head.contains(&format!("ETag: \"{first_sha}\"\r\n")));
        assert!(head.contains("Cache-Control: public, max-age=31536000, immutable\r\n"));
        assert!(body.is_empty());
        let resp = raw(
            addr,
            &format!(
                "GET /pack-{}.zip HTTP/1.1\r\nIf-None-Match: *\r\n\r\n",
                &first_sha[..8]
            ),
        );
        assert!(text(&resp).starts_with("HTTP/1.1 304 Not Modified\r\n"));

        // Unknown paths, unknown hashes and other methods.
        assert!(text(&raw(addr, "GET /other HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 404 "));
        assert!(
            text(&raw(addr, "GET /pack-deadbeef.zip HTTP/1.1\r\n\r\n"))
                .starts_with("HTTP/1.1 404 ")
        );
        assert!(
            text(&raw(addr, "GET /pack-xyz.zip HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 404 ")
        );
        assert!(
            text(&raw(
                addr,
                &format!("POST /pack-{}.zip HTTP/1.1\r\n\r\n", &first_sha[..8])
            ))
            .starts_with("HTTP/1.1 405 ")
        );
        assert!(text(&raw(addr, "POST /other HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 405 "));

        // Rebuild: the old URL still works for downloads in progress, the new one too.
        assert_eq!(
            shared.pack_put("plug", &[("assets/plug/b.txt", &b"world"[..])]),
            0
        );
        assert!(shared.rebuild_once());
        let second = shared.current_pack().unwrap();
        assert_ne!(second.sha1, first_sha);
        assert_eq!(second.revision, 2);
        let old = raw(
            addr,
            &format!("GET /pack-{}.zip HTTP/1.1\r\n\r\n", &first_sha[..8]),
        );
        let (head, body) = split_head(&old);
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"));
        assert_eq!(body, first_zip);
        let new = raw(
            addr,
            &format!("GET /pack-{}.zip HTTP/1.1\r\n\r\n", &second.sha1[..8]),
        );
        let (head, body) = split_head(&new);
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"));
        assert_eq!(body, second.zip);

        shared
            .stop
            .store(true, std::sync::atomic::Ordering::Release);
        handles.join();
    }

    #[test]
    fn slow_client_does_not_block_others() {
        let mut settings = test_settings();
        settings.threads = 2;
        let shared = test_shared(settings);
        assert!(shared.rebuild_once());
        let pack = shared.current_pack().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handles = start(&shared, listener).unwrap();

        // One client sends half a request and stalls, holding one worker for up to 5 seconds.
        let mut slow = TcpStream::connect(addr).unwrap();
        slow.write_all(b"GET /pack-").unwrap();
        thread::sleep(Duration::from_millis(80));
        let started = Instant::now();
        let resp = raw(
            addr,
            &format!("GET /pack-{}.zip HTTP/1.1\r\n\r\n", &pack.sha1[..8]),
        );
        let (head, body) = split_head(&resp);
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"));
        assert_eq!(body.len(), pack.zip.len());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "fast request waited for the slow one"
        );

        // A second slow client meanwhile does not get through either: checks parallel workers.
        let started = Instant::now();
        let resp = raw(
            addr,
            &format!("HEAD /pack-{}.zip HTTP/1.1\r\n\r\n", &pack.sha1[..8]),
        );
        assert!(text(&resp).starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(started.elapsed() < Duration::from_secs(2));

        // Disabling does not wait out the slow client's read timeout.
        let started = Instant::now();
        shared
            .stop
            .store(true, std::sync::atomic::Ordering::Release);
        drop(slow);
        handles.join();
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "shutdown waited for slow reads"
        );
    }
}
