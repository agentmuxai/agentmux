# The Drone's App query block

**Status:** living

Reads AgentMux's own state, read-only (the Drone real-world jobs spec §4.2). Deterministic and free: no agent turn, no network.

Code: [`app_query.rs`](../../crates/srv/src/drone/executor/blocks/app_query.rs).

## Settings (`node.data`)

```text
  * `query`   required, one of:
      - `muxbus`  whether cloud messages are reaching this machine.
      - `agents`  every agent this machine has: how many it wants running, which of them are not, and who sits
                  idle on a claimed task.
      - `peer_agents`  the same for the person's other computers on the LAN, and each one's steward.
      - `agents_selected`  the agents a `selector` picks: this machine's agents read against include and exclude
                  clauses by the same engine `Agents list` and the dream groups use. Needs `selector`, written in the graph.
      - `agent`   one agent's availability. Needs `agent`, its name, written in the graph.
      - `tasks`   Kanban tasks, filtered by `holder`, `state` and `pr` (each optional).
      - `lan_peers`  the other machines this one sees on the LAN, and whether each answered lately.
      - `jobs`    recent job runs: one job's with `job`, else the newest run of every job.
      - `memory`  one Global Memory entry, by id or name (`entry`), read-only. Needs `entry`, written in
                  the graph. An entry of the system tier is not offered. Nothing here writes Memory.
      - `presence`  which agents on this machine are working on a repository, a path or a branch
                  (`repo`, `path`, `branch`; at least one), from their own work facts. Names, state and how
                  each matched; no goals, no file names, and claims and posts are not read.
  * `agent`, `job`, `entry`   the agent's, the job's or the Memory entry's name (a job's or an entry's id
              works too). Never a `{{reference}}`: a value from outside must not pick whose state the
              graph reads (§6.2).
  * `holder`, `state`, `pr`, `board`   task filters. They only find tasks, so each may be built from a
              `{{reference}}` (a PR url from the trigger). `pr` matches a task's PR link exactly.
  * `repo`, `path`, `branch`   the `presence` filters. They only find who is working there, so each may be
              built from a `{{reference}}`.
  * `max_chars`   `memory`, how much of the entry to return (default 4000, at most 20000).
  * `idle_minutes`  `agents`: how long an agent is idle before `idle_holding` lists it (default 120).
  * `limit`   tasks and jobs, how many to return (tasks: default 50, at most 200; jobs: default 20, at most 100).
```

## Answers, by query

```text
  * `muxbus`: `{ "state", "connected", "signed_in", "since_ms", "last_ok_ms"?, "last_error"? }`.
  * `agents`: `{ "count": N, "wanted_running": W, "up": U, "all_up": bool, "problem_count": P, "problems": [{ "agent",
              "state", "detail"?, "ended"?, "ended_at_ms"? }], "problem_names": "<name (state), ...>", "version",
              "idle_holding": [{ "agent", "idle_minutes", "tasks" }], "idle_error"? }`. An agent is `up` when it is
              wanted running and idle, working or waiting on the person; a wanted-running agent that is stopped,
              starting, limited, signed out or in error is a problem (at most 20 listed). `all_up` is true with no
              problem. `ended` says how a stopped or failed one's last session ended (`exited`, `crashed`,
              `closed`, `restarted`, `stopped`). `idle_holding` lists who holds a claimed task, has been idle past
              `idle_minutes` (four times that while a command of its own still runs) and has no `waiting` or
              `blocked` status line from the last day; it is null, with
              `idle_error`, when that could not be read. `version` is this AgentMux's.
  * `peer_agents`: `{ "count": N, "computers": [{ "host", "channel", "version", "read", "why"? }], "unread": [{ "host",
              "channel", "why" }], "problem_count": P, "problems": [{ "host", "channel", "agent", "state", "seat",
              "detail"? }], "stewards": [{ "host", "channel", "agent", "state", "up" }], "truncated": bool }`. A problem
              is an agent in error, signed out, or stopped though wanted running. The steward is the agent that
              holds the duty, else one whose seat names it. Only installs trusted as the person's own are listed
              and asked; `why` is `no_answer`, `outdated`, `refused`, `clock`, `unproven`, `not_asked`,
              `bad_answer` or `partial` (not every agent was read; what was read is still listed).
  * `agents_selected`: `{ "count": N, "truncated": bool, "agents": [{ "id", "name", "host", "seat", "provider", "model",
              "runtime", "privacy_level", "matched_by" }], "excluded": [{ "id", "name", "excluded_by" }] }`. `agents` is a
              list a For each can walk. It is resolved when the node runs, so an agent made since the drone was saved
              is in the next run's list.
  * `agent`:  `{ "found": bool, "ambiguous"?: true, "state"?, "would"?, "reason"?, ... }`, the
              availability the Agents tool shows. `found` is false for a name no agent here has.
  * `tasks`:  `{ "count": N, "tasks": [{ "num", "title", "state", "holder", "pr", "branch" }] }`.
  * `lan_peers`: `{ "count": N, "answered": M, "peers": [{ "host", "channel", "version", "os", "agents",
              "last_seen_ms", "last_answered_ms"?, "answered" }] }`. `answered` is true when the peer
              answered this machine's own poll (asked every 30 s) in the last two minutes: it is up and
              reachable from here. It is not a signature check.
  * `runs` (legacy alias `jobs`): (scheduled, Drone and cloud runs alike, as the run ledger holds them) `{ "found": bool, "count": N, "runs": [{ "id", "job_id", "job", "drone_id", "drone", "state", "result", "outcome", "source", "trigger",
              "summary", "started_ms", "ended_ms"?, "cost_usd"? }], "last_ok"? }`; `found` is false for a `trigger`/`job`
              that matches none. `job_id`/`job` are kept for existing graphs; `drone_id`/`drone` name the owning drone.
              With a filter, `last_ok` is that trigger's newest run that finished with outcome `ok` or
              `findings` (a run row, or null when there is none), found whatever `limit` cuts `runs` to.
  * `memory`: `{ "found": bool, "id"?, "name"?, "content"?, "chars"?, "truncated"? }`; `found` is false for
              an entry nobody has (or the system tier), with `ambiguous` when two entries share the name.
  * `presence`: `{ "count": N, "agents": [{ "agent", "status", "repo"?, "branch"?, "matched": ["claim", "dirty", ...] }] }`.
```

Every answer of this block is outside text to the run (the taint bits): what an entry or an agent's branch says is not the graph's own.
