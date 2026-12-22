# Spec: ACP agents run in containers (Hermes first, then the other ACP harnesses)

**Status:** active — approved by AgentY 2026-12-09, with three edits made the same day (the install helper's network, the stop exec, Hermes v1 without #49678). D1 to D7 decided as recommended.
**Author:** Jory, 2026-12-09. Read at `origin/main` `a23812e4` (0.60.67).
**The ask:** every ACP harness (`hermes acp`, `pi-acp`, `opencode acp`, `grok agent stdio`, `dsh --profile acp`, `copilot --acp`) runs only on the host today; only Claude Code has a container image (`has_container_image`, `agent_spawn/container.rs:127`). Run them in the agent's container, Hermes first.
**Builds on:** `SPEC_CONTAINER_AGENTS_AT_PARITY_2026_10_27.md`, `SPEC_CONTAINER_AGENT_PERSISTENT_CONTROLLER_2026_11_19.md` (drafted, not built), `SPEC_ISOLATED_INSTALL_FOR_NON_NPM_CLIS_2026_11_05.md`, `SPEC_ACP_CLIENT_CONFORMANCE_2026_10_07.md`, `SPEC_HERMES_AGENT_HARNESS_2026_12_09.md`, `SPEC_MODEL_ROUTES_ON_EVERY_HARNESS_2026_12_09.md` (Mirin, #49677).
Marks: **[code]** read in this repository, **[to test]** not checked: a named build PR settles it.

## 1. The answer in one page

An ACP agent is a long-lived process we talk to over stdio. A container agent today runs one `docker exec` per turn and passes the prompt in a file, because the exec's stdin is never closed (`ContainerManager::exec`, `spawn_container_turn`) [code]. So the work is three things, in order:

1. **A transport seam.** The ACP client (`AcpController`) already reads and writes through pipes (`spawn_stdin_writer`, `spawn_stdout_reader`, `spawn_stderr_drain`) and has exactly one host-specific step, `launch_child` (`acp_spawn.rs:61`) [code]. Make that step return a channel (stdin, stdout, stderr, exit, kill) and add a second channel: one **long-lived exec** in the agent's container, stdin open, output demultiplexed into stdout and stderr. Lifecycle, restart with `session/load`, stop and crash reporting stay the controller's code, so every ACP harness gets container support from one layer.
2. **The CLI in the container**, from one **shared per-machine volume** per (provider, pin, CPU architecture), read-only in every agent container, installed once by a helper from the same pins and hashes the host uses. Hermes needs a Linux `uv`, a private Python and the hash-locked wheels; Grok and Muse are the pinned downloads that already have a container route (`cli_release.rs`).
3. **Credentials that never enter the container.** The model comes through the model gateway with a per-agent token tied to the container (as Claude Code's does today, `key_route.rs`). The gateway serves the Anthropic Messages protocol only, so Hermes (OpenAI-style) uses, in v1, an OpenAI-compatible endpoint the person names (a model server on the LAN is the first real test); the gateway's OpenAI Chat Completions endpoint (Mirin's #49678, which follows the routes spec #49677) is a later addition, and v1 does not wait for it. Account sign-ins of a harness (Nous Portal, a provider key in `HERMES_HOME`) are not carried into a container in v1.

What makes it smaller than it sounds: **AgentMux advertises no `fs` and no `terminal` capability to any ACP agent** (`initialize` sends `readTextFile: false`, `writeTextFile: false`, `terminal: false`; any such request gets `-32601`, `acp.rs:63-72` and `:154-182`) [code]. The agent uses its own file and shell tools, so in a container they run in the container by construction. The brief's third requirement (serve fs and terminal requests inside the container, never on the host) becomes a guarantee with a test, not a new server.

## 2. Requirement and guarantees

**Requirement.** An agent whose runtime is a container and whose provider is an ACP harness with a container route starts, takes turns, resumes, stops and reports a crash exactly as a host ACP agent does, with its process, files, tools and sign-in state inside the container.

**Guarantees** (each has a test in section 9):
- **G1 No host execution.** The ACP process and everything it starts run inside the container, as the `agent` user, never as root. srv starts it with a fixed argument vector from the provider table; nothing from block meta or the agent is spliced into a shell string.
- **G2 No host reads or writes.** srv serves no `fs/*` or `terminal/*` request for a container ACP agent: each gets `-32601`, as on the host. If a later version advertises these capabilities, they are served by an in-container helper, never on the host (section 5).
- **G3 No secret in the container.** The container gets the gateway's address and a token for that one agent, tied to the container's own address on the agents network and ended when the container stops (`key_route.rs`). No API key, no account token and no sign-in file of the person is copied or mounted in.
- **G4 The instance key never enters.** The exec's environment is built by `container_exec_env` (`AGENTMUX_AUTH_KEY` replaced by a per-block `amxc_` token, `AGENTMUX_IN_CONTAINER=1`, host paths dropped) [code].
- **G5 Same routes refused.** The agent's MCP tool and shims reach srv with the container token, so `route_audience` refuses host-execution, host-file, desktop and upgrade routes as for any container agent [code].
- **G6 A crash is visible.** If the container stops, is removed, runs out of memory or the process exits, the pane shows why (exit code, out-of-memory, container stopped) and the next message starts a fresh process that resumes the session when the harness can.
- **G7 Install is hash-checked.** Every file that reaches the container's CLI volume was checked against a hash built into AgentMux (the `uv` archive on the host before it is uploaded, each wheel by `--require-hashes`, a release file against its SHA-256); a mismatch installs nothing. This, not a network limit, is what protects the install.
- **G8 Host ACP agents are unchanged.** The seam adds no behaviour on the host path; its tests are the existing ACP tests.

## 3. Transport (question 1)

### 3.1 The seam

`launch_child` today builds the command (`make_cli_cmd`), applies the working directory, spawns it tracked in the pane's Job Object or cgroup and returns a child with three pipes [code]. Replace its result with a `LaunchedChannel`:

```
struct LaunchedChannel {
    stdin:  Box<dyn AsyncWrite + Send + Unpin>,   // newline-delimited JSON, as now
    stdout: Box<dyn AsyncRead  + Send + Unpin>,
    stderr: Box<dyn AsyncRead  + Send + Unpin>,
    exit:   BoxFuture<ChannelExit>,               // code, signal, or why it was cut off
    kill:   Box<dyn FnOnce() + Send>,             // stop it and its descendants
}
```

The host variant wraps today's child (no change in behaviour). The container variant (section 3.2) is new. `spawn_process_waiter`, `reap_children_of` and the stop sequence move behind `exit` and `kill`. The controller picks the variant from the agent's runtime in `begin_process`.

### 3.2 The container channel

- **One exec per session process.** `ContainerManager` creates an exec with `attach_stdin`, `attach_stdout`, `attach_stderr`, no TTY (so stdout and stderr stay separate), user `agent`, working directory the mapped workspace (section 5.2), `Cmd` the provider's argument vector. bollard returns an output stream (`LogOutput::StdOut` or `StdErr`) and an input writer; the channel feeds the first into two in-memory pipes and exposes the second as `stdin`.
- **Launched as its own process group,** `setsid sh -c 'mkdir -p /tmp/agentmux-acp && echo $$ > /tmp/agentmux-acp/<id>.pid && exec "$@"' sh <cli> <args>`, with `<id>` a fresh random id per start. The shell sees only positional arguments.
- **Stop** (`kill`): write `shutdown` and `exit` to stdin as the controller does, wait up to 3 s, then signal the process group through a second short exec, then `kill -KILL` after 3 s more. The stop exec runs as the `agent` user, never as root. The agent can write `/tmp`, so the pid file is not trusted: before signalling, the stop script reads the pid, checks that `/proc/<pid>` still belongs to this session (it is a process-group and session leader, `pgid == pid`, and the command line is the recorded argument vector), and only then runs `kill -TERM -- -<pid>`. A pid file the agent rewrote can therefore only ever point at its own processes, which the `agent` user may signal anyway. The container's `tini` reaps what is left (`Dockerfile.agent-agentmux`, `tini` plus `sleep infinity`) [code]. The existing `signal_exec_process` (`pkill -f`) is not used: a pattern can hit another agent's process in a shared container.
- **Exit**: when the output stream ends, `inspect_exec` gives the code (`exit_code_of`), `oom_kill_count` says whether the cgroup killed it, and the container's own state says whether it stopped (`classify_failure`, `container_spawn_steps.rs`) [code]. These map to the same `agent_runtime_status` publish the host waiter makes (`acp_spawn.rs:268-296`), with a reason string.
- **Back-pressure and limits.** A line over 8 MiB or an output flood stops reading and ends the session with "the agent's output was too large": the host variant gets the same cap (it has none today, so this is the one change that reaches the host path, behind the seam, with a test).
- **Liveness.** If the container disappears, the output stream ends; the channel then asks Docker and reports "the container stopped" rather than a bare exit code.

### 3.3 Lifecycle in the container

The container itself is per agent and persistent (`ensure_running_observed`, tini and `sleep infinity`) [code]; the ACP process is an exec in it. Container stop, recreate or removal kills the exec and runs the crash path (G6). Restart is the controller's: `ensure_started` starts a new process when the old one is gone, and `session_request` picks `session/load`, `session/resume` or `session/new` by the harness's capabilities (`advance_handshake`) [code].

**State that must survive** is the harness's own session store. Each ACP harness gets a per-agent **state volume** (`agentmux-acp-<container>`, one per agent, mounted read-write at `/home/agent/.agentmux/acp-home/<provider>`), and its home variable points there (`HERMES_HOME`, `PI_CODING_AGENT_DIR`, `XDG_DATA_HOME`, `GROK_HOME`, `DSH_HOME`, `COPILOT_HOME`). If the volume is gone when a saved session id is loaded, `session/load` fails and the controller falls back to `session/new` with a one-line note in the pane ("the earlier conversation could not be restored") (`start_fresh_session`).

**Where the controller is chosen.** Today a container agent goes to the subprocess controller (the frontend sends it there, `SPEC_ACP_CLIENT_CONFORMANCE` section 1) and `has_container_image` admits only Claude Code. The build changes both: an ACP provider with a container route is admitted, and its container agent gets `ControllerType::Acp` with the container channel. The controller type is set in two places, both changed in PR 3: `open_controller_type` in the srv open step and `launchController` in `launch-args.ts`, which the UI launch writes into the pane [code]. A container agent's pane then carries no host command: srv looks nothing up and installs nothing on this computer for it, and the controller takes the command from the provider.

## 4. Provisioning (question 2)

**What a container needs is a Linux copy of the CLI for the container's CPU architecture,** which is not the host's copy (a Windows venv does not run in Linux) and not always the host's architecture (Docker Desktop on Apple Silicon runs `linux/arm64`).

| Option | For | Against |
|---|---|---|
| Bake every harness into the image | Instant first run | Image grows by every harness (Hermes alone is a Python plus 66 packages); a pin bump means a new image; the image is built by CI and pulled |
| Per-agent volume, installed at first start (what Claude Code and the pinned downloads do today, `provision_cli`, `cli_release.rs`) | Already built for npm and downloads | One copy per agent: ten Hermes agents are ten installs of the same files; slow first message |
| **One shared volume per (provider, pin, arch), read-only in every container** | One install per machine; the agent cannot change its own CLI; matches the "CLI copy per machine" direction of #8103 | A helper that installs into the volume; a lock across agents |

**Recommendation: the shared volume.** `agentmux-shared-cli-<provider>-<pin>-<arch>` is created once by a short-lived helper container of the same image (`docker run --rm`, `--cap-drop ALL`, `--security-opt no-new-privileges`, the volume the only mount). The helper is on the agents bridge with the same outbound access as any container agent: Docker cannot limit it to the install's origins, and AgentMux has no egress filter. What protects the install is the checks, not the network: the `uv` binary is verified on the host before it is uploaded, every wheel is installed with `--require-hashes`, and a pinned release file is checked against its built-in SHA-256, so a tampered origin installs nothing, mounted `:ro` in agent containers at the same path the helper wrote it (`/home/agent/.agentmux/cli`: a venv and uv's managed Python hold absolute paths, so a copy mounted elsewhere would not start). The completion marker and the cross-agent lock are the host's (`COMPLETE_MARKER`, `lock_install`), with the key extended by the architecture. A pin bump makes a new volume; old ones are removed by the existing container sweep when no container mounts them.

**How Hermes gets in** (the one new installer):
1. srv downloads the pinned Linux `uv` archive for the container's architecture from the table the host installer already carries (`cli_uv.rs`: linux x86_64 and aarch64 musl, SHA-256 and size each), verifies it on the host and uploads the single binary into the helper (`put_archive`, as `upload_turn_prompt` does for prompts).
2. In the helper, as the unprivileged `agent` user: `uv venv --managed-python`, then `uv pip install --require-hashes --only-binary :all: --no-deps -r hermes-0.19.0.txt`, with the lock file uploaded the same way. The lock is the host's file (`uv pip compile --universal`), so one pin covers both. Python comes from uv's managed builds (GitHub), the wheels from PyPI; every wheel is hash-checked (G7).
3. `hermes --version` is run with the provider's environment as the final check, then the marker is written.
**[to test] in PR 2:** the lock carries hashes for the Linux arm64 wheels (the host dry run covered "Linux x64 and arm64", `SPEC_HERMES` section 2, but not the container's musl or glibc split; the image is Debian-based, so glibc wheels apply), and the install fits the container's resource limits.

**Grok and Muse** reuse `cli_release.rs` (a pinned release file, SHA-256 from the registry) into the shared volume instead of the per-agent one. **npm harnesses** (pi, OpenCode, dsh, copilot) install with `npm install --ignore-scripts` of the pinned package into the shared volume by the same helper (`Source::Npm`).

**First-run time.** Hermes: about 18 s on a host with a warm network; expect 30 to 60 s in the helper (uv's managed Python download is most of it). It happens once per machine and pin, in the **open step** of the agent with progress in the pane (as the card's `install.start` shows it), never inside the first message's RPC handler (the gap named in the parity spec). Later agents start in the time of a `docker exec`.

## 5. What the agent may ask of the client (question 3)

### 5.1 Capabilities

The container channel advertises what the host controller does: `fs.readTextFile: false`, `fs.writeTextFile: false`, `terminal: false`. An agent that sends `fs/read_text_file`, `fs/write_text_file` or any `terminal/*` request gets `-32601` (`reply_to_agent_request`). The agent therefore reads, writes and runs commands with its own tools, in its container. **G2 is a test:** a fake agent on the container channel sends each of those requests, and the test asserts the error reply and that srv touched no file and ran no process.

**A harness that needs a capability we cannot serve** (for example one that refuses to work without `terminal`) is listed as "not supported in a container" in the provider table (`container_route: None`) and the picker says why. If a later version advertises `fs`, it is served by `docker exec <container> cat` and a tar upload of the new bytes into the mapped path under `/workspace`, with the path checks of 5.2, as the **only** implementation; there is no host variant for a container agent.

### 5.2 Paths

- **Workspace.** The host working directory is bound read-write at `/workspace` (`container.rs:1294`) [code]. `session/new` and `session/load` get the **container path**: `/workspace` for the root, `/workspace/<relative>` for a folder inside it (lexical, with `..` refused). A host folder that is not inside the mounted workspace is refused with a message, never passed through.
- **Back to the host.** `tool_call` locations and any path the agent reports are container paths. The pane shows them as given; a click opens a host file only if the path is under `/workspace`, maps to the workspace root by prefix, and the host path, canonicalised, is still inside the root. Anything else is text only.
- **Agent state.** Never written by srv from the host: `trust_grok_folder`, `seed_dsh_patch` and `prepare_home` (`acp_prelaunch.rs`, `hermes_model_block.rs`) write host files today. For a container agent the same content is **uploaded** into the state volume by srv through the exec channel (a `put_archive`), with the container path in it.
- **MCP.** `acp_mcp_servers` turns `.mcp.json` into ACP entries with absolute **host** commands (`resolve_command`, `acp_mcp.rs:146`) [code]. For a container agent the entry list comes from the container's own MCP config (the one `agent_home_mounts` mounts read-only, with the container's `agentmux-mcp` command) and carries the environment of G4, with `AGENTMUX_LOCAL_URL` set explicitly to the gateway address (it is read from srv's inherited environment on the host, `spawn_env/build.rs:68`, so it will not reach a container unless passed) **[to test]** in PR 3.

## 6. Credentials, per harness (question 4)

The model gateway serves **Anthropic Messages** to Claude Code (`ANTHROPIC_BASE_URL=http://host.docker.internal:<port>/api/v1/model/<route>`, a token per agent, bound to the container's address) [code]. #49678 adds the OpenAI-style endpoints. What each ACP harness can reach, and what is in v1:

| Harness | How it reaches its model | In a container | v1 |
|---|---|---|---|
| **Hermes** | OpenAI-compatible custom endpoint through `model.base_url` in `config.yaml` (it ignores `OPENAI_BASE_URL`; `prepare_home` writes the marked block) | An OpenAI-compatible server the person names (a model server on the LAN, such as an Ollama on another machine, reached through the bridge; no token, nothing secret in the block); later also the gateway's OpenAI Chat Completions endpoint, with the agent's token | **Yes, v1: the named endpoint.** The gateway endpoint follows when #49678 lands |
| Hermes with a Nous Portal sign-in or a provider key in `HERMES_HOME` | Sign-in state on the host | Would put an account credential in the container | **No, not carried in.** The Portal sign-in is made in the container instead (task #50106): "Log in" runs the unmodified `hermes auth add nous --type oauth --no-browser` as one more exec in the agent's container (`identity_auth_container.rs`, over the channel of `acp_channel.rs`), so the credential is written by Hermes into the agent's own `HERMES_HOME` volume and nothing of the host's is copied or mounted in; its link and code are read off the output into the sign-in panel, and the browser opens on the host. A Hermes that is signed in and has no model is then given Hermes's own default, in the container. A provider key is still the person's to name (a route or an endpoint). |
| **pi** (`pi-acp`) | Its `models.json` custom provider (OpenAI-compatible or Anthropic) | Gateway route, once the endpoint exists | After Hermes (PR 5) |
| **OpenCode** | `opencode.json` provider with `baseURL` (OpenAI-compatible) | Gateway route | After Hermes (PR 5) |
| **Grok Build** | xAI's own backend, no custom endpoint | A per-use broker token for xAI does not exist | **Not possible yet** |
| **dsh** (DeepSeek harness) | DeepSeek's backend only (standing rule: DeepSeek models run on the DeepSeek harness against DeepSeek's own backend) | Needs a gateway route to DeepSeek's native endpoint, a design of its own | **Not possible yet** |
| **copilot** (`copilot --acp`) | GitHub sign-in | The GitHub broker mints a token per use for `git` and `gh`; it has not been used for Copilot's own token | **Not possible yet** |
| Gemini CLI | Google API, a subprocess harness, not ACP | The gateway has no Google-protocol endpoint | Not in this spec |
| Antigravity | Retired in code (`RETIRED_*`) | n/a | Out of scope |

**Where Hermes's token lives, once the gateway path exists.** In v1 the named endpoint needs no token (an endpoint that wants a key is not supported in a container in v1: the key would have to be written into the container). Hermes reads the endpoint's key from its config or from an environment variable named in it **[to test]**. Preferred: the marked block names an environment variable and the exec carries the gateway token in it, so no file holds it. If Hermes accepts only a file, the block with the token goes to the state volume under a `tmpfs` mount of the harness home's config directory, so it is gone when the container stops, and the token is container-bound and ended at stop either way (G3). A real key is never written.

## 7. Network (question 5)

The container is on the `agentmux-agents` bridge, as today's container agents [code]. Nothing about its network policy changes in v1. What Hermes adds: the **install helper** needs `github.com` (the pinned `uv` is uploaded from the host, but uv fetches its managed Python from GitHub), `pypi.org` and `files.pythonhosted.org`; the **running agent** needs the gateway (through the forwarder on Docker Desktop, `gateway_fwd.rs`) or the endpoint the person named, plus whatever its own tools fetch, as any container agent. Rootless Docker on Linux has no gateway path (`key_route.rs` `NO_PATH`): an ACP agent on a gateway route is refused there with that message, as Claude Code is.

## 8. Security (question 6)

A hostile or buggy ACP agent in the container can try:

| Attempt | What stops it | Test |
|---|---|---|
| Ask the client to read or write a host file, or run a command, through `fs/*`, `terminal/*` | The capabilities are not advertised and every such request gets `-32601` | G2 test above |
| Send a huge or malformed line, a flood, or never-ending output to exhaust srv | Line cap and back-pressure in the channel; a session ending with a reason | Oversized-line, flood and malformed-JSON tests on the fake exec |
| Turn the exec channel into a way to run something on the host | srv starts one fixed argument vector per start; there is no path from the agent's output to a new exec; the second exec (stop) runs as `agent` and signals only a pid it has checked is this session's group leader | A fake agent output that names commands and execs starts none; a rewritten pid file (another pid, a pid of a different process, a non-leader) is refused by the stop script |
| Escape through the path mapping: a `cwd` or location with `..`, a symlink inside the workspace pointing out | `cwd` is mapped lexically and refused outside `/workspace`; a host path opens only after canonicalisation inside the root; srv reads no file the agent names | Mapping table test, symlink test on a temp workspace |
| Use the agent's token on another route or from another container | Token is bound to the container's address; route audience refuses host-only routes; the token ends at container stop | Existing `key_route` and `route_audience` tests extended to the ACP environment |
| Read the instance key or another agent's token from the environment | The exec environment is built from `container_exec_env` with no `AGENTMUX_AUTH_KEY` | Environment test on the exec's `Env` |
| Change its own CLI or the shared volume | The shared volume is mounted read-only | Mount flags test |
| Fill the machine or hang it | The container's resource limits apply (`SPEC_CONTAINER_AGENT_RESOURCE_LIMITS`); the install helper has its own time and size limits | Limits test on the helper's create config |
| Plant a prompt that makes srv act as the user | A message an agent reads is another party's words, as everywhere in AgentMux; no new path from agent output to a user-authority action | None new |

`session/request_permission` is answered with the first allow option by the host controller today (`acp.rs:159-176`) [code]. In a container the same reply applies, because what an allowed tool can do is limited to the container and the writable workspace mount; **Decision D4**.

The reasoning behind these choices, the weak points found while reading, and anything not for a public spec go in a private note to AgentY.

## 9. Tests and delivery order (question 7)

**PR 1: the seam and the container channel** (M). `LaunchedChannel` behind `launch_child`; the container channel over a fake exec (an in-memory exec API) so no Docker is needed: start, stdin, demultiplexed output, exit codes, OOM, container-stopped, stop and kill sequence, line cap and flood, G2, G4. Host ACP tests unchanged (G8).
**PR 2: provisioning** (L). The shared volume and helper, the Linux `uv` upload, the install of the lock, Grok and Muse into the shared volume, the lock and marker, the open-step progress; tests of the helper's create config (caps dropped, no-new-privileges, the volume the only mount, read-only for agents), a wheel or archive whose hash does not match installs nothing, a second agent waits on the lock and reuses.
**PR 3: Hermes in a container, end to end** (L). Controller selection, path mapping, the state volume and uploads of the harness home, the MCP entries, the endpoint configuration (the agent names an OpenAI-compatible endpoint; the gateway's Chat Completions route is a follow-up PR when #49678 is in main), the provider table's `container_route`, the picker and spawn admitting Hermes in a container. A real turn on Docker Desktop (Windows), Docker Desktop or Colima (macOS arm64) and Linux (rootful Docker), model switch, stop, container restart and resume.
**PR 4: the pane** (S). A crash and its reason, "restoring the conversation", the install progress; look checks on macOS and Linux (the pane text only).
**PR 5: pi and OpenCode** (M), once the gateway endpoint is in main; each with a real turn on the three platforms.
**Not built in this spec's build:** Grok, dsh, copilot (no model route, section 6), account sign-ins in a container other than Hermes's Nous Portal (the row of section 6), an egress policy, the persistent controller of the 2026-11-19 spec (this build's long-lived exec is the ACP part of it).

Per-harness test matrix (container variant): provider table row valid; `cli` install into the shared volume; argument vector; environment; a real turn; stop; crash; resume; the ones marked "not possible yet" refuse at spawn with their reason in the picker.

## 10. Decisions for the operator (with my recommendation)

- **D1 The model for Hermes in v1.** Decided: an OpenAI-compatible endpoint the person names (v1, no dependency on #49678), the gateway's OpenAI endpoint when #49678 lands. Not account sign-ins.
- **D2 Transport.** Recommend: one long-lived exec per session process (this spec), not a turn per exec, because ACP is a session protocol and the stdin pipe has to stay open.
- **D3 Provisioning.** Recommend: the shared read-only volume per (provider, pin, arch).
- **D4 Permission requests.** Recommend: keep the host's behaviour (allow) in a container, since the blast radius is the container and its workspace mount.
- **D5 Workspace mount.** Recommend: read-write, as for Claude Code, since an agent that cannot write the workspace cannot do its job; the file-watch and git hooks already treat the mount as untrusted.
- **D6 Default placement.** Recommend: an ACP harness agent is created in a container when Docker answers and the harness has a container route, the same default as Claude Code (`agents:defaultruntime`), with the person able to choose native. Alternative: container only on request for the first release.
- **D7 Order after Hermes.** Recommend pi, then OpenCode (the two with a custom-provider file), never Grok, dsh or copilot until a route exists for each.

## 11. Open questions (settled by the build, none blocks the spec)

1. Does the lock carry hashes for the container's Linux wheels on arm64 and x86_64? (PR 2.)
2. Does Hermes read its endpoint key from an environment variable named in `config.yaml`? (PR 3.)
3. Where does the frontend choose the controller type for a container agent? (PR 1.)
4. Does `AGENTMUX_LOCAL_URL` need an explicit entry in the container MCP config? (PR 3.)
5. Memory and time of the Hermes install in the helper on the smallest resource limits.
