// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An envelope is good once (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 5.1): its nonce is kept, with the install that sent it, for as long as
//! the envelope could still pass the clock check, and a second request under it is refused. Only requests of an install that is not unpaired
//! are kept (the gate runs first), so a stranger with a new key every time cannot fill it.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use crate::backend::lan::envelope::MAX_SKEW_SECS;

/// An envelope may be up to `MAX_SKEW_SECS` ahead of this clock and is good until that long after its time: kept for both, and a little more.
const KEEP_SECS: i64 = 2 * MAX_SKEW_SECS + 60;
const PER_INSTALL: usize = 4096;
const MAX_INSTALLS: usize = 256;
const PRUNE_EVERY_SECS: i64 = 30;

#[derive(Default)]
struct Seen {
    pruned_at: i64,
    by_install: HashMap<String, HashMap<String, i64>>,
}

static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(Default::default);

/// Take the nonce of a request of `install_id` for its one use. `Err` is the sentence for the sender: the request was made before, or this
/// install has made more than can be kept track of.
pub(crate) fn first_use(install_id: &str, nonce: &str, now: i64) -> Result<(), &'static str> {
    take(&mut SEEN.lock().unwrap_or_else(|e| e.into_inner()), install_id, nonce, now)
}

/// The same on a set of its own, so a test is not ordered by the other requests of the process (the clock of the last prune is shared).
fn take(seen: &mut Seen, install_id: &str, nonce: &str, now: i64) -> Result<(), &'static str> {
    if now - seen.pruned_at >= PRUNE_EVERY_SECS {
        seen.pruned_at = now;
        seen.by_install.retain(|_, nonces| {
            nonces.retain(|_, at| now - *at < KEEP_SECS);
            !nonces.is_empty()
        });
    }
    if !seen.by_install.contains_key(install_id) && seen.by_install.len() >= MAX_INSTALLS {
        return Err("this machine is keeping track of too many other machines' requests to take another: try again in a few minutes");
    }
    let nonces = seen.by_install.entry(install_id.to_string()).or_default();
    if nonces.contains_key(nonce) {
        return Err("this request was already made: a request is good once");
    }
    if nonces.len() >= PER_INSTALL {
        return Err("too many requests from this machine in the last ten minutes: slow down");
    }
    nonces.insert(nonce.to_string(), now);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nonce_is_good_once_per_install_and_for_a_little_over_ten_minutes() {
        let fresh = || uuid::Uuid::new_v4().simple().to_string();
        let (first, second) = (fresh(), fresh());
        let mut seen = Seen::default();
        assert!(take(&mut seen, "replay-a", &first, 1000).is_ok());
        assert!(take(&mut seen, "replay-a", &first, 1001).unwrap_err().contains("already made"));
        assert!(take(&mut seen, "replay-a", &second, 1001).is_ok());
        assert!(take(&mut seen, "replay-b", &first, 1001).is_ok(), "the same nonce from another install is another request");
        // Still refused while the envelope could pass the clock check, then forgotten (it cannot pass any more).
        assert!(take(&mut seen, "replay-a", &first, 1000 + 2 * MAX_SKEW_SECS).is_err());
        assert!(take(&mut seen, "replay-a", &first, 1000 + KEEP_SECS + PRUNE_EVERY_SECS + 1).is_ok());
    }
}
