# Spec: Intelligent compaction for ACP harnesses: the agent is told when and what to do, and `Agents compact` / `Agents fresh` work for every ACP agent

**Status:** active — approved with the recommendations of section 5; built in two PRs: the first, #8943 (merged), is P1 (the reading, the hint and the listings) and P2 (`Agents compact`) together, because the note names `Agents compact` and must not point an agent at a refused command; the second is P3 (the `Agents fresh` check) with four follow-ups of the first review; the harness table of section 3 was filled by the probe of 2026-12-03. **Author:** Mirin@narko, 2026-12-03. **Read at:** `origin/main` `c0c8eeb2e2`, and the pinned npm packages of dsh (0.2.2-rc.5) and pi-acp (0.0.35), read as text only (nothing was run).
**Builds on:** `SPEC_AGENT_SELF_COMPACTION_2026_10_23.md` (the reading, the hint, `Agents compact` and `Agents fresh` for Claude and Codex), `SPEC_ACP_CONTROLLER_2026_04_16.md`, `SPEC_BYO_HARNESS_CUSTOM_ACP_MANIFEST_2026_11_12.md`.

Marks: **[code]** read in the repository, **[read]** stated by a harness's own package or docs, **[to test]** not checked; the first real session of the build settles it.

## 1. What is asked (requirements)

1. An agent on an ACP harness is told when its context is large and what it can do, as a Claude agent is: one `[AgentMux]` note at the end of a turn, with the same re-arm rules.
2. `Agents compact` works for an ACP agent through the harness's own compaction, at the end of a turn, and reports the size before and after.
3. `Agents fresh` works for an ACP agent: a new session that starts on the handoff.
4. The size AgentMux reads shows in `Agents context` and `Agents list` for ACP agents, and the note to the agent's leader keeps working.
5. Nothing changes for Claude, Codex or container agents.

## 2. What exists today [code]

| Piece | Claude and Codex | ACP harness |
|---|---|---|
| The reading (`context_reading.rs`) | fed from the stream (`observe_claude_frame`) or the session file (`observe_codex`) | **not fed**: `Agents context` says "no reading yet" |
| Turn-end hint (`take_turn_end_hint_for`, held under `compact-hint`) | held at a clean turn end (`persistent/stdout_reader.rs`, `container_spawn_steps.rs`) | **never given** |
| `Agents compact` (`agent_context.rs::compact_request`) | sends `/compact [focus]` (Claude) or `/compact` (Codex) as the next turn | refused: "this harness has no compaction AgentMux can start" |
| `Agents fresh` | ends the session, sends the handoff as the new session's first message | **already allowed** (`fresh_supported`, `AcpController::start_fresh_session` ends the process and forgets the saved session id) |
| Leader's note (`acp_spawn.rs::watch_context`) | not used | told at 300K and 600K from `usage_update`, held, never waking the agent; says AgentMux has no context budget |

A requester's brief said `Agents fresh` is refused for ACP; on current main it is not, so the work for it is a check, not a build. `compact_when_turn_ends` already waits for the turn's end and sends the message as AgentMux's own turn; the turn-end wait matters for ACP because a harness that takes one prompt at a time refuses a second (fixed separately, a message that arrives mid-turn now queues, PR #8933).

## 3. What each harness offers

The harnesses left after the beta harness removal are Copilot, dsh, Grok, OpenCode and Pi, plus any harness a person adds with a custom ACP manifest. A table that AgentMux keeps by hand goes stale with each pin, so the spec's rule is that **the harness says it**: ACP agents announce their slash commands in an `available_commands_update` notification after `session/new` (`acp-translator.ts` already reads it for the pane). Compaction is offered when that list names a command `compact` (an `/compact` the harness runs when it arrives as a prompt's text).

| Harness (pin) | Announces `compact` | `Agents fresh` | Facts |
|---|---|---|---|
| Pi via pi-acp (0.0.35) | **yes** [read] | yes [code] | `/compact [instructions]` runs pi's compaction with optional instructions; pi-acp builds its command list with `compact` in it. `session/new` needs an API key or sign-in, so the list could not be observed signed out. Automatic compaction is announced in the stream. Right after a compaction pi may not have a trustworthy token count, so the client keeps the previous value until the next response |
| dsh (0.2.2-rc.5) | **no** [probed] | **yes** [live: a dsh agent's context went from 607K to 79K tokens through it] | `session/new` works signed out and announces no commands. `/compact` sent as prompt text goes to the model (the answer was an error about the missing API key), so it is not a command over ACP. `compaction-basic` compacts on its own at `floor(min(W × thresholdRatio, W − O − headroomTokens))`, `W` = 1,048,576, `thresholdRatio` default 0.8. There is no token field and no env var. AgentMux seeds `thresholdRatio` in that agent's `DSH_HOME` from `agent:compactat` (section 4.7). It offers `session/resume`, no `session/load` |
| OpenCode (1.19.6) | **no** [probed] | yes [code] | `session/new` works signed out; the list is `customize-opencode`, `init`, `review` |
| Copilot (1.0.115) | unknown [probed to sign-in] | yes [code] | `initialize` works; `session/new` answers "Authentication required" signed out. Offers `loadSession` |
| Grok (1.0.92) | unknown [probed to sign-in] | yes [code] | the same: `initialize` works, `session/new` needs a Grok sign-in. Offers `loadSession` and `session/resume` |
| Claude Code | yes (`/compact [focus]`) [code] | yes [code] | outside ACP; unchanged |
| Codex | yes (`/compact`, no focus) [code] | yes [code] | outside ACP; unchanged |
| Gemini (`gemini -p` per turn, 0.71.1) | no [read] | yes [code, live pending] | its `/compress` runs in headless mode but starts the compression without waiting for it and then sends the text to the model, and the process exits when the turn does; so it is not offered. A pane resumes with `-r <id>` only when it has an id, so a fresh start is forgetting the id. Its stream reports tokens summed over a turn's calls, not the size of the context, so there is no reading yet |
| Muse (MSP, 1.4.14-R7309.1) | **yes**: the host's own `session/compact` [read: the binary's schema export; live: a real `muse serve` on its echo provider refuses it with `compaction_unavailable`, which the agent is told], no focus | yes [live: a real `muse serve` on its echo provider opened a new session after the fresh start] | MSP sends `session/contextUsage` (used tokens, window, pressure), which feeds the reading, the window-relative hint at a completed turn's end and the before and after of a compaction. [to test] on a signed-in session: that a provider with compaction accepts `session/compact`, and that the first `session/contextUsage` after it is the size it left (not the summarizing call's) |
| custom manifest | by what it announces | yes [code] | no hand table |

[probed] means observed by the read-only probe of `initialize` and `session/new` with a scrubbed environment, no prompt (dsh was also given one `/compact` prompt, answered by an API-key error before any model call); recorded as fixtures. [live] was seen on a running agent. A signed-in session of Copilot, Grok and Pi settles their [unknown] and [read] cells; because the decision is made from what the harness announces at run time, none of the design waits on it. Until a harness has announced, the agent gets the fresh-only wording. A session that ends its first turn with no announcement is recorded as unable to compact, in the same words as the refusal (section 4.7).

## 4. Design

### 4.1 The reading

`usage_update` carries `used` (tokens in the conversation) and `size` (the window). `watch_context` already reads both. It also calls a new `context_reading::observe_acp(block_id, used, size)`, which sets `tokens` and `window` and counts the call (as `observe_codex` does). `auto_compact_at` stays empty: a harness's own automatic compaction point is not known. A reading is not trusted for a hint right after a compaction until a `usage_update` arrives after the compaction's turn (Pi's note above).

### 4.2 The hint

At a clean turn end (`on_prompt_resolved`, the turn over and not by an error) the controller calls `hold_turn_end_hint(block_id, true)`. The note rides the agent's next message on the held-notes path, exactly as Claude's does.

- **Thresholds are relative to the window for ACP.** The Claude defaults (hint 400K, fresh 150K, re-arm 250K) assume a 1M window; a 256K harness would never reach them. For an ACP agent the hint comes at the smaller of the setting and 40% of the window, the fresh hint at the smaller of the setting and 15%, the re-arm point at the smaller of 250K and 25%. Claude's thresholds stay as they are.
- **The wording names what works.** When the harness offers compaction: the existing sentence (compact, with a focus; or fresh after a finished task). When it does not: only `Agents fresh` with a handoff, and the sentence says compaction is not available for this harness, so the agent is never told to run a refused command.
- The settings `agent:compacthints`, `agent:compacthintat`, `agent:freshhintat` apply as for Claude; the rate limits (50 calls, 10 minutes) apply.

### 4.3 `Agents compact`

`compact_request` for an ACP provider returns `/compact` plus the focus when the harness's own command list has `compact` and the harness takes arguments (Pi); `/compact` alone for one that takes none (the focus is dropped and the answer says so, as it does for Codex); a refusal when the harness did not announce compaction, or has announced no commands ("this harness can't be compacted by AgentMux; start fresh"). It is sent by `compact_when_turn_ends`, never mid-turn, and the reading's `compacting` flag is set until that turn ends.

**Before and after.** The tokens at the request are kept; the first `usage_update` after the compaction's turn is the "after". srv logs both and holds one note for the agent's next turn: "[AgentMux] Compacted: 512K to 61K tokens." If the after is not smaller, the note says the compaction did not shrink the context and the agent should start fresh.

### 4.4 `Agents fresh`

Works for every ACP harness, and the build checks it per harness. After `start_fresh_session` the saved session id is forgotten, so the launch that follows asks for `session/new`: a test feeds each recorded `initialize` answer (dsh, Pi, Grok, Copilot, OpenCode) to the handshake and checks that without a saved session the request is `session/new`, while the same answer with one takes the old session back (`session/load` or `session/resume`). The old session's id is logged when it ends and named in the new session's first message, so a person can take the old session back from the harness. dsh was also checked live. A harness that cannot is refused with the reason; none of the recorded ones is.

### 4.4a Follow-ups of the first review

- `Agents context` works its hint out with the same rules as the turn-end note (the window's sizes, compaction offered only when announced) for an ACP agent, so the two agree.
- A harness's command announcement counts while it replays a session it loads, so a restored agent keeps `Agents compact`.
- A compaction is tied to the id of the `/compact` prompt: the end of any earlier prompt neither finishes it nor drops it.
- The rule that refuses `Agents compact` and `Agents fresh` fewer than 50 calls after the last one does not hold an ACP agent whose context is past its fresh-start point (15% of the window, at most the setting): a harness's updates are not one per model call, and one without compaction has no other way to shed context. The ten minutes between two always hold, and a refusal says when it will be allowed (the minutes left, or the calls and the size).

### 4.5 The leader's note and the listings

The leader's held note keeps its two levels, but its sentence no longer says AgentMux has no budget for the harness; it says whether the agent was told to compact or start fresh. `Agents context` and the live facts behind `Agents list` read `context_reading`, so they show an ACP agent's size as soon as it is fed; `Agents context` stops saying "no reading yet" once one has arrived.

### 4.6 Not in the first build: the backstop

`agent:compactbackstopat` (srv compacts a container agent over 600K without being asked) is not extended to ACP agents: harnesses compact on their own under pressure (dsh, Pi), and a forced `/compact` the harness refuses mid-task is worse than the hint. Decision 4 below. For dsh, the pressure point is the seeded `thresholdRatio` in section 4.7, not a `/compact` AgentMux sends.

### 4.7 A harness that announces nothing, and dsh's own threshold

When the session has opened and a turn ends (clean or in error) with no `available_commands_update` yet, the context fact is "this harness can't be compacted by AgentMux; start fresh". That is the same sentence as the `Agents compact` refusal. A later announcement that names `compact` clears the fact. One that leaves `compact` out sets it again. No `/compact` is sent unless the harness has announced that command. Before the first turn, an open session that has announced nothing leaves the fact unset.

dsh's `compaction-basic` plugin (`@deepseek-ai/dsh-compaction-basic`) has no token field and no env var. Its trigger is `floor(min(W × thresholdRatio, W − O − headroomTokens))` with `W` the official window 1,048,576. A home `cordis.patch.yml` replaces one plugin's whole config, so the seeded entry states the ratio and dsh keeps its other defaults, including `auto`. The ratio is chosen so `floor(W × thresholdRatio)` equals `agent:compactat` (600,000 when unset), clamped to the window. `compact_at` of 0 writes no ratio and removes one AgentMux wrote, which leaves dsh's own 0.8. A ratio at or under the default `retainRatio` of 0.16 also writes a smaller `retainRatio`, because the plugin rejects a threshold that is not above the retain ratio, and only when the entry sets neither `retainRatio` nor `retainTokens`. A ratio a person wrote, a `retainTokens` value, or a `retainRatio` that would sit at or above the seeded threshold, is left alone. The sidecar is `.agentmux-seeded.json` in that same directory. The directory is the `DSH_HOME` of the agent's spawn env, never the user's `~/.dsh`. `headroomTokens` and the model's `maxTokens` are not changed: a compact point above the pressure cap is simply not reached.

## 5. Decisions (recommended answer first)

1. **Offer compaction by what the harness announces, not by a table.** Recommended. The alternative, a table per provider, goes stale at each pin and cannot cover custom manifests.
2. **Thresholds relative to the window for ACP only.** Recommended; Claude's behavior is unchanged (back-compat during the beta).
3. **No change to `Agents fresh` beyond the per-harness check.**
4. **No backstop for ACP in the first build.**
5. **Two PRs:** (P1 and P2) the reading, the hint, the listings and `Agents compact` with before and after, together, since the note names `Agents compact`; (P3) the `Agents fresh` check across the harnesses and the wording. None changes Claude, Codex or containers.

## 6. Files touched

`crates/srv-core/src/backend/context_reading.rs` (`observe_acp`, the window-relative thresholds, the wording by capability); `blockcontroller/acp_spawn.rs` (`watch_context` feeds the reading; the clean turn end holds the hint; the announced commands are kept); `blockcontroller/acp.rs` (the commands state); `crates/srv/src/server/app_api/agent_context.rs` (`compact_request`, the refusal text, before and after); the tool text for `Agents compact` in `crates/mcp/src/tool_schemas.rs`; tests next to each.

## 7. Testing

- Unit: `observe_acp`; the thresholds for a 128K, 256K and 1M window; the wording with and without a compaction command; the hint not given within the re-arm rules.
- A fake ACP agent driven by recorded transcripts (one per harness, from the probe in section 3): `usage_update` feeds the reading; a clean turn end holds the note; `Agents compact` sends `/compact` after the turn ends and not during it (with the queue of #8933); the after size reaches the note; a harness without the command is refused with the reason.
- One real check on a dsh agent, a feature test and not a lab: it needs a running dsh agent past the hint size and the operator's yes, and settles whether `/compact` sent as prompt text compacts over ACP.

## 8. Open questions

- dsh does not take `/compact` as prompt text over ACP, and its ACP adapter announces no commands. Its own `compaction-basic` plugin compacts at the `thresholdRatio` section 4.7 seeds from `agent:compactat`. Asking its maintainers for an ACP command is outside this build.
- Copilot, Grok and Pi: confirm the announced list on a signed-in session at the build's first real run.
