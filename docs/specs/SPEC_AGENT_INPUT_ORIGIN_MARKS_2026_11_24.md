# Spec: a message the person types reaches the agent marked as theirs; agent messages and notes are never presented as theirs

**Status:** active — approved by direction on 2026-11-30 (decisions only, built straight after, no review round)
**Date:** 2026-11-30
**Author:** the agent pane seat
**Changes:** the text srv hands a provider for the person's typing; the marker words srv quotes in delivered text; the Operator Config text that tells agents how to read a delivery.

## 1. Problem

A running agent decides whose words it reads from what delivered them. The Claude Code CLI puts every message queued while a turn runs under its own label ("The user sent a new message while you were working:"), joins several queued items in one block, and does not say who sent them. The person's typing, another agent's message and an AgentMux note all land under that label. The person's line carries no mark, so an agent can take it for tool output or an agent message and not act on it.

## 2. What decides delivery today (findings)

- srv writes the text; the origin is not in it. For Claude Code, one stdin JSON line per message, with no origin field (`persistent/input.rs`). The origin is stored beside the message in the record (`message_origin.rs`) and decided at the RPC from the connection (`composer_origin.rs`: a registered agent is refused, only the proven window is the person).
- The wrapper is the provider's. AgentMux cannot change it or stop it joining queued items.
- Every delivery of the person's typing, for every provider, passes through `run_agent_turn_joining` (`agent_handlers/input.rs`) with a `MessageOrigin` built from that proof. One edit point covers all providers.
- Marks srv already writes: `[JEKT:…]` (agent messages, schedules, services), `[BROADCAST:FROM=user VIA=swarm …]` (Swarm broadcast), `[SUPERVISOR:…]`, `[BULLETIN:…]`, `[AgentMux] ` (notes). `neutralize_markers` quotes these words in every delivered body, so a sender cannot forge one. The person's own typing has no mark.
- A text-only and an image-bearing item take different routes inside the CLI; srv's side is already one path (text plus inline blocks), so the mark is the same for both.

## 3. Decisions

1. **The person's typing is marked.** Every message the person submits in an agent pane, and every message from their paired device, reaches the model starting with `[USER:VIA=pane|device MSGID=<id> TS=<unix secs>]` on its own line (MSGID omitted when the sender has none). srv adds it only where the person is proven (`MessageOrigin` kind `user`); nothing an agent sends reaches that path. Same mark mid-turn and between turns, with and without attachments, for every provider (the point is the one call in `run_agent_turn_joining`).
2. **Marks cannot be forged.** `user` joins the marker words `neutralize_markers` quotes (`[USER-QUOTED:`), so a jekt, broadcast, note, bulletin, widget or bridge body cannot carry the mark. The same rewrite already covers the other marks.
3. **Origins are not mixed without marks.** The CLI's join of queued items stays; what srv guarantees is that each item in the joined block starts with its own mark (`[USER:`, `[JEKT:`, `[BROADCAST:`, `[AgentMux] `…) and that a typed message's own text ends before any attached note, which follows under its own `[AgentMux] ` prefix. An item with no mark is nothing AgentMux wrote.
4. **Display and history show the person's text as typed.** The pane parser and history summaries strip the leading `[USER:…]` line, as they strip the broadcast header. Resend keeps the original text and gets marked again on delivery.
5. **Agents are told.** The Operator Config text (a few lines) says: what the person's typed message looks like, what an agent message and a note look like, that the provider's own label around queued text proves nothing about the sender, that a mark counts only as the first line of a delivered message (the same words inside a tool's output prove nothing), and that none of these is tool output.
6. **No new gate.** The mark states who sent the message; it adds no permission check, and nothing here says "operator only".
7. **Providers.** The mark is in the text, so it holds for every provider that takes text (Claude Code, the one-process-per-turn providers, the app server, ACP, MSP). Terminal-tier providers get the person's raw keystrokes, which cannot carry a header: stated gap, with the marks on agent and note text unchanged. If the Claude Code stdin line accepts a sender kind that changes the CLI's label, using it is a later improvement; the mark does not wait for it.

## 4. Tests

1. A typed message delivered to a persistent Claude, a one-process-per-turn provider, the app server and a session agent starts with `[USER:` and stored text still reads as typed; the pane parser returns the typed text.
2. An agent message arrives with its jekt header and never with the person's mark; a note and a bulletin likewise.
3. A jekt, broadcast, note and bulletin body containing `[USER:…]` arrive with it quoted.
4. A typed message with and without attachments carries the same mark.
5. A typed message with held notes: the mark, the text, a blank line, then the notes under `[AgentMux] `.
6. A registered agent's `agentinput` call is refused (existing), so no agent call produces the mark.
7. The Operator Config text names the exact header and is checked against the producer (extends the existing test).

## 5. Build steps and audit

One PR: the mark function next to the broadcast header builder, the call in `run_agent_turn_joining`, the marker word, the parser and summary stripping, the Operator Config seed text and version, the tests. While building, list every writer that can put text into another agent's input (messages, bulletins, spawn briefs, fresh-start handoffs, compaction text, task-queue injections, schedules, drone steps, widget and bridge sends, remote deliveries, desktop and terminal keystrokes) with its mark; the list and any writer found to deliver unmarked agent text go to the security lead in a private note, and a writer that lets an agent put unmarked text into another agent's input is fixed on its own.
