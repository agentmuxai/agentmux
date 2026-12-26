# Spec: Supervisor initiatives

**Status:** active: I1 to I6 are built in the change that adds this spec, on the Supervisor shipped in PRs #10073 to #10106; what is left is I7, judging it from two weeks of use. Approved 24 December 2026, with the decisions at the end. Builds on `SPEC_SWARM_SUPERVISOR_REFINED_2026_12_22.md` (D1 to D8 and D7a) and its build branch. Code references are to `crates/srv-core/src/backend/supervisor/` unless a path says otherwise.

## Summary

An agent can be given **initiatives**: lasting aims that outlive any one task, such as "the nightly build stays green". Its Supervisor knows them, and when the agent has drifted from one, stopped short of it or forgotten it, reminds it of the course.

It is not a timer that asks for a status. Time can make the Supervisor **look**; only a finding that the aim has slipped makes it **speak**. With no initiative set, nothing changes: no look, no call, no note.

## Why it needs something new

Today the judge reads the end of the conversation and the tasks the agent holds. It runs when a turn ends (after the quiet delay, D5) or when a turn looks stuck. It has no list of aims, and an agent that went idle hours ago has no turn ending, so nothing judges it. A task has a finish line; an initiative does not, so a task cannot stand in for it.

## I1. What an initiative is

| Field | Meaning | Limit |
|---|---|---|
| name | how it is shown | 60 characters |
| aim | what should stay true, and why it matters | 300 characters |
| signs | how one can tell it is on course | 300 characters, optional |
| until | when it ends by itself | optional; a time already past is refused |
| state | active, paused or ended | |
| set by | the person, a lead (named), or the agent itself; and when | recorded, never editable |

**Decided:** a record of its own in AgentMux's store, belonging to the **agent**, not the pane. It is not a Kanban task (nothing completes it), not "done means" (that is one task's finish line) and not Personal Memory (private, and read only if the agent chooses to). Where an agent already has a scheduled trigger for the same aim, the initiative replaces it: remove the trigger when adding the initiative.

The judge sees only the end of the conversation and the tasks held, so **signs** should be things that would show there. It cannot know whether a computer really is healthy, only whether the agent has attended to it.

## I2. Who sets it

The same three ranks as the Supervisor's mode (the person, the lead, the agent): each may add, change, pause and end initiatives at its own rank or below. A lower rank cannot alter what a higher one set. A higher rank's Pause stands against a lower one's Resume, End or new end date, so it stays where the pauser sees it, but pausing or resuming takes nothing over: the words stay the setter's to change until a higher rank changes them or the end date.

**Decided:** an agent may give itself an initiative, with or without a lead. Initiative reminders are **separate from Steady and Drive**: they restate a recorded aim and nothing else, never continue a task with new instructions and never answer anything, so they widen no permission. A Supervisor the person has set to Off on that agent silences them too. Off stops looks and reminders, not what the agent is meant to know: after a compaction it is still given its initiatives again.

Every place that shows an initiative shows who set it. A reminder is an AgentMux note, never written as the person or the lead speaking. When someone other than who set it rewrote its words, the reminder says who did.

## I3. Telling drift from a correct wait

Three moments start a look:

1. **A turn ends** and the D5 look runs. The judge is also given the active initiatives and answers, for each, on course, slipped (with one sentence) or cannot tell. No extra call.
2. **The agent has been idle** for the quiet time (**60 minutes** by default) with an active initiative. The same 30-second sweep as the quiet watch notices it.
3. **The agent has been busy:** D5's look waits for 10 quiet minutes and every new turn cancels it, so an agent pulled from one message to the next can drift for hours unseen. With an active initiative and no look for **3 hours** (a setting), the next turn end gets one at once, without the quiet delay. A look that finds an aim slipped and cannot say so does not use up those hours: a turn end 10 minutes or more later looks again.

Before any model call, free checks end the look with no finding when:
- a turn is running;
- a background command of the agent is running. This holds the look back for one quiet time at most, since a watcher can run for hours;
- a wake-up falls within the next quiet time (D9's facts). A later one does not count;
- the agent is stopped, out of quota, signed out or muted;
- the quiet watch is about to nudge it for a task it holds. The task comes first, and an agent gets one note at a time (D10).

An open question to the person never ends the look by itself: other aims go on while one waits. It is given to the judge as a fact ("is waiting for an answer about X").

Then one judge call, told how long it has been since the agent's last turn, decides slipped or not. An aim that is itself waiting on something real, or set aside briefly for more urgent work, has **not** slipped. "Nothing has been done toward an aim that needs regular upkeep" has.

An "on course" answer doubles the wait to the next idle look (60, 120, then every 240 minutes) until the agent runs a turn. Which judge and account may read the conversation follows D7a. An agent with no allowed judge gets no looks, and its chip says so.

## I4. The reminder

One short note, delivered the way the quiet watch's note is, which starts a turn if the agent is idle:

> [AgentMux] An initiative set by your lead, <name>: "Nightly build green". The last look found: nothing has looked at the build since the failure at 09:10. If that is still the course, pick it up. If something else comes first, carry on and say so.

- It names the initiative, who set it and what seems to have slipped. It tells the agent nothing it was not already aiming at.
- **The person is "the operator"** in what an agent reads ("set by the operator"). The app says "set by you" to them.
- **A look speaks to one, the agent or the person.** Where a turn's verdict would ask the person about an agent that asked them nothing (it says it is done and shows nothing), a reminder takes the stop's place: the reminder goes, the pane says so, and nobody is alerted. This is in Steady only, and only where the judge marks the verdict as that case; an unmarked verdict, and every stop in Drive, reaches the person. Where the agent did ask (a question or a request, a next step that is the person's, an ask still open, a blocker), the person is asked and the reminder waits for the next look. The turn a reminder started is judged as any other: if it ends needing the person, they are alerted.
- **Nothing typed reads as who set it:** who set it comes first, and the name, the aim and the judge's sentence follow without quotes or brackets, the typed words inside AgentMux's own quotes. The same holds for the lines after a compaction.
- **A reminder's turn that was cut off** (a usage limit, a lost sign-in, an API error, a process that exited, a restart of AgentMux, or a Stop by the person) counts neither as work nor as none. The initiative is looked at again after the usual gap.
- **It is not repeated while nothing changed:** no second reminder for an initiative until the agent has run a turn and a new look finds it slipped again. At most one reminder per initiative in four hours.
- **Two reminders in a row that led to no work** (D1's count) pause reminders for that initiative and tell the lead once, or show it on the chip when there is no lead (D11).
- Releases, deletions, money, secrets and prompts waiting for a person stay as they are.

## I5. Where the person sees and edits it

The Fleet pane's Supervisor chip menu gets **Initiatives**, which opens a panel inside the agent's card (no window modal):

```
 builder        idle 2h        [Steady · 2 initiatives]
 ├─ Initiatives
 │   ● Nightly build green        set by you, 22 Dec       on course 10:05     [pause] [edit]
 │   ◐ Test machines healthy      set by its lead, today   reminded 09:40      [pause] [edit]
 │   + Add an initiative
```

The chip shows the count, and "slipped" while a reminder is unanswered; in a narrow pane it is its icon and the number. The editor has name, aim, signs and an optional end date.

**MuxAPI:** the `Supervisor` tool gains `initiatives` (list, for yourself or an agent you lead), `initiative_add` and `initiative_set` (change, pause, resume, end). Each is recorded as the caller.

## I6. Limits

- **3 active initiatives** per agent. More than a few and none of them is a course.
- **24 initiative looks a day** per agent (idle and busy ones; a turn-end look is the verdict's own call and is not one), inside the existing daily caps and hourly budget. With the back-off a quiet day is about 8 calls, under one US cent at the judge model's list price.
- At a cap: no look; the chip says looks are paused and why.
- **Compaction:** nothing is lost, since the record is not in the conversation; the note that follows a compaction names the active initiatives, one line each.
- **Restart and upgrade:** records and last-look times are stored. No burst at start: the first idle look comes a full quiet time later.
- **Moving an agent** to another computer takes its initiatives with its definition. Each says who set it, so they are taken only from a move whose file that computer, or one it pins, signed.
- A stopped agent is never started for an initiative.

## I7. How we will know it works

The decision log (D1) gets rows for each look (on course, slipped, cannot tell) and each reminder, with the calls that followed.

- **The number:** the share of reminders followed by real work (at least two tool calls that are not status, board or messages). Before: none can be measured, since nothing sends one.
- **Also:** reminders answered with "already on course" (false findings), and looks a day per agent.
- **Stop rule:** after two weeks, if fewer than half of reminders lead to work, double the quiet time and tighten the judge's rule; if still under half, turn idle looks off and keep the turn-end finding.

## Tests

- No initiative: no look, no call, no note.
- An idle agent past the quiet time gets one look. A wake-up within the next quiet time, or a background command younger than one quiet time, stops it before the call.
- A later wake-up, a background command older than one quiet time and an open question to the person do not stop it, and the question reaches the judge.
- An agent that keeps taking turns gets a look at the first turn end 3 hours after its last one, with no quiet delay, within the same caps.
- "On course" backs off; a turn resets it.
- A slipped finding sends one note; the same finding with no turn in between sends none.
- A lower rank cannot change a higher rank's initiative; a person's Off silences every reminder.
- A restart keeps the record and the last-look time and causes no immediate look. A reminder whose turn it cut off does not keep later looks away.
- A finding holds only for the words it was made about: a change of the name, the aim or the signs while the judge reads drops it.

## Decisions

| Question | Decided |
|---|---|
| May an agent give itself an initiative whose reminders run without Steady or Drive? | Yes: they only restate the aim. A person's Off silences them |
| How long idle before the first look? | 60 minutes, a setting |
| How many active per agent? | 3 |
| Should a reminder start a turn for an idle agent? | Yes: a reminder nobody reads until something else happens is no reminder |
