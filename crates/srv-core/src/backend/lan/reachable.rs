// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The one door to a socket other computers can reach.

/// Called right before such a socket is opened, with what it is for. Does nothing in the app. In a test program it stops the test
/// that got here without the switch (`test_support::real_network`): Windows would ask the person at the screen about it.
#[inline]
pub fn opening(what: &str) {
    #[cfg(any(test, feature = "test-support"))]
    assert!(
        crate::test_support::real_network(),
        "a test opened a socket other computers can reach ({what}). Use 127.0.0.1, or return early without `test_support::real_network()`"
    );
    #[cfg(not(any(test, feature = "test-support")))]
    let _ = what;
}

/// [`opening`], for a socket at `ip`: one at an address of this computer only is nobody else's to reach.
#[inline]
pub fn opening_at(ip: std::net::IpAddr, what: &str) {
    if !ip.is_loopback() {
        opening(what);
    }
}
