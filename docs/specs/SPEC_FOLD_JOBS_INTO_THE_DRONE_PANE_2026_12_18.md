# Spec: one Drone pane: Jobs move into it, and the separate Jobs pane goes away

**Status:** active — approved by the operator (relayed by AgentY, 2026-12-18), built under #50441.
**Date:** 2026-12-18
**Author:** Sevi@narko, for task #50440 (build: #50441)
**Written against:** `origin/main` 9218778b199e63cdd0f8120acc45e8d93672477a, by reading the code and the docs; nothing was run.
**Changes:** `SPEC_JOBS_AND_TEMPLATES_2026_10_24.md` (section 3.3, the Jobs tab: the pane becomes the Drone pane's Jobs section; its status line is updated in the build PR). The operator's wording, 2026-12-18 ~00:43Z in AgentY's pane: "merge jobs and drones, so there would just be a drone pane". This is their freeze exception.
**Neighbours:** `SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md` (places, sections, aliases, the registry), `SPEC_FOLD_REVIEWS_INTO_THE_KANBAN_2026_11_22.md` (the same kind of fold, done before), `SPEC_DRONE_AGENT_FIRST_2026_12_05.md` (the Drone pane's cards and builder), `SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md`, `docs/reports/REPORT_PANE_ZOOM_COVERAGE_2026_10_22.md`.

## 1. Requirement

There is one pane for everything that runs by itself: the **Drone** pane. The Jobs pane goes away as a pane of its own; its view is the Drone pane's first view. A person who has not learned the difference between the scheduler, a job and a drone can find all of it in one place: what runs by itself, the drone cards, and the drone builder.

Everything that runs by itself stays listed there, including jobs that run no drone (an agent job that messages an agent, files a task or starts a worker) and approved cloud jobs. They must not look like drones, and none may be lost. Every control the Jobs pane has today keeps working where it now lives: next run, the history, the cost, **Run now**, **Pause**, **Pause all**, **New job**, and the dry run.

Out of scope: making every job run a drone (after beta), and any change to the `Schedule` tool's API.

## 2. What exists today

### 2.1 The Jobs pane (the last of Warden)

- **A pane of its own, view id `warden`, with one section, `jobs`** (`frontend/app/view/warden/warden.tsx`, `warden-sections.ts`, `warden-model.ts`, `warden-view.tsx`, `warden-instance.tsx`). Warden was split before (`SPEC_WARDEN_SPLIT_INTO_VAULT_HISTORY_AUDIT_2026_10_28.md`): Vault, History and Audit became panes, Host went to the Swarm; only Jobs is left of it. Its manifest label, its one section's label and its title are all "Jobs" (`tower.panes.view.warden` = "Jobs" in `frontend/app/i18n/locales/en.json`), and its title reads "Jobs · N failing" when jobs fail.
- **Opened only from the command palette**: **Open Jobs** (`open:jobs`, `frontend/app/store/command-registry.ts`; `OPEN_COMMAND_FOR_VIEW.warden = "open:jobs"` in `palette-open-commands.ts`). It has no widget entry (`defwidget@warden` is not in `crates/srv-core/src/config/widgets.json`) and no `agentmux://` link: `crates/common/deeplinks/destinations.json` lists `warden` under `unlinked` ("Jobs only, reached through the drone view").
- **Its UI** (`frontend/app/view/warden-jobs/`): `WardenJobsManager` is the view: an opening line (`jobs.manager.about`: "Everything that runs by itself: scheduled jobs, Drone graphs that have run, and approved cloud jobs that report in. A schedule is read in its own time zone."), **New job**, **Cloud reporters**, **Pause all jobs** / **Resume all jobs**, then one row per job (name, a **Drone** pill only when `source === "drone"`, a **Cloud** pill and reporter state when `source === "cloud"`, owner, trigger and next run, last run, the recent-run strip, cost today and 7 days, state) and the selected job's history panel below (`JobHistory`: runs, **Run now**, **Pause**/**Resume**, **Delete**, **Edit**, **Clone**, **Dry run**, **Update to {version}**/**Review {version}**, **Open graph** for a drone job, **Open owner**). The editor (`JobEditor`), the update diff, the cloud reporters panel and template approval are inline panels in the pane. The list keeps every job: cron/agent jobs (`source: "cron"`), drone jobs (`source: "drone"`, one row per drone that has a job, id = the drone's id) and approved cloud jobs (`source: "cloud"`, id = the approved template's id).
- **State and RPCs** (no change needed): `JobsModel` follows `jobs.list`, `jobs.runs`, `jobs.get`, `jobs.dry_run`, `jobs.save`, `jobs.act` and `jobs.templates.*` / `jobs.reporters.*`, refreshed on `jobs:changed`/`cron_changed` and every 15 s while shown.
- **Pane plumbing**: it is a singleton (`warden` in widgets/singleton), with `paneZoom` (base 15) and `term:zoom` applied to `.warden-view`; `.warden-container` carries a named inline-size container so `job-editor.scss` answers `@container warden (max-width: 639px)`. `openWarden("jobs")` (`frontend/app/view/warden/open-warden.ts`) opens it; `openWarden("kanban")` opens the Kanban through the moved-sections table.

### 2.2 The Drone pane

- **View id `drone`, label "Drone"**, in the widget bar (**more**, or pinned), the palette (**Open Drone**, `open:drone`) and the deep links (`agentmux://drone`, `agentmux://drone/graph/<id>`). It is `defwidget@drone` with `singleton: true`; `drone.tsx` declares `aliases: ["workflows"]`, `icon: "diagram-project"`, `capabilities: { noPadding: true, paneZoom: { baseFontSize: 13 } }` and `members: ["liveTitle"]`.
- **Two screens in one view** (`frontend/app/view/drone/drone-view.tsx`, `drone-landing.tsx`, `drone-model.ts`): the **landing** (`screenAtom() === "cards"`): **My drones** cards (filter, sort, each opens that drone's canvas; each shows On/Off/Running/Needs you, last run, made by) and **Templates** cards plus **Blank** (a template is approved inline under its card, and **Make a drone** opens a settings form inline); and the **builder** (`screenAtom() === "canvas"`): the top bar (`drone-bar`: name, the block-type chips, **Back to drones**, **New**, **From a template…**, **Save**, **▶ Run**), the **Trigger** card (By hand ▶ Run; one row per job that runs this drone with its trigger kind and **Open job**; **Agents that may fire it**), approval cards, the canvas (which has its own zoom, 0.2–2.5, and is **not** scaled by pane zoom), and the **Runs** panel at the bottom (`RunPanel`).
- **The cross-links today cross panes**: the Trigger card's **Open job** calls `openWarden("jobs")` and opens the whole Jobs pane; the Jobs pane's **Open graph** calls `openDroneGraph(job.id)` and opens the Drone pane at that drone. There is no place to open one job.
- **Zoom**: `term:zoom` scales the landing, the bar, the Trigger card and the Runs panel; the graph keeps its own zoom (section 3 of the pane-zoom report).

### 2.3 Shared plumbing these two use

- **Sections**: a pane declares `sections: PaneSections` on its manifest, the selected section lives in block meta `<view>:section`, and `frontend/app/store/pane-sections.ts` maps old names through `MOVED_SECTIONS`, `MOVED_VIEWS` and `RETIRED_SECTIONS`. `crates/srv-core/src/backend/wconfig/types.rs` has the same tables (`resolve_section`); `crates/srv/src/server/widget_handlers.rs` writes `section@<view>-<section>` entries when a section is pinned; `frontend/app/window/action-widgets-config.ts` has `RETIRED_PINS` for pins whose pane was folded (media → editor, reviews → kanban).
- **Saved panes**: blocks in `db_block` and the client's session-restore snapshot (`session:last_topology`) carry `meta.view`. Earlier folds migrated them once in a Channel-scope migration: `m0044_warden_split.rs` and `m0053_history_into_audit.rs` (next id: 0055). Layout files (export/import) are translated in `crates/srv-core/src/backend/layout_file.rs` (`fold_moved_panes`, `pane_section_for`, `to_layout_view`), which already folds a saved Warden pane to the pane its section lives in.
- **Deep links**: `crates/common/deeplinks/destinations.json` is the registry; `node scripts/gen-deeplinks.mjs` writes `frontend/app/deeplinks/registry.generated.ts`, `crates/common/src/deeplinks/registry.rs` and the agentmux repo's `docs/deep-links.md` (and `--check` fails CI when they are stale). `frontend/app/deeplinks/destination-meta.ts` turns a place into the pane meta its openers use (`drone:open` today for the graph place); `frontend/app/deeplinks/open-view.ts` has `openSectionForPerson`, which opens a pane on a section or switches an open one to it. The `Pane` MCP tool's `open` takes a link or a view/place/params from the same registry.

### 2.4 The docs

`agentmuxai/agentmux-docs` has two pages, `src/content/docs/jobs.md` (the Jobs pane) and `src/content/docs/drone.md` (the Drone pane and everything a drone is), both in the sidebar (`astro.config.mjs`). Other pages link to `/jobs/` (`drone.md`, `how-agents-work-together.md`, `pane-types.md`, `settings.md`). The docs repo's own rules apply: alpha pages describe only the current release and never mention retired names (its `scripts/doc-references.deny` trips on `Warden`), a PR goes to `main` only when the release that deploys next contains the code (hold the PR until then), and every PR carries a changeset.

## 3. The Drone pane, with Jobs in it

### 3.1 Two sections: Jobs, then Drones

The Drone pane becomes a **sectioned pane** with two sections, declared on the Drone manifest (`drone.tsx`) and shown as a row of tabs at the top of the pane, the same `TabbedPane` pattern as Connectors and Mind: labels with icons when there is room, icons alone when the pane is narrow.

| Section | Id | Label | Icon | When shown |
|---|---|---|---|---|
| First, **default** | `jobs` | **Jobs** | `calendar-check` | When the pane opens with no section, and when `drone:section` is absent or unknown |
| Second | `drones` | **Drones** | `diagram-project` | After the Jobs tab |

The selected section lives in block meta under `drone:section` (the existing mechanism). The section row stays visible on both views and on the builder canvas, so Jobs is always one tab away and the cards are always one tab away from Jobs. The pane's identity stays "Drone": the widget bar entry, the palette entry **Open Drone** and the view id are unchanged.

**Tabs and titles.** On **Jobs** the tab/title reads **Jobs**, and **Jobs · N failing** when any job is failing (live, as the Jobs pane does today). On **Drones** it reads **Drones**; with a drone open on the builder it is that drone's name, as today.

**Zoom.** Two rules, both already the app's:
- **In-pane panels** — the job history, the editor (New/Edit/Clone), the dry run, the cloud reporters panel, the update diff, the template approval and settings forms — are drawn inside the Drone pane's zoom scope, so they scale with the pane's own zoom, the same `term:zoom` (`paneZoom`, base 13 px) that scales the Drone pane's bar, Trigger card, landing and Runs panel: Ctrl/Cmd +/−/0 and Ctrl+scroll over the pane content scale the whole Jobs view and its open panels together. The canvas keeps its own zoom and is never scaled by pane zoom. A saved Jobs pane's `term:zoom` is the same meta key, so its level carries over; the base text size becomes the Drone pane's 13 px. The Jobs view keeps a named inline-size container of its own so the editor's `@container` rule still answers at narrow widths.
- **Floating panels follow chrome zoom.** Any menu, dropdown or popover the view opens uses the shared `AnchoredPopover` (default `zoom: "chrome"`, so its body scales with `--zoomfactor` like the title bar and status bar panels) through `Menu`/`Select`; nothing is portalled to `body` at 1x or hand-positioned. The pane header and section row follow chrome zoom with every other pane header (`SPEC_BROWSER_PANE_NAV_BAR_RESPONSIVE_AND_CHROME_ZOOM_2026_10_14.md`, `REPORT_CHROME_ZOOM_POPOVERS_2026_10_02.md`).
- A dialog the view opens is a pane modal (next paragraph), inside the pane's own scope.

**No window modals.** Everything the Jobs view opens — the job editor (New/Edit/Clone), the update diff, the cloud reporters panel, the template approval and settings forms, the job history, the dry run result, and every confirmation (Delete, Forget reporter, Turn it on) — is drawn inside the Drone pane; a confirmation is a pane modal (`<Modal scope="pane">` / `createConfirm`), never a window modal and never `window.confirm`/`alert`/`prompt` (`SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md`).

### 3.2 The Jobs view (first view, the default)

It is today's jobs view, moved as it is, with the list unfiltered and the jobs model unchanged:

- **Opening line, one sentence for the naming**: replace the first sentence of `jobs.manager.about` with exactly:

  > **Everything that runs by itself is a job: a job is when it runs, a drone is what runs.**

  and keep the second sentence ("A schedule is read in its own time zone."). This is the one sentence in the pane that says what a job is and what a drone is (section 5).
- **Toolbar**: **New job**, **Cloud reporters**, **Pause all jobs** / **Resume all jobs** (the paused banner with since when and the dropped-events notice stay). **New job**'s **Start from** list still offers the ten job templates and the Drone templates: choosing a Drone template's **Make a drone** still makes the drone and opens it on the Drone pane's builder (the pane switches itself to **Drones**).
- **The list**: one row for **every** job — agent jobs (`source: "cron"`: Messages an agent, Files a task, Starts a worker), drone jobs (`source: "drone"`: the drone's own job row) and approved cloud jobs (`source: "cloud"`). The list is never restricted to jobs that run drones, and nothing may hide or drop the other kinds.
- **Kind marks so nothing looks like a drone that isn't**: a row shows what the job does in words, from a new read-only `action` field on `JobView` (the stored definition's action kind and its one name — agent, task, worker or drone; no change to the stored definition or to any write API): **Messages {agent}**, **Files a task**, **Starts a worker** or **Runs {drone}**. The **Drone** pill stays on a job whose action is a drone only; the **Cloud** pill, reporter line and pinned/not-pinned state stay on cloud jobs; a cloud job's row keeps the Cloud mark and not the Drone one. No row shows the Drone pill because it lives in the Drone pane.
- **Columns and controls unchanged**: Job (name, kind marks, owner, template update), Trigger (when it runs in words and the next run, or "when it reports" for a cloud job with no schedule), Last run, Recent, Cost (today / 7 days, or "—"), State. Clicking a row opens its history panel below it with everything it has today: runs paginated with **Older runs**, When/Run/Took/Summary/Cost/Account/Links, **Run now** (off while paused), **Pause**/**Resume**, **Delete**, **Edit**, **Clone**, **Dry run**, **Update to {version}**/**Review {version}**, **Open graph** on a drone job, **Open owner**, **Close**. Cloud jobs keep the reporter, grace and lost details and the cloud **Run now** link/note. Failing jobs still raise one alert per streak and count in the title.
- **Cross-links inside the pane**: **Open graph** on a drone job switches the same pane to **Drones** and opens that drone on the builder (`openDroneGraph`, which also sets `drone:section: "drones"`); it must not open a second Drone pane. The Trigger card's **Open job** in the builder switches the same pane to **Jobs** and opens that job's history (section 4); it is no longer a jump to a separate pane and no longer lands on the whole list.

### 3.3 The Drones view and the builder (second view)

Unchanged from today's Drone pane, inside the **Drones** section: **My drones** cards, **Templates** cards and **Blank**, the inline template approval and settings form, and the builder (top bar, Trigger card, approval cards, canvas, Runs panel). **Back to drones** returns to the **My drones** cards. The builder's own graph zoom, block chips and save/run behaviour are untouched.

One internal change: the builder's **Open job** button opens the job itself in this pane's Jobs view (`openDestination({ view: "drone", place: "job", values: { job: job.job_id } }, person)`), not `openWarden("jobs")`. With the job open the Jobs view scrolls it into view and opens its history panel.

## 4. Redirects, and the Warden leftovers

Every old way of reaching the Jobs pane reaches the Drone pane's Jobs section. None is an error and none opens a second Jobs pane.

| Old thing | What it does now |
|---|---|
| `open:jobs` command (keybindings saved against it) | Kept with the same id; opens the Drone pane on its Jobs section (an open Drone pane is brought forward and switched to Jobs; Shift+Enter opens a new pane). Uses `openSectionForPerson("drone", "jobs", "palette")` like `open:history` uses for Audit's Conversations. |
| Palette entry **Open Jobs** | Kept, visible in the Open category (so "jobs" finds it), same command, same destination: the Drone pane's Jobs view. `OPEN_COMMAND_FOR_VIEW.warden` is removed; `drone → open:drone` covers the Drone view in the coverage test. |
| Palette entry **Open Drone** (`open:drone`), the widget-bar **Drone** entry, `agentmux://drone` | Open the Drone pane on its default section, Jobs (section 5). |
| A saved pane in `db_block` or the session-restore snapshot with `view: "warden"` (with or without `warden:section: "jobs"`) | A new Channel-scope, idempotent migration (next id 0055, shaped like `m0054`/`m0053`): `meta.view = "drone"`, `drone:section = "jobs"`, drop `warden:section`, keep every other meta key (`term:zoom`, `frame:color`, …). Verified by fixtures and a leftover count. |
| `widget:pinned` in `settings.json` naming `warden` or `jobs` | `RETIRED_PINS` maps `warden → drone` and `jobs → drone` (the Drone pin opens Jobs, the default); the migration replaces those pins in place, once. `widget:hidden` needs nothing (a gone key hides nothing that exists). |
| A `widgets.json` entry naming `view: "warden"` with `section: "jobs"` or `warden:section: "jobs"` | `resolve_section` (srv) and `movedMeta` (frontend): `MOVED_SECTIONS` gains `("warden", "jobs", "drone")` in `crates/srv-core/src/backend/wconfig/types.rs` and `{ from: { view: "warden", section: "jobs" }, to: { view: "drone" } }` in `frontend/app/store/pane-sections.ts`; the entry resolves to view `drone` on Jobs (the default). Old `warden` entries still naming `vault`, `history`, `audit`, `host` or `kanban` keep resolving to their own panes exactly as today. Entries created by pinning now have the key `section@drone-jobs`; an existing `section@warden-jobs` entry keeps its key and opens the Drone pane on Jobs. `sectionProblem` through the alias tells a hand-written entry that still names the retired view `"warden" is now the drone pane: use "view": "drone"` in Settings ▸ Widgets. |
| A block or widget entry naming just `view: "warden"` (no section) | The Drone manifest gets `aliases: ["workflows", "warden"]` (how `history` and `workflows` were folded): `resolvePaneTabView("warden")` is `drone`, and with the default section Jobs it opens the Drone pane on Jobs. `pane-identity` treats it as the Drone pane's former id. |
| A saved layout file (`*.agentmux-layout.json`) with a Warden pane, or its Jobs pane | `layout_file.rs`: `fold_moved_panes` writes a saved `warden` pane with no section or `jobs` as view `drone` with `section: "jobs"`; `to_layout_view` writes a Drone pane's `drone:section` as `section`; `pane_section_for` maps an old file's `warden` kind with no section or `jobs` to `drone` on `jobs`. The other old Warden section mappings stay. A round trip of a file with a Jobs pane imports as the Drone pane on Jobs. |
| A floating pane named by the old view | `floater-chips.ts` drops the `warden: "Jobs"` label; the Drone pane keeps its name "Drone". |
| A `view: "warden"` request from a widget's `am.panes.open` or an agent's `Pane open` | `movedMeta` resolves it to `drone` (on Jobs); `panes.open("warden", {"warden:section": "jobs"})` opens the Drone pane on Jobs. |
| The Warden view and its code (`frontend/app/view/warden/`) | Removed: the manifest and registration (`block-registry.ts`), the sections list, the model, the instance, the view and `open-warden.ts` (its callers use the job and graph places; the incident links that called `openWarden("kanban")` open the Kanban through the resolver, `openDestination({ view: "kanban" })`). Its i18n key `tower.panes.view.warden` goes; the Jobs label becomes the Drone pane's `jobs` section label. |
| The `warden` entry in the deep-link registry's `unlinked` | Removed: `warden` is an alias of the Drone pane now (section 5), not an unlinked view. |
| The moved Jobs UI (`frontend/app/view/warden-jobs/`) | Becomes the Drone pane's Jobs section component (moving it under `frontend/app/view/drone/jobs/` is fine). Internal class and container names shared with Vault and Audit (`warden-manager-*`, `warden-shared/`, the `warden` container name) may stay or be renamed in one pass with Vault/Audit; no label, title, tool text, deep-link name or i18n **value** says Warden. |
| `sdk/widget-sdk/v1.d.ts` `PaneSections` and `frontend/types/srv-types.d.ts` meta | Replace `warden: "jobs"` with `drone: "jobs" | "drones"`; drop `"warden:section"`, add `"drone:section"?: "jobs" | "drones"` and `"drone:job"?: string | null`. |

## 5. Deep links to the Jobs view and to one job

The Drone view already has the registry entry and the `graph` place. It gains a section place and a job place, and keeps the graph place; `warden` is retired as an unlinked view.

| Link | Opens |
|---|---|
| `agentmux://drone` | The Drone pane, on its Jobs view (default section) |
| `agentmux://drone/jobs` | The Drone pane's **Jobs** view |
| `agentmux://drone/drones` | The Drone pane's **Drones** view (the cards) |
| `agentmux://drone/job/<job>` | The Drone pane's **Jobs** view with that one job open (its history), scrolled to and marked |
| `agentmux://drone/graph/<drone>` | Unchanged: the Drone pane's **Drones** view with that drone on the builder |

- **Places in `destinations.json`**: `drone` gains `{ id: "section", segments: [{ var: "section", kind: "enum", values: jobs, drones }], sections: true }` (the existing `sections: true` rule writes `drone:section` through `sectionMetaOf`), and `{ id: "job", segments: ["job", { var: "job", kind: "id" }] }`. The `graph` place stays as it is. The link grammar's `id` kind already accepts the ids jobs use: `JobView.id` — the cron job's id, a drone job's id (the drone's id, which the graph place already carries) and a cloud job's id (the approved template's id).
- **Aliases (other written forms)**: `["jobs"] → ["drone", "jobs"]`, `["job", "{job}"] → ["drone", "job", "{job}"]`, `["warden"] → ["drone", "jobs"]` and `["warden", "jobs"] → ["drone", "jobs"]`. The `warden` aliases are silent redirects for old habits and are not in the docs.
- **Meta**: `drone:section` names the section (existing mechanism); `drone:job` (string or null) is the one-shot job to open, read by the Jobs view and cleared once the job is selected, like `drone:open` today; a job id the list does not have shows a notice ("That job is not on this computer any more.") and leaves the list as it is. `destination-meta.ts` writes: for `section`, `sectionMetaOf("drone", section)`; for `job`, `drone:section: "jobs"` and `drone:job: <id>` (and claims the place's focus, as a Kanban task does); for `graph`, `drone:section: "drones"` and `drone:open: <id>`. `openDroneGraph()` in `frontend/app/view/drone/open-drone.ts` sets `drone:section: "drones"` with `drone:open` too.
- **Reusing an open pane**: a link for a Drone pane already open in the window is merged into it (section switched, job or graph opened); Ctrl/Cmd+click floats it, as for every place. An agent's `Pane open` with the link or with view `drone`, place `job`, params `{ job: "<id>" }` opens it in the agent's own tab without taking focus (no new API: the `Pane` tool already reads the registry). A widget's `am.panes.open("drone", …)` may name a section (`drone:section` is accepted once the Drone pane declares sections); opening one job from a widget is not part of this build.
- **Registry and docs**: change `destinations.json`, add the English labels (`deeplinks.places.drone.section.*`, `deeplinks.places.drone.job`, the `jobs`/`drones`/`job` names), run `node scripts/gen-deeplinks.mjs` (rewrites `registry.generated.ts`, `registry.rs` and `docs/deep-links.md`), and update the deep-link tests: `destination-meta.test.ts`, `parse.test.ts`, `place-names.test.ts`, `open.test.ts`, `coverage.test.ts` (no unlinked `warden`; every registered pane still has a destination), and the Rust conformance tests over the same JSON.

## 6. Docs (`agentmuxai/agentmux-docs`)

One docs PR, in the docs repo, held (`hold` label) until the release that carries the build is deployed, as that repo's rules require:

- **Merge `jobs.md` into `drone.md`** (do not keep two pages): the Jobs and Drones views become the first sections of `drone.md` — what runs by itself and the Jobs view (the list, one job, cloud jobs, creating and editing, event-triggered jobs, caps, failures), then the Drones view and the builder; delete `jobs.md`, remove its sidebar entry from `astro.config.mjs`, and change every `/jobs/` link and anchor in the docs (`drone.md`, `how-agents-work-together.md`, `pane-types.md`, `settings.md`, and any others `grep -n "/jobs/" src/content` finds) to the matching `drone.md` section. `node scripts/check-links.mjs` and `npm run build` pass.
- **The naming rule** in `drone.md`: "A job is when it runs; a drone is what runs." — and the rule for which to use:
  - An **agent job** (Message an agent, File a task, Start a worker) is one prompt, one task or one worker with the job's trigger, caps and policy.
  - A **drone** is for work of several steps with logic between them (conditions, loops, waits, approvals, several agents or API calls), for work that must run on another computer, or for a job started by an event. A drone starts nothing by itself: give it a job (or run it by hand).
- **Catch-up** in the jobs part of `drone.md`: a scheduled run is skipped when the agent it would wake isn't running (a missed run, "agent not running"), **unless** the job's catch-up is `latest`: then the missed run waits as pending and starts once when the agent is back (if the job's next fire time comes first, the waiting run is superseded). A slot missed while AgentMux was off is skipped as "AgentMux was off". The job editor's wording ("What to do if a run was missed (skip it, or run the latest one when the agent is back)") stays as the source.
- **Other pages**: `deep-links.md` gains the Drone rows (`agentmux://drone/jobs`, `agentmux://drone/job/<job>`, and `agentmux://jobs` / `agentmux://job/<job>` under "Other written forms"); `main-menu.md` says **Open Jobs** opens the Drone pane's Jobs view and fixes **Open Drone (Workflows)** to **Open Drone**; `pane-types.md`'s Drone section describes the pane opening on Jobs with the Drones tab and links to `/drone/` instead of `/jobs/`; `how-agents-work-together.md` and `settings.md` link to the new place. No page says "Warden" (the docs deny list already fails on it); pages describe only the current release.
- The agentmux repo's generated `docs/deep-links.md` changes in the build PR (from `gen-deeplinks.mjs`), not in the docs PR. The docs PR adds its changeset and follows the docs repo's weekly-drift and alpha rules.

## 7. Look checks on macOS and Linux

The build's UI PR changes how the Drone pane looks, so before it merges it gets the look check on both other hosts (the workspace rule), while the build host checks Windows:

- **macOS — starpower**: Clare (platform tester), with Masty or Maop when she is busy.
- **Linux — charlie**: Maricon (platform tester), with Opaz or Parlo when he is busy.
- Send each host one message over the LAN with the branch and commit built from current `origin/main`, what to look at, the sizes, zooms and themes, and where to report (the PR, before merge).

What to look at, on each host:

1. Open the Drone pane (widget bar, palette, `agentmux://drone`): it opens on **Jobs**; the section row reads **Jobs | Drones**; the naming sentence is there; all three kinds of job are in the list and each says what it does (no **Drone** pill on an agent-only or cloud job).
2. Click a drone job's **Open graph**: the same pane switches to **Drones** with the drone on the canvas; **Back to drones** returns to the cards; the Trigger card's **Open job** switches back to **Jobs** with that job open (scrolls to it and opens its history).
3. A job selected: runs, **Run now**, **Pause**, **Pause all**, **New job** (editor), **Clone**, **Dry run**, **Cloud reporters**, template approval/settings, and the confirmations (Delete, Forget) are all panels in the pane — no window modal, no separate window.
4. **Zoom**: at 100% and 150% pane zoom (Ctrl/Cmd +/− and Ctrl+scroll over the pane content), the Jobs view, the history, the editor, the dry run and the reporter panel scale together with the pane's bar and landing; the graph canvas is not scaled by pane zoom and keeps its own zoom. At chrome zoom 100% and 150% (Ctrl+scroll over the header), the pane header and section row scale with every other pane header, and any menu or dropdown the view opens scales with chrome zoom too — none stays at 1x.
5. **Sizes**: at a wide pane (≥1000 px), mid (~640 px) and a thin pane (~320–440 px, and below 360 px): the job table and row controls do not clip or scroll sideways, the section row collapses to icons when narrow, the editor's narrow layout applies (`@container` at 639 px), nothing spills over a neighbour.
6. **Themes**: dark and light (the two hosts' default themes) — pills, the **Drone**/**Cloud** marks, the selected row, the recent-run strip and the error/warning notices stay legible in both.

## 8. Tests the build must add or update

- **Drone pane sections**: the manifest declares `jobs` (default) and `drones`; the row switches sections; the default is Jobs; titles are Jobs / Jobs · N failing / Drones / the open drone's name; both screens still work in the Drones section.
- **Jobs view in the Drone pane**: renders the list, the detail/history, the editor, the dry run, the reporters panel, the update diff, the template approval; the naming sentence is the exact copy; the kind marks show what each job does, and all three sources appear; **Open graph** opens the Drones section and the graph; the Trigger card's **Open job** opens the Jobs section on that job; **Run now**, **Pause**, **Pause all**, **New job** call the same RPCs as today.
- **Naming one-shot meta**: `drone:job` selects the job once and is cleared; an unknown id shows the notice and keeps the list; `drone:section` selects the section; `drone:open` still opens the graph and switches to Drones.
- **Redirects and leftovers**: `open:jobs` opens the Drone pane on Jobs (existing pane switched, Shift opens a new one); the palette lists **Open Jobs** and **Open Drone**; `movedMeta`/`sectionProblem`/`movedSection` for `warden` (jobs and the older sections); `resolve_section` fixtures for `warden` entries (no section, `jobs`, and the older sections); `RETIRED_PINS` `warden`/`jobs` → `drone`; `layout_file` round trip for a saved Jobs pane and the other Warden sections; `floater-chips`; `pane-identity` alias; the SDK type and `srv-types` compile.
- **Migration (fixtures, idempotent)**: a saved block and a session snapshot with `view: "warden"` (section jobs and no section) become `view: "drone"`, `drone:section: "jobs"`, other keys kept; `widget:pinned` `warden`/`jobs` become `drone` once; a second run changes nothing; `verify` finds no leftover.
- **Deep links**: parsing/formatting for `agentmux://drone/jobs`, `agentmux://drone/drones`, `agentmux://drone/job/<id>`, `agentmux://jobs`, `agentmux://job/<id>`, `agentmux://warden`; `planDestination` meta for each (section, job, graph); coverage (no unlinked warden); `gen-deeplinks.mjs --check`; the Rust conformance tests; the `Pane open` test for the job place.
- **Jobs job-view field**: `JobView`'s new read-only `action` field is filled for cron (message/task/spawn), drone and cloud jobs, and the existing jobs tests still pass.
- **Docs** (in the docs repo PR): `npm run build`, `node scripts/check-links.mjs`, the deny-term check (no Warden), and a changeset.

## 9. Out of scope

- Making every job run a drone (after beta).
- Any change to the `Schedule` tool's API (actions, arguments, answers) or to the `Drone` tool. The `Pane` tool's API is unchanged too; only the registry's places grow. A new job's stored definition and the `jobs.*` write RPCs do not change (one read-only field is added to the jobs list view).
- New job triggers, actions, policies or caps; a new job-to-drone conversion; a "drones only" filter; merging a drone definition and a job into one stored thing (a drone is still the graph, a job is still when and how it runs).
- Redesigning the jobs list, the job editor, the drone cards or the builder beyond where they live and the naming/kind marks above.
- Carrying the Warden pane's other old sections anywhere (they already moved) or its zoom level as a different base size.

## 10. Decisions

- **A. Pane layout.** The Drone pane gets two sections, **Jobs** (default, the first view: everything that runs by itself) and **Drones** (the cards, then the builder inside the same section). The section row is in the pane, stays visible on both and on the builder, and collapses to icons when narrow. (Alternative rejected: one long page listing jobs and cards together — the builder needs the whole pane, and the two lists are different things.)
- **B. What opens where.** `agentmux://drone`, **Open Drone** and the widget-bar **Drone** entry open the pane on Jobs (the first view); `agentmux://drone/drones` opens the cards; `agentmux://drone/graph/<id>` opens the builder; **Open Jobs** (`open:jobs`) opens Jobs as a kept palette entry; saved panes, pins, widgets, layout files and agent/widget opens naming `warden` reach Jobs through the migration, the alias, `MOVED_SECTIONS`, `RETIRED_PINS` and `layout_file`.
- **C. Deep links.** `agentmux://drone/jobs` and `agentmux://drone/job/<job>` are the canonical links to the Jobs view and to one job; `agentmux://jobs`, `agentmux://job/<job>` and `agentmux://warden` are written-form aliases. One job is one-shot meta `drone:job` the Jobs view reads and clears; a missing job shows a notice and keeps the list.
- **D. Naming.** "job" is when it runs; "drone" is what runs. The one sentence in the pane is "Everything that runs by itself is a job: a job is when it runs, a drone is what runs." The pane stays **Drone**; its sections are **Jobs** and **Drones**; **Open Jobs** stays as a palette entry so people looking for jobs find the view.
- **E. Jobs that run no drone.** All jobs stay in the list; a row shows what it does in words from a new read-only `action` on `JobView`; the **Drone** pill appears only on a job that runs a drone, the **Cloud** marks only on cloud jobs. No kind is filtered out or dropped.
- **F. Docs.** Merge `jobs.md` into `drone.md`, delete `jobs.md` and its sidebar entry, fix every link, add the agent-job-versus-drone rule and the catch-up rule, update the deep-link, menu and pane pages; one docs-repo PR held until the release with the build.
- **G. Look checks.** macOS (starpower) and Linux (charlie) before the UI PR merges, at the sizes, zooms and themes in section 7; in-pane panels follow the pane's zoom, floating menus follow chrome zoom, the header follows chrome zoom; no window modals anywhere in the view.

## 11. Build split (small PRs)

1. **srv, read-only field**: `JobView.action` (kind and its one name) filled for cron, drone and cloud jobs; tests.
2. **The Drone pane's sections and the Jobs view**: the Drone manifest's `sections` (`jobs` default, `drones`); the Jobs manager moved into the Drone pane (zoom, container, live title, the naming sentence, the kind marks); the Drones section wrapping the landing and the builder; cross-links (`Open graph` sets Drones + graph; Trigger card's `Open job` opens the job in Jobs); render tests. Look checks on macOS and Linux before this merges.
3. **Redirects and migration**: `open:jobs` and the palette; the `warden` alias and its manifest removal; `MOVED_SECTIONS`/`resolve_section`/`movedMeta`/`sectionProblem`; `RETIRED_PINS`; the migration (saved blocks, snapshot, settings pins) with fixtures; `layout_file`; floater label; types (`srv-types`, widget SDK); remove the Warden view and its tests; update every affected frontend/Rust test.
4. **Deep links**: `destinations.json` (section, job, aliases, unlinked), labels, `gen-deeplinks.mjs` (generated TS/Rust and `docs/deep-links.md`), `destination-meta.ts`, `DEST_META.droneJob`/section handling in the Drone pane, `openDroneGraph`, and the deep-link, coverage, parse/open and Rust conformance tests.
5. **Docs** (agentmux-docs, separate repo): section 6, held until the release that ships the code is deployed.
