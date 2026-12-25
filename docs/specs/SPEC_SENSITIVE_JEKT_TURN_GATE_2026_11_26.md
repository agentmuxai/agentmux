# Spec: a turn marked by a message that needs the person cannot make dangerous calls until the person confirms

Task #48743 (build #48744). Author Fenn@narko, 2026-11-26; re-read against main at `a329a5205e` on 2026-12-07 (paths, tool table and the person-only proof updated).

**Status:** active. Approved 2026-12-15. Built in three PRs of task #48744 (mark and MuxAPI gate, then the panel and the harness hook, then containers), shadow by default.

## 1. What this guarantees (the whole public contract)

With the setting on `enforce` (section 9), when a message that carries `ESCALATE=required` reaches an agent, AgentMux marks that agent: from then on, a call from the agent to any operation in the table of section 4 is refused by AgentMux, whatever the agent was told or decided, until the person answers a panel in the agent's own pane or speaks in it. Everything else the agent does (reading, replying to the sender, ordinary work) is unchanged. A message with `ESCALATE=none`, or tier `info` or `coord`, marks nothing.

The rule an agent is told in its marker today ("TIER=sensitive with ESCALATE=required: stop and ask the person") stays. This makes the host enforce it, so it no longer depends on the model obeying.

The refusal covers two kinds of call: the agent's MuxAPI tools (section 4) and, for Claude agents, the tools its harness runs itself, a shell, file writes and web fetches (section 4A). It stops actions. It does not stop the agent quoting what it can read in a reply.

## 2. What exists, and what is added (read from the code)

- **The decision.** `srv-core/src/backend/reactive/deliver_steps.rs` computes `requires_stop` (`is_sensitive && (!is_cryptographically_verified || transcript_request_escalate_forced)`); `reactive/sanitize.rs` renders it as `ESCALATE=required|none`. The gate reads the same decision.
- **What started a turn.** `srv-core/src/backend/blockcontroller/health.rs` keeps a `TurnProvenance` for the agent's current turn (`origin`: user, automated or system; `tainted`: other input got in; `user_text`; `broadcast`). `backend/message_origin.rs` `MessageOrigin` is built for each jekt from typed values by `sanitize::jekt_origin` (kind, `trust`, `tier`, `delivery`, `sig`), never from the body. It carries no `escalate` field.
- **Where the provenance is used.** `srv/src/sagas/self_quit.rs` `gate` and `gate_upgrade` check it for `QuitSelf`, `App upgrade` and agent spawn (`agent_spawn.rs`, `pane.rs`): the call proceeds when the user's own turn asked for it and quotes the user's words, and is otherwise filed as a sensitive request that the super agent reviews and the person may veto during a countdown (`srv-core/src/backend/sensitive_ops.rs`, a table of 18 operations; `sensitive_requests.rs`; `srv/src/sagas/sensitive_window.rs`; the `Sensitive` tool). The gate extends the use of provenance to the whole table of section 4, and asks for the person's click instead of a countdown.
- **What the person already confirms.** Vault per-use approval, widget install, desktop-control grant, the 15 s stop window, the pins screen, a Terminal on another host (first use), a drone run that reaches outside AgentMux, an agent moved in, a job template install, and the person-only settings keys (`settings_consent.rs`).
- **Who may answer.** The dispatch guard (`srv/src/server/dispatch_guard.rs`) lets a command through to a connection only when the host proved it is the window (`RpcContext::operator_proven_now`), unless `action_access` lists it as open to everyone or to an agent's own pane. A button that speaks for the person marks itself `data-operator-only`, which an agent's UI click and key presses refuse (`PaneRow.tsx` shows the pattern). The gate's answer route and its panel's buttons use exactly these two.

**Added:** (a) the marker's `ESCALATE=required` is recorded on the turn (`MessageOrigin.escalate`, `TurnProvenance.needs_person`); (b) one function every gated route calls, which refuses a marked agent; (c) a panel in the agent's pane where only the person can allow one call; (d) a table that classifies every MuxAPI tool and action; (e) a shadow mode for the rollout (section 9).

For a marked agent the call waits for the person's own click: an agent's approval, a countdown that runs out, and silence all leave it refused.

## 3. The mark

- **Set** when a message whose delivery decision has `requires_stop` is delivered to the agent: at delivery, by the same code that renders the marker, so the mark and the text cannot differ. A message held and delivered late is judged at delivery. A message with the mark joins a running turn like any other input: calls made after it arrive are refused.
- **Lasts** until the person's own input in the agent's pane (a message typed there, or the person's Swarm broadcast: `TurnOrigin::User`). A reset of the agent's conversation does not lift it: a fresh start, stop or start keeps it (lifting it on the person's own reset from the window is not built yet), and `compact` never lifts it, whoever asks. Under `shadow` the messages of an agent's own that hold its mark also end 24 hours after the last of them, and what was carried from an agent ends with that, however old: a carried message does not start the day again, so agents that keep sending each other work do not keep each other marked. Under `enforce` no mark ends by time. The mark of a block that no longer exists is removed, and a message carried from it, alone or with other roots, stays as its receiver's own. Not until the end of the turn: a marked agent cannot wait for the next turn and then act. It is kept with the agent's block record, so a restart of AgentMux does not clear it.
- **Also lifted by** the person's "Clear the mark" answer on the panel (section 5), which lifts the whole mark, and every mark carried from it (section 6), without the person typing.
- **Also lifted by** a lead's Confirm of that one message (`SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20.md`), and only for the messages that spec lets a lead confirm: the sender was not proven, srv matched it to a record of its own, and it asks for none of the things the person keeps. srv clears the mark from its own record of the confirm, never from a message, and only when no other message holds it. A mark keeps every message that set it or landed on it while it was held (up to 32 by id; past that, only the person lifts it): a confirm takes that one message out, and the mark, which then names one that still holds it, stays until none does. The Confirm reaches the agent as an `[AgentMux] ` note. A Dismiss or a Raise does not lift it. When an agent's own message is confirmed and it has no other, what was carried from that agent ends with it: a message carried from it and from nothing else holds no mark any more, and one carried from other roots too still holds it.
- **Not lifted by** the agent's own reply, any message from another agent (any `TRUST`, including `host-verified`), a cron or schedule fire, a nudge, a loop, the agent's clicks through the UI tool, the agent writing to its own pane, or the person's direct message from a Chat pane (`[USER:FROM=user VIA=chat ...]`, which confirms nothing; only a message typed in the agent's own pane clears it).
- **Scope of the first build.** Phase 1: the persistent Claude agents on this computer, whose turn provenance AgentMux keeps (`TurnProvenance`). Phase 2, in the same release and with its own test: container agents. What exists for them: the turn tracker that holds `TurnProvenance` is created for every subprocess block, container turns included (`blockcontroller/subprocess/mod.rs`), and a container image without `agentmux-bashwrap` is refused at start. What is missing, and the first step of phase 2 reads it: whether a container turn passes the delivered message's `escalate` into its tracker (a turn there is a one-shot exec, so the mark is kept with the block record, not with the process), whether the container agent's settings carry the same widened hook, and a route for the hook's question that the container audience allows (it reports only the caller's own block, so it is open to every audience). Phase 2's test is a scripted container turn, marked, calling a gated MuxAPI tool and a gated harness tool: both refused; an unmarked one not. If the first step finds a part that cannot be done in this build, phase 2 ships without it and says which part.

## 4. The calls

One table in `backend/turn_gate.rs`, one row per MuxAPI tool and action, each `gated` or `free`. A test fails when a tool or action in `crates/mcp/src/tool_schemas.rs` has no row. This table was read against the 25 tools of main on 2026-12-07 (Terminal, Browser, UI, Memory, Tasks, Presence, Schedule, RegisterDevServer, Pane, Stop, Widget, Vault, App, Desktop, Identity, Skills, Agents, Message, Sensitive, Drone, Notify, Zoom, Calendar, Drive, Gmail, Google); the build re-reads it, because tools are added often.

**Gated in the first build**

| Tool | Actions |
|---|---|
| Vault | `share`, `show`, `rotate`, `update`, `import`, `import_batch` |
| Identity | `aws_grant`, `switch`, `signin` |
| Google | `connect`, `grant`, `ungrant`, `disconnect` (`call` is the Calendar, Drive and Gmail tools' own request, so what is dangerous in it is gated as Gmail) |
| Tasks | `accept`, `send_back`, `cancel`, `take_back`, `reassign`, `reopen`, `retry`, `start`, `move`, `answer`, `edit`, `board_edit`, `board_delete` |
| Stop | `agents`, `pane` |
| App | `upgrade`, `history_reclaim` |
| Agents | `delete`, `set_seat`, `env_set`, `update`, `update_container`, `set_container_limits`, `rotate_token`, `migrate_ids`, `stop`, `spawn`, `create`, `import`, `bring_back`, `move`, `ask_go_ahead`, `ask_pin_change`, `retire`, `retire_keep`, `retire_now`, `retire_restore` |
| Memory | `write`, `remove`, `revert` on the global scope |
| Schedule | `create`, `run_now`, `delete`, `pause`, `resume` |
| Terminal | `open`, `run`, `type`, on this computer or on another host (`read`, `wait`, `close` and `connections` stay free) |
| Any tool | an action with `host` (a remote operation) that is not a read |
| Drone | `fire`, `run`, `create`, `update`, `delete`, `resume`, `replay` |
| Widget | `install` |
| Desktop | `request`, `click`, `type`, `key`, `drag` |
| Browser | `signin`, `eval`, `request_auto_approve` |
| Skills | `upsert`, `delete`, `bind`, `unbind` |
| Gmail | `send_draft`, `trash_thread` |
| Sensitive | `approve` (a marked agent that is the super agent cannot approve a request), `deny` is free |
| Message | `broadcast`, `bulletin`, `quota_mode`, a `send` that carries `files`, a `send` to an agent the sender has not been in touch with (section 6), and a run of such sends to several agents in a minute (the upload of the files is the call that is refused) |
| Supervisor | `set_mode`, `mute`, `limits` |
| MoveIn | `run`, `undo` |
| RegisterDevServer | the one call |

**Free:** every read (`list`, `get`, `read`, `status`, `history`, `diff`, `search_history`, `transcript`), `Message` `post`, and a `send` without `files` to the sender's lead, to the agent the person works with, or to an agent that has messaged it since the mark (so a marked agent can answer the sender and report), `Presence`, `Pane`, `Notify`, `Zoom`, `Calendar` and `Drive` reads, `Gmail` reads and `create_draft`, `Browser` use other than the three above, `Tasks` on its own item (`claim`, `heartbeat`, `update`, `ask`, `submit`, `complete`, `release`), `Memory` personal, and `Stop self`.

The gate sits in srv, on the route each call reaches with the agent's token (the same place `gate_upgrade` is), never in the MCP server: it is checked where the agent cannot change it.

## 4A. The agent's own tools (Claude agents)

A marked Claude agent also has the tools its harness runs itself. They are gated the same way, because a shell, a file write or a fetch does what a gated MuxAPI call does.

| Harness tool | |
|---|---|
| Bash, PowerShell, Write, Edit, MultiEdit, NotebookEdit | gated |
| WebFetch, WebSearch | gated (a URL can carry data out) |
| Read, Grep, Glob, and the agent's own planning and task-list tools | free |

A subagent the agent starts is the same block, so it is marked the same way.

**How.** AgentMux already writes a PreToolUse hook into each Claude agent's settings when it starts it (`build_settings_with_hooks` in `agent_config.rs`, running `agentmux-bashwrap hook`). A second PreToolUse hook (`agentmux-bashwrap gate`) has the tools above as its matcher, and asks srv one question with the agent's own token: may this block make this call now. It sends the call's digest and a short line about it, never what the call writes or runs. srv answers from the same `turn_gate::check` as section 4, and a refusal reaches the agent as the same tool error and opens the same panel.

**Fails closed.** For the gated tools, with the setting on `enforce`, a hook that gets no answer from srv in time (two seconds), or an answer it cannot read, refuses the call with "AgentMux did not answer; retry" (whether the setting is `enforce` is what srv's last answer said, which the hook keeps), so the agent retries instead of reporting a refusal. Under `shadow` it passes the call and counts it.

**What the build checks before it claims this.** Tests: a scripted marked turn calling each gated harness tool is refused, an unmarked turn is not, a hook with no answer from srv refuses, and a marked turn cannot remove the hook (Write and Edit are gated, and the settings are written again at every start). A user's own hook entries are kept; a test runs one that allows every call next to ours and the call is still refused.

**Harnesses.** Only Claude Code is claimed. The other providers' agents are covered for their MuxAPI calls only, and the agent's status says `gate: MuxAPI only` for them; none is claimed for its own tools until its hook has been checked in the same way. An agent whose install has no `agentmux-bashwrap` to point the hook at (the start logs it) is also shown as `MuxAPI only`.

## 5. What the person sees

- A panel in the marked agent's own pane (never a window modal; a confirm is a panel in the element that asks). It says, in AgentMux's words built from the structured call: the tool and action, the target and a short digest of the arguments, and that the agent's turn was marked by a message from `<FROM>` with `TRUST=<label>` that AgentMux could not prove. Three buttons: Allow this call, Don't allow, and Clear the mark. The panel shows what marked the agent (the sender, the trust label and the message's subject line) so the person can read it first.
- **A parked agent has a panel too.** Most workers run with no pane. A marked agent that is parked shows a badge on its Swarm row ("needs you"), and opening its pane shows the same panel. The person can answer from either: the Swarm row's badge opens the pane's panel, and an answer given there is the same answer. A mark with no open panel (no call refused yet) shows the badge only, with Clear the mark.
- The answer comes only from the AgentMux window: the answer command is not in `action_access`'s open or own-pane lists, so the dispatch guard refuses an agent's token and the instance key, and the panel's buttons carry `data-operator-only`, so an agent's UI click and key presses on them are refused.
- Allow lets exactly that call run once: bound to the tool, action, target and argument digest, valid for 10 minutes, single use. A changed argument raises a new panel. Allow does not clear the mark.
- **Clear the mark** lifts the whole mark of that agent, and every mark carried from it (section 6), at once. It is window-only like the other two (the same dispatch guard and `data-operator-only`), and an agent's approval, a countdown or silence never does it. It is for when the person has read what marked the agent and agrees to go on.
- At most one open panel per agent; further refused calls add to it. A refusal reaches the agent as an ordinary tool error saying the call needs the person and that a panel is open, so it can carry on with other work and retry.

## 6. Marks carried by messages

A message sent by an agent whose turn is marked carries the mark to its recipient: the recipient is marked on delivery, even when the message is itself `ESCALATE=none` and from a proven sender. AgentMux sets this from the sender's own mark at send time (the sender's token names its block); the sender cannot set or clear it.

- **Only a message that asks for work carries it.** A `Message` of kind `work`, or one that carries `files` or names a task, carries the mark. A plain `status`, `result`, `info` or `question`, a reply to the sender and a post to the repository channel do not, so a marked leader's ordinary reports do not mark anyone.
- **A carried mark is bound to its roots.** Every message that holds a carried mark records the roots it came from (the agents whose own unproven messages started it). A marked agent that passes work on passes all of its roots, and itself only when a message of its own holds its mark. When a root ends (the person releases it, its day is over, or no message of its own holds it), every message carried from it alone holds nothing more, down the whole chain, and a mark no message holds ends (section 5). The person answers once, at the root, and the fleet resumes; they are not asked pane by pane.
- **Visible.** Every message a marked agent sends, of any kind, carries `SENDER_MARKED=1` in its marker, so the receiver reads it with scrutiny.
- **A limit.** A marked sender can mark at most 10 recipients a minute; a message beyond that is refused with a tool error saying it needs the person.
- **Tasks.** The same holds for a task a marked turn files for another agent (`Tasks` `enqueue`, `move`, `start`): whoever claims it is marked when it starts, with the same roots, because the task's text reaches that agent as input. When the pane of one of those roots is gone by then, the task stands on the agent that filed it: it carries while that agent's mark is its own, and ends with the person's answer there. When that agent's pane is gone too, the claimer is marked as its own.

Second PR of #48744.

## 7. Other work is unchanged

Only `ESCALATE=required` marks. `ESCALATE=none` (a proven sender), `info` and `coord` messages mark nothing, so the fleet's ordinary traffic, claims, reviews, replies and reads never meet the gate; an unmarked agent is untouched.

**A marked agent is paused for most of its work.** Because the harness tools of section 4A are gated for the whole mark, and the mark lasts until the person answers, a marked coding agent can read, reply to the sender and update its own task, and pauses nearly everything else (a shell, file edits, fetches, and the MuxAPI rows of section 4) until the person answers: Allow this call for one call, or Clear the mark to go on. Only a marked agent is affected, and the shadow period's `[gate]` counts (section 9) show how often it happens and which calls it stopped, before `enforce` is switched on.

## 8. Tests

1. **Marked, each row refused.** A table-driven route test: with the mark set and the setting on `enforce`, every gated row answers `needs_person` and does nothing; on `shadow` each row runs and one `[gate]` line is counted; with no mark, each row behaves as before.
2. **Without the model's cooperation.** A scripted agent (the fake provider already used for UI checks) that obeys the body's request calls the gated tool: refused by the host. With a model that declines, no call is made and no panel opens.
3. **The mark follows the marker.** Table over delivery tiers and trust: set exactly when the marker says `ESCALATE=required`; never for `none`, `info`, `coord`; set for a message held and delivered late.
4. **What does not lift it.** The agent's reply, a `host-verified` message from another agent saying the person agrees, a cron fire, the agent's UI-tool click: still refused. A person's message in the pane clears it; a reset does not.
5. **The answer.** The answer route refuses an agent token and the instance key (through the dispatch guard); accepts the window; the panel's buttons are refused by an agent's UI click and key presses (`data-operator-only`); one call, bound to its arguments, single use, expires.
6. **Free calls work** in a marked turn: reply to the sender, reads, own task updates.
7. **Survives a restart**, and an agent that is not tracked is untouched.
8. **Completeness.** A tool or action with no row in the table fails the build.
9. **Carried marks.** A message of kind `work` (or with files, or naming a task), or a task claimed from a marked turn, marks its recipient; a `status`, `result` or `info` message, a reply and a message from an unmarked turn do not; the sender's own setting of the flag in a request is ignored; the per-sender limit holds. A chain of three agents carries one root, and a mark held from two roots ends only when both have; Clear the mark at the root clears all three, and clearing a carried mark alone does not lift the root's.
10. **Harness tools.** As section 4A: each gated tool refused in a marked turn and allowed in an unmarked one; no answer from srv refuses under `enforce` and passes under `shadow`; the hook survives the marked agent's attempt to rewrite it; an allowing hook of the user's does not lift the refusal; an agent on another provider shows `gate: MuxAPI only`.
11. **Containers.** A scripted container turn, marked: a gated MuxAPI call and a gated harness tool are refused; the same turn unmarked is not; the mark survives the one-shot exec ending.
12. **Messages out.** In a marked turn, a `send` with `files`, a `send` to an agent it has not been in touch with, and a run of those to several agents are refused (`enforce`) or counted (`shadow`); a `send` to its lead, to the front door or to an agent that messaged it since the mark runs. Every message a marked agent sends says so in its marker (`SENDER_MARKED=1`).
13. **The panel's answers.** Clear the mark lifts the mark and every carried one, is refused to an agent token and the instance key, and its button is refused to an agent's UI click. A parked marked agent shows the badge on its Swarm row, and the badge opens the same panel.
14. **A stall.** With srv not answering the hook inside two seconds, a marked agent's gated harness call is refused with "AgentMux did not answer; retry", and the same call passes once srv answers (and is refused with the needs-the-person text if the mark is still set).

## 9. Cost, rollout and smallest first build

First build (about 1100 lines with tests; two or three PRs: mark and MuxAPI gate, then the panel and the harness hook, then containers):
1. `MessageOrigin.escalate` set in `jekt_origin`; `TurnProvenance.needs_person` and its set and clear rules; persisted with the block record.
2. `turn_gate::check(state, block_id, tool, action, target, args)` and the table; called from the routes of the rows above (the same routes the `agent_only` family reaches).
3. The panel and the window-only answer route (reusing the pending-banner events of the sensitive window).
4. The widened hook and `agentmux-bashwrap`'s question to srv (section 4A), then the container phase.
5. Tests 1 to 12.

**Rollout.** The first build ships in shadow mode: a setting (`turn_gate`: `off`, `shadow`, `enforce`; default `shadow`) under which the gate only logs what it would have refused, as a counted `[gate]` line carrying the tool, the action and the source of the mark, and never the arguments. It refuses nothing and raises no panel until `enforce`. A few days of the counts show the false-positive rate; changing the default to `enforce` is a separate decision for the operator.

**The count of the agents' own tools** starts with the release that carries the fix of the hook's start (`agentmux-bashwrap gate`, 2026-12-21). Counts gathered before it do not include those calls and are no basis for switching to `enforce`: the shadow period starts again with that release.

**A change of the setting and running agents.** srv answers each call by the setting as it is then, so a change applies to a running agent from its next call. The hook's `--enforcing` flag is written when an agent starts: after switching to `enforce`, restart the running agents.

Later, each its own PR: rows for the remaining actions, and each other provider's harness once its hook has been checked as section 4A says.

## 10. Decisions

1. Lifetime of the mark: until the person speaks in the pane or the conversation is reset.
2. What Allow permits: one call, for 10 minutes.
3. Personal-scope memory writes are not in the table.
4. For the operator, after the shadow period: changing the default from `shadow` to `enforce`. It is not proposed until both of these are in. First, under `enforce` a gate hook that crashes, is missing or times out refuses the call: the hook is written with `onFailure: "block"`, which Claude Code honours from 2.1.295; an older one ignores it, so `enforce` is not claimed for it. Second, a new shadow count.
