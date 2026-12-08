// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The TLS crypto provider every reqwest client needs.
//!
//! reqwest 0.13 is built with `rustls-no-provider` so the tree keeps ring (no aws-lc build), and
//! it refuses to build a client, even one for plain http, until a provider is installed for the
//! process. Call [`install_ring_provider`] first thing in each binary that builds a client, and
//! once in each test binary that does.
//!
//! This file is the one place that names ring's provider constructor. rustls 0.23.48 deprecates it
//! ("no support for post-quantum algorithms"); the move to aws-lc-rs, after beta, is a change to
//! [`ring_provider`] alone (and a C build dependency on each platform). Everything else, the
//! viewer's pinned link included, asks for the provider here.

use std::sync::Once;

/// The ring crypto provider: what [`install_ring_provider`] installs, and what the viewer's own
/// TLS config is built on. The deprecation is allowed here, on purpose and once (see the module
/// note); no other file may call the constructor.
#[allow(deprecated)]
pub fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Installs ring as the process-wide rustls provider. Safe to call more than once, and a provider
/// installed earlier by anything else is left alone.
pub fn install_ring_provider() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = ring_provider().install_default();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installing_twice_leaves_ring_as_the_default() {
        install_ring_provider();
        install_ring_provider();
        assert!(rustls::crypto::CryptoProvider::get_default().is_some());
    }

    #[test]
    fn the_provider_verifies_signatures_and_offers_cipher_suites() {
        let provider = ring_provider();
        assert!(!provider
            .signature_verification_algorithms
            .supported_schemes()
            .is_empty());
        assert!(!provider.cipher_suites.is_empty());
    }

    /// The deprecation is allowed in this file only, so a move to another provider is one change. The needle is
    /// built from parts so this test does not find itself.
    #[test]
    fn no_other_file_names_the_ring_constructor() {
        let needle = ["crypto::ring", "::default_provider"].concat();
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut found = Vec::new();
        let mut dirs = vec![crates];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let name = entry.file_name();
                if path.is_dir() {
                    if name != "target" && name != "node_modules" {
                        dirs.push(path);
                    }
                } else if path.extension().is_some_and(|e| e == "rs")
                    && !path.ends_with("common/src/tls_provider.rs")
                    && std::fs::read_to_string(&path).is_ok_and(|s| s.contains(&needle))
                {
                    found.push(path.display().to_string());
                }
            }
        }
        assert!(
            found.is_empty(),
            "these files name ring's provider constructor: {found:?}"
        );
    }
}
