# Spec: "bundles" leave the everyday UI and become "Instruction sets" under Advanced

**Status:** implemented (the app half, PR #9997; the docs half is a separate PR in agentmux-docs). The person approved the name, the place, the `.abf` wording and the palette entry (section 9). Requirements only; no code. Owner: AgentX. Task: Kanban #49902 (a build task follows approval). Beta feature freeze applies: this is polish of existing surfaces, not a new feature.

## 1. Problem and goal

A bundle is a reusable set of starting instructions plus skills that an agent takes at launch (several, in order; delivered as `# [Bundle] <name>` sections of the startup file after the Global Memory sections; no MCP servers). A new person meets "Bundles" in the new-agent form, the Memory pane and the My Agents menu, next to Global Memory, Personal Memory, Skills and agent templates, and cannot tell them apart. It sits in the Memory pane but is not memory.

**Goal.** Everyday surfaces never mention bundles: the new-agent form does not ask, the Memory pane does not list them, the docs' getting-started path does not explain them. The mechanism stays for people who want it, in **one Advanced place**, under a plainer name, **"Instruction sets"**. Nothing stored changes.

**Non-goals.** No change to stored data, the API names or the `.abf` file format (`bundle_ids`, the `bundles` action, `# [Bundle]` startup sections, the `# Memory` heading marker and the ABF archive internals stay). No new feature, no behaviour change. Planned packs (Extensions, AgentMux HQ) keep building on the same mechanism.

## 2. The name

"Instruction sets" is recommended: it says what the thing is (a saved set of instructions, with skills) and is not a new word. Considered and not recommended: "Presets" (the code already uses "preset" for another thing: a provider-agnostic starting bundle in the tool descriptions), "Playbooks" and "Packs" (new jargon; "packs" is reserved for the planned Extensions). The person decides the name (section 9, item 1); the wording table below changes mechanically if they pick another.

## 3. Where it lives

| Place | Today | After |
|---|---|---|
| New-agent form | A "Bundles" group with an ordered picker | **Removed.** A new agent starts with an empty list (as the default does today); templates carry the right instructions. |
| Memory pane | A "Bundles" section next to Global and Personal Memory | **Removed from the pane.** The pane is memory only. |
| My Agents row menu | "Bundles..." entry; a Stash tab with the agent's picks | The entry moves under an **Advanced** submenu of the row menu and reads "Instruction sets..."; the agent's picks tab is renamed the same way. Agents that already have picks show the count there so nothing is hidden. |
| The manager (create, edit, delete, import, export) | Memory > Bundles | **Settings > Agents > Advanced > Instruction sets** (the builder uses the Settings layout's existing Advanced group, and creates the group only if none exists). The same manager view, moved, not rebuilt. |
| Command palette | "Open Bundles" | "Open Instruction sets" (kept: the palette is for people who look for it). The old word stays as a search keyword, never shown. |
| Deep links | place `bundles`, keywords bundles, abf | Place id stays `bundles` (stored/API name); keywords add "instruction sets". |
| Widget catalog line | "Global and Personal Memory, Skills and Bundles: what agents know and carry" | "Global and Personal Memory and Skills: what agents know and carry". |

## 4. The wording, string by string

Strings are the English locale file's keys (line numbers from current main); every locale file gets the same change. "bundle" in the left column is replaced by the right.

| Where a person sees it | Today | After |
|---|---|---|
| New-agent form group and hint (en 190, 191) | "Bundles", "In order: when two bundles name the same skill, the first wins." | **Removed** (the group is gone) |
| Picker texts (en 567-570), shown in the agent's Instruction sets tab | "No bundles yet. Create one in Memory → Bundles.", "Add a bundle", "Add a bundle…", "Add another bundle…" | "No instruction sets yet. Create one in Settings → Agents → Advanced → Instruction sets.", "Add an instruction set", "Add an instruction set…", "Add another instruction set…" |
| Manager headings and buttons (en 2023-2025, 4246-4271, 5280) | "New Bundle", "Import Bundle", "Edit Bundle", "Bundles" | "New instruction set", "Import instruction set", "Edit instruction set", "Instruction sets" |
| Manager help (en 2020-2034) | "Injected into all agents at launch" and similar | Same sentence, wording otherwise unchanged (no "bundle") |
| Import dialog (en 2063-2093, 3187-3218) | "Pick an Agent Bundle Format (.abf) file…", "Bundles don't carry MCP servers. Add these in Connectors…" | "Pick an AgentMux file (.abf)…", "Instruction sets don't carry MCP servers. Add these in Connectors…" |
| Delete confirm (en 5021-5022) | "Delete this bundle?" | "Delete this instruction set?" (a panel inside the element, not a modal) |
| Notices (en 2006-2019) | "Bundles are app-wide data… Memory → Bundles" | "Instruction sets are app-wide data… Settings → Agents → Advanced → Instruction sets" |
| My Agents (en 1149, 6831, 6847) | "Bundles…", "Bundles", "Its bundle and any manually-saved transcripts are not affected." | "Instruction sets…", "Instruction sets", "Its instruction sets and any manually-saved transcripts are not affected." |
| Palette (en 7611, 7634) | "Open Bundles", "Bundles: instructions and skills to give any agent; imports Agent Bundle Format (ABF) files" | "Open Instruction sets", "Instruction sets: instructions and skills to give any agent; imports AgentMux (.abf) files" |
| Drone field (en 8200) | "Bundle" | "Instruction set" |
| Template seed text ("AgentMux Development" in `agent-seed.json`) | "Add this bundle to an agent…" | "Add this instruction set to an agent…" |
| **Agent-facing** tool text (`tool_schemas.rs` Agents `bundles`, `bundle_ids`; presets line; error strings under `app_api/bundle/`) | "bundles", "the bundles picked for the agent" | Descriptions say "instruction sets (the `bundles` action)"; **identifiers do not change**. The tool-list snapshot is updated with the schema. |
| **Agent-facing** startup file | `# [Bundle] <name>` sections | **Unchanged** (agents read it; a stored marker). |

**The `.abf` name.** The file extension and archive stay. Where the format is expanded in a person's view ("Agent Bundle Format"), the UI says "AgentMux file (.abf)" and the docs page for the format says what it contains (an agent's or an instruction set's export) without re-explaining a "bundle". The spelled-out expansion and its history are dropped from user docs (alpha: current release only).

## 5. Migration

None. The stored data, the API and the persisted startup marker are untouched, so every existing agent keeps its picked sets in order and they are delivered exactly as before. An agent with picks shows the count in its Advanced entry, so an existing user finds what they set up. No settings migration, no re-export of `.abf` files. Rollback is the locale files and the three moved entry points.

## 6. Docs (agentmux-docs, current release only)

- One short page, **`instruction-sets.md`**, out of the getting-started path (it replaces `bundles.md`; the old page and its links are removed, no redirect needed in alpha). It says what an instruction set is, how to create, order, import and export one, and that it carries no MCP servers.
- Remove the "Bundles" sections from `memory.md` and `first-agent.md`, and the mentions in `quickstart.md` and `getting-started.mdx`.
- Update the glossary (`glossary.md`), `pane-types.md`, `connectors.md`, `widgets.md`, `main-menu.md`, `config.md`, `settings.md`, `identity.md`, `widget-gallery.md` and `abf.md` (about 230 hits in 31 files; build-related "bundle" is not touched).
- **A stale statement to fix in passing:** `bundles.md` says every agent gets its own bundle first, always; the code removed that (the agent-bundles storage header and migration `m0047`). The new page does not repeat it.

## 7. Every place the word shows to a person (the inventory)

Section 4 covers the locale strings. Beyond them, the same change reaches: the My Agents row panel view id (internal, no text), the Stash tab link, `bundle-summary` notices, the palette entry and its keyword list, the deep-link registry (`registry.generated.ts` and `destinations.json`), the widget catalog line, the drone form field, the seed template text, the MCP tool descriptions and snapshot, agent-facing error strings, and the docs pages above. Not changed: file and identifier names (`BundleManager`, `bundle_ids`, `agent_bundles.rs`), the ABF archive's inner `bundle.json`, "bundled" meaning shipped inside, and build bundling.

## 8. Tests and the look check

- Unit: locale files have no "bundle" in user-facing keys outside an allow-list (identifiers, the `.abf` extension, agent-facing tool text); the MCP tool snapshot matches the new descriptions; the new-agent form no longer renders the group and still creates an agent with an empty list; an agent with existing picks keeps them in order after the move (storage untouched, so a test over a fixture).
- Existing manager tests move with the view.
- **Screenshot matrix (look check on macOS and Linux before merge, wide and narrow, light and dark):** new-agent form before and after; My Agents row menu with the Advanced submenu; an agent's Instruction sets tab with and without picks; Settings > Agents > Advanced > Instruction sets (list, edit, import dialog, delete confirm panel); Memory pane with the section gone; command palette entry; a docs page render.
- The builder takes the screenshots from a build on a testbed host (no builds on the operator's machine).

## 9. Decisions for the person

1. **The name:** "Instruction sets" (recommended) or another plain name.
2. **Where it lives:** Settings > Agents > Advanced (recommended), or the Memory pane behind an "Advanced" fold.
3. **The `.abf` expansion:** drop "Agent Bundle Format" from what people read and say "AgentMux file (.abf)" (recommended), or keep the expansion.
4. **The palette entry:** keep "Open Instruction sets" (recommended), or remove it from the palette and leave the Settings route only.

## 10. Smallest first slice and size

One PR in agentmux (the three entry-point moves, the form group removal, the locale change in every language file, the MCP descriptions and snapshot, the seed text) and one in agentmux-docs (the page swap and link updates). It adds no feature; the work is mostly strings and moving one view.
