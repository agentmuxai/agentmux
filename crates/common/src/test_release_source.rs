// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A test-only build can read a local signed release. Compiled only with the `test-release-source` feature, which release builds
//! refuse (scripts/check-test-support-off.mjs), and which does not build unless both values below are given to the compiler: no
//! setting, variable or option of a running program reaches any of it.
//!
//! The feature changes where a release is read from and who it must be signed by, never whether it is checked: the same signature,
//! hash and publisher checks run as in a release build, against the test key and the test publisher.
//!
//! - `AGENTMUX_TEST_RELEASE_ORIGIN` (at build time): the origin the local release is served from, for example `http://127.0.0.1:47391`.
//! - `AGENTMUX_TEST_RELEASE_KEY_FILE` (at build time): a file of the marker below, the 32-byte public key of the test run, and the
//!   thumbprint of the run's own certificate (40 hex digits). The key and the certificate are made for each run and their private
//!   halves are never kept.

/// Where a test-only build reads a release from.
pub const ORIGIN: &str = env!("AGENTMUX_TEST_RELEASE_ORIGIN");

/// The name a test-only build's addresses carry, which no release build contains (the release build's scan looks for it).
pub const SOURCE_PATH: &str = "/agentmux-test-release-source";

/// Who a program of a test-only build's release must be signed by.
pub const PUBLISHER: &str = "AgentMux Test Only";

/// What the key file starts with.
const MARKER: &[u8] = b"AGENTMUX-TEST-RELEASE-KEY:";

const KEY_FILE: &[u8] = include_bytes!(env!("AGENTMUX_TEST_RELEASE_KEY_FILE"));
const THUMBPRINT_LEN: usize = 40;

/// The public key the test release is signed with: the 32 bytes after the marker. A key file that is not that does not compile.
pub const PUBLIC_KEY: [u8; 32] = {
    assert!(KEY_FILE.len() == MARKER.len() + 32 + THUMBPRINT_LEN, "the key file is the marker, 32 bytes and 40 hex digits");
    let mut i = 0;
    while i < MARKER.len() {
        assert!(KEY_FILE[i] == MARKER[i], "the key file starts with the marker");
        i += 1;
    }
    let mut key = [0u8; 32];
    let mut j = 0;
    while j < 32 {
        key[j] = KEY_FILE[MARKER.len() + j];
        j += 1;
    }
    key
};

/// The thumbprint (SHA-1, 40 hex digits) of the certificate the run's programs are signed with: a program signed by another
/// certificate is refused, whatever name it carries.
pub const CERT_THUMBPRINT: &str = {
    let (_, rest) = KEY_FILE.split_at(MARKER.len() + 32);
    let mut i = 0;
    while i < THUMBPRINT_LEN {
        assert!(rest[i].is_ascii_hexdigit(), "the thumbprint is hex digits");
        i += 1;
    }
    match std::str::from_utf8(rest) {
        Ok(s) => s,
        Err(_) => panic!("the thumbprint is text"),
    }
};
