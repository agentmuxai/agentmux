// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Is a test binary running the code of the checkout that runs it?
//!
//! Cargo names a workspace's own crates the same in every clone of the
//! repository. Two clones that share one target directory (`CARGO_TARGET_DIR`)
//! therefore write the same artifacts, and cargo, which checks the source files
//! the existing artifact was built from, can call another clone's build fresh:
//! `cargo test` in one clone then runs the other clone's code and reports its
//! results as this clone's. Seen on 2026-10-17, with four clones sharing a
//! target dir: passes and failures that belonged to other branches, and a
//! "cannot find type" for code that was plainly there.
//!
//! Every test binary of the workspace (each crate's unit tests and each file
//! under `tests/`) invokes [`checkout_guard!`]. It runs [`guard`] when the
//! binary starts, before the test harness, so a test-name filter can't skip
//! it. The crate folder compiled into the binary (`CARGO_MANIFEST_DIR` at build
//! time) must be the one cargo runs it for (`CARGO_MANIFEST_DIR` at run time);
//! and each workspace library it links must have been compiled in the same
//! workspace, since cargo can rebuild the test binary yet link another
//! checkout's library it thinks fresh. Each library exports the folder it was
//! compiled in (`COMPILED_IN` here, `CHECKOUT_DIR` in the others) for that.

/// The folder this library was compiled in, for [`checkout_guard!`].
pub const COMPILED_IN: &str = env!("CARGO_MANIFEST_DIR");

use std::path::Path;

/// What to do, said in both refusals. Removing the other checkout (or its worktree) is not enough while the
/// target directory still holds its builds: cargo sees those artifacts as fresh, so a plain build changes nothing.
const RECOVERY: &str = "Give each checkout its own target directory (unset CARGO_TARGET_DIR, or point it at a folder \
     of this checkout's own), then build again. If the shared directory is the one to keep, a plain build will not \
     replace the other checkout's libraries, which cargo takes as fresh: run `cargo clean -p <crate>` for each \
     workspace crate (or delete that target directory), then build again.";

/// `Err` with what to do when the test binary was compiled from another
/// checkout than the one running it. `compiled` is the invoking crate's
/// `env!("CARGO_MANIFEST_DIR")`. `Ok` when the binary isn't run by cargo (no
/// `CARGO_MANIFEST_DIR` at run time), so it can't tell.
pub fn check(compiled: &str) -> Result<(), String> {
    match std::env::var("CARGO_MANIFEST_DIR") {
        Ok(running) if !running.is_empty() => compare(Path::new(compiled), Path::new(&running)),
        _ => Ok(()),
    }
}

/// `Err` when a workspace library `linked` into the test binary was compiled
/// in another workspace than the binary itself (`compiled`): their workspace
/// roots, two folders up, must be the same folder.
pub fn check_linked(compiled: &str, linked: &[&str]) -> Result<(), String> {
    let root = |dir: &str| Path::new(dir).parent().and_then(Path::parent).map(Path::to_path_buf);
    let Some(mine) = root(compiled) else { return Ok(()) };
    for lib in linked {
        let Some(theirs) = root(lib) else { continue };
        if !same_folder(&mine, &theirs) {
            return Err(format!(
                "this test binary was built from {compiled} but links a workspace library compiled from {lib}: \
                 checkouts sharing a cargo target directory reuse each other's libraries, so the tests would run \
                 the other checkout's code. {RECOVERY}"
            ));
        }
    }
    Ok(())
}

/// What [`checkout_guard!`] runs at a test binary's start. It says that this is
/// a test program, which gets no home but one it names (`home.rs`). On a mismatch, the
/// reason on stderr and exit code 101, as a failed test run would. Only under
/// cargo: a binary run by hand elsewhere may name folders that aren't there.
#[doc(hidden)]
pub fn guard(compiled: &str, linked: &[&str]) {
    crate::home::this_is_a_test_program();
    // This crate's own tests compare paths with the home and write nothing into it.
    #[cfg(test)]
    crate::home::name_a_temp_one_for_tests();
    if std::env::var_os("CARGO_MANIFEST_DIR").is_none() {
        return;
    }
    if let Err(e) = check(compiled).and_then(|()| check_linked(compiled, linked)) {
        eprintln!("error: {e}");
        std::process::exit(101);
    }
}

/// Runs [`guard`] for the invoking crate when its test binary starts, from the
/// platform's initializer section (as the `ctor` crate does). Invoke it once
/// per test binary: at a crate's root, behind `#[cfg(test)]` where the crate
/// has `agentmux-common` only as a dev-dependency, and at the top of each
/// file under `tests/`. Pass the `CHECKOUT_DIR` of each other workspace
/// library the binary links (`agentmux_common`'s is always checked).
#[macro_export]
macro_rules! checkout_guard {
    ($($lib:expr),* $(,)?) => {
        const _: () = {
            extern "C" fn agentmux_checkout_guard() {
                $crate::checkout::guard(env!("CARGO_MANIFEST_DIR"), &[$crate::checkout::COMPILED_IN, $($lib),*]);
            }
            #[used]
            #[cfg_attr(any(target_os = "linux", target_os = "android", target_os = "freebsd"), link_section = ".init_array")]
            #[cfg_attr(target_os = "windows", link_section = ".CRT$XCU")]
            #[cfg_attr(target_vendor = "apple", link_section = "__DATA,__mod_init_func")]
            static AGENTMUX_CHECKOUT_GUARD: extern "C" fn() = agentmux_checkout_guard;
        };
    };
}

fn compare(compiled: &Path, running: &Path) -> Result<(), String> {
    if same_folder(compiled, running) {
        return Ok(());
    }
    Err(format!(
        "this test binary was compiled from {} but cargo is running it for {}: the two checkouts share a \
         cargo target directory, so their builds overwrite each other and tests can run the other checkout's \
         code. {RECOVERY}",
        compiled.display(),
        running.display()
    ))
}

/// The same folder: the same path once links and `..` are resolved, or, when
/// the paths differ (a `subst` drive, a junction), the same `Cargo.toml` file
/// on disk, by file identity, never by look-alike metadata.
fn same_folder(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (a.canonicalize(), b.canonicalize()) {
        if ca == cb {
            return true;
        }
    }
    same_file::is_same_file(a.join("Cargo.toml"), b.join("Cargo.toml")).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guard only works while cargo tells a test where it runs: under
    /// cargo (`CARGO` set), `CARGO_MANIFEST_DIR` must be there too, or every
    /// guard would pass without checking anything.
    #[test]
    fn cargo_says_which_checkout_runs_the_test() {
        if std::env::var_os("CARGO").is_some() {
            assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some(), "cargo ran this test without CARGO_MANIFEST_DIR");
        }
    }

    /// A test program without the guard may run another checkout's code, and gets the person's own home (`home.rs`).
    #[test]
    fn every_test_program_has_the_guard() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut without = Vec::new();
        let mut seen = 0;
        for krate in std::fs::read_dir(crates).unwrap().map(|e| e.unwrap().path()) {
            let Ok(manifest) = std::fs::read_to_string(krate.join("Cargo.toml")) else { continue };
            if !manifest.contains("\nagentmux-common = ") && krate != Path::new(env!("CARGO_MANIFEST_DIR")) {
                continue;
            }
            let mut programs: Vec<_> = ["src/lib.rs", "src/main.rs"].iter().map(|p| krate.join(p)).collect();
            programs.extend(manifest.lines().filter_map(|l| l.strip_prefix("path = \"")?.strip_suffix(".rs\"")).map(|p| krate.join(format!("{p}.rs"))));
            programs.extend(std::fs::read_dir(krate.join("tests")).into_iter().flatten().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "rs")));
            // The library of the cef crate has it in another file: its `lib.rs` is at its size cap.
            programs.retain(|p| p.is_file() && !p.ends_with("cef/src/lib.rs"));
            programs.sort();
            programs.dedup();
            seen += programs.len();
            without.extend(programs.into_iter().filter(|p| !std::fs::read_to_string(p).unwrap().contains("checkout_guard!(")));
        }
        assert!(seen > 20, "the crates are where they were: {seen} programs seen");
        assert!(without.is_empty(), "add `agentmux_common::checkout_guard!()`: {without:?}");
    }

    fn checkout(root: &Path) {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\n").unwrap();
    }

    #[test]
    fn another_checkouts_binary_is_refused_and_says_what_to_do() {
        let base = std::env::temp_dir().join(format!("agentmux-checkout-test-{}", std::process::id()));
        let (a, b) = (base.join("clone-a"), base.join("clone-b"));
        checkout(&a);
        checkout(&b);
        let err = compare(&a, &b).unwrap_err();
        assert!(err.contains("share a cargo target directory"), "{err}");
        assert!(err.contains("CARGO_TARGET_DIR"), "{err}");
        // Removing the other checkout is not the cure: the message names the one that is.
        assert!(err.contains("cargo clean -p"), "{err}");
        // Two copies with the same contents and timestamps are still two.
        let stamp = std::fs::metadata(a.join("Cargo.toml")).unwrap().modified().unwrap();
        std::fs::File::options().write(true).open(b.join("Cargo.toml")).unwrap().set_modified(stamp).unwrap();
        assert!(compare(&a, &b).is_err(), "look-alike copies aren't the same checkout");
        // The same folder by another spelling is the same checkout.
        assert!(compare(&a, &a.join("..").join("clone-a")).is_ok());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A test binary rebuilt in one checkout that links a library cargo
    /// thought fresh from another (#5097).
    #[test]
    fn a_library_from_another_checkout_is_refused() {
        let base = std::env::temp_dir().join(format!("agentmux-linked-test-{}", std::process::id()));
        for clone in ["clone-a", "clone-b"] {
            checkout(&base.join(clone));
            std::fs::create_dir_all(base.join(clone).join("crates").join("lib")).unwrap();
            std::fs::create_dir_all(base.join(clone).join("crates").join("app")).unwrap();
        }
        let dir = |clone: &str, krate: &str| base.join(clone).join("crates").join(krate).to_string_lossy().into_owned();
        assert!(check_linked(&dir("clone-a", "app"), &[&dir("clone-a", "lib")]).is_ok());
        let err = check_linked(&dir("clone-a", "app"), &[&dir("clone-a", "lib"), &dir("clone-b", "lib")]).unwrap_err();
        assert!(err.contains("links a workspace library compiled from") && err.contains("clone-b"), "{err}");
        assert!(err.contains("cargo clean -p") && err.contains("CARGO_TARGET_DIR"), "{err}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
