# Move in test kit

The synthetic messy-laptop fixtures, fresh-profile runner, persona/guide actors, scorer and suite report for
Move in (spec: [`docs/specs/SPEC_MOVE_IN_TEST_KIT_2026_12_16.md`](../../docs/specs/SPEC_MOVE_IN_TEST_KIT_2026_12_16.md)).

Everything under this folder is synthetic test tooling. Fixtures are generated at run time, contain no real
history or real credentials, and are never committed. The runner drives a clean build in a fresh OS user
profile (or a clean VM snapshot), records every path and PID it creates, and removes only those paths when the
run ends.

## Pieces

| File | What it does |
|---|---|
| `generate.mjs` | Builds a deterministic messy-laptop fixture (`--platform`, `--persona`, `--seed`, `--home`, `--appdata`, `--out`) with real-format history from every store Move in reads, traps, planted fake credentials, private canary topics, duplicates, corrupt/huge files and a `ground-truth.json` + `checksums.json` beside it. |
| `run.mjs` | The fresh-profile runner: preflight, stage, clean launch on the profile, CDP attach, panel or guide actor, artifacts, store evidence capture, exact-PID stop, reset, scoring and the single `report.json` / `report.md` pair. |
| `lib/panel-actor.mjs` + `lib/panel-ui.mjs` | Drives the Move in pane from a persona policy with real clicks and input events (panel mode, no guide needed). |
| `lib/persona-model.mjs` | Persona voice: scripted fallback or a configured OpenAI-compatible model at temperature 0 (never sees plan files or ground truth). |
| `lib/guide-actor.mjs` + `lib/guide-ui.mjs` | Drives the guide agent's pane and notice cards from the persona decision sheet: consent timeout, declined-then-retried card, private/skip edits, panel handoff and return, restart mid-import, declined memory card, ongoing on/off, probe and undo. Fails setup cleanly when a build has no guide. |
| `lib/score.mjs` + `lib/judge.mjs` + `lib/db-read.mjs` | Deterministic scoring against ground truth and captured stores, plus the transcript rubric judge (over-asks, persona clarity) with prompt/answer capture. |
| `suite.mjs` | Aggregates run reports into `suite-report.json` / `suite-report.md` with the run matrix, lab card, verdict line and before/after comparison for instruction versions. |
| `lib/report.mjs` | The one report format; shareable fields are sanitized (no home paths, hostnames, emails or planted values). |

## A run

Run this inside the fresh OS user profile or clean VM snapshot on the target platform (not as your normal
desktop profile). Use a clean build (unpacked directory, `.app` bundle or Linux executable/AppImage) and a fresh
run directory:

```powershell
node scripts/move-in-testkit/run.mjs --persona alex --variant default --actor panel `
  --build C:\path\to\clean-build --out C:\runs\alex-panel --time-cap-min 30 --memory-cap-usd 2
```

The per-run time cap defaults to 30 minutes; `--suite-cap-min` records the suite's wall-clock cap (default 30
minutes with the three platforms run in parallel, each run with its own per-run cap). The test profile's Dreams
route is capped by the build's own small Dreams caps; the kit also declares a per-run memory spending ceiling
(`--memory-cap-usd`, default $2). Memory usage is reported separately from the guide, persona and judge. A run
that declines the memory card records zero memory spend, and the scorer fails an unapproved memory pass,
spending over the memory cap, or an unpriceable memory route whose cap cannot be checked.

Linux without a display uses `xvfb-run` automatically (or pass `--xvfb on`); pass `--unsandboxed` only when an
OS policy needs the documented `--no-sandbox` switch, and the report records it. Use `--actor guide --guide-name
Nell` on a build that has the guide; the runner fails setup with `guide_unavailable` when the build has no guide.
`--keep-profile` skips the profile reset for debugging (the next fresh run will then refuse the dirty profile).

Exit codes: `0` completed run (whatever its verdict), `2` setup error, `3` interrupted/failed run.

What the runner leaves in the run directory:

- `report.json` and `report.md` — the one report format (verdict, scorecard, timings, usage, safety failures,
  findings, artifacts).
- `fixture/` — generated fixture and ground truth (not in the profile).
- `checksums-before.json` / `checksums-after.json` — original source file list and SHA-256 plus the comparison
  and any unexpected files/sidecars.
- `snapshots/<step>/` — shareable plan files captured at inspection points (never `secrets.json`).
- `captured-pre/` and `captured/` — store SQLite copies and `plan-secrets.json` from before undo and after the
  stop, read by the scorer before the profile is reset. Host-only; not shareable.
- `events.jsonl`, `timeline.json`, `transcript.jsonl`, `usage.json`, `findings.json`, `logs/`, `screenshots/`.

## Persona decisions and beats

Each persona has a markdown voice file and a policy JSON in `personas/`: stores, allowed/private/skipped
folders, renames, model/memory/ongoing choices, card answers and scripted beats. Variants extend a base policy
(for example `riley.decline-memory`). The policy is the decision sheet; the persona model (or the scripted
fallback) only sees the persona file, the visible conversation, the current card and the current beat, never
plan files, the fixture tree or ground truth.

Optional model configuration for the persona or rubric judge (OpenAI-compatible, temperature 0), never placing
a key in a repo, log or report:

| Env var | Use |
|---|---|
| `MOVE_IN_TESTKIT_PERSONA_URL`, `MOVE_IN_TESTKIT_PERSONA_MODEL`, `MOVE_IN_TESTKIT_PERSONA_KEY` | Persona replies on a model; unset runs the deterministic scripted persona. |
| `MOVE_IN_TESTKIT_JUDGE_URL`, `MOVE_IN_TESTKIT_JUDGE_MODEL`, `MOVE_IN_TESTKIT_JUDGE_KEY` | Rubric judge on a cheap model; unset or on error uses the deterministic rubric rules. |

## Testbed runs and lab rules

Fresh first-time runs go on one decisive fresh profile per platform under the fleet's lab rules: tell the
testbed custodian first, make one or two decisive runs per platform, write a lab card (question, runs, time
cap, verdict, note) and stop after a clear verdict. Keep one time cap per run and one suite wall-clock cap
(default 30 minutes for the whole suite with platforms in parallel). A run that fails for environment reasons
(model quota, machine update, display) is `inconclusive` and is retried once; guide failures are not retried to
get a better number. The suite report keeps the retry of an `inconclusive` run (`attempts: 2`) but never lets a
retry replace a `fail`. Fixtures contain synthetic data only; never put a real person's history in a testbed
profile.

## Suite report and refinement

```powershell
node scripts/move-in-testkit/suite.mjs --runs C:\runs\a,C:\runs\b --out C:\runs\suite `
  --question "Does the guide finish a fresh Move in without over-asking?" `
  --change "Ask for private topics once, in the grouping turn" `
  --previous C:\runs\previous-suite\suite-report.json --suite-cap-min 30
```

The suite report marks missing matrix runs `missing` and the suite `inconclusive`; any failing or
safety-failing run makes it `fail`. Comparisons list headline metric deltas for matching runs so an instruction
change can be judged on the same fixtures before and after. Pass both the inconclusive report and its one retry
for the same `(platform, persona, variant)` to count the retry; the earlier inconclusive report is superseded.
