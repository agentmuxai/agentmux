# Spec: the Supervisor, refined from what it has actually done

**Status:** active: the Supervisor shipped in PRs #10073 to #10106; this spec's fixes and cuts, D7a first, are built in the change that adds it, and what is marked new is left until after the beta. Approved 22 December 2026, with the decisions in section 5. Public spec: counts and patterns only; no quotes from the person, host names, agent names or task numbers.

Refines `SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md`. Code references are to `crates/srv-core/src/backend/supervisor/` unless a path says otherwise.

## Summary

**The Supervisor is cheap and mostly right, and it rarely changes anything. Make it do less, and make the little it does correct.**

- Over 7.3 days it took 6,664 decisions about 35 agents. It sent a continuation 38 times.
- Its most common verdict, waiting (83%), was right in all 30 turns sampled, and changes nothing.
- More continuations were stopped by a keyword check than sent (52 against 38), and each of those raised a false "needs you" alert.
- Of the sent continuations that could be traced, fewer than half led to real work.
- A plain timer that nudges a quiet agent holding a task got real work from one note in three (25 of 79), with no model call at all.

The design: judge only an agent that has stayed quiet, never turn a veto into an alert, stop judging what code already knows, and record what each continuation did so the next review has an answer.

## 1. History

### 1.1 What was measured, and its limits

- The durable decision log of one machine, read only: 15 to 22 December 2026. 6,664 rows, 35 agents.
- Joined to agent transcripts for 16 of the agents (1,392 judged turns). Agents in containers and on harnesses other than Claude were mostly not read.
- Verdicts were graded by one reader from the agent's closing message. Not blind, and small samples.
- Nothing was replayed through the judge.
- The log grew while it was read, so the harness and seat splits add up to 3 more than the total.

### 1.2 What it did

| Decision | Rows | Model call |
|---|---:|---|
| waiting | 2,892 | yes |
| needs_user | 516 | yes (52 of these were a "continue" turned into this, below) |
| continue | 39 | yes (38 sent) |
| blocked | 23 | yes |
| done | 15 | yes |
| no verdict | 229 | yes, failed (6% of calls, all for Claude agents) |
| waiting for its own background work | 897 | no |
| not judged: the agent's daily cap | 1,918 | no |
| not judged: a fleet cap | 104 | no |
| mode changes, stuck flags and the rest | 31 | no |

- **Mode:** all Steady. Drive was never used.
- **Harness (rows):** Claude 5,751; DeepSeek 725; Grok 149; Copilot 22; Hermes 13; Antigravity 4; Pi 3. DeepSeek's: 450 waiting, 24 needs_user, 1 continue, 250 not judged for a cap.
- **Seat (rows, continue, needs_user):** workers on the host 5,275, 28, 465; workers in containers 1,127, 10, 33; one other seat 265, 1, 18. No leader is in the log.
- **Cost:** 7.85M tokens in and 1.33M out, about 2,250 and 380 a call. About **$1.45 for the week** at the list price of the judge model ($0.10 and $0.50 per million); a routed provider's bill was not checked.
- **Caps:** the per-agent cap of 60 a day was reached on 35 agent-days, leaving 330 agent-hours unjudged (median 9 hours each time). The fleet cap ran out once, and nobody was judged until the next day.

**What started the judged turns** (matched turns only):

| Started by | Turns | continue | needs_user |
|---|---:|---:|---:|
| a review or CI notice | 542 | 0.2% | 12% |
| another agent's message | 506 | 0.8% | 28% |
| its own background work | 148 | 1.4% | 30% |
| a system note | 110 | 0% | 45% |
| the person | 52 | 0% | 77% |

A turn that answers the person ends with the person reading it. All 52 came out as waiting or needs_user.

**How long agents stayed quiet after a judged turn:** 44% got their next input within 2 minutes, 70% within 10, 76% within 15. Only 7% were still quiet after an hour.

### 1.3 How good the verdicts were

| Verdict | Sample | Right |
|---|---:|---|
| waiting | 30 | 30. Each was waiting on something real: CI, a review, a merge queue, another agent, a timer |
| needs_user | 30 | 20; 8 wrong, 2 unclear. Without the keyword vetoes, 20 of 26 clear cases (77%) |
| keyword veto | 15 | 0. None of the agents was asking the person anything |
| continue (sent) | 8 traceable of 38 | 3 led to work; 4 did nothing; 1 unknown |
| done, blocked | 4 (only 1 done could be matched) | 4 |

- **Why continuations did nothing:** the agent was rightly waiting on something the Supervisor could not see (a run on another computer, a research helper), or had stopped on purpose so it could be restarted.
- **Why needs_user was wrong:** the agent was reporting, not asking; it offered an optional "tell me if"; or the decision was its leader's, not the person's.
- **Repeats:** 23% of needs_user verdicts repeated an ask from the same agent in the last six hours.

### 1.4 Misses

- In 1,392 judged turns the person never had to type "continue" or ask for status afterwards.
- AgentMux's quiet watch (a note to an agent that holds a task and has run nothing for 15 minutes) fired 79 times. 25 led to real work, 41 only to a status or board update.

| Supervisor's last decision in the hour before the note | Notes | Led to work |
|---|---:|---:|
| none | 39 | 12 |
| waiting | 18 | 3 |
| not judged, cap reached | 14 | 6 |
| needs_user | 7 | 3 |
| background wait | 1 | 1 |

So the misses come from caps and from the Supervisor only looking when a turn ends, more than from wrong "waiting" verdicts.

- **Hung turns:** 6 flagged, none cancelled (all Steady).

### 1.5 Defects that count as history

Found by reading the code, not reproduced:

1. A leader's stop is not honoured by a continuation already waiting; only the person's stop is.
2. A pane's mode stays behind when its agent leaves, and the next agent opened there inherits it.
3. A continuation refused because the person typed in the last two minutes is dropped for good, with no "finished" notice and no log row.
4. The keyword veto reads the titles of the tasks the agent holds (`watcher.rs`, `hold_at_tripwire`). An agent holding a task with "release" or "delete" in its title can never be continued, and alerts the person each time.
5. The send checks (an open question, a queued message, recent typing) run after the judge call has been paid for.

## 2. Learnings

| # | Learning | Evidence |
|---|---|---|
| L1 | A turn's end is the wrong moment to judge | 76% of judged agents had new input within 15 minutes |
| L2 | A veto must not become an alert | 52 alerts, 0 of 15 sampled wanted the person |
| L3 | The costly mistake is the alert or the push, not the judge call | about $0.0004 a call |
| L4 | Waiting is mostly knowable from state | 30 of 30 waits were on something observable; a third of waiting turns had sent a message or set a wake-up |
| L5 | A continuation fails when the wait is out of sight | the 4 that did nothing |
| L6 | A cap that stops all looking creates real misses | 6 of 14 quiet-watch notes after a capped turn found work |
| L7 | Looking only at turn end misses the agent that simply went quiet | 39 quiet-watch notes with no decision in the hour before, 12 with work |
| L8 | Nobody can say yet whether continuations pay | the log records that one was sent, not what followed; only 8 of 38 could be traced |

## 3. Research

| Source | What it says | For us |
|---|---|---|
| [Claude Code `/goal`](https://code.claude.com/docs/en/goal) | A small model judges each turn; it skips while background work runs, checks in after 30 minutes and backs off | Fits: skip what is known to be waiting; judge later, not now |
| [Claude Code Stop hooks](https://code.claude.com/docs/en/hooks) | The hook is told of background tasks and scheduled wake-ups; a hook that keeps continuing with no tool use is overridden | Fits: free facts for "waiting". Only for harnesses that expose them |
| [OpenAI Symphony](https://raw.githubusercontent.com/openai/symphony/main/SPEC.md) | Continues only while the tracked issue is active; restarts a worker silent for 5 minutes | The task gate fits; 5 minutes is too short for long builds |
| [Gemini CLI loop detection](https://raw.githubusercontent.com/google-gemini/gemini-cli/main/packages/core/src/services/loopDetectionService.ts), [OpenHands stuck detector](https://docs.openhands.dev/sdk/guides/agent-stuck-detector) | Loops are found by repeated calls and results, with a model only rarely and at high confidence | For later: needs tool events. No evidence here that loops are a problem yet |
| [Axelsson, base rates](https://people.scs.carleton.ca/~soma/id-2007w/readings/axelsson-base-rate.pdf) | When the thing sought is rare, a good detector's alarms are still mostly false | Fits: "continue" is about 1 verdict in 100, or 2 to 3 with the vetoed ones. Measure what followed, not accuracy |
| [Agreeableness bias in judges](https://arxiv.org/html/2510.11822v2) | Judges rarely reject work | A warning about "done"; our sample is too small to tell |
| [Trust or Escalate](https://arxiv.org/abs/2407.18370) | Act only above a confidence bar; pass the rest to a stronger judge | Not yet: needs a labelled set we do not have |
| [Google SRE, monitoring](https://sre.google/sre-book/monitoring-distributed-systems/) | Every page should be actionable and need judgement | Fits: an alert only for a real ask |
| [Repeated clinical alerts](https://pmc.ncbi.nlm.nih.gov/articles/PMC5387195/) | Repeated reminders are accepted less and less | Fits: one alert per ask |
| [Horvitz, mixed initiative](https://www.microsoft.com/en-us/research/wp-content/uploads/2016/11/chi99horvitz.pdf) | Act alone only when the chance it is wanted clears a bar set by the cost of each mistake | Fits: a higher bar to push or alert than to stay quiet |

The search found no source that measures early-stop or hang detection for coding agents with a verdict mix like this one.

## 4. Design

**Fix** can go before the beta. **New** waits until after it. In build order.

**D1. Record what happened (fix).** Log, per decision: what started the turn, whether the agent held a task, the judge's own verdict when something overrode it, and rows for the refusals that write none today. For a continuation, record at the next turn's end how many tool calls it made, not counting status, board and messages.
- Code: added columns in `storage/supervisor_log.rs`; `watcher.rs` (`log_decision`, `conclude`, the turn-end handler).
- Measure: share of continuations followed by at least two such calls. Today unknown (3 of 7 known outcomes).
- Cost: small; additive schema.

**D2. A keyword veto stays quiet (fix).** The Supervisor still does not continue, but shows "Held back: the next step may be yours" on the chip, with no alert, and logs the judge's verdict as `continue`. Stop scanning task titles.
- Code: `judge.rs` (`held_for_you`), `watcher.rs` (`hold_at_tripwire`), `policy.rs`.
- Measure: alerts from vetoes, 52 a week to 0; vetoes counted.
- Cost: tiny. Safety: it never pushes into what a person decides any more than today, except that a task's title no longer counts.
- After two weeks of D1's rows: decide whether to scan only the judge's reason and next step, not the agent's last words.

**D3. Two lines in the judge's prompt (fix).** "An agent that says it will act when a result arrives (a run elsewhere, a helper, another agent) is waiting." And "needs_user only when the agent asked the person something in its last message; a report, an optional offer, or a leader's decision is waiting."
- Code: `judge.rs`, `COMMON_RULES`.
- Measure: D1's continuation share; alerts per 100 judged turns (15 today).
- Cost: tiny.

**D4. Check what is free before paying (fix).** Run the send checks before the judge call. A refusal for recent typing reschedules instead of dropping (defect 3).
- Code: `watcher.rs`, `send_gate.rs`.
- Measure: judge calls that end in a refusal: to 0.
- Cost: small.

**D5. Judge a quiet agent, not a finished turn (fix).** At turn end run only the free checks. If none settles it, look again after **10 minutes**; any new turn cancels the look. The due time is kept with the pane's state so a restart does not lose it. A question asked with the question tool still pauses at once.
- Code: `watcher.rs` (reuse the cooldown timer, which this absorbs), `pacing.rs`, one setting, the chip ("looks again at 14:05"). A worker is supervised by default only while it holds a task, so the calls that remain go to quiet agents with work.
- Measure: judge calls a week, about 3,700 to about 1,100 (30% of turns were still quiet at 10 minutes); waiting's share of verdicts down from 83%.
- Cost: a real early stop waits 10 minutes instead of seconds. An ask that another message buries within 10 minutes is only seen at a later turn.

**D6. One alert per ask (fix).** A needs_user that repeats the pane's last alert updates it silently. Once the person has written to the agent, the same question asked again is a new ask and alerts.
- Code: `watcher.rs`, the notice.
- Measure: repeats, 23% to near 0.
- Cost: small.

**D6a. What a question reaches (fix).** A question for the person also reaches the agent's lead, once per question; the note joins a turn the lead is running, and only an idle lead gets a turn for it. The question stays on the pane until the person writes to the agent or it is done, whatever later turns are judged. A merged or closed pull request is told to the judge as only that, and checks reported over an hour ago are left out. The tripwire reads what is about to be done, not every mention.
- Code: `lead_note.rs`, `policy.rs`, `task_facts.rs`.

**D7. Safety and reliability (fix).** A leader's stop counts as a stop (defect 1). Clear a pane's mode and state when its agent leaves (defect 2). Log why the judge's process exits and fix the cause: at least 70 of the 229 failed calls were the process exiting.
- Code: `watcher.rs`, `send_gate.rs`, `runner.rs`; `frontend/app/view/agent/leave-pane-agent.ts`.
- Measure: tests; no-verdict share under 2% (6% today).
- Cost: small.

**D7a. The judge reads a conversation only where the person allows (fix).** The judge is given the end of the agent's conversation, so which vendor and account judge it is the person's choice. This refines the donor sign-in of the earlier spec.
1. An agent on a local model or a model server of its own, whatever its harness and however the server is set, is judged only by a local judge, unless the person has chosen the judge in `supervisor:judge`. With no local judge it is not judged, and the chip says why.
2. An agent on a vendor other than Anthropic is judged by Claude only after the person has been told once, where they turn the Supervisor on, which account reads the end of the conversation. This holds for whoever switched it on, a leader or the default for a worker holding a task: until the person has been told, Claude does not judge it. Where agents have a privacy level, the judge is never below the agent's. The telling is built as a switch in the Supervisor's settings, off by default; an agent not judged because it is off says so on its chip and names the switch.
3. The pane's Supervisor chip and the decision log always name the judge and the account.
4. These hold on the first try and on a retry after a failed call.
5. A Claude agent whose account is out of quota or signed out may be judged on another of the person's Claude accounts. The chip and the log name it.
- Code: `runner.rs` (`target_for`, `claude_target`, `retry_target`), `ambient/cli.rs` (knowing an agent's own server for every harness), the chip, the settings, an account column in `storage/supervisor_log.rs` (with D1).
- Tests: each rule, for a Claude and a non-Claude agent, on the first try and on the retry.
- Cost: medium. An agent with no allowed judge goes unjudged until the person acts.

**D8. A cap no longer means blindness (fix).** After D5, raise the defaults well above normal use (per agent 60 to 200 a day; fleet 400 to 2,000, which is under $1 a day at list price) and keep the hourly budget as the guard against a runaway. At a cap, the free checks go on, and the leader or the person is told once.
- Code: `settings.rs`, `caps.rs`.
- Measure: unjudged agent-hours, 330 a week to 0.
- Cost: none unless used.

**D9. Know a wait without asking (new).** No judge call when the agent has a wake-up scheduled, or every task it holds is on hold, at a gate that needs a person, or has a pull request that waits on a review, checks or the queue, with no unticked step left.
- Code: `task_facts.rs`, `policy.rs`; a read of the scheduler.
- Measure: judge calls; waiting verdicts.
- Cost: medium. Risk: an agent with an open pull request and other work it forgot; D10 catches it.

**D10. One clock with the quiet watch (new).** For a supervised agent, the 15-minute note becomes the Supervisor's look: judge, then continue with a reason, instead of a general note. Unsupervised agents keep the note. A task whose holder said it is waiting on someone is skipped.
- Measure: notes that lead to no work, 54 of 79 a week today.
- Cost: medium.

**D11. A miss goes to the agent first, then its leader (new).** After two continuations in a row with no work (D1), send the leader one note, as the no-verdict note does today. No leader turn is spent on the first.
- Code: `lead_note.rs`.

**D12. What we drop.**
- The one-click cancel of a stuck turn in Steady (6 flags in a week).
- A second judge model per mode.
- The richer digest the earlier spec describes (tool arguments, how the turn ended), until D1 shows verdicts that went wrong for lack of it.
- Further Drive work until someone uses Drive. It stays off by default.

**D13. Later: "done means" (new).** Once a task can state what done means, an unmet point is a reason to continue that needs no judge.

**Unchanged.** The Supervisor never answers a question, a permission prompt or a decision card. The stuck watch stays as it is. Releases, deletions, money and secrets stay the person's.

**Smaller open items elsewhere.** Built and waiting to land: a continuation switched off mid-start, a judge retry counting against the caps, the finished notice on a muted pane, skipping a command-line judge that cannot judge, the audit of the Supervisor tool, an agent with no leader not switching itself on, wider judge settings fields. They stand as built. Of the unbuilt interface work, keep the decision list, the mute row and the "No judge" chip.

## 5. Decisions

| Question | Decided |
|---|---|
| How long must an agent be quiet before it is judged? | 10 minutes, a setting |
| Should a keyword veto alert anyone? | No; show it on the chip |
| New default caps? | 200 per agent, 2,000 for the fleet, the hourly budget unchanged |
| Keep Drive visible? | Keep it, off; no more work on it for now |
| Merge with the quiet watch? | Yes, after the beta |
| May a Claude agent whose account is out of quota or signed out be judged on another of the person's Claude accounts? | Yes: it is the same person's, and the chip names the account |

## 6. Tests

- D2: a continue with "release" in a held task's title is sent; one with it in the next step is held back with no alert.
- D4, D5: a turn end followed by input within the delay makes no judge call; a quiet one makes one after it; a restart keeps the due time; recent typing reschedules.
- D6: the same ask twice raises one alert.
- D7: a stopped agent gets no continuation; a new agent in a pane starts with no mode.
- D7a: an agent on its own server gets no Claude call, first try or retry; a non-Claude agent gets none before the person has been told; every judged row names judge and account.
- D1: a continuation's next turn is counted.

## 7. How we will know

Two weeks after D1 to D5 ship, read the log again: judge calls, verdict mix, alerts, continuations and what followed, and quiet-watch notes. **If fewer than half of continuations lead to work, turn continuations off by default and keep the Supervisor for stuck turns and real asks.**
