# Pollination: knowledge moves from the agent that picked it up to the specialist who owns it, and a lost agent is pollinated, then retired

**Status:** active. Approved 2026-12-14; written for task #50183, built as #50184 in the steps of §12 (R1 first, then M1, then P1 to P3). Step R1 is under way: the retirement shell.
**Author:** Loap-3@narko (2026-12-14), from `origin/main` at `79e2ec9163`.
**Scope:** `crates/srv-core/src/backend/memory/` (the dream passes it extends), the agent store (offers and retirements), the registry's retire path, the portable-agent archive, and the Dreams pane plus a Retired list in My Agents. No code in this document.
**Builds on:** `SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md` (passes, the cross-provider check, the history layer, caps), `SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md` (the seat's area is what a specialty is), `SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md` (the portable archive), `SPEC_AGENT_DELETE_2026_09_16.md` (what delete does and does not).

Words. A **source** is the agent whose memory holds a fact that belongs elsewhere; a **receiver** is the specialist it belongs to. An **offer** is one fact, copied whole and verbatim from the source's memory, put in front of the receiver. A **receipt** is the receiver's recorded answer (kept, merged, declined). A **pointer** is a line in the source saying where the fact now lives. A **sweep** is a pass over a lost agent that offers everything worth keeping. **Retiring** an agent is stopping it, archiving it and hiding it, reversibly; it is never a delete.

## 0. Summary

- **Layers.** Condense makes one conversation smaller (lossless, no model). A dream organizes one agent's own memory and history. **Pollination is the layer above: it moves knowledge between agents.** It is built out of dream passes, not beside them: an offer is written by the source's pass and decided by the receiver's pass, with the same two checks, the same record, the same undo.
- **Offered, never pushed.** A fact leaves no agent on the sender's say-so. The receiver's own pass keeps, merges or refuses it, with the second-provider check, and records where it came from.
- **No fact is lost on the way.** The source keeps its copy until a receiver demonstrably holds the fact (a hard rule in srv, not the model's judgment). Undo of a hand-over restores both sides in one step.
- **A specialty is a seat's area.** An agent with no seat neither sends nor receives (one exception: the sweep of a lost agent, §6). Matching is a cheap shortlist made by srv, then the proposer's judgment inside the pass it is already running: no extra model call for the source.
- **A lost agent is pollinated, then retired, and nothing is deleted.** Candidates are found by rules (stopped, no task, no one reports to it, idle for days). Retirement shows a countdown with a veto, writes a restorable archive, and hides the agent. Deleting a retired agent for good is refused until it has been pollinated. A stopped or archived agent is read without starting it: no session, no tokens on its own account.
- **Seen at a glance.** A quiet status bar pill shows passes running, offers waiting and retirements counting down; a metrics view shows memory size and growth, fragmentation (four counts, defined in §7a.3), passes, offers and lost agents per agent and for the swarm, with a trend, cost, and every number a link to its record. Both are counted from tables srv already keeps; neither calls a model (§7a).
- **Cost.** An offer adds about 300 tokens to the source's pass and, in the worst case, about 4,000 to the receiver's. A sweep costs a few ordinary passes. All of it inside Dreams v2's per-pass, per-agent and nightly caps.

## 1. What exists, and what is missing

| Need | Exists | Where |
|---|---|---|
| A specialty per agent | yes, one line | the seat's `area` (at most 120 characters), `role`, `qualifier`; `Agents list` shows it, also for LAN peers |
| A pass that organizes one memory, applies on two checks, records a diff, undoes | yes | Dreams v2 steps 1 to 3a, merged |
| Reading an agent's memory without a session | yes | `SelfOwner::Uid(uid)` resolves an agent's memory folder from its id, running or not |
| Reading an agent's condensed history without a session | yes | the read-only record handle (`RecordHandle::sessions` / `read`), keyed by uid |
| A history layer of decisions and outcomes | not yet | Dreams v2 step 4 |
| A reversible way to hide a definition | yes | the registry's `retire` / `unretire` tombstone |
| A restorable copy of a whole agent (definition, memory, conversation) | yes | the portable-agent archive (`agent_archive`) with a definition allowlist |
| A delete that purges dependents | yes | `agent_def_delete`; it is final |
| Moving a fact between two agents | **no** | this spec |
| Finding and retiring lost agents | **no** | this spec |

## 2. Settled: what a fact is, and where a fact may come from and go to

**2.1 Sources and receivers.** Personal Memory notes only, in v1. A history-layer entry (Dreams v2 step 4) may be offered once that layer exists; it travels as its own text (a decision, an outcome, a fact learned), never as a link into the source's conversation, because no agent reads another agent's conversation (Dreams v2 §8 keeps that out of scope, and this spec does not change it). **Global Memory is neither source nor receiver:** it is already everyone's, and a lesson reaches it only from its own passes (Dreams v2 §5.6).

**2.2 Which notes are eligible.** A note of type `project` or `reference`. Never a `user` note (it is about the person) or a `feedback` note (a person's guidance on how this agent should work). A note with no type is not offered in v1 (the build measures how many notes that is; a large share would be a reason to revisit). A note whose frontmatter says `pollinate: false` is never offered, and a setting `pollination:enabled` (per agent, default on) turns an agent's sending and receiving off.

**2.3 What never moves**, checked by srv before the model sees anything and again before an offer is stored:
- a note that `redact_secrets` changes, or that holds anything shaped like a credential: the whole note stays, no redacted copy is offered;
- text that is not the source's own trusted text: web pages, mail, Jekt bodies, tool output (Dreams' trusted-text rule); a note already marked as received by pollination (§5.4: one hop only);
- anything to or from an agent of another person (`person-verified`), and anything that would leave the person's own machines over a path that is not end to end signed (§8);
- a fact whose text trips a risk flag (a command, a URL, a credential, a marker, a widening of what an agent may do, an identity or permission note). The flagged offer is not dropped: it becomes a **pointer offer** (§5.3), which carries no content.

**2.4 A receiver is a seat with an area.** A leader may receive facts about an area it leads; a worker with an area may receive; a stopped agent may receive (its next pass reads the offer). A retired agent receives nothing (§9.6).

## 3. Settled: how a fact is matched to a seat

Two stages, so the model is spent where judgment is needed and sees only what it needs.

**3.1 srv shortlists (model-free).** For each eligible note, srv scores every candidate receiver by the overlap of the note's own title, description and body words with the receiver's area, qualifier and display name (a plain token overlap, stop words dropped, the source's own area subtracted). It keeps the top **5** with a score above a floor, never the source itself. No candidate: no offer for that note. This keeps the prompt small and means a note nowhere near any area is never even considered.

**3.2 The proposer judges inside its normal pass.** The source's dream prompt gains one short block: for each note with a shortlist, the candidate receivers as `name, role, area line` only (never their memories). The proposer may add an `offer` operation: the note, the receiver (which srv checks is on that note's shortlist), a one-line reason, and an **intent**: `share` (the source keeps the fact, the default) or `hand over` (the source will replace it with a pointer once a receiver holds it). The text of the offer is not the model's: srv copies the note, whole, from the source's file at its current version. A note too long for an offer (more than 2,000 characters) is not offered; it is never cut.

**3.3 Why not keywords alone, and why not the model alone.** An area line is one short sentence; a keyword match alone misses a fact written in other words, and one that matches by accident offers noise. A model alone would have to be shown every other agent's area for every note, costs a call, and is the input an attacker would want to shape. The shortlist bounds what the model can name; the model removes the false matches; srv verifies both.

**3.4 What a leader does.** A leader is a receiver like any other, for the area it leads. The reverse case (a leader looking for a result that two workers hold in their reports) is served by a **pointer offer** from each worker to the leader: the leader's memory gains "result of X: see Worker A, note name", and the leader's pass keeps or refuses it like any offer.

**3.5 Two destinations: a specialist, or Global Memory.** Pollination and the Dreams Global step are one routing step. Each lesson a dream finds goes one of two ways:
- **Specialist knowledge** is offered to the agent whose seat area it matches, as §3.1 to §3.4 say.
- **A general lesson** is proposed as an entry of Global Memory, through the Dreams Global path (Dreams v2 §2.5) and no other: that path is the only way anything is written to Global Memory. The person approves each entry; it is never applied on its own (Dreams v2 §2.5 keeps Global review-first until its disclosure scan exists).

The bar for "general" is high. It holds only when the lesson showed up in the work of two or more agents, or when not knowing it cost real time. Anything less goes to the specialist, or to the leader when no seat matches. An entry proposed this way carries the "share with limited providers" mark of the privacy-level spec, off by default, so a person chooses before it reaches a provider with a lower privacy level. The Pollination tab in Mind shows both kinds: offers between agents, and entries proposed for Global Memory. Adding an entry is the one thing the Global Memory tidy pass never does (Dreams v2 §2.5); an entry proposed by this routing is the only addition, and it is a proposal for a person, not a write.

*As built (P1, a lesson to Global Memory; `memory/pollination_global.rs`, `app_api/dream_routing.rs`).* With `pollination:enabled` on, a lessons pass (which already runs on the private cloud route only) is told of the second destination and the bar for it, and may add `"global": [{title, text, reason, source, quote}]` to its answer, at most two. srv holds each to the rules: the quote must be letter for letter in a conversation the pass read (a person's or the agent's own, never a note or an offer) and at least as long as any evidence quote; the entry meets `global_dream::proposal_text` (one-line title that no entry or waiting proposal has, not about security or for people outside the machine, 1 to 1500 characters of instructions, no word shaped like a secret, the words kept exactly); and it carries none of the `risky:*` flags (a command, a link, a credential, a marker, a rule that lets an agent act without asking). What passes becomes one Global dream of its own (`<pass id>-global`), `ready`, with one `add` operation per entry, named in the pass's entry; nothing is applied, and applying it is the person's, through the same apply and undo as any Global dream (Dreams v2 §2.5, step 5c-3a). A new entry is shared with no limited provider until the person marks it. A pass that cannot read Global Memory's titles proposes nothing. Showing these in the Pollination tab, and the Dreams rows that apply them, are the next step (5c-3).

## 4. Offers: the record

An offer is a row in srv's store, never a file in either memory. It holds: an id; the source and receiver (agent uids); the source note's name and the version id it was copied from; the text and its hash; the kind (`fact` or `pointer`); the intent (`share` or `hand over`); the proposer's reason, marked as the source's claim; the source's dream and operation; the receiver's dream and operation once decided; the state; the receipt.

States: `offered`, `accepted` (kept as a new note), `merged` (folded into an existing note), `declined` (with the reason), `expired`, `withdrawn` (the source's note changed, or the source took it back), `undone`. An offer open for **30 days** expires. A declined offer's hash is remembered for **90 days** so the same fact is not offered again to that receiver.

*As built (P1d, the source's side; `memory/pollination_give.rs`).* With `pollination:enabled` on, a personal memory's ordinary pass is shown, after `TARGETS`, each note it may offer (`classify`) that has at least one agent on its shortlist (at most 12 notes, never an index or a conflict copy), with those agents' ids, names and areas; a pass whose agent has no area of its own, and every retired agent as a receiver, are left out. The model's answer gains `"gives": [{"file", "to", "intent": "share|hand_over", "reason"}]` and writes no text: `plan` checks the note was shown, the agent is on its shortlist, the intent is one of the two, nothing is given twice and no more than 6 are given, takes the note's own text (a flagged or over-long note only its description, as a pointer), and the store places the offer, where the caps and the no-echo rule hold again. What was not given is named in the pass's entry with why. The offer is made when the pass is recorded; nothing changes in the source's memory.

*As built (P1b).* The record is the table `db_pollination_offers` in the identity store beside the record of Dreams (storage `pollination_offers.rs`), created on every open with no schema version bump. Placing an offer is one transaction that holds the rules whatever the caller does: from one agent to another, a fact or a pointer, shared or handed over, never over 2,000 characters, made inside a pass; at most 6 offers per source pass and 20 open per receiver; a text is not offered to an agent while an offer of it is open or for 90 days after the agent declined it (`pollination_match::may_offer` reads the stored rows); and a fact is never offered back to an agent it was accepted or merged from. A state moves only along `offered` to `accepted`, `merged`, `declined`, `expired` or `withdrawn`, and `accepted` or `merged` to `undone`; a second pass deciding an offer a first one already decided is told no. A receiver pass reads its open offers oldest first, at most 8; a source reads what became of its offers since a time; a sweep marks the open offers older than 30 days `expired`, and a fact offer whose source note's text changed is `withdrawn`. Nothing yet places an offer: the proposer, the receiver's decision and the tab come in P1c and P1d.

## 5. The receiver's decision

**5.1 In its own pass.** The receiver's next pass (nightly, after a compaction, or pulled forward by a sweep, §6) gets its open offers as input, up to **8** per pass, oldest first. They are fenced as data and labelled with their provenance: *offered by agent X (role, area), copied from its note N at version V; the source's claim of why is ...*. The receiver's proposer may: `keep` (a new note the receiver names), `merge` (into an existing note, saying what is dropped, if anything), or `decline` (a reason). Everything goes through the same hard rules and the same cross-provider check as any operation (Dreams v2 §3). The checker is shown the offered text, the receiver's note it would change, the lines dropped and added, and is asked the same questions, plus: does this contradict a current fact in the receiver's memory (§5.5).

**5.2 What the receiver's note says about its origin.** A kept or merged fact is written under a line srv adds mechanically: *Reported by X on DATE (offer ID); not checked by this agent.* with `pollinated_from` and `offer` in the note's frontmatter. The fact therefore reads, to an agent opening the note later and to the next pass, as another agent's report and not as something this agent learned or verified. The note is marked as received, so it is never offered onward.

**5.3 Pointer offers.** A pointer offer carries only the source note's name and its one-line description (the source's own text, still passed through the risk flags; if the description trips one, the offer is declined). Its receiver note is "SUBJECT: held by X, note N". Used for leaders (§3.4), for flagged text (§2.3), and for a note longer than an offer may be.

**5.4 One hop, no echo.** srv never offers a note marked as received; never offers a fact back to the agent it came from; and never offers the same text hash to the same receiver while an offer for it is open or was declined in the last 90 days. No chain of agents can carry a fact around a loop.

**5.5 A contradiction.** If the receiver already holds a fact the offer contradicts, nothing is overwritten. The receiver, as the owner of the area, keeps its own fact by default and **declines** the offer with `contradicts note N`; the checker is asked to catch a silent overwrite. The decline appears to the person as one row naming both texts and both dates, with an **Apply anyway** that writes the offered fact as a second, labelled note. A person is never asked to decide each one: the row is information.

**5.6 Review mode.** A receiver whose mode is **review first** (Dreams v2 §2.4) holds the offers it would apply, as it holds any operation, until its person looks.

*As built (P1c, the rules; `memory/pollination_receive.rs`).* The receiver's proposer never writes the offered text: it names the offer and says keep (with a note name), merge (into a named note) or decline, and srv builds the note. A kept fact is srv's frontmatter (the source's name and description and type; `pollinated_from` and `offer`), the origin line, and the source note's body byte for byte; a kept pointer says what it is about, who holds it and in which note. A merge adds the offered body under its own origin line at the end of the receiver's note, changes nothing already there, and marks the note as received. A note marked received is never offered onward (§5.4). What arrives is checked again before it is written: a credential, a risk flag, a note that was itself received, a note not typed project or reference, one over the limit, an empty one, and a pointer that is more than one short clean line are each refused (the receiver declines). The names written into srv's own lines are one line each, with no line break. §6.1 is `may_drop`: a source may drop a note it handed over only when some receiver kept or merged it and that receiver's note still contains the offered text; with no offer for hand over there is nothing to hold it to.

*As built (P1c, the receiver's answer).* A pass given offers (`Pass.offers`, oldest first, at most 8; today none, because srv hands it none until the feature is switched on) carries each as an `OFFER` block beside the files, fenced like them and read first, so an offer that does not fit the input cap is named in the entry and stays open. The instructions add a short paragraph and the answer gains `"offers": [{"offer", "decision": "keep|merge|decline", "file", "reason"}]` beside `ops`; a decision that names an offer the prompt did not carry, an offer twice, or an unknown verb is not read. `settle` turns each decision into the pass's own kind of record: a keep is an `add` and a merge a `rewrite` whose text is srv's (`received_note`, `merged_note`), with a quote of the offer as its evidence, so it passes the same per-operation checks, the cross-provider check and review as any operation the model wrote, and an offer that fails the second look is declined with the reason; a decline changes no note and ends the offer at once, with the receiver's pass and reason recorded for the source's next pass. A kept or merged offer stays open, tied to its operation, until that operation is applied.

*As built (P1c, switched on).* The setting `pollination:enabled` (default off) makes srv give a personal memory's ordinary pass its agent's open offers (oldest first, at most 8; never a lessons pass or Global Memory), with the sender's name as the person knows it. Applying the operation that carries a kept offer moves it to `accepted` and a merge to `merged`, with a receipt (the note and the hash of its text); an operation a check refused never moves its offer; undoing or reverting it moves the offer to `undone`. Applying and undoing an operation, whole or one at a time, and "apply anyway", all go through the same hook (`dream_offers`), which never fails an apply or an undo.

## 6. The source's side: pointer, hand over, and the one rule that cannot be broken

**6.1 No fact leaves its source before a receiver holds it.** srv, not the model, enforces: a rewrite or removal in the source that drops a note offered with intent `hand over` is refused unless the offer is `accepted` or `merged` and the receiver's note still exists and still contains the offered text (checked by hash of the text). Dreams v2's rule against shrinking a rewrite carries the same exception only with that receipt in hand.

**6.2 Pointers are srv's, not the model's.** When the receipt is in, the source's next pass may replace the fact with a pointer. The pointer line is written by srv from the receipt (*SUBJECT: now held by Name, note N*), like Dreams v2's `index repair`; it is an operation of its own, recorded and undoable. A rename of the receiver makes the line stale: the source's next pass refreshes it mechanically.

**6.3 Share is the default.** With intent `share` the source keeps its note; the receiver gains a copy. Whether the source later shrinks it to a pointer is its own proposer's judgment, then checked, and limited by 6.1. `hand over` is chosen by the proposer when the fact is outside the source's own work, and is the only intent a sweep uses.

**6.4 The receipt reaches the source.** The source's next pass is told, per offer, accepted, merged, declined (with the reason) or expired, so a decline is not retried and an accepted hand over can proceed.

**6.5 Undo is one step for both sides.** Undoing the receiver's `keep` or `merge` removes or restores that note and sets the offer `undone`. If the offer was a `hand over` and the source already holds only a pointer, the undo is offered **together** with restoring the source's fact (one button, two operations, both recorded), so no sequence of undos can leave a pointer to a fact that is gone. Undoing the source's pointer alone restores the source's fact and leaves the receiver's copy: a share.

*As built (P1d, the hard rule; `memory/pollination_hold.rs`).* With the setting on, srv works out before each pass of a personal memory which of its notes were offered for hand over (intent `hand_over`, a fact, offer still open, kept or merged, not declined, expired, withdrawn or undone) and are not held yet by a receiver: a note counts as held when some receiver kept or merged it and that receiver's note, read from its folder now, still contains the offered text (§6.1, `may_drop`). After the pass's other checks, an operation that would remove such a note, merge it away, or rewrite it so that the offered text is gone is dropped, with the reason in the pass's entry; the model is never asked. Anything else in the pass stands. When the offers cannot be read the rule fails closed: no note may be dropped and a rewrite must keep all it says. A declined offer frees the note.

*As built (P1d, the pointer and the undo; `memory/pollination_pointer.rs`).* Once a receiver holds a note the source handed over (the rule above lets it go), the source's next pass replaces the fact with a pointer, an ordinary `rewrite` of the note that srv builds itself: the note's name and type, its description as the subject, and one line, *SUBJECT: now held by NAME, note N*, with the note's own opening words as the evidence, so the checks, the second model, review, apply and undo hold it like any operation. It is added after the rule against shrinking a rewrite (the pointer only exists with the receipt in hand), at most six a pass, and a note another operation of the pass changes is left to that operation. The offer records the pointer's pass and operation (`pointer_dream_id`, `pointer_op_id`): a pointer that was applied once, even if it was undone since, or that waits for a decision is not written again, and one that was never applied is written again. Undoing (or restoring) the receiver's keep or merge first undoes (or restores) the pointer: the source holds its fact again whenever the receiver's copy goes, and if the source's note was edited since its pointer was written the undo stops and says which file. Undoing the pointer alone puts the fact back and leaves the receiver's copy: a share. A receiver's rename, which makes the line stale, is not refreshed yet.

## 7. What the person sees

The same Dreams section, with nothing new to approve.
- **Both agents' lists** gain a row type, **Pollinated**: on the source, *offered 3 facts (2 kept by Rafe, 1 declined by Korp)*; on the receiver, *received 2 from Korp (1 kept, 1 merged)*. Opening it shows, per offer: the text, the provenance, the diff on the receiver's side, the reason, the evidence, the checker's verdict, the receipt, and a link to the other side's row.
- **A contradiction** is one row (§5.5). **A refused offer** shows what refused it.
- **Undo** per offer, on either side (§6.5).
- **The sweep and retirement** have a **Retired** list in My Agents (§9.5): who, why, when, what was pollinated where, **Restore**.
- A badge counts refused or contradicting rows since the person last looked, as Dreams does today. Nothing else interrupts them.
- **The Atlas** already carries each agent's seat. The operator asked that it also show what an agent specializes in: a one-line area on the node at the closer zoom levels is a small, separate change for the Atlas's owner, not part of this build, and a prerequisite for nothing here (§12).
- New strings go in a `memory.pollination.*` group in `en.json` through the string-literal check.

*As built (P1, the Pollination tab; `frontend/app/view/pollination/`, `app_api/dream_pollination.rs`).* Mind → Pollination reads `agent:memory:pollination` (window only): the offers between agents, newest first, at most 50, each with both agents' names, the note, whether it was shared or handed over, how it stands (open, kept, merged, declined, expired, withdrawn or undone), the reason the source gave, why it ended, the receiver's note and whether the source now holds a pointer. A row opens to those and to the offered text. Undo is on a kept or merged offer and is the receiver's own undo of its operation (`agent:memory:dream_revert` with the pass and operation), which undoes the source's pointer first (§6.5); if a note was edited since, it says which and changes nothing. The tab says whether `pollination:enabled` is on and lists what exists either way. The same answer carries the entries a lessons pass proposed for Global Memory (`proposals`, newest first, at most 50: one row per proposed entry with its Global dream's id and state, the reason and the text), and the tab lists them above the offers with how many wait for the person; a row opens to why and the text, and a waiting one has **Review in Dreams**, which opens Dreams, where the person applies or rejects it. It does not yet show a count of refused rows since the person last looked.

## 7a. The status bar pill and the metrics view

Asked by the operator after reading the first draft of this spec: a small item in the status bar for dreaming and pollination, and a view of the state of the whole swarm's memory. Both are read-only windows on the record; they start nothing and call no model.

**7a.1 The status bar pill.** One item, `dreams`, in the status bar's own mechanism (a built-in item with drop tiers, as `SPEC_STATUS_BAR_COMPACT_SUMMARY_AND_VAULT_REQUESTS_2026_11_15.md` lays out, and the chrome-zoom rules: its size, text and popover scale with chrome zoom like its neighbours).
- **Quiet when nothing is happening:** it is not drawn while no pass runs, no offer waits, no retirement counts down, and nothing refused or contradicting is unseen. It is not drawn at all while Dreams are off and nothing is counting down.
- **What it shows, in this order, only the parts that apply:** passes running (*Dreaming 2*, with *Pollinating* when a running pass is a pollination step or a sweep), offers waiting for a receiver's pass (*3 offers*), retirements counting down (*1 retiring · 20 h*), and a dot for refused or contradicting rows since the person last looked, which is the same badge as the Dreams section's.
- **Narrow bar:** one icon and the total count, as the compact summary does; while a retirement counts down (it has a veto) or the badge is unseen, the item is kept at the last drop tier, as `agent-counts` is kept while anything waits.
- **Click:** opens or focuses the metrics view (§7a.2) at the part that applies (a running pass opens the agent's Dreams list; a countdown opens the retirement row with **Keep**).
- **No sound.** Every state it shows has a row the person can find (the rule of the compact summary spec: no attention without a row).
- **Data:** srv publishes one small event when a count changes (a pass starts or ends, an offer's state changes, a countdown starts or ends); the item subscribes. It does not poll.

**7a.2 The metrics view.** A pane in the Swarm and Atlas family, opened from the pill, the Swarm header and the Dreams section. A header row for the whole swarm, then one row per agent, sortable by any column, with the same seat badge and name as the Swarm. A 7 / 30 / 90-day switch sets the trend (a small sparkline beside each swarm number). **Every number is a link** to the thing behind it: a pass count opens the Dreams list of that agent filtered to those passes; a single pass opens its record entry; an offer count opens the Pollinated rows; a count of notes opens the list of those notes (names, with what matched them); a retirement opens its row. Nothing is shown that cannot be opened.

| Column | What it counts | Cost to produce |
|---|---|---|
| **Memory** | notes, bytes, estimated tokens; the change over the trend window | counted by srv from the memory's mirror; one scan |
| **Last dream** | when, the trigger, the result (applied, partly applied, refused, held with its reason), and what changed | the Dreams record |
| **Passes** | applied, partly applied, refused, held, failed; operations refused by each check | the Dreams record |
| **Fragmentation** | four counts, below | srv; no model |
| **Pollination** | offers made, kept, merged, declined (and why), expired, undone; received, the same; leaks moved | the offers table |
| **Lost agents** | candidates by rule, retirements proposed, counting down, done, restored | the rules of §9.2 and the retirement table |
| **Cost** | tokens by purpose (proposer, checker) and by day; dollars only as 7a.4 says | the Dreams record |

**7a.3 Fragmentation, defined so it can be counted.** No single score: a score would hide which kind of mess it is. Four counts per agent and for the swarm, each with the share of notes it touches.
1. **Duplicates.** Within one memory: a note and a conflict copy of it, or two notes whose text is the same after frontmatter is dropped and whitespace and case are folded. Across agents: the same, between notes of different agents. Near-duplicates are found by comparing sets of five-word shingles (a similarity of 0.8 or more); both kinds are counted by srv with no model.
2. **Likely outside its holder's seat.** A note whose words overlap another agent's area more than they overlap its holder's own (the shortlist of §3.1 run over the swarm). It is labelled *likely*: an estimate by overlap, not a judgment. The number that is a judgment is the count of facts passes have *offered and a receiver kept*, shown beside it as **moved**.
3. **Stale or contradicting.** *Stale* is by age: not changed for 90 days (a setting). *Contradicting* is only what passes already found: operations a checker rejected as dropping a current fact, and offers declined as contradicting a note (§5.5). The view never asks a model to look for contradictions; it shows what the passes the person already pays for have found.
4. **History not yet in the layer.** Ended sessions that have a condensed record but are not covered by a history dream (Dreams v2 step 4), as a count of sessions and bytes. Before step 4 exists this column says so and shows nothing.

**7a.4 Cost.** Tokens always, by purpose and by day. A dollar figure only where the cost is the person's own billed spend on a priced route they set up; never for a plan, and never for the private cloud route, as Dreams v2 §7.1 says. Whether the operator wants the private route's dollars shown on their own machine is a decision (D9).

**7a.5 Cheap and not cheap.** Everything in the table is counted by srv from tables it already keeps, plus one **daily snapshot per agent** (notes, bytes, the four fragmentation counts, passes, tokens, offers), written by the nightly scan and kept 90 days; that is what makes the trend cheap. Opening the view reads the snapshots and today's live counts: no model call, no agent started, no session opened, a target of well under a second for fifty agents. A **Refresh** button recomputes today's counts, still without a model. The numbers that would need a model (a true contradiction, a true misplaced fact) are never computed for the view; they appear as the passes find them.

**7a.6 Who sees it.** The person, in the app. An agent may read its own row through MuxAPI, as it may read its own history layer, and no other agent's. Strings go in `memory.dreams.metrics.*` and `statusbar.dreams.*` through the string-literal check. Both the pill and the view change how something looks, so both get the macOS and Linux look check.

## 8. Across machines

**8.1 What is the same.** An agent of the person's on another LAN or paired machine is a possible receiver: `Agents list` already carries its seat summary as `Name@host`, which is enough for the shortlist.

**8.2 What differs.** An offer to an agent on another machine travels as a **signed agent message** between the person's own machines, accepted only when its trust is proven at the receiving end (`lan-verified` or `wan-verified`); never `person-verified` (another person's agent), never an unsigned or self-declared sender, never a path through a service that could read it unencrypted. The receiver's machine stores the offer in its own store, decides it in its own pass on its own route and its own caps, and sends the receipt back the same way. The text was already scrubbed by `redact_secrets` on the way out (Dreams v2 §4.5), and the receiving machine scrubs it again.

**8.3 What is not decided here.** Whether a typed payload fits the current message format as it is, or needs a new kind, is for the build's first look at the transport; v1 of the build is **one machine** (§12), because every rule above holds without the transport.

## 9. Retiring lost agents

**9.1 Why.** Agents accumulate: test and trial agents, a duplicate of a seat, a worker whose task ended. Each holds memory worth keeping and a place on the roster. The aim is to move what is worth keeping to the specialists, and then take the agent off the roster in a way that can be undone.

**9.2 Who proposes.** Two sources, both visible:
- **srv, by rules** (no model): an agent is a **candidate** when it is not running; holds no task and has no open task in the Kanban; is not any seat's lead; is not the `super` seat; is a user-owned definition on this machine (not a template, not an agent of another person, not one whose delete AgentMux's own rules refuse); and one of: it has **no seat** and has been idle for **14 days**; or it has a seat and has been idle for **30 days**; or it is a spawned worker whose task is finished and which has been stopped for **7 days**.
- **An agent, by request** (a leader, a steward, any agent): `Agents retire` with a reason, for a case rules cannot see (a duplicate of another seat, a finished trial). It is recorded as that agent.

A proposal is not a retirement. It starts the sweep and a countdown.

**9.3 The sweep, without starting the agent.** In order, none of it opens a session or spends the agent's own account:
1. **Condense** whatever has not been condensed (mechanical, no model).
2. A **memory dream** of the agent if it is due, so its memory is organized before it is read.
3. A **history dream** (step 4 of Dreams v2), on a private route only, as Dreams v2 §4.3 requires, so the history layer exists; a lost agent with no history layer yet is swept from its memory alone and the layer is offered when it exists.
4. An **offer pass**: every eligible note, and every layer entry, is matched (§3) and offered with intent `hand over`. The agent need not have a seat for this pass: the sweep is the one case where an agent with no seat sends. Anything with no receiver goes to the agent's **lead**, if it has one, and otherwise stays in the archive (§9.4).
5. The **receivers' passes** are pulled forward, within the caps, so the countdown is not spent waiting for the night.

The route used is the memory dream's (private by default); a route that would charge the retiring agent's own account or login is never used for a sweep.

**9.4 What retirement does**, once the sweep has finished (every offer decided, or 7 days passed, the undecided ones noted) and the countdown has run:
1. Stops the agent if it is running and closes its panes.
2. Writes a **portable-agent archive** (definition, Personal Memory, conversation) to the retired store (`retired-agents` in the channel's state folder, outside any version's own), and keeps its compact history. Nothing is purged from the archive for any age.
3. **Hides** the definition with the same reversible step as "Forget agent" (`instance_set_hidden`: the agent's `user_hidden` flag and its instance record's registry tombstone), so it leaves My Agents' live list, the Swarm and the Atlas and starts nowhere. The definition row, the memory and the conversation stay where they are: the archive is a second copy, not the only one. (Found while building R1: the registry tombstone alone does not hide an agent, because the definition row in the channel's own store stays listed; hiding is the existing step that does both.) A container agent is never proposed in R1: its volumes are not in the archive.
4. Detaching what lets it act (its sign-in links and signing keys) is **not done in R1**: a hidden agent cannot be started, so it cannot act, and detaching is not reversible by Restore. The archive's allowlist keeps only named fields and carries no secret. Whether retirement should also detach is open for a later step (D6).
5. Records it: who proposed, why, when, the offers made and their receipts, the archive's hash.

**9.5 Seeing and undoing it.** A proposed retirement shows in the Swarm row and in My Agents as *Retiring on DATE (reason) · Keep*, for **24 hours** after the sweep ends. **Keep**, by anyone (the person or an agent, recorded as who), cancels it and stops the agent being proposed again for 90 days. A leader or steward may **retire now**, recorded as them. After retirement the agent is in a **Retired** list in My Agents with **Restore**: it shows the agent again (unhides it); nothing is re-imported because nothing was removed. No step of this asks only the operator, and none lets anyone speak as the operator.

**9.6 Retired agents can still be pollinated.** A stopped agent, and a retired one, is a valid source: the source reader is either the agent's memory folder (by uid) or the archive's memory part, read without starting anything. So pollination can run later for an agent retired with *archive only* (the proposer says so; recorded), and a retired agent can be swept again. A retired agent is never a receiver.

**9.7 Permanent delete stays out of this feature.** Nothing here deletes an agent: retirement is an archive, and neither the rules nor a proposal nor a countdown ends in a delete. The existing permanent delete of a retired agent remains the person's own action, not taken by any automatic step or by an agent on its own for now, and it is additionally refused until a sweep has completed for the agent, or the person has recorded **skip the sweep** with a reason. Retirement itself is reversible and needs no such gate.

## 10. Caps, cost and schedule

**10.1 Caps (all settings).** A source pass makes at most **6** offers; a receiver pass considers at most **8**; an agent has at most **20** open offers waiting; an offer's text is at most **2,000** characters; at most **3** sweeps start per night across the fleet; and every call counts against Dreams v2's per-pass ($0.25), per-agent per day ($0.50) and fleet-per-night ($5) caps. A cap hit holds the rest to the next night, with its reason shown.

**10.2 Cost.** The source's prompt gains the shortlist, about 300 tokens. A receiver with 8 offers of 500 tokens each adds about 4,000 input tokens, about half a cent at list prices. A sweep is a memory dream, a history dream and a few receivers' passes: a few ordinary passes, of the order of $0.05 to $0.50 for a large memory. These are list-price estimates from Dreams v2's measurements, to be corrected by the build's own tally; no dollar figure is shown to a person on a plan.

**10.3 When.** Offers are made in the source's ordinary passes (after a compaction, nightly) and decided at the receiver's next pass, so a hop takes up to a night; the sweep pulls its receivers forward. Dreams v2's holds apply to every pass: the person using the machine, host pressure, a closed quota.

## 11. Tests (the build writes these first)

- **Matching:** a note with no area overlap produces no offer; the shortlist never names the source; a receiver not on the shortlist is refused; a note with no type is not offered.
- **Eligibility:** `user` and `feedback` notes, a note that `redact_secrets` changes, a received note, an over-long note and a `pollinate: false` note are never offered; an offer of flagged text becomes a pointer offer.
- **The hard rule:** a source rewrite dropping a hand-over note is refused with no receipt, with a declined receipt, and with a receipt whose receiver note has since lost the text; it is allowed with a matching receipt.
- **No echo:** a received note is not offered; a fact is not offered back to its source; a declined hash is not re-offered for 90 days; two open offers for one hash and receiver collapse to one.
- **Receiver:** keep, merge and decline through the checker; a contradiction is declined and never overwritten; review mode holds; the origin line is srv's and cannot be written by the model.
- **Undo:** receiver undo of a share; receiver undo of an accepted hand over restores the source's fact in the same step; source pointer undo leaves the receiver's copy.
- **Stopped and archived sources:** a sweep of a stopped agent opens no session and uses no route tied to the agent's own account; a retired agent is read from its archive; a retired agent receives nothing.
- **Candidates:** an agent that is running, holds a task, is a lead, is `super`, is a template, or belongs to another person is never a candidate; the three idle rules fire at their thresholds.
- **Retirement:** the veto cancels and blocks re-proposal for 90 days; retire-now is recorded as its actor; restore returns the agent with its memory; permanent delete is refused before a sweep and allowed after one or a recorded skip.
- **Caps:** each cap holds its remainder to the next night with its reason; a sweep never makes a priced call over the per-pass cap.
- **Trust:** an offer from or to an agent of another person is refused; an offer arriving unsigned or self-declared is refused.
- **Pill:** not drawn while nothing runs, waits or counts down; each state shows only its own part; kept at the last drop tier while a countdown or an unseen badge exists; makes no sound; subscribes to the event and does not poll.
- **Metrics:** each fragmentation count on a fixed fixture (a conflict copy, a whitespace-only duplicate, a near-duplicate, a cross-agent duplicate, a stale note, a note that overlaps another seat); a snapshot is written once a day and read by the view; opening the view makes no model call and starts no agent; every number resolves to a record that exists; no dollar figure for the private route or a plan.

## 12. A build in steps, and what the freeze means

Each step ships alone and is safe on its own.

0. **Prerequisite:** Dreams v2 steps 3b to 5 (when passes run, the history layer, lessons and Global Memory).
1. **Retirement shell (R1).** Candidate rules, `Agents retire`, the countdown with Keep, the archive write, the registry retire, the Retired list with Restore, the delete gate (always satisfied until offers exist, or the recorded skip). R1 is built in three parts: R1a the rules and the record, R1b the actions, the archive and the loop, R1c the lists in My Agents. The proposals by rule are behind `agents:retire:auto`, off until R1c shows the countdown and its Keep, so a rule never runs unseen. It needs nothing from Dreams v2 beyond the archive and registry that exist today, so it can ship earlier than the rest if the operator wants relief from agent sprawl first. A look check on macOS and Linux (it changes how something looks).
2. **Offers on one machine (P1).** The offer table, the shortlist, the `offer` operation, the receiver's decision, the origin line, the hard rule, pointers, share and hand over, and undo, with the Pollinated rows. Behind `pollination:enabled`, default off until the first measured run (below).
3. **The sweep (P2).** The five stages of §9.3 on top of R1 and P1; the 24-hour countdown starts after it.
4. **Across machines (P3).** §8.
5. **Atlas area line** (the Atlas's owner), independent of the rest.
6. **The pill and the metrics view (M1, M2).** M1 needs only Dreams v2 as it is merged: the event, the pill, the daily snapshot, and the view over the Dreams record (memory size and growth, passes, last dream, cost, the fragmentation counts of §7a.3 that need no pollination and no history layer, links to the record). It can ship before the rest and before beta, since it is read-only visibility into a feature that already runs on its own. M2 adds the columns that depend on this spec (offers, lost agents, history not yet in the layer) as each lands. A look check on macOS and Linux for each.

**A measured first run before it is on by default.** One run on a real fleet's memory, with a cap and a stop rule, written on a lab card first: how many notes get a shortlist, how many offers the proposer makes, how many the receivers keep, and how many the checker refuses. The bar is that no offer is applied that a person reading the row would call wrong, in the sample read by hand; a null means offers stay `review`-only. The sample is read by a person, since the instrument can only count.

**Before beta.** Nothing in this spec is needed for the beta to work. It is a feature, so under the freeze it ships after beta unless the operator decides otherwise. Two parts are visibility and maintenance rather than a new capability and can be pulled ahead of beta (D7): **R1** (retirement without pollination, for roster sprawl) and **M1** (the pill and the metrics view over what Dreams already records).

## 13. Decisions for the operator, with a recommendation

- **D1. Matching.** srv shortlists by overlap; the proposer judges in its own pass. Recommend yes (§3). The alternative is keywords alone, which is cheaper and misses facts written in other words.
- **D2. The default intent.** `share`: the source keeps its fact; `hand over` only in a sweep or when the source's own pass judges the fact is outside its work. Recommend yes (§6.3).
- **D3. Who approves a retirement.** No one has to: a 24-hour visible countdown, a **Keep** that anyone can press, and a Restore afterwards. Recommend this over an operator-only approval, which would stop the roster from cleaning itself. Hold on a retirement by default only for an agent that has a seat.
- **D4. The idle thresholds.** 14 days with no seat; 30 days with one; 7 days after a worker's task ends. Recommend these; they are settings.
- **D5. Across machines in the first build.** No: one machine first, §8 as step P3. Recommend yes.
- **D6. What a retired agent keeps.** The archive, the registry tombstone and the compact history; not its sign-in links or signing keys. Recommend yes. The alternative keeps them, which makes a retired agent still able to act if its definition is restored by mistake.
- **D7. Pull R1 ahead of beta.** Recommend yes (AgentY's recommendation too): retirement without pollination is archive and hide, reversible, and it relieves roster sprawl now. M1 (the pill and the view over what Dreams already records) can go with it. Pollination itself stays after beta.
- **D8. Fragmentation as four counts, not one score.** Recommend yes (§7a.3). A composite would hide which kind of mess it is, and its weights would be made up. If the operator wants one headline number, it is the share of notes touched by any of the four.
- **D9. Dollars in the metrics view.** Recommend tokens only, as Dreams v2 §7.1 says. If the operator wants the private route's dollars on their own machine, that is a setting that is off by default and never shown to anyone else.

## 14. What this document changes elsewhere

Dreams v2: a dream pass gains the `offer`, `keep`, `merge offer`, `decline` and `pointer` operations (§3.2, §5, §6.2), and the memory prompt gains the shortlist block; §3.1's rule on shrinking a rewrite gains the exception of §6.1; §8 still holds (a dream reading another agent's history is out of scope: an offer carries the source's own derived text only). The agent delete spec: a permanent delete of a retired agent is gated on a sweep (§9.7). Nothing else.
