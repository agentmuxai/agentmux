// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The keychain called from inside an async runtime, as srv's start calls it.

#[cfg(target_os = "linux")]
use super::*;

/// The first write of a new install happens on a thread of srv's runtime. The Linux Secret Service client blocks on a
/// runtime of its own, which panics there unless the call is moved to a thread of its own.
///
/// This is about the real client, so it runs in a program of its own that asks for the real keychain and is given no way to
/// one: a session bus that is not there.
#[cfg(target_os = "linux")]
#[test]
fn a_write_or_delete_from_inside_a_runtime_returns_instead_of_panicking() {
    const INSIDE: &str = "AGENTMUX_TEST_KEYCHAIN_IN_A_RUNTIME";
    if std::env::var_os(INSIDE).is_none() {
        let nowhere = tempfile::tempdir().unwrap();
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "identity::secret_store::runtime_tests::a_write_or_delete_from_inside_a_runtime_returns_instead_of_panicking"])
            .env(INSIDE, "1")
            .env("AGENTMUX_SECRET_STORE", "keychain")
            .env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}", nowhere.path().join("no-bus").display()))
            .env("XDG_RUNTIME_DIR", nowhere.path())
            .output()
            .unwrap();
        let said = format!("{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert!(ran.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let id = format!("test-runtime-{}", uuid::Uuid::new_v4().simple());
    runtime.block_on(async {
        assert!(put(&id, "value").is_err(), "no keychain answers");
        assert!(delete(&id).is_err(), "no keychain answers");
    });
}
