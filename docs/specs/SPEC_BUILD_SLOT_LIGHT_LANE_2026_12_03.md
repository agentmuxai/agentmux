# Spec: Build slot — a light lane for short frontend runs, and a waiting run that says so

**Status:** active — implemented by the build for #48328 (this PR); the operator approved the design.
**Date:** 2026-12-03
**Author:** Tolly@narko

Follows #48327 (and #48318's research). Supersedes the 2026-11-21 draft by Clamk@narko; updated for
shim v5 already on main (PR #8166) and for the negative-hold arithmetic.
This document changes nothing on any host; the build that follows does.

## 1. What the record shows (one day, narko; from #48318, not re-measured)

- 81 runs on 2026-11-21, 78 of them queued: median wait 11 s, p90 536 s, max 818 s (13.6 min), 181 min
  waiting in total; one more run was still queued at 19 min when the report was taken. None reached
  the 3600 s give-up.
- 39 of the 81 are frontend test runs (vitest / `npm test`): median wait 15 s, max 818 s, median hold
  33 s, max 301 s. 23 are cargo test: median wait 3 s, max 744 s, median hold 103 s, max 425 s.
  About half of all runs are frontend tests sitting in the same single queue as cargo.
- The tight resource is memory, not CPU: CPU about 41% of 32 threads, about 5 GB free of 62 GB,
  131 GB committed of a 155 GB limit, one `rustc` with a 5.5 GB working set. No per-run memory was
  measured for vitest; the figure in §2 is an estimate.
- Three runs were killed at their tool's 30-minute limit while still queued, with nothing in their
  output.
- One history row has a hold of −1,795,270,956 s (§4).

## 2. A light lane

**Two lanes, one script.** `build-slot.sh` reads its lane from `BUILD_SLOT_LANE` (`heavy` by
default, `light`). Each lane has its own queue folder and its own slot folders: `queue`, `slot`,
`slot-2`, ... for heavy (as today); `queue-light`, `slot-light`, `slot-light-2`, ... for light. A
light run never waits for a heavy ticket and the other way round. Heavy stays at 1 slot.

**Which commands are light.** The shim already decides what is slotted one-shot; it sets
`BUILD_SLOT_LANE=light` for the frontend runs and leaves everything else on heavy:

- light: `npx vitest` (one-shot), `npm test` and `npm run test` (one-shot), `npx vite build`;
- heavy, unchanged: every cargo subcommand it slots, `task build|package|bundle`,
  `npm run build|package|coverage|test:e2e`, `docker build`;
- not slotted at all, unchanged: `tsc` (`npx tsc`), `cargo run`, `task dev`.

The one-shot test (not watch mode) is already the shim's rule, so the lane needs no new
classification. A command started inside a held slot runs at once whatever the lane (today's
`BUILD_SLOT_HELD` rule, kept): no holder ever waits on the other lane, so there is no cycle.

**Count and configuration per host.** Light defaults to 1, from `<locks>/build/limit-light` (0 to 16)
or `BUILD_SLOT_LIGHT_MAX`; heavy keeps `limit` / `BUILD_SLOT_MAX`. `0` switches the light lane off:
light commands use the heavy lane exactly as today. For narko I propose **2**: frontend runs are
about half the day's runs and hold 33 s at the median, so two slots clear their bursts, while a
vitest run is estimated at 0.5–1.5 GB (estimate, not measured) and a `vite build` may be larger. The
5 GB free in §1 was measured with a `rustc` running, so two light runs add an estimated 1–3 GB on
top: thin, but the limit file makes it a one-line change (set 1) with no restart, and the history
may show whether 2 was right. Heavy is not raised: a second parallel `rustc` adds 5 GB or
more.

**History and status.** `history.log` gets a seventh column, the lane; `history` and `status` print
per lane; rows without the column read as heavy. `status` prints both lanes. srv
(`crates/common/src/build_slot.rs`) reads only `slot`, so light holders do not appear in the Swarm
yet: follow-up, not a blocker (§7).

## 3. A waiting run says so

**The line.** Today `wait_note` writes to `/dev/tty` first and falls back to stderr only when there is
no terminal, so a caller that captures its output (a file, a pipe, a background job) sees nothing.
Change: always write to stderr; when stderr is not a terminal and one exists, also write to
`/dev/tty` (keeps the 10-minute silence guard and shows the wait in the pane). One line, at once and
then every 60 s by the clock (`BUILD_SLOT_NOTE_EVERY`, default 60, for tests):

`build-slot: queued (light lane), place 2 of 3, waited 80s, gives up after 1500s; slot-light-1 held 4m by AgentX (npx vitest run foo)`

Place is live tickets ahead + 1 of live tickets in the lane; the holder is the lane's longest-held
slot. On acquiring: `build-slot: acquired by <me> after <n>s (light lane)`. At the end, one
machine-readable line: `build-slot: lane=light waited=412s held=33s exit=0`.

Also fix the poll loop to measure `waited` from the clock each pass (today it adds `POLL` per pass, so
a slow host undercounts and both the give-up and the minute line drift).

**The caller's own time limit.** The slot's give-up is the caller's control. `BUILD_SLOT_MAX_WAIT`
already exists and is passed through; the default drops from 3600 s to **1500 s** (25 min), below the
30-minute background limit. A give-up exits 75 with "nothing ran, run it again" — visible in the
captured output — instead of a silent kill. Rule for callers, written into
`SPEC_BUILD_SLOT_ENFORCEMENT_2026_10_20.md` §3 and a short note in `.claude/skills/run/SKILL.md`:
redirect both streams to a file, or read the tool's captured output (`| tail` hides the waiting lines
until the end); set `BUILD_SLOT_MAX_WAIT` to your limit minus the run's expected time minus a minute;
exit 75 means rerun, not failure.

## 4. The negative hold time

The row is `1795271003  <agent>  cargo check  643  -1795270956  0`. The hold is minus the run's start
epoch (0 − 1795270956): that is what `$(( $(now) - ACQUIRED_AT ))` gives when the `date` call behind
`now()` failed and returned nothing, because bash's arithmetic reads an empty value as 0. The row's
epoch is 47 s after that start, so the run itself held about 47 s; the 643 s wait and exit 0 are
normal. This is an inference from the numbers, not reproduced.

**Fix.** `now()` uses the shell builtin `printf '%(%s)T' -1` when it works (bash 4.2 and later, no
fork), else `date +%s`; an empty result falls back to the last good value, else 0. `log_history`
writes 0 for a wait or hold that is not a number or is negative, and 0 for an epoch it cannot read.
Fewer forks also shortens the poll loop on a loaded host.

## 5. Where it lives, how it reaches a host, rollback

- Repo `agentmuxai/agentmux`, `scripts/build-slot/` (`build-slot.sh`, `shim`, `shim.cmd`,
  `build-slot.test.sh`), embedded into srv with `include_str!` by
  `crates/common/src/build_slot.rs`.
- On startup srv installs `build-slot.sh` to `~/.agentmux/shared/locks/build-slot.sh` only when its
  embedded version is newer than the installed one (a file with no version line is replaced; a
  versioned one is never downgraded), and the shims to `~/.agentmux/tools/bin` whenever their text
  differs (a file carrying the shim marker is replaced; one without it is left alone). So a change
  reaches a host with its next AgentMux release or upgrade.
- Mixed channels are safe, with no version probe: an old shim with a new script sends no
  `BUILD_SLOT_LANE`, so everything is heavy (today's behavior); a new shim with an old script sets a
  variable the old script ignores, also heavy. A restart of an older channel can put shim 5 back
  (the shims are text-compared, not version-gated); the lane is then simply off until a newer release
  runs again.
- Versions: script 10 → 11, shim 5 → 6.
- Rollback: instant and without a restart, `limit-light` = 0 (or `BUILD_SLOT_LIGHT_MAX=0`) puts light
  commands back on the heavy lane; the waiting-line and history changes stay and are harmless. A full
  rollback needs script version 12 carrying version 10's behavior, because the installer only
  upgrades; a hand-installed v11 cannot be downgraded in place.

## 6. Tests

Shell (`build-slot.test.sh`, existing `newroot` / `run_many` helpers), setting the lane through
`BUILD_SLOT_LANE`:

- a heavy holder and a light run overlap; two light runs serialize at `limit-light` 1 and overlap at
  2; `0` puts light on the heavy lane (no overlap with a heavy holder);
- the waiting line reaches a redirected stderr file with no terminal, at once and again after
  `BUILD_SLOT_NOTE_EVERY`, with place and holder; `waited` follows the clock;
- give-up at `BUILD_SLOT_MAX_WAIT`: exit 75, message, one history row, ticket removed;
- a failing time source cannot put a negative or empty number in a history row;
- `BUILD_SLOT_HELD` set plus a command of either lane runs at once (no deadlock when both lanes are
  busy);
- the script with no `BUILD_SLOT_LANE` set (an old shim) runs everything on the heavy lane, and the
  shim run against a stub script that ignores the variable still runs the command (heavy);
- `status` and `history` show both lanes; rows without the lane column read as heavy;
- a `kill -9` of a waiter leaves no ticket behind (its stale ticket is dropped, as today).

Rust (`build_slot.rs`): the embedded script and shim carry the new version lines; the installer
replaces script 10 and keeps a newer one; a shim's text is replaced and a foreign file is not. The
existing tests that expect six history columns are updated to seven.

Acceptance on a real host (one cargo test and one vitest started together; the vitest does not queue)
loads the machine, so on narko it needs the operator's yes; otherwise run it on a testbed host.

## 7. Out of scope (follow-ups, one line each)

- srv shows light holders: `build_slot.rs` reads only `slot`; teaching it both lanes is a separate
  srv change.
- A `waiting/<pid>` marker so srv can show an agent as "working: waiting for the build slot" and its
  idle timer does not fire; it also lets a tool pause its own limit while queued.
- A waiter whose caller is a native Windows parent: Git Bash reports pid 1, so a waiter whose caller
  was killed can keep its ticket; pass the Windows pid and check it per poll.
- A build label in `status` and history ("release, full LTO" / "release profile, LTO off" / "debug")
  so a host policy can see what it holds.
- A version gate for the shim installer (today any channel's shim text wins); the compatibility rule
  in §5 makes that safe, so this is tidiness.

For approval: the lane design, narko's light count (2), the 1500 s give-up default, and leaving §7
out of this build.
