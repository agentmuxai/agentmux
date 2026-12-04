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
//! - `AGENTMUX_TEST_RELEASE_KEY_FILE` (at build time): a file of the marker below and the 32-byte public key of the test run. The key
//!   is made for each run and its private half is never kept.

/// Where a test-only build reads a release from.
pub const ORIGIN: &str = env!("AGENTMUX_TEST_RELEASE_ORIGIN");

/// The name a test-only build's addresses carry, which no release build contains (the release build's scan looks for it).
pub const SOURCE_PATH: &str = "/agentmux-test-release-source";

/// Who a program of a test-only build's release must be signed by.
pub const PUBLISHER: &str = "AgentMux Test Only";

/// What the key file starts with.
const MARKER: &[u8] = b"AGENTMUX-TEST-RELEASE-KEY:";

const KEY_FILE: &[u8] = include_bytes!(env!("AGENTMUX_TEST_RELEASE_KEY_FILE"));

/// The public key the test release is signed with: the 32 bytes after the marker. A key file that is not that does not compile.
pub const PUBLIC_KEY: [u8; 32] = {
    assert!(KEY_FILE.len() == MARKER.len() + 32, "the key file is the marker and 32 bytes");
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
