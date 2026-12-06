// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! FNV-1a-64, stable across runs, for per-data-dir names (the launcher's IPC
//! pipe and the `agentmux jekt` local endpoint). The launcher's `hash` module
//! re-exports [`fnv1a_64`], so there is one definition.
//!
//! Hand-rolled on purpose (`agentmux-launcher/src/hash.rs` has the history):
//! `std::hash::DefaultHasher` is not documented as stable across Rust
//! versions, and the names must not change between builds.

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// 64-bit FNV-1a hash of bytes. Stable across runs and Rust versions.
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = FNV_OFFSET_BASIS;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a_known_vector() {
        assert_eq!(fnv1a_64(b""), FNV_OFFSET_BASIS);
        // http://www.isthe.com/chongo/tech/comp/fnv/test_vectors.html
        assert_eq!(fnv1a_64(b"foobar"), 0x85944171f73967e8);
    }
}
