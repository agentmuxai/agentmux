# SPEC: Command palette reaches anything — every menu item, settings, and global search

**Date:** 2026-12-18
**Status:** implemented (Phase 1, PR #10489; Phase 2, PR #10500; Vault labels,
PR #10529; Phase 3 in this change). Approved 2026-12-18, with the freeze exception granted for this
feature. Phase 1 (registry destinations with breadcrumbs, settings results, the
coverage guard) shipped in PR #10489; Phase 2 (Kanban tasks and workspace
files) shipped in PR #10500; the Vault labels phase follows it as its own
change; §4 records one deliberate change from the
first draft, made in the Phase 1 build (unified ranking while typing).
**Related:** [`docs/specs/command-palette.md`](command-palette.md) (the palette's original
spec), [`docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md`](SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md)
(the destination registry and executor this spec builds on),
[`docs/specs/SPEC_SETTINGS_PANE_SEARCH_2026_09_21.md`](SPEC_SETTINGS_PANE_SEARCH_2026_09_21.md)
(the settings index and its search), and the pane-search work in
`frontend/app/view/agent/search/` (the transcript/input-history surfaces).

---

## 0. The ask

The command palette (Ctrl+P) should be the one box that reaches anything:

1. **Every menu and submenu item is a result.** Typing "connect" offers the Connectors
   destinations down to the subsection — e.g. **Connectors › Assistants › Connect** —
   not only the top-level pane command.
2. **Every result shows its full breadcrumb** — the whole path from the top level to
   the item, so two items with the same name are told apart and landing on a deep
   result explains where it lives.
3. **Settings are results.** Typing a setting's name (or a word from its path) offers
   that setting; choosing it opens Settings at the setting's section with the row
   shown/marked.
4. **Global search lives in the same box**: Kanban tasks, agents, files, history, and
   Vault entry **labels only — never values**, grouped and ranked, keyboard-first.

## 1. What exists today (from the code)

- **The palette** (`frontend/app/modals/command-palette.tsx`) lists the command
  registry (`frontend/app/store/command-registry.ts`, flat commands in categories:
  Open, Window, Pane, Tab, …) plus the user's agents (`palette-agents.ts`), recents
  first while browsing, literal-first ranking while typing
  (`command-palette-search.ts`, over `frontend/app/util/fuzzysearch.ts`). It is built
  for instant typing: a held fuzzy index, first rows drawn at once
  (`FIRST_ROWS`/`ROW_CHUNK` chunking in `palette-rows`), a kept-mounted host so a
  hidden palette costs nothing, and a per-keystroke budget from
  `frontend/perf/instant-path.ts` (first paint 100 ms; the palette budgets a typed
  character at half of that).
- **The destination registry is the structured menu tree.** Every view and place a
  deep link can name is declared once in `crates/common/deeplinks/destinations.json`
  (generated to `frontend/app/deeplinks/registry.generated.ts`): views with places,
  enum places that expand per value (e.g. Connectors → Assistants), each with a
  label key and keywords. `destinationLabel()` in `frontend/app/deeplinks/registry.ts`
  already renders "Settings › Recording"-style breadcrumbs with the one separator,
  and `openDestination()` in `frontend/app/deeplinks/open.ts` already opens a
  `{view, place, values}` destination for a person, with the existing outcome/refusal
  surfaces. The palette does not list any of this today.
- **Settings are already indexed.** `SETTINGS_INDEX`
  (`frontend/app/view/settings/settings-index.ts`) aggregates every section's
  colocated registry into flat entries (label, section, group, curated keywords,
  `devOnly`, and an `opens` override for entries living in another pane);
  `searchSettings()` ranks them literal-first and `settingsPath()` renders
  "Sounds › Tool-call tones › Volume". Choosing a result inside Settings opens the
  section and marks the row.
- **The global-search sources already have frontend surfaces:**
  - Agents: palette agents (live runtime rows + seats) — already in the palette.
  - Kanban tasks: the board's `KanbanModel` task list.
  - History: srv's `agent.input-history-search` RPC (entries holding a query, one
    agent's or every agent's, newest first, capped) — the only remote source.
  - Vault: `vault-store`'s entry summaries — by construction the list API sends
    labels and plain fields, **never a value** (the store's own header says srv
    never sends a value back for the list).
  - Files: the workspace file listing the Files pane already loads.

## 2. Result kinds, sources, activation

One result list, grouped by source. Each kind's source of truth is the existing
registry/store — the palette adds no second hand-kept list.

| Group | Source | One result per | Choosing it |
|---|---|---|---|
| Commands | command registry (as today) | command | runs it (Shift+Enter force-new, as today) |
| Views & sections | deep-link registry: every view, and every place (enum places expand per value) | destination | `openDestination({view, place, values})` as a person; a refusal shows the existing refusal notice |
| Settings | `SETTINGS_INDEX` | setting | opens Settings at its section and marks its row; `opens` entries run their override; `devOnly` entries exist only while dev mode is on (as in Settings search today) |
| Agents | palette agents (as today) | agent | brings its pane forward / opens it (as today) |
| Tasks | Kanban task list | task | opens the Kanban at its board and marks the card |
| Files | workspace file listing | file | opens the file in the editor |
| Vault | Vault entry summaries | entry (label) | opens the Vault at the entry's section and marks the entry; no value is ever fetched or shown |
| History | `agent.input-history-search` | history entry | brings that agent forward |

Breadcrumbs: destination results use `destinationLabel()`; settings use
`settingsPath()`; tasks show board (and stage where it disambiguates); files show
their workspace-relative path; Vault results show their section. The breadcrumb is
part of the row, always visible — group headers alone are not enough, since a
grouped list hides the path of everything except the first row (the same reason
Settings search prints the full path per result).

Recents: while browsing (empty query), recently picked results of **every** kind
lead, as command recents do today; the recent store generalizes from command ids to
result ids (`kind:id`). While typing, recents no longer jump the queue — ranking is
by match, per §4.

Coverage audit (first build step): enumerate the logo menu's items against the
registry. Any submenu item with no destination place is a registry gap — add the
place to `destinations.json` (data only; the generated table and srv's twin update
from the same file). The palette then needs no menu-specific code: whatever the
registry names is searchable, and the coverage test (§6) keeps it that way.

## 3. Indexing without slowing typing

The palette's contract today is that a keystroke only searches in-memory lists —
never a call, never a re-sort of the whole corpus. This spec keeps it:

- **Local sources are snapshots with held indexes.** Commands, destinations,
  settings, agents, tasks, files and Vault labels are each an in-memory list the
  palette already can hold; each gets one held `Fuse` index (the existing
  `createFuzzySearch` pattern), built once per snapshot, and a literal-first pass
  over plain strings per keystroke. No source is queried over RPC per keystroke.
- **Snapshot refresh happens off the keystroke path**: on palette open when the
  kept-mounted palette was hidden (the existing pattern), and on the change events
  that already exist (agents runtime, `*:changed` mux events, the Kanban/Vault
  stores' own reloads). A snapshot taken mid-typing is swapped in whole; results
  never change identity under the selection.
- **History is the one remote source**, handled so it can never delay or disturb
  local results: the query is debounced (it fires after typing pauses, ~250 ms, a
  build-time constant next to the existing keystroke budget), capped by the RPC's
  `limit`, tagged with the query it belongs to (a late answer for an older query is
  discarded), and its group appears below the local groups when it returns. While
  it is in flight the palette shows exactly the local results — history is
  additive, never blocking, and the selected row never jumps when it lands.
- **Row building stays chunked** (`FIRST_ROWS`, then a chunk per frame) across the
  merged list, and the per-keystroke budget stays the instant-path one. The build
  measures each corpus at realistic sizes (settings index, destination places,
  a full board's tasks, a workspace listing) and records the numbers in the PR;
  if a corpus cannot be searched inside the budget whole, that source's snapshot is
  capped and the cap is stated in its group (never silently truncated).
- **Files** snapshot is the listing the Files pane loads for the current workspace —
  names and relative paths only, respecting the same exclusions the pane applies;
  no file contents are read or indexed.

## 4. Ranking and grouping

- **Browsing (empty query):** recents first (all kinds), then groups in the table's
  order — Commands, Views & sections, Settings, Agents, Tasks, Files, Vault —
  each in its own natural order (today's category order for commands; registry
  order for views; index order for settings). History has no browsing presence.
  Files are the one exception (Phase 2): the crawl is bounded but still
  thousands of entries, and browsing builds every listed row, so file results
  join only once a query is typed — the budget §3 sets, kept.
- **Typing:** one ranking across all sources, as the palette ranks commands
  today: `literalFirstSearch` over *[title, breadcrumb words, keywords]* — exact
  title, then prefix, then word-start, then contains, then a match only in the
  breadcrumb/keywords, then (only when nothing literal matched anywhere) the
  fuzzy fallback for a typo. This is the ranking Settings search and the palette
  already share, and it is the palette's standing contract: an exact title comes
  first wherever it lives, so typing a setting's name reaches that row ahead of
  loose command matches. Keeping fixed groups while typing would demote an exact
  settings hit below a group's earlier loose matches, which is the opposite of
  reaching anything. Multi-word queries also match across the breadcrumb
  ("sounds volume" finds Volume under Sounds), as Settings search does today.
- **Grouping** appears while browsing (empty query), where the group headers
  teach where things live; while typing, rows rank ungrouped, as they do today.
  A group with no matches does not appear while browsing.
- Keyboard behaviour is unchanged: arrows/page/home/end wrap as today, Enter runs
  the selected row, Shift+Enter force-new applies to commands (and, where it
  meaningfully differs, is a no-op for other kinds rather than an error).

## 5. Privacy exclusions

- **Vault:** labels and section only, from the summaries the Vault pane itself
  lists. No value is requested, carried in a result, or rendered — selecting a
  result opens the pane; it does not unlock or fetch the entry. Archived (sealed)
  entries are excluded in this feature. Only logins, API keys and notes are
  listed: card, bank-account and ID kinds are skipped entirely, as is any entry
  tagged `master` or `person-only`. An entry with no opaque link id is not
  listed either: its own id is a slug of its label, and the palette saves the
  ids of what was picked in its recents setting. While the Vault's list has not been loaded,
  has gone stale (the Vault changed since it was read), or could not be opened, there are no
  Vault rows: the palette never triggers
  a read of the list, which is the store's alone to make while a Vault view is
  on screen, so opening the palette cannot prompt for an unlock. A refusal
  names no entry.
- **Destinations:** indexing uses view/place **labels and keywords only**. A
  destination whose place names a filesystem path or an opaque id contributes its
  label, never the path/id text, to the index. Sensitivity classes from the
  registry are respected: a `secret`-sensitivity view (Vault) is listed for
  navigation by label; nothing in the palette reveals more than the pane it opens
  would show anyway.
- **Settings:** `devOnly` entries follow dev mode exactly as Settings search does.
- **Tasks:** number, title, board, stage and assignee name are indexed; task
  payloads/bodies are not.
- **History:** input-history entries only (text the person typed into agents),
  through the existing capped RPC; nothing else from transcripts enters the index
  in this feature. Full-text transcript search across closed agents would need a
  new srv surface and is out of scope (§7).
- **Files:** workspace-relative names/paths inside the current workspace, with the
  Files pane's own exclusions; no content, no outside paths.
- The palette is a person's surface: results are the person's own views, tasks,
  files and Vault labels in this window/workspace. No agent-facing variant of this
  search is created.

## 6. Tests

Next to the change, in the palette's existing test idiom
(`command-palette.test.tsx`, `.instant.test.tsx`, `.fast-path.test.tsx`):

- **Index/snapshot:** each local source builds its held index once per snapshot and
  a keystroke never rebuilds it; a change event swaps the snapshot whole.
- **Ranking:** exact beats prefix beats word-start beats keyword-only; breadcrumb
  words match ("sounds volume"); typo falls back to fuzzy per source; group order
  is stable while typing; recents lead only while browsing.
- **Breadcrumbs:** a deep destination row renders its full `destinationLabel()`
  path; a settings row renders `settingsPath()`; same-named settings in different
  sections are distinguishable.
- **Activation:** a destination result calls the executor stub with its
  `{view, place, values}`; a settings result opens its section and marks the row
  (and runs `opens` overrides); a task result opens its board; a Vault result
  opens its section with **no value-bearing RPC made** (asserted on the mock) and
  carries no value field in the result model, archived entries absent.
- **History:** no call before the debounce pause; a stale response (older query)
  is discarded; the selection does not move when history lands; the call is capped.
- **Instant path:** with full-size fixture corpora per source, a typed character's
  rows paint inside the existing keystroke budget (the instant-path harness the
  palette tests already use), and history's absence never delays first paint.
- **Coverage guard:** every logo-menu destination item resolves to either a
  registered command or a registry place — a new menu item without either fails
  the test, so the palette cannot silently fall behind the menus again.
- **Privacy guards:** `devOnly` settings absent with dev mode off; path/opaque
  destination text absent from the index; task payload text absent.

## 7. Phasing and non-goals

1. **Destinations + settings** (local data only, no new RPC): the registry-gap
   audit, destination results with breadcrumbs, settings results reusing
   `SETTINGS_INDEX`/`searchSettings`/`settingsPath`. This alone satisfies
   "type connect, see Connectors › Assistants › Connect".
2. **Tasks + files + Vault labels** (snapshots from existing stores).
3. **History** (debounced RPC group), once phases 1–2 hold the keystroke budget
   with their corpora measured.

Out of scope: semantic/synonym search beyond each source's existing curated
keywords; full-text search inside file contents or closed-agent transcripts (needs
new srv indexing — a separate spec); agent-invoked palette search; changing the
executor, the registry format, or any destination's behaviour; new keyboard
shortcuts.

## 8. Open questions (with recommendations)

- **Should destination results include *views* that are workers** (effect
  `starts`/`network` — choosing one starts something rather than showing a pane)?
  Recommendation: yes, listed like any place of their view; the executor's existing
  outcome/refusal handling covers them, and hiding them would recreate the
  "menu item the palette can't reach" problem.
- **One merged ranking vs fixed groups while typing?** Resolved in the Phase 1
  build: one merged ranking (§4). An exact title first, across sources, is the
  palette's existing contract and what "reach anything" needs; fixed groups
  would bury exact hits from later sources under loose matches from earlier
  ones. Group headers remain while browsing, which is where they teach.
- **Cap or no cap on the files snapshot?** Recommendation: build it uncapped from
  the Files pane's listing, measure, and cap only if the keystroke budget requires
  it — with the cap stated in the group and covered by a test, never silent.
