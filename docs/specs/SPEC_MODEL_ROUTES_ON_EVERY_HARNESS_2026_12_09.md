# Spec: model routes (OpenRouter, Bedrock) on every harness that can use them

**Status:** active — approved 2026-12-09. PR 1 (the Chat Completions endpoint and Hermes) is #9735; Grok Build is #9747 (a config in the agent's own `GROK_HOME`); OpenCode is #9753 (its config handed over in `OPENCODE_CONFIG_CONTENT`); Pi is #9761 (`models.json` in the agent's own `PI_CODING_AGENT_DIR`); Codex is #9768 (a Responses pass-through on OpenRouter, and `-c` options on its command line; not yet in containers). The model menu then offers the routes to each of them. Build order changed at approval: the gateway's Chat Completions endpoint and Hermes come first (the first PR), because running ACP agents in containers needs them; the order of section 6 follows.
**Author:** Mirin, 2026-12-09.

**Requirement (2026-12-09):** OpenRouter and Bedrock become extended model options on every harness that can use them, not only Claude Code.

## 1. Today

A route (`model_gateway/catalog.rs`) serves exactly one harness, `claude`. Claude Code is pointed at the gateway with `ANTHROPIC_BASE_URL` and a per-agent token (`launch::env_for`); the gateway swaps in the route's key from the Vault, forwards only `v1/messages`, `v1/messages/count_tokens` and `v1/models` (`request::path_allowed`), counts spend per agent and enforces the daily cap. `catalog::validate(harness, route, model)` refuses any other harness, the model panel hides routes from ACP harnesses, and every other provider has `base_url_env_var: None`.

## 2. Which harness can take a route, and how

Read from each harness's own docs on 2026-12-09 (links in section 8); none was run.

| Harness | Custom endpoint? | Protocols it can speak | How AgentMux would point it at the gateway | Verdict |
|---|---|---|---|---|
| **Grok Build** | Yes: `[model.<id>]` in `~/.grok/config.toml` (`base_url`, `env_key`, `context_window`, `api_backend`) | chat completions, responses, **messages** | Write the table into the agent's `GROK_HOME` at spawn; `env_key` names an env var holding the gateway token | **v1, first** |
| **OpenCode** | Yes: custom provider with the `anthropic-compatible`, `openai-compatible` or `openai/responses` package, `settings.baseURL`, `env`; native `openrouter` and `bedrock` providers too | messages, chat, responses | Config file in the agent's config dir; key from an env var | **v1** |
| **Pi** (`pi-acp`) | Yes: `models.json` provider with `baseUrl`, `api`, `apiKey` (`$NAME` env interpolation), `models` | `anthropic-messages`, `openai-completions`, `openai-responses` and more | `models.json` in `PI_CODING_AGENT_DIR` | **v1** |
| **Codex** | Yes: `[model_providers.<id>]` in user `~/.codex/config.toml` (project config may not set it), `base_url`, `env_key`. `wire_api` accepts **only `responses`** | responses only | `config.toml` in `CODEX_HOME` | **v1, OpenRouter only** (see 3) |
| **Copilot CLI** | Yes: `providers.json` (`COPILOT_PROVIDERS_CONFIG`): `type` openai (completions or responses) or anthropic, `baseUrl`, `apiKey` as plain text (no env interpolation) | chat, responses, messages | A file written per spawn holding the gateway token (loopback-only, per-launch) | v2 |
| **Gemini CLI** | Base URL override only for Google's own protocol (`GOOGLE_GEMINI_BASE_URL`) | Gemini generateContent | would need a Gemini-to-Chat translation in the gateway | Out of v1 |
| **Muse Code** | None documented (locked to Meta's models) | n/a | n/a | Out |
| **DeepSeek harness** | Not offered: standing rule, DeepSeek models run only on the DeepSeek harness against DeepSeek's backend | n/a | n/a | Out (rule) |
| **Hermes** | Yes: a `custom` provider (`model.base_url` in `config.yaml`, key in `OPENAI_API_KEY`), already written per agent from `OPENAI_BASE_URL` and `HERMES_MODEL` | chat completions | Those variables at spawn | **v1, first** (built) |

**Which models make sense:** any route model that lists tools (the catalog test already requires it). Per harness, the picker shows the route's models as they are; a model a harness cannot use well (images on a text-only path) is greyed with the reason, as the panel does today.

## 3. The gateway

The route stops being "one harness" and becomes "one upstream with a list of protocols it serves": `messages`, `chat`, `responses`. A harness has one preferred protocol (above); `path_allowed` is keyed on the protocol, not the harness: `v1/messages*`, `v1/chat/completions`, `v1/responses`, plus the `v1/models` listing. Anything else stays refused, so the gateway never becomes a way to reach the rest of the upstream.

| Route | messages | chat | responses |
|---|---|---|---|
| OpenRouter | pass-through (as today) | pass-through (built) | pass-through |
| Bedrock | native for Claude models, adapter for Ergo (as today) | new: chat to Messages | new, later |

- **OpenRouter** serves all three protocols itself, so v1 is a pass-through for each, and the free models (#49674) come with it.
- **Bedrock** serves Claude Code today. Every v1 harness except Codex can use Messages, so Bedrock reaches Grok Build, OpenCode and Pi with **no new translation**. Codex on Bedrock needs a Responses-to-Messages adapter; deferred.
- **Key and counting do not change:** the harness's only credential is the per-agent gateway token; the route key stays in srv; spend is recorded per agent and day with the same cap check before every request. The usage tap learns two more shapes (chat `usage`, responses `usage`); OpenRouter reports its own charge in each, which is what it counts. Free models count at 0 (done in #49674).
- **Config at spawn:** like `launch::env_for`, a per-harness writer builds the harness's own config (the table above) from the route and model in the agent's `agent:model_route` choice, at every spawn, in that agent's own harness home, never persisted outside it. Only the token and loopback address go in; no real key is ever written.

## 4. UI

- The model panel's route rows (disclosure per route, models with price, Free group from #49674) are shown for every harness whose protocol the route serves, not only `claude`. The ACP harness panel stops saying "no model routes" for the harnesses in the v1 column.
- Create and spawn forms and `Agents routes` list a route under each harness it serves; `validate` takes the harness's protocol, so `Agents create harness=grok route=openrouter model=...` works.
- A route model is labelled "OpenRouter" or "Bedrock" with its price, as for Claude Code.
- Changing route or model restarts the harness after its turn, as Claude Code does today: the config file is rewritten at the next spawn.

## 5. What each harness gains or loses on a route model

- **Gains:** many more models than its own sign-in (about a dozen OpenRouter models, the free group, Bedrock's Claude and Ergo), the daily cap and spend line.
- **Loses:** anything specific to the harness's own model family (Grok Build's hosted search tools, Codex's hosted tools, Copilot's own models), and tool and thinking quality that varies by model. The panel shows the catalog's tools, thinking and images flags per model, as today.
- **Compaction:** each harness gets the model's context window in its own setting (`context_window` for Grok Build, the model's `limit` for OpenCode and Pi, `model_context_window` for Codex), capped by the route's compact budget, in place of Claude Code's `CLAUDE_CODE_AUTO_COMPACT_WINDOW`.

## 6. Tests and order

0. **Done first:** the Chat Completions endpoint on OpenRouter, with Hermes as its harness. `Agents create` and `Agents spawn` take a route for Hermes; the model menu followed once every harness above could take one. In the menu, a harness other than Claude Code and Codex takes a model too small for the conversation only with a fresh session, and Grok Build starts a new session when it moves onto or off a route.
1. **Per harness:** a recorded request fixture (no host names or ids) and a gateway test that the right path is served, the token is checked, the route key goes upstream, and spend is recorded. A config-writer test per harness (the file's shape, never a real key).
2. **One $0 run per harness** on a free model, in the style of #49674: a read, an edit and a shell task, one run each, a 30 minute cap, on a testbed host. The result goes in the PR.
3. **Order (cheapest and widest first):** (1) Grok Build, which already speaks Messages, so it needs only the config writer and the path rule; (2) OpenCode; (3) Pi; (4) Codex on OpenRouter (the Responses pass-through); (5) Copilot CLI; then Bedrock for Codex and Gemini CLI if asked.
4. **PRs:** one for the route and protocol model (catalog, `validate`, `path_allowed`, panel) with Grok Build as the first harness; then one small PR per harness.

## 7. Out of v1

Gemini CLI, Muse Code, the DeepSeek harness; Codex on Bedrock; the Anthropic-key route on other harnesses; user-defined endpoints (a person's own base URL); mid-turn route switches without a restart; showing a route's quota (free-tier request counters) in the panel.

## 8. Sources (read 2026-12-09)

- Grok Build settings reference: https://docs.x.ai/build/settings/reference.md (`[model.<id>]`, `api_backend`: `chat_completions`, `responses`, `messages`)
- OpenCode providers and config: https://opencode.ai/docs/providers/ and https://opencode.ai/docs/config/
- Pi models: https://github.com/badlogic/pi-mono/blob/main/packages/coding-agent/docs/models.md; API names in `packages/ai/src/types.ts`
- Codex: https://developers.openai.com/codex/config-advanced and https://developers.openai.com/codex/config-reference (`wire_api`: `responses` is the only value)
- Copilot CLI BYOK: https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/use-byok-models
- Gemini CLI: https://raw.githubusercontent.com/google-gemini/gemini-cli/main/docs/reference/configuration.md (`GOOGLE_GEMINI_BASE_URL`)
- Muse Code: no custom endpoint found in public documentation (third-party review only).
