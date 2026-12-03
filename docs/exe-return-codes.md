# AgentMux Executable Return Codes

## agentmux.exe / agentmux-launcher (Windows entry point)

On Windows, the executable users actually launch is `agentmux.exe` — [`scripts/package-portable.sh`](../scripts/package-portable.sh) builds it by copying `agentmux-launcher.exe`, and [`packaging/windows/agentmux.iss`](../packaging/windows/agentmux.iss) installs it under that name. The launcher owns `agentmux-srv`'s lifecycle directly and spawns `agentmux-cef` itself (see the Architecture section of [`README.md`](../README.md#architecture)).

This table is not a small fixed enum — on Windows, `supervisor/windows.rs` can also **pass through the CEF host's or `agentmux-srv`'s own raw OS exit code** once a restart/recovery budget is exhausted (`break code`, e.g. after repeated abnormal host exits or repeated system-OOM restarts) or a relaunch attempt itself fails to spawn. Codes below are the launcher's own, not inherited ones.

| Exit Code | Description |
|-----------|-------------|
| **0** | Clean exit — the launcher supervisor finished normally (host exited, a `--diag` subcommand succeeded, or on macOS/Linux, `second_instance.rs` detected a running peer and exited cleanly as the second instance) |
| **1** | Fatal startup/supervision error — causes include: the supervisor thread panicking, the runtime being misconfigured (host binary resolves to the launcher itself), the CEF host binary not found in `runtime/`, or a `--diag sagas` failure |
| **2** | Fatal IPC setup failure unrelated to `--diag`: on Windows, `supervisor/windows.rs` failing to bind/forward the named pipe (also used for the `--diag` CLI usage-error case: missing or unknown topic, known topics `wrr`/`srv`/`sagas`); on macOS/Linux, `second_instance.rs::bind_socket_with_recovery` failing to bind/recover the IPC Unix socket (initial bind failure, lockfile open failure, `flock` failure, post-lock or post-recovery rebind failure) |
| **86** | Windows-only: `TEARDOWN_BACKSTOP_EXIT_CODE` (`supervisor/windows.rs`) — the CEF host wedged with zero user windows open and stopped responding to UI-thread liveness probes past the grace period; the launcher force-terminates the job and exits with this distinct code so the failure is unambiguous in log/exit-code triage |
| *(other)* | Windows-only: the host's or `agentmux-srv`'s own raw exit code, passed through after `supervisor/windows.rs` gives up retrying that failure class (host/srv restart budget exhausted, OOM-recovery budget exhausted, or a relaunch attempt itself failed to spawn) |

## agentmux-cef (Desktop Host)

| Exit Code | Description |
|-----------|-------------|
| **0** | Clean exit — application closed normally (e.g., user quit via tray icon or window close) |

`agentmux-cef` is not spawned directly by the user on Windows — `agentmux-launcher` launches it, per the table above. On macOS/Linux, `agentmux-cef` is invoked via the launcher too (see [`README.md`](../README.md#architecture)'s Architecture section) rather than run standalone.

## agentmux-srv (Backend Server)

| Exit Code | Description |
|-----------|-------------|
| **0** | Clean shutdown — server exited normally. This includes: version/help flag requested, signal-based shutdown (SIGTERM/SIGINT), or graceful stop via internal command |
| **1** | Fatal startup error — server failed to start. Causes include: the data folder's `srv.lock` could not be opened or locked, database migration failure, HTTP/WebSocket server bind failure, or other unrecoverable initialization error |
| **2** | CLI usage error (unknown flag, bad value) — clap default. Not an AgentMux code; listed so `migrate --verify` scripts do not mistake it for a data finding. |
| **3** | `migrate --verify` only: at least one APPLIED migration failed its post-condition check (a mismatch, or the check itself errored — including a tracking table that could not be read). Distinct from 1 (a migration run failed) and from clap 2. [`docs/specs/SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03.md`](specs/SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03.md) Phase 1b. |
| **4** | Started by the launcher (`AGENTMUX_SUPERVISOR_PREPARES=1`) on data that needs `agentmux-srv migrate --prepare` (a previous version to copy forward, or pending migrations), found read-only before anything was written. srv writes `AGENTMUXSRV-NEEDS-PREPARE reason:<why>` first; the launcher runs the prepare step and starts srv again. |
| **5** | Another AgentMux of a different version holds the shared folder and this version's data needs preparing first (`SHARED_FOLDER_HELD_EXIT`): the headless CLI records it as blocked and does not start the server. |
| **6** | Another srv already holds this data folder's `srv.lock` (`DATA_DIR_HELD_EXIT`): one srv per set of databases, whether it was started by the desktop app, `agentmux start`/`run`, or a service. The launcher says so plainly instead of failing the start, and does not retry (the refusal clears when that server closes). |

A failed data migration exits 1 **without** emitting `AGENTMUXSRV-ESTART`; srv first writes a single `AGENTMUXSRV-MIGRATION-FAILED error:<reason>` line to stderr so the launcher / CEF host can surface the reason immediately ([`crates/common/src/srv_stderr.rs`](../crates/common/src/srv_stderr.rs)). Before 2026-09-06 a migration failure was logged as a warning and the server started anyway — [`docs/specs/SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03.md`](specs/SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03.md) Phase 1.

## Windows Installer (Inno Setup)

The Windows installer moved from NSIS to **Inno Setup** ([`packaging/windows/agentmux.iss`](../packaging/windows/agentmux.iss), driven by [`scripts/package-installer.ps1`](../scripts/package-installer.ps1)). It uses Inno Setup's own standard `Setup.exe` exit codes (not the NSIS table this doc previously listed) — see the [Inno Setup documentation](https://jrsoftware.org/ishelp/index.php?topic=setupexitcodes) for the authoritative list, since no custom exit-code handling is defined in `agentmux.iss`. Standard silent-install flags apply: `/SILENT`, `/VERYSILENT`.

## Notes

- On Windows, `agentmux-launcher` auto-spawns `agentmux-srv` as a sidecar process (owning its lifecycle directly, rather than `agentmux-cef` spawning it) and also spawns `agentmux-cef` itself. If the backend exits with code 1, the application will not function correctly.
- Child processes running inside terminal panes (shells, commands) have their own exit codes which are tracked internally but do not affect the application's exit code.
- `wsh` (the old shell-integration binary) has been retired — see [`docs/specs/archive/SPEC_RETIRE_WSH_2026_04_12.md`](specs/archive/SPEC_RETIRE_WSH_2026_04_12.md). There is no binary to deploy or document return codes for anymore.
