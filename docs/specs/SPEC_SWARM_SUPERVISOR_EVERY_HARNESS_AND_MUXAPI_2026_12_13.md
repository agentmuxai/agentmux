# Spec: the Swarm Supervisor for every harness, with a MuxAPI interface and stuck-turn recovery

**Status:** active. Approved for building before beta as an exception to the feature freeze. Shipped: the neutral digest and the decision log (section 11 step 1, #10073), the delivery fixes (step 2, #10084) the judge runners and daily caps (step 3, #10093) the `Supervisor` tool (step 4, #10103) the policy (step 5, #10106) and stuck detection with the ladder (step 6, #10107). Built, in review: the chip, the settings and the decision list (step 7, #10109, the first part of the UI). Remaining: the rest of the UI (below) and the lab of section 10. Public spec: no quotes from the person, host names, agent names or task numbers.

Extends `SPEC_SWARM_SUPERVISOR_2026_10_16.md` (implemented) and `SPEC_SWARM_SECTIONS_SUPERVISOR_SETTINGS_AND_KANBAN_2026_10_24.md` (settings built; sections and Kanban move not built).

## 1. Goals and non-goals

**Goals.**
1. The Supervisor (a small judge that reads a finished turn and, in Steady or Drive mode, sends a continuation when the agent stopped early) works for **every harness**, not only Claude.
2. It also catches an agent that is **stuck inside a turn**: running far past its normal length with no output, or looping, and can cancel the turn and continue.
3. **Agents can use it through MuxAPI**: a leader sets the mode for agents it leads, reads the decisions, mutes, and sets per-agent limits; an agent may supervise itself.
4. **Policy:** sensible defaults per seat, Kanban-aware judging, a hard never-approve boundary, a budget that also covers judge calls.

**Non-goals.** No change to what a person approves: the Supervisor never answers a question, a permission prompt or a decision card, and never acts on anything that needs the person's word (releases, deletions, money, secrets). No new modals. No terminal-tier (PTY) agents in this spec (they publish no turn events).

## 2. What exists today (read from current main)

- **Modes and triggers** (`crates/srv-core/src/backend/supervisor/`): Off, Steady and Drive per pane (`supervisor:mode`). The watcher listens for `agentturn` events and keeps turns that ended Completed or Cancelled. A turn that never ends produces no event. Pre-judge rules (`policy.rs`): ignore Off and system-triggered turns; person or broadcast turns reset the run; a supervisor turn with at most one step adds to no-progress; a question to the person pauses without a model call; a turn whose last word is the person's is ignored; running background tasks mean wait.
- **Judge** (`judge.rs`): runs the pane's own command on a Claude Haiku model with the Claude CLI's stream-json flags; reply format `<verdict> | <reason> | <next>` (continue, done, needs_user, blocked), strict parse, reason and next clipped to 300 characters; 90 s timeout; one retry on call failure only. **Claude-only**: `supports()` requires the Claude provider and a Claude-shaped output format, mirrored in the frontend.
- **Continuation:** a message from the Supervisor origin (`message.rs`), after a 30 s cooldown that any turn, stop, mode change or supersede cancels. Delivery maps "start a turn" (the subprocess controllers) to "the agent isn't running" and does not start it.
- **Limits:** Steady five continuations with no time cap; Drive fifteen and 120 minutes; two no-progress; the same final reply twice stops; an hourly continuation budget (counts continuations, **not judge calls**, kept in memory); spend is reported, **not capped**.
- **Decision log:** the last ten decisions in block meta (`supervisor:state`), rewritten whole, plus tracing lines. No durable log, no history beyond ten.
- **Settings:** keys read live; **no fleet-default key**; mute only narrows OS notices. Supervisor keys are person-only through the settings route.
- **RPC:** `supervisor.set-mode`, accepted only from the proven window. **No MuxAPI tool.**
- **Stuck turns:** the Supervisor has no timeout or no-output detection. Other pieces exist: a quiet watch (a sweep every 30 s; default thresholds 15 min idle, 30 min for a running turn, with nudges as system notes to the agent's lead); an opt-in watchdog that **kills** a pane after N idle minutes (`term:agentidletimeoutmins`, default off); a loop guard that ends a turn on five identical failing calls or a repeated thought; and `TurnActivityTracker`, which already stamps the time of the last output.
- **Corrections to the earlier specs found while reading:** the judge model is a current Haiku, not the older one named there; the Rust core is in `srv-core`; the wire states are `working`, `waiting`, `idle`, `stopped`, `error`, `limited`, `signed_out`; the earlier spec says the person-only guard on supervisor keys was dropped, but it is in force.

## 3. A harness-neutral turn record (requirement 1)

### 3.1 The digest

The judge reads a **digest**, built the same way for every harness from AgentMux's own records, not from one CLI's output format:

- **Source:** the agent's neutral transcript entries (the pane's translated document, stored per agent), the turn ledger (turn id, origin, trigger, steps, tokens, cost, start and end times, ending kind) and the agent's state. The existing `activity_from_entries` path already takes translated entries; the build makes it the source for all harnesses and keeps the Claude stream reader only as a fallback.
- **Content (budget about 6 KB, newest first within it):** the input that started the turn and who sent it; the agent's final message; the last entries of the turn (assistant text clipped, each tool call as name, a short argument summary and outcome); the ending kind; whether the turn was cancelled or errored; steps and tokens; the agent's **held task** (title, the part of its brief that says what done is, its checklist, linked PR and the PR's review state when known); the count of messages queued for the agent.
- Secrets never enter it: tool arguments and results are summarized and redacted the way the history store redacts them.

### 3.2 Per harness: how a turn end is known, how a continuation is delivered, how a turn is cancelled

| Harness family | Turn end | Continuation delivery | Cancel |
|---|---|---|---|
| Claude (persistent stream-json) | result frame | stdin message; input during a turn is absorbed into it | the controller's interrupt (a control request); stop sends an interrupt signal |
| Codex (subprocess per turn) and Gemini | process exit | **start the next turn** (a resume run of the same session); today the Supervisor treats this as "not running" | interrupt signal to the process |
| ACP harnesses (Copilot, Pi, OpenCode, Grok, Hermes, Antigravity, the DeepSeek harness) | the stop reason in the prompt's answer | a new prompt; one at a time, queued and flushed at turn end | the ACP session cancel |
| Muse (MSP) | turn completed | send message | turn interrupt |
| Container agents | as their host controller (Terminal and MSP are not offered in containers) | as the host | as the host |
| Terminal tier | none | **not supported**: no turn events exist | none |

The build changes the Supervisor's delivery so that "start a turn" (Codex, Gemini) **starts the resume run** instead of reporting "not running"; a stopped agent is still never started by the Supervisor (a person or lead decides that).

**What cannot be supported, and why:** terminal-tier agents (no turn event); an agent in an error, limited, signed-out or API-offline state (a continuation would fail: the Supervisor waits, section 8); a harness whose controller has no interrupt (the stuck ladder then stops at "tell the lead").

## 4. A judge that does not need a Claude harness (requirement 5)

Today the judge borrows the pane's own Claude command. For other harnesses it needs a model of its own.

- **Judge runner:** a small abstraction with three implementations, chosen by the setting `supervisor:judge` (default `auto`): (1) **Claude Haiku through the Claude CLI** when any signed-in Claude account exists (today's runner, now independent of the supervised agent's harness); (2) a **route model** through the model gateway (a cheap model on a route the person set up, key held in the Vault); (3) a **local model** on a LAN server, for people who want no cloud call. `auto` picks (1), then (2), then (3), and if none exists the chip says "no judge available" and the Supervisor does nothing.
- **As built (step 3):** the setting `supervisor:judge` is `auto`, `claude`, `route` or `local`. The route runner asks the model named by `supervisor:judge:route` and `supervisor:judge:model` through the same one-shot call as any call srv makes to a route (the key from the Vault, the route's own daily caps, the cost counted to the agent being judged). The local runner asks the Chat Completions address in `supervisor:judge:local` (with `supervisor:judge:model`), or, when that is empty and the setting is `local`, a model found on this computer. Because the digest is an agent's conversation, the local address must be on this computer or the person's network, written as an IP address or `localhost`, and never srv itself; `auto` uses a local server only when the person named one. With no runner the pane is paused with "No judge is available".
- **Model per mode:** Steady uses a small model; Drive may use a second small model or the same. The model's name is shown in the decision log.
- **Prompt:** one harness-neutral prompt: role, mode rules, the common rules of the existing prompt (done needs evidence; asking the person is never done; risky means needs_user; unsure means needs_user), the continuation count and limit, the digest, and the reply format. A fifth verdict, **`waiting`**, is added (section 7).
- **Cost:** a judged turn is roughly 3,000 tokens in and 100 out on the small model. A **daily cap on judge calls** and a per-agent daily cap are added (defaults in section 8); spend is reported per day in the decision log and **stops judging at the cap**.

## 5. Stuck inside a turn (requirement 2)

A stuck turn is a distinct case: the agent is `working`, but the turn is not making progress. Today nothing notices; a message cannot reach the agent until the turn ends.

### 5.1 Evidence and thresholds

The monitor runs on the quiet watch's 30 s sweep and uses the turn ledger and the activity tracker:

- **No output:** the turn is active and the last output stamp is older than **20 minutes** (default), or **60 minutes** when a long tool call is in flight (a tool the agent started that has not returned, such as a build; the same background factor the quiet watch uses).
- **Overlong:** the turn has run longer than **three times the median of the agent's last twenty turns and at least 45 minutes**, even with output.
- **Looping:** the loop guard's signals (repeated identical failing calls, a repeated thought) are counted as evidence even below the thresholds.
- Every flag records its **evidence**: turn age, time since the last output, the last tool and how long it has been running, the median it was compared with, and the loop signal if any.

### 5.2 What happens (a ladder; Steady stops after step 2, Drive goes on)

1. **Say so:** the Swarm row shows "Stuck: no output for 22 min" (a state on the chip), and the lead gets a note (the quiet watch's existing note, now naming the evidence).
2. **Look:** the judge reads the digest of the partial turn and returns `wait` (a long build is fine), `cancel` or `needs_user`. A `wait` is re-examined at double the threshold.
3. **Cancel (Drive only, or by the person's click in Steady):** the harness's own cancel (section 3.2), then wait 30 s for the turn to end as Cancelled.
4. **Continue:** the cancelled turn is an ordinary turn end, so the normal flow follows: after the cooldown the Supervisor sends a continuation that says what happened ("your turn was cancelled after 52 minutes with no output while running <tool>; take another approach or ask for help").
5. **If the turn does not end after the cancel** within 60 s: escalate to the lead and the person (a forced stop is never automatic).
- At most **two cancels per agent per hour**, then `needs_user`.
- **As built (step 6):** every 30 seconds each supervised agent whose turn is running is read (a muted pane, one waiting for the person's answer and one being evaluated are skipped). The thresholds are settings: `supervisor:stuck:minutes` (20; 0 turns the monitor off), `supervisor:stuck:toolminutes` (60, while the progress watcher says a tool has not returned) and `supervisor:stuck:overlong` (45, with three times the median of the pane's last twenty completed turns, kept in memory, at least five). The looping signal is not read yet. A flagged turn shows the status `stuck` with its evidence, is recorded in the decision log, and its lead gets a note that asks nothing. Then the judge looks at the partial turn (the same runners, caps and budget as any judgement, with the evidence in its prompt) and `waiting` means wait: the turn is looked at again at twice, four times ... the threshold. `continue` cancels in Drive, with the harness's own session cancel and otherwise its interrupt, at most twice an hour per agent, and the continuation that follows says what happened to the turn; in Steady, or with no verdict, the row stays `stuck` and the person is told (their own Stop is the cancel; a one-click cancel comes with the UI step). `needs_user`, `blocked` and `done` stop for the person. A cancelled turn that is still running a minute later pauses the pane and tells the person and the lead; a forced stop is never automatic.
- A message queued for the agent **does not block a cancel** (it is the reason a cancel helps: the queue is released at turn end), but the Supervisor sends no continuation of its own until the queued message has been delivered.

## 6. MuxAPI (requirement 3)

A new tool, **`Supervisor`** (the Agents tool is already large), with actions:

| Action | Who | What |
|---|---|---|
| `status` | any agent | its own mode, last decisions and counters; for an agent it leads, that agent's |
| `set_mode` | the agent itself; the agent's lead | `off`, `steady` or `drive` for one agent |
| `decisions` | the agent itself; its lead | the decision log (section 9), newest first, with limit and a since time |
| `mute` | the agent's lead; the agent itself | no judging or nudging for N minutes (1 to 240) |
| `limits` | the agent's lead | per-agent continuation, time and daily-call limits, inside the fleet's caps |
| `default` | **the person only** (settings) | the fleet default and budgets (these remain person-only settings keys) |

**Who may set what.** "Leads" means a seat lead or the spawner of a worker, the same check the quiet-watch mute uses (`NOT_ITS_LEAD` otherwise). An agent whose seat has no lead (the person's own agents) is set **only by the person** (the Swarm UI). Every change records `set_by` as a rank: person, lead, or self, and **a lower rank cannot lower what a higher rank set** (an agent cannot switch off what its lead or the person turned on). Every call is audited as the calling agent's id, never as the person. The Supervisor never nudges the person's own agents unless the person set it.

**Self-supervision:** an agent may put itself in Steady or Drive. Off is available to it only if it set the mode itself.

**As built (step 4):** the tool posts to `/api/v1/agent/supervisor` and the answer names who set what. The rank of whoever set a mode is kept in the pane's meta (`supervisor:setby`); a mode that is on can be changed only by that rank or a higher one, in either direction, so an agent cannot switch off or change what its lead or the person set, and a lead cannot override the person. A mode with no record (set in the Swarm before this) is the person's, and off holds nobody's setting. A mute (`supervisor:mute`) stops the judge and the continuation until its time and is held the same way. The limits a lead sets (`supervisor:limits`: continuations, minutes, judge calls a day) can only be lower than the settings' own, and an agent cannot set its own. `default` is answered with the settings that hold the fleet's values, never changed from here. Each call is audited as the calling agent and each change is also written to the decision log.

## 7. Policy and Kanban-aware judging (requirement 4)

- **Defaults by seat:** a worker or specialist that **holds a claimed Kanban task** resolves to **Steady** while it holds it (a setting `supervisor:autoworkers`); leaders, the super seat, analysts and platform testers resolve to **Off**; the person's own agents are Off. A per-agent mode set by anyone overrides the default.
- **Verdicts:** continue, done, needs_user, blocked, and **`waiting`**: the agent has done its part and is waiting on something outside it (a PR in review, a reply from another agent or the person, a deploy). `waiting` sends nothing, shows "Waiting: <what>" on the chip, and re-arms when a message arrives. This is what stops the Supervisor from nudging an agent that is correctly idle on a review.
- **Kanban-aware:** the digest carries the held task's done condition and its linked PR's state, so a judge continues toward "done" (the PR merged, the check green) and stops at a PR waiting on review instead of telling the agent to poll.
- **Large contexts:** a wrong nudge on an agent with a large context is expensive; the default for leaders stays Off, and the judge is told the agent's context size and the cost of a wrong nudge in its prompt.

**As built (step 5):**
- `supervisor:autoworkers` (on by default, and only with the master switch on). The mode in force for a pane is the one someone set, `off` included (Off is now kept in the pane's meta as set, where it used to be removed); with none set, an agent whose seat is worker or specialist (a spawned worker has that seat) and that holds a claimed Kanban task is in Steady while it holds it, and every other agent is Off. The state it writes says `auto`, and the router's own "finished" notice is left to the Supervisor for such a pane as for any other. The tool's `status` reports the mode in force and `auto`.
- `waiting` is the fifth verdict. It sends nothing, shows "Waiting: <what>" on the chip, is not a continuation (no limit applies to it) and is logged as a wait; the agent's next turn, whoever starts it, is judged as any other.
- The judge is shown the tasks the agent holds (up to three: reference, title, the start of the brief, and each pull request with its state, review, checks and who it waits on) as a record under its own label, with the rule to continue toward the merge and to say `waiting` for a pull request that waits on someone else. The judge's context size is not in its prompt yet; the prompt says only that a wrong nudge costs most on a long conversation.
- The tripwire is in code: a continue becomes `needs_user` when the agent's last 800 characters, the judge's reason or next step, or the title of a held task name a release or publish, a deploy to production, a deletion, a payment, a secret or credential, or sending mail. It matches word starts, so it errs toward stopping.
- Backoff: the wait before a continuation is the cooldown doubled for each continuation sent in the run (30 s, 60 s, 120 s ... up to ten minutes; a cooldown of 0 stays 0). A turn the person or another agent starts resets it; only the person's turn resets the run's limits.

## 8. Safety and loops (requirement 6)

- **Never approve, in code and not only in the prompt:** (1) the Supervisor never sends while the agent is waiting on a permission, question or decision card; (2) the continuation text is built from the verdict's `next` field clipped to one line and never contains approval words toward a pending prompt; (3) a **tripwire** list (release, deploy to production, delete, payment, secret, credential, send mail as the person) in the digest or the task forces `needs_user`; it is best effort and documented as such; the prompt rule stays.
- **No continuation into a failing state:** the agent's state must be `idle`. Quota (`limited`), signed-out, error and API-offline states pause the Supervisor with the reason shown on the chip.
- **No nudge while a message is queued** for the agent, and none within two minutes of the person typing in the pane.
- **Backoff:** the cooldown doubles after each continuation in a run (30 s, 60 s, 120 s...) up to ten minutes and resets when a person or another agent sends a turn.
- **As built (step 3):** a judge call takes one unit of the hourly budget when it is made, and the continuation that follows takes another, so the default budget is 60 (it was 30 continuations). The daily caps count judge calls per UTC day in the app database (`supervisor:daily`, `supervisor:daily:agent`, 0 for none); the retry of a failed call is a call too: it takes a unit of the budget and of the daily caps, and when a cap refuses it the pane stops with that cap's sentence. The pane says which cap stopped it.
- **Limits** keep today's values (Steady 5 continuations, Drive 15 and 120 minutes, two no-progress, the same-reply-twice stop). The **hourly budget now counts judge calls too**, and a **daily cap** (defaults: 400 judge calls fleet-wide, 60 per agent) is added; both are person-only settings. Reaching a cap shows on the chip and stops judging.

## 9. The decision log and the UI (requirement 7)

- **Durable log** (a table in the app database, kept 14 days): time, agent, turn id, mode, verdict, reason, next, judge runner and model, tokens, outcome (sent, blocked, waited, cancelled) and the reason for any block. Read by the person in the Swarm and by an agent through `decisions`. The meta field of the last ten stays for the chip.
- **Swarm chip:** works for every harness (the harness restriction in the frontend is removed); states: Off, Steady, Drive, Waiting, Stuck, Paused (with the reason), No judge. The menu keeps Off, Steady and Drive and adds Mute. **No new modals:** the decision log opens as a panel inside the Swarm row, in the style of the pane panels.
- **Settings:** the existing supervisor section gains the judge runner, `autoworkers`, the daily caps and the stuck thresholds, in compact form.
- **As built (step 7):** the chip is on every agent's row whatever its harness (the Claude-only gate is gone from the frontend; srv's refusal for a harness whose record it cannot read comes back to the chip as before). It shows the mode in force: a worker that holds a Kanban task and has no mode of its own shows Steady with the detail `auto`, and an Off the person set stays Off; when the worker stops holding the task (or `autoworkers` is turned off) srv clears the `auto` state at the pane's next turn end, so the chip stops showing a mode nobody holds. A turn flagged as stuck shows `stuck`, in the attention tone, while it runs. The row's decision list (the last ten, from the pane's state) labels the new `stuck` and `cancelled` decisions. The settings section gains the workers' default (`supervisor:autoworkers`), the judge (`supervisor:judge` as a choice, with the route, model and address texts), the daily caps and the three stuck thresholds, each with srv's defaults and bounds; the master switch's description no longer says every agent needs its own mode. **Not in this step:** the decision list reads the pane's last ten, not the durable log (that needs a read call for the frontend); the `No judge` chip state, the Mute row of the menu and the one-click cancel for Steady (each needs a frontend call to the same controls the `Supervisor` tool has).

## 10. Tests and the lab

- **Unit:** digest from fixtures of each harness family (one transcript each); policy and pacing unchanged cases; per-harness delivery routing (the subprocess "start a turn" now starts a resume run; ACP queues; MSP sends); the stuck rules with the three thresholds and the loop signal; the ladder with a fake controller (cancel, turn ends Cancelled, continuation); rank rules for `set_mode`; the lead check; the tripwire; budget counting judge calls.
- **Integration:** an ACP fake that stops early gets a continuation; one that stalls mid-turn is cancelled and continued; a queued message releases at the cancel.
- **Lab card (testbed host with Docker, one run, 30-minute cap):** *Question:* are a stalled agent on the DeepSeek harness (stops early on a held task) and an agent on a container harness that sits in one turn with no output recovered? *Decision:* whether the stuck ladder ships on in Drive. *Run:* one agent each; the first holds a three-step task and is set to Steady; the second is told to run a tool that waits forever and is set to Drive with the no-output threshold lowered to two minutes. Pass: the first continues to done; the second is flagged, cancelled and continued within six minutes; the log shows both. *Already looked at:* the code paths above.
- **Look check (macOS and Linux):** the chip states and the decision-log panel.

## 11. Pull requests and what is in for beta

1. The neutral digest and the durable decision log; remove the Claude-only `supports()` gate behind the judge runner (still Claude Haiku only).
2. Continuation delivery fixes: start the resume run for subprocess controllers; the state, queue and typing checks.
3. The judge runner abstraction with the route model and local model runners; the daily caps and judge-call budget.
4. The `Supervisor` MuxAPI tool with ranks and audit.
5. Policy: `autoworkers`, the `waiting` verdict, Kanban-aware digest.
6. Stuck detection and the ladder (notify and look first; cancel in Drive).
7. UI: chip states, the decision-log panel, the settings.

All seven are planned before beta, in this order; PRs 1 to 4 are what makes it work for every harness and MuxAPI-callable, and PR 6's cancel step ships behind Drive only.

## 12. Decisions for the person (recommendation first)

1. **Judge for non-Claude agents:** `auto` (a signed-in Claude account's small model, else a route model, else a local one) (recommended), or a single fixed choice.
2. **Auto-Steady for task-holding workers:** on at beta for workers and specialists only (recommended), or off until the person turns it on.
3. **Leaders:** Off by default and never auto; may be set by the person or by themselves (recommended).
4. **Stuck thresholds:** 20 minutes no output, 60 with a tool in flight, three times the median and at least 45 minutes (recommended), or longer.
5. **Automatic cancel:** only in Drive; Steady offers a button (recommended).
6. **Daily caps:** 400 judge calls fleet-wide and 60 per agent (recommended), or higher.
7. **Self-supervision:** an agent may turn on its own Steady or Drive, and cannot lower what a lead or the person set (recommended).
