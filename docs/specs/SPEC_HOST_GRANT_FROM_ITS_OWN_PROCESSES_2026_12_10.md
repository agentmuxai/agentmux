# A host agent's credential is accepted from the processes AgentMux gave it to

**Status:** active — agent tokens are tied to their process trees (PR #9794); the report-only check of this spec ships with it; enforcement is not started. Verified 2026-12-10.
**Date:** 2026-12-10
**Written against:** main `593c8eca59`

## 1. What the build guarantees

A request on a host agent's credential (the grant in `AGENTMUX_AUTH_KEY`, `backend/host_grant.rs`) is served only when its sender's process can be identified as one of the processes AgentMux gave that grant to, or a descendant of one. Otherwise it is refused, and the refusal logs one line (the agent, the process id when known, the reason).

Container grants, the instance key, agent tokens (already tied to the agent's process tree) and requests with no token are unchanged.

## 2. Who holds a host grant today

| Holder | Where it is given | Tracked as |
|---|---|---|
| A native agent's CLI and everything it starts (its MCP servers, shell commands, git hooks, `muxsh` and the other helpers) | `spawn_env/build.rs`, `blockcontroller/acp.rs` | The agent's tree |
| An agent's own terminal (a sub-block shell) | `shell/spawn_command.rs::pane_key` | A terminal tree of its own |
| A pane an agent opened | `pane_key`, from `pane:openedbyagent` | A terminal tree of its own |
| The askpass helper of an agent's SSH command | `server/http_shell.rs` | The `ssh` process joins the agent's tree when it has one |

Not holders: container agents (a container grant); processes inside WSL (the key is not forwarded); the far side of an SSH pane (only the askpass secret goes there); a person's own terminal (the instance key); an agent with no token (keeps the instance key).

## 3. Design

- **Record the holder blocks.** A grant's holders are the agent's block and every other block srv hands the grant to (its shells, the panes it opened). The process registry records each process srv starts into a block, with its start identity.
- **Check per request.** The sender's process is found from the connection, as for agent tokens (`token_origin.rs`). It passes when its chain of ancestors contains a live recorded process of a holder block, or it belongs to a holder block's job object, cgroup or tracked tree. A process's environment is never evidence. A sender that passed is not looked up again on the same connection for a minute.
- **Not found means refused**, as for agent tokens.
- Records end with the process, and with the grant (`revoke_block`).

## 4. What this cuts off, and the path for each

| Caller | Effect | Path |
|---|---|---|
| CLI, MCP servers, tool calls, hooks, AgentMux's helpers | None | |
| Agent's terminal, panes it opened (also when the person types in one) | None: they are recorded holders | |
| SSH askpass | None: its `ssh` is recorded as a holder | |
| A background process whose parent exited, on macOS or Linux without a delegated cgroup | Refused | Keep the parent running, or start it with the `Shell` tool, which records it |
| The same, left behind by a provider that runs one process per turn | Refused after the turn | `Shell` |
| A process that left its job or cgroup (started by the system's scheduler or a service) | Refused | Make the call from the agent's own shell |
| On Linux, a process running as another user or one the system hides from inspection (sandboxed browser, setuid helper) | Refused over HTTP | Make the call from the parent; to send a message, `agentmux jekt`, where the system names the process |
| macOS when the process lookup itself fails; a headless srv run as a different user from its agents | Refused | The log line names the reason |

Windows job objects and Linux cgroups keep a process in its tree after its parent exits, so the first two rows do not arise there.

## 5. Rollout in two releases

Every tool call of every native agent uses this credential, so a false refusal would stop them all.

1. **Report only.** The check runs; a request that would be refused is served, counted (`m4.host_grant_origin_would_refuse`) and logged in one line: the agent, the process id, its parent chain and the reason. `agentmux-mcp doctor` shows the count since AgentMux started. Lookups that take more than 100 ms are logged.
2. **Enforce** only after one release in which no legitimate caller was counted, on Windows, macOS and Linux. A refusal says in plain words what to do: restart the agent.

## 6. Grants per launch

A new grant at each launch is not part of this. A persistent agent's process lives as long as its grant would, and rotating would break holders that outlive a launch (the agent's shells, opened panes, background processes). Grants stay per block and end with it.

## 7. Tests

- A grant from its recorded holder and from a descendant is served; from an unrelated process, from another agent's tree, and from a sender that cannot be found, it is refused (on both listeners).
- Each row of section 2 has a test that its holder passes.
- A recorded holder that has exited does not vouch for a later process with the same id.
- In the report-only release nothing is refused and the counter moves.
- On Linux, a real run with a background process that outlives its parent, with and without a delegated cgroup.
