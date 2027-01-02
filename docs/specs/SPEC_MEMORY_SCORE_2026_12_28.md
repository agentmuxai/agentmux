# A memory score: how much of what agents wrote down can still be found and used, and whether dreaming and pollination make it better

**Status:** active — shipped: the dream checker fix it needs (PR #11781), and step 1, the score, with this change. Left: steps 3 to 6. The view of §7 is replaced by a dashboard designed separately.
**Author:** AgentY (2026-12-28), from `origin/main` at `7c0895a2d1`.
**Scope:** `crates/srv-core/src/backend/memory/dream_score.rs` and `dream_metrics.rs`, the daily snapshots, the triggers of a pass, and Mind > Metrics. No code in this document.
**Changes:** `SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md` §7a.3, which chose four counts and no single score. The counts stay; this adds one number above them.

Words. A **note** is one file of an agent's memory. The **index** is `MEMORY.md`, which an agent is given at every start; it is not a note. A **pass** is one dream over one memory. An **offer** is a note that pollination puts in front of another agent.

## 0. Summary

- **One number, 0 to 100: the share of the text an agent has written down that it can find and use.** 100 means all of it. Text that can't be used has exactly one reason, so the number and its reasons always add up to 100.
- **No model, no weights to argue about.** It is counted from the files, with the limits AgentMux already applies when it gives an agent its memory.
- **Dreaming and pollination are scored apart.** A tidy memory that sits with the wrong agent and an untidy one with the right agent are different problems.
- **A pass is judged by the points it gained and by what it cost,** and a pass that loses a fact is a failed pass whatever it gained.
- **A question test, run now and then, keeps the number honest:** how many notes must an agent open to answer a question its notes can answer?
- **The score decides which memory dreams next.** Today only a memory that changed gets a pass, so an old mess is never looked at.

## 1. What exists, and what it misses

`dream_metrics.rs` counts notes, bytes, notes with a near-identical twin (four fifths of their five-word runs in common), and notes unchanged for 90 days. srv saves these once a day per agent, and Mind > Metrics shows the trend.

The two fragmentation counts can stay at zero while a memory is nearly useless. They see none of these:

1. **A note too long to take in.** Past 8,000 characters AgentMux already asks the agent to split a note (`fit.rs`). An agent is given one line for each note and opens what it needs, so a long one costs that much more to use; nothing of it is cut off. A running log that nobody cuts is the usual case, and it can be most of a memory.
2. **A note the index doesn't name.** The agent has to guess that it exists.
3. **A passage repeated inside otherwise different notes.** Neither note is a twin of the other.
4. **Text that sits with the wrong agent.** The earlier spec planned a count for this; it isn't built.

A trigger queues a pass only over a memory that changed since its last pass (`dream_triggers.rs`). A memory that is untidy and quiet is therefore never tidied.

## 2. The dreaming score of one memory

Each note's text is split into what can be used and what is lost. Every character is counted once, under the first reason that applies:

| Order | Lost because it is | How it is counted |
|---|---|---|
| 1 | **replaced** | the whole of a conflict copy of a note |
| 2 | **repeated** | the share of the note's five-word runs that an older note of the same memory already has |
| 3 | **too long** | what is left above 8,000 characters |
| 4 | **not listed** | half of what is left, when the index doesn't name the note |

**Score = usable characters ÷ all characters × 100**, rounded down.

- **Half, not all, for a note that isn't listed:** AgentMux also names files the index leaves out, as far as there is room, so such a note is harder to find but not gone. This is the only number in the formula that is a judgment (decision D1).
- **The limits are the ones in `fit.rs`,** read from there, so the score changes when AgentMux learns to give an agent more.
- **Age is not a loss.** An old note can be right. Notes unchanged for 90 days stay a count beside the score.
- **Size is not a loss** but is shown beside the score, with its change over 7 days. A large memory whose notes are short and listed works.
- **An empty memory has no score,** not 100. Under 2,000 characters the score is shown muted: one unlisted note would swing it by half.
- **Read the folder, as the snapshot does,** not srv's stored copy of the notes. The two can differ for very long files.

**Example.** An agent has 100,000 characters: one log of 48,000, two conflict copies of 1,000 each, and 50,000 in short notes, of which 10,000 aren't listed.

| | Characters | Points |
|---|---|---|
| Usable: 8,000 of the log, 40,000 listed, half of the 10,000 | 53,000 | **53** |
| Too long | 40,000 | 40 |
| Not listed | 5,000 | 5 |
| Replaced | 2,000 | 2 |

The person reads: "53. Cutting one long log would bring 40 points."

**The fleet's score** is usable text of all memories ÷ all text of all memories. It is not the average of the agents' scores: ten small tidy memories would hide one large untidy one. Beside it stand the median agent and the one memory that costs the most points.

## 3. The pollination score

It answers one question: does each note sit with the agent whose area it belongs to, and only there?

**In the first version, two things that are certain:**

- **Held twice across agents:** the share of text that another agent's memory has too. Five-word runs again, over all memories.
- **What became of offers:** made, kept, merged, declined with the reason, expired. With no offer made in the window, the view says "No offers yet", and when pollination is switched off it says that. It never shows 100 for "nothing happened".

**Not in the first version: a count of misplaced notes by matching words.** The shortlist of `pollination_match.rs` finds agents a note *might* concern, which is what an offer needs. As a measure it is wrong: tried on real memories, it called most eligible notes misplaced, among them notes about their holder's own work. A note about a release shares words with every agent that takes part in releases.

**Second version: a judged sample.** Once a week, a model is shown up to 40 notes, drawn at random by size, each with the area lines of the agents and never with whose memory it is from. It names the agent the note belongs to, or none. The score is the share that already sits with that agent, and it is shown with its sample size ("31 of 40"). Notes about the person, guidance to the agent, and notes marked private never go in, as with offers.

A person checks 20 of those answers before the number is shown at all. Below 17 right, it stays hidden.

## 4. The question test: fragmentation as an agent feels it

The score counts files. The test asks whether the knowledge comes out.

1. **Questions.** From notes drawn at random, a model writes up to 20 questions per memory whose answer is a short exact string in the note: a number, a name, a path, a date. srv keeps a question only if the string really is in the note. The set is kept, so later runs compare; a question whose note was rightly retired is replaced.
2. **The run.** A small model is given only the index, as an agent is. It may open notes one at a time, at most eight, and then answers.
3. **The result.** Answered: the exact string is in the answer. Two numbers: **found** (share answered) and **notes opened** (average over the answered ones). One is ideal; three means what belongs together is spread over three files.

It runs once a month per memory and when a person asks, on a local model or a plan already paid for; never on a paid route unless the person chooses one, and never as part of an ordinary pass. Questions and answers stay on the computer with the notes.

The test is what catches a gamed score. Cutting a long log into fifty listed pieces raises the score of §2 and leaves **notes opened** where it was, or makes it worse.

## 5. Judging a pass

For every pass that proposes a change, srv computes the score before and after. After an applied pass it is recorded; for one waiting on a person it is shown as "would bring +12".

| Shown | Counted as |
|---|---|
| **Gain** | points after minus points before |
| **Cost** | tokens, from the record; per point gained |
| **Applied** | changes applied ÷ changes proposed |
| **Nothing to do** | passes that proposed nothing, as a share of all passes |

**A pass must not lose facts.** Before applying, srv collects the exact strings of the text a pass removes or rewrites: numbers of three or more digits, dates, paths, links, names in code marks, quoted words. Each must still be in the memory or in the archive the pass writes to. Missing ones are listed on the change, and the change waits for a person. This needs no model, and it runs on every pass, so deleting notes can't pay. Frontmatter and the names of the memory's own notes are not counted. The archive is `memory-archive/` beside the memory folder, one file per pass and note. Only a whole note retired as finished goes there, and only for it does the archive count; Global Memory has none. Undo takes the note out of it again.

Retiring to the archive takes text out of the memory, so it does raise the score. That is wanted for a finished log, and the archive keeps it readable. The number of characters archived is shown with the gain.

## 6. The score chooses who dreams next

- **A second reason for a pass:** a memory whose score is under 70 and that has more than 40,000 characters, once in 7 days, also when nothing changed.
- **Order:** most lost characters first. A small memory at 50 waits behind a large one at 80.
- **What the pass reads:** the notes that lose the most, not only the changed ones, within the limits a pass has today. A log too long for one pass is taken in parts, oldest first, and says how far it got.
- **It stops when it doesn't help:** two passes in a row under 1 point, and this reason rests for 30 days for that memory. The view says so.

The groups, the limits on spending, the review mode and the checker stay as they are. An agent outside every group gets no pass from this either.

## 7. What the person sees

In **Mind > Metrics**, at the top: the fleet's dreaming score with its 30-day line, and beside it pollination as §3 says. Below, one row per agent, lowest first:

> **Fern** &nbsp; 53 &nbsp; ▁▂▃ &nbsp; 100 KB &nbsp; *40 points: 1 note too long* &nbsp; last pass +6

- **The score is a link** to the four reasons with their points; each reason opens the list of the notes behind it, the largest first, each with the points it costs.
- **No colour by grade** except under 40, with the word "low". The words carry it.
- **"Dream now"** stays where it is and gains what it is expected to work on.
- **An agent reads its own score** through MuxAPI, with its reasons, and no other agent's. It may tidy its notes itself; that counts the same as a pass.
- **The one-line note an agent gets when its memory is too large** gives the score and the largest reason instead of a list of names.

## 8. What it costs

- **Score:** the files are read for the snapshot already; the five-word runs are computed there too. Target: 100 memories with 3 MB of text in under 2 seconds, off the async threads, every six hours as now.
- **Storage:** eleven small columns on the daily snapshot, kept 90 days.
- **Guard of §5:** plain text search, on passes only.
- **Question test and judged sample:** the only parts with a model. Both off until a person turns them on and picks the model.

## 9. Build steps

Each is useful alone.

1. **Score and reasons** in `dream_score.rs`, the snapshot columns, the MuxAPI answer for an agent's own memory. Older days have no score and show a gap.
2. **The view** (§7). Pictures of the running app before it merges.
3. **Gain, cost and the guard** (§5).
4. **Choosing who dreams** (§6). Only after step 3, so that no pass runs more often before it is known not to lose anything.
5. **The question test** (§4).
6. **The judged sample** (§3).

## 10. Tests

- The table of §2 gives 53, and its reasons add up to 100. So do those of any random memory (property test).
- Each reason alone, and a note that several apply to: counted once, under the first.
- A repeated passage counts against the newer note; two identical notes lose one of them, not both.
- An empty memory has no score. A memory of listed short notes has 100.
- Fifty tidy small memories and one large untidy one: the fleet's score follows the text.
- A pass that removes a note whose number appears nowhere else is stopped by the guard, and the string is named; the same pass that archives the note goes through.
- An untidy memory with no change gets a pass once in 7 days, and rests after two passes without a gain.
- Pollination switched off, on without offers, and on with offers read differently.
- 100 memories with 3 MB: time measured on a live instance, from its log.

## 11. Decisions

| | Question | Recommended |
|---|---|---|
| D1 | How much of an unlisted note counts as lost? | Half |
| D2 | One number, or dreaming and pollination apart? | Apart; no combined number |
| D3 | May the score start passes by itself (§6)? | Yes, in the existing groups and spending limits, after step 3 |
| D4 | Which model for the question test? | A local one if it answers 9 of 10 on a tidy memory; otherwise a plan already paid for |
| D5 | How far first? | Steps 1 to 4, then look at the numbers for two weeks before 5 and 6 |
