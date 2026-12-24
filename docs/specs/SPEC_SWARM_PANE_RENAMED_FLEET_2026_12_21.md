# Spec: Rename the Swarm pane to Fleet

**Status:** Active: approved 2026-12-21, built in the slices of section 5, the first in PR #11143.
**Author:** Camper@narko.
**Measured from:** agentmux `origin/main` `bd356d7952`; agentmux-docs and agentmux-mobile `origin/main` fetched 2026-12-21.

## 1. Requirement

The Swarm pane, and the word "Swarm" wherever a person or an agent reads it as the name of that pane, become **Fleet**.

- **Fleet** means all of a person's agents, across their computers.
- A person's computers are **"the hosts on the network"** (or "your computers"), never "the fleet".
- This is a large refactor. Internal names may change too. Anything stored on disk, sent over a wire, or held in a link or a saved layout gets a compatibility path first, so nothing already saved or already sent breaks.

Out of scope: the word "swarm" used in its ordinary sense (the industry term for many cooperating subagents, a blog post's subject, sample task titles in tests). Section 2.6 lists these so a search-and-replace does not touch them.

## 2. What the inventory found

Counts are `git grep -i` hits over tracked files on `origin/main`. "Files" counts files with at least one hit.

| Where | Files | Hits | Treatment |
|---|---:|---:|---|
| `frontend/app` | 469 | 3,565 | rename (slices 1, 4, 5) |
| `frontend/types`, `frontend/layout`, `frontend/util`, `frontend/demo-host` | 31 | 70 | rename (4, 5) |
| `crates/srv-core` | 129 | 451 | rename, with compatibility (1, 3, 4, 5) |
| `crates/srv` | 76 | 209 | rename (4, 5) |
| `crates/mcp`, `crates/common` | 9 | 26 | rename, with compatibility (3, 5) |
| `schema/`, `settings-template.jsonc`, `sdk/widget-sdk` | 5 | 79 | rename, with compatibility (1, 5) |
| `scripts/` | 26 | 67 | follow the code (4) |
| `docs/specs`, `docs/reports`, `docs/analysis`, `docs/retro`, `docs/status` and the other dated records, and `VERSION_HISTORY.md` | 399 | 2,542 | **keep**: dated records (2.5) |
| agentmux-docs (site) | 61 | 204 | rename, with redirects (slice 2) |
| agentmux-mobile | 22 | 101 | rename, with compatibility (slice 5, mobile) |

"Swarm" is also in the path of 146 tracked files outside `docs/`: 140 in the folder `frontend/app/view/swarm/`, plus `frontend/app/store/swarm-line.ts` and its test, `swarm_remote.rs`, `swarm_cloud.rs` (with its tests) and `lan/swarm_broadcast.rs`. Outside `docs/` the word appears in 461 distinct identifiers, class names and strings.

The landing site and its blog are changed separately; they follow the same slices as the docs site (slice 2).

### 2.1 Words a person reads (rename)

- Pane title and widget-bar entry: `crates/srv-core/src/config/widgets.json` (`defwidget@swarm`, label "Swarm", description "See every agent and what it is doing").
- Command palette: "Open Swarm" and its shortcut label (`keys.open.swarm`, `frontend/app/keybindings/defaults.ts`; the chord is `⇧⌘O then S` / `Ctrl+Shift+O then S` and keeps its letter unless the operator wants it changed to F, section 7).
- `frontend/app/i18n/locales/en.json`: 199 keys named `swarm.*`, and 17 values that say "Swarm" or "swarm" (some under other keys, for example `settings.supervisor.*`). `en.json` is the only locale, so no translation pass is needed.
- Settings: 22 `x-section: "Swarm supervisor"` headings and four more descriptions in `schema/settings.json`, the same in `settings-template.jsonc`, the section order in `scripts/gen-settings-template.mjs`, and the descriptions of `swarm:retiredrows` and `swarm:sharesummaries`.
- Deep-link labels `deeplinks.views.swarm`, `deeplinks.places.swarm.supervisor`, `deeplinks.places.swarm.broadcast`.
- Tooltips, empty states, toasts and the broadcast text that a remote computer shows. About 100 Rust lines with a string that says "Swarm" include `"Swarm broadcast from {hostname}, sent by its operator to {to}"` in `crates/srv-core/src/backend/lan/swarm_broadcast.rs`.
- The pane's own copy: "View in Swarm →" on a dispatch card, "Select for a fleet action" and so on (these already say fleet; see 2.7).
- Release notes: one changeset per slice that changes visible text. `VERSION_HISTORY.md` is a record and is not rewritten (2.5).

### 2.2 Docs (rename, with redirects)

In agentmux-docs the pane's page is `src/content/docs/subagent-watcher.md` with the title "Swarm" and the URL `/subagent-watcher/`. 43 of that page's hits are the pane; `pane-types.md` (12), `first-agent.md` (11), `lan-discovery.md` (8), `atlas.md` (8), `internals/muxapi.md` (7), `glossary.md` (7, including an anchor `#swarm` and a heading "swarm to window tab"), `window.md`, `settings-json-reference.md`, `agent-pane-messages.md`, `deep-links.md`, `kanban.md` and about 35 more pages and assets mention it. Assets named for it: `public/recordings/swarm-follows-agent.mp4` and its poster, `widget-swarm-small.png`, `widget-swarm-medium.png`, `swarm-agent-working.png`, and 8 entries in `screenshots/widgets/manifest.json`. `astro.config.mjs` already has a `redirects:` table, so the old URL redirect needs no new mechanism.

The public jekt documentation (`internals/jekt-protocol.md`) describes `[BROADCAST:FROM=user VIA=swarm …]`; slice 6 decides that text (2.4).

### 2.3 What agents read (rename, in step with the code)

- `crates/mcp/src/tool_schemas.rs`: six places say "Swarm" (the `Presence` status line, the `Pane` view description and others) and the `Pane` `view` enum lists `"swarm"` (line 352). `crates/mcp/src/tests/tool_list.snapshot.json` mirrors them.
- Operator Config (`crates/srv-core/operator-config-seed.json`): entry id `operator-config-swarm-broadcast`, titled "Swarm broadcasts and system notes", plus "the Swarm and `Agents conversations`" in the MuxAPI entry.
- `.claude/skills/run/SKILL.md` (two lines).
- Global Memory entries in a deployment. They are kept in the store at run time, not in this repository, and are audited in slice 3 with the search list in section 5.
- Agent-visible message text: the `[BROADCAST:...]` header and the cross-computer broadcast text (2.4).

### 2.4 Stored and protocol names (rename only with a compatibility path)

This is the group where a plain rename breaks something. Each row says what reads it, what the rename does to it, and the path.

| Name | Used by | Compatibility path |
|---|---|---|
| Pane view id `swarm` (block meta `view`), in the block store and in the saved window snapshot (`session:last_topology`) | every saved layout and every open pane | One-time channel-scope migration `m0057` (modelled on `m0055_warden_into_drone`): rewrite `view: "swarm"` to `"fleet"` in blocks and snapshots, idempotent, retried on boot if the store cannot be read. The pane registry also keeps `swarm` as an alias that resolves to the same component, so a block that was missed still opens as Fleet. |
| Block meta keys `swarm:section`, `swarm:filter`, `swarm:groupby`, `swarm:open` (30, 4, 6, 2 uses) | pane state, widget SDK, deep links, MCP | Migrated by the same `m0057` (renamed in the block's meta). Readers accept both keys for two releases, preferring `fleet:`. |
| Settings keys `swarm:retiredrows`, `swarm:sharesummaries` | `agent_line.rs`, `settings_consent.rs` (consent list), schema, mobile spec | Migrated once in `settings.json`; the reader falls back to the old key for two releases; the consent list names both. For `sharesummaries`, off under either name is off, in the reader and in the migration. |
| `widget:pinned` entry `swarm`, and a user's own `widgets.json` entry with `view: "swarm"` | widget bar | `m0057` rewrites `widget:pinned` in place (as `m0055` did). `WidgetConfigType::resolve_section` and the frontend `MOVED_SECTIONS` / `MOVED_VIEWS` tables (`wconfig/types.rs`, `frontend/app/store/pane-sections.ts`) gain `swarm → fleet`. The built-in widget id becomes `defwidget@fleet`; an old pinned id resolves to it. |
| Keybinding command `open:swarm`, in `host-keys.json` (3 platforms) and in a user's `keybindings` overrides | palette and chords | The command registry keeps `open:swarm` as an alias of `open:fleet`; a user override naming it still binds. The shipped default tables use `open:fleet`. |
| Deep link `agentmux://swarm` and `agentmux://swarm/<supervisor\|broadcast>`; view id and place ids in `destinations.json`, `registry.rs`, `registry.generated.ts`, the conformance file | docs, blog posts, chat history, mobile, a person's saved links | Add an **alias** row in the registry (the parser already rewrites aliases first, `parse.rs` `unalias`, rule R7): `swarm` and `swarm/…` parse as `fleet` and `fleet/…`. The alias is permanent: a link in a published page cannot be recalled. Conformance cases for both spellings, in both repositories (the file is shared with mobile). |
| Layout files (`schema/agentmux-layout.v1.schema.json`, `type: "swarm"`) | files people keep outside AgentMux | `layout_file.rs` already translates old pane types on import (`"host" => "swarm"`); add `"swarm" => "fleet"`. The schema description lists both; export writes `fleet`. |
| WS-RPC command `swarm.other-instances` (`COMMAND_SWARM_OTHER_INSTANCES`, generated stubs, manifest, schema) | the pane, the other-instances poll | srv registers both names for two releases; the frontend calls the new one. Type `SwarmOtherInstancesResult` and the `SwarmOtherInstances` command type are renamed with the generators (`gen-rpc-stubs.mjs --check`). |
| MCP `Pane` `view: "swarm"` argument and the widget SDK (`am.panes.open("swarm", { "swarm:section": … })`, `sdk/widget-sdk/v1.d.ts`, README) | agents, installed widgets | Both accept `swarm` and `fleet` indefinitely. The SDK is public: installed widgets are not ours to edit. The SDK types list `fleet` first and mark `swarm` deprecated. |
| Broadcast header field `VIA=swarm` in `[BROADCAST:FROM=user VIA=swarm TO=… RECIPIENTS=… MSGID=… TS=…]` (`reactive/sanitize.rs`), the Operator Config text that tells agents how to read it, the public jekt docs, agentmux-mobile (`lib/features/feed/messages.dart` checks `f['VIA'] != 'swarm'`) | every agent that reads broadcasts; mobile | See section 4 (the only protocol change that needs a second check). Not renamed in the first slices. |
| LAN sender id `swarm-<host>-<hash>` (`lan/swarm_broadcast.rs`) and its use in `lan_gate/jekt.rs` (`sender.starts_with("swarm-")` classifies a jekt as a Broadcast surface) | cross-computer broadcasts; peers pin a sender's key on first use under this id | **Keep.** See section 4. |
| Reserved agent names `swarm`, `swarmforward` (`reserved_names.rs`) | agent naming | Keep both; add `fleet` (an agent already named Fleet keeps its name; the check applies to new names). |
| Operator Config entry id `operator-config-swarm-broadcast` | the Global Memory sync, by id | **Keep the id**, change its title and text. A new id would leave the old entry in every machine's store beside the new one, so agents would read two versions. |
| `localStorage` key `agentmux:swarm-retired-rows` | the pane's dismissed rows | Read the old key once, write the new one (`agentmux:fleet-retired-rows`), delete the old one. |
| `muxlog swarm` (shell integration) | agents tracing | Add `muxlog fleet`; keep `swarm` as an alias. |
| Docs URL `/subagent-watcher/` and the glossary anchor `#swarm` | the open web | Redirect; add an anchor shim for `#swarm` (2.2). |

### 2.5 What stays as written (historical records)

`docs/specs`, `docs/reports`, `docs/analysis`, `docs/retro`, `docs/status`, `docs/incident` and `VERSION_HISTORY.md` are dated records. Their file names (44 `SPEC_SWARM_*`, `REPORT_SWARM_*`, `RETRO_SWARM_*` and similar files) and text stay, because other documents and commit messages cite them by path. One line is added to the specs index: "Documents dated before 2026-12-21 call the Fleet pane the Swarm." New documents say Fleet. Code comments that cite one of those paths keep the old file name (the path is what is being cited) and say Fleet in the sentence around it.

### 2.6 "swarm" that is not the pane (do not rename)

- The generic meaning, in prose: a swarm of subagents, as an industry pattern. The blog has posts on it; docs pages on subagents use the word in this sense.
- Sample task titles and fixtures in tests (`ambient/title_corpus.json`, `suggestion.rs`, `reserved_names.rs` test strings such as "Title not updating in swarm row").
- `subagent` and `subagent-watcher` as names of the tracking code (`subagent-naming.ts`, `subagent-source.ts`). "Subagent" stays; only "swarm" changes.
- Names of the dated records in 2.5.

These go in an allow-list file with a reason per entry (section 6, check 1).

### 2.7 "Fleet" is already in the product (this matters)

"Fleet" is already used in the code, about 2,800 times in 520 files, and the Swarm pane already uses it. The meaning is close to the new one, so this is mostly good news, but the build has to know it.

**Already means "agents, across computers" (fits the new name, keep as is):**
- Fleet control: the commands `fleet.broadcast`, `fleet.bulk-stop`, `fleet.check-limits`, `fleet.group.*` (`crates/srv/src/server/app_api/fleet*.rs`, `rpc_types/fleet.rs`, 14 generated type files in `frontend/types/rpc/`, `frontend/app/store/rpc-api/fleet.ts`), the MCP tool aliases `FleetBroadcast`, `FleetBulkStop`, `FleetList`, and the Swarm's own strings ("Select for a fleet action", the `swarm-fleet-*` toolbar and result panel). After the rename the pane's "fleet toolbar" is simply the Fleet pane's toolbar.
- The Atlas fleet bar (`atlas-fleet-bar.tsx`) and the Memory pane's fleet summary (`MemoryFleetSummary.tsx`).
- The Supervisor's fleet budget and daily cap labels, "fleet action" in the Audit summary, and "like one fleet" in the LAN pairing line.

**The LAN feed (keep names; it is a public wire contract):** `GET /agentmux/fleet` and `/agentmux/fleet/events` (`http_fleet.rs`, `fleet_feed.rs`, `fleet_source.rs`, `lan_gate/fleet.rs`). agentmux-mobile reads them (about 500 hits in its code and specs). The names stay. The feed lists a computer's agents, which is the new meaning.

**Means the hosts, and gets the new wording:**
- Global Memory `reach: "fleet"` ("every proven machine on the LAN"), its label "Every machine", the MCP description at `tool_schemas.rs` lines 173 and 188, `global_memory.rs`, `memory/fleet.rs` ("One Global Memory for the fleet"), `remote_ops/fleet_sync.rs` ("Keeps the fleet's Global Memory in step") and the `fleet` bundle scope in storage. **The stored scope string and the `memory.global.*` op names stay `fleet`** (another computer on an older release sends and expects them). What changes: the MCP parameter accepts `network` as a new value (`fleet` stays an accepted alias), every description and label says "every host on the network", the modules are renamed `network_sync` and `memory/network.rs`, and comments say "hosts".
- The docs and blog sentences that say "a tidy fleet" for machines and "fleet-wide" for hosts, and Global Memory entries written in a deployment ("the fleet's hosts", "upgrade the fleet"). Slice 3 lists them by search (section 5).

**Name collisions to settle (checked by script against the whole tree):**
- Renaming `swarm-*` files in the pane directory by the rule `swarm-X → fleet-X` and `swarm-fleet-X → fleet-X` produces **two path clashes**: `swarm-remote.test.ts` and `swarm-fleet-remote.test.ts`, and the matching `.render.test.tsx` pair, both become `fleet-remote.*`. Resolution: the existing `swarm-fleet-remote.*` tests become `fleet-actions-remote.*`.
- The Rust type `FleetView` already exists in `crates/srv/src/server/lan_gate/layer.rs` (the minimal or full feed view). The pane's `SwarmView` is a TypeScript name in another language, so it does not clash, but two things called FleetView will confuse a reader; the Rust one is renamed `FeedView` in slice 4.
- A **Vault named "Fleet"** is a feature (`vault/aws_import_batch.rs`, constant `FLEET = "Fleet"`: the default home for imported AWS links). It is a user-visible name that people may already hold. It keeps its name; the Fleet pane and a Vault called Fleet are different places, and the docs say so once.
- Token collisions found by the script: `swarm-view → fleet-view` and `SwarmView → FleetView` (above), and two generic words (`swarm-wide`, a bare `swarm-` prefix in sender test names). No other mapped name already exists.

## 3. Decisions: rename or keep

| Group | Decision | Reason |
|---|---|---|
| Visible text, docs, agent-facing text | Rename | This is the point of the change. |
| Internal file, component, type, CSS class, i18n key names | Rename, mechanically (one script, run once, reviewed, then deleted) | The operator expects the refactor; leaving `swarm-*` beside a Fleet pane makes the next reader's search fail. |
| Stored view id, block meta keys, settings keys, pinned widget id | Rename with migration and alias | A saved layout must load as Fleet. |
| Deep link, MCP `view`, widget SDK, keybinding command, `muxlog` | Rename, **keep the old name as a permanent alias** | The old name is in published pages, saved links, installed widgets and user overrides. |
| WS-RPC `swarm.other-instances` | Rename, serve both for two releases | Same build on both ends in practice; the alias covers a mixed update. |
| `VIA=swarm`, LAN sender id `swarm-…`, the Operator Config entry id, reserved names | **Keep for now**, decided in section 4 | Each is read by a program or a peer that does not update with this build. |
| LAN feed `/agentmux/fleet`, fleet control RPCs and MCP aliases | Keep | Already means agents; public wire. |
| Global Memory scope string `fleet` and `memory.global.*` ops | Keep the wire value; change wording; accept `network` | Wire contract with older peers. |
| Dated records | Keep | Other documents cite them by path. |

## 4. The protocol slice: Jekt markers (needs the security lead's second check)

Three protocol-level names say "swarm". Each is part of how a receiver decides what a message is, so changing one is a change to Jekt.

1. **`VIA=swarm` in `[BROADCAST:…]`.** It is written only by AgentMux; a receiver treats the message as the user's own words. Readers: every agent's Operator Config text (loaded at launch, not live), the public jekt docs, agentmux-mobile (a store release that does not update with the desktop), and srv's own sanitiser, which rewrites any `[BROADCAST:` marker found inside forwarded text.
   - **Risk of a straight flip:** an agent already running holds the old text, which names `VIA=swarm`. A genuine broadcast arriving as `VIA=fleet` is a header it was not told about, so it may treat the operator's own message as unproven and ignore it. Old mobile apps stop showing the broadcast card. No security is lost (the failure is to distrust), but the operator's real messages stop working for a while.
   - **Plan (expand, then contract):** (a) srv, mobile and the Operator Config text accept **both** `VIA=swarm` and `VIA=fleet` (slices 0 and 3); the sanitiser neutralises a `[BROADCAST:` marker of either spelling. (b) Wait at least two releases and until the mobile release that accepts both has shipped. (c) A separate PR flips the emitter to `VIA=fleet`, updates the jekt docs and the Operator Config text in the same PR, and posts one bulletin so running agents learn it. The security lead reviews (a) and (c).
   - **Recommendation:** do (a) now, and treat (c) as optional and last. `VIA` is read by programs and agents only; no person sees it. Slice 6 may be postponed until after beta without any visible cost.
2. **LAN sender id `swarm-<host>-<hash>`.** A receiving computer pins the sender's signing key under that id on first use, and `lan_gate/jekt.rs` (`sender.starts_with("swarm-")`) uses the prefix to classify a jekt as a Broadcast surface, which decides which permission applies. A `fleet-` id from a new build reaching an old receiver is classified as an ordinary jekt (different surface and rules) and creates a second pin. **Recommendation: keep `swarm-` permanently.** It is an identifier, not a name a person reads. If the operator wants it changed, the receiver must accept both for at least two releases first, and each peer's pin is re-established once.
3. **Operator Config entry id.** Keep (section 2.4). The text changes; the id does not.

Reserved names, the sanitiser and `jekt_quotes` tests gain cases for both spellings.

## 5. Slices (ordered; each is shippable alone)

Every slice has its own changeset and auto-merge armed. "Release" means the next published release after the PR merges; slice order is the merge order. The beta freeze allows fixes, polish and approved builds; this is an approved build, and the leader decides which slices ride before beta (the recommendation is slices 0 to 3 before, 4 to 5 after, 6 optional).

| # | Slice | What it contains | Release | Look check |
|---|---|---|---|---|
| 0 | **Accept both** (readers only; nothing is renamed) | Registry and pane-sections aliases `swarm → fleet` (view, deep link, widget id, `open:swarm`), `layout_file` import, MCP `Pane` opens `fleet` through the link alias, widget SDK accepts both, `VIA=fleet` accepted by receivers (srv's sanitiser already neutralises either spelling), readers of `fleet:*` meta and settings keys with fallback to `swarm:*`. A build that has this slice can read what later slices write, so a rollback to it is safe. | R | no |
| 1 | **Words people read** | `en.json` values and the `swarm.*` key values, widget label, palette command, deep-link labels, settings headings and descriptions, schema and generated template, the cross-computer broadcast text, tooltips and empty states. Palette keyword `swarm` so typing it finds Fleet. The CI guard (check 1). One changeset: "The Swarm pane is now called Fleet." | R | **yes** (widget bar and tab-strip widths, tooltips, the settings section order) |
| 2 | **Docs** (agentmux-docs) | The pane page `/subagent-watcher/` becomes `/fleet/` with a redirect and the glossary anchor shim; page text, glossary, pane types, deep links, keybindings, settings reference, screenshot and recording names, the screenshot manifest. The public repo's screenshot scripts (`scripts/ui-screenshots`) retake the Fleet images under new names. The landing site and blog follow in their own PR. | with R | n/a (site) |
| 3 | **What agents read** | MCP tool descriptions and snapshot, Operator Config text (title and wording only; same entry id), `.claude/skills/run`, `agents`/`Presence` descriptions, "hosts on the network" wording for the Global Memory reach (2.7), a leader's audit of the deployment's Global Memory entries, one bulletin after release telling running agents that the pane is Fleet. | R | no |
| 4a | **Internal names, frontend** | `git mv frontend/app/view/swarm frontend/app/view/fleet` and the 146 renamed paths (with the two clashes in 2.7 resolved), component, type, hook and CSS class names, `data-swarm-*` attributes (and the screenshot scripts' selectors), i18n keys `swarm.* → fleet.*`, snapshot files, `literals.reasons.json`, the size baselines (`check-file-sizes.baseline`, `function-sizes.baseline`). One codemod script, run once, whose diff is reviewed as a rename; the script is not committed. The view id and stored keys are unchanged in this slice (they flip in 5). | R+1 | no (no visible change; the pane is smoke-tested) |
| 4b | **Internal names, Rust** | `swarm_remote.rs`, `swarm_cloud.rs`, `lan/swarm_broadcast.rs` and their tests become `fleet_*` (no clash found), `SwarmOtherInstancesResult` and friends, `docs/shared-paths.json`, comments. `FleetView → FeedView` in `lan_gate`. `fleet_sync` and `memory/fleet.rs` get their host-wording names (2.7). Wire strings are not touched. | R+1 | no |
| 5 | **Stored and protocol names flip** | `m0057_swarm_into_fleet` (blocks, snapshot, `widget:pinned`, settings keys, block meta keys), canonical id `fleet` in the registry, `defwidget@fleet`, the new WS-RPC name (old one served for two releases), canonical deep link and conformance file in both repositories, MCP `view` and SDK list `fleet` first, keybinding defaults `open:fleet`, `localStorage` key move, `muxlog fleet`, reserved names. Mobile: a PR that renames its Swarm row and screen to Fleet, syncs the conformance file and accepts both `VIA` values (this PR also gates slice 6). | R+2, **at least one release after slice 0** | **yes** (a saved layout with a Swarm pane restores as Fleet on macOS and Linux) |
| 6 | **Jekt marker** (optional; section 4) | Emit `VIA=fleet`; jekt docs, Operator Config text and sanitiser tests in the same PR; one bulletin. The security lead is the second checker. | after R+2, mobile accepting both released | no |

Why the order: slice 0 is the "expand" step. A release that accepts the new names exists before any release writes them, so a person who rolls back one release still opens their Fleet pane. Slices 1 to 3 are text and cannot corrupt stored data. Slice 4 is large but mechanical and changes no behaviour. Slice 5 is the only slice that rewrites user data; it ships alone.

Search list for the audits (slice 3, and the final check): `Swarm`, `swarm`, `Swarm view`, `the Swarm`, `VIA=swarm`, `open:swarm`, `agentmux://swarm`, `subagent-watcher` (docs links), and for the host meaning `the fleet`, `fleet-wide`, `fleet's`, `upgrade the fleet`, `fleet of hosts`, `every machine`.

## 6. Checks

1. **No user-facing "Swarm" (CI).** `scripts/check-no-swarm-strings.mjs` plus a test (`scripts/check-no-swarm-strings.test.mjs`), run in the existing frontend CI job: it reads the values of `en.json`, the labels in `widgets.json`, the strings of `tool_schemas.rs` and its snapshot, the `description` and `x-section` fields of `schema/settings.json`, `operator-config-seed.json`, and the deep-link label table, and fails on a case-insensitive "swarm" that is not in `scripts/swarm-allowlist.json`. Each allow-list entry has a reason (for example `VIA=swarm`, `agentmux://swarm`, "swarm of subagents" in generic prose, sample task titles). A Rust test over the registry asserts every view's label key resolves to text without the word. The docs repository runs the same check over its pages, with the same allow-list shape.
2. **Compatibility tests, one per row of 2.4.** `agentmux://swarm` and `agentmux://swarm/supervisor` open Fleet and its section (conformance cases in both repositories); a layout file with `type: "swarm"` imports as Fleet; a store holding blocks with `view: "swarm"` migrates, twice, to the same result, and a Fleet pane that already exists is untouched (fixtures modelled on `m0055`'s tests); `widget:pinned` containing `swarm` is rewritten in place; a user `widgets.json` entry with `view: "swarm"` resolves; a user keybinding on `open:swarm` still fires; `Pane` open with `view: "swarm"` opens Fleet; `am.panes.open("swarm", { "swarm:section": "broadcast" })` opens the Broadcast section; the old WS-RPC name answers; the settings keys read from the old name when the new one is absent; the pane's `localStorage` rows survive; typing `swarm` in the command palette lists "Open Fleet".
3. **Jekt tests (slice 0 and 6).** The sanitiser neutralises `[BROADCAST:…VIA=swarm…]` and `…VIA=fleet…` inside a forwarded body; a genuine header of either spelling is read as the user's; a `swarm-` LAN sender is classified Broadcast; mobile accepts both (its own test).
4. **Look checks (macOS and Linux)** for slices 1 and 5, per the visual-changes rule: widget-bar entry, tab-strip title, tooltips and palette row at the default and a large zoom; the settings section order; a window saved with a Swarm pane restored as Fleet. Each tester gets the branch and commit built from current `origin/main` and reports pass or fail per item with screenshots. Slice 4 gets a smoke run, not a look check.
5. **Docs site.** `/subagent-watcher/` and `/subagent-watcher/#<anchor>` land on `/fleet/`; the glossary anchor `#swarm` resolves; the site's link checker is green; `llms.txt` and the search index carry the new name. Per the alpha docs rule, the new pages do not mention the old name; only the redirect table and the glossary's one-line "formerly Swarm" shim do (so a reader arriving from an old link is not lost).
6. **Final sweep (end of slice 5):** the search list in section 5 over the repository, the docs repository and the mobile repository, with every remaining hit either in the allow-list, a dated record, or a decision in section 3.

## 7. Decisions

The plan was approved with the recommendations below.

1. **`VIA=swarm`** (section 4): accept both now (slice 0) and postpone the flip (slice 6), or flip once mobile accepts both. Recommended: postpone.
2. **LAN sender id `swarm-`**: keep forever (recommended) or migrate with a dual-accept period.
3. **Shortcut letter**: `⇧⌘O then S` opens the pane. Keep `S` (nothing breaks; recommended) or move to `F` (any `F` binding in the same chord family must be checked first).
4. **Icon and the docs' "bee icon"**: the widget's icon in `widgets.json` is `people-group` and the deep-link icon is `diagram-project`; the docs page still says "bee icon". Slice 1 corrects the docs to the icon that ships. Change the icon only if the operator wants a new one.
5. **How long the palette keyword `swarm` stays.** "For a while" is read as through beta. The deep-link and view aliases are permanent; the palette keyword costs nothing and can stay too.
6. **When slices ride relative to the beta freeze.** Recommended: slices 0 to 3 before beta, 4 and 5 after.

## 8. Not in this spec

The counts in section 2 and the name collisions in 2.7 are re-run from the then-current `origin/main` before slice 4.

Agent: Camper@narko
