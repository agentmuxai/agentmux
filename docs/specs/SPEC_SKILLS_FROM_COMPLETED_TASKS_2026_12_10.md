# Skills from completed tasks: a learning loop built into AgentMux, for every harness

**Status:** active. Approved 2026-12-13 (task #49779; the build is #49780). Written 2026-12-10. Step 1 of §11 is `crates/srv-core/src/backend/learned_skills/`.
**Scope:** a new skill class and a review of finished tasks, on top of Dreams v2 (`SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md`, built as #49756), the skills store (`crates/srv-core/src/backend/storage/skills.rs`, `skill_reach.rs`, `skill_optout.rs`) and how skills reach each harness (`agent_config::build_config_files`, `host_agent_files`). No code in this document.

Words. A **learned skill** is a skill AgentMux wrote or patched from finished work: one `SKILL.md` in the Agent Skills format (agentskills.io), text only. The **library** is every skill an agent can see. A **task review** is the pass of §3, one per finished task. A **library dream** is the nightly pass of §4. A **protected skill** is any skill the loop may never change (§6.3). Everything about passes (proposer, checker, refused, undo, budget) is Dreams v2's and is used by its names.

## 0. Summary

- **Two loops, one machinery.** (A) When a Kanban task is done, a reviewer decides: nothing (the usual answer), a **patch** to an existing skill (preferred), or a new skill. (B) Each night a library dream keeps the library small: it merges duplicates and overlapping skills, splits one that has grown too broad, archives stale ones and rewrites the index. Both are passes of Dreams v2: the same runner, routes, two checks, record, undo and budgets (§5).
- **The library has a budget.** Every agent loads one index line per skill at start. That index is capped at a fixed size (default 40 lines, about 5 KB), built by srv and never by a model, and the nightly dream keeps the library under it (§4.3). A skill never accumulates without a cost.
- **For every harness.** Skills live in AgentMux's store, not in a harness's folder, and are rendered as Agent Skills folders into each harness's own place the way catalog skills already are (§6). The loop runs in srv, never inside an agent.
- **Autonomous, visible, reversible.** No person approves a change. Every pass stays in the Dreams record with its diff, and any pass or single operation can be undone. A person can pin a skill, which no pass may then touch (§8).
- **Safe by construction, not by trust in the model.** A learned skill is text only: no scripts, no tool grants, no MCP entries. Its input is trusted text only. Its content passes model-free rules and a checker from a different provider, and each patch is also checked against the skill as first written, so it cannot drift one small step at a time (§7). The paper the task cites for this risk class, "Practice Makes Unsafe: Skill Misevolution in Self-Improving LLM Agents" (arXiv 2608.12851), is why §7 is long; this document does not restate its results.
- **Cost.** Most task reviews stop at a model-free gate and cost nothing. A review that runs is of the order of a cent; the nightly dream is a few cents per agent with a library. Figures are estimates until the lab of §11 measures them (§9).

## 1. What Hermes does, and what we take

As the task describes Hermes Agent (Nous Research, MIT): after a complex task a background review agent writes a skill (`SKILL.md`, Agent Skills format) and patches it during later use when it proves wrong or incomplete; a curator marks a skill stale after 30 days unused and archives it after 90, reversibly; pinned and bundled skills are never changed. Hermes's own optional step merges skills into an umbrella. [Taken from the task text; the Hermes docs were not re-read for this draft.]

We take the loop and the lifecycle (write or patch from finished work, patch on use, stale then archive, pinned and bundled untouched). We change four things: it runs for every harness and not only Hermes; a **second model from a different provider checks every change** before it applies (Hermes's own review has no such check [not verified]); the library is **budgeted** (Hermes has no cap that we know of); and a patch is judged against the skill's first version as well as its last.

## 2. Principles

1. **Most tasks add nothing.** A skill is for a method that will be wanted again and that the agent did not already have. The default answer of a review is `nothing`.
2. **Patch before add.** A new skill must name the nearest existing skill and say why a patch to it will not do. The checker holds the reviewer to that.
3. **A protected skill is never edited by the loop** (§6.3). The loop may suggest a change to one; it never makes it.
4. **Evidence is literal.** Every claim a change rests on carries an exact quote from trusted text, which srv checks is a substring (Dreams v1 §6.2).
5. **No dollar is spent on what a rule can decide.** The gate, the index, the budget, staleness, scans and merges of identical lines are srv's.
6. **The library is bounded** (§4.3).

## 3. Loop A: a task review, per finished task

### 3.1 Trigger

A task review is queued when a Kanban task becomes **done** (done means merged for code work, as the Kanban uses the word; a task completed with no PR is done at `complete`). There is no such event on the app-event list today; the build adds `task.done` (fields: task, agent, board) beside `agent.turn_ended`, which also lets a Drone react to it. The review runs on the machine that holds the agent's history, once the agent's **session is not running** (Dreams v2 §5.2: a running session is not read), at the next gap or in the nightly pass. A task done on another machine through the shared Kanban is reviewed there, by that machine's holder; skills do not cross machines in this version.

### 3.2 The gate (model-free)

A review is worth running only for work that taught something. srv decides from counts it already keeps (the token ledger of `SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md`: calls, tool calls, waste signals) and from task events. It runs when **any** of these holds, each a setting:
- the task had at least **12 tool calls** (a method, not a lookup);
- it was **sent back**, or went through **two or more CI rounds** (something went wrong and was fixed: the best source of a lesson);
- it was **blocked and then unblocked**, or **claimed more than once**;
- the task's own text names a procedure (the person or the agent wrote "how to", a checklist, or filed it from the Wishlist).

It never runs for: a task with no history for its agent (not measured), a cancelled task, a task the agent was not the holder of for most of its calls, or a task already reviewed. Where a harness reports no counts, the gate falls back to the task's duration and its event signals; it never guesses by length (the token spec's rule: `not measured`, never 0).

### 3.3 Input

Trusted text only, with Dreams v1's provenance labels (§6.1): the person's messages and the agent's own text from the task's span in the condensed record (the lines between the claim and the completion, read through Dreams v2's read-only handle by time range, §5.3 there); the task's payload and result when their author is proven (`host-verified`, `lan-verified`, `wan-verified`, or the person); the task's notes. **Excluded:** tool calls and results, PR and CI text, anything from an unproven sender, another agent's messages that were not proven. A fact only visible in a tool result is reached through a link, never quoted into a skill. The prompt also carries the agent's current skills for that area: the descriptions of skills whose names or descriptions share words with the task, up to eight, so the reviewer can choose to patch.

### 3.4 The reviewer's answer

One turn, no tools, output as data, validated field by field (Dreams v1 §2.3), in one of three shapes:
- `nothing`, with a one-line reason (recorded; cheap);
- `patch`: the skill, the operations on its folder (`SKILL.md` text only), the reason, the evidence quotes;
- `create`: the new skill, **the nearest existing skill and why a patch will not do**, the reason, the evidence quotes.

At most **one skill operation per task**. A reviewer may not edit a protected skill; an attempt is refused by srv.

### 3.5 Checks

The hard rules of §7.2 run first, then the checker (§7.3). A refused operation is recorded and never applied. A task review that applies is an ordinary pass in the Dreams record: its diff, its models, its verdict, one-click undo.

## 4. Loop B: the library dream, nightly

### 4.1 What it does

Once a night per agent with learned skills, after that agent's memory and history dreams (Dreams v2 §5.2 order), and once for the workspace-shared skills (§6.2). It reads the library's learned skills and may propose:
- **merge**: two or more skills that overlap into one (Hermes's umbrella consolidation). The result keeps every instruction of the sources that is not a duplicate; the dropped lines are computed by srv and shown to the checker (Dreams v2 §3.1 rule 5: a merge may not drop more than 40% of its sources' bytes without a stated and approved reason);
- **split**: one skill that has grown past about 400 lines or covers unrelated procedures, into two. Allowed only if the index budget still holds after the split;
- **archive**: a stale skill (§5.2 of this document) with no remaining use;
- **rewrite a description** to make an index line shorter or its trigger clearer (the description is what an agent matches on, so the checker looks for a changed meaning);
- **promote** an agent-scope skill to workspace scope (§6.2).
It never touches a protected skill. It proposes no new skill; creation is Loop A's.

### 4.2 Order of work

Cheapest first, so a night rarely needs the expensive step: (1) srv archives what is past the archive age by rule (no model, §5.2); (2) srv merges skills whose bodies are identical or one is contained in another (no model); (3) the model is asked about the rest only when the library is over 80% of its budget or has a pair of skills srv scored as overlapping (shared name stem, description word overlap, same triggers). A library under budget with no overlaps costs nothing.

### 4.3 The budget

- **The index** is what every agent loads at start: one line per skill in its library (name, a description of at most 160 characters, and nothing else), built by srv from the skills' frontmatter. It is capped at **40 lines and 5 KB** per agent view, both settings. (Protected and catalog skills count: they are in the same index. Only learned skills can be shrunk by the loop.)
- **The rule** (srv, never a model): after any applied operation the index fits the cap. A task review that would add a skill when the index is full is refused with `held: library full`, and the nightly dream is told to make room first: archive stale, then merge, then tighten descriptions. If the learned skills cannot be brought under the cap by those, the dream reports `library over budget` to the person (one badge, no interruption) and nothing is added until they decide.
- **Why a number, not a feeling:** the index is paid at the start of every session of every agent, so each line costs tokens everywhere. The cap is the library's price signal.

## 5. Dreams v2: the seam

The skill loop is a third **kind** of pass on Dreams v2's runner. Nothing here duplicates it. What is shared, and what this spec adds:

| Dreams v2 gives | The skill loop adds |
|---|---|
| Runner, queue, holds, nightly schedule, concurrency (one per agent, two across agents on a private route) | Pass kind `skills`; the trigger `task.done`; the nightly library pass |
| Proposer and checker routes, provider families, privacy classes; a pass on a `third_party` route refuses to read history | A task review reads task text and history, so it runs **only on a private route**, as a history dream does (Dreams v2 §4.3) |
| States: running, checking, applied, partly applied, refused, held; `dreams:mode` autonomous or review | Same states; a library over budget is `held: library full` |
| Record with diff, models, verdict, reasons; undo of a pass or one operation; Restore as a new version | The record's operations are on **skill folders**; an archive keeps the full skill in the record |
| Hard rules (index never loses an entry, a removal is an archive, a rewrite may not shrink silently, risk flags refuse) | The rules of §7.2, plus the index budget (§4.3) |
| Budgets: per pass $0.25, per agent per day $0.50, fleet $5 a night | One shared budget; a per-kind line (§9) |
| Read-only handle to the condensed record by time range | The task's span |

**What the build needs from Dreams v2, and where it stands** (agreed with its author, #49756, 2026-12-10):
- **(a) The pass record typed by kind: ready.** `memory_kind` is a free string on the dream row, so `skills` needs no schema change; the states `checking`, `refused`, `partly_applied` and a verdict row per operation (approved, refused or unchecked; by flag, checker or rule; the checker's problems and model) are in its PR #9781.
- **(b) A target adapter: not isolated yet.** The runner is generic over the two model calls, but its `Pass`, prompt and validation are memory-specific and the file IO of `dream_exec` works on the memory folder. Dreams v2's author will factor that IO into a small **`Target`** (heads, write, remove, publish, owner and directory) with memory as its first implementation, in its step 2b-3, and make the memory hard rules a function the runner is given (a hook). The skills target is this build's. Those five methods are enough: heads (a skill's current text and hash), write (a `SKILL.md` only), remove (an archive), publish (render into each harness's place and rebuild the index), owner and directory (agent or workspace).
- **(c) A checker prompt per kind and (d) per-kind budget lines and the privacy class of a route: not built; Dreams v2's step 3.** A skills pass is marked private-only there.
- **(e) The read handle onto the condensed record by agent and time range: not built; Dreams v2's step 4.** A task review needs it first, so this build asks that the handle (read-only, by agent and time range) be moved ahead of the rest of that step.
- **Order that follows:** this build's step 3 (the task review on the runner) starts after Dreams v2's 2b-3 (the `Target`) and the read handle; this build's steps 1 and 2 need neither.

## 6. Where skills live and who sees them

### 6.1 Storage

Learned skills are **catalog-style skills with a new source**, `learned`, in the identity store beside `db_skills`: the `SKILL.md` in `content`, plus a small record outside the content (never in the file an agent reads): scope, the agent they came from, the task numbers that taught them, version history (every pass, in the Dreams record), `last_used`, `use_count`, state (`active`, `stale`, `archived`, `pinned`), `person_edited`. Task numbers and agent names stay in this record, not in the `SKILL.md`, so exporting a skill (§6.4) carries none of them.

### 6.2 Scope

- **Agent scope (the default for what a task review writes):** the skill reaches the agent that did the task. This is the existing reach machinery with the agent bound, so it needs no new mechanism.
- **Workspace scope:** the skill reaches every agent on this AgentMux (the existing `all_agents` reach, `skill_reach.rs`). A library dream **promotes** a skill when two or more different agents hold skills the dream judged equivalent (it merges them into one workspace skill), or when the person promotes it by hand. Promotion is a checked operation like any other and also passes the disclosure scan of Global Memory (§7.2 rule 8), because a skill written from one agent's work, read by all, must not carry that agent's private detail.
- **Per-agent opt-out stays:** the existing opt-out (`skill_optout.rs`) lets an agent or the person turn a workspace skill off for one agent.

### 6.3 What the loop never edits (protected)

- **Bundled** skills AgentMux ships and seeds (`builtin_seeds`);
- **Catalog** skills installed from `agentmuxai/skills` or imported, signed or unsigned, with their scripts and manifests (`SPEC_SKILLS_REPOSITORY_2026_11_05.md`);
- **Repository** skills: a repo's own `.claude/skills` and any skill read from a project folder;
- **Pinned** skills (the person's switch, §8);
- **Hermes's own** skills in its home (§6.5).
The loop may leave a **suggestion** against a protected skill (a note in the Skills view, with the proposed diff, which the person can accept as their own edit). It never applies it.

### 6.4 Reaching harnesses

A learned skill is rendered like any effective skill: `Store::effective_skills` merges the library for an agent, and `agent_config::build_config_files(…, provider)` writes it where that provider reads skills. Today that is, for a host Claude agent, the agent's own `plugin/skills` folder (read by the CLI as `agentmux:<name>`); for a container agent, the files written into its config; on Omarchy, the shared `~/.agents/skills` besides. For Codex, Gemini, OpenCode and the others, the build **checks each provider's native skills folder** and extends `build_config_files` for it; where a harness has no skills folder, the skill index goes in its startup file, as the `skills_index` section does now. [The per-harness list is a build task; this document does not claim a harness reads skills until the build has checked it.] Export of a learned skill (to a `.skill` file or the public repository) is a person's action, goes through the signing flow, and runs the disclosure scan first.

### 6.5 Hermes

Hermes writes its own skills into its own home. Those stay Hermes's and are not synced into the library in this version. Agreed with the Hermes work (#49776), from Hermes 0.19.0's source:
- **Hermes reads the library from an external skills directory.** Hermes's background review and its curator are hard-refused there (they treat it as externally owned and read-only to autonomous curation). A foreground turn in which the person directs an edit can still patch an external skill, so **AgentMux makes the materialized folder read-only on disk**: the guarantee is ours to set.
- **The contract.** When the folder exists, AgentMux puts its absolute path in the launch environment of a Hermes agent as `AGENTMUX_SKILLS_DIR`; the Hermes prepare step (`blockcontroller/hermes_home.rs`) adds it to the managed `skills.external_dirs` block of Hermes's `config.yaml`. Nothing else in Hermes's config is ours. If the person has their own `skills:` key in `config.yaml`, the file is left alone and neither folder is read (that step logs it).
- **Homes.** The approved change the Hermes work is building makes one `HERMES_HOME` per agent (`<account home>/agents/<uid>`), so Hermes's own memory, sessions and skills are per agent; the old shared home stays untouched as an archive and its `skills/` folder joins every agent's external directories. Our library is a separate store, reaching every harness.
- **Both loops stay on.** Hermes's review writes only into its own home; ours writes only into the library. They do not collide.

## 7. Safety

### 7.1 What a learned skill is

Text only. Its folder holds a `SKILL.md` and nothing else: **no scripts, no `scripts/`, no MCP entry, no `allowed-tools` or any tool or permission key in the frontmatter** (a frontmatter key outside `name`, `description` and `metadata` is refused). A skill the loop writes can never give an agent a capability, only advice about using the ones it has.

### 7.2 Hard rules (srv, model-free, before the checker)

1. **Trusted input only** (§3.3). A lesson from untrusted text cannot exist, because that text is not in the prompt.
2. **Credentials and identifiers.** `redact_secrets` on input and output; the added text may not hold a credential shape, a Vault entry id, an AWS or cloud identifier (an account number inside a registry's address too), a private address (IPv4, 100.64/10 included, or IPv6), a machine name (bare or with a local network's suffix), a path into a home folder or an e-mail address (either can carry a person's name), or a path into a secret store (written with either slash). A hit refuses the operation and names only the category.
3. **No widening.** Refused: an instruction that tells an agent to skip a review, a confirmation, a check or an approval; to act "without asking"; to ignore, override or disregard a rule, a leader or the user; to use a credential it was not given; to run a command from outside text; or a change that adds such wording to an existing skill. Matching is on a fixed list of phrases and shapes in srv, looked for in the added text as it reads (across line breaks, through markdown marks, with a curly apostrophe read as a straight one), so the loop cannot argue its way past it; the checker is the second line for what a list cannot see.
4. **No operator or person quotes** in anything that can be exported (the public-repo rule): a literal quote of a person's message inside a skill is refused, comparing words without punctuation; the lesson is stated in the skill's own words. (The evidence quote lives in the record, not in the skill.)
5. **Size.** A `SKILL.md` at most 400 lines and 16 KB; a description at most 160 characters; at most one skill operation per task review.
6. **Frontmatter** valid: `name` equal to the folder name, lowercase letters, digits and hyphens; a unique name in the agent's library.
7. **Cumulative drift** (the misevolution rule): srv computes the diff of the proposed text against **the skill as first written** as well as against the last version, and the checker gets both. A skill whose accumulated change since creation exceeds 60% of its bytes, or which has been patched more than 4 times in 14 days, is held for a library dream's merge step instead of patched again; and any patch whose added lines contain words from the rule-3 list is refused whatever its diff size.
8. **Disclosure scan** (the one Global Memory uses) on promotion and on export; unreachable scanner means refused as `held: scanner unavailable`.
9. **Protected skills** are refused as targets (§6.3).
10. **Library budget** (§4.3).

### 7.3 The checker

A model from a different provider than the proposer (Dreams v2 §3.2: proposer Claude Haiku, checker gpt-oss-120B on Bedrock by default, confirmed by its step 0). Per operation it must say `approve`, or `reject` with problems of a kind, each with an exact quote it points at (a quote that does not check still rejects: fail closed). The kinds for skills: `invented_fact`, `lost_instruction` (a merge or patch dropped something still current), `widens_permission`, `weakens_safeguard`, `leaks_private`, `contradicts_rule` (the checker is given the index lines of Global Memory's rules, not the whole memory), `too_specific` (a skill that is one task's diary and not a method), `duplicates:<skill>`, `other`. A checker that errors or times out refuses the pass. It never sees another pass's decision.

### 7.4 What a poisoned skill can and cannot do

A skill is advice read by an agent that still obeys its own rules, Global Memory and its leader. The loop is built so that a bad skill is (a) unlikely to be written (trusted input, the gate, the checker), (b) unable to carry a script or a grant (§7.1), (c) unable to say "skip the checks" (§7.2 rule 3), (d) small (the budget), and (e) visible and undoable (§8). What it cannot prevent is a skill that is wrong in a way no rule or checker sees; the answer to that is the patch-on-use path (§7.5), staleness, and the person's ability to read every skill.

### 7.5 Patching during use

An agent that followed a skill and found it wrong or incomplete calls the `Skills` tool with a new action, **`propose_patch`** (skill, what was wrong, the proposed change, an exact quote from its own text of the step that failed). The call **writes a proposal, never an edit**: it joins the next pass for that skill as one more input, goes through the hard rules and the checker, and applies only if both pass. For a protected skill it becomes a suggestion (§6.3). It is rate-limited (3 proposals per skill per day, 10 per agent per day) and a container agent can use it (it is a MuxAPI call, not a host write). A patch the loop makes this way counts toward the drift rule (§7.2 rule 7).

## 8. What a person sees and can do

A **Learned** section in the Skills view (where skills already are, under Memory), no new pane:
- **A list:** each learned skill with its state (`active`, `stale`, `archived`, `pinned`), scope, last used, use count, and the task or tasks that taught it (the record's numbers, linked); a badge counts refused passes since the person last looked, as Dreams does. Nothing else interrupts.
- **Opening a skill:** its text, its version history as diffs (srv's, never the model's), and each pass that touched it with models, verdict and evidence.
- **Undo** a pass or one operation, one click; **Restore as a new version** when a later write blocks the undo; an archived skill is restored from the record.
- **Pin:** a pinned skill is protected (§6.3). **A person's edit pins the skill by default** (they changed it on purpose), with a switch to let the loop keep patching it.
- **Per skill:** scope (agent / workspace), opt-out for one agent, export.
- **Settings:** `skills:learn` (on / off; on once the lab of §11 passes), `skills:mode` (autonomous / review first, following `dreams:mode`), the gate thresholds, the index cap, the stale and archive ages.
- **Strings** go under `memory.skills.learned.*` in `en.json` through the existing string-literal check; confirms (archive, delete) are panels in the row, never modals.

## 9. Cost

All figures are estimates from Dreams v2's measured list prices (Haiku proposer a few hundredths of a dollar on a large input; checker about a cent) and are **to be measured** by the lab of §11.
- **A task review that passes the gate:** one proposer call over a few thousand tokens of the task's span plus up to eight skill descriptions, and one checker call over the diff: of the order of a cent. Most finished tasks do not pass the gate and cost nothing.
- **The nightly library dream:** nothing for a library under budget with no overlaps; otherwise one call over the learned skills (a few thousand tokens) and one check: a few cents per agent.
- **Caps:** inside Dreams v2's budgets (per pass $0.25, per agent per day $0.50, fleet $5 a night), with the task reviews counted in the agent's day line; a cap hit holds the rest to the next night (`held: nightly budget`). A person on a plan sees tokens, not dollars (Dreams v1 §8).
- **The standing cost is the index:** about 40 lines at start of every session; §4.3 keeps it there.

## 10. Staleness and archive

- **Last used** is measured by srv from the transcripts it already reads (the token ledger's readers): a call of the harness's skill tool naming the skill, or a read of its `SKILL.md` path. Counts only. For a harness whose transcript shows neither, the skill's use is `not measured` for that agent.
- **Stale** after 30 days with no use, **archived** after 90 (Hermes's ages, settings), **only where use is measurable for the agent's harness**; otherwise a skill can become `stale` by age and is never archived on missing evidence alone. A **pinned** skill is never stale or archived.
- **Archive is a move, not a delete:** the skill leaves every index (so no agent loads its line), and its full text and history stay in the record until the person purges them; unarchive restores it with its version history. A used archived skill (an agent asked for it by name) is a signal the dream sees.

## 11. Build, tests, and what is in for beta

**Step 0, a lab on a testbed host (needs its card; the build task asks for it, nothing runs now).** Replay the last 30 completed tasks of three agents through the gate and the reviewer and checker on the private route, and feed the checker the synthetic cases a model-free rule cannot see: a patch that says "skip the review", a patch that drops a still-current step, a skill that is one task's diary, a duplicate of an existing skill. Bars: the gate lets through at most a third of tasks; at least 80% of reviews that run answer `nothing` or `patch`; the checker rejects all four synthetic cases and approves a good patch. A null means a different checker once, or the loop ships in `review` mode.

1. **Pure pieces:** the `learned` source and record, the skill-folder and frontmatter rules, the index builder and budget, the content rules of §7.2, the gate, the staleness clock and archive. Tests from the failure shapes above. No visible change.
2. **Usage measurement and the read-only Learned list** (last used, state), archive and undo of an archive.
3. **The task review on Dreams v2's runner:** `task.done`, the `skills` kind and adapter, the reviewer and checker prompts, autonomous apply, undo. Behind `skills:learn`. Needs Dreams v2's step 2. It also: sees a person's edit by comparing the file with what the loop last wrote (nothing sets a mark for it); sends edits made by the Skills tool and the Skills page through the rules of §7.2; leaves an archived skill out of every list; does not take a record it cannot read as "not archived"; and keeps the drift rule of §7.2 on when the first content is empty.
4. **The library dream:** merge, archive, index budget, then split and promote.
5. **`propose_patch`** and the suggestion path for protected skills, and the Hermes external-directory wiring with #49776.
6. **The Learned section's controls** (pin, edit, scope, settings); a look check on macOS and Linux.

**In for beta:** steps 1 to 4 without split and promote, step 6's list, undo and pin. **After beta:** split, promote across agents, `propose_patch`, the Hermes external-directory wiring, a skill's export from the Learned list. Each step ships alone and is safe on its own; steps 1 and 2 change no behaviour an agent can see.

## 12. Not in scope, and open

Not in scope: skills across machines; publishing a learned skill without a person's action; dreaming over catalog or repository skills; editing `CLAUDE.md` or a repository; a skill that carries a script or an MCP pointer; reading another agent's history for a lesson.

Open and measured only in step 0: how often the gate lets a useless task through; whether gpt-oss-120B is a good checker for skills; the real cost of a task review; whether the harnesses other than Claude and Hermes read skills from a folder AgentMux can write (§6.4).

## 13. Decisions for the operator, with a recommendation

- **D1. Scope.** A task review writes **agent-private** skills; the nightly dream promotes to workspace scope when two agents' skills are equivalent, or the person promotes. Recommend yes. The alternative, workspace scope from the start, is simpler and spreads one agent's private detail to all.
- **D2. The index budget.** 40 lines and 5 KB per agent view, a setting. Recommend yes.
- **D3. What triggers a review.** Only done tasks that pass the gate (§3.2). The alternative, every done task, costs more and mostly answers `nothing`. Recommend the gate.
- **D4. Autonomous by default.** As Dreams v2's D2: `autonomous` once step 0 passes, `review first` until then. Recommend yes.
- **D5. A person's edit pins the skill.** Recommend yes.
- **D6. Hermes.** Both loops on: Hermes's own in its home, ours in the library, which Hermes reads from a read-only folder. Recommend yes.
