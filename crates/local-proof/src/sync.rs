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

    /// One signed POST, sent once, with the answer's proof checked before it is used.
    pub fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        let bytes = serde_json::to_vec(body).map_err(|e| e.to_string())?;
        let mut begun_again = false;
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
                // The first request on a channel can find it replaced when other callers' hellos filled
                // srv's table between this one and the request: begin once more, then give up.
                if signed.seq == 1 && !begun_again {
                    begun_again = true;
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
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A tiny HTTP server for one test: answers `body` to every request, records what arrived.
    fn serve_once(body: &'static [u8], chunked: bool) -> (u16, Arc<Mutex<Vec<u8>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            if let Ok((mut conn, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let n = conn.read(&mut buf).unwrap_or(0);
                seen2.lock().unwrap().extend_from_slice(&buf[..n]);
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
        (port, seen)
    }

    #[test]
    fn reads_content_length_and_chunked_bodies() {
        let (port, seen) = serve_once(br#"{"ok":true}"#, false);
        let v = get_json(port, "/health", Duration::from_secs(2)).unwrap();
        assert_eq!(v["ok"], true);
        let request = String::from_utf8_lossy(&seen.lock().unwrap()).to_string();
        assert!(request.starts_with("GET /health HTTP/1.1\r\nHost: 127.0.0.1:"), "{request}");

        let (port, _) = serve_once(br#"{"ok":true}"#, true);
        let v = get_json(port, "/health", Duration::from_secs(2)).unwrap();
        assert_eq!(v["ok"], true);
    }

    #[test]
    fn a_post_sends_its_body_and_json_type() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port2 = listener.local_addr().unwrap().port();
        let seen2 = Arc::new(Mutex::new(Vec::new()));
        let seen3 = seen2.clone();
        let got = Arc::new(AtomicBool::new(false));
        let got2 = got.clone();
        std::thread::spawn(move || {
            if let Ok((mut conn, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let n = conn.read(&mut buf).unwrap_or(0);
                seen3.lock().unwrap().extend_from_slice(&buf[..n]);
                got2.store(true, Ordering::SeqCst);
                let _ = conn.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}");
            }
        });
        let response = http_request(port2, "POST", "/auth/hello", &[("content-type".into(), "application/json".into())], b"{}", Duration::from_secs(2)).unwrap();
        assert_eq!(response.status, 200);
        assert!(got.load(Ordering::SeqCst));
        let request = String::from_utf8_lossy(&seen2.lock().unwrap()).to_string();
        assert!(request.contains("content-length: 2\r\n") && request.ends_with("\r\n\r\n{}"), "{request}");
    }

    #[test]
    fn connect_refuses_a_listener_that_does_not_prove_the_key() {
        let (port, seen) = serve_once(br#"{"channel":"x"}"#, false);
        let err = LoopbackClient::connect_with(port, "the-key", Duration::from_secs(2)).err().unwrap();
        assert!(err.contains("did not prove"), "{err}");
        let sent = String::from_utf8_lossy(&seen.lock().unwrap()).to_lowercase();
        assert!(sent.contains("post /auth/hello"), "{sent}");
        assert!(!sent.contains("the-key"), "the key reached the listener: {sent}");
        assert!(!sent.contains("x-am-proof") && !sent.contains("x-am-channel"), "{sent}");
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
            for _ in 0..4 {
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
        assert_eq!(server.join().unwrap(), vec![true]);
    }

    #[test]
    fn wait_until_stops_at_its_limit() {
        let answered = std::cell::Cell::new(0);
        let out = wait_until(|| { answered.set(answered.get() + 1); if answered.get() == 3 { Some(7) } else { None } }, Duration::from_millis(1), Duration::from_secs(1));
        assert_eq!(out, Some(7));
        assert_eq!(wait_until(|| None::<()>, Duration::from_millis(1), Duration::from_millis(5)), None);
    }
}
