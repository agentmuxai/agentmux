// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn hermes(arch: Arch) -> SharedCli {
    SharedCli::for_provider("hermes", "hermes", arch).expect("hermes has a Python route")
}

#[test]
fn the_daemons_architecture_words_are_read() {
    assert_eq!(Arch::from_docker("x86_64"), Some(Arch::X86_64));
    assert_eq!(Arch::from_docker("amd64"), Some(Arch::X86_64));
    assert_eq!(Arch::from_docker(" aarch64\n"), Some(Arch::Aarch64));
    assert_eq!(Arch::from_docker("arm64"), Some(Arch::Aarch64));
    assert_eq!(Arch::from_docker("riscv64"), None);
    assert_eq!(Arch::X86_64.word(), "x86_64");
    assert_eq!(Arch::Aarch64.word(), "aarch64");
}

#[test]
fn a_volume_is_named_by_provider_pin_and_architecture() {
    let x = hermes(Arch::X86_64);
    let a = hermes(Arch::Aarch64);
    // The marker ends in the lock's digest, and so does the volume: a new lock is another volume.
    let digest = x.marker().rsplit('-').next().unwrap().to_string();
    assert_eq!(x.volume_name(), format!("agentmux-shared-cli-hermes-{}-x86_64-{digest}", x.version));
    assert_ne!(x.volume_name(), a.volume_name(), "another architecture is another volume");
    assert!(!x.volume_name().starts_with("agentmux-cli-"), "never a per-agent volume's name");
    assert!(x.volume_name().chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)));
}

#[test]
fn the_marker_names_the_pin_so_a_new_pin_is_not_complete() {
    let h = hermes(Arch::X86_64);
    let digest = crate::backend::cli_uv::lock_digest(crate::backend::cli_uv::uv_spec("hermes").unwrap());
    assert_eq!(h.marker(), format!(".installed-hermes-{}-{digest}", h.version));
    let grok = SharedCli::for_provider("grok", "grok", Arch::X86_64).unwrap();
    assert!(grok.marker().starts_with(".installed-"));
    assert!(grok.marker().contains(&grok.version));
}

#[test]
fn only_a_provider_run_by_its_own_command_has_a_shared_copy() {
    assert!(SharedCli::for_provider("hermes", "hermes", Arch::Aarch64).is_some(), "the Python route");
    assert!(SharedCli::for_provider("claude", "claude", Arch::X86_64).is_some(), "the npm route");
    assert!(SharedCli::for_provider("grok", "grok", Arch::X86_64).is_some(), "the pinned release route");
    assert!(SharedCli::for_provider("hermes", "my-hermes", Arch::X86_64).is_none(), "a custom command");
    assert!(SharedCli::for_provider("nonesuch", "nonesuch", Arch::X86_64).is_none());
}

#[test]
fn the_python_route_gets_a_host_checked_linux_uv_for_the_machines_architecture() {
    for arch in [Arch::X86_64, Arch::Aarch64] {
        let h = hermes(arch);
        let (spec, asset) = h.host_download().expect("a Python install needs uv");
        assert_eq!(spec.provider_id, "uv");
        assert_eq!((asset.os, asset.arch), ("linux", arch.word()));
        assert_eq!(asset.sha256.len(), 64, "the registry carries its SHA-256");
    }
    assert!(SharedCli::for_provider("claude", "claude", Arch::X86_64).unwrap().host_download().is_none());
}

#[test]
fn the_helper_is_given_uv_and_the_hash_lock_and_nothing_else() {
    let h = hermes(Arch::X86_64);
    let files = h.files(Some(b"UV-BYTES"));
    let names: Vec<_> = files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["uv", "requirements.lock.txt"]);
    assert_eq!(files[0].bytes, b"UV-BYTES");
    assert_eq!(files[0].mode, 0o755);
    assert!(String::from_utf8(files[1].bytes.clone()).unwrap().contains("--hash=sha256:"), "the lock carries hashes");
    assert!(h.files(None).is_empty(), "no uv, no files: the install does not start without it");
    assert!(SharedCli::for_provider("claude", "claude", Arch::X86_64).unwrap().files(Some(b"x")).is_empty());
}

#[test]
fn what_varies_reaches_the_python_script_only_as_parameters() {
    let h = hermes(Arch::X86_64);
    let argv = h.install_argv();
    assert_eq!(&argv[..4], ["sh", "-c", PYTHON_SCRIPT, "agentmux-cli-install"]);
    assert_eq!(argv[4], CONTAINER_CLI_DIR);
    assert_eq!(argv[5], h.marker());
    assert_eq!(argv[6], "hermes");
    assert_eq!(argv[8], "3.12");
    for text in [&h.version, "hermes-agent", "hermes"] {
        assert!(!PYTHON_SCRIPT.contains(text), "the script text does not carry {text}");
    }
}

#[test]
fn the_python_script_checks_every_wheel_and_runs_nothing_it_did_not_get() {
    for needed in [
        "--require-hashes",
        "--only-binary :all:",
        "--no-deps",
        "--managed-python",
        "timeout -k 15",
        "trap 'rm -rf \"$UP\" \"$DIR/.uv-cache\"' EXIT",
    ] {
        assert!(PYTHON_SCRIPT.contains(needed), "the script lacks {needed}");
    }
    assert!(!PYTHON_SCRIPT.contains("curl") && !PYTHON_SCRIPT.contains("wget"), "no vendor script is fetched");
    let marker = PYTHON_SCRIPT.rfind(r#": > "$DIR/$MARKER""#).unwrap();
    assert!(PYTHON_SCRIPT[..marker].contains("--version >/dev/null"), "the CLI is run once before the marker is written");
    assert!(PYTHON_SCRIPT.ends_with(r#": > "$DIR/$MARKER""#), "the marker is written last");
}

#[test]
fn the_check_asks_for_the_marker_in_the_volume() {
    let h = hermes(Arch::X86_64);
    assert_eq!(h.check_argv(), ["test", "-f", format!("{CONTAINER_CLI_DIR}/{}", h.marker()).as_str()]);
}

#[test]
fn a_release_file_and_an_npm_package_use_the_per_agent_scripts_in_the_shared_volume() {
    let grok = SharedCli::for_provider("grok", "grok", Arch::Aarch64).unwrap();
    let argv = grok.install_argv();
    assert_eq!(argv[0], "sh");
    assert!(argv.contains(&CONTAINER_CLI_DIR.to_string()), "it installs where the volume is mounted");
    assert!(argv.contains(&grok.marker()));
}

#[test]
fn the_install_helper_has_no_capability_no_privilege_gain_and_the_volume_as_its_only_mount() {
    let h = hermes(Arch::X86_64);
    let c = helper_config("img:1", &h.volume_name(), true, true, &h.install_argv());
    let host = c.host_config.clone().unwrap();
    assert_eq!(c.user.as_deref(), Some("agent"), "never root");
    assert_eq!(host.cap_drop, Some(vec!["ALL".to_string()]));
    assert_eq!(host.security_opt, Some(vec!["no-new-privileges".to_string()]));
    assert_eq!(host.privileged, None);
    assert!(host.binds.is_none(), "nothing of the host is bound");
    let mounts = host.mounts.unwrap();
    assert_eq!(mounts.len(), 1, "the volume is the only mount");
    assert_eq!(mounts[0].typ, Some(MountTypeEnum::VOLUME));
    assert_eq!(mounts[0].source.as_deref(), Some(h.volume_name().as_str()));
    assert_eq!(mounts[0].target.as_deref(), Some(CONTAINER_CLI_DIR));
    assert_eq!(mounts[0].read_only, Some(false), "the install writes it");
    assert_eq!(host.network_mode.as_deref(), Some(AGENTMUX_DOCKER_NETWORK), "the install fetches Python and wheels");
    assert_eq!(c.entrypoint, Some(vec!["sh".to_string()]), "the image's own entrypoint is replaced");
    assert_eq!(c.cmd.as_ref().unwrap()[0], "-c");
    assert!(host.memory.is_some() && host.pids_limit.is_some() && host.nano_cpus.is_some(), "it has limits");
    assert_eq!(host.memory, host.memory_swap, "no swap beyond the memory limit");
    assert_eq!(c.labels.unwrap().get(HELPER_LABEL).map(String::as_str), Some("1"));
}

#[test]
fn the_check_helper_cannot_write_the_volume_or_reach_the_network() {
    let h = hermes(Arch::X86_64);
    let c = helper_config("img:1", &h.volume_name(), false, false, &h.check_argv());
    let host = c.host_config.unwrap();
    assert_eq!(host.mounts.unwrap()[0].read_only, Some(true));
    assert_eq!(host.network_mode.as_deref(), Some("none"));
    assert_eq!(c.network_disabled, Some(true));
    assert_eq!(c.entrypoint, Some(vec!["test".to_string()]));
}

#[test]
fn the_files_are_packed_into_the_upload_folder_owned_by_the_agent_user() {
    let files = vec![
        HelperFile { name: "uv".to_string(), bytes: b"UV".to_vec(), mode: 0o755 },
        HelperFile { name: "requirements.lock.txt".to_string(), bytes: b"LOCK".to_vec(), mode: 0o644 },
    ];
    let bytes = upload_tar(&files).unwrap();
    let mut archive = tar::Archive::new(bytes.as_slice());
    let mut seen = Vec::new();
    for entry in archive.entries().unwrap() {
        let entry = entry.unwrap();
        let header = entry.header();
        seen.push((entry.path().unwrap().to_string_lossy().trim_end_matches('/').to_string(), header.mode().unwrap(), header.uid().unwrap(), header.gid().unwrap()));
    }
    assert_eq!(
        seen,
        vec![
            (".upload".to_string(), 0o755, 1000, 1000),
            (".upload/uv".to_string(), 0o755, 1000, 1000),
            (".upload/requirements.lock.txt".to_string(), 0o644, 1000, 1000),
        ]
    );
}

/// The install script against a stand-in `uv`, in a throwaway folder: what a complete and a failed install leave.
#[cfg(target_os = "linux")]
mod script {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::Command;

    use super::*;

    const FAKE_UV: &str = r#"#!/bin/sh
case "$1" in
    --version) echo uv-fake ;;
    venv) for last; do :; done; [ -e "$last" ] && exit 2; mkdir -p "$last/bin"; : > "$last/bin/python" ;;
    pip)
        if [ -n "${FAKE_UV_FAIL:-}" ]; then echo "boom" >&2; exit 5; fi
        while [ "$#" -gt 0 ]; do if [ "$1" = "--python" ]; then P="$2"; fi; shift; done
        printf '#!/bin/sh\necho hermes 0.0\n' > "$(dirname "$P")/hermes"
        chmod 755 "$(dirname "$P")/hermes" ;;
esac
"#;

    fn run(dir: &Path, fail: bool) -> std::process::ExitStatus {
        let up = dir.join(".upload");
        std::fs::create_dir_all(&up).unwrap();
        std::fs::write(up.join("uv"), FAKE_UV).unwrap();
        std::fs::set_permissions(up.join("uv"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(up.join("requirements.lock.txt"), "x==1 \\\n    --hash=sha256:00\n").unwrap();
        let mut command = Command::new("sh");
        command.args(["-c", PYTHON_SCRIPT, "agentmux-cli-install"]).arg(dir).args([".installed-hermes-9", "hermes", "30", "3.12"]);
        if fail {
            command.env("FAKE_UV_FAIL", "1");
        }
        command.status().unwrap()
    }

    #[test]
    fn a_complete_install_leaves_the_venv_and_the_marker_and_takes_its_files_away() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(run(tmp.path(), false).success());
        assert!(tmp.path().join(".installed-hermes-9").is_file(), "the marker");
        assert!(tmp.path().join("venv/bin/hermes").is_file(), "the CLI");
        assert!(!tmp.path().join(".upload").exists(), "uv and the lock are not left in the volume");
    }

    #[test]
    fn a_run_after_an_interrupted_one_installs_over_what_it_left() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("venv/bin")).unwrap();
        assert!(run(tmp.path(), false).success());
        assert!(tmp.path().join(".installed-hermes-9").is_file());
    }

    #[test]
    fn a_failed_install_leaves_no_marker() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!run(tmp.path(), true).success());
        assert!(!tmp.path().join(".installed-hermes-9").exists(), "no marker: the volume is not complete");
        assert!(!tmp.path().join(".upload").exists());
    }
}
