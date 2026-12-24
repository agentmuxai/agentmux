# A message that is waiting: one saved copy, one owner

**Status:** proposed: agreed, and built on the branch this file ships with; nothing has shipped. The unsent row is a visible change: it gets a look check on macOS and Linux.

## Rule

**The saved copy (srv's row) is the message until the agent has it or the person does.** srv makes it and srv deletes it. A pane only asks for a deletion, and only for something the person did.

Deleted on exactly these:

1. The agent accepts the message.
2. The person takes it: ArrowUp, Remove, or its text put back into the composer (Dismiss included).
3. The person sends it again (Retry, Move here): the old row goes when srv accepts the new send.
4. The person deletes the agent or its conversation: its rows go with it.

Everything else keeps it: a refusal, a sign-in failure, a turn that cannot start, a stopped compaction, a stop, leaving the agent, a reload, an update, a restart, a closed pane, a replaced controller.

## Three consequences

1. **Every waiting message of the person's has a row.** Today only a message the pane held has one. `agentinput` makes one for any person's message before it is dispatched, so a message srv queues is covered too.
2. **A message srv gave up on is kept and marked unsent.** It is never sent by itself. It shows as the row the pane already uses for old messages, with Send and Remove. So a failure after a reload still has its text, and the in-memory copy used by Retry and Move here is only a view of the row.
3. **For an agent srv queues for, "accepts" means the message is written into the conversation.** The copy goes there and nowhere earlier. A delivery that ends before it (a process that cannot start, a container that is not ready, a stop, a closed pane) leaves the copy, unsent. While a delivery is under way the id is not sent a second time. `Claim::delivered` deletes only for a controller that does not do this itself. A message consumed without reaching the agent (`/new`, `/reset`) is deleted where it is consumed. The copy goes after the record of the message is made, and the pane is told again then, so a page reloaded during a long start stops showing it as waiting.

   Muse Code keeps a message while its session opens, so it holds the copy until the host answers the turn: an accepted turn deletes it, a refused one or a session that never opens leaves it unsent. A CLI that echoes the prompt itself gets its copy deleted when the prompt is handed to it.

## Leaving an agent

- All of the agent's person messages leave the pane's queues, including what a replaced controller left for the block. With consequence 1 none has to stay.
- `agentinput` carries the agent the message is for, and srv refuses it when the block shows another one. This covers a second page open on the same pane, which the leaving page cannot stop.

## Transitions, each with a test

| From | Event | Row | Test |
|---|---|---|---|
| none | pane holds it | made | pane test |
| none | srv receives a person's message | made | srv |
| waiting | agent accepts it | deleted | srv-core |
| waiting | ArrowUp, Remove, text back in composer | deleted | pane |
| waiting | refused, sign-in failed | kept, unsent | pane: then reload, then Back |
| queued | turn cannot start, compaction stopped | kept, unsent | srv-core |
| queued | Muse Code's session cannot open, or its process ends before answering | kept, unsent | srv-core |
| waiting | a page reloaded during a start, then delivery | deleted, pane told | srv-core |
| queued | stop, controller replaced | kept | srv-core |
| queued | leave the agent, another agent launched | kept, off every queue | srv-core |
| queued | released between queueing and `delivered()` | kept | srv |
| kept | another pane opens the agent | moved to it | srv |
| kept | a send for an agent the pane no longer shows | kept, refused | srv |
| any | the agent or its conversation is deleted | deleted | srv-core |

## Known and not covered

- If clearing the pane fails after srv has released its queued messages, their rows show as waiting until a reload. Nothing is lost.
- The other long-running controllers (Codex's app server, ACP) record a message when they take it, so its text is in the conversation; if their session then never starts, it is not sent and no unsent row shows. Nobody is told it has not gone: the Codex app server sends it at that controller's next start, so typing it again sends it twice.
