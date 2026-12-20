// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Blocking loopback HTTP for a small process (the Headless tray helper) that has no async runtime.
//!
//! Every request goes to `127.0.0.1:<port>` with `Connection: close`; the proof headers are the same
//! ones [`crate::Client`] signs for `agentmux-srv open`. Nothing here uses a URL library or a proxy:
//! the server is on loopback, and the address the proof covers is fixed (`127.0.0.1:<port>`).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::{Client, HelloReply};

/// How long one request may wait for srv's answer.
pub const ANSWER_LIMIT: Duration = Duration::from_secs(10);

/// What srv says about the code `open` minted.
#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    Unused,
    Entered(String),
    Gone,
}

/// srv over its loopback web port, on a channel srv has proved it holds the key on.
pub struct LoopbackClient {
    port: u16,
    base: String,
    bound: String,
    key: String,
    origin: String,
    channel: Mutex<Client>,
    /// Held from signing a request through reading its proved answer, so two threads never send
    /// sequence numbers out of order (srv admits each number once, strictly rising).
    request_lock: Mutex<()>,
    patience: Duration,
}

impl LoopbackClient {
    /// Reach the server at `127.0.0.1:<port>` and have it prove, before anything else is sent, that it
    /// holds this key and is bound to exactly that address. The key is never sent.
    pub fn connect(port: u16, key: &str) -> Result<LoopbackClient, String> {
        Self::connect_with(port, key, ANSWER_LIMIT)
    }

    pub fn connect_with(port: u16, key: &str, patience: Duration) -> Result<LoopbackClient, String> {
        let bound = format!("127.0.0.1:{port}");
        let base = format!("http://{bound}");
        let channel = hello(port, &bound, &base, key, patience)?;
        let origin = channel.declared().map(str::to_string).unwrap_or_else(|| base.clone());
        Ok(LoopbackClient {
            port,
            base,
            bound,
            key: key.to_string(),
            origin,
            channel: Mutex::new(channel),
            request_lock: Mutex::new(()),
            patience,
        })
    }

    /// What the browser opens: the declared public origin when the server has one, else `127.0.0.1:<port>`.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The line the browser is opened at. The code is in the fragment, which is never sent.
    pub fn sign_in_url(&self, code: &str) -> String {
        format!("{}/auth/enter#{code}", self.origin.trim_end_matches('/'))
    }

    /// One hello: a channel srv has proved itself on, at the address this client is talking to.
    fn hello(&self) -> Result<Client, String> {
        hello(self.port, &self.bound, &self.base, &self.key, self.patience)
    }

    /// One signed POST, sent once, with the answer's proof checked before it is used. Requests are
    /// serialized so sequence numbers arrive at srv in order; a refused request (for example an
    /// expired 5-minute channel or one replaced by other callers' hellos) begins a fresh channel
    /// once and is tried again.
    pub fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        let _request = self.request_lock.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = serde_json::to_vec(body).map_err(|e| e.to_string())?;
        let mut reconnected = false;
        loop {
            let signed = self.channel.lock().unwrap_or_else(|e| e.into_inner()).sign("POST", path, &bytes);
            let response = http_request(
                self.port,
                "POST",
                path,
                &[
                    ("content-type".to_string(), "application/json".to_string()),
                    (crate::CHANNEL_HEADER.to_string(), signed.channel),
                    (crate::SEQ_HEADER.to_string(), signed.seq.to_string()),
                    (crate::PROOF_HEADER.to_string(), signed.proof),
                ],
                &bytes,
                self.patience,
            )
            .map_err(|_| format!("could not reach srv at {} (is it running, and is that its web port?)", self.base))?;
            if !(200..300).contains(&response.status) {
                if !reconnected {
                    reconnected = true;
                    let fresh = self.hello()?;
                    *self.channel.lock().unwrap_or_else(|e| e.into_inner()) = fresh;
                    continue;
                }
                return Err("srv did not accept this (it may have restarted: run `agentmux open` again)".into());
            }
            let proof = response.headers.get(crate::PROOF_HEADER).cloned();
            let proved = proof.is_some_and(|p| {
                self.channel
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .answer_ok(signed.seq, response.status, &response.body, &p)
            });
            if !proved {
                return Err("srv's answer did not carry the proof of the key, so it was not used".into());
            }
            return serde_json::from_slice(&response.body).map_err(|_| "srv answered something unexpected".to_string());
        }
    }

    pub fn mint_code(&self) -> Result<String, String> {
        let v = self.post("/auth/code", &json!({}))?;
        v["code"].as_str().map(str::to_string).ok_or_else(|| "srv answered no code".to_string())
    }

    pub fn entry(&self, code: &str) -> Result<Entry, String> {
        let v = self.post("/auth/pending", &json!({ "code": code }))?;
        Ok(match (v["state"].as_str(), v["phrase"].as_str()) {
            (Some("unused"), _) => Entry::Unused,
            (Some("entered"), Some(phrase)) => Entry::Entered(phrase.to_string()),
            _ => Entry::Gone,
        })
    }

    /// Confirm or discard the pending session of `code`. `Ok(true)` when a session of that code was
    /// waiting for the answer.
    pub fn answer(&self, code: &str, accept: bool) -> Result<bool, String> {
        let v = self.post("/auth/confirm", &json!({ "code": code, "accept": accept }))?;
        if let Some(refused) = v["refused"].as_str() {
            return Err(refused.to_string());
        }
        Ok(v["found"].as_bool().unwrap_or(false))
    }

    /// Ask the server to shut down the way `agentmux stop` does on Windows (`/auth/shutdown`).
    pub fn shutdown(&self) -> Result<bool, String> {
        let v = self.post("/auth/shutdown", &json!({}))?;
        Ok(v["stopping"].as_bool() == Some(true))
    }

    /// The App health answer, over the signed channel (`POST /auth/health`).
    pub fn health(&self) -> Result<Value, String> {
        self.post("/auth/health", &json!({}))
    }

    /// The App update-status answer, over the signed channel (`POST /auth/update-status`).
    pub fn update_status(&self) -> Result<Value, String> {
        self.post("/auth/update-status", &json!({}))
    }

    /// Start the Headless upgrade to `version` the way `agentmux update` asks for it (`POST /auth/update`).
    pub fn start_update(&self, version: &str) -> Result<Value, String> {
        self.post("/auth/update", &json!({ "action": "upgrade", "version": version }))
    }
}

/// One hello: a channel srv has proved itself on, at the address `bound`.
fn hello(port: u16, bound: &str, base: &str, key: &str, patience: Duration) -> Result<Client, String> {
    let nonce = crate::new_nonce();
    let response = http_request(
        port,
        "POST",
        "/auth/hello",
        &[("content-type".to_string(), "application/json".to_string())],
        &serde_json::to_vec(&json!({ "nonce": nonce })).map_err(|e| e.to_string())?,
        patience,
    )
    .map_err(|_| format!("could not reach srv at {base} (is it running, and is that its web port?)"))?;
    let not_this_server = || format!(
        "the listener at {bound} did not prove it holds this key file's key, so nothing was sent to it: it is not the server this key file belongs to (check the port, or whether the server restarted)"
    );
    if !(200..300).contains(&response.status) {
        return Err(not_this_server());
    }
    let v: Value = serde_json::from_slice(&response.body).map_err(|_| not_this_server())?;
    let text = |name: &str| v[name].as_str().map(str::to_string);
    let (Some(channel), Some(srv_nonce), Some(declared), Some(proof)) =
        (text("channel"), text("nonce"), text("declared"), text("proof"))
    else {
        return Err(not_this_server());
    };
    Client::accept(key.as_bytes(), &nonce, bound, HelloReply { channel, nonce: srv_nonce, declared, proof })
        .map_err(|_| not_this_server())
}

/// A response read off the loopback socket.
struct Response {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

/// One blocking HTTP/1.1 request to `127.0.0.1:<port>`, with `Connection: close`.
fn http_request(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: &[u8],
    timeout: Duration,
) -> Result<Response, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, timeout).map_err(|e| format!("connect: {e}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if method != "GET" {
        request.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).map_err(|e| format!("write: {e}"))?;
    if method != "GET" && !body.is_empty() {
        stream.write_all(body).map_err(|e| format!("write: {e}"))?;
    }
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| format!("read: {e}"))?;
    parse_response(&raw)
}

fn parse_response(raw: &[u8]) -> Result<Response, String> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| "malformed HTTP response".to_string())?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| "malformed HTTP response".to_string())?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let mut parts = status_line.split_whitespace();
    let _version = parts.next();
    let status: u16 = parts.next().and_then(|s| s.parse().ok()).ok_or_else(|| "malformed HTTP status".to_string())?;
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let rest = &raw[split + 4..];
    let body = if headers.get("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked")) {
        decode_chunked(rest)?
    } else if let Some(len) = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()) {
        if rest.len() < len {
            return Err("short HTTP body".to_string());
        }
        rest[..len].to_vec()
    } else {
        rest.to_vec()
    };
    Ok(Response { status, headers, body })
}

fn decode_chunked(mut rest: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let line_end = rest.windows(2).position(|w| w == b"\r\n").ok_or_else(|| "malformed chunked body".to_string())?;
        let line = std::str::from_utf8(&rest[..line_end]).map_err(|_| "malformed chunked body".to_string())?;
        let size = usize::from_str_radix(line.split(';').next().unwrap_or_default().trim(), 16)
            .map_err(|_| "malformed chunked size".to_string())?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            return Ok(out);
        }
        if rest.len() < size + 2 {
            return Err("short chunked body".to_string());
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size + 2..];
    }
}

/// A plain GET of a JSON answer (`GET /health`, no auth, no key sent).
pub fn get_json(port: u16, path: &str, timeout: Duration) -> Result<Value, String> {
    let response = http_request(port, "GET", path, &[], &[], timeout)?;
    if !(200..300).contains(&response.status) {
        return Err(format!("HTTP {} from {path}", response.status));
    }
    serde_json::from_slice(&response.body).map_err(|_| format!("{path} answered something unexpected"))
}

/// Wait for `condition` every `poll` until `limit`, returning its last answer (or `None` at the limit).
pub fn wait_until<T>(mut condition: impl FnMut() -> Option<T>, poll: Duration, limit: Duration) -> Option<T> {
    let started = Instant::now();
    loop {
        if let Some(value) = condition() {
            return Some(value);
        }
        if started.elapsed() >= limit {
            return None;
        }
        std::thread::sleep(poll.min(limit.saturating_sub(started.elapsed())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Arc;

    /// A tiny HTTP server for one test: reads one whole request and answers `body`.
    fn serve_once(body: &'static [u8], chunked: bool) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut conn, _)) = listener.accept() {
                let _ = read_http_request(&mut conn);
                let response = if chunked {
                    let mut r = format!("HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n", body.len()).into_bytes();
                    r.extend_from_slice(body);
                    r.extend_from_slice(b"\r\n0\r\n\r\n");
                    r
                } else {
                    let mut r = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", body.len()).into_bytes();
                    r.extend_from_slice(body);
                    r
                };
                let _ = conn.write_all(&response);
            }
        });
        port
    }

    #[test]
    fn reads_content_length_and_chunked_bodies() {
        let port = serve_once(br#"{"ok":true}"#, false);
        let v = get_json(port, "/health", Duration::from_secs(2)).unwrap();
        assert_eq!(v["ok"], true);
        let port = serve_once(br#"{"ok":true}"#, true);
        let v = get_json(port, "/health", Duration::from_secs(2)).unwrap();
        assert_eq!(v["ok"], true);
    }

    #[test]
    fn a_post_sends_its_body_and_json_type() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(None));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            if let Ok((mut conn, _)) = listener.accept() {
                let request = read_http_request(&mut conn);
                *seen2.lock().unwrap() = Some(request);
                let _ = conn.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}");
            }
        });
        let response = http_request(port, "POST", "/auth/hello", &[("content-type".into(), "application/json".into())], b"{}", Duration::from_secs(2)).unwrap();
        assert_eq!(response.status, 200);
        let (method, path, headers, body) = seen.lock().unwrap().take().unwrap();
        assert_eq!((method.as_str(), path.as_str(), body.as_slice()), ("POST", "/auth/hello", &b"{}"[..]));
        assert_eq!(headers.get("content-type").map(String::as_str), Some("application/json"));
        assert_eq!(headers.get("content-length").map(String::as_str), Some("2"));
    }

    #[test]
    fn connect_refuses_a_listener_that_does_not_prove_the_key() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(None));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            if let Ok((mut conn, _)) = listener.accept() {
                let request = read_http_request(&mut conn);
                *seen2.lock().unwrap() = Some(request);
                let body = br#"{"channel":"x"}"#;
                let response = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", body.len());
                let _ = conn.write_all(response.as_bytes());
                let _ = conn.write_all(body);
            }
        });
        let err = LoopbackClient::connect_with(port, "the-key", Duration::from_secs(2)).err().unwrap();
        assert!(err.contains("did not prove"), "{err}");
        let (method, path, headers, body) = seen.lock().unwrap().take().unwrap();
        assert_eq!((method.as_str(), path.as_str()), ("POST", "/auth/hello"));
        let sent = format!("{} {} {:?} {}", method, path, headers, String::from_utf8_lossy(&body)).to_lowercase();
        assert!(!sent.contains("the-key"), "the key reached the listener: {sent}");
        assert!(!headers.keys().any(|k| k == crate::CHANNEL_HEADER || k == crate::PROOF_HEADER || k == "x-authkey"), "{headers:?}");
        assert!(!headers.keys().any(|k| k == crate::SEQ_HEADER), "nothing but the hello was sent: {headers:?}");
    }

    fn read_http_request(conn: &mut TcpStream) -> (String, String, HashMap<String, String>, Vec<u8>) {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 2048];
        let mut split = None;
        let mut length = 0usize;
        loop {
            let n = conn.read(&mut tmp).unwrap_or(0);
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if split.is_none() {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    split = Some(pos);
                    let head = String::from_utf8_lossy(&buf[..pos]).to_lowercase();
                    if let Some(line) = head.lines().find(|l| l.starts_with("content-length:")) {
                        length = line[15..].trim().parse().unwrap_or(0);
                    }
                }
            }
            if let Some(pos) = split {
                if buf.len() >= pos + 4 + length {
                    break;
                }
            }
        }
        let pos = split.expect("a request with a head");
        let head = String::from_utf8_lossy(&buf[..pos]).to_string();
        let mut lines = head.split("\r\n");
        let mut request_line = lines.next().unwrap_or_default().split_whitespace();
        let method = request_line.next().unwrap_or_default().to_string();
        let path = request_line.next().unwrap_or_default().to_string();
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
            }
        }
        let body = buf[pos + 4..].to_vec();
        (method, path, headers, body)
    }

    fn write_http(conn: &mut TcpStream, status: u16, body: &[u8], proof: Option<&str>) {
        let mut head = format!("HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n", body.len());
        if let Some(proof) = proof {
            head.push_str(&format!("{}: {proof}\r\n", crate::PROOF_HEADER));
        }
        head.push_str("\r\n");
        let _ = conn.write_all(head.as_bytes());
        let _ = conn.write_all(body);
    }

    #[test]
    fn the_blocking_client_speaks_the_full_local_proof_protocol() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let key = "the-key-for-this-test";
        let server = std::thread::spawn(move || {
            let channels = crate::Channels::default();
            let bound = format!("127.0.0.1:{port}");
            let mut accepted = Vec::new();
            for _ in 0..6 {
                let (mut conn, _) = listener.accept().unwrap();
                let (method, path, headers, body) = read_http_request(&mut conn);
                if path == "/auth/hello" {
                    let v: Value = serde_json::from_slice(&body).unwrap();
                    let nonce = v["nonce"].as_str().unwrap();
                    let h = channels.hello(key.as_bytes(), nonce, &bound, "", Instant::now()).unwrap();
                    let bytes = serde_json::to_vec(&json!({ "channel": h.channel, "nonce": h.nonce, "declared": "", "proof": h.proof })).unwrap();
                    write_http(&mut conn, 200, &bytes, None);
                    continue;
                }
                let hdr = |n: &str| headers.get(n).map(String::as_str).unwrap_or("");
                let method_ok = method == "POST";
                let seq = hdr(crate::SEQ_HEADER).parse::<u64>().unwrap_or(0);
                let admitted = if method_ok { channels.admit(hdr(crate::CHANNEL_HEADER), seq, "POST", &path, &body, hdr(crate::PROOF_HEADER), Instant::now()) } else { None };
                let Some(a) = admitted else {
                    write_http(&mut conn, 403, b"not accepted", None);
                    continue;
                };
                let answer = match path.as_str() {
                    "/auth/code" => json!({ "code": "code-1" }),
                    "/auth/pending" => json!({ "state": "entered", "phrase": "kela-mivo" }),
                    "/auth/confirm" => {
                        let req: Value = serde_json::from_slice(&body).unwrap();
                        accepted.push(req["accept"].as_bool().unwrap_or(false));
                        json!({ "found": true })
                    }
                    "/auth/update-status" => json!({
                        "state": "available",
                        "latest": "0.60.55",
                        "can_download": true,
                        "download": { "version": "0.60.55", "state": "ready" }
                    }),
                    "/auth/update" => {
                        let req: Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(req["action"], "upgrade");
                        json!({ "answer": { "result": "started", "version": req["version"].clone() } })
                    }
                    _ => json!({}),
                };
                let bytes = serde_json::to_vec(&answer).unwrap();
                let proof = crate::response_proof(&a.key, a.seq, 200, &bytes);
                write_http(&mut conn, 200, &bytes, Some(&proof));
            }
            accepted
        });
        let client = LoopbackClient::connect_with(port, key, Duration::from_secs(2)).unwrap();
        assert_eq!(client.origin(), format!("http://127.0.0.1:{port}"));
        assert_eq!(client.mint_code().unwrap(), "code-1");
        assert_eq!(client.entry("code-1").unwrap(), Entry::Entered("kela-mivo".into()));
        assert!(client.answer("code-1", true).unwrap());
        let status = client.update_status().unwrap();
        assert_eq!(status["latest"], "0.60.55");
        assert_eq!(status["download"]["state"], "ready");
        let started = client.start_update("0.60.55").unwrap();
        assert_eq!(started["answer"]["result"], "started");
        assert_eq!(started["answer"]["version"], "0.60.55");
        assert_eq!(server.join().unwrap(), vec![true]);
    }

    fn serve_hello_and_refuse_first_request(listener: TcpListener, key: &'static str, port: u16) -> std::thread::JoinHandle<usize> {
        std::thread::spawn(move || {
            let channels = crate::Channels::default();
            let bound = format!("127.0.0.1:{port}");
            let mut hellos = 0;
            let mut refused = false;
            for _ in 0..4 {
                let (mut conn, _) = listener.accept().unwrap();
                let (_method, path, headers, body) = read_http_request(&mut conn);
                if path == "/auth/hello" {
                    hellos += 1;
                    let v: Value = serde_json::from_slice(&body).unwrap();
                    let nonce = v["nonce"].as_str().unwrap();
                    let h = channels.hello(key.as_bytes(), nonce, &bound, "", Instant::now()).unwrap();
                    let bytes = serde_json::to_vec(&json!({ "channel": h.channel, "nonce": h.nonce, "declared": "", "proof": h.proof })).unwrap();
                    write_http(&mut conn, 200, &bytes, None);
                    continue;
                }
                if !refused {
                    refused = true;
                    write_http(&mut conn, 403, b"not accepted", None);
                    continue;
                }
                let hdr = |n: &str| headers.get(n).map(String::as_str).unwrap_or("");
                let seq = hdr(crate::SEQ_HEADER).parse::<u64>().unwrap_or(0);
                let a = channels.admit(hdr(crate::CHANNEL_HEADER), seq, "POST", &path, &body, hdr(crate::PROOF_HEADER), Instant::now());
                let Some(a) = a else {
                    write_http(&mut conn, 403, b"not accepted", None);
                    continue;
                };
                let bytes = serde_json::to_vec(&json!({ "code": "code-1" })).unwrap();
                let proof = crate::response_proof(&a.key, a.seq, 200, &bytes);
                write_http(&mut conn, 200, &bytes, Some(&proof));
            }
            hellos
        })
    }

    #[test]
    fn a_refused_request_begins_a_fresh_channel_once_and_is_tried_again() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = serve_hello_and_refuse_first_request(listener, "the-key-for-this-test", port);
        let client = LoopbackClient::connect_with(port, "the-key-for-this-test", Duration::from_secs(2)).unwrap();
        assert_eq!(client.mint_code().unwrap(), "code-1");
        assert_eq!(server.join().unwrap(), 2, "one hello at connect and one when the request was refused");
    }

    #[test]
    fn requests_from_two_threads_keep_their_sequence_numbers_in_order() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let key = "the-key-for-this-test";
        let server = std::thread::spawn(move || {
            let channels = crate::Channels::default();
            let bound = format!("127.0.0.1:{port}");
            let mut seqs = Vec::new();
            for n in 0..5 {
                let (mut conn, _) = listener.accept().unwrap();
                let (_method, path, headers, body) = read_http_request(&mut conn);
                if path == "/auth/hello" {
                    let v: Value = serde_json::from_slice(&body).unwrap();
                    let nonce = v["nonce"].as_str().unwrap();
                    let h = channels.hello(key.as_bytes(), nonce, &bound, "", Instant::now()).unwrap();
                    let bytes = serde_json::to_vec(&json!({ "channel": h.channel, "nonce": h.nonce, "declared": "", "proof": h.proof })).unwrap();
                    write_http(&mut conn, 200, &bytes, None);
                    continue;
                }
                let hdr = |n: &str| headers.get(n).map(String::as_str).unwrap_or("");
                let seq = hdr(crate::SEQ_HEADER).parse::<u64>().unwrap_or(0);
                let Some(a) = channels.admit(hdr(crate::CHANNEL_HEADER), seq, "POST", &path, &body, hdr(crate::PROOF_HEADER), Instant::now()) else {
                    write_http(&mut conn, 403, b"not accepted", None);
                    continue;
                };
                seqs.push(a.seq);
                let bytes = serde_json::to_vec(&json!({ "code": format!("c{n}") })).unwrap();
                let proof = crate::response_proof(&a.key, a.seq, 200, &bytes);
                write_http(&mut conn, 200, &bytes, Some(&proof));
            }
            seqs
        });
        let client = Arc::new(LoopbackClient::connect_with(port, key, Duration::from_secs(2)).unwrap());
        let (c1, c2) = (client.clone(), client.clone());
        let t1 = std::thread::spawn(move || (0..2).map(|_| c1.mint_code()).collect::<Vec<_>>());
        let t2 = std::thread::spawn(move || (0..2).map(|_| c2.mint_code()).collect::<Vec<_>>());
        let r1 = t1.join().unwrap();
        let r2 = t2.join().unwrap();
        assert!(r1.iter().chain(r2.iter()).all(|r| r.is_ok()), "{r1:?} {r2:?}");
        assert_eq!(server.join().unwrap(), vec![1, 2, 3, 4], "requests arrive in the order they were signed");
    }

    #[test]
    fn wait_until_stops_at_its_limit() {
        let answered = std::cell::Cell::new(0);
        let out = wait_until(|| { answered.set(answered.get() + 1); if answered.get() == 3 { Some(7) } else { None } }, Duration::from_millis(1), Duration::from_secs(1));
        assert_eq!(out, Some(7));
        assert_eq!(wait_until(|| None::<()>, Duration::from_millis(1), Duration::from_millis(5)), None);
    }
}
