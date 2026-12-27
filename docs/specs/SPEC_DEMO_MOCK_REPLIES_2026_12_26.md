# Spec: the web demo answers you

**Status:** living — how the web demo answers; it reaches agentmux.ai with the next release and a website pin update.

Date: 2026-12-26. Covers `frontend/demo-host/` (the demo at agentmux.ai/demo/).

## 1. What changes for a visitor

Today five of six agents sit at "working" forever, and a typed message only shows "This is a demo. Nothing you type leaves the page."

After this:

1. **Agents start idle, except one.** The second tab (Codex) is mid-task with the payment question open, shown by the progress bar on its tab. The first tab is the one in front, its work finished, ready for a message.
2. **Type to any agent and it answers**, by doing a run of pretend work in front of you: prose, shell commands with output, file reads, searches, edits with diffs, tests.
3. **Every answer is different.** The mix of operations, their order, the files, the numbers and the words change each time.
4. **The voice is open about it:** it says it is a demo and that the work is pretend.

Nothing is run, nothing is sent anywhere, and no model is called. The "DEMO DATA" banner stays. The app's activity beeps play as the agents work, once the visitor has clicked or typed; the looping alert for an open question is switched off.

### The five agents

Five pane tabs, in this order:

| Tab | Agent | Harness | Model | At load |
|---|---|---|---|---|
| 1 | foreman | Claude Code | Claude (Anthropic) | in front, idle, ready for a message |
| 2 | totals-service | Codex | OpenAI | asking its question, in progress, not in front |
| 3 | web-frontend | OpenCode | OpenAI | idle |
| 4 | endpoint-tests | Hermes | Gemini (Google) | idle |
| 5 | delivery-lead | Antigravity | Gemini (Google) | idle |

The sixth agent of the old story, readme-writer, leaves the demo. Each pane shows its harness logo with the model maker's badge, as the app does.

### Three window tabs

The window opens on Acme Web. The other two add agents, all idle, which answer the same way.

| Window tab | Agents (pane tabs) | Beside them |
|---|---|---|
| Acme Web | the five above | the Kanban board |
| Acme Product | product-lead, user-research | the checkout plan in the Editor |
| Acme Platform | platform-lead, build-engineer | Fleet, showing all nine agents |

## 2. A turn

1. Your message appears in the pane. The agent turns "working".
2. Its reply arrives piece by piece over about 6 to 20 seconds. A tool call shows as running, then its result fills in.
3. The turn ends and the agent is idle again. The token count goes up by a believable amount.

A second message sent during a turn waits for the turn to end. Stop (or Esc) ends the turn where it is.

## 3. What an answer is made of

An answer is an opening line, then 3 to 6 **beats**, then a closing line.

| Beat | Looks like |
|---|---|
| Think aloud | a short paragraph |
| Look around | Bash: `ls`, `git status`, `git log --oneline` |
| Search | Grep or Glob with matches |
| Read | Read of a file |
| Change | Edit with a small diff, or Write of a new file |
| Test | Bash: tests that pass |
| Trip and fix | a failing test, the edit that fixes it, a passing run |
| Build or check | type check or build output |
| Plan | a short checklist that ticks off |
| Summary | a list, a small table or a code block |
| Team | a note to or from another agent |
| Board | "filed a task for the follow-up" (the card appears) |

Rules for the mix:

- at least three different kinds of beat, and never the same kind twice in a row;
- at least one shell command and at least one piece of prose;
- the numbers agree with each other (12 tests stay 12 tests; the diff names the file that was edited).

## 4. Variety without a model

A small generator written for the demo, about 200 lines plus the word lists:

- **Scenarios.** Each answer draws one pretend job from a list of about 24 (discount codes, dark mode, search box, CSV export, rate limit, date bug, image lazy loading, and so on). A scenario names its files, functions, test names and a plausible mistake. Every beat fills its blanks from the same scenario, which keeps an answer coherent.
- **Grammar templates.** Sentences are built from parts that expand into other parts (the technique behind Tracery). Ten openers, ten verbs and ten asides already give a thousand sentences.
- **Shuffle bags.** Scenarios, openers, asides and closers are dealt like cards: none repeats until the deck is used up.
- **Seeded random numbers.** The seed comes from the clock and a counter. A test fixes the seed and gets the same answer every time.

No new dependency and no network. A library (Tracery) would save little over the few dozen lines the expander needs.

### Your words

The visitor's text is never pasted into a command or an output. A message that names one of the jobs ("dark mode", "CSV") gets that job, and one that asks for something ("add", "fix") makes a change. Other keywords only tilt the choice: "test" or "bug" leads to tests and the trip-and-fix beat, "docs" or "readme" to a writing scenario, "deploy" or "ship" to a closer that says the demo ships nothing. "delete", "password" and the like get a light answer: there is nothing real here to harm.

### Two examples

> **You:** can you add dark mode?
>
> **Agent:** Happy to. It's a demo, so enjoy some very confident pretend work.
> `git status`: clean, on `feature/dark-mode`
> Search `--bg-color`: 4 matches in 2 files
> Edit `src/theme.css` (+9 -2)
> `npm test -- theme`: 1 failed. *The toggle forgot which way it was.*
> Edit `src/useTheme.ts` (+3 -1)
> `npm test -- theme`: 7 passed
> **Agent:** Dark mode is in, in a universe made entirely of props.

> **You:** hello
>
> **Agent:** Hi. No model behind me, just props. Watch me look busy with a CSV export.
> Plan: read the report, write the exporter, test it
> Read `src/reports/orders.ts`
> Write `src/reports/toCsv.ts` (24 lines)
> A small table of the columns exported
> **Agent:** Done. The commas are escaped. The CSV is imaginary.

## 5. Where it goes

| File | Change |
|---|---|
| `transport/grammar.ts` (new) | expander, seeded random, shuffle bag |
| `transport/scenarios.ts` (new) | the 24 pretend jobs |
| `transport/mock-work.ts` (new) | builds one answer: transcript lines and the wait before each |
| `transport/turns.ts` (new) | one transcript per agent; accepts, queues, stops and ends turns |
| `transport/answer.ts` | a message starts a turn; Stop, taking a message back, closing the question and shutdown |
| `transport/seed.ts` | the three window tabs and their agents; the Codex agent's question and what follows it; filed cards |
| `transport/fake-transport.ts` | lets a turn write to the open socket |
| `shiki-engine.ts` (new), `vite.config.ts` | the demo build colours code with Shiki's JavaScript engine, as its page allows no WebAssembly |
| `tour.ts` | the headless tour opens each window tab, and the second pane tab to answer the question |

The app's own panes are not changed: the demo writes the same transcript lines a real agent does, and says when a turn starts and ends, which is what draws a tab's progress bar. Two answers differ from a desktop's. The model API is reported reachable, or a Claude pane holds what is typed until it knows. And a pane's own "waiting for you" flag is dropped, so the asking tab keeps the moving bar where the app would draw a still line.

## 6. Turns that cross

| Case | What happens |
|---|---|
| A second message while an agent works | it waits, shown as queued, and runs next; it can be taken back until then |
| Stop or Esc | the turn ends where it is; a waiting message runs |
| Shutdown or stop of the process | the turn ends and nothing waiting is run |
| A message to the asking agent while its question is open | it waits until the question is answered and the work is done, or closed |
| Stop or Esc while the question is open | the question closes unanswered |
| Stop during the work that follows the answer | nothing more is written |
| The question is answered on the board while its agent is mid-answer | that answer ends first |
| A message sent again, an empty one, or one of AgentMux's own | no second turn |
| A second view of an agent's pane | shows the same conversation; a new agent pane never picks the one asking |
| The board | an answer may file a follow-up card, four at most |

## 7. Done when

- At load only the second tab is busy, with the question; the first takes a message at once.
- A tab's progress bar starts and stops with its agent's turn.
- Typing to each of the nine agents gets an answer that ends and leaves it idle.
- A test runs 1,000 seeds: every answer is well formed, follows the mix rules and has no unfilled blank.
- The demo makes no network request while answering, and the existing bundle checks pass.

## 8. What it remembers

What a visitor does is kept in their browser's local storage, so it is there after a refresh, on a later visit, and
both in the home page's frame and at `/demo/`. Nothing is sent anywhere. Open pages do not follow each other: each
reads the save when it loads.

- Kept: messages and replies, the answered question, the board, pane and window tabs, terminals and saved files.
- A page saves only after a click or a key press in it, and never over a newer save from another page unless the
  visitor acts in it again.
- A reply still playing at a reload is shown whole. A message waiting behind the question is kept and still waits.
- Unsent text is not kept.
- "Reset demo", beside the demo-data label, appears once something is kept and starts the demo over.
- A release whose seeded content differs (agents, transcripts, board, files, shell, settings) starts every visitor fresh.
- The automated tour saves nothing.

## 9. Getting it online

The demo file is built by an AgentMux release, so this reaches agentmux.ai with the next release after it merges, then a pin update in the website.

## 10. Choices made

The payment question waits on the second tab. About one answer in eight ends with a question back. The demo joke is told once per answer. Idle agents do nothing until asked.
