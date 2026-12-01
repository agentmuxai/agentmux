// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The statement a computer signs when an agent it hosted has been registered on another (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER
//! section 6.5): this name's key is now that key, on that install. A computer that pinned the name under the source install
//! moves its pin to the new key, without a click, only on a statement that verifies under **that install's key** and names
//! exactly the key it holds now and the key it is shown.
//!
//! The statement is made only after the destination answered `registered`; until then nothing is told to anyone.

use serde::{Deserialize, Serialize};

use super::signed::{clean, sign, verify, SignedError, FIELD_SEP};

const DOMAIN: &str = "amx-agent-handover-v1";
/// How long a statement is good for, from the time it is made.
pub const LIFETIME_SECS: i64 = 7 * 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverCertificate {
    /// The agent's name as peers pin it (lower case).
    pub name: String,
    pub uid: String,
    /// The fingerprint of the key the name had at the source: the key a peer holds now must be this one.
    pub old_fp: String,
    /// The key the name has at the destination, standard base64.
    pub new_key: String,
    pub source_install: String,
    pub dest_install: String,
    pub move_id: String,
    pub issued_at: i64,
    pub expires_at: i64,
    pub sig: String,
}

impl HandoverCertificate {
    fn material(&self) -> String {
        let s = FIELD_SEP;
        format!(
            "{}{s}{}{s}{}{s}{}{s}{}{s}{}{s}{}{s}{}{s}{}",
            self.name, self.uid, self.old_fp, self.new_key, self.source_install, self.dest_install, self.move_id, self.issued_at, self.expires_at
        )
    }

    /// Signed by the source install's key, valid for [`LIFETIME_SECS`] from `now`.
    #[allow(clippy::too_many_arguments)]
    pub fn sign(seed: &[u8; 32], name: &str, uid: &str, old_fp: &str, new_key: &str, (source_install, dest_install): (&str, &str), move_id: &str, now: i64) -> Result<Self, SignedError> {
        let name = name.to_lowercase();
        if ![name.as_str(), uid, old_fp, new_key, source_install, dest_install, move_id].iter().all(|f| clean(f)) {
            return Err(SignedError::Malformed("a field is empty or holds a separator"));
        }
        let mut cert = Self {
            name,
            uid: uid.to_string(),
            old_fp: old_fp.to_string(),
            new_key: new_key.to_string(),
            source_install: source_install.to_string(),
            dest_install: dest_install.to_string(),
            move_id: move_id.to_string(),
            issued_at: now,
            expires_at: now + LIFETIME_SECS,
            sig: String::new(),
        };
        cert.sig = sign(seed, DOMAIN, &cert.material());
        Ok(cert)
    }

    /// Whether `source_public` (the key of the install the pin is bound to) signed this, and it is in its time.
    pub fn verify(&self, source_public: &[u8; 32], now: i64) -> Result<(), SignedError> {
        verify(source_public, DOMAIN, &self.material(), &self.sig)?;
        if now >= self.expires_at || self.issued_at > now + 60 || self.expires_at - self.issued_at > LIFETIME_SECS {
            return Err(SignedError::Stale);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "handover_tests.rs"]
mod tests;
