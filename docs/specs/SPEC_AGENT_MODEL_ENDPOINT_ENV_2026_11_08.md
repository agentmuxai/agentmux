# SPEC: agents can point a Claude Code agent at another model server

**Author:** Agent2-5
**Date:** 2026-11-08
**Status:** implemented — #6874 (`crates/srv/src/backend/spawn_env/endpoint.rs`, `crates/srv/src/server/app_api/agent_env.rs`)

---

## 1. Problem

`Agents env_set` refused every `ANTHROPIC_*` name, so an agent could not point another Claude Code
agent at a model server of its own (a local server, a gateway, a hosted route). The person had to
edit the Environment in My Agents by hand. Two things made a plain allow unsafe:

- At launch srv puts the person's Claude sign-in in every Claude Code agent's environment. A
  custom `ANTHROPIC_BASE_URL` would receive that token.
- srv adds its own `--model` to the command line. For a custom server that is the wrong model name.

## 2. What an agent may set

On `Agents env_set` (and `lines`), for a Claude Code agent:

| Name | Value rule |
|---|---|
| `ANTHROPIC_BASE_URL` | `http(s)` URL with no user info, query or fragment |
| `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY` | `vault:<entry id>`, or for a server that ignores the key one of a fixed list of words (`ollama`, `lm-studio`, `lmstudio`, `llamacpp`, `vllm`, `local`, `none`, `dummy`, `placeholder`, `unused`, `not-needed`, `no-key`); anything else is refused, because any shape that fits a placeholder also fits a short real key |
| `API_TIMEOUT_MS` | digits |
| `ANTHROPIC_MODEL`, `ANTHROPIC_SMALL_FAST_MODEL`, `ANTHROPIC_DEFAULT_{OPUS,SONNET,HAIKU}_MODEL`, `CLAUDE_CODE_SUBAGENT_MODEL` | a model name, no spaces |

The endpoint names are written in capitals (a second spelling would be a second way to write the
same setting), and the launch reads them without regard to case all the same, so an environment saved
from My Agents in another case cannot send the sign-in to a custom server.

Other harnesses declare no base-URL variable today, so no other names are opened.
A `vault:` key must be an entry the person opened to the target agent **and** to the agent that writes
it (srv does not hand a key to a server for an agent that could not have read it); an agent on another
machine names none. srv reads it at launch, records the use in the Vault's audit, and the value never
appears in an answer, the Audit row, a log or the UI (a credential-named value is shown as `[hidden]`).
A refused key gets one answer, whether the entry is missing, of another kind or in a closed Vault, so
a refusal never says which entries exist; the reason is in srv's log.

Refused with a reason when a call sets one of these names: an agent on a model route (the route sets
server, key and models). A container agent was refused too until `SPEC_CONTAINER_AGENT_MODEL_ENDPOINT_2026_12_13.md`,
which gives it the server through the model gateway, with the address and the key kept in srv.
Removing the settings, or setting `ANTHROPIC_MODEL` alone, stays allowed for both.

## 3. Launch

`spawn_env/endpoint.rs` runs after the identity step and before the gateway env, so a model route's
own environment still wins:

- Base URL absent or `https://api.anthropic.com`: nothing changes.
- Otherwise the person's `CLAUDE_CODE_OAUTH_TOKEN`, `ANTHROPIC_AUTH_TOKEN` and `ANTHROPIC_API_KEY`
  are removed, `CLAUDE_CONFIG_DIR` is a private directory per agent (so the shared sign-in file is not
  read), and the agent's own key (or the `agentmux-no-key` placeholder) is set. A step that fails
  strips the account variables rather than leave them in.
- The identity step does not require the Claude account for such an agent (#31509): the account is
  not injected and the "no account bound" and "account no longer resolves" refusals do not apply, as
  for a model route. Other providers' bindings, the instance lookup and the deleted-agent check stay.
- `agent_runtime.rs` replaces srv's nominal `--model`/`--effort` with the endpoint's model
  (`ANTHROPIC_MODEL`, else the tier alias from `ANTHROPIC_DEFAULT_*_MODEL`).
- A conversation belongs to the server it was held with. `CLAUDE_CONFIG_DIR` is a private directory per
  agent **and per server address** (`claude-endpoint/<slug>-<8 hex of the address>`; the address is
  compared without case or a trailing slash). The first switch away from Anthropic therefore starts a
  fresh conversation, and so does pointing an agent from one custom server to another: `--resume` looks
  the session up in that directory, and the other server's directory does not hold it, so the next launch
  cannot send A's history to B. Pointing the agent back to A returns it to A's own directory, which holds
  only what was said to A. Changing a key, a model name or a timeout on the same address keeps the
  directory.
- The login variables (`CLAUDE_CODE_OAUTH_TOKEN`, and the token or key the endpoint did not give) are
  removed from the child command itself: the child inherits srv's own environment, which may hold the
  person's token.
- srv's own background calls for the pane (title, summary, next-prompt suggestion) are built from the
  pane's saved environment with the shared sign-in directory, so for an agent on a custom server they
  make no call at all (`ambient/cli.rs`): sending the person's sign-in to that server is what the rule
  forbids, and sending the conversation to Anthropic is what pointing the agent elsewhere avoids. Its
  pane title keeps the last one it had.

## 4. Notice and undo

Every change that moves the address (`ANTHROPIC_BASE_URL` set, changed or taken away; a new key,
timeout or model on the same address is not one) opens a notice (`agent:endpoint-notice`): a card in each pane
of the target agent and a line in My Agents' Environment panel ("AgentY pointed Lolly at …"). For
30 seconds it carries an Undo (`undoagentendpoint`) that restores the previous text, only while the
environment is unchanged since. srv holds the previous text in memory; the event carries no key or
old text. Each change and each undo is an Audit row naming the acting agent.

## 5. Follow-ups

- Container agents: done, `SPEC_CONTAINER_AGENT_MODEL_ENDPOINT_2026_12_13.md`.
- Equivalents for other harnesses, when one declares a base-URL variable.
- #30141/#30142 (a local-server route) build on this; a route still takes precedence over a
  hand-set endpoint.
