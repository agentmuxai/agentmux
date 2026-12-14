# A host agent's credential works from that agent's processes

**Status:** draft — ships with the change that adds this file.
**Date:** 2026-12-10

## What the build does

A request on a host agent's grant is refused when its sender is placed outside the processes AgentMux gave the grant to and their descendants. The refusal says to restart the agent and names the setting that turns it off, `agent:hostcredentialcheck` (on by default).

- A grant's holders are the agent's block and every other block srv hands the grant to: its shells and the panes its agent opened (`backend/host_grant.rs`).
- The process registry records each process srv starts into a block, with its start identity (`backend/process_tracker/registry.rs`).
- For each request on a grant, srv finds the sender's process from the connection (`server/grant_origin.rs`). A sender is inside when its chain of ancestors contains a live recorded process of a holder block, or the block's job object, cgroup or tracked tree holds it. A process's environment is never evidence.
- Each refusal is counted and logged in one line: the grant's block, the process id, its parent chain and the reason. `agentmux-mcp doctor` shows the counts since AgentMux started.
- What was found about a connection is kept for a minute. A lookup that takes more than 100 ms is logged.

## Tests

- A sender is inside only through a holder block; one of another block's processes is outside.
- A refused sender is refused every time and counted.
- The refusal says what to do and names the setting.
- A process counts only for the block it was started into, and a record of an exited process does not count for a later one with the same id.
- A grant's holders are its block and what it was handed to, until the grant is revoked.
- `agentmux-mcp doctor` reads the counts, and reads an absent counter as zero.
