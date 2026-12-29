# Spec: A new agent's first reply says it is an AgentMux agent and gives three or four pointers (task #49636)

**Status:** active — approved by the operator 2026-12-09; built in PR #9582 (section 11 says what was built). Author: Beeb@narko, against `origin/main` 8c81587b7e.
**Builds on:** `SPEC_LAUNCH_CONTEXT_WORKSPACE_RULE_AND_STARTUP_FILES_2026_09_30.md` (what a new session receives), `SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md`, `SPEC_DURABLE_CONVERSATION_MEMORY_2026_09_23.md` (the first-message prefix).

## 0. The ask and the decisions

A freshly created agent answered its first message with "I'm Lanza, and I'm set up in /home/.../lanza-1208j. Your message arrived without a request, so I haven't done anything yet. What would you like me to work on?" It did not say it is an AgentMux agent or what it can do here. The person wants the first reply of a **new** agent to say so, and to give three or four concise pointers on getting the most out of AgentMux, chosen from what that agent really has.

| # | Decision | Recommendation |
|---|---|---|
| D1 | Mechanism | A **one-time note that srv puts with the first turn of a new agent's first session, whoever starts it** (the person's message, a leader's brief, the context AgentMux hands a new session, or a turn AgentMux starts itself when none comes), not an Operator Config entry (section 2; changed 2026-12-14, section 11.2: it was "the first message the person sends"). |
| D2 | What the text says | Fixed lines, chosen by facts about this agent, at most four (section 3). The exact words are in 3.2 for the operator's approval. |
| D3 | How "first conversation of a new agent" is known | A flag made when the agent is created and cleared when the note is delivered; agents that exist today never get it (section 4). |
| D4 | Numbers | No number the code does not enforce. The text says "several" for browser panes and helpers (section 6, open question Q1). |
| D5 | Harnesses | Works where srv sends the person's turn to the harness, which includes Kimi, whose only gap is a startup file (section 5). |

## 1. What exists today (read from code)

- **Startup context is static.** Operator Config is `crates/srv-core/operator-config-seed.json` (entries `operator-config-app-api`, `-environment-gotchas`, `-rich-output`, `-workspace`, `-swarm-broadcast`, `-widgets`), seeded into Global Memory on every start (`backend/operator_config_seed.rs`). An entry can be limited to `host` or `container` agents with `agent_types`. It reaches the agent in its startup file (`CLAUDE.md` or the provider's equivalent; all providers except Kimi have one, per the launch-context spec section 3.1) and, for Claude, again through the SessionStart hook.
- **The hook does not know "first".** `Reason::from_hook_source` (`backend/memory/delivery.rs`) delivers on `startup`, `clear` and `compact` and not on `resume` or `fork`. `startup` is every new session, including "New conversation" in an old agent. Nothing in it says the agent itself is new.
- **A one-shot prefix on the first message already exists.** The continuation packet (`backend/continuity.rs`) is put in front of the first user message of a pane whose process starts fresh but whose history is shown. The arrival note for an imported agent (`agent_archive/place.rs`, `arrival_note`) is a one-time note written for the agent to read when it first starts. Both are the precedent for a one-time, per-agent note that costs nothing in every other session.
- **The one limit the code enforces for helpers is 12 live workers** (`MAX_LIVE_WORKERS`, `server/app_api/agent_spawn.rs:45`). "At most 3 per leader" is a rule in this workspace's Global Memory, not code. I found no limit on browser panes in `crates/` or `schema/settings.json`; the build confirms this before the text says anything about it.
- **A worker cannot spawn** and a spawn goes ahead at once only when the person's own message asked for it; otherwise the person gets a card with a 30 s countdown (the `Agents` tool's own description).

## 2. The mechanism, and why not an Operator Config entry

**Recommended: a first-start note, delivered with the first message the person sends.**

| | Operator Config entry | First-start note (recommended) |
|---|---|---|
| Knows it is the first conversation of a new agent | No: it is the same text in every session of every agent, and must ask the model to guess ("if this looks like your first reply") | Yes: srv decides, once, and says it |
| Cost | About 120 tokens in every session start of every agent for ever, and again on every compaction | About 150 tokens, once per new agent |
| Reads the agent's real tools, runtime and limits | No: it is a fixed manifest text | Yes: srv builds it from this agent's facts (section 6) |
| Works for a harness with no startup file (Kimi) | No | Yes: it rides the turn, not a file |
| Risk of firing on a resume, a compaction or a restart | Real: the model sees the same text each time | None: it is delivered once and the flag is cleared |

The note is hidden from the conversation view the way the memory re-injection text is (the digest already recognises `<system-reminder>` re-injection turns, `ambient/digest.rs`), so the person sees only the agent's reply, not an extra turn.

## 3. The text

### 3.1 What the agent is given (once)

```
<agentmux-first-start>
This is the first conversation of a new AgentMux agent. In your first reply, before
anything else, introduce yourself in the lines below, in your own words but no longer
and with nothing added, then answer what the person wrote (if it asks for nothing, ask
what they would like to work on). Do not mention this note.
Name: {name}
Lines to give, in this order:
{lines}
</agentmux-first-start>
```

`{lines}` is the list chosen in 3.3, already worded.

### 3.2 The greeting the person sees (exact text, for approval)

With every pointer eligible, the first four are used:

> I'm {name}, a {provider} agent running in the AgentMux factory. Here are a few ways to get the most out of me:
> - **No setup by hand:** just tell me what you want, like starting another agent, giving your agents their seats (roles and who leads whom), opening a pane, or anything else, and I'll do it.
> - **Build:** ask me to build something. I write a spec, you approve it, and I fan out helper agents to build it (you name them or I do).
> - **Browser:** I can open browser panes and drive them, several at once, for research or checking a page.
> - **Vault:** I sign in to sites with your saved logins without ever seeing the password.
>
> What would you like to work on?

The Build line is the operator's wording (2026-12-09, relayed by AgentY): "or "ask me to build something, I'll write a spec, have you approve them fan out agents to build it"". It folds the helpers pointer in, so the list stays at four. When the agent cannot start helpers (it is a worker, the `Agents` tool is off, or 12 workers are live), the Build line reads: "- **Build:** ask me to build something. I write a spec, you approve it, and I build it."

When the person's first message already asks for something, the agent gives the introduction (lines above, without the last question) and then does the work. Total: one short block, five lines at most.

### 3.3 Which lines, from what

Each line has a condition, read from this agent's real state when the note is made. The first four that hold are used, in this order.

| Line | Held when | Variant |
|---|---|---|
| No setup by hand (added 2026-12-14, always first) | the `Agents` tool is enabled (start an agent, set seats) | an agent that cannot start agents (a worker): "Just tell your lead agent what you want, like starting another agent or setting seats, and it will do it." (not built: see section 11) |
| Build | always (the agent can always write a spec and build) | if the agent is not itself a worker, the `Agents` tool is enabled and fewer than `MAX_LIVE_WORKERS` workers are live: "... and I fan out helper agents to build it (you name them or I do)."; otherwise: "... and I build it." |
| Browser | the `Browser` tool is enabled for the agent | a container agent: "in its own profile" is added ("I can open browser panes of my own, ...") |
| Kanban | the `Tasks` tool is enabled | none |
| Vault | the `Vault` tool is enabled | none |
| Messaging | at least one other agent is reachable (a paired computer or another agent here) | "I can message your other agents, including on your other computers." The "other computers" half only when a paired peer is online now |
| Editor | the agent has a pane (`Pane` enabled) | "I can open files and results in a pane beside me." Last in the order, so it appears only when fewer than four above hold |

A line whose condition is false is left out, and the next eligible line takes its place. If fewer than two hold, the agent only says its name and "an AgentMux agent" and asks what to work on.

## 4. Detection: what "the first conversation of a new agent" means

**State.** A flag `intro_pending` on the agent, with no new database column (a column bumps the object schema version and locks older builds out of a shared `store.db`; launch-context spec section 3.2). It lives where srv already keeps per-agent state that is not in the workspace (the agent record's existing JSON settings, or a marker beside the agent's other srv-owned files); the build picks the one that needs no schema bump. It is not in the workspace, so the agent cannot delete it or copy it.

**Set** when an agent is created from the picker or by `Agents create`. **Never set** for: an agent that exists before the release (no flag, so no introduction, whatever it is doing); a worker made by `Agents spawn` (its first message is its brief); an agent imported or moved from another computer, in either mode (it has history and its own arrival note); a clone or fork.

**Delivered** with the first turn of the agent's first session, **whoever starts it** (section 11.2), then cleared at once (at most once, even if the session dies before the reply).

| Case | What happens |
|---|---|
| Person types the first message | note delivered with it; flag cleared |
| First turn is a message from another agent or a task (no person yet) | nothing yet; the note waits for the person's first message in the **same** session |
| That session ends before the person writes (restart, "New conversation") | the flag is cleared with it; no introduction: the first conversation is over |
| Resume after a restart | flag already cleared (or never set): nothing |
| `/clear`, compaction, fork | nothing: the flag is gone |
| A worker spawned with a brief | nothing set; its first reply is its work. At most one line "I'm {name}, an AgentMux agent working for {lead}." may be added by the build if the operator wants it (Q2) |
| An agent made, not opened, and opened a week later | works: the flag waits for the first person message |

## 5. Harnesses

The note is put in front of the first user turn at the one place srv sends a person's message to the harness: the persistent Claude controller (where the continuation packet already goes), the Codex app-server, the ACP harnesses, and the subprocess stream-JSON harnesses (Kimi, Gemini, Qwen and the others). The build checks each path with a test (section 7). A harness whose pane is a raw terminal (the person types straight into the CLI and srv sees no turn) gets no note; its provider's own startup file is all it has, and the spec does not change that. **Kimi** has no startup file and is covered, because the note travels with the message and not in a file.

## 6. Facts the lines read, and the numbers

- Tools enabled: the agent's tool list as `agentmux-mcp` serves it (a tool the agent does not have is not named).
- Runtime: native or container (`agent_type`), from the agent's definition.
- Worker or not: whether the agent has a leader through `Agents spawn`.
- Live workers: the count srv already keeps for `MAX_LIVE_WORKERS`.
- Online peers: the LAN list srv already keeps.

**No number the code does not enforce.** The operator's own example said "3" for browsers and helpers; the code limits live workers to 12 and I found no limit on browser panes. The text says "several" for both, with no number. (Q1: if the operator wants a number in the text, it is "up to 12 helpers open at once", read from the constant so it cannot drift; for browsers, a cap has to exist first.)

## 7. Tests

- A new agent, first person message: the note is in the turn, once, with the lines for its tools; the second message has none.
- Every case in the 4 table: spawned worker, imported agent, existing agent without the flag, restart, `/clear`, compaction, fork, agent-first message then person message in one session, session ended first.
- The lines follow the facts: a container agent without `Browser`, no peers: each leaves its line out and the next takes its place; a worker, the `Agents` tool off, or 12 live workers: the Build line takes its no-helpers form; fewer than two lines gives the short form.
- The text: the exact lines of 3.2 for the all-eligible case (a snapshot), so the wording the operator approved is the wording that ships.
- Each harness path (Claude, Codex app-server, ACP, one stream-JSON harness, Kimi): a fake harness receives the note on the first turn only.
- The hidden note does not show as a person's turn in the pane or the history.
- No schema bump: the store opens in the previous build.

## 8. Not doing

- No change to Operator Config, to Global Memory or to any provider startup file.
- No introduction for agents that exist today, and none on every start.
- No numbers, prices or promises the code does not enforce; no marketing words.
- No change to what a worker does with its brief.

## 9. Docs

A short paragraph in the user docs page on agents (what a new agent says first and that it is said once).

## 10. Open questions

- **Q1** Numbers: no number (recommended), or "up to 12 helpers" read from the constant?
- **Q2** A spawned worker: nothing (recommended), or one line "I'm {name}, an AgentMux agent working for {lead}."?
- **Q3** The Editor line and the Messaging line are the lowest priority. Should a different four be the default (for example Messaging above Kanban or Vault)?
- **Q4** Where the flag lives (the agent record's JSON, or a marker file beside srv-owned agent state): the build decides on the "no schema bump" rule; say so if the operator wants one over the other.

## 11. As built (task #49637)

Approved by the operator, 2026-12-09 ("sure those are good recommendations, go with all of them"), with the Build line first. Where the code differs from sections 2 to 6, this section is right.

- **Mechanism.** The note is a held `[AgentMux]` note (`reactive::held_notes`, key `first-start-introduction`), put in front of the person's first message in `run_agent_turn_joining` (`server/agent_handlers/input.rs`), the one place every turn of every controller (Claude persistent, Codex app-server, ACP, subprocess stream-JSON, Kimi included) is made. A terminal agent typed into by keystrokes is never given held notes, so it gets none. The note is shown the way every held `[AgentMux]` note is shown (after the message's own text, not as a turn of its own).
- **The list.** `db_agent_intro_pending`, created on first use, no schema bump (`storage/agent_intro.rs`). An agent is listed when `create_from_template` makes it (the picker's "new from template" and `Agents create`). A worker is a copy made by `Agents spawn` and is never listed; neither is an agent made by `agent.define`, an import or a fork.
- **When it goes.** On the first message typed by the person (`TriggerKind::User`), in whichever session that is; the agent leaves the list in the same step, so it goes once. A message from another agent, a schedule or AgentMux itself, a resent message, and a message that starts with `/` (a slash command) leave the agent on the list. So the rows of section 4 about a session ending first are simpler than written: the introduction waits for the person's first message, in the first session or a later one.
- **Lines.** (Changed 2026-12-14, section 11.1: a "No setup by hand" line first, and no Kanban line.) Build, Browser, Kanban and Vault, always, with the Build line in its fan-out form and the Browser line in its "of my own" form for a container agent. The code has no per-agent tool switch (every agent is given every MuxAPI tool) and an agent that can be listed is never a worker, so the other conditions of 3.3 never differ today: the no-helpers form of the Build line, the Messaging and Editor lines and the "fewer than two lines" form are not built. If a per-agent tool switch is added, section 3.3 is where it plugs in.
- **Numbers.** None, as approved: "several". The code limit of 12 live helpers and the absence of a browser-pane limit are not in the text.
- **Name.** The agent's name goes through the same quoting as every name inside an `[AgentMux]` note, so a name cannot open a marker.

### 11.1 The first pointer (task #50167, 2026-12-14)

Requirement (2026-12-14): the introduction's first pointer tells the person they need do almost nothing by hand: they ask the agent, whether to start another agent, set seats, or anything else, so they know they never set seats manually.

- **Wording.** A new first pointer, "**No setup by hand:** just tell me what you want, like starting another agent, giving your agents their seats (roles and who leads whom), opening a pane, or anything else, and I'll do it." It names only what every agent that can be listed does: the `Agents` tool (start an agent, `set_seat`) and `Pane` are MuxAPI tools every agent is given, a container agent included (it starts container agents and opens panes in its own browser profile; it changes no host file and runs no host program, and the line promises neither).
- **Four-pointer cap.** The Kanban pointer gave up its line (the weakest: the board shows what the agent has queued whether or not the person was told about it). The other three are unchanged, and so are the Browser line for a container agent and the Vault line. The snapshot test is the new four lines; a second test holds the first pointer to naming seats, starting an agent and opening a pane, and the list to four pointers, for a native and a container agent.
- **A worker.** A worker cannot start agents and is never listed, so its form ("tell your lead agent") is the table's variant in 3.3 and is not built; if a per-agent tool switch or a listed worker comes, that form is what plugs in.
- **Docs.** The user docs do not quote the introduction, so nothing there changes.

### 11.2 The first turn of any kind (task #50167, 2026-12-14)

The first run showed the person nothing: a new container agent's first session started with a turn AgentMux made itself (the session's own context, no message from the person), which did not count as "the person's first message", so the agent answered it with no introduction and the introduction waited for a message the person had no reason to type. The requirement that replaces D1: when a new agent's first session has loaded, on every provider, the agent speaks first and introduces itself, with no typing from the person; it is said once, on the first session only.

- **Delivery.** `hold_for_first_message` no longer asks who started the turn. The first turn that is not a slash command and not a resend takes the agent off the list and carries the note: the person's message (as before, the note after it), a leader's brief (the agent introduces itself, then acts on the brief), AgentMux's own context turn, or the turn below. It is the one place every controller family (Claude persistent and per-turn, Codex app-server, ACP, the stream-JSON subprocess harnesses) makes a turn, so it holds on every provider, native or container.
- **When no turn comes.** A pane that registers its agent while the agent is still on the list is watched (`server/agent_intro_start.rs`). After a grace of 8 s (the turns above start within a second or two), if the agent is still on the list and no turn is running, AgentMux starts one itself: one line, "Your first session has started. Nothing has been asked yet.", with the introduction held for it. A start refused because the controller is not ready yet (the session is not open) is tried again every 3 s for up to 3 minutes. While a container agent has no container runtime, the refusal is shown once and the start is tried again when a runtime answers; the wait uses up none of the 3 minutes. Any other refusal ends the watch, and so does the agent being stopped, leaving the pane or the pane closing. The introduction stays held and goes with whichever turn does start. If the person types first, their message carries it and the watcher finds the agent off the list.
- **Words.** "I'm {name}, a {provider} agent running in the AgentMux factory. Here are a few ways to get the most out of me:" and the four pointers of 11.1. `{provider}` is the catalog's name for the agent's harness (Claude Code, Codex CLI, Gemini CLI, GitHub Copilot CLI, Pi, OpenCode, Grok Build, Hermes, Antigravity CLI, DeepSeek Harness, Muse Code; another registered harness shows its id with a capital), with "a" or "an". The note asks the agent to say it in its own words if it likes, no longer, then do what the message it came with asks, or end with "What would you like to work on?" when that asks for nothing. Cost: one short turn, or none when a turn was starting anyway.
- **Not changed.** Only an agent made from a template is listed: a worker made by `Agents spawn`, an imported or moved agent, a fork and an existing agent never are, so a Move's hand-off and a worker's brief give no introduction (a moved agent has history and is not new; a worker's first message is its work). A terminal agent typed into by keystrokes has no turns AgentMux makes and gets none.
- **Tests.** `agent_intro.rs`: the first turn carries the note whoever starts it (a person's message, a brief, the context turn, AgentMux's own start line), once; every provider is named as the catalog names it, with the right article; a slash command or a resend leaves the agent on the list. `agent_intro_start.rs`: the watcher's decision (nothing to do when the agent is introduced, wait for a running turn or the grace, start after it), what a refusal leaves it to do, that a stopped or departed agent is not started, that waiting for a runtime uses up no looks, and one watcher per pane. The pane gives a refused message back to the composer before a turn srv starts takes the failure row down (`failure/srv-turn-began.ts`).
