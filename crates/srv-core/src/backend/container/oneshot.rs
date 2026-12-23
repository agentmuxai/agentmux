// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A one-shot, locked-down container: a command that runs once, with nothing but what it is given,
//! and whose output comes back (a Drone Run step, docs/specs/SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11.md §3.6).
//!
//! It is not an agent's container. It has no network, no host mounts besides the folders it is given
//! (read-only unless one is marked writable), a read-only root, no capabilities, no privilege gain, a
//! non-root user (with a folder on Linux, one that can write it: see `mounted_user`), and limits on memory,
//! processes and CPU. The
//! command is an argv run directly (the image's entrypoint is replaced), never through a shell. The
//! container is removed when the command ends, and when the caller gives up (a timeout, a stop).

use std::collections::HashMap;
use std::time::Instant;

use bollard::container::{AttachContainerOptions, Config, CreateContainerOptions, LogOutput, RemoveContainerOptions, StartContainerOptions, WaitContainerOptions};
use bollard::models::{HostConfig, HostConfigLogConfig, Mount, MountTypeEnum};
use bollard::Docker;
use futures_util::StreamExt as _;

use super::ContainerManager;

/// The most of stdout, and of stderr, that is kept.
pub const OUTPUT_CAP: usize = 64 * 1024;
/// The label every one-shot container carries, so a leftover can be found.
pub const LABEL: &str = "agentmux.drone-run";
/// An unprivileged user and group that own nothing.
const USER: &str = "65534:65534";
const MEMORY_BYTES: i64 = 512 * 1024 * 1024;
const PIDS: i64 = 256;
/// One CPU.
const NANO_CPUS: i64 = 1_000_000_000;

/// What to run.
#[derive(Debug, Clone, PartialEq)]
pub struct OneShot {
    pub image: String,
    /// The program and its arguments; the first is never empty.
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The working directory inside the container; the image's own when none.
    pub cwd: Option<String>,
    /// The host folders it is given, and nothing else of the host.
    pub mounts: Vec<OneShotMount>,
}

/// A host folder given to a command. The caller has already checked the source is one it may give.
#[derive(Debug, Clone, PartialEq)]
pub struct OneShotMount {
    /// The folder on the host.
    pub source: String,
    /// Where it appears in the container.
    pub target: String,
    /// Read-only unless the step said otherwise.
    pub read_only: bool,
}

/// What came of it.
#[derive(Debug, Clone, PartialEq)]
pub struct OneShotOutcome {
    pub exit_code: i64,
    pub stdout: String,
    pub stderr: String,
    /// Some output was cut at [`OUTPUT_CAP`].
    pub truncated: bool,
    pub duration_ms: u64,
}

/// The container's configuration. Pure, so the locks are testable without a runtime.
pub fn oneshot_config(spec: &OneShot) -> Config<String> {
    let (program, args) = spec.argv.split_first().expect("an argv has a program");
    Config {
        image: Some(spec.image.clone()),
        // The image's entrypoint is replaced, so the program is run as given and nothing else is.
        entrypoint: Some(vec![program.clone()]),
        cmd: Some(args.to_vec()),
        env: Some(spec.env.iter().map(|(k, v)| format!("{k}={v}")).collect()),
        working_dir: spec.cwd.clone(),
        user: Some(USER.to_string()),
        network_disabled: Some(true),
        tty: Some(false),
        open_stdin: Some(false),
        labels: Some(HashMap::from([(LABEL.to_string(), "1".to_string())])),
        host_config: Some(HostConfig {
            network_mode: Some("none".to_string()),
            readonly_rootfs: Some(true),
            cap_drop: Some(vec!["ALL".to_string()]),
            security_opt: Some(vec!["no-new-privileges".to_string()]),
            memory: Some(MEMORY_BYTES),
            memory_swap: Some(MEMORY_BYTES),
            pids_limit: Some(PIDS),
            nano_cpus: Some(NANO_CPUS),
            init: Some(true),
            mounts: (!spec.mounts.is_empty()).then(|| spec.mounts.iter().map(mount_of).collect()),
            // The only place it can write besides a folder marked writable, and gone with the container.
            tmpfs: Some(HashMap::from([("/tmp".to_string(), "rw,noexec,nosuid,size=64m".to_string())])),
            // The output is read through an attach, not from a log: no log is written or rotated.
            log_config: Some(HostConfigLogConfig { typ: Some("none".to_string()), config: None }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// The user a step with folders runs as, because [`USER`] can't write what the person can, nor read what is private
/// to them. `own`: this server's user and group. `None` keeps [`USER`]: off Linux, where the runtime maps ownership
/// itself; for a server run as root; and with remapped users, where no id inside the container is the person.
fn mounted_user(linux: bool, own: (u32, u32), root_is_the_person: bool, remapped: bool) -> Option<String> {
    if !linux {
        None
    } else if root_is_the_person {
        // Rootless Docker and Podman, and Docker Desktop: the container's root is the person, here with no capability.
        Some("0:0".to_string())
    } else if remapped || own.0 == 0 {
        None
    } else {
        Some(format!("{}:{}", own.0, own.1))
    }
}

/// [`oneshot_config`], run as `mounted` when the step is given a folder.
fn config_as(spec: &OneShot, mounted: Option<String>) -> Config<String> {
    let mut config = oneshot_config(spec);
    if let Some(user) = mounted.filter(|_| !spec.mounts.is_empty()) {
        config.user = Some(user);
    }
    config
}

fn mount_of(m: &OneShotMount) -> Mount {
    Mount { target: Some(m.target.clone()), source: Some(m.source.clone()), typ: Some(MountTypeEnum::BIND), read_only: Some(m.read_only), ..Default::default() }
}

/// Removes the container when dropped, which is what happens to a run that is stopped or times out.
/// A run that ends on its own removes it first, so it is gone when the run returns.
pub(super) struct Remove {
    pub(super) docker: Docker,
    pub(super) name: String,
    pub(super) done: bool,
}

impl Remove {
    pub(super) async fn now(mut self) {
        remove(&self.docker, &self.name).await;
        // Only once it is gone: a stop that lands while the removal is awaited still drops an armed guard.
        self.done = true;
    }
}

impl Drop for Remove {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let (docker, name) = (self.docker.clone(), self.name.clone());
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move { remove(&docker, &name).await });
        }
    }
}

async fn remove(docker: &Docker, name: &str) {
    let _ = docker.remove_container(name, Some(RemoveContainerOptions { force: true, v: true, ..Default::default() })).await;
}

impl ContainerManager {
    /// [`mounted_user`] for this machine and the runtime that will run the step.
    async fn mounted_user(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            // A runtime that can't say how it maps users keeps the unprivileged one.
            let info = self.inner.docker.info().await.ok()?;
            let has = |option: &str| info.security_options.iter().flatten().any(|o| o.contains(option));
            let root_is_the_person = has("name=rootless") || info.operating_system.as_deref() == Some("Docker Desktop");
            // Safety: both only read this process's ids.
            let own = unsafe { (libc::geteuid(), libc::getegid()) };
            mounted_user(true, own, root_is_the_person, has("name=userns"))
        }
        #[cfg(not(target_os = "linux"))]
        {
            mounted_user(false, (0, 0), false, false)
        }
    }

    /// Run `spec` once and give what it said. The container is removed whatever happens, including
    /// when this future is dropped. A command that exits non-zero is an outcome, not an error.
    pub async fn run_oneshot(&self, spec: &OneShot) -> Result<OneShotOutcome, String> {
        self.run_oneshot_keeping(spec, OUTPUT_CAP).await
    }

    /// [`run_oneshot`](Self::run_oneshot), keeping up to `keep` bytes of stdout and of stderr, for a caller that
    /// works on the output before it cuts it.
    pub async fn run_oneshot_keeping(&self, spec: &OneShot, keep: usize) -> Result<OneShotOutcome, String> {
        let docker = &self.inner.docker;
        let mut spec = spec.clone();
        if !self.has_image_locally(&spec.image).await {
            spec.image = self.pull_with_fallback(&spec.image, &|_| {}).await.map_err(|e| e.to_string())?;
        }
        let name = format!("agentmux-drone-run-{}", uuid::Uuid::new_v4().simple());
        let mounted = if spec.mounts.is_empty() { None } else { self.mounted_user().await };
        docker
            .create_container(Some(CreateContainerOptions { name: name.as_str(), platform: None }), config_as(&spec, mounted))
            .await
            .map_err(|e| format!("couldn't create the container: {e}"))?;
        let remove = Remove { docker: docker.clone(), name: name.clone(), done: false };
        // Attached before it starts, so every byte it says comes through, however much it says: a log
        // read afterwards, or followed, can lose what a command that is loud writes faster than it is read.
        let attached = docker
            .attach_container(
                &name,
                Some(AttachContainerOptions::<String> { stream: Some(true), stdout: Some(true), stderr: Some(true), logs: Some(false), ..Default::default() }),
            )
            .await
            .map_err(|e| format!("couldn't attach to the container: {e}"))?;
        let started = Instant::now();
        docker.start_container(&name, None::<StartContainerOptions<String>>).await.map_err(|e| format!("couldn't start the container: {e}"))?;
        let (ended, logs) = tokio::join!(wait(docker, &name), read_output(attached.output, keep));
        let duration_ms = started.elapsed().as_millis() as u64;
        remove.now().await;
        let exit_code = ended?;
        let (stdout, stderr, truncated) = logs?;
        Ok(OneShotOutcome { exit_code, stdout, stderr, truncated, duration_ms })
    }
}

/// How the container ended.
pub(super) async fn wait(docker: &Docker, name: &str) -> Result<i64, String> {
    let mut ended = docker.wait_container(name, Some(WaitContainerOptions { condition: "not-running" }));
    match ended.next().await {
        Some(Ok(done)) => Ok(done.status_code),
        // The client reports a non-zero exit as an error that carries the code.
        Some(Err(bollard::errors::Error::DockerContainerWaitError { code, .. })) => Ok(code),
        Some(Err(e)) => Err(format!("couldn't wait for the container: {e}")),
        None => Err("the container's end was not reported".to_string()),
    }
}

/// What the container wrote to stdout and stderr, each cut at `keep` bytes; reads until it ends.
async fn read_output(mut logs: impl futures_util::Stream<Item = Result<LogOutput, bollard::errors::Error>> + Unpin, keep: usize) -> Result<(String, String, bool), String> {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut truncated = false;
    while let Some(line) = logs.next().await {
        let (into, bytes) = match line.map_err(|e| format!("couldn't read the container's output: {e}"))? {
            LogOutput::StdOut { message } => (&mut out, message),
            LogOutput::StdErr { message } => (&mut err, message),
            _ => continue,
        };
        let room = keep.saturating_sub(into.len());
        truncated |= bytes.len() > room;
        into.extend_from_slice(&bytes[..bytes.len().min(room)]);
    }
    Ok((lossy(out), lossy(err), truncated))
}

/// Text from bytes that a cut may have ended in the middle of a character.
fn lossy(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(argv: &[&str]) -> OneShot {
        OneShot { image: "img:1".into(), argv: argv.iter().map(|s| s.to_string()).collect(), env: vec![("A".into(), "b".into())], cwd: None, mounts: Vec::new() }
    }

    #[test]
    fn a_folder_it_is_given_is_a_bind_that_is_read_only_unless_marked_otherwise() {
        let mut one = spec(&["true"]);
        one.mounts = vec![
            OneShotMount { source: "/work/a".into(), target: "/in".into(), read_only: true },
            OneShotMount { source: "/work/b".into(), target: "/out".into(), read_only: false },
        ];
        let h = oneshot_config(&one).host_config.unwrap();
        let got: Vec<_> = h.mounts.unwrap().into_iter().map(|m| (m.source.unwrap(), m.target.unwrap(), m.typ.unwrap(), m.read_only.unwrap())).collect();
        assert_eq!(got, vec![("/work/a".to_string(), "/in".to_string(), MountTypeEnum::BIND, true), ("/work/b".to_string(), "/out".to_string(), MountTypeEnum::BIND, false)]);
        assert!(h.binds.is_none(), "given as mounts, not as a bind string");
        assert_eq!(h.readonly_rootfs, Some(true), "the root stays read-only");
        assert_eq!(h.network_mode.as_deref(), Some("none"), "a folder is no network");
    }

    #[test]
    fn a_step_given_a_folder_runs_as_someone_who_can_write_it() {
        assert_eq!(mounted_user(true, (1000, 1001), false, false).as_deref(), Some("1000:1001"), "the person's own ids");
        assert_eq!(mounted_user(true, (1000, 1001), true, false).as_deref(), Some("0:0"), "rootless: the container's root is the person");
        assert_eq!(mounted_user(true, (0, 0), false, false), None, "a server run as root keeps the unprivileged user");
        assert_eq!(mounted_user(true, (1000, 1001), false, true), None, "remapped users: no id inside is the person");
        assert_eq!(mounted_user(false, (501, 20), false, false), None, "off Linux the runtime maps ownership");
    }

    #[test]
    fn only_a_step_with_a_folder_changes_its_user() {
        let mut one = spec(&["true"]);
        assert_eq!(config_as(&one, Some("1000:1000".into())).user.as_deref(), Some(USER));
        one.mounts = vec![OneShotMount { source: "/work/a".into(), target: "/out".into(), read_only: false }];
        let config = config_as(&one, Some("1000:1000".into()));
        assert_eq!(config.user.as_deref(), Some("1000:1000"));
        assert_eq!(config.host_config.unwrap().cap_drop, Some(vec!["ALL".to_string()]), "the other locks stay");
    }

    #[test]
    fn the_program_is_run_as_given_and_nothing_else_is() {
        let c = oneshot_config(&spec(&["echo", "hi", "there"]));
        assert_eq!(c.entrypoint, Some(vec!["echo".to_string()]), "the image's own entrypoint is replaced");
        assert_eq!(c.cmd, Some(vec!["hi".to_string(), "there".to_string()]));
        assert_eq!(c.env, Some(vec!["A=b".to_string()]));
    }

    #[test]
    fn the_container_has_no_network_no_host_files_and_no_privilege() {
        let c = oneshot_config(&spec(&["true"]));
        let h = c.host_config.unwrap();
        assert_eq!(c.network_disabled, Some(true));
        assert_eq!(h.network_mode.as_deref(), Some("none"));
        assert_eq!(h.readonly_rootfs, Some(true));
        assert_eq!(h.cap_drop, Some(vec!["ALL".to_string()]));
        assert_eq!(h.security_opt, Some(vec!["no-new-privileges".to_string()]));
        assert!(h.mounts.is_none() && h.binds.is_none(), "nothing from the host is mounted");
        assert_eq!(h.privileged, None);
        assert_ne!(c.user.as_deref(), Some("root"));
        assert_eq!(h.pids_limit, Some(PIDS));
        assert_eq!(h.memory, Some(MEMORY_BYTES));
        assert_eq!(h.memory_swap, Some(MEMORY_BYTES), "no swap beyond the limit");
    }

    #[test]
    fn it_is_labelled_so_a_leftover_can_be_found() {
        assert_eq!(oneshot_config(&spec(&["true"])).labels.unwrap().get(LABEL).map(String::as_str), Some("1"));
    }

    #[tokio::test]
    async fn each_stream_is_kept_up_to_the_bytes_asked_for() {
        let said = vec![
            Ok(LogOutput::StdOut { message: "abcdef".into() }),
            Ok(LogOutput::StdErr { message: "xy".into() }),
            Ok(LogOutput::StdOut { message: "ghi".into() }),
        ];
        let got = read_output(futures_util::stream::iter(said), 8).await.unwrap();
        assert_eq!(got, ("abcdefgh".to_string(), "xy".to_string(), true));
    }

    /// Needs a container runtime and an image: `cargo test ... -- --ignored one_shot`.
    #[tokio::test]
    #[ignore]
    async fn one_shot_runs_a_command_in_a_container_and_gives_its_output() {
        let cm = ContainerManager::connect_detected().await.expect("a container runtime");
        let image = super::super::image::resolve_container_image(super::super::image::DEFAULT_AGENT_IMAGE);
        let run = |argv: &[&str]| {
            let cm = cm.clone();
            let s = OneShot { image: image.clone(), argv: argv.iter().map(|s| s.to_string()).collect(), env: vec![("GREETING".into(), "hello".into())], cwd: None, mounts: Vec::new() };
            async move { cm.run_oneshot(&s).await.unwrap() }
        };
        let echo = run(&["printenv", "GREETING"]).await;
        assert_eq!((echo.exit_code, echo.stdout.trim()), (0, "hello"));
        let fails = run(&["sh", "-c", "echo oops >&2; exit 3"]).await;
        assert_eq!((fails.exit_code, fails.stderr.trim()), (3, "oops"));
        // No network: a connection is refused at once.
        let net = run(&["sh", "-c", "wget -q -T 3 -O - http://1.1.1.1/ || curl -sS -m 3 http://1.1.1.1/"]).await;
        assert_ne!(net.exit_code, 0, "{net:?}");
        // The root is read-only, /tmp is not.
        assert_ne!(run(&["touch", "/etc/x"]).await.exit_code, 0);
        assert_eq!(run(&["touch", "/tmp/x"]).await.exit_code, 0);
        // Cut at the cap.
        let big = run(&["sh", "-c", "head -c 200000 /dev/zero | tr '\\0' a"]).await;
        assert_eq!(big.stdout.len(), OUTPUT_CAP);
        assert!(big.truncated);
        // More than the container's own log keeps: the first line, said before it, is not lost.
        let loud = run(&["sh", "-c", "echo first >&2; head -c 3000000 /dev/zero | tr '\\0' a"]).await;
        assert_eq!(loud.stderr.trim(), "first");
        assert_eq!(loud.stdout.len(), OUTPUT_CAP);
        assert!(loud.truncated);
    }
}
