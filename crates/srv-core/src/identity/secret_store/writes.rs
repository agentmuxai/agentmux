// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The keychain's writes, and where a keychain call runs.
//!
//! On Linux the Secret Service client blocks on a runtime of its own, which panics on a thread that is already inside an
//! async runtime, as srv's start is. A call that is not already on its own thread goes through [`off_runtime`]. (Reads
//! through [`super::get_optional`] are on their own thread already.)

use super::{
    delete_untrusted, entry, keychain_error, replace_untrusted, run_outcome_message, untrusted_item, RunOutcome,
};

/// Run `call` and wait for it: on Linux on a thread of its own, elsewhere where the caller is. There is no deadline (see
/// the module doc of the secret store on writes). A panic in the call is the caller's error, not the end of the caller.
pub(super) fn off_runtime<T: Send>(op: &str, call: impl FnOnce() -> Result<T, String> + Send) -> Result<T, String> {
    if !cfg!(target_os = "linux") {
        return call();
    }
    std::thread::scope(|scope| {
        match std::thread::Builder::new().name("keychain-call".into()).spawn_scoped(scope, call) {
            Ok(worker) => worker.join().unwrap_or_else(|_| Err(run_outcome_message(op, RunOutcome::WorkerPanicked))),
            Err(e) => Err(format!("keychain {op} failed: could not start a thread: {e}")),
        }
    })
}

/// Store (or overwrite) `account_id`'s secret in the keychain.
pub(super) fn put(account_id: &str, secret: &str) -> Result<(), String> {
    off_runtime("write", || {
        let e = entry(account_id)?;
        // An entry saved by a build macOS doesn't trust for it can't be written
        // over without consent: replace it, so the new one trusts this build.
        replace_untrusted(
            || e.set_password(secret),
            || delete_untrusted(account_id),
            untrusted_item,
            |err| matches!(err, keyring_core::Error::NoEntry),
        )
        .map_err(|err| keychain_error("write", &err))
    })
}

/// Delete `account_id`'s secret from the keychain. A missing entry is success.
pub(super) fn delete(account_id: &str) -> Result<(), String> {
    off_runtime("delete", || match entry(account_id)?.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring_core::Error::NoEntry) => Ok(()),
        // It can't be read, which keyring-core's delete needs; it can be deleted.
        Err(e) if untrusted_item(&e) => delete_untrusted(account_id).map_err(|e| keychain_error("delete", &e)),
        Err(e) => Err(keychain_error("delete", &e)),
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// What the Secret Service client does under the hood: block on a runtime of its own.
    fn blocks_on_its_own_runtime() -> Result<u8, String> {
        let own = tokio::runtime::Builder::new_current_thread().build().map_err(|e| e.to_string())?;
        Ok(own.block_on(async { 7 }))
    }

    #[test]
    fn a_call_that_blocks_on_a_runtime_of_its_own_works_from_inside_one() {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            assert_eq!(off_runtime("write", blocks_on_its_own_runtime), Ok(7));
        });
    }

    #[test]
    fn a_panic_in_the_call_is_an_error_not_a_panic() {
        let answer = off_runtime("write", || -> Result<(), String> { panic!("simulated") });
        assert!(answer.unwrap_err().contains("panicked"));
    }
}
