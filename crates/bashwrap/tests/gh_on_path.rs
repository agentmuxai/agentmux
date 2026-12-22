// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A container agent's `gh` is a program on PATH, not only a shell function (wish#55). The image links
//! `/usr/local/bin/gh` to `agentmux-bashwrap`; a command that starts `gh` without a shell that has the function
//! (`timeout 5 gh ...`, `env gh ...`, `xargs gh`, a `#!/bin/sh` script) must still get the per-call token and the
//! same answers as the function, not the real `gh` signed out.
//!
//! The test builds that PATH in a temp folder: `gh` linked to the real built binary, a stand-in `agentmux-bashwrap`
//! for the helper steps the function calls (it hands out a token), and a stand-in real `gh` that says what it got.
//! Then it runs the callers the wish names. Unix only: that is where the image is and where `timeout` and `env` are.

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

#[cfg(unix)]
mod on_unix {
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn write_script(path: &Path, body: &str) {
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn have(program: &str) -> bool {
        std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
    }

    /// A PATH where `gh` is the wrapper, then a real-looking `gh`, then the system's.
    struct Image {
        root: PathBuf,
        path: std::ffi::OsString,
    }

    impl Image {
        fn new(name: &str) -> Image {
            let root = std::env::temp_dir().join(format!("amx-gh-on-path-{name}-{}", std::process::id()));
            let (bin, real) = (root.join("bin"), root.join("real"));
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::create_dir_all(&real).unwrap();
            // The same file the image links as /usr/local/bin/gh.
            symlink(env!("CARGO_BIN_EXE_agentmux-bashwrap"), bin.join("gh")).unwrap();
            // The helper steps the function calls by name: the text guard passes the arguments on, the token step
            // prints a token.
            write_script(
                &bin.join("agentmux-bashwrap"),
                "case \"$1\" in github-text-guard) shift; shift; for a in \"$@\"; do printf '%s\\0' \"$a\"; done; printf 'ok\\0';; github-token) printf '%s' 'ghs_X';; esac",
            );
            // The real gh, signed out as in the container: it only reports what it was started with.
            write_script(&real.join("gh"), "echo \"real-gh GH_TOKEN=[$GH_TOKEN] args=$*\"");
            let system = std::env::var_os("PATH").unwrap_or_default();
            let path = std::env::join_paths(std::iter::once(bin).chain(std::iter::once(real)).chain(std::env::split_paths(&system))).unwrap();
            Image { root, path }
        }

        /// `sh -c <script>` the way an agent's tool call would start a command, in the image's environment.
        fn run(&self, script: &str) -> (bool, String) {
            let out = Command::new("sh")
                .arg("-c")
                .arg(script)
                .env("PATH", &self.path)
                .env("AGENTMUX_GITHUB_BROKER", "1")
                .env_remove("AGENTMUX_REAL_GH")
                .env_remove("AGENTMUX_GH_SHIM_DONE")
                .env_remove("AGENTMUX_IN_CONTAINER")
                .env_remove("GH_TOKEN")
                .env_remove("GITHUB_TOKEN")
                .output()
                .unwrap();
            (out.status.success(), String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
    }

    impl Drop for Image {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    const SIGNED_IN: &str = "real-gh GH_TOKEN=[ghs_X] args=pr list";

    #[test]
    fn gh_behind_timeout_env_xargs_and_a_script_gets_its_token() {
        if !have("timeout") || !have("bash") {
            return;
        }
        let image = Image::new("callers");
        for script in [
            "timeout 5 gh pr list",
            "env gh pr list",
            "printf 'pr list' | xargs gh",
            "env -i PATH=\"$PATH\" AGENTMUX_GITHUB_BROKER=1 gh pr list",
        ] {
            assert_eq!(image.run(script), (true, SIGNED_IN.to_string()), "{script}");
        }
        // A script file with a #!/bin/sh line, as a Makefile or a Python subprocess would run it.
        let script = image.root.join("list-prs.sh");
        write_script(&script, "gh pr list");
        assert_eq!(image.run(script.to_str().unwrap()), (true, SIGNED_IN.to_string()));
    }

    #[test]
    fn gh_auth_status_behind_timeout_and_env_says_how_gh_is_signed_in() {
        if !have("timeout") || !have("bash") {
            return;
        }
        let image = Image::new("auth");
        for script in ["timeout 5 gh auth status", "env gh auth status"] {
            let (ok, out) = image.run(script);
            assert!(ok, "{script}: {out}");
            assert!(out.contains("AgentMux signs gh in per repository"), "{script}: {out}");
            assert!(!out.contains("real-gh"), "the real gh must not be asked: {out}");
        }
    }

    #[test]
    fn without_the_broker_it_is_the_real_gh_as_it_is() {
        if !have("timeout") || !have("bash") {
            return;
        }
        let image = Image::new("plain");
        let out = Command::new("sh")
            .arg("-c")
            .arg("timeout 5 gh pr list")
            .env("PATH", &image.path)
            .env_remove("AGENTMUX_GITHUB_BROKER")
            .env("GH_TOKEN", "mine")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "real-gh GH_TOKEN=[mine] args=pr list");
    }
}
