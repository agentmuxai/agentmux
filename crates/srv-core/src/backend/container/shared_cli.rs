// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One copy of an agent's CLI per machine, kept in a Docker volume that every container of that provider mounts
//! read-only (`SPEC_ACP_AGENTS_IN_CONTAINERS_2026_12_09.md` section 4). This module is the pure part: the volume's
//! name, what the install helper runs and is given, and the helper container's configuration. The Docker plumbing is in
//! `shared_cli_run.rs`.
//!
//! The volume is mounted at the same path in the helper and in an agent's container ([`CONTAINER_CLI_DIR`]): a Python
//! venv and uv's managed Python hold their own absolute paths, so a copy that is installed in one place and mounted in
//! another would not start.

use std::collections::HashMap;

use bollard::container::Config;
use bollard::models::{HostConfig, HostConfigLogConfig, Mount, MountTypeEnum};

use crate::backend::cli_download::{Asset, DownloadSpec};
use crate::backend::cli_uv::{self, UvSpec};
use crate::backend::container::cli::{CliInstall, InstallLimits};
use crate::backend::container::image::CONTAINER_CLI_DIR;
use crate::backend::container::AGENTMUX_DOCKER_NETWORK;
use crate::backend::providers;

/// The start of a shared volume's name. Not `agentmux-cli-`, which is the per-agent volumes' (`agentmux-cli-<container>`).
pub const VOLUME_PREFIX: &str = "agentmux-shared-cli";
/// The label on every volume this module makes, with the provider as its value.
pub const VOLUME_LABEL: &str = "ai.agentmux.shared-cli";
/// The label on every install helper container, so a leftover can be found.
pub const HELPER_LABEL: &str = "agentmux.cli-helper";
/// The user the image runs agents as, and its numeric ids (`docker/Dockerfile.agent-agentmux`).
pub const AGENT_USER: &str = "agent";
pub const AGENT_UID: u64 = 1000;
/// Inside the volume: the files the host gives the helper (the Linux `uv`, the hash lock). Removed when the helper ends.
pub const UPLOAD_DIR: &str = ".upload";

const HELPER_MEMORY_BYTES: i64 = 2 * 1024 * 1024 * 1024;
const HELPER_PIDS: i64 = 512;
const HELPER_NANO_CPUS: i64 = 2_000_000_000;
/// The Python install: uv fetches a Python (tens of MB) and about 70 wheels.
const PYTHON_LIMITS: InstallLimits = InstallLimits { run: std::time::Duration::from_secs(25 * 60), script: std::time::Duration::from_secs(20 * 60) };

/// The machine's CPU architecture as Docker reports it: a volume holds one architecture's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    /// From the daemon's `architecture` (`x86_64`, `aarch64`, and Docker's own words `amd64` and `arm64`).
    pub fn from_docker(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "x86_64" | "amd64" => Some(Arch::X86_64),
            "aarch64" | "arm64" => Some(Arch::Aarch64),
            _ => None,
        }
    }

    /// The word the release registries use (`std::env::consts::ARCH`).
    pub fn word(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "aarch64",
        }
    }
}

/// How the files get into the volume.
#[derive(Debug, Clone)]
enum Route {
    /// An npm package or a pinned release file: the per-agent route's own script, run in the helper.
    Cli(CliInstall),
    /// A Python tool: the pinned Linux `uv` the host uploads, and the hash-locked wheels.
    Python(&'static UvSpec),
}

/// One provider's CLI at one pin, for one architecture.
#[derive(Debug, Clone)]
pub struct SharedCli {
    pub provider_id: String,
    /// The command a turn runs, e.g. `hermes`.
    pub command: String,
    /// The pinned version.
    pub version: String,
    pub arch: Arch,
    route: Route,
}

/// A file given to the helper before it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperFile {
    pub name: String,
    pub bytes: Vec<u8>,
    pub mode: u32,
}

impl SharedCli {
    /// The shared copy for `provider_id` when a container runs that provider's own CLI by its usual name and AgentMux can
    /// install it: from npm, as a pinned release file, or as a Python tool with a hash lock. `None` otherwise.
    pub fn for_provider(provider_id: &str, container_command: &str, arch: Arch) -> Option<Self> {
        if let Some(install) = CliInstall::for_provider(provider_id, container_command) {
            return Some(Self {
                provider_id: install.provider_id.clone(),
                command: install.command.clone(),
                version: install.version.clone(),
                arch,
                route: Route::Cli(install),
            });
        }
        let provider = providers::get_provider(provider_id)?;
        let spec = cli_uv::uv_spec(provider.id)?;
        // A package built from its sdist needs the build tools installed first; the helper does not do that yet.
        if provider.cli_command != container_command || !spec.build_from_sdist.is_empty() {
            return None;
        }
        // No Linux `uv` for this architecture, no install.
        cli_uv::UV.asset_for("linux", arch.word())?;
        Some(Self {
            provider_id: provider.id.to_string(),
            command: provider.cli_command.to_string(),
            version: spec.version.to_string(),
            arch,
            route: Route::Python(spec),
        })
    }

    /// `agentmux-shared-cli-<provider>-<version>-<arch>`: a new pin or another architecture is another volume, and the old
    /// one is removed once no container uses it. A Python environment's name carries its lock's digest too: a new lock of the same pin is
    /// installed beside the old one, never over a volume a running container has mounted.
    pub fn volume_name(&self) -> String {
        let name = format!("{VOLUME_PREFIX}-{}-{}-{}", safe(&self.provider_id), safe(&self.version), self.arch.word());
        match &self.route {
            Route::Cli(_) => name,
            Route::Python(spec) => format!("{name}-{}", cli_uv::lock_digest(spec)),
        }
    }

    /// The file whose presence says the install is complete (written last).
    pub fn marker(&self) -> String {
        match &self.route {
            Route::Cli(install) => install.marker(),
            // The lock's digest too: a volume made from an earlier lock of the same pin has not the marker, so it is made again.
            Route::Python(spec) => format!(".installed-{}-{}", safe(&format!("{}@{}", spec.provider_id, spec.version)), cli_uv::lock_digest(spec)),
        }
    }

    /// The time limits of the install.
    pub fn limits(&self) -> InstallLimits {
        match &self.route {
            Route::Cli(install) => install.limits(),
            Route::Python(_) => PYTHON_LIMITS,
        }
    }

    /// The pinned release the host downloads and checks for the helper (the Linux `uv`), when the route needs one.
    pub fn host_download(&self) -> Option<(&'static DownloadSpec, &'static Asset)> {
        match &self.route {
            Route::Cli(_) => None,
            Route::Python(_) => cli_uv::UV.asset_for("linux", self.arch.word()).map(|asset| (&cli_uv::UV, asset)),
        }
    }

    /// The files the helper is given, in the volume's [`UPLOAD_DIR`]. `host_download` is the bytes of [`Self::host_download`].
    pub fn files(&self, host_download: Option<&[u8]>) -> Vec<HelperFile> {
        match (&self.route, host_download) {
            (Route::Python(spec), Some(uv)) => vec![
                HelperFile { name: "uv".to_string(), bytes: uv.to_vec(), mode: 0o755 },
                HelperFile { name: "requirements.lock.txt".to_string(), bytes: spec.lock.as_bytes().to_vec(), mode: 0o644 },
            ],
            _ => Vec::new(),
        }
    }

    /// argv of the install. Everything variable is a positional parameter, never part of the script's text.
    pub fn install_argv(&self) -> Vec<String> {
        let limits = self.limits();
        match &self.route {
            Route::Cli(install) => install.install_argv(limits),
            Route::Python(spec) => vec![
                "sh".to_string(),
                "-c".to_string(),
                PYTHON_SCRIPT.to_string(),
                "agentmux-cli-install".to_string(),
                CONTAINER_CLI_DIR.to_string(),
                self.marker(),
                self.command.clone(),
                limits.script.as_secs().max(1).to_string(),
                spec.python.to_string(),
            ],
        }
    }

    /// argv that exits 0 when the volume holds a complete install (run with the volume mounted read-only).
    pub fn check_argv(&self) -> Vec<String> {
        vec!["test".to_string(), "-f".to_string(), format!("{CONTAINER_CLI_DIR}/{}", self.marker())]
    }
}

/// `$1` install dir, `$2` marker, `$3` command, `$4` seconds one network step may run, `$5` the Python version.
///
/// The files are in `$1/.upload`. The venv is made where it will stay: it holds its own absolute paths. Nothing here is
/// moved into place, so a failed run leaves a volume the host throws away; the marker is written last, so a volume
/// that has it is complete.
const PYTHON_SCRIPT: &str = r#"set -eu
DIR="$1"; MARKER="$2"; BIN="$3"; LIMIT="$4"; PYTHON="$5"
UP="$DIR/.upload"
trap 'rm -rf "$UP" "$DIR/.uv-cache"' EXIT
# What an interrupted run left, if its volume could not be thrown away.
rm -rf "$DIR/venv" "$DIR/python" "$DIR/.uv-cache"
export UV_CACHE_DIR="$DIR/.uv-cache" UV_PYTHON_INSTALL_DIR="$DIR/python" UV_NO_MODIFY_PATH=1 UV_PYTHON_DOWNLOADS=automatic UV_NO_PROGRESS=1 NO_COLOR=1
"$UP/uv" --version >/dev/null
echo "creating a private Python $PYTHON environment"
timeout -k 15 "$LIMIT" "$UP/uv" venv --managed-python --python "$PYTHON" --no-config "$DIR/venv"
echo "installing $BIN from hash-checked wheels"
timeout -k 15 "$LIMIT" "$UP/uv" pip install --no-config --python "$DIR/venv/bin/python" --default-index https://pypi.org/simple --require-hashes --only-binary :all: --no-deps -r "$UP/requirements.lock.txt"
"$DIR/venv/bin/$BIN" --version >/dev/null
: > "$DIR/$MARKER""#;

/// A volume or marker name part: letters, digits and `.-_`; anything else becomes `-`.
fn safe(text: &str) -> String {
    let s: String = text.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '-' }).collect();
    s.trim_matches('-').to_string()
}

/// The install helper container: the agents' own image with its entrypoint replaced, the volume its only mount, no
/// capabilities, no privilege gain, and limits on memory, processes and CPU. `write` is whether it may change the volume;
/// `network` whether it is on the agents' network (the install fetches Python and wheels; the check needs nothing).
/// Docker cannot limit the install to its origins and AgentMux has no egress filter: what protects it is the hash checks.
pub fn helper_config(image: &str, volume: &str, write: bool, network: bool, argv: &[String]) -> Config<String> {
    let (program, args) = argv.split_first().expect("an argv has a program");
    Config {
        image: Some(image.to_string()),
        entrypoint: Some(vec![program.clone()]),
        cmd: Some(args.to_vec()),
        user: Some(AGENT_USER.to_string()),
        working_dir: Some("/home/agent".to_string()),
        network_disabled: (!network).then_some(true),
        tty: Some(false),
        open_stdin: Some(false),
        labels: Some(HashMap::from([(HELPER_LABEL.to_string(), "1".to_string())])),
        host_config: Some(HostConfig {
            network_mode: Some(if network { AGENTMUX_DOCKER_NETWORK.to_string() } else { "none".to_string() }),
            cap_drop: Some(vec!["ALL".to_string()]),
            security_opt: Some(vec!["no-new-privileges".to_string()]),
            memory: Some(HELPER_MEMORY_BYTES),
            memory_swap: Some(HELPER_MEMORY_BYTES),
            pids_limit: Some(HELPER_PIDS),
            nano_cpus: Some(HELPER_NANO_CPUS),
            init: Some(true),
            mounts: Some(vec![Mount {
                typ: Some(MountTypeEnum::VOLUME),
                source: Some(volume.to_string()),
                target: Some(CONTAINER_CLI_DIR.to_string()),
                read_only: Some(!write),
                ..Default::default()
            }]),
            // The output is read through an attach, not from a log: no log is written or rotated.
            log_config: Some(HostConfigLogConfig { typ: Some("none".to_string()), config: None }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// The helper's files as a tar for Docker's archive upload: the upload folder, then each file, all owned by the agent user
/// (the volume is empty, so Docker has not made them its own).
pub fn upload_tar(files: &[HelperFile]) -> std::io::Result<Vec<u8>> {
    let mut builder = tar::Builder::new(Vec::new());
    let mut dir = tar::Header::new_gnu();
    dir.set_entry_type(tar::EntryType::Directory);
    dir.set_mode(0o755);
    dir.set_uid(AGENT_UID);
    dir.set_gid(AGENT_UID);
    dir.set_size(0);
    dir.set_mtime(0);
    builder.append_data(&mut dir, format!("{UPLOAD_DIR}/"), std::io::empty())?;
    for file in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(file.bytes.len() as u64);
        header.set_mode(file.mode);
        header.set_uid(AGENT_UID);
        header.set_gid(AGENT_UID);
        header.set_mtime(0);
        builder.append_data(&mut header, format!("{UPLOAD_DIR}/{}", file.name), file.bytes.as_slice())?;
    }
    builder.into_inner()
}

#[cfg(test)]
#[path = "shared_cli_tests.rs"]
mod tests;
