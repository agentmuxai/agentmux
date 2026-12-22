# Dreams v2: autonomous passes with a cross-provider check, a layer over conversation history, and a private hosted model

**Status:** active. Approved by the operator 2026-12-09 with D1 to D5 as recommended; written for task #49755, built as #49756 in the steps of §9. Step 1 is under way: the pure pieces. It changes and extends `SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md` (v1, built as #48767, steps 1a to 3d merged). Where this document and v1 differ, this one wins for the points in §11; everything v1 says that §11 does not list still holds.
**Author:** Loap-3@narko (2026-12-09).
**Scope:** `crates/srv-core/src/backend/memory/` (`dream_*`), the model route layer, the history store's read path, and the Dreams section of the Memory tab. No code in this document.

Words, as in v1: a **dream** is one pass over one memory (an agent's personal memory, or Global Memory); a **proposal** is the set of file operations a pass writes. New here: the **proposer** is the model that writes the proposal; the **checker** is a second model, from a different provider, that judges it; a **refused** pass or operation is one the checks stopped, recorded and never applied; the **condensed record** is the history store's lossless compact form of a conversation (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md`); the **history layer** is what a history dream writes on top of it (§5).

## 0. Summary

- **Autonomous.** A pass applies by itself when its checks pass. No person approves. Every pass, applied or refused, stays in the Dreams record with its diff, and any pass, or any single operation of it, can be undone (§2).
- **Two checks, so the model is never trusted alone.** Deterministic rules in srv (some new: an index never loses an entry, a removal is an archive, a rewrite may not shrink silently) and then a second model, from a different provider, that checks the proposal against its input. A failed check refuses the operation, or the pass (§3).
- **A layer over history, never a rewrite of it.** A history dream writes a topic index, decisions, outcomes and links back to exact session lines, and may propose lessons for memory. It has no write path into the record. Condense, the lossless model-free step, runs first and is a different thing (§5).
- **A private model by default.** Amazon Bedrock in our own cloud account: Claude Haiku proposes, a gpt-oss model checks. No outside provider sees memory or history. Free OpenRouter models are a per-agent choice the person makes with the provider's data policy in front of them; a local model fits behind the same interface later (§4).
- **What the first real test showed, and what v2 changes because of it** (§6): the input cap was about 60% too low; the packer left out the one file a merge was about; a fenced answer followed by prose was refused; and the open model deleted an index without merging it, which no rule in v1 caught.
- **Cost.** About $0.15 for a pass on a large (about 120 file) memory, about a cent on a typical one; capped per pass, per agent per day and per night for the fleet (§7).

## 1. What stays from v1

Trusted-text-only input and the provenance labels (v1 §6.1); evidence by literal quote, checked by srv (§6.2); no tools, one turn, output as data (§2.3); optimistic concurrency and all-or-nothing apply with the stale check (§2.6); versioned writes with `source = dream` (§2.7); the public-repo rule and the disclosure scan for Global Memory (§7); the triggers T1 (compaction) and T4 (nightly), with T2 and T3 later (§3); holds and pull-forwards (§5); the Compact, Dream and Prune words (§9.1); the Dreams section, its list, states and strings (§9) apart from what §2 changes; dream records kept outside the version prune (§9). Existing dream records, states and the settings `dreams:enabled` and `dreams:maxtokens` keep working.

## 2. Autonomous passes, and how anyone sees and undoes them

**2.1 What changes.** v1's states `ready for review` and the per-file **Apply** and **Reject** buttons existed because a person approved first. In v2 a pass that passes both checks goes straight from `running` to `applied`. States added: `checking` (between propose and apply), `refused` (a check stopped it, with the reason), and `partly applied` (some operations refused, the rest applied). `ready for review` stays only for a memory whose person has set it to **review first** (§2.4).

**2.2 What a person sees.** Nothing needs their attention, and everything is visible. The Dreams list, newest first, gains the outcome per row: applied, partly applied, refused, held. Opening a pass shows, per operation: the diff (computed by srv, never the model's), the reason, the evidence with its provenance label, the proposer's and checker's models, the checker's verdict and any problem it named, and the rules that fired. A refused operation shows what refused it. A badge on the section counts refused passes since the person last looked; nothing else interrupts them.

**2.3 Undo.** Any pass can be undone in one click, and any single operation can be undone alone. Undo is an ordinary new version (v1 §2.7), so it is itself in the history. If a later write changed a file the pass touched, v1's stale rule would block the undo; v2 offers a second button on that file, **Restore as a new version**, which writes the pass's earlier text as the newest version without touching other changes, with the diff shown first as a panel. An operation that archived a file (§3.2) is undone by restoring it from the dream record.

**2.4 Per-memory switch.** A setting `dreams:mode` (`autonomous` | `review`), default `autonomous` once the build's step 0 has passed (§9), with a per-memory override so a person can put one agent, or Global Memory, back on review first. In review mode a pass runs both checks and then waits, as in v1, with the checker's verdicts shown. **As built (step 5b):** the override is the list setting `dreams:reviewfirst` (agent ids; Global Memory's id is `global`, read once it has a pass in step 5c). A memory on the list runs both checks and then waits, whatever `dreams:mode` says; the override only makes a pass stricter, so it is offered, in Dreams under how a dream is applied, only while the mode is autonomous. It covers the agent's lessons pass as well as its memory pass.

**2.5 Personal and global.** Both run autonomously, as asked. Global Memory differs in three ways, all stricter: (a) the disclosure scan (v1 §7.3) is a refusal, not a wait: a hit refuses the operation and names only the category; if the scanner cannot be reached the pass is refused as `held: scanner unavailable` and retried the next night; (b) a Global pass applies only operations the checker approved with no problem named, and at most 12 operations (personal: 24); (c) a Global pass never reads a personal memory (v1 §7.2). v1's D4 (a person reviews a Global dream) is dropped: it was a guard on who may approve, and no one approves now. The checks carry the weight it carried. **As built (step 5c, until the step 5d scan):** a Global pass is review-first only and runs on the private cloud route only (held, with the reason, where that route has no key); it proposes add, rewrite and remove, never merge; each proposal is shown in review as a diff against the current text. It does not list the AgentMux-owned tier, a seeded default, an entry about security or one written for people outside the machine (a floor by name, `memory/global_dream.rs`). A rewrite that changes, drops or un-quotes any span inside quotation marks the old text had is refused before review, and so is removing an entry that has such a span: words inside quotes are a person's own and a pass never alters them. An entry is a file named after its id whose text is its title and its instructions; the title never changes. **Step 5c-2 (built):** the apply, revert and per-operation undo run on a target for Global Memory (`GlobalTarget`, beside the agent's memory folder): a rewrite is the ordinary versioned Global write, recorded as `dreams`, checked against the entry as read just before so an edit made meanwhile stops it; a removal takes the entry out of Global Memory as the Memory pane's own remove does, keeping its history, and an undo puts it back. The model-free rules run before review: a Global operation that adds, merges, renames, or changes or drops a quoted span is dropped with its reason, and so is removing an entry that has one; the prompt tells the model the same. Entries with instructions kept per provider are not offered (a rewrite would change one and leave the others). **Step 5c-3a (built): a Global dream can add an entry, only when srv built the operation.** A model's Global `add` is still dropped (a pass never adds). What the target now does is write a new entry when an applied operation names a file that is no entry yet: the entry is named after the file (its id, never a `seed-` one), takes its title from the text's first line, is Global, and is shared with no limited provider (the `memory:share_with_limited` setting does not list it until the person marks it); the undo takes it out of Global Memory the way a removal does and keeps its history. The rules for what may be proposed are `global_dream::proposal_text` (a one-line title of at most 100 characters that no entry has, not about security or for people outside the machine; instructions of 1 to 1500 characters; no word shaped like a secret in either; the words kept exactly). Nothing builds such an operation yet: the Pollination routing (§3.5 of its spec) does, in the next step. **Step 5c-3c (built): a person applies, rejects and reverts a Global dream in the Dreams pane** with the same buttons as a personal one (the pane offered only Reject for Global Memory until then). The Global dreams it will mostly hold are the entries a lessons pass proposed (Pollination spec §3.5), each an `add` the person reads before applying. Queueing and running a Global tidy pass itself, and its "Dream now", are the rest of step 5c-3.

**2.6 Operations a pass can no longer leave for a person.** In v1 an operation flagged `unsupported` or `risky:*` waited for a click. With no one to click, such an operation is **refused** (recorded, not applied). The person can still apply it from the record with **Apply anyway**, recorded as the person; nothing waits for it.

## 3. The two checks before anything applies

### 3.1 Hard rules in srv (model-free, run first)

All of v1's validation stays. New rules, each from a failure the first test found or the design now allows:

1. **An index never loses an entry.** An index file is `MEMORY.md` and any `MEMORY__conflict_*.md`. After the pass, every note the indexes named before and that still exists must be named by the surviving `MEMORY.md`. This is checked on the final state of **every** operation, not only on a rewrite: a `remove` of an index file, a `merge` into one, a `rewrite` of one, and a note's own removal all go through it. An operation that breaks it is refused, and so is a whole pass whose approved subset breaks it. The test that motivated it: a model deleted an older index of 55 notes, 54 of which the current index did not name, without merging it.
2. **Entries srv can add, it adds.** For a note that exists but no index names (the first test found two), srv appends a line built from the note's own frontmatter name and description. This is mechanical, never the model's text, and is recorded as a pass operation of its own (`index repair`) so it can be undone. This makes the invariant "after the pass, the surviving index names every surviving note" true after every applied pass, not only a no-regression rule.
3. **A merge of indexes is done by srv.** The model says which index files to merge and into which; srv produces the union by link target, keeps the surviving line for a duplicate, and keeps the order of the survivor. The first test's Haiku merge of two indexes took 66 seconds and 7,460 output tokens for something that needs no judgment. A model-written text for an index merge is accepted only if it also passes rule 1.
4. **A removal is an archive.** `remove` is renamed **archive** in the UI and in new records. The note leaves the live memory, so the agent no longer reads it, and its full text and name are kept in the dream record, outside the version prune, until a person purges it. Undo restores it. No pass can delete a note without a restorable copy.
5. **A rewrite may not shrink silently.** srv computes the lines a rewrite drops. A rewrite or merge that drops more than 40% of the bytes of its sources (the sum of the merged files) is refused, unless the model's reason says why and the checker approves with the dropped lines listed (§3.2). The first test's open model silently truncated a 71-line index to 75 shorter lines, dropping 22 current entries.
6. **Risk flags refuse** (§2.6): a command, URL, credential, marker, a widening of what an agent may do, or a change to an identity or permission note in added text.

### 3.2 The checker, a model from a different provider

After the hard rules, srv sends the surviving operations to a second model.

- **A different provider means a different maker of the model's weights,** not a different cloud: Claude (Anthropic) and gpt-oss (OpenAI) are different providers and both run in our one private cloud account. srv records each route's provider family and **refuses to start a pass when proposer and checker share one**. If only one family is configured, passes stay `held: no second provider` and nothing applies.
- **What the checker gets:** for each operation, the files it touches as they were, the proposed text, the **lines srv computed as dropped and as added**, the evidence quotes, and the memory's other index lines. It gets the proposer's reason marked as the proposer's claim, not as fact. It does not get the whole memory, which keeps its input a fraction of the proposer's. It carries the same DATA fences as v1's prompt.
- **What it must say, per operation:** `approve`, or `reject` with problems of a kind (`dropped_current_fact`, `invented_fact`, `lost_entries`, `other`), each with an exact quote from the base text or the proposal (srv checks the quote is a literal substring, as for evidence). A reject with no checkable quote still rejects (it fails closed) and the entry says the quote did not check.
- **Outcome:** a rejected operation is refused and the rest are applied if they still pass the hard rules together (the final state is checked again after dropping it). A checker that times out, errors, or answers off-schema refuses the whole pass (`refused: check failed`), never applies it. The checker never sees another pass's decision and a pass never retries the checker with a changed prompt.
- **What it is for:** the things the rules cannot see: a fact dropped that is still current, an invented fact, a merge that quietly loses meaning. The rules in §3.1 cover the class of failure seen so far; the checker is the second line for the rest. How well the chosen checker does this is **not known**: step 0 of §9 measures it before autonomy is the default.

## 4. The model: private by default

**4.1 A route has a privacy class.** The model layer gains one interface, a **dream route**: a kind, a model id, a provider family, a context window, a measured bytes-per-token rate (§6), a price per million tokens, and a **privacy class** (`private`: runs in our own cloud account or on a machine the person owns; `third_party`: any provider the person's own account or a shared service reaches). The kinds are Amazon Bedrock, a CLI login (what v1 used), OpenRouter, and, later, a local OpenAI-compatible server.

**4.2 Default pair.** Proposer: Claude Haiku on Bedrock. Checker: gpt-oss-120B on Bedrock. The first test (see §6): Haiku merged two indexes correctly, keeping all 112 entries; gpt-oss-120B twice made a destructive choice as proposer. As **checker** it has not been tested, and gpt-oss-120B being a poor proposer says little either way, which is why step 0 measures it on those exact bad and good proposals. The default pair is a recommendation that step 0 confirms or replaces; the newest Haiku needs the account's model-access request approved before it can be the default, and the build swaps it in when it is.

**4.3 History only on a private route.** A history dream (§5) reads conversations. It refuses to run on a `third_party` route, in code, whatever the setting says. A memory dream may use a `third_party` route only when the person chose it for that agent, with the provider's data policy shown on the choice. v1's default (the machine's login to a provider's CLI) becomes one of those choices, no longer the default.

**4.4 Free models.** Free OpenRouter models are listed per agent, never the default, each showing its provider's data policy; the person's choice, recorded. They are `third_party`, so they never see history. Whether a free model can be a proposer or a checker is for step 0's measurement to say, per model; none is assumed.

**4.5 Input is scrubbed.** `redact_secrets` runs on everything sent, not only on what comes back (v1 ran it on input and output; this makes it a rule for every route).

**4.6 A person without our cloud route.** Our Bedrock account serves the person who has AgentMux Cloud. Someone running AgentMux without it has no private route unless they configure a local one. For them Dreams defaults to **off for history** and, for memory, asks once which route to use (their provider login, with its data policy shown, or a local model). This is decision D3.

## 5. Dreaming over conversation history

**5.1 Two steps that look alike and are not.**

| | Condense | History dream |
|---|---|---|
| What it does | makes the saved conversation smaller | writes understanding on top of it |
| Uses a model | never | yes (a private route, §4.3) |
| Can lose information | never (lossless: every line a person could read stays) | not applicable: it adds, it never removes |
| Where it lives | the history store's compact form (done by its own worker and session-end sweep) | a separate layer in srv's store |
| Rule behind it | the compact form is lossless | the record is never rewritten |

**5.2 Order.** Per night and per agent: (1) **condense** whatever has ended since last night, mechanically (this already runs on its own schedule; Dreams only checks that a session is condensed before reading it, and reads nothing that is not); (2) the **memory dream** (v1's, now autonomous), which may use the session text since its last pass; (3) the **history dream** over sessions that ended since its last pass; (4) the lessons it proposes go through the memory pipeline of steps (2) and §3 as ordinary operations, in the same night. A session still running is not read.

**5.3 What a history dream reads.** The condensed record's trusted text only: the person's messages and the agent's own text (v1's labels). Tool calls and results are untrusted and stay out of the prompt, as in v1; a tool outcome the person needs (a test passed, a PR merged) is reached through a **link**, not quoted into the layer. A session larger than the input cap is read in chunks by time range, each producing partial entries that a final step joins. Chunks are bounded by the nightly budget (§7); a backlog is worked off over nights, newest sessions first.

**5.4 What it writes: the layer.** In srv's store, not in the memory folder (so an agent does not read it at every start):
- **Topics**: a name, a one-line description, the sessions it spans, the last time it came up. A topic index per agent.
- **Entries**: a `decision`, an `outcome`, a `question left open` or a `fact learned`, each one or two sentences, with a **source range**: the session id and the first and last line positions in the condensed record, plus a literal quote from person or agent text that srv verifies (v1 §6.2).
- **Links back.** Every entry resolves to the exact lines; the UI opens the conversation at that point. srv checks each link points at an existing session and range before the entry is recorded; an entry that fails is dropped and counted.
- **Versions.** The layer is append-and-version: an entry is replaced by a new version, never edited in place, with the history shown. A pass is recorded like a memory dream (inputs, models, checker verdict, diff of the layer) and can be undone the same way.

**5.5 It never rewrites or deletes the record.** The history dream holds a **read-only handle** to the condensed record: the code that runs it has no write or delete method on the store, so the property is one of types and tests, not of the model's behaviour. Pruning the record is a different feature (v1 §9.1, Prune), not built here and not touched here.

**5.6 Promoting lessons into memory.** A lesson (something that recurred, a mistake not to repeat, a standing preference the person stated) is proposed as a memory operation, with evidence quotes from the person's or agent's text, and goes through §3 like any operation. A lesson drawn only from untrusted text cannot exist, because that text is not in the prompt. A lesson never goes to Global Memory from a personal history (v1 §7.2); Global Memory's lessons come only from Global Memory's own passes.

**5.7 Where it shows.** In the Dreams section, a **History** view per agent: the topic index, the entries with their links, and the passes that wrote them. The same read RPC backs a search an agent can call for its own layer, scoped to itself; no agent reads another's. The new strings go in a `memory.dreams.history.*` group in `en.json` through the existing string-literal check.

## 6. What the first real test showed, and what the design does about it

One run of the real prompt on a real memory of about 120 files (270 KB) on Bedrock, the proposer arms being two open models and Claude Haiku, then a second run with the clashing file carried and an added rule. The test's own memory is private and is not described here.

| Finding | Design change |
|---|---|
| The input cap estimated 2.2 bytes per token; the providers counted 3.5 (gpt-oss) and 3.1 (Anthropic) for the same text, so the cap left about a third of the context unused and cut files out | A **measured rate per route**, kept in the route, started at a safe 3.0 and corrected from each call's own reported usage (an average, kept inside a band), and the cap set as a share of the model's context window (90%, minus the output cap). The v1 constant stays as the floor for a route never measured |
| The packer kept the 105 newest-changed files and left out the one the index itself says to merge, so no model could do it | **Pinned files** go in first and are never cut for size: the index, every conflict copy, and any file a hard rule or a trigger names. Then files newest first. Files left out are rotated: the next pass starts with the ones least recently carried |
| A fenced JSON answer followed by prose was refused as "not the schema", and the pass failed with the spend recorded | The parser takes **the first complete JSON object**, with or without a fence, and ignores what follows. Trailing text is kept in the record as the model's note and used for nothing. Two objects, or text before the object, are still refused. Safe because the answer is data, validated field by field (v1 §2.3) |
| An empty answer claimed the memory was clean when a known conflict copy was in it | An empty answer when a conflict copy exists is recorded as `conflict copy not merged`, and the mechanical index merge (§3.1 rule 3) runs anyway, since it needs no model |
| An open model, as proposer, deleted the older index without merging it, and its rule-less rewrite had truncated the index the run before | §3.1 rules 1 to 5, and the checker (§3.2) |
| The Haiku proposer was right, slow (66 s for one call) and about ten times the open model's cost for the pass | Index work done by srv; the proposer is spent on what needs judgment. Call timeout stays 180 s |
| Several lost attempts: a read timeout at about 3 minutes, a console encoding failure on a non-ASCII character | The call is made by the srv process with a timeout of its own, and the answer is read as UTF-8 bytes, never through a console |

## 7. Cost, schedule and concurrency

**7.1 Cost.** At list prices measured in the test: Claude Haiku about $0.13 for the proposer call on the large memory (93k tokens in, 7.5k out), the checker about $0.01 to $0.03 (it carries only the touched files and diffs), so about $0.15 for a large pass and about a cent for a typical 5k-token memory. A history chunk is of the order of a cent to a few cents. The figures are list prices; billed tokens are the provider's, shown in the entry. No dollar figure is shown to a person who is on a plan; they see tokens (v1 §8).

**7.2 Caps (defaults, all settings).** Per pass: $0.25 across proposer and checker, 12k output tokens. Per agent per day: $0.50 for memory and history together. Fleet per night: $5 for passes on our private route. A cap hit holds the rest (`held: nightly budget`) and they go first the next night. The cap is checked before each call from the token counts, as in v1.

**7.3 When.** T1 after a compaction (v1), and T4 nightly per agent and for Global Memory, started in the person's local night when they are not using the machine (v1's holds stay). The history dream runs after the same agent's memory dream, so one agent's night is: condense check, memory dream, history dream, lessons. Agents whose memory and sessions did not change since their last pass are skipped (v1 `UNCHANGED`).

**7.4 Concurrency.** One pass at a time per agent. Across agents, up to 2 passes at once on a private route (they spend our account's quota, not the person's plan), none while the host-pressure signal is high, and one at a time on a local or `third_party` route, as v1. A pass is two calls in sequence (propose, then check), so a pass's wall time is about the proposer's plus a few seconds. Twenty agents with changes take on the order of an hour overnight.

## 8. Not in scope, and open

Not in scope: Prune; memory sync across machines; dreams over skills or bundles; a dream reading another agent's history; anything that edits `CLAUDE.md` or a repository. Open and measured only in step 0: whether gpt-oss-120B is a good checker; whether a free model is a good proposer; the real cost of history chunks.

## 9. A build in steps

0. **The checker lab (needs its lab card, one run, about $0.05, no machine load).** Feed the checker the three real proposals from the test: the open model's truncated index rewrite and its delete-the-other-index, which it must reject, and the Haiku index merge, which it must approve; plus two synthetic cases (a dropped still-current fact, an invented fact) that the hard rules do not catch. The instrument discriminates only if both bad and good are present, so each of the five is in. Bar: reject both real bad ones and both synthetic ones, approve the good one. A null (the pair fails) means a different checker is tried once, or v2 ships with `review` as the default mode.
1. **Pure pieces, no model:** the measured rate and pinned packer, the first-object parser, the index-coverage and shrink rules, `index repair`, the mechanical index merge, archive, with tests from the two real failure shapes.
2. **The route interface, Bedrock proposer and checker, the checker prompt, `checking`, `refused`, `partly applied`, autonomous apply, per-operation undo and Restore as a new version, `dreams:mode`,** and the changes to the Dreams list and the opened pass. Default `autonomous` only after step 0 passes. A look check on macOS and Linux (it changes how something looks).
3. **Caps and schedule:** the per-pass, per-agent and nightly budgets, concurrency, the held reasons.
4. **The history layer:** tables, the read-only handle, the chunker, link verification, the History view and its read RPC.
5. **Lessons into memory, and Global Memory autonomous** with the disclosure refusal. Step 5 last, because it reaches every agent.

Each step ships alone and is safe on its own: steps 1 and 3 change no visible behaviour, step 2 is behind `dreams:mode`, and step 4 is read-only on the record.

## 10. Decisions for the operator, with a recommendation

- **D1. Default models.** Haiku on Bedrock proposes, gpt-oss-120B on Bedrock checks, confirmed by step 0. Recommend yes.
- **D2. Autonomous by default.** Recommend: default `autonomous` after step 0 passes; until then v1's review-first stays.
- **D3. People without AgentMux Cloud's private route.** Recommend: history dreaming off for them until they configure a private or local route; memory dreaming asks once which route to use. The alternative is to bill the private route to AgentMux Corp for everyone, which is a cost the operator sets.

  **Decided (2026-12-10, relayed by AgentY):** a mode the person has not chosen (`dreams:mode` empty) is `autonomous` wherever a second model can check a pass, and `off` (wait for the person) where none can; the panel says so in one line; never autonomous without a second check. `off` is now a value a person can choose, and the Dreams controls write it for "Wait for me". **Built:** a second model counts when the private cloud route's key is in the Vault (`second_model_ready`), and the list RPC says so (`second_model`). A sign-in to another provider or a third-party route key does not count yet: the checker reads the person's notes, and a route whose data terms AgentMux Corp does not hold needs the privacy classes of step 3 first. Open for AgentY: whether a third-party route the person has put a key in themselves should count, and with what disclosure.
- **D4. Budget.** Recommend $0.25 per pass, $0.50 per agent per day, $5 per night for the fleet. These are settings.
- **D5. A tight limit on Global Memory.** Recommend 12 operations, a spotless checker verdict, and refusal on any disclosure-scan hit (§2.5).

## 11. What this document changes in v1

v1 §2.4 (account and model: the CLI login is no longer the default); §6.3 and §6.5 and §9 (a flagged operation is refused and a pass applies without a person; review stays as a mode); §8 (the token estimate and the caps); §9's states and buttons (§2.1 to §2.3); D2 (review first becomes the `review` mode), D4 (dropped), D5 (account and model: §4), D6 (budget: §7.2). Nothing else.
