# Spec: the web demo answers you

Date: 2026-12-26. Status: draft, waiting for approval. Covers `frontend/demo-host/` (the demo at agentmux.ai/demo/).

## 1. What changes for a visitor

Today five of six agents sit at "working" forever, and a typed message only shows "This is a demo. Nothing you type leaves the page."

After this:

1. **Agents start idle, except one.** The second tab (Codex) is busy, shown by the progress bar on its tab. The first tab is the one in front, with the payment question.
2. **Type to any agent and it answers**, by doing a run of pretend work in front of you: prose, shell commands with output, file reads, searches, edits with diffs, tests.
3. **Every answer is different.** The mix of operations, their order, the files, the numbers and the words change each time.
4. **The voice is open about it:** "this is a demo, but here is me doing some mock operations".

Nothing is run, nothing is sent anywhere, and no model is called. The "DEMO DATA" banner stays.

### The five agents

Five pane tabs, in this order:

| Tab | Agent | Harness | Model | At load |
|---|---|---|---|---|
| 1 | foreman | Claude Code | Claude (Anthropic) | in front, asking its question |
| 2 | totals-service | Codex | OpenAI | busy, not in front |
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

The visitor's text is never pasted into a command or an output. A few keywords only tilt the choice: "test" or "bug" leads to tests and the trip-and-fix beat, "docs" or "readme" to a writing scenario, "deploy" or "ship" to a closer that says the demo ships nothing. "delete", "password" and the like get a light answer: there is nothing real here to harm.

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
> **Agent:** Dark mode is in, in a universe that lasts until you refresh.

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
| `transport/mock-work.ts` (new) | scenarios, beats, and `reply(seed, message)` returning transcript lines with delays |
| `transport/answer.ts` | `agentinput` starts a turn instead of only showing the notice; Stop ends it |
| `transport/seed.ts` | the five agents and their models; all idle but the second; idle transcripts read as finished turns |
| `tour.ts`, tests | updated to match |

The app's own panes are not changed: the demo writes the same transcript lines a real agent does.

## 6. Done when

- At load only the second tab is busy; no other agent is until the visitor gives it something to do.
- Typing to each of the nine agents gets an answer that ends and leaves it idle.
- A test runs 1,000 seeds: every answer is well formed, follows the mix rules and has no unfilled blank.
- The demo makes no network request while answering, and the existing bundle checks pass.

## 7. Getting it online

The demo file is built by an AgentMux release, so this reaches agentmux.ai with the next release after it merges, then a pin update in the website. It can be refined before that on a local demo server.

## 8. Choices to confirm

| | Question | Recommendation |
|---|---|---|
| Q1 | Keep the foreman's payment question waiting at the start? | Yes. It is the one thing that asks the visitor to act. |
| Q2 | Should some answers end by asking the visitor a question? | Yes, about one in eight. |
| Q3 | Show the "it's a demo" joke in every answer? | In the opener or the closer, never both. |
| Q4 | Let agents also do a little work by themselves while idle? | No. Idle until asked. |
| Q5 | Does the busy Codex agent ever finish? | Yes, after about a minute, with its tab bar clearing, so it is not a spinner forever. |
