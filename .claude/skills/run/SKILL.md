---
name: run
description: Launch and verify AgentMux's own `task dev` build on Windows, on its own isolated data home (never the operator's agents), with a seedable fake agent — the MAX_PATH subst workaround, a real free-port check instead of trusting the hash, how to confirm the window is actually ready (poll state, not logs), and a safe cleanup pattern for a host running several agents' dev sessions at once.
---

# Running AgentMux itself (`task dev`, Windows)

This is the verified path for launching AgentMux's own dev build to check a
change, superseding a generic Electron-app procedure. It exists because an
agent spent about an hour rediscovering all of this from scratch — see
[`docs/retro/RETRO_AGENT_TASK_DEV_LIVENESS_AND_PORT_COLLISION_2026_09_27.md`](../../../docs/retro/RETRO_AGENT_TASK_DEV_LIVENESS_AND_PORT_COLLISION_2026_09_27.md)
for the full incident and root-causing. Follow this verbatim; don't
re-diagnose the same four problems.

**Scope note:** this is dev-workflow friction, not an isolation bug. Nothing
below is needed because AgentMux's multi-instance guarantees (I1–I6 in
[`docs/specs/SPEC_MULTI_INSTANCE_ISOLATION_HARDENING_2026_06_03.md`](../../../docs/specs/SPEC_MULTI_INSTANCE_ISOLATION_HARDENING_2026_06_03.md)) are
broken — they hold. This is about an *agent* reliably launching and
*observing* its own instance on a host where several peers are doing the
same, which those invariants don't cover.

## 1. Check your workspace path length first

Windows' 260-character `MAX_PATH` breaks the vendored CEF C++ build
(`libcef_dll_wrapper`) with a misleading error:

```
fatal error C1083: Cannot open compiler generated file: '': Invalid argument
```

Agent workspace paths (`~/.agentmux/agents/<agent-id>/work/.../agentmuxai__agentmux`)
are routinely long enough to hit this. Check before building, not after a
confusing failure:

```bash
pwd -P | wc -c   # if this is over ~100, assume trouble; CEF's own nested
                  # test/ tree + generated filenames eat the rest of the budget
```

If it's long, map a short drive letter **before** building — this is a
verified fix ([`docs/retro/RETRO_CEF_C1083_PARALLEL_BUILD_RACE_2026_07_14.md`](../../../docs/retro/RETRO_CEF_C1083_PARALLEL_BUILD_RACE_2026_07_14.md)),
not a fallback to try after failing:

```bash
cmd //c "subst K: <repo-path-with-backslashes>"   # one whole double-quoted
# string, no nested quotes, no bare unquoted backslashes — see "Gotchas" below
cd /k
```

Undo when done: `cmd //c "subst K: /D"` (run from a different directory —
you can't remove a mapping you're currently inside).

## 2. The port: let the Taskfile pick it; if you must override, use `vite-port.sh`

`Taskfile.yml`'s `dev` task derives `AGENTMUX_VITE_PORT` from a 200-slot hash
of your workspace path (5173–5372). With several agents' clones on one host this
can collide, and the task's own collision-recovery has two gaps:

- Its "is this port busy" pre-check is an HTTP `curl`, which can't see a
  process that has the socket bound but is hung/not answering HTTP.
- Its "is this my own orphaned Vite" ownership check compares raw path
  strings — it stops working for the same clone the moment you apply the
  `subst` workaround above, because the path string changes.

**Default: set nothing.** If `task dev` reports the port is held by another
agent's Vite, override it with the script, which checks both things that matter:

```bash
AGENTMUX_VITE_PORT=$(bash scripts/vite-port.sh pick) task dev TITLE="<your-agent-name>"
```

`pick` returns the first port from 5300 up that nothing is listening on **and
that Chromium will load pages from**, and it **claims** that port for your clone
(a folder under `~/.agentmux/dev-port-claims`, kept for two hours or until the run
exits), so another agent's `pick` or `task dev` at the same moment cannot get it.
A port that is merely free is not reserved: `task dev` can wait up to 25
minutes for the shared build slot, and runs it releases together start Vite in the same second
(that is how two agents' windows once loaded one Vite, see
[`docs/retro/RETRO_DEV_VITE_PORT_RACE_COUPLED_INSTANCES_2026_11_06.md`](../../../docs/retro/RETRO_DEV_VITE_PORT_RACE_COUPLED_INSTANCES_2026_11_06.md)).
Run `task dev` right after `pick`, and if it says another dev run claimed the port,
pick again. `task dev` also refuses to start the window unless the Vite that answers
on the port is its own (it prints `[dev] instance: owner …, commit …`).

The Chromium port list is not optional: the
dev window is a Chromium window, and Chromium refuses certain ports outright
(`ERR_UNSAFE_PORT`) — 6000 (X11), 6665–6669 (IRC), 5060/5061 (SIP), 4045, 2049
and a few others. A dev instance pointed at one of them starts, Vite answers
200, and the window then flickers forever with no message. This cost an agent a
long debugging session on 2026-10-02 (port 6000 — see
[`docs/specs/SPEC_DEV_VITE_UNSAFE_PORT_GUARD_2026_10_02.md`](../../../docs/specs/SPEC_DEV_VITE_UNSAFE_PORT_GUARD_2026_10_02.md)). `task dev` now
refuses such a port up front, but don't walk into it.

**Do not write your own free-port probe.** The earlier recipe here used bash's
`/dev/tcp` against `127.0.0.1`. On Windows Vite binds `localhost` as `[::1]`
only, so that IPv4-only probe reported 5999 free while another agent's Vite held
it, and the walk upward then landed on the blocked 6000. (#4205 added an IPv6
probe to the recipe; `vite-port.sh` makes the whole recipe unnecessary.) It uses
`netstat -ano` on Windows, which lists listeners of both families, and `lsof`
(or `ss`) elsewhere.

If you still see `Error: Port <n> is already in use` / repeated
`vite.config.ts changed, restarting server...`, that port is genuinely stuck
(usually your own earlier orphan) — go to §4, don't just retry the same port.

## 3. How to know it's actually ready — poll state, don't tail logs

**Don't tail the log file to see if it's working.** Redirected `task dev`
output showed essentially nothing until the process exited, for reasons not
conclusively isolated (see the retro — this wasn't simple, fully-explained
CRT buffering; something in the Go/shell/Rust/Node chain suppresses almost
all incremental output, mechanism unresolved). For a long-running successful
session that never exits on its own, a log file may show **nothing, ever**,
even though everything is fine.

Poll OS-visible state instead:

```bash
powershell -NoProfile -Command "Get-Process | Where-Object {\$_.MainWindowTitle -like '*<your-agent-name>*'} | Select-Object Id,ProcessName,MainWindowTitle"
```

**Match by substring, not exact equality.** `TITLE=` becomes the window's
*display name*, not the whole OS title — the real title is built by
[`frontend/util/window-title.ts`](../../../frontend/util/window-title.ts)'s `formatWindowTitle()` as
`"<displayName> - <tabName> - AgentMux"` (or `"<displayName> - AgentMux"` with
no tab). You'll see things like `"Lark - Tab 1 - AgentMux"` from other
agents' own sessions on a shared host — that's normal, not a collision.

**Expect a real delay between "window exists" and "title is set."** The
title is applied by [`frontend/app-init.ts`](../../../frontend/app-init.ts) only after `initMuxWrap()`
finishes — i.e., after the frontend has actually loaded and connected. A
window that's `Responding: True` with a bare `"AgentMux"` title for a while
is not stuck; it just hasn't finished init yet. If it *never* progresses past
plain `"AgentMux"` after a minute or two, the frontend is probably stuck
behind a Vite problem (§2), not slow — check
`Get-NetTCPConnection -LocalPort $port` to confirm something is actually
listening.

## 3b. The data home: your build's own, never the operator's

`task dev` runs on a data home of its own: `<clone>/.dev-home/<vite port>` (git-ignored, kept between
runs of the same port). It prints `[dev] home: <path> (isolated)` as it starts, and srv logs the same
(`home` and `home_isolated` on its "backend directories initialized" line). The home starts empty:
no agents, no accounts, no MuxBus sign-in, and a Fleet pane that lists only your own build.

**Why it matters.** A dev build keeps its own database and logs under `<home>/dev/<branch>/<clone>`,
but everything under `<home>/shared` (the agent definitions, registry and transcripts, accounts, agent
CLIs, identity folders) and `<home>/agents` (agent workspaces) is shared by every instance with the same
home. With the real `~/.agentmux` as the home, your build shows the operator's agents with their real
last prompts, lists the live instance's agents in its Fleet pane, and what it does there (open, send,
broadcast, delete, a migration of a shared store) is done to the operator's data. **If your dev build
shows your real agents, that is a bug: stop it, check the `[dev] home:` line, and report it.**

- Opt out, on purpose only: `AGENTMUX_DEV_USE_REAL_HOME=1 task dev` (the banner then says REAL). A newer
  dev build must not move the shared stores ahead of the installed build, which can't read a store from
  a newer schema. When one is pending (a shared-store migration, or a shared or identity store older than
  this build's schema), srv and `migrate` refuse before they lock, back up or open anything, and name the
  migrations. Two ways out: use an isolated home (`task dev` without the variable), or start the installed
  AgentMux build first and let it migrate the shared stores. A migration of the build's own data doesn't
  count.
- **Starting the binaries by hand.** A launcher, host or `agentmux-srv` (its `migrate` too, except `--verify`) run by
  hand from `dist/cef-dev*`, `dist/bin` or `target/debug|release` (not through `task dev`) has no isolated home, so it
  refuses at once with one line and exit code 2, and creates no folder and starts no srv. Setting only `HOME` or
  `USERPROFILE` is not a home of its own: Windows asks the system for the home folder. Do not start it by hand: run
  `task dev`, which sets the home up. A home of your own
  also works (`AGENTMUX_HOME_OVERRIDE=<empty folder> ./agentmux-launcher`), and the real home only with
  `AGENTMUX_DEV_USE_REAL_HOME=1`. (A Windows release-profile dev launcher has no console of its own: run from a
  shell you see its line, double-clicked it just exits.)
- A bare `agentmux-srv` given only a data folder (`AGENTMUX_DATA_DIR`, `--wavedata`) outside the home also
  refuses to start: its shared folder would be the real one. Give it `AGENTMUX_HOME_OVERRIDE=<dir>`, or
  `AGENTMUX_SHARED_DIR` to say where shared data goes. It does not move `HOME`: an agent's workspace
  (`~/.agentmux/agents/<slug>`) still follows it, so set `HOME` to a temporary folder too.
- A home of your own choosing: `AGENTMUX_HOME_OVERRIDE=<dir> task dev`. The real home named that way is
  refused unless you also set `AGENTMUX_DEV_USE_REAL_HOME=1`.
- Not isolated by the home: the OS keychain (an API key added in Connectors is stored there), the
  machine's Docker daemon (containers and images are named by agent id, so a container agent you make
  is yours to remove, and so is an image you pulled), and the shared build-slot lock, which is meant to
  be shared.
- Start over: stop the build (section 4), then delete `<clone>/.dev-home/<port>`.

## 3c. A test window that never shows on a real screen, and never makes a sound

A tester's build runs on a machine a person works at, and a window that opens on the screen and is moved
away a moment later has been seen (three times on 2026-11-15). Start every test build off-screen from the
first frame instead of racing a mover script:

```bash
scripts/offscreen-check.sh <launcher> <host code>   # refuses (exit 1) a build from before the flag: do not start it
                                                    # (host code: runtime/agentmux-cef.dll on Windows, not the .exe stub)
AGENTMUX_TEST_OFFSCREEN=1 task dev             # or the same variable before a packaged build's launcher
```

- Every window of the instance is created at (0, -32000), far above every display: the first one, new and torn-off ones, pooled
  and floating ones, and the splash is off. Nothing saves that place as the person's window position, and the
  launcher does not move the window back. Screenshots and the Browser and UI tools work on the page as on any
  window (they read the page, not the screen).
- Only a dev or local build honours it. A published release ignores the variable (so one inherited from a
  test instance's shell cannot hide a person's windows): its log says `AGENTMUX_TEST_OFFSCREEN=1 ignored`.
  A build that honours it logs `test window mode: every window is created off-screen`; check that line in
  the host log before you trust the run.
- **Sounds off.** The same switch keeps the build silent, whatever the app's sound setting says (it is on
  by default): the host adds `--mute-audio` and `--disable-audio-output`, so no agent sound (turn done,
  waiting) plays through the person's speakers and no audio device is opened, in the app and in any
  page a pane loads. A build that honours the switch says so in its log, in the same line:
  `test window mode: ... audio stays off`. Put that line (or "audio stayed off") in the run's report, and
  do not drive a build whose log lacks it with sounds on: turn the sounds off in its settings first.
- Do not start a prebuilt or packaged build without `scripts/offscreen-check.sh` passing, and do not write a
  mover script. (`task dev` compiles your own checkout and launches it in one command, so a checkout that has
  this section has the flag; the check is for binaries someone else built.)
- **On macOS no window is shown at all.** AppKit puts a window onto a display when it is first shown and
  clamps every later move, so nothing can be parked off-screen there: the launcher and the host replace
  every way to order a window in (`orderFront:`, `makeKeyAndOrderFront:`, `orderFrontRegardless`,
  `orderWindow:relativeTo:`, `setIsVisible:`, `deminiaturize:`, and app activation) with ones that do nothing,
  and a watchdog stops the process (exit 2) if a normal window of it is ever on the window server's on-screen
  list. If the replacements cannot be installed and read back, the process prints one line and exits 2
  before any window or splash exists. The log says `test window mode: no window is ever shown`. The page
  still loads and the Browser and UI tools read it, but nothing is on a display to look at: for a visual
  check use a screenshot tool that reads the page, not the screen. A build from before this still ignores
  the variable and shows its window, so run `scripts/offscreen-check.sh` on a prebuilt macOS build too.
- Not covered: the OS's own message boxes (the quit confirmation, the upgrade confirmation) cannot be
  placed by the host. A test run does not reach them. On Linux/Wayland a window cannot be placed at all:
  use X11 (or XWayland) for a test build.
- `focus` on a window does not bring it onto a display in this mode (it normally does for a window that is
  off every display).

**An agent that works with no account.** Once the window is up, `task dev:seed` (or
`node scripts/dev-seed.mjs`) puts the scripted fake Claude Code (`scripts/ui-screenshots/fake-claude`)
in the home, adds a placeholder account (`dev@example.invalid`) and one agent linked to it, and opens
it. Options after `--`: `--agents 3 --name demo --home <dir> --script <conversation.json> --no-open`.
It drives the build running on that home (it reads the debugging port from the `authkey.dev` the
build writes in its data folder, so a second clone's build on the usual port is never touched; a
`--port` for any other build is refused). It refuses the real home and a window that is not a dev
build, and can be run again. The stand-in plays
a script turn by turn: the default is `scripts/ui-screenshots/fake-claude/conversation.json` (send
`hello` for its first reply), and `--script` gives it your own, so a live check of an agent pane needs
no model, account or tokens. Container agents need a real account: use the real flow in your isolated
home, with an account you are allowed to use.

## 4. Cleanup: scope every kill to a confirmed-yours PID

On a host running several agents, a loose filter like `*cef-dev*` or `*K:*`
can match other agents' live processes, not just your own strays. **Always
confirm ownership before killing anything:**

```bash
powershell -NoProfile -Command "(Get-CimInstance Win32_Process -Filter 'ProcessId=<pid>').CommandLine"
# only proceed if the printed CommandLine actually references YOUR workspace path
```

Only then:

```bash
powershell -NoProfile -Command "Stop-Process -Id <pid> -Force -ErrorAction SilentlyContinue"
```

Your build's data home (`<clone>/.dev-home/<port>`, section 3b) is yours to delete once the build is stopped. A container agent you made in it leaves a Docker container and its volumes (named by the agent id) behind: remove those, and an image you pulled, by name.

A CEF app's process tree needs two passes sometimes (parent exits, orphaned
children take a moment to follow) — re-check and re-run once if any of your
own PIDs remain.

**Stop the launcher first.** A `task dev` instance also runs
`agentmux-launcher.exe` from the same `dist/cef-dev-<stamp>/` folder, and it
starts the app again within seconds of the app's processes being killed
(seen 2026-10-04: every PID came back with a new start time). Stop the
launcher, then the rest, then check a few seconds later that nothing under
that folder has restarted.

## 5. Backgrounding: use `run_in_background`, don't try to fully detach

**A command that queues for the build slot says so.** A slotted run prints
`build-slot: queued (<lane> lane), place … of …, waited …s, gives up after …s; …` to
stderr at once and again every minute, and gives up after **25 minutes**
(`BUILD_SLOT_MAX_WAIT`, default 1500 s) with exit code **75** and
`nothing ran, run it again`. So a long `cargo`, `npm` or `task` call whose log
stays empty is likely queued, not hung, and exit 75 means rerun, not failure.
Redirect both streams to a file (a `| tail` hides the waiting lines until the
end), and if the tool has its own limit set `BUILD_SLOT_MAX_WAIT` to that limit
minus the run's expected time minus a minute. Short frontend runs
(`npx vitest`, `npx vite build`, `npm test`) are on the light lane and do not
wait behind a cargo build. See
[`docs/specs/SPEC_BUILD_SLOT_ENFORCEMENT_2026_10_20.md` §3](../../../docs/specs/SPEC_BUILD_SLOT_ENFORCEMENT_2026_10_20.md)
for the two lanes and the limits.

A `run_in_background: true` Bash tool call survives many subsequent,
unrelated tool calls in the same session without incident — that's the
working pattern. Prefer it over trying to detach the process yourself.

If you do reach for PowerShell's `Start-Process` (e.g. to launch outside
this session's own process tree entirely), **root cause found**: on Windows
PowerShell 5.1, `-ArgumentList` given as a string **array** — e.g.
`-ArgumentList @('-lc', 'echo hi; pwd')` — gets flattened into the child's
command line *without quoting each element*. `bash` then receives
`-lc echo hi; pwd` as three separate argv entries instead of `-lc` plus one
command string; `bash -c`'s multi-word script collapses to just its first
word (`echo`), and everything after becomes an ignored positional parameter
(`$0`, `$1`, ...). The process still starts and exits 0 — it silently did
nothing useful, which is exactly the symptom that made this hard to spot
(no error, no crash, just no effect).

**Fix: pass `-ArgumentList` as a single pre-quoted string, not an array:**

```powershell
$cmd = 'cd /some/path && echo hi && pwd'
Start-Process -FilePath 'C:\Program Files\Git\bin\bash.exe' `
  -ArgumentList "-lc `"$cmd`"" -RedirectStandardOutput $log -WindowStyle Hidden
```

Verified: the array form above produces an empty log and exit code 0 with
nothing executed; the single-string form runs the full multi-word command
and captures its real output. (`cmd.exe` targets were not affected by this
particular bug — its own `/c` argument doesn't get split the same way — so
if your only prior test was a plain `cmd.exe` command, that isn't evidence
against this fix mattering for `bash.exe`.)

If you kill a background `task dev` job yourself later (e.g. via
`taskkill`), that's you, not the environment — don't mistake it for an
external interrupt.

**A long-lived dev instance: the time limit ends the wrapper, not the build.**
The way to keep a dev instance for a long session is the one above: `task dev`
as the whole `run_in_background` command (with a `timeout` as long as the
session needs). When a background Bash job reaches its time limit the harness
stops the *wrapper* and sends a "stopped after reaching its background time
limit" notice; the dev tree (`task.exe` → launcher → host and srv, and Vite)
keeps running (seen 2026-11-15, 35 minutes in, #46). So after that notice, do
not assume the window is gone and do not start a second `task dev`: look at
`<clone>/.dev-home/<port>/dev/*/*/data/authkey.dev`, whose `debug_port` and
`host_pid` say whether the build is up, or poll the debugging port. To end it,
find its `task.exe` by the `TITLE=` on its command line and `taskkill /F /T
/PID <that pid>` after §4's ownership check. A `TITLE` with spaces or `#` goes
in double quotes: `task dev TITLE="zoom-fix: PR #1234"`; through
`scripts/dev-agent.cmd` it is passed on as given (its header shows the form).

## Linux: a `task dev` build the AppArmor sandbox policy blocks

On Ubuntu with AppArmor's restriction on unprivileged user namespaces, a `task dev` build is not covered by AgentMux's one-time fix (it lives in `dist/cef-dev`, not in an AppImage or a `.deb`/`.rpm` path). Since #610 an agent's `task dev` does not wait behind the "sandbox blocked by system policy" dialog (a build once sat behind it for 1 h 44 min with the debug port never opening):

- **What it looks like:** within seconds `task dev` ends with exit code `78`, the output says "AgentMux: stopping. The browser sandbox is blocked by a system AppArmor policy...", and the launcher log has "CEF host stopped at start-up (code 78)". No window, no debug port.
- **What to do:** if the check can run without the sandbox, start it again with `AGENTMUX_UNSAFE_NOSANDBOX=1` in front (`AGENTMUX_UNSAFE_NOSANDBOX=1 AGENTMUX_CDP_PORT=9331 task dev TITLE=...`). That is your explicit choice and it costs the page sandbox: use it for your own pane layout or pages you wrote, never to browse sites you do not trust. Say in the report that the check ran unsandboxed.
- **Do not wait for a dialog.** If a check you accepted has shown nothing for 15 minutes, look at the build output and tell the requester once (the dialog was never going to be answered).
- Older builds, before #610, show the dialog instead: a `zenity` window with that title in `ps` is the sign.

## Linux: check a pull request branch (its own srv, host and frontend)

A Linux look check that runs the packaged build cannot show a change to srv, so "Linux unchecked" is not a result: build the
branch. `scripts/linux-branch-check.sh` does it for a pull request number or a branch name, from a clone of its own, on a
private X display with no Wayland (a test window never lands on a person's desktop), a debug port of its own, and a marker
on every process it starts (it stops by the marker, never by process name):

```bash
scripts/linux-branch-check.sh start 9108 [--clone DIR] [--scale 1.5]   # fetch the pull request head, check it out detached, task dev
scripts/linux-branch-check.sh wait                                      # until the debug port answers (up to 60 minutes)
scripts/linux-branch-check.sh status                                    # commit, display, port, processes
scripts/linux-branch-check.sh eval 'document.title'                     # JavaScript in the app page, through the debug port
scripts/linux-branch-check.sh shot /tmp/x.png                           # a PNG of the app page
scripts/linux-branch-check.sh stop                                      # stop what start began, and the display
```

- **One build at a time.** `task dev` waits for the shared build slot itself. A first build in a new clone compiles everything
  from nothing (tens of minutes and tens of GB), so tell the host's steward before it; later branches in the same clone build
  only what changed. The default clone is `$AGENTMUX_AGENT_WORKDIR/agentmux-branchcheck`; it must have no tracked changes.
- **Say what you checked.** The commit (`status` prints it), the display, the scale and whether the build ran unsandboxed
  (the script sets `AGENTMUX_UNSAFE_NOSANDBOX=1` only where AppArmor restricts user namespaces: see the section above; say so in the report).
- **Drive the page through the debug port** (`eval`, `shot`, or your own CDP calls on `status`'s port): the Browser and UI tools
  drive the instance you run in, not this build. Real mouse input goes to this build's own Xvfb display only.
- **Seed real content.** Panes that are empty measure clean: use `task dev:seed` or the data a defect needs (a long name, a
  drilled-in state).
- A pull request changes only its own files: a branch that conflicts with main is checked as it is; say so.

## Gotchas

- **`cmd //c` argument quoting on Windows paths.** Pass the *entire* command
  as one double-quoted string (`cmd //c "subst K: C:\Users\..."`), not
  separate unquoted words — unquoted backslashes get consumed as Bash escape
  characters and silently strip out of the path. Don't mix single- and
  double-quotes for the same call; that produced a spurious leading backslash
  in testing (`subst` then reports `Path not found`).
- **`task dev`'s window starts titled plain `"AgentMux"`** even for a
  perfectly healthy launch, before init finishes (§3) — don't read that as a
  problem on its own.
- **A `node_modules` that is a junction or symlink to another clone's is left alone.** `task dev` and `task init`
  install through `scripts/npm-ci.mjs`: `npm ci` empties `node_modules` first and follows a link, which wiped the
  packages of the clone the link pointed at. With a link it prints `npm ci skipped: node_modules is a link to ...`
  and carries on with the linked packages; to install a copy of its own, `rmdir node_modules` (the link, not the
  target) and run `task init`.
- **Other agents' sessions on the same host are normal, not a bug.** Seeing
  other `Lark`/`Korp`/etc.-titled windows, or other `node.exe`/`cargo.exe`
  processes with high memory, is expected on a shared host — don't clean
  those up.

## References

- [`docs/retro/RETRO_AGENT_TASK_DEV_LIVENESS_AND_PORT_COLLISION_2026_09_27.md`](../../../docs/retro/RETRO_AGENT_TASK_DEV_LIVENESS_AND_PORT_COLLISION_2026_09_27.md) — full incident, evidence, and the plan this skill implements (P1).
- [`docs/specs/SPEC_DEV_VITE_UNSAFE_PORT_GUARD_2026_10_02.md`](../../../docs/specs/SPEC_DEV_VITE_UNSAFE_PORT_GUARD_2026_10_02.md) — why §2 forbids a hand-rolled probe and a blocked port.
- [`docs/retro/RETRO_CEF_C1083_PARALLEL_BUILD_RACE_2026_07_14.md`](../../../docs/retro/RETRO_CEF_C1083_PARALLEL_BUILD_RACE_2026_07_14.md) — the `MAX_PATH` root cause.
- [`docs/analysis/ANALYSIS_MULTI_CLONE_TASK_DEV_ISOLATION_2026-05-26.md`](../../../docs/analysis/ANALYSIS_MULTI_CLONE_TASK_DEV_ISOLATION_2026-05-26.md) — the `AGENTMUX_VITE_PORT` mechanism this skill works around.
- [`docs/specs/SPEC_MULTI_INSTANCE_ISOLATION_HARDENING_2026_06_03.md`](../../../docs/specs/SPEC_MULTI_INSTANCE_ISOLATION_HARDENING_2026_06_03.md) — the I1–I6 invariants this skill's guidance is careful not to violate.
- [`frontend/util/window-title.ts`](../../../frontend/util/window-title.ts), [`frontend/app-init.ts`](../../../frontend/app-init.ts) — the title-formatting and application logic §3 relies on.
