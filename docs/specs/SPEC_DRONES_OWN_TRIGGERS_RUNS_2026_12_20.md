# Spec: Drones own "When to run"; Jobs becomes Runs; prompt-only jobs become one-step drones

**Status:** active — build #50787 in progress: trigger storage, scheduler sync, migration and payload schema (#10822); Schedule and Drone on triggers, the Runs pane and redirects follow.
**Author:** Sevi. **Date:** 2026-12-20. **Tasks:** Spec #50786; build #50787.
**Written against:** `origin/main` `c43533f62336e49d61913ea8fa8a4ac166b9a429`, by reading the code and the docs; nothing was run.
**Changes:** supersedes the job/drone split in `SPEC_JOBS_AND_TEMPLATES_2026_10_24.md` (the Jobs model and UI), the trigger ownership in `SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11.md` (a job owned the trigger and the drone was its action), and sections 3.1–3.2, 5, 9 and 10 of `SPEC_FOLD_JOBS_INTO_THE_DRONE_PANE_2026_12_18.md` (the Drone pane's tabs become **Drones** first and **Runs** second, and there is no job editor or new-job flow any more). The approved build updates those specs' change notes when it ships.
**Neighbours:** `SPEC_FOLD_JOBS_INTO_THE_DRONE_PANE_2026_12_18.md` (the one Drone pane and its sections), `SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11.md` (trigger kinds, event sources, caps and catch-up), `SPEC_DRONE_AGENT_FIRST_2026_12_05.md` (the builder and cards), `SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md` (places, aliases and the registry), and tasks #50781 (Drone icons and square tiles) and #50784/#50785 (Factory MuxAPI, templates and first run).

## 1. Requirement

One word per idea: a **drone** is what runs (its steps and what starts it), and a **run** is one time a drone ran.

- **A drone owns when it runs.** Its triggers — by hand, schedule, webhook, file change, poll, app event (all the trigger kinds that exist today) — are part of the drone (its **When to run**), edited in the drone, saved with it, and copied with a copied, versioned or templated drone (factories included).
- **A run is one execution of a drone.** The Drone pane's tabs are **Drones** first (the cards, editor and graph; the default) and **Runs** second: the history of runs (when, what started it, how long, the result, the cost), with each drone's next run at the top. Each run opens into its drone and that run's steps. (Decided: the drone is the first tab and Runs the second; deep links and the default tab follow this order.)
- **Everything that runs by itself is a drone.** A job that only sends a prompt to an agent on a timer (and one that files a task or starts a worker) becomes a **one-step drone** — for example "send this prompt to agent X" — instead of being a separate kind of thing. **Decided: the word "job" is dropped entirely.** No product UI, user documentation, MuxAPI description or answer, deep-link label, notification, error or other visible or agent-facing surface calls any of this a job. Internal storage and code identifiers that must stay for compatibility are never shown.
- **Nothing is lost on upgrade.** Existing jobs' triggers move into their drones' triggers, or those jobs become one-step drones, automatically. Run history is kept. Saved panes and the bare Drone link (`agentmux://drone`) land on **Drones** (the first tab), with Runs one click away; links to a job or a run (`agentmux://drone/jobs`, `agentmux://drone/job/<id>`, `agentmux://drone/runs`, `agentmux://drone/run/<id>`) still open Runs.
- **MuxAPI keeps working.** `Schedule` and `Drone` keep their names and every existing call keeps its meaning; whether `Schedule create` makes a one-step drone under the hood, and what `Schedule list`/`history` show, is settled in section 6. Renaming a tool is not done without the operator's answer to the open question.
- **Out of scope:** changing the node kinds or the canvas model, changing the cloud reporter protocol, and building the Factory MuxAPI or the Drone icon/tile work (tasks #50781, #50785); this spec says what they need from it.

## 2. What exists today

- **Jobs are stored separately from drones.** A job is a `JobDefinition` (trigger + action + policy + owner) in `db_jobs` (`crates/srv-core/src/backend/jobs/definition.rs`, `storage/cron.rs`). Its trigger is one of `cron`, `every`, `once`, `manual` or `event` (app event, file watch, local webhook, poll, expect); its action is `message`, `task`, `spawn` or `drone` (`drone_id`, optional `run_on`); it also carries policy (catch-up, caps, result task), `max_fires`, `max_age_secs`, outputs and secrets.
- **A drone is only a graph.** `db_drone_definitions` holds id, name, description, graph (nodes/edges), viewport and timestamps (`storage/drone_types.rs`, `storage/drone_store.rs`). The graph has no "when to run". The builder's Trigger card (`frontend/app/view/drone/drone-trigger-card.tsx`) lists the jobs whose action is that drone (read from `getdronepayloadschema`, `crates/srv/src/server/drone_payload.rs`) with an **Open job** button that jumps to the Jobs section; **By hand** is the bar's Run.
- **The Drone pane has two sections** (`frontend/app/view/drone/drone-sections.ts`): **Jobs** (default, the former Warden Jobs view: list of jobs, per-job history, editor, cloud reporters) and **Drones** (cards, templates, builder). All three kinds of rows are in Jobs: cron/agent jobs (`source: "cron"`), drone jobs (`source: "drone"`), and approved cloud jobs (`source: "cloud"`).
- **Two run histories exist.** Triggered runs write a row in the job ledger `db_job_runs` (job id/name, trigger, scheduled slot, state, outcome, summary, cost, links to a drone run); a drone run writes `db_drone_runs` and checkpoints. A drone run started from a job has a ledger row with its drone run id in `links`; a manual, agent-fired or replayed drone run has only the drone run. Runs start through the job scheduler (`crates/srv-core/src/backend/cron`, `crates/srv/src/server/job_actions.rs`), event sources (`backend/jobs/{app_events,file_watch,webhook_local,poll,expect}.rs`), remote execution (`drone_run_on.rs`) and `drone_handlers::start_job_drone_run`.
- **Job runs are what many places read:** jobs RPCs (`crates/srv/src/server/app_api/jobs.rs`), the Jobs view (`frontend/app/view/warden-jobs/`), `Schedule` (`crates/mcp/src/tools/{schedule_tool,cron}.rs`), `Drone`'s payload schema and `AppQuery` (`jobs`), job templates, cloud jobs (`job_cloud.rs`, `job_templates/cloud.rs`) and the Jobs deep link (`agentmux://drone/jobs`, `agentmux://drone/job/<id>`).
- **Session loops** (`Schedule create` with `every`) are not persisted jobs: they live in the agent session, keep no run history, cannot be paused, and are deleted with the session (`crates/mcp/src/tools/loops.rs`).

## 3. The model

### 3.1 A drone is its steps and its triggers

A drone definition gains **triggers** — the drone's **When to run**. Everything that is a job's trigger, policy and ownership today becomes a trigger of the drone that runs:

| On a trigger | What it carries |
|---|---|
| Identity | A stable trigger id, a name (defaults to the drone's name + kind, editable), `enabled` / paused state and paused reason |
| When | The existing trigger kinds: `cron` (expression + IANA time zone), `every` (interval), `once` (time), `event` (`source` = `app_event`, `file_watch`, `webhook_local`, `poll`, `expect`, with `filter`, `delay`, `max_per_hour`), and `manual` when a saved "By hand" entry carries a limit or policy |
| Policy | Catch-up (`skip`/`latest`), run/day caps, `max_fires`, `max_age_secs`, result policy, retry/timeout limits and any outputs/secrets the trigger kind already supports |
| Where | Optional "run on another computer" (`run_on` host or OS label), what used to be the drone action's `run_on` |
| Authorship | Owner and creator (agent UID or operator), last written by, as jobs carry them today |

Rules:

- **By hand is always there.** The builder's ▶ Run and the "By hand" row in **When to run** exist on every drone without a stored trigger. A stored `manual` trigger is shown with **By hand** only when it carries a constraint (caps, `max_fires`, `max_age_secs`, policy) that would otherwise be lost.
- **Triggers are saved with the drone.** Editing a trigger is editing the drone: the builder's Save persists steps and triggers together under the same revision guard; a stale revision refuses with the existing answer. Pause/resume/run-now of a single trigger are the only changes that do not bump the drone's graph revision (they are operational state, recorded as the acting agent, like Pause on a job today).
- **Copies, versions, exports and templates carry triggers.** Copying/duplicating a drone copies its triggers (disabled or as they are? see 3.1.1), restoring a version restores its triggers, export/import carries them, and a template's drones bring their triggers (this is what #50784's factory templates rely on). A copied drone's triggers keep their names but get new trigger ids.
- **Deleting a drone** stops and deletes its triggers with it (today a drone cannot be deleted while a job runs it; that guard goes away because the triggers are part of the drone). Runs already recorded stay in Runs.
- **Trigger validation** reuses the job definition's rules unchanged (minimum intervals, event filter limits, run_on shape, caps clamps); the validation answers name the trigger and field.

#### 3.1.1 Storage and wire shape

- Add a `triggers` field to the stored drone (`DroneDefinition`), defaulting to empty, serialized in the same way as `graph`. It is part of the drone's saved definition and version rows (`db_drone_versions`), not a graph node and not a visual canvas element: the trigger kinds are not node kinds, and a trigger has no position or edges.
- The existing drone write paths (`Drone create/update`, the builder save, template creation and copy) accept and return triggers. A caller that does not send `triggers` on an update keeps the stored triggers (so an old `Drone update` call does not wipe them); the builder always sends the list.
- **Trigger ids are stable and globally unique.** A trigger migrated from a job keeps that job's id. New trigger ids use the existing id generator style; the scheduler and RPC lookups resolve a trigger by id to its drone without scanning every drone where the store can index it (an index table or a column is an implementation choice; the build picks the cheaper one and tests the lookup).
- The drone payload schema (`getdronepayloadschema`) returns the drone's triggers instead of the jobs that point at it, with the same field descriptions the agent graphs read (section 3.2 of the real-world jobs spec). Existing payload keys stay: each trigger keeps `{{trigger.kind}}`, `{{trigger.run_id}}`, `{{trigger.scheduled_for_ms}}`, `{{trigger.fired_at_ms}}` and the event's fields, and `{{trigger.job}}` keeps its `{id, name}` shape (id = trigger id, name = trigger name) with `{{trigger.trigger}}` added as the preferred alias, so existing graphs do not break.

### 3.2 A run is one execution of a drone

- A **run** is one row a person sees in Runs: a drone's execution, or a trigger's skipped/missed slot, with:
  - **When:** started time (and scheduled slot for a schedule);
  - **What started it:** the trigger's name and kind (On a schedule, Webhook, File change, Poll, App event, Expect, By hand, Agent, Replay), with its icon (Deke's #50781 icon map keyed by trigger kind);
  - **Drone:** name and link to open it;
  - **How long:** start to end;
  - **Result:** running, done, failed, cancelled, waiting, needs attention, or skipped/missed with the existing reason;
  - **Cost:** from the run ledger when it reported one ("—" when none did), and the account/provider it ran on;
  - **Steps:** the run's step trace, opened from the run.
- **One read model, two stores.** Runs are assembled from `db_drone_runs` (all executions, including manual/agent/replay) and `db_job_runs` (the ledger rows: trigger, scheduled slot, skip/miss reasons, cost, links to the drone run). A triggered execution is one run, not two rows: the ledger row and its linked drone run are joined by the drone run id; a ledger row with no drone execution (skipped, missed, pending, failed before starting) is shown as a skipped/missed/failed entry of that trigger (it is not a step trace). Everything the job history shows today — Older runs paging, cost, summary, links, why a run was skipped or missed — stays visible in Runs.
- **Each run opens into its drone and the run's steps.** Selecting a run shows its step trace in the Drone pane's Drones section with that drone on the builder and the run's steps highlighted (reusing the existing `RunPanel`/`Drone run` view and the `Drone` tool's `run`), not a separate job history page. A run whose drone was deleted shows its recorded result and says the drone is gone; the graph is not resurrected.
- **Next runs at the top.** The top of Runs lists every drone with an enabled trigger: its name, the nearest next run (or "when an event arrives" for event-only triggers), and a link to the drone's When to run. This is the old "next run" column, now per drone (the builder's Trigger card and drone cards show the same next run).

### 3.3 One-step drones

A job whose action was just "do one thing" becomes a one-step drone with the trigger it had:

| Old job action | One-step drone's single step |
|---|---|
| `message` (prompt to agent X) | An **Agent** step for agent X with `task` = the prompt (it starts the agent and takes its answer as the old prompt job did); the agent is resolved into the existing agent step reference (`drone-agent-choices` mapping) |
| `task` (file a task) | A **Task** step with the same title, body, target and dedupe key |
| `spawn` (start a worker) | A **Spawn** step with the same leader, brief, model, account and `keep_worker` |

- The one-step drone keeps the job's name, owner/creator, trigger, policy, caps, template reference and params. Its graph is one node laid out on the canvas with no edges; it is edited, run and diagnosed like any other drone (schedule/runs/step output visible), and a person can add more steps to it later.
- "Prompt-only" here means every existing non-drone action (`message`, `task`, `spawn`), because the rule is that everything that runs by itself is a drone (open question 2 records the narrower reading).
- A one-step drone is named after the old job ("Send nightly summary to AgentY", or the job's name). The phrase "one-step drone" is a description, not a separate UI type: the card and builder show it as a drone with one step.

### 3.4 What "job" means afterwards

**Decided: the word "job" is dropped entirely from every visible and agent-facing surface.** The pane's second section is **Runs**, the first is **Drones**, a drone's triggers are **When to run**, and the word "run" names the history entries. Visible strings, deep-link labels, palette entries, page titles, menus, notifications, errors, tool descriptions and tool answers change; none says "job". Internal type names, database table names, stored RPC command names and saved shortcut ids may keep legacy names only where changing them would break stored data, saved keybindings or old aliases; they are implementation details and are never shown or advertised. `Schedule` and `Drone` tool names and action names stay (section 6); neither contains "job".

## 4. The Drone pane: Drones and Runs

### 4.1 Sections

The Drone pane keeps two sections (`drone-sections.ts`), reordered. **Decided: the drone (cards, editor and graph) is the first, default tab, and Runs is the second.**

| Section | Id | Label | Icon | When shown |
|---|---|---|---|---|
| First, **default** | `drones` | **Drones** | `diagram-project` | Opening the pane with no section, with an old/unknown section, or from any saved pane (including one last on the old Jobs tab) |
| Second | `runs` | **Runs** | `clock-counter-clockwise` or `list-checks` (icon set's runner/history mark) | After Drones |

- The pane's identity, view id, widget-bar entry and palette entry stay **Drone**; **Open Drone**, the widget-bar entry, `agentmux://drone` and every saved pane of the Drone pane open it on its default section, **Drones**. The Runs tab stays one click away, and the runs link (`agentmux://drone/runs`, plus old `/jobs` and `/job/<id>` links) opens Runs.
- Titles: on Drones, **Drones** or the open drone's name on the builder; on Runs, **Runs** (and **Runs · N failing** when any recent run is failing, keeping today's alert).
- The section row stays visible on both views and on the builder; zoom and inline-size container rules stay exactly as the fold spec decided (canvas keeps its own zoom; panels and headers follow pane/chrome zoom; no window modals).

### 4.2 The Runs section

- **Top strip — next runs:** one compact row per drone with an enabled trigger (name, trigger icon + next time, running/idle state, link to the drone's canvas/When to run). Drones with no triggers but a run history still appear in the list below; drones with no triggers and no runs are left to Drones.
- **History list:** newest-first runs across all drones, paged (the existing **Older runs** paging and page size). Columns/cells: When, Drone, Started by (trigger icon + name/kind, or By hand/Agent/Replay/Cloud), Took, Result, Cost, and the recent-run strip where it helps. Filters for one drone, result state and source (all / triggers / manual / cloud), remembered in pane meta or local state. The list includes cloud reporter runs with a Cloud mark and their existing reporter/grace/lost details, and keeps the cloud "Run now" link/note; cloud rows are not drones and do not get a drone link.
- **Failing and incidents:** failing runs still raise one alert per streak and count in the title; an incident link opens the Kanban task it filed as today.
- **Selecting a run** opens its detail in this section: trigger, scheduled slot, timing, result, reason, cost, account, summary, links (transcript/task/PR), missed/skipped reason, and a **steps** view rendered from the drone run through the existing run-step components. Opening a run's drone switches the same pane to Drones on that drone with this run selected in the run panel (no second pane).
- **Run now** stays available: on a drone (its By hand entry / builder ▶ Run) and per trigger where it has one (Runs top strip row and the trigger tile); a paused trigger cannot be run now (as today). **Pause all** lives at the top of Runs (a single pause-all switch over every trigger; **Resume all**), and its paused banner, since when and dropped-events notice stay. The button labels say runs/triggers, not jobs.
- What used to be the Jobs toolbar becomes: **Pause all runs**/**Resume all runs**, **Cloud reporters**, and no **New job** button (new automations are made as drones: **Make a drone** in Drones, a drone template, or by an agent through MuxAPI).

### 4.3 The Drones section and the builder's When to run

- The Drones section keeps the cards, filters, templates, blank builder, approvals and canvas unchanged, except the Trigger card becomes the editable **When to run**:
  - **By hand** row with ▶ Run (as today).
  - One tile/row per stored trigger with the kind icon (Deke's #50781 icon key per kind), name, next run, enabled/paused state, and actions: **Edit** (trigger editor inline in the builder), **Run now**, **Pause**/**Resume**, **Delete**. No **Open job** button.
  - **Add trigger** (all existing kinds: schedule, webhook, file change, poll, app event, watch/expect) with the fields, policy, caps and time zone the job editor had for the trigger and policy; event triggers keep their filter, delay and rate limit.
  - **Agents that may fire it** stays, now guarding triggers as well as manual fires.
  - Event trigger filters and payload references keep working in node references (`{{trigger.*}}`), and the payload schema the canvas receives lists the drone's triggers.
- The old job editor, job history panel, job templates picker and job-specific confirmations are removed. Their fields move into the trigger editor, except the action fields, which are nodes (or the one-step drone's single node). Existing job templates become drone templates that make a one-step drone with a trigger (the template's action becomes its single step); the Drone templates picker lists them beside the existing drone templates.
- The one-step drone's canvas is an ordinary drone with one step; no special mode, though its card may show the step kind as its summary.
- **Cloud reporters panel** (approve, forget, pin reporters, grace/lost settings) stays reachable from Runs; its wording says reporters/cloud runs, not cloud jobs.

### 4.4 Removed and kept names

- Remove the Jobs view's visible "Jobs" labels, titles, help text, empty states, toasts, menu entries and i18n values; the job editor's action choices; **New job**; **Open job**; and the Jobs palette entry's label (**Open Jobs** becomes **Open Runs**). No visible or agent-facing string says "job" (section 3.4).
- Keep the command id `open:jobs`, the `open:jobs` shortcut and existing keybindings as internal aliases to opening the Drone pane on Runs (so saved keybindings do not break), while the visible label is **Open Runs**. **Open Drone** opens the pane's default section, Drones.
- Keep `Pane open` and widget opens naming `warden` or the `drone` section `jobs` working through the mappings in section 5.

## 5. Migration, redirects and links

Everything here is idempotent and runs once from a Channel-scope migration (next id after `m0055`) plus the frontend/srv section mappings; verify finds no leftover.

### 5.1 Existing jobs that run a drone

For every enabled or paused `db_jobs` row whose action is `drone`:

- Its trigger, policy, caps, `max_fires`, `max_age_secs`, `run_on`, owner/creator and template references become a trigger on that drone, keeping the job's **id** as the trigger id and the job's name as the trigger name.
- A `manual` trigger job becomes a manual trigger on the drone only when it carries a constraint (policy/caps/limits); otherwise the drone already has By hand and the job id maps to the drone's By hand history alias.
- The drone's existing trigger list keeps triggers it already has; ids are never duplicated (a repeat run changes nothing).
- If the drone is gone (a job pointing at a missing drone): keep a one-step/placeholder record so nothing is lost — the build converts it into a one-step drone with a note or keeps the trigger row for that missing drone id in the Runs view ("drone missing"), and never silently drops history (implementation picks the simpler of these and tests it; recommendation: keep the job row readable as a "drone not on this computer" run history entry rather than invent a graph).

### 5.2 Existing jobs that do not run a drone

For every `db_jobs` row whose action is `message`, `task` or `spawn`:

- Create a one-step drone with the mapping in 3.3, named after the job, preserving owner/creator, template/params, and give it one trigger with the job's id, trigger kind, schedule/event fields, policy, caps, `max_fires`, `max_age_secs`, `catch_up` and enabled/paused state. Preserve `created_by`, `last_written_by` and `paused_reason` so the author checks and the "owner retired/deleted" pause behavior keep working.
- The `Schedule` tool and any old RPC id keep working: the job's id is now the trigger id (and the drone has a new id). A lookup by old job id finds the trigger on the one-step drone.

### 5.3 Cloud jobs and loops

- **Cloud jobs** (`source: "cloud"`, approved cloud templates) have no local graph and do not become drones: they stay approved cloud reporters (section 6.3 naming: "Cloud reporters"), and their runs stay in the run ledger and show in Runs with a Cloud mark. No history is lost, no fake drone is invented. (Open question 4.)
- **Session loops** are not persisted and are untouched; `Schedule` with `every` keeps its meaning (open question 3).

### 5.4 Run history kept

- Ledger rows (`db_job_runs` and event input rows) stay; the migration adds the trigger id / drone id links it needs (or a mapping table `old_job_id → trigger_id, drone_id`) so old rows appear under the owning drone and trigger. Do not rewrite historical run ids.
- `db_drone_runs` rows are unchanged; manual/agent runs are shown in Runs from there.
- Existing run ids, links (transcript, task, PR), costs, summaries, missed/skipped reason strings and incident links remain exactly as stored.
- Queries for Runs deduplicate: one ledger row and its linked drone run are one run (join by the ledger's drone run link, not by time).

### 5.5 Saved panes, meta, pins and layouts

| Old thing | What it does now |
|---|---|
| Block meta / session snapshot `drone:section: "jobs"`, or no `drone:section` (the old default was Jobs) | Saved panes land on the new default: `drone:section: "drones"` (or the section key dropped, which defaults to Drones); the Runs tab stays beside it, so a runs link is one click away. A pane that explicitly saved `drones` is unchanged |
| `drone:job: <id>` one-shot meta | A runs link: it opens Runs with the run history for that old job/trigger id (or the trigger's drone) selected and clears; an unknown id shows the existing notice and keeps the list |
| `widget:pinned` entry for `warden`/`jobs` or section key `section@drone-jobs` | Lands on the Drone pane's default, Drones (the Runs tab beside it); existing `section@drone-jobs` entry keeps its key and resolves to Drones |
| `widgets.json` entry with section `jobs` | `resolve_section` and `movedMeta` map `drone/jobs` to the Drone pane's default, Drones (add to `MOVED_SECTIONS`, `resolve_section`, `sectionProblem` wording); a Drone entry with no section resolves to Drones too |
| Saved layout files with the Drone pane's `jobs` section or no section | `layout_file.rs` maps `jobs` (and the old no-section default) to Drones on import; an explicit `drones` stays Drones |
| Floating pane label `Jobs` | Removed; pane name is Drone |
| Palette **Open Jobs** / command `open:jobs` | Label **Open Runs**; same command id, opens Runs (the kept runs link). **Open Drone** opens Drones (default) |
| Widget/SDK/types | `drone:section` type becomes `"drones" \| "runs"`; old `"jobs"` accepted on read and mapped to the default Drones; update `frontend/types/srv-types.d.ts` and `sdk/widget-sdk/v1.d.ts` |

### 5.6 Deep links

- The canonical section links are `agentmux://drone/drones` (Drones, first) and `agentmux://drone/runs` (Runs, second). `agentmux://drone` opens the pane's default section, **Drones**, following the new tab order, and every saved pane also lands on Drones.
- The runs link is kept: `agentmux://drone/runs` opens Runs, and `agentmux://drone/jobs`, `agentmux://jobs`, `agentmux://warden` are written-form aliases of `/runs` (not in the docs, like the `warden` aliases were).
- The `job` place becomes `run` (or keeps `job` as an alias): `agentmux://drone/run/<run>` opens Runs with that run selected and its drone open on the builder at that run. `agentmux://drone/job/<id>` resolves the old id through the migration mapping to its run list (trigger id/drone) rather than 404ing.
- Registry (`destinations.json`), labels, `gen-deeplinks.mjs` outputs (`registry.generated.ts`, `registry.rs`, `docs/deep-links.md`), `destination-meta.ts` and the deep-link/parse/place-name/coverage tests update together (including tests that `agentmux://drone` plans section `drones` and `agentmux://drone/runs` plans `runs`). No link is dropped without an alias.

## 6. MuxAPI

### 6.1 `Schedule`

The tool name and its actions (`create`, `list`, `pause`, `resume`, `delete`, `history`, `run_now`, `report`) stay exactly as they are. Existing calls keep their meaning.

- **`create` with `drone_id` + `cron` or `event`** creates a trigger on that drone (stored with it) and returns the trigger id. No separate job row. `name` is the trigger name. Its answer says the trigger was added to the drone and when it next runs. Pause/resume/delete/run_now by that id act on the trigger; deleting it removes it from the drone (and its history stays in Runs).
- **`create` with `prompt` + `to` (and `cron`, or the other persistent options)** creates a **one-step drone** ("send this prompt to agent X") with a trigger, under the hood, and returns the same kind of id as today (the trigger id; the drone id is returned in the answer too). `create` with `task`/`spawn` style parameters, where the tool accepts them, does the same with a Task/Spawn one-step drone. The old job id is now the trigger id, so callers that stored it keep using it for pause/resume/delete/history/run_now.
- **`create` with `every`** stays a session loop (it is not a persisted thing, has no Drone pane history and ends with the session), as today; see open question 3.
- **`list`** shows schedules as the drone/trigger they are: each entry has its id (trigger id), name, drone name/id, when it runs, next run and state; one-step drones appear as ordinary drones. The output words say "drone"/"trigger"/"schedule"/"run", not "job" (tool names unchanged).
- **`history`** returns the runs of that schedule: the drone's runs started by that trigger (or the one-step drone's runs), newest first, with the same fields callers get today (run id, status/outcome, summary, cost, links, scheduled slot). For a trigger on a multi-trigger drone, history is filtered to that trigger; the full history is in Runs.
- **`run_now`** starts the same run as clicking the trigger's Run now (and for a one-step drone, the same prompt to the same agent); **`report`** still records a reported outcome for the run id the server gave.
- **No tool or action rename** happens in this build. Open question 5 asks whether the operator wants `Schedule` renamed or folded into `Drone` later.

### 6.2 `Drone`

Tool name and actions stay. Changes:

- `create`/`update` accept `triggers` (the full list, validated) and return them in `get`; an update that omits `triggers` leaves them as they are. Drone `get` shows each trigger's id, kind, state and next run, and `list` can summarize when a drone runs. `validate` checks triggers with the same rules and reports their problems under the trigger field.
- `runs` lists the drone's runs (triggered, manual, agent, replay) with what started each one and the step trace link, as Runs shows them; `run` is unchanged for steps. `rerun_step`, `replay`, `cancel`, `resume`, `skip` keep their behavior.
- `delete` no longer refuses because a job runs the drone: it removes the drone and its triggers together (a drone with a run in flight still refuses as today). The answer names the triggers that were removed.
- `fire` (by an agent or a person) stays manual, not a trigger; its runs show Started by Agent/By hand.
- Drone templates and `templates` action carry triggers (section 3.1); creating from a template brings them along.
- `Drone`'s tool description loses the "a job that runs a drone is made with Schedule" wording and says triggers are part of the drone (Schedule still works for schedules).

### 6.3 Other agent surfaces

- `AppQuery`'s `jobs` query (recent job runs) is shown and described as **`runs`** and reads the unified Runs list (recent runs with drone, trigger/source, result, cost, links). The old `jobs` value keeps working silently as a legacy alias for existing agent calls, but the schema/description advertises `runs` only and never says "job".
- `Pane open` deep links follow section 5.6; `agentmux://drone`, `agentmux://drone/runs` and `run/<id>` are in the registry so agents can open Drones or Runs and a run.
- Any MuxAPI tool text, system prompt or AgentMux docs that says "job" for this concept is updated to drone/trigger/run (the word is dropped entirely from agent-facing text), while action/parameter names stay unless the operator approves a rename (open question 5).

## 7. Interplay

### 7.1 Drone icons and square tiles (Deke, #50781)

- The icon-per-kind work is exactly what the new model needs: one icon per trigger kind, used in **When to run**, the **Runs** top strip and history ("Started by"), the canvas trigger node, and run detail. Keep the same icon keyed by trigger kind everywhere.
- The square tiles become the drone's own **When to run** triggers, not rows pointing at jobs: a tile edits that trigger inline or opens the trigger editor, shows next run and paused state, and its actions include Run now / Pause / Delete and an **Add trigger** tile. There is no **Open job** action.
- Deke should coordinate on the tile API and rebase/copy on the trigger model: his task text already says jobs become tiles; this spec changes what a tile opens (the trigger, not a Jobs-pane row) and adds Add/Edit/Delete. The look check (Maricon on Linux, Tilda on macOS) still covers the tiles on the Drone builder and Runs.

### 7.2 Factory MuxAPI and templates (Deke, #50784/#50785)

- Factory templates contain drone definitions; because triggers are saved with the drone, a factory created from a template brings its drones' triggers along automatically. A factory template author can specify triggers (schedule, webhook, event) on each drone in the template, and the Factory tool's create/change summary lists them (drone names, trigger kinds and next runs) in the same "what was made and can be undone" card.
- Changing a factory template later (re-applying it, updating a factory) uses the same drone/trigger rules: triggers a person changed are not silently overwritten, and an undo restores the previous triggers along with the graph.
- The Factory tool's read line may include each staffed drone's next run and paused/last-run state, read from the same Runs/drone state; it needs no separate job API. Cloud reporters remain outside factories (they are not drones).
- Nothing in the Factory MuxAPI needs to create or read a "job" object; the build's API should expose drones with triggers and runs only.

### 7.3 Cloud reporters

- Cloud templates are approved per reporter as today; they are listed in the Cloud reporters panel and their reported runs and misses appear in Runs with a Cloud mark. The protocol, signature check, event ids, watchdog and approvals are unchanged. Only the visible wording and the "job" vocabulary in their UI/API text change.

## 8. Open questions and recommended answers

(Item 1 is the operator's own decision and is not open. The other operator decision — the word "job" is dropped entirely — is fixed in sections 1, 3.4 and the surfaces above. Items 2–10 are the open questions with recommendations, approved as written.)

1. **First tab and default section (decided, not open).** **Drones** — the cards, editor and graph — is the first tab and the default; **Runs** is the second tab. `agentmux://drone` and every saved pane of the Drone pane land on **Drones**, and the runs link (`agentmux://drone/runs`, plus the old `/jobs` and `/job/<id>` aliases) opens Runs.
2. **Do Task-only and Spawn-only jobs become one-step drones too, or only prompt-only ones?**
   **Recommend all three (`message`, `task`, `spawn`).** "Everything that runs by itself is a drone"; leaving two other non-drone kinds would keep a second UI for them. The one-step drone uses the existing Task/Spawn node, so it loses no capability.
3. **Session loops (`Schedule create` with `every`).** Make them one-step drones too, or keep them as session-scoped loops?
   **Recommend keeping session loops as they are** (not persisted, not in the Drone pane, end with the session). Turning them into drones would change their lifetime and persistence, which breaks "an existing call keeps its meaning". They are agent-session conveniences, not things the Drone pane manages; `Schedule list` keeps its "loops (this session)" section.
4. **Cloud jobs.** Represent them as drones, or keep them as cloud reporters under Runs?
   **Recommend keeping them as cloud reporters** with their runs in Runs and a Cloud mark. They have no local steps to open in a drone, their protocol is external, and wrapping them in an empty drone would be a lie. The word "job" is still dropped entirely (Cloud reporters / cloud run).
5. **Tool names.** Rename `Schedule` or fold it into `Drone` now that a drone owns its triggers, or keep both tools?
   **Recommend keeping `Schedule` and `Drone` unchanged in this build** (as the task says, ask before renaming). Agents have saved calls and prompts that name them; a later rename can be proposed with aliases once the model has settled. `AppQuery`'s old `jobs` value stays only as a silent legacy alias; the documented value is `runs`.
6. **Where trigger edits live.** Only in the builder's When to run, or also a quick-edit from Runs (top strip / history)?
   **Recommend editing in the builder's When to run** (the drone is the one place its definition is saved and validated), with Runs linking to it and offering only Run now / Pause / Resume. Pause/Resume and Run now are operational and do not require opening the graph.
7. **Copying a drone's triggers.** Should a copy start with its triggers enabled?
   **Recommend copying triggers disabled by default for an operator's duplicate** (to avoid two drones firing on the same schedule by accident), with a visible "copy (paused)" state and one click to enable; **template/factory instantiation copies them enabled** as the template defines (a factory's schedules are meant to run), and the template's preview lists the triggers. If the operator prefers copies enabled too, it is a one-line change.
8. **Runs for skipped/missed slots.** Keep them as entries in Runs or hide them under the trigger?
   **Recommend showing them in Runs** as skipped/missed entries with the existing reason and a link to the trigger (not as executions with a step trace), so the history has nothing missing and the failing-streak alert works as today.
9. **What happens to a manual (`manual`) job's id and constraints on migration?**
   **Recommend keeping it as a `manual` trigger when it carries caps/policy/limits; otherwise folding it into the drone's By hand with the old id as an alias.** This keeps every constraint and makes By hand the one obvious control.
10. **Removing the word "job" from older specs.** The word is dropped entirely from every visible and agent-facing surface (decided); should the historical specs that describe the old model be rewritten, or only annotated?
    **Recommend adding a "Changes" note to the active specs and updating the user docs; leave historical specs' text as written** (repository rule: specs are records, the active one is amended). Docs pages describing the current product are rewritten to Drones/Runs and never say "job".

## 9. Build split (small PRs)

1. **srv-core: drone triggers and migration.** `DroneDefinition.triggers` storage/validation/versioning, trigger lookup by id, scheduler/event sources running triggers of drones, one-step drone conversion, cloud reporter leftovers, the DB migration with fixtures (idempotent, leftovers verify), ledger/drone-run joined read model, payload schema from triggers, tests for every trigger kind.
2. **srv/MuxAPI: Schedule and Drone on triggers.** `Schedule` create/list/history/pause/resume/delete/run_now routed to triggers and one-step drones; `Drone` create/update/get/validate/delete/runs with triggers; `AppQuery` runs alias; old id lookups; tests for every action and every old call shape.
3. **Drone pane: Runs section.** Runs list (top next-run strip, unified history, filters, paging, failing title), run detail + step trace opening into the drone, Cloud reporters panel, Pause all, Run now; remove the old Jobs manager view and JobEditor/JobHistory components; i18n/visible word sweep; render tests. Look check on macOS and Linux before merge.
4. **Drone pane: When to run editor.** Trigger card editing (all kinds, policy/caps/time zone/event filter), Add/Edit/Pause/Delete/Run now, copied-drone pause rule, templates as one-step drones; coordinate with Deke's #50781 tiles and reuse its kind icons/tiles.
5. **Redirects and links.** Section meta migration (`jobs → runs`), saved pane/pin/layout/widget mappings, command palette label and `open:jobs` alias, deep links (`runs`, `drones`, `run/<id>`, `jobs`/`job/<id>` aliases), generated deeplink files, SDK/srv types, frontend/Rust tests.
6. **Factory templates and triggers** (with Deke's #50785 work): template triggers, copy semantics, Factory tool read/create summary; may land in #50785's PRs if that is ready first.
7. **Docs** (agentmux-docs, separate repo, held until the release that ships the code is deployed, per that repo's rules).

Each PR carries a changeset; public-repo hygiene applies (no operator quotes in specs, PRs or docs).

## 10. Tests the build must add or update

- **Triggers:** create/update/get/validate a drone with each trigger kind (cron, every, once, manual with limits, event's five sources), policy/caps/catch-up, run_on; update without `triggers` keeps them; revision conflict; copy/version/restore/template/export include triggers; delete drone removes triggers and stops future fires; trigger id stable and unique.
- **Scheduler:** each trigger kind fires its drone; pause/resume per trigger and Pause all; run now; caps, over-cap, catch-up, missed/skipped slots, max_fires/max_age; event filters, delay, rate limit; owner retired/deleted pause behavior; run payload schema (`{{trigger.*}}`, including `trigger.job` compatibility).
- **One-step drones:** conversion of `message`, `task`, `spawn` jobs produces one node with the right kind and fields, resolved agent reference, preserved name/owner/policy/trigger; runs start the same agent/task/worker behavior as the old action; editing adds steps.
- **One read model:** triggered run joined with its ledger row appears once; skipped/missed ledger rows show as skipped/missed entries; manual/agent/replay runs appear; costs/summaries/links preserved; old job/trigger ids resolve to runs; paging and filters.
- **Migration:** fixtures for a drone with one or several jobs, a job with manual trigger, a `message`/`task`/`spawn` job, a disabled/paused job, an owner-retired job, a job whose drone is missing, cloud reporters, a loop; idempotent second run; no leftover job-driven scheduling; run history fixtures preserved; old ids resolve after migration.
- **UI:** Drone pane sections Drones (first, default) and Runs (second); Drone pane opens on Drones; title and failing count; next-run strip; Runs list/detail/steps; run opens its drone on the builder; When to run editor for each kind; Add/Edit/Pause/Delete/Run now; copied trigger paused; removed Jobs labels/controls; a visible-string sweep across UI, MuxAPI descriptions/answers, deep-link labels and errors for the word "job"; no window modals; zoom/size rules as before.
- **Redirects and links:** every saved pane (old `jobs` or no section) lands on Drones; mapping in meta, `MOVED_SECTIONS`, `resolve_section`, `sectionProblem`, `RETIRED_PINS`, `layout_file`, widget/SDK types; new pane/link opens Drones; palette labels and `open:jobs` (opens Runs); deep-link parse/format/plan/coverage tests (including `agentmux://drone` → Drones, `/runs` → Runs, old `agentmux://drone/jobs` / `agentmux://jobs` / `agentmux://drone/job/<id>` → Runs), generational check `gen-deeplinks.mjs --check`, Rust conformance tests.
- **MuxAPI:** every `Schedule` action against a trigger and a one-step drone; `Schedule create` with `drone_id`; old call shapes (idempotent ids); `Schedule list` and `history` wording/fields; `Schedule create` with `every` still a loop; `Drone` create/update/runs/delete with triggers; `AppQuery` advertises `runs` (and accepts the silent `jobs` alias); tool description tests and tool-schema checks; no tool answer or description says "job".
- **Cloud reporters:** approved cloud job stays a cloud reporter; its runs/misses appear in Runs with a Cloud mark; approve/forget/grace/lost flows unchanged apart from wording.

## 11. Docs (`agentmuxai/agentmux-docs`)

One docs PR held (`hold` label) until the release that carries the build is deployed, with its changeset:

- `jobs.md` is merged into `drone.md` (one page for drones, their When to run, runs and cloud reporters), or `jobs.md` becomes `runs.md` if the docs structure prefers two pages; the sidebar entry and every `/jobs/` link and anchor are updated (`drone.md`, `how-agents-work-together.md`, `pane-types.md`, `settings.md`, others found by `grep -n "/jobs/" src/content`). `node scripts/check-links.mjs` and `npm run build` pass.
- The model described in one place: a drone is what runs (steps + When to run), a run is one execution, everything that runs by itself is a drone, one-step drones for a single prompt/task/worker, triggers are edited and saved with the drone. The word "job" is gone entirely from current-product pages (including tool and menu wording); internal history specs in the agentmux repo keep their record with change notes.
- `deep-links.md` shows `agentmux://drone` (Drones, the default), `agentmux://drone/runs` and `agentmux://drone/run/<run>` (the old `/jobs` and `job/<id>` aliases are silent redirects, not documented); `main-menu.md` says **Open Drone** opens the Drone pane (on Drones) and **Open Runs** opens its Runs view; `pane-types.md` describes Drone with Drones as the first tab and Runs second; API pages for the `Schedule`/`Drone` tools describe the same behavior as section 6 (same tool names).
- The agentmux repo's generated `docs/deep-links.md`, `docs/specs/INDEX.md` entry and the active specs' change notes ship in the build PRs, not the docs PR.

## 12. Look checks

The Drone pane UI changes, so before the UI PRs merge each platform tester checks them on a build from current `origin/main` (macOS: Tilda/Clare; Linux: Maricon; Windows on the build host; look check results go in the PR):

1. The Drone pane opens on **Drones** (first tab); tabs read **Drones | Runs**; Runs (second tab) shows next runs at the top and the unified history below; a run opens its drone and steps; a triggered run's "Started by" matches the trigger kind/icon; skipped/missed entries read clearly.
2. A drone on the builder: **When to run** shows By hand and each trigger as a square tile/tile row with kind icon, next run and paused state; Add/Edit/Pause/Delete/Run now work; no **Open job**; the payload/reference hints match the trigger.
3. No visible or agent-facing "job" wording remains in the Drone pane, menus, palette (**Open Drone** opens Drones, **Open Runs** opens Runs), MuxAPI answers/descriptions, toasts, empty states, or cloud reporters wording; old links (`agentmux://drone/jobs`, `agentmux://jobs`, `agentmux://drone/job/<id>`) land on Runs, while `agentmux://drone` opens Drones.
4. Sizes: wide (≥1000 px), mid (~640 px) and thin (~320–440 px, down to 168/260 px) at 100% and 200% pane zoom; chrome zoom 100%/150%; the section row, next-run strip, runs list and trigger tiles do not clip or scroll sideways, and menus/popovers follow chrome zoom; canvas keeps its own zoom.
5. A saved pane or layout from before the change opens on Drones (not Runs), with the Runs tab beside it; an old job/run link opens Runs.
6. Themes: dark and light, both hosts — tiles, pills, status marks, selected run and warnings stay legible.

## 13. Out of scope

- Renaming or removing the `Schedule` or `Drone` MuxAPI tools (open question 5), or changing their existing argument names.
- New trigger kinds or new node kinds; a new canvas or visual trigger editor design beyond the When to run card/tiles.
- Building the Factory MuxAPI, factory templates or first-run offer (task #50785); building the Drone icon/tile work (task #50781) — this spec only states what they need from it.
- Changing the cloud reporter protocol, approval flow or signatures.
- Changing `Schedule` session loops into persistent drones (unless the operator answers otherwise on open question 3).
- Rewriting historical specs; only the active specs' change notes are updated.
