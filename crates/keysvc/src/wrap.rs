// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What wraps a key for one user. The service gives it a user (the account's SID text) so a wrapped key of one user
//! never opens for another.

use agentmux_common::keysvc::blob::Layers;

/// Wraps and unwraps bytes for a user. An error says what failed, never what was being wrapped.
pub trait Wrap {
    /// The layers this wrapper puts on, which the key file records.
    fn layers(&self) -> Layers;
    fn wrap(&self, user: &str, plain: &[u8]) -> Result<Vec<u8>, String>;
    fn unwrap(&self, user: &str, wrapped: &[u8]) -> Result<Vec<u8>, String>;
}

/// A wrapper for tests: reversible and bound to the user, with no protection at all.
#[cfg(test)]
pub struct Reversible;

#[cfg(test)]
impl Wrap for Reversible {
    fn layers(&self) -> Layers {
        Layers::SYSTEM_DPAPI
    }

    fn wrap(&self, user: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = user.as_bytes().to_vec();
        out.push(0);
        out.extend(plain.iter().rev());
        Ok(out)
    }

    fn unwrap(&self, user: &str, wrapped: &[u8]) -> Result<Vec<u8>, String> {
        let head = user.as_bytes();
        match wrapped
            .strip_prefix(head)
            .and_then(|r| r.strip_prefix(&[0]))
        {
            Some(rest) => Ok(rest.iter().rev().copied().collect()),
            None => Err("not wrapped for this user".into()),
        }
    }
}
