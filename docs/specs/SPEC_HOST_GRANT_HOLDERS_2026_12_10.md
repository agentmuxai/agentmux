# srv records which processes it gave a host grant to

**Status:** implemented — PR #9796.
**Date:** 2026-12-10

## What the build does

srv records which processes it gave a host agent's grant to, and logs a grant used elsewhere.

- A grant's holders are the agent's block and every other block srv hands the grant to: its shells and the panes its agent opened (`backend/host_grant.rs`).
- The process registry records each process srv starts into a block, with its start identity (`backend/process_tracker/registry.rs`).
- For each request on a grant, srv finds the sender's process from the connection (`server/grant_origin.rs`). The sender matches when its chain of ancestors contains a live recorded process of a holder block, or the block's job object, cgroup or tracked tree holds it. A process's environment is never evidence.
- A sender that does not match is counted (`m4.host_grant_sender_unmatched`) and logged in one line: the agent, the process id, its parent chain and the reason. `agentmux-mcp doctor` shows the count since AgentMux started.
- A connection whose sender matched is not looked up again for a minute. A lookup that takes more than 100 ms is logged.

## Tests

- A sender matches only when a holder block holds it; an unreadable process table and untracked processes are named reasons.
- An unmatched sender is counted.
- A process counts only for the block it was started into, and a record of an exited process does not count for a later one with the same id.
- A grant's holders are its block and what it was handed to, until the grant is revoked.
- `agentmux-mcp doctor` reads the count, and reads an absent counter as zero.
