# Spec: The build slot — one heavy build or test at a time on a machine, enforced for agents' cargo

**Status:** active. Shipped: §3 (the lock script) and §4 (the shims for `cargo`, `task`, `npm`, `npx` and `docker`, installed at startup; #5207, #5379, #5386), the wait/hold history (§6 item 3, #5391) and the holder in `Presence who` (#5406) and the Swarm row (§6 item 2). The counted slot (§3, §6 item 4) and a way past a PATH that puts another `cargo` first (§4, #3521) are built. Left: a check of the shims on a fresh install of a release that carries them (§6).
**Date:** 2026-10-20
**Author:** Lazo
**Verified against:** `agentmux` `main` @ `2a864efd4` (2026-10-20), by reading code.

## 1. Ask

The operator, 2026-10-20, after two agents compiled the same crate at once and the machine ran out of CPU and memory: "we need a new protocol to where agents only do one build or test at a time." Then: "proceed with both", meaning the written standard and enforcement in AgentMux, so agents cannot forget the rule.

## 2. What happened, and why a rule is not enough

Two agents ran `cargo test -p agentmux-srv` in separate clones within a minute of each other. Four `rustc` processes held about 19 GB of memory and the CPU sat at 100% on 8 cores; the operator stopped both runs by hand. Neither agent did anything wrong by the rules that existed: nothing told them to take turns. Running both at once finishes neither sooner than running them one after the other, and it slows everything else on the machine.

A written rule fixes that for the agents that read it at their next launch. It does not reach an agent that is already running, one that skims, or a script that calls cargo. So the lock is a tool, and the tool is put in the way: an agent's `cargo` already goes through it.

## 3. The lock

`scripts/build-slot/build-slot.sh`, installed to `~/.agentmux/shared/locks/build-slot.sh`:

```
build-slot.sh [--reason "text"] -- <command> [args...]     run <command> when the slot is free
build-slot.sh status                                       who holds the slot, who waits
```

- **One slot per machine**, shared by every agent, clone, repository and AgentMux channel: the directory `~/.agentmux/shared/locks/build/slot`, created with `mkdir` (atomic).
- **Two lanes, one script.** The heavy lane (the default) serializes builds and tests. The light lane is for short one-shot frontend runs (`npx vitest`, `npx vite build`, `npm test` / `npm run test` when it runs once: shim v6 sets `BUILD_SLOT_LANE=light`). Each lane has its own queue and its own slots — `queue`, `slot`, `slot-2` ... for heavy; `queue-light`, `slot-light`, `slot-light-2` ... for light — so a light run never waits behind a cargo build and a heavy one never waits behind vitest. A command started inside a held slot (`BUILD_SLOT_HELD=1`) runs at once on either lane, so the lanes cannot deadlock. An old shim sets no lane and everything runs heavy; a new shim with an old script sets a variable the old script ignores, also heavy.
- **A limit per lane, one by default.** Heavy: `BUILD_SLOT_MAX`, else the first number in `~/.agentmux/shared/locks/build/limit`, else 1 (at most 16). Light: `BUILD_SLOT_LIGHT_MAX`, else the first number in `limit-light`, else 1 (0 to 16). `0` switches the light lane off, and light commands use the heavy lane exactly as before; the change is instant and needs no restart. The first heavy slot is the directory `slot`, so the holder shown in `Presence who` and the Swarm is unchanged; more are `slot-2`, `slot-3`. `build-slot.sh status` lists both lanes and `slots: 1 of 2 in use` / `light slots: 1 of 2 in use`. A machine with the memory for two srv compiles at once (a debug compile of the srv crate peaks at 10-15 GB of commit) sets its file. On narko the light count is 2: about half of a day's runs are frontend tests that hold 33 s at the median, while a second `rustc` would add 5 GB or more and a vitest is estimated at 0.5-1.5 GB (an estimate, not measured).
- **A queue**: a waiter takes a ticket and runs in order of arrival within its lane. At once, and then every 60 s by the clock (`BUILD_SLOT_NOTE_EVERY` for tests), it prints one line to **stderr** — and also to `/dev/tty` when stderr is not a terminal and one exists, so the pane's 10-minute silence guard is kept while a captured log still shows it:
  `build-slot: queued (light lane), place 2 of 3, waited 80s, gives up after 1500s; slot-light held 4m by AgentX (npx vitest run foo)`.
  Place is the live tickets ahead plus one, of the live tickets in the lane; the holder is the lane's longest-held slot. On acquiring it says `build-slot: acquired by <me> after <n>s (light lane)`, and at the end one machine-readable line: `build-slot: lane=light waited=412s held=33s exit=0`. A waiter gives up after `BUILD_SLOT_MAX_WAIT` seconds (default **1500 s**, 25 min) with exit code **75** and `nothing ran, run it again` on stderr. **For callers:** redirect both streams to a file (or read the tool's captured output; `| tail` hides the waiting lines until the end), set `BUILD_SLOT_MAX_WAIT` below your own tool's limit (its limit minus the run's expected time minus a minute), and treat exit 75 as "rerun", not as a failure — nothing was run.
- **A dead holder frees the slot.** The holder refreshes a heartbeat file every 20 s; a slot with no heartbeat for 90 s is taken over. Each holder writes a unique token and removes the slot only if the token is still its own, so a late exit cannot free the slot under its successor.
- **A wait whose parent is gone leaves the queue** (a stopped background task, a closed pane), and a signal stops a waiter within a poll. This only applies when the script can watch its parent: Git Bash reports pid 1, and cannot signal it, when the parent is a native Windows program (`cmd.exe`, PowerShell, `task.exe`), which is how the `cargo` shim usually reaches the script. In that case the check is off, because taking pid 1 for a dead parent made every wait started that way leave at once with exit 129 (found 2026-10-21, fixed in version 5). `BUILD_SLOT_DETACHED=1` turns the parent check off for a wait started on purpose with `nohup` or `setsid`.
- **The whole script is one function**, called on its last line, and it is installed by writing a temporary file and renaming it. Bash reads a script a piece at a time, so a file rewritten in place under a running wait broke that wait mid-line (it happened on 2026-10-20, to three agents' queued runs).
- **Nesting**: a command started inside the slot (`task package` calling cargo) runs without waiting for itself (`BUILD_SLOT_HELD=1`).
- **The wrapped command's exit code** is the script's exit code.
- **A lock folder that can't be used never stops the build.** If `~/.agentmux/shared/locks/build` can't be created or written, or a slot can't be created in it, the script says so on stderr and runs the command without the slot (exit code the command's own).
- **Needs only bash** (4.2 or later for the no-fork clock; `date` is the fallback), `mkdir`, `stat` and `sleep`: Git Bash on Windows, Linux and macOS. A time source that fails never writes an empty or negative wait or hold: `now()` falls back to the last good value, else 0, and `log_history` clamps a non-numeric or negative wait or hold to 0, so a row can never carry a negative hold again (the 2026-11-21 row with −1,795,270,956 s came from an empty `date` read as 0).

What counts as heavy and how agents behave around the slot (queue etiquette, not killing another agent's build) is the team's dev-host standard and is given to agents in their instructions; this spec covers what AgentMux does about it.

### The job count stays inside the memory limit

An agent's processes share a memory limit, and two large compiles at once can pass it, so a build could wait hours for the slot and then run out of memory. Before it queues or runs, also inside a held slot, the script sizes cargo's job count to the limit:

- **The limit** is what AgentMux puts in the agent's environment (`AGENTMUX_AGENT_MEMORY_LIMIT_MB`, only where the limit is enforced), or the cgroup's `memory.max` in a container, whichever is lower. With neither, nothing changes.
- **A job's memory** is `BUILD_SLOT_JOB_MEMORY_GB`, else the nearest `.build-slot` file above the project (`job_memory_gb`, and `check_job_memory_gb` for `check`, `clippy` and `doc`), else 2 GB. This repository says 16 and 12.
- When cargo would run more jobs than the limit has room for, `CARGO_BUILD_JOBS` is set and a higher `-j` (to nextest, `--build-jobs`) is lowered. A count that is already low enough stays.
- A `cargo` or `task` command with no room for one job is refused at once (exit 78), saying what to set.

A `build.jobs` in a cargo configuration file is not read; the environment variable takes its place.

### Runs that are stopped, unwanted or hung

- **Stopped:** when the script is gone without releasing its slot, its heartbeat subshell frees the slot within a few seconds instead of leaving it to look stale.
- **A queued run that is no longer wanted:** `build-slot withdraw [pid] [reason]` takes the caller's own queued runs out of the line; each ends with exit 75 and nothing run. `status` shows each waiter's pid.
- **A light run held longer than 15 minutes** (`BUILD_SLOT_LIGHT_MAX_HOLD`, 0 for never) gives the lane up and goes on running.
- **A line that has waited long:** when a slot has been held for 10 minutes and the oldest waiter has waited 10, srv tells the holder's agent once, then at most hourly. Nothing is stopped.
- A waiter's loop takes no arithmetic on the output of a command that can fail (a ticket's time that cannot be read ends nothing).

## 4. The enforcement: a shim in the way

Agent shells already put `~/.agentmux/tools/bin` ahead of the system PATH (`tool_store::tools_path`, `UserToolsPrecedence::BeforeExisting`, used for every agent turn in `server/agent_handlers/input.rs`). At startup srv installs a shim there for each heavy tool (`agentmux_common::build_slot`, called from `bootstrap/background.rs`): `cargo`, `task`, `npm`, `npx` and `docker`. Each is the same two files under the tool's name:

- `<tool>`, a bash script (`scripts/build-slot/shim`), for Git Bash and Linux and macOS shells;
- `<tool>.cmd` (`scripts/build-slot/shim.cmd`), for `cmd.exe` and PowerShell, which hands over to the sibling bash script through Git for Windows' bash.

The shim acts for the tool whose name it carries. It finds the real tool (the next one on PATH that is not its own directory; a `.cmd` is the last resort), and for the heavy subcommands runs it as `build-slot.sh -- <real tool> <args>`. A tool's light subcommands run it directly. What is heavy, per tool:

- **`task`**: `package`, `build` and `bundle` (and their `:`-suffixed variants such as `package:portable` and `build:backend`), and `storybook:build`. `dev` and `run` are not slotted, for the reason `cargo run` is not (the app keeps running); the cargo calls inside `task dev` are slotted by the `cargo` shim anyway. Several names may be given: one heavy name slots the call.
- **`npm`**: `npm run` for `build`, `build:*`, `package`, `package:*`, `coverage` and `test:e2e`, and `npm run test` / `npm test`. The last two are the bare `vitest`, which watches with a terminal and runs once without one, so they are slotted when stdin is not a terminal (an agent's shell has none), or when the arguments ask for a single run (`npm test -- --run`). `--coverage` alone leaves vitest watching, so it does not count. When slotted, `npm test` / `npm run test` go on the **light lane**; the build, packaging, coverage and e2e scripts stay heavy.
- **`npx`**: `vite build`, `vitest run` (or `--run`), and a bare `vitest` without a terminal. When slotted, these go on the **light lane**. `npx tsc` and the other quick tools are not slotted.
- **`npm` and `npx` queue only in a Rust tree (2026-11-14, decided by AgentY@narko as platform lead, task #47573; the operator was told and can reverse it).** The slot keeps the machine usable under heavy Rust and agentmux-frontend builds. A 20-second `vite build` for a production deploy of a small site waited more than five minutes behind cargo jobs twice on 2026-11-13, and the slot was switched off by hand both times. So a heavy `npm` or `npx` command is queued only when the project it runs against is part of a Rust tree: the nearest `package.json`, looking from the folder the command runs in (the one `--prefix` or `-C` names, else the current one) upwards, sits in a folder with a `Cargo.toml`, or in one below a folder that has one. A site-style repo (a `package.json` with no `Cargo.toml` above it: a site, the docs, the landing page, a widget folder outside the tree) runs at once. A package nested inside the agentmux tree is queued: it builds beside the cargo jobs the slot is there for. A folder that cannot be entered, or has no `package.json` above it, is queued as before. `cargo`, `task` and `docker` are unchanged. A heavy command that skips the queue adds one tab-separated line to `unqueued.log` in the lock folder (epoch, agent, the command line, the folder, `not queued: no Cargo.toml`), so a heavy build that ran unqueued can be found afterwards; past 200 KB the file is renamed to `unqueued.log.1`. The rule is `in_cargo_tree` in `scripts/build-slot/shim` (shim v4).
- **`docker`**: `build`, `buildx build`, `builder build`, `image build` and `compose build` or `compose up --build`. `run`, `ps` and plain `compose up` are not.

For `cargo`, the heavy subcommands are:

`build` `check` `test` `clippy` `doc` `bench` `rustc` `rustdoc` `fix` `install` `package` (and their short forms), and the common third-party `nextest` `llvm-cov` `tarpaulin` `udeps` `miri`. A `+toolchain` or option before the subcommand, with the separate value of `-C`, `-Z`, `--config` and `--color`, is skipped when finding it. Everything else (`metadata`, `fmt`, `tree`, `update`, `clean`, …) runs cargo directly.

**Reaching the shim whatever the PATH order (2026-10-25, #3521).** The shim is first on the PATH srv hands an agent's shell, but a shell can reorder it: Git for Windows' login profile does `PATH="$HOME/bin:$PATH"`, Claude Code's shell snapshot freezes the result, and a user with a rustup-proxy `cargo.exe` in `~/bin` then ran that one for every `cargo`, skipping the slot. On one machine five srv compiles ran at once (52 GB of commit, 30 GB resident) while the history held no `cargo` entry from the four agents that started them. Two changes close it:

- `agentmux-bashwrap` (it starts the bash of every agent Bash call, prefix and exec paths alike) exports `cargo`, `task`, `npm`, `npx` and `docker` as bash functions that call the shim files (`BASH_FUNC_<tool>%%` in the environment, `agentmux_common::build_slot::shim_function_env`, `bashwrap/src/shim_functions.rs`). A function beats any PATH lookup, and it survives sourcing the snapshot. Only for a tool whose shim is installed and carries the marker; none with `AGENTMUX_BUILD_SLOT_OFF`.
- The shim puts its own directory first on the PATH of the tool it runs (shim v3), so what that tool starts (`task` -> `cargo`, `npm run build` -> `cargo`) reaches the shim too. `task dev` is still not slotted, but the `cargo build` it runs is, and holds the slot only for that build, not for the app that runs afterwards. A call from inside a held slot (`BUILD_SLOT_HELD=1`, set for the whole process tree under the holder) passes straight through and never waits on itself.

**`cargo run` is deliberately not slotted.** It builds, but then keeps running a server or the app, and the slot must not be held for as long as that.

**It fails open.** No lock script, no bash, no real cargo on the PATH beyond the shim's own directory (that case exits 127 with a message): in every other failure cargo runs as if the shim were not there. `AGENTMUX_BUILD_SLOT_OFF=1` skips the slot for one command.

**Installing is safe to repeat and to share between channels:**
- The script is replaced only by a newer `# build-slot-version: N`, so an older AgentMux on the same machine never overwrites a newer one's.
- A shim is replaced only when it carries the shim's marker. A `cargo` somebody put there is left alone (and logged).
- An isolated instance (`AGENTMUX_HOME_OVERRIDE` set: a test or capture run) installs nothing. The lock and the shims are shared by every AgentMux on the machine, and `install_for_current_user` writes to the OS home, not the override root, so an isolated start would otherwise change what every agent runs (found 2026-10-24 while preparing the v0.59.41 checks).
- Files are written to a temporary name and renamed into place, so a shell starting a shim sees the old file or the new one, never half of one.

**Who this reaches:** agent turns (the PATH above). Interactive terminal panes put the user's tools dir after the system PATH (`UserToolsPrecedence::AfterExisting`), so a person's own `cargo` there is never slotted. A tool that calls `cargo.exe` by full path bypasses it, as does an agent that sets `AGENTMUX_BUILD_SLOT_OFF`; the standard says not to.

## 5. Tests

- `agentmux_common::build_slot`: the installer writes once and then does nothing; leaves a foreign `cargo` in place; replaces an older shim; never downgrades the script; replaces an unversioned script; the embedded files carry the version line and marker and have the right line endings.
- The shim itself, run under bash with a stand-in cargo and a stand-in lock script: a heavy subcommand (including after `+nightly` and an option) goes through the slot; `metadata`, `run` and no subcommand do not; no lock script and `AGENTMUX_BUILD_SLOT_OFF` both run cargo directly. Skipped where there is no bash.
- Counted slot and the new paths, under bash: a limit of two lets two runs hold `slot` and `slot-2` and a third waits (and its waiting line says how long it has waited and who holds the slot), with the default of one the second queues; a nested call inside a held slot, and one made while another holds the only slot, runs at once; a lock folder that can't be made (a file where its parent should be) runs the command with a warning and its own exit code; the functions are offered for each installed shim and for nothing else (foreign `cargo`, opt-out); with the functions, a `cargo` earlier on the PATH than the shims still goes through the slot (and without them it does not, which is the bug); the tool a shim runs finds the shims first on its PATH. In `agentmux-bashwrap`: a variable set with `std::env::set_var` under the exported-function name reaches a child bash as a function.
- The lock script was exercised by hand for contention and queue order, exit-code passthrough, a nested call, takeover of a dead holder, a captured-output caller, and a late exit that must not free a successor's slot.
- The light lane (script v11), under bash: a heavy holder and a light run overlap; two light runs serialize at `limit-light` 1 and overlap at 2; `limit-light` 0 puts light commands back on the heavy lane; the waiting line reaches a redirected stderr file (no terminal) at once and again after `BUILD_SLOT_NOTE_EVERY`, with place and holder; a give-up exits 75, says nothing ran, writes one history row and removes its ticket; a failing time source cannot write an empty or negative wait or hold; `BUILD_SLOT_HELD` runs at once on either lane; an old shim (no lane) and a stub script that ignores the variable both run heavy; `status` and `history` show both lanes and a six-column row reads as heavy. In `agentmux_common::build_slot`: the embedded script is version 11 and the shims v6, the installer replaces script 10 and keeps a newer one, and a light-lane run records its lane.

## 6. Next

1. ~~**Other heavy commands**~~ (done): `task`, `npm`, `npx` and `docker` have shims with a heavy-subcommand list each (§4). A direct `vite` or `vitest` binary is not shimmed: it is in `node_modules/.bin`, not on the tools PATH, so `npm run` and `npx` are the ways in.
2. **Show the holder**: in `Presence who` (done): `agentmux_common::build_slot::holder()` reads the lock's owner file (a slot with no heartbeat for 90 s is a dead holder and shows nothing), and the entry of the agent holding it carries `build_slot: {since_ms, reason, command}`. The lock names the holder by `AGENTMUX_AGENT_ID` (the slug), so srv matches the slug or the name; a leader's background subagent holds the slot under the leader's id, which is why the entry also carries the command line (cut to 120 characters). Local agents only. In the Swarm (done): the typed RPC `getbuildslot` returns the holder and the block of the local agent that matches it (or null), and the holder's row gets a muted line, `Holding the build slot · 12 min · cargo test`, with the whole command in its tooltip (`BuildSlotNote` in `swarm-row-notes.tsx`; the poll is `swarm-build-slot.ts`, every 15 s, one for any number of rows, only while a row is on screen). Nothing for LAN or mobile: the fleet feed is unchanged.
3. ~~**Report waits and holds**~~ (done in script version 6): each run, and each wait that gave up, appends a line (epoch, agent, reason, seconds waited, seconds held, exit code, lane) to `~/.agentmux/shared/locks/build/history.log`, kept in two generations (past 2000 lines it is renamed to `history.log.1`, so nothing is rewritten and no concurrent append is lost); a run cut short by a signal is recorded with exit 130. A row written before the seventh column reads as heavy. `build-slot.sh history` summarises it by reason and by lane. This is the data for deciding whether a counted slot (item 4) would help.
4. ~~**A counted slot**~~ (done, §3): one by default; a number in the `limit` file or `BUILD_SLOT_MAX` allows more.
5. ~~**Non-Claude providers**~~ (checked 2026-10-24): the agent-turn path (Claude and the other persistent providers) already put the tool dirs first. The ACP and MSP controllers (`session_agent_env`) did not, so their agents never reached a shim; both now call `tool_store::prepend_agent_tools_path`, as the agent-turn path does. The terminal tier (Aider, Crush) runs as an ordinary shell pane, where the user's tools dir deliberately comes after the system PATH (`AfterExisting`), so its commands are not slotted; changing that would change every terminal pane, so it is left as it is.
