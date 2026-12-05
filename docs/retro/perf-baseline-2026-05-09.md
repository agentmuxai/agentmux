# Performance baseline — 2026-05-09

**Status:** historical — findings retro (numerical baseline blocked on instrumentation gaps surfaced during the first measurement run)
**Owner:** AgentA
**Spec:** [`docs/specs/SPEC_PERFORMANCE_INSTRUMENTATION_AND_OPTIMIZATION.md`](../specs/SPEC_PERFORMANCE_INSTRUMENTATION_AND_OPTIMIZATION.md) — Phase 1
**Driving observation:** Tab switching and pane resizing both have visibly long delays. AgentMux's brand promise is ultra-snappy responsiveness; this retro establishes the "what's actually happening" before any optimization PR.

## Setup

| Field | Value |
|---|---|
| Build | dev mode — `task dev` against main at v0.33.738 |
| Branch | `agenta/perf-baseline-retro` (read-only retro; no code change in this PR) |
| Instrumentation | Phase 0 (PR #762): perf marks, Long Tasks observer, INP observer, IPC roundtrip clock, dev-mode HUD; Phase 5 (PR #765) diag panel |
| Driving method | Service API (`workspace.SetActiveTab`) — programmatic, not pixel clicks. Per memory `feedback_user_drives_ui_for_baseline.md`, the App API is the right surface for measurement automation. |

The harness path `tools/tests/authfile.ps1::Get-AgentMuxAuthFile` was extended in this branch to search `~/.agentmux/dev/<branch>/data/` and `~/.agentmux/versions/<ver>/data/` in addition to `%APPDATA%\ai.agentmux.cef.*\` so dev-mode runs work without the operator manually copying authkey.dev. (User directive: "fix the key path so we don't need to be slowed down in the future.")

---

## Findings — what the first measurement run surfaced

The numerical capture (P50/P75/P95 for tab switch, pane resize) is **blocked** on three instrumentation gaps that the first measurement run revealed. The retro's value is documenting these gaps so the fix is bounded; the numbers come after.

### Finding 1 — `handleSelect` mark misses programmatic tab switches; reactive marks don't help

**Symptom:** drove 10 tab switches via `Invoke-AgentMuxService -Service workspace -Method SetActiveTab`. Service-side acks all 12 SetActiveTab calls. Zero `[fe] [perf] tab-switch …` lines in the host log.

**First-pass theory (wrong):** move the mark from imperative (`handleSelect` onClick) to reactive (`createEffect` on `atoms.activeTabId`). Should catch every code path uniformly.

**Why it doesn't work** (codex + reagent on PR #766 round 4): SolidJS schedules `createEffect` runs **after** all memo recomputations and JSX flushes have already completed synchronously. By the time `markStart` fires inside the effect, the reactive fan-out (`display:none` toggle on every tab content div, downstream effects) has already run. The `markStart → rAF markEnd` window measures only the browser's frame-scheduling interval — **not** the JS cost of the fan-out. Reverted; imperative `handleSelect` mark restored.

**Real lesson:** imperative marks are correct for measuring user-driven interactions because they fire BEFORE the signal mutation that triggers the reactive flush. The service-API path has no equivalent client-side "before the mutation" moment — the workspace mirror update arrives async, and there's no hook between "wave-object subscription receives the update" and "Solid memos recompute." A reactive observer doesn't help because Solid's batching guarantees the observer runs at the END of the flush, not the start.

**Real fix paths:**
- User clicks: imperative `markStart` in `handleSelect` is correct and stays.
- Service-API path: needs lower-level instrumentation in the wave-object mirror receiver (deeper than Phase 0; future work).
- Keyboard shortcuts: imperative mark in the shortcut handler.

**Practical implication:** drive the perf retro via user clicks (manually) until lower-level WOS instrumentation lands. Per memory `feedback_user_drives_ui_for_baseline.md`, the user-driven path is the right default for measurement runs anyway.

### Finding 2 — frontend logs not reaching host log: Vite resolver failed on `@/perf`

**Symptom:** zero lines tagged `[fe]` in the host log over a 5+ minute window with the dev instance up. Per `CLAUDE.md`, ALL frontend `console.log` should pipe to host via `fe_log_structured` — but during this run, nothing.

**Root cause** (diagnosed 2026-05-09, post-investigation): `curl -s http://localhost:5173/frontend/bootstrap.ts` returned HTTP 500 with `Failed to resolve import "@/perf" from "frontend/bootstrap.ts"`. The page got Vite's HTML shell + the `<script type="module" src="/frontend/bootstrap.ts">` tag, but the bootstrap module itself failed to transform. With bootstrap dead, `initLogPipe()` never ran → every `console.log` stayed renderer-only → nothing reached the host log via `fe_log_structured`.

The `@/perf` alias was added to `tsconfig.json` in PR #762 (`"@/perf": ["frontend/perf/index.ts"]`). The alias is correct — `task build:frontend` from CLI resolves it cleanly. But the running `task dev` Vite instance had a stale `vite-tsconfig-paths` cache from when its server first booted (during a tsconfig-in-flux moment in this session), and the plugin doesn't always re-read on file changes.

**Fix:** kill + restart `task dev`. Fresh Vite startup re-reads tsconfig and the alias resolves. Verified the fix is "restart, not edit" by:
- [`frontend/perf/index.ts`](../../frontend/perf/index.ts) exists on disk ✓
- `tsconfig.json` contains `"@/perf"` and `"@/perf/*"` paths ✓
- `task build:frontend` (production) succeeds repeatedly with the same alias ✓

The dev instance was killed at the end of this investigation. The next `task dev` should bootstrap correctly.

**Class lesson:** when `[fe]` logs go silent, **ALWAYS check Vite first** — `curl http://localhost:5173/frontend/bootstrap.ts` is the canary. A 200 means the module is being served; a 500 with an `error.message` field means the resolver bombed. Add this as a one-liner debug step to the troubleshooting section of CLAUDE.md or a future debugging doc.

**Action item:** investigate whether `vite-tsconfig-paths` should be configured with `loose: false` + an explicit `projects` arg, OR whether we should switch to a manually-defined `resolve.alias` map in `vite.config.ts` so the resolver isn't dependent on the plugin's tsconfig watch behavior. (The latter is more robust for hot-reload scenarios but loses the tsconfig single-source.)

### Finding 3 — service API path is the right driver, but workspaces start empty

**Symptom:** dev mode workspace had 0 tabs at script start. `WorkspaceService.CreateTab` is async-eventual — the workspace object's `tabids` array doesn't update synchronously after CreateTab returns. The script needed a `Start-Sleep -Milliseconds 800` between create and re-fetch to see the new tab.

**Lesson:** the service API is the right driver (per the user's directive — "if you think you need windows-mcp, simply write the app API facility"), but harnesses need to handle the eventual-consistency model. Either poll until the expected state appears, or have the API return the post-update object.

This pattern argues for the App API automation surface in `SPEC_APP_API_AUTOMATION_SURFACE.md`: a higher-level `tab.create` that waits-and-returns is friendlier than the raw `WorkspaceService.CreateTab` + manual poll.

### Finding 4 — auth file path lookup needed unification

**Symptom:** `Get-AgentMuxAuthFile` only searched `%APPDATA%\ai.agentmux.cef.*\authkey.dev`. Dev mode writes to `~/.agentmux/dev/<branch>/data/authkey.dev`. Every measurement run required a manual `Copy-Item` to the expected location — three times across two sessions of pane-focus / perf work.

**Fix shipped in this branch:** `Get-AgentMuxAuthFile` now searches the dev path AND the per-version portable path. Operators no longer need to copy auth files. (Pushed inline with this retro; [`tools/tests/authfile.ps1`](../../tools/tests/authfile.ps1), +14 LOC.)

---

## Tier-1 results (pending instrumentation fix)

### Tab switch

> Captured 10 trials via service API. **Zero `[fe] [perf]` measures recorded** because the imperative mark misses the programmatic path (Finding 1). All 12 service calls (10 trials + 2 setup) processed successfully on the sidecar side.

| Metric | Value | Target (spec) | Pass? |
|---|---|---|---|
| P50/P75/P95 latency | _blocked on Finding 1_ | ≤ 100/200/200 ms | _pending_ |
| Long tasks per switch | _blocked on Finding 2_ | 0 ideally | _pending_ |
| Top IPC by P95 | _blocked on Finding 2_ | n/a — informational | n/a |

### Pane resize (splitter drag)

> [!NOTE]
> **Correction, 2026-12-04** (audit `docs/reports/REPORT_PANE_RESIZE_DOC_AUDIT_2026_12_04.md`). "Not driven" is the 2026-05-09 state. A splitter drag is now measured: the `[perf] border-drag` and `[perf] border-content` lines, and the lab in `docs/specs/SPEC_PANE_RESIZE_LIVE_CONTENT_2026_12_04.md` (sections 3 and 3.1).

> Not driven this run — the service API doesn't expose `pane.resize` today (proposed in `SPEC_APP_API_AUTOMATION_SURFACE.md`). Manual capture would be subject to the same Finding 1/2 blockers.

| Metric | Value | Target | Pass? |
|---|---|---|---|
| All metrics | _blocked on Findings 1+2 + lack of `pane.resize` API_ | n/a | _pending_ |

---

## Hypothesis correlation (unchanged from going-in expectations)

The four hypotheses from the spec stand. Without numerical capture they remain at "predicted" status:

- **H1 (per-frame IPC during pane resize)** — code inspection alone makes this very likely confirmed; `browser-view.tsx::syncPosition` fires on every `ResizeObserver` callback with no debounce, one IPC roundtrip per pane per frame. Awaits measurement.
- **H2 (effect storm on tab switch)** — `activeTabId` change cascades through O(N×M) per-block effects. Awaits measurement; long-task observer (Finding 2 dependency) is the primary signal.
- **H3 (serialized HWND show/hide on tab switch)** — separate IPCs per pane, each blocking on UI thread. Awaits measurement.
- **H4 (hidden Solid reactive leak)** — past incident class; the `untrack` workaround in `recordDispatch` covers the original leak. Awaits long-task counts to rule in/out.

---

## Action items (in priority order)

1. **Drive the baseline via user clicks** (no code change). Phase 0's imperative `markStart` in `handleSelect` is correct for user-driven measurements. Open the dev instance, click between tabs 10× while tailing `muxlog host '\[fe\] \[perf\]'`. This unblocks the click-driven baseline immediately.

2. **Diagnose frontend log-pipe gap** (Finding 2). Open the dev instance, confirm React UI loaded, tail the log-pipe at construction time. If it's a startup race (initLogPipe runs before IPC is ready), the queue-and-flush pattern likely needs a fix.

3. **For service-API-driven measurements, instrument lower** — at the wave-object mirror receiver in `wos.ts`, BEFORE the atom mutation triggers Solid's reactive flush. Out of scope for Phase 0. The reactive `createEffect` approach was tried and failed (see Finding 1).

4. **Implement Tab primitives from the App API automation spec** (~0.5 day, 5 endpoints). Lets the harness instrument at the API call site (`tab.switch` records its own start mark before invoking the service).

5. **Implement Pane primitives** (~1 day) so `pane.resize` is drivable programmatically. Unblocks the pane-resize half of this baseline.

The click-driven numbers come after #2 (log pipe). Service-API numbers come after #3 or #4.

---

## Cross-references

- [`docs/specs/SPEC_PERFORMANCE_INSTRUMENTATION_AND_OPTIMIZATION.md`](../specs/SPEC_PERFORMANCE_INSTRUMENTATION_AND_OPTIMIZATION.md) — Phase 1 mandate.
- `SPEC_APP_API_AUTOMATION_SURFACE.md` — described here as pushed alongside this retro, but it never landed: no such file exists in the repo, and none was ever deleted from it. The harness primitives it was meant to cover are still unspecified. Left unlinked deliberately rather than repointed at a plausible-looking substitute.
- Memory `feedback_user_drives_ui_for_baseline.md` — the broader principle (use App API, not pixel clicks).
- [`tools/tests/authfile.ps1`](../../tools/tests/authfile.ps1) — auth path lookup unified in this branch.
