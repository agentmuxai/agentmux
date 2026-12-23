// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A request to the cloud Vault is signed by this machine's key over the account, the route and the body, besides the
//! account's sign-in.

use serde::Serialize;

use super::canon;
use super::wire::key_id;

const LABEL_REQUEST: &str = "av-req-v1";

/// What is asked, as it will be sent.
#[derive(Debug, Clone, Copy)]
pub struct Ask<'a> {
    /// The account the sign-in names.
    pub sub: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    /// The raw query string without `?`, or empty.
    pub query: &'a str,
    pub body: &'a [u8],
}

#[derive(Serialize)]
struct Signed<'a> {
    v: u32,
    key: &'a str,
    sub: &'a str,
    method: &'a str,
    path: &'a str,
    query: &'a str,
    body: String,
    ts: u64,
    nonce: &'a str,
}

/// The headers that sign `ask` at `ts` (unix seconds). `nonce` is fresh for every request.
pub fn headers(seed: &[u8; 32], ask: &Ask<'_>, ts: u64, nonce: &[u8; 16]) -> Option<[(&'static str, String); 4]> {
    let key = key_id(&canon::public_of(seed));
    let nonce = canon::b64u(nonce);
    let signed = Signed {
        v: 1,
        key: &key,
        sub: ask.sub,
        method: ask.method,
        path: ask.path,
        query: ask.query,
        body: canon::sha256_hex(ask.body),
        ts,
        nonce: &nonce,
    };
    let sig = canon::sign(seed, LABEL_REQUEST, &signed)?;
    Some([("x-av-key", key), ("x-av-ts", ts.to_string()), ("x-av-nonce", nonce), ("x-av-sig", sig)])
}
