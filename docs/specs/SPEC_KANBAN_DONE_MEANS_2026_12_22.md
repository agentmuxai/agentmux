# Spec: a Kanban task says what "done" means

**Status:** living — describes the first version (section 8), built with this change and not yet released
**Date:** 2026-12-22
**Author:** Sable
**Read against:** `main` at `72ed18780`, by reading code

## 1. Problem and outcome

What "finished" means for a task sits, if anywhere, inside its free-text payload. Nothing asks for it at hand-in, so a task with an open pull request reads as finished.

A task may carry a short list of points. The agent that takes it sees them, hand-in says how each one is met, and work that misses one does not become done. A task without points works exactly as today.

## 2. What exists, and is reused

- **Hand-in** is one function for `complete` and `submit`. It goes to `review` when the card asks for review, else to `done`, and already refuses a UI task that has no media.
- **Send-back** returns a task to its holder with the same attempt and a fresh lease, and clears the task's gate marks.
- **Factory gate marks** record `passed` or `failed` for one gate and one task, with who, when, a note, evidence and history.
- **Computed gates** (`checks`, `review`, `merge-queue`) read the card's pull requests.

A point is a gate that belongs to one task. It is stored as a gate mark with the gate id `done-<point>`. There is no second store of verdicts and no second rule engine.

## 3. The points

Set with `done_when` on `enqueue` and `edit`, at most 5, each at most 200 characters:

```
done_when: ["A run that matches nothing files no card", {"check": "merged"}, "Tried in a test build"]
```

| Kind | Written as | Who says it is met |
|---|---|---|
| Evidence | a string | the holder, with a line or a link; anyone may mark it `failed` |
| Checked | `{"check": "merged"}` or `{"check": "checks"}` | AgentMux, from the card's pull requests |

Both checked kinds need at least one linked pull request. `checks` fails only on a failure on the pull request's current commit: cancelled, skipped, pending and older-commit results are still waiting. Each point has an id that survives reordering. Editing a point's text clears its mark. Who added or changed points is in the task's history.

`claim` and `get` show the points as numbered lines.

## 4. The card

```
+--------------------------------------------------------------+
| #12  Sweep files an empty card              In progress      |
| Done means                                            2 of 3 |
|  [x] A run that matches nothing files no card                |
|      holder says: the empty-run test                         |
|  [ ] Pull request merged               waiting: merge (#41)  |
|  [x] Tried in a test build                                   |
|      holder says: test build, no card                        |
| Sent back (1 of 3): point 3, a card is still filed           |
+--------------------------------------------------------------+
```

A holder's claim is drawn differently from what AgentMux checked itself (`merged, #41`), so it doesn't read as proof. The collapsed card shows `done 2/3`, and `waiting: merge` or `waiting: checks` when that is all it waits on: never the same mark as waiting for the person.

## 5. Hand-in

```
Tasks complete id=12 attempt=1 result="..." done=[{point:1, evidence:"the empty-run test"},
                                                  {point:3, evidence:"test build: no card"}]
```

| Situation | What happens |
|---|---|
| Every point met | As today: `done`, or `review` when the card asks for it. No extra turn. |
| An evidence point has no evidence, or is marked `failed` | Refused, nothing changes. The answer names the points. The agent finishes, asks or releases. |
| A checked point and no linked pull request | Refused: it would wait forever. |
| Evidence complete, a checked point not yet true | Goes to `review` with a waiting mark, not counted as needing the person. When the check turns true: `done`, or, when the card asks for review, it stays in `review`, now waiting on the person. |
| Waiting, and checks fail | Sent back to the holder, naming the point. |
| Waiting, and the pull request closes unmerged | Keeps waiting and the holder is told once. Work is often landed inside another pull request, so the holder links that one, or releases the task. |

A pull request's merge already can close a task. With points, it closes the task only when every evidence point is met.

## 6. Going back, rounds and attempts

- A reviewer marks a point `failed` with `Factory gate_mark` (gate `done-3`, the card's third point), or uses `send_back` and names it ("point 3"). Either way the task returns to its holder with the reason. A point is marked `failed` only while the task is claimed or in `review`: a mark on a task nobody has could not be answered.
- Where two AgentMux on one computer share the board, a send-back for checks is made by the one that has the holder, or by either when the holder runs in neither. A round is counted once.
- Accepting or reopening a task ends its wait, so a check that turns true later does not close a reopened task.
- A reopened task, with points or without, stays open until someone accepts it: no merge or check closes it, and a
  hand-in puts it in Review. Every task accepted in the last week can be reopened, whoever accepted it.
- A point sent back and not handed in since counts no second round when it is marked again.
- A task moved to another board keeps its points and their rounds.
- A send-back clears the marks, so the next hand-in states every evidence point again.
- At hand-in the holder was already offered its next task, so after an automatic send-back it holds two. AgentMux wakes it with the failed point. If it is gone, the task waits for that agent, as a send-back does today.
- A send-back is a **round**, not an attempt: the holder keeps its claim, and `attempts` and `max_attempts` do not move.
- After the third round on the same points, the task is put on hold instead, with the reason, and the holder's leader is told. An agent with no leader leaves it on hold on the board.
- `accept` by an agent on a task with an unmet point needs a `reason`, kept in the history. The person's Accept button shows the unmet points in the card and asks there.
- Factory `advance` into the final stage treats an unmet point like a waiting gate.

## 7. Older callers

| Caller | Behaviour |
|---|---|
| An older `Tasks` tool, a connected assistant or another machine that sends no `done` field | Hand-in is accepted into `review`, marked `points unanswered`, and whoever filed the task is told, so it doesn't sit there. A current tool always sends the field, empty if it has nothing. |
| Filing points on a machine that does not know them | The answer does not echo them; the tool says so and asks to put them in the payload. |
| An older AgentMux sharing this store | Never reads the points and completes as today. A card waiting on a check sits in `review` there, where Accept and Send back work. Accepted, stated here. |

## 8. Smallest first version

1. The card's points in a table of their own (`db_work_done`), created on open with no schema version step; `enqueue`, `edit`, `claim`, `get` in the tool and srv. A version step would make an older AgentMux refuse the shared store, not ignore the points.
2. `done` on `complete` and `submit`, written as gate marks; the refusal.
3. The two checked kinds, the wait in `review`, and the merge rule.
4. The card's list, the collapsed count, and one box in New task (one point per line).
5. Rounds, the hold and the note to the leader.

**Left out:** an AI judge; points that need the person's own words (gates already do this, so it can be added later); points filled in from a board or a task kind; editing points across machines; clearing evidence on a new pull request head.

## 9. Tests

- A task without points: `enqueue`, `claim`, `complete` behave as before.
- Each row of the two tables in §5 and §7.
- A merge closes a task only with every evidence point met.
- A send-back clears marks and leaves `attempts` alone; the third round holds the task and tells the leader once.
- `advance` and agent `accept` with an unmet point.
- The card: the list, the count, a long point at narrow width. Look check on macOS and Linux.

## 10. Decisions, as built

| # | Question | Decision |
|---|---|---|
| D1 | A check that is only not true yet: wait in `review`, or refuse the hand-in? | Wait. Refusing makes the agent poll. |
| D2 | Rounds before the leader is told | 3 |
| D3 | May the holder edit the points of its own task? | Yes, and the card says the holder changed them. |
| D4 | May the person accept with a point unmet? | Yes, after the in-card confirm. |
| D5 | Should a waiting task count as needing the person? | No. It sits in `review` with the waiting mark; Accept and Send back stay, beside what it waits on. |
