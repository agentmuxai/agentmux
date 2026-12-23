// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The keychain called from inside an async runtime, as srv's start calls it.

#[cfg(target_os = "linux")]
use super::*;

/// The first write of a new install happens on a thread of srv's runtime. The Linux Secret Service client blocks on a
/// runtime of its own, which panics there unless the call is moved to a thread of its own.
///
/// Where a Secret Service answers, or the file store was chosen by another test, there is nothing safe to try: a test
/// never writes a person's keyring.
#[cfg(target_os = "linux")]
#[test]
fn a_write_or_delete_from_inside_a_runtime_returns_instead_of_panicking() {
    if FILE_STORE.get().is_some() || crate::identity::linux_keyring::secret_service_locked().is_some() {
        return;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let id = format!("test-runtime-{}", uuid::Uuid::new_v4().simple());
    runtime.block_on(async {
        // With no Secret Service both answer an error; either way they answer.
        let _ = put(&id, "value");
        let _ = delete(&id);
    });
}
