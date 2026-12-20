# Spec: Amazon Bedrock as a model route beside OpenRouter, with a Bedrock list in the model selector

**Status:** active — approved with all eleven recommendations of section 5; P0 is dropped (section 10). P1, the `bedrock` route for Claude models, is built in #8887; P2, the adapter and Ergo, is built in #8897; DeepSeek V3.2 joins the route in the PR that follows (section 10, item 11); P3 (the first real session) ran on 2026-12-03 on Ergo and DeepSeek V3.2; its rows for the Claude models stay open, because the key had no access to them (section 10, item 12). **Author:** Naki-2@narko, 2026-12-01; build notes by Mirin@narko, 2026-12-02. **Read at:** `origin/main` `1acdd42887`, and the AWS and OpenRouter documentation named under Sources, read the same day. No AWS call was made for this spec.
**Builds on:** `SPEC_AGENT_MODEL_ROUTES_ANY_MODEL_SPAWN_AND_SWITCH_2026_11_06.md` (routes, the gateway, the model panel) and `SPEC_ROUTE_AGENT_BRAKES_2026_11_10.md` (spend caps).

Marks: **[code]** read in the repository, **[read]** stated by AWS or OpenRouter documentation, **[to test]** not run; the first real session of the build (a feature test, not a lab) settles it.

## 1. What is asked (requirements)

1. Bedrock is a model route like OpenRouter: the same place in Settings, the same Vault-held credential, the same per-agent and per-route daily spend caps, the same rule that a route is billed to its key so the person is asked first, and the same `Agents routes`, `spawn`, `create` and `update` surfaces in MuxAPI.
2. In the model selector, Bedrock is an expanding list directly under the OpenRouter one, with the models the person's account can call (Amazon Ergo first, the Claude models on Bedrock too if the route can serve them), showing the labels, context size and prices OpenRouter's rows show.
3. The credential is chosen and justified (a Bedrock API key or AWS credentials), with the region and the cross-region inference profiles. Agents never see the key; the person adds it through a Vault request card.
4. The list of models, how the selector learns it, and what it shows when the account cannot list.
5. The wire format the gateway speaks to Bedrock for each harness the route serves: reasoning blocks, tool use, prompt caching, a sane output minimum (Ergo spends output tokens on reasoning first). What works in the first version, and what is refused, with the refusal text.
6. Cost: prices per model as OpenRouter's rows show them; spend counted against the per-agent cap from the response's usage.
7. Container agents work as native ones do; the key is never written into the container.
8. Edge cases, each with a behaviour and a test (section 7). The product is for every user: their own AWS account and their own key.

## 2. What exists today [code]

- **The gateway is a pass-through of one protocol.** `server/model_gateway_handlers.rs` takes the harness's request at `/api/v1/model/<route>/...`, checks the agent's gateway token, the spend caps and the route, adds the route's key (`Authorization: Bearer`, or `x-api-key` on the Anthropic key route) and streams the answer back, counting usage with `UsageTap` (`model_gateway/usage.rs`), which reads **Anthropic Messages** events only. `model_gateway/request.rs` forwards only `v1/messages`, `v1/messages/count_tokens` and `v1/models`, and only for harness `claude`.
- **A route is a compile-time catalog entry** (`model_gateway/catalog.rs`): id, label, harness, `base_url`, the Vault entry's label (`key_label`), a model list with context, tools/thinking/images flags and prices per million tokens, and a default model. There is one route, `openrouter` (base `https://openrouter.ai/api`, label "OpenRouter API key"), plus the Anthropic key route that is not a choosable model route.
- **The key** is a Vault `api-key` entry whose label starts with `key_label` (`vault/route_key.rs`); it is opened per request and never returned to a caller. A missing key gives a 503 with words, and a moved or spawned agent waits as "Needs a key" until the entry exists (`needs_key.rs`, `pending_route.rs`).
- **Caps:** `model:spend_cap_usd:<route id>` per route (default 500), `model:agent_spend_cap_usd` per agent (default 50); 402 at the gateway when reached (`cap.rs`). The Advanced settings list one cap row per route (`advanced-section-parts.tsx`, `advanced-settings-index.ts`, `schema/settings.json`).
- **Claude Code is pointed at the gateway** with `ANTHROPIC_BASE_URL`, `ANTHROPIC_AUTH_TOKEN` (the agent's token), the three default-model variables and `CLAUDE_CODE_SUBAGENT_MODEL` set to the chosen model (`model_gateway/launch.rs`). Names like `CLAUDE_CODE_USE_BEDROCK`, `ANTHROPIC_BEDROCK_BASE_URL` and `AWS_BEARER_TOKEN_BEDROCK` are refused as agent environment names (`agent_env_tests.rs`), so a key can't reach an agent that way.
- **The model selector already has the shape asked for.** `agent.model.panel` (`app_api/agent_model.rs`) returns one entry per route that serves the agent's harness, in the order of `catalog::ROUTES`; the panel (`runtime-dropup-rows.ts`, `runtime-dropup-routes.ts`) shows each as a disclosure row ("OpenRouter · billed to your key in the Vault") that opens its models, with context, price and abilities under each name. A second route is a second row below the first, with no new component.
- `ProviderLogo.tsx` has a mark per route id (`openrouter`).

## 3. What Bedrock offers [read]

- **Two endpoints, one engine.** `bedrock-runtime.{region}.amazonaws.com` (recommended by AWS) serves InvokeModel, Converse, OpenAI-style Chat Completions and Responses (under `/openai/v1`) and, for Claude models, the **Anthropic Messages API** (`/anthropic/v1/messages`). `bedrock-mantle.{region}.api.aws` serves Responses, Chat Completions and Messages. Per-token prices are the same on both. Only `bedrock-runtime` has cross-region inference profiles.
- **A Bedrock API key** (a bearer token) works on both endpoints and with all of those APIs. Direct HTTP takes it as `x-api-key` or `Authorization: Bearer`. A long-term key lasts until the expiry the person sets (or never); a short-term key lasts up to 12 hours and works only in the region that made it. AWS recommends long-term keys for exploration only; an administrator can block them for an account. The key's permissions are those of its IAM user (InvokeModel and InvokeModelWithResponseStream on the model or profile, and the bearer-token call permission).
- **Claude on Bedrock speaks Messages natively.** `https://bedrock-runtime.{region}.amazonaws.com/anthropic/v1/messages` with `x-api-key`, `anthropic-version: 2023-06-01`, and a model id such as `global.anthropic.claude-sonnet-5` (cross-region) or `us.anthropic...`. Streaming is SSE. Supported: tool use, thinking, prompt caching, vision. Not supported on this path: server-side tools (web search and fetch run by Anthropic), the Files API, URL image sources. Some Claude models (for example Fable 5.2) are on `bedrock-runtime` only. Some newer models need the account to be granted access first.
- **Amazon Ergo-1.0** (`amazon.ergo-1.0`) is on **`bedrock-runtime` only**, called through the **profile ids** `global.amazon.ergo-1.0` (any commercial region, $1.00 in, $3.00 out, $0.03 cached read, $1.25 cache write per million) or `us.amazon.ergo-1.0` (US regions, 10 percent more). The base model id fails with a 400 ("in-region isn't supported"). APIs: Responses, Chat Completions, Converse, InvokeModel. **Not** Anthropic Messages. 1M-token context, 131,072 output, text in and text out, zero data retention on Bedrock. It **always reasons**: a reasoning effort of `none` is a 400, and an output limit under about 8,192 tokens returns an empty answer (the reasoning used it up). No token-count API. Client-side tool use, streaming, implicit and explicit prompt caching and structured output are supported; server-side tools other than web search are not. Each request reserves its whole output limit against the account's quota. A 45-day end-of-life notice is promised.
- **AWS's own guide for Claude Code on Ergo runs a LiteLLM proxy** that translates Messages into the Responses API, because Claude Code speaks Messages and Ergo does not.
- **OpenRouter lists `amazon/ergo-1.0`** (read from its public API): 1,048,576 context, $1 in / $3 out / $0.03 cached read per million, tools and reasoning supported, text only. It is served by two providers: Amazon Bedrock (global and US) and a third-party host (Morph, fp4). Its Anthropic-compatible endpoint is the one our `openrouter` route already forwards to.

## 4. Design

### 4.1 One route, two wires

A new catalog route `bedrock` (label "Bedrock", key label **"Bedrock API key"**), harness `claude` for now, listed after `openrouter`. Each model in it says which wire it needs:

| Wire | Models | What the gateway does |
|---|---|---|
| `messages` | the Claude models on Bedrock | The pass-through it does today, to `bedrock-runtime.{region}.amazonaws.com/anthropic`, with `x-api-key`. Usage is counted from the Anthropic events as today. No translation. |
| `chat` | Ergo, and later any non-Anthropic model | A **Messages-to-Chat-Completions adapter** in the gateway (section 4.3), to `bedrock-runtime.{region}.amazonaws.com/openai/v1/chat/completions`, with the bearer key. The harness still speaks Messages; the adapter answers in Messages events, so the usage tap, the caps and the pane need no change. |

The harness for a Bedrock agent is Claude Code in both cases, pointed at the gateway exactly as for OpenRouter. Claude Code's own Bedrock mode (`CLAUDE_CODE_USE_BEDROCK` and a key in its environment) is **not used**: it would put a credential in the agent's environment, which the route design exists to avoid.

### 4.2 Credential, region and profile

- **v1 credential: a Bedrock API key**, one Vault `api-key` entry labelled "Bedrock API key", added from a Vault request card like the OpenRouter key. It fits the existing route design with no new code (one string, one header). The Connectors key guide (`provider-guide.ts`) gains a "Bedrock key" pointer: where it is made (the Bedrock console's API keys page) and the notes that matter (give it an expiry; the IAM user behind it needs invoke permission on the model's inference profile; an administrator may block long-term keys).
- **Not in v1: AWS credentials** (access key, profile, SSO). They need request signing inside srv, credential refresh and, for SSO, a sign-in flow: a separate piece (section 6, P4), taken if a key is not allowed where the person works.
- **Region:** the setting `model:bedrock_region` (default `us-east-1`; Ergo and the Claude models are served there). The upstream host is built from it.
- **Profile:** the setting `model:bedrock_profile`, `global` (default, no premium) or `us` (US regions only, 10 percent premium, for people who need US residency). The catalog stores the model's base name; the gateway adds the `global.` or `us.` prefix, and the model's price in the selector and the spend count follow the choice.

### 4.3 The adapter (Messages to Chat Completions)

A pure module in `model_gateway/` with unit tests, in two halves.

**Request.** From an Anthropic Messages body to a Chat Completions body:
- `system` (string or blocks) becomes a system message; `messages` become chat messages: text blocks join, `tool_use` blocks become `tool_calls`, `tool_result` blocks become `tool` messages, image blocks are refused for a text-only model with a plain error (the panel already refuses a text-only model for a conversation that holds images).
- `tools` (`input_schema`) become `function` tools; a tool whose `type` is not a plain function (Anthropic's server-side web search and fetch) is dropped, so the model never sees a tool nobody can run; `tool_choice` is mapped.
- `thinking` blocks from earlier turns are dropped (they carry Anthropic signatures that mean nothing to another model).
- `max_tokens` becomes `max_completion_tokens`, **raised to at least 8,192 and capped at 32,768** for Ergo (a small request would come back empty; a very large one would reserve quota). The caller's smaller limit is not enforced after the fact.
- Reasoning: `reasoning_effort` is **never `none`**. A request with thinking off or absent gets `low`; with a thinking budget, `low` under 4,000 tokens, `medium` under 16,000, else `high`.
- `stream: true` always, with `stream_options.include_usage`, so the usage arrives.
- `model` is the profile id; `count_tokens` is answered locally with an estimate (Ergo has no count API), so Claude Code's sizing calls do not fail.

**Response.** From Chat Completions SSE chunks to Messages events: `message_start` (model, an input-token placeholder), one `content_block_start/delta/stop` per text, reasoning (as a `thinking` block with an empty signature) and tool call, `input_json_delta` for tool arguments, then `message_delta` with the stop reason (`stop` to `end_turn`, `length` to `max_tokens`, `tool_calls` to `tool_use`) and the usage (`prompt_tokens` minus cached to `input_tokens`, `cached_tokens` to `cache_read_input_tokens`, `completion_tokens` to `output_tokens`), then `message_stop`. A non-streaming caller gets the same thing as one JSON message.

**Why Chat Completions** and not Responses or Converse: it is the most widely implemented wire (every open-weight model on `bedrock-runtime` speaks it, so the second non-Anthropic model costs a catalog entry, not code), its SSE is plain, and Converse's streaming is AWS's binary event framing, which needs its own decoder. AWS's own LiteLLM recipe uses Responses; either is a translation of the same size, and Chat Completions is the one OpenCode uses. Converse stays an option if explicit cache points prove worth it [to test].

### 4.4 The model list

v1 is a **curated catalog in code**, as OpenRouter's is: Ergo first, then the Claude models Bedrock serves on the Messages path, each with context, flags and prices read from AWS's pricing on the build date (Claude at the same family prices the Anthropic key route counts; Ergo at $1.00 / $3.00 / $0.03). The selector, `Agents routes` and the spawn forms read it. An account that has not been granted a model finds out on the first request (section 7, edge 3), and the panel row for it says "turn on access in the Bedrock console".

A live check (`ListFoundationModels` and the inference profiles, to hide models the account cannot call) is **not in v1**: whether an API key may call those control-plane actions is not stated in the documentation I read [to test], and a list that fails must fall back to the curated one anyway. If it works, it is a later phase (P4) that greys out rows and never adds any.

### 4.5 The model selector

No new component. `catalog::ROUTES = [openrouter, bedrock]` makes "Bedrock" a disclosure row under "OpenRouter", with the same description line ("billed to your key in the Vault", or "key missing"), the same twelve-model fold and the same per-model note (context, price in and out per million, abilities). Work: a Bedrock mark in `ProviderLogo` (a mark per route id), the route label in the pane tooltip and in "spend stopped" (both read the route's label), and a test that the panel lists the routes in catalog order with Bedrock second. This is a visual change, so macOS and Linux look checks run at build time (the workspace rule).

### 4.6 Settings

In Advanced, next to the OpenRouter cap: a Bedrock cap row (`model:spend_cap_usd:bedrock`), and the two settings above (`model:bedrock_region`, `model:bedrock_profile`), each declared in `schema/settings.json` with the template regenerated. Nothing else changes.

### 4.7 Spend

The route's spend is counted from the usage in the (adapted or pass-through) response against the model's prices, the way the OpenRouter route does when the provider reports no charge; Bedrock reports none. For Claude models on Bedrock a cache write counts at the real rate when the usage separates the five-minute and one-hour writes, else at the dearest (the key route's rule, `catalog::key_route_cost`); for Ergo, whose chat usage does not report cache writes, writes count as input. A cap reached is a 402 as today.

### 4.8 Container agents

The same gateway token, the same bound-peer check and the same path: the container's Claude Code is pointed at the gateway, and srv adds the key. The key is never in the container's environment, files or transcript.

### 4.9 What is refused in v1, and the words

- Another harness on a Bedrock route: the existing validation text, "route bedrock serves claude, not codex".
- A model the route does not serve: the existing text listing what it does serve.
- An image sent to Ergo: "Amazon Ergo reads text only; this conversation has N images. Pick a model that reads images, or compact the conversation first" (the panel's existing reason for a text-only model).
- Anthropic's server-side web search and fetch on a non-Claude model: not offered to the model (the tool is dropped); a tool call for one cannot happen.

## 5. Decisions, each with a recommendation

1. **Try Ergo through OpenRouter now, ahead of the build?** One catalog entry (`amazon/ergo-1.0`, 1,048,576 context, $1 / $3 / $0.03, tools, thinking, text only) makes Ergo choosable today on the existing route with the existing key, with no new code beyond the output-limit and reasoning rules of 4.3 if the first session shows them. Caveat: OpenRouter may serve it from a third-party host unless the request names the Bedrock provider; pinning is a small gateway change (one route option adding a provider preference to the body). **Recommend yes, one small PR first (P0), pinned to Bedrock.**
2. **Credential for v1.** Bedrock API key (recommended) or AWS credentials. **Recommend the API key; AWS credentials are a later phase.**
3. **Endpoint.** `bedrock-runtime` for both wires (recommended: one host, cross-region profiles, the only endpoint with Ergo), not `bedrock-mantle`.
4. **Wire for non-Anthropic models.** Chat Completions through an adapter in the gateway (recommended), Responses, or Converse. **Recommend Chat Completions.**
5. **Region and profile.** Two settings, `us-east-1` and `global` by default (recommended); `us` for residency at +10 percent.
6. **Model list.** Curated in code for v1 (recommended); the live list later, only to grey out.
7. **Harnesses in v1.** Claude Code only, as OpenRouter today; Codex and OpenCode on Bedrock (they speak Responses and Chat Completions directly and would not need the adapter) are a later phase with their own spec, because the gateway's path allow-list, usage tap and per-harness environment are Messages-only. **Recommend Claude Code only.**
8. **Ergo's output rules.** Output limit floor 8,192 and cap 32,768; reasoning never `none`, `low` when the caller thinks nothing. **Recommend as written; the first session confirms the cap against the account's quota.**
9. **Claude models on Bedrock in the same route.** Yes (recommended): the Messages path is a pass-through, it makes the route useful to people whose organisation buys Claude through AWS, and it needs no adapter. It also lets P1 ship and be proven before the adapter exists.
10. **Beta flags.** Bedrock may refuse Anthropic beta flags it does not know. **Recommend setting Claude Code's `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS=1` in the route's environment** (client side; the gateway forwards no unknown flag), and filtering `anthropic-beta` at the gateway only if the first session still sees a 400 [to test].
11. **Error words.** The gateway turns Bedrock's errors into one sentence each in the Anthropic error shape the harness shows (section 7). **Recommend yes.**

## 6. Phases, each its own PR

| Phase | Content | Size (estimate) |
|---|---|---|
| **P0** | `amazon/ergo-1.0` on the `openrouter` route, pinned to the Bedrock provider; a catalog test. | XS, one file and a test |
| **P1** | The `bedrock` route for Claude models (wire `messages`): catalog entry and key label, region and profile settings, the cap row, `x-api-key` auth and the host built from the region, error words, the Connectors key pointer, `ProviderLogo`, the order test of the panel. Everything the selector, `Agents routes` and spawn need. | M: about 10 files, 400 to 600 lines with tests |
| **P2** | The adapter (request half and non-streaming answer; then the streaming translator, as a second commit or PR if it reads better), Ergo in the catalog with wire `chat`, the output and reasoning rules, the local token estimate, the image refusal. Tests from fixtures written from the documented shapes. | L: about 900 lines with tests, two reviewable PRs |
| **P3** | The first real session on Ergo and on one Claude model, a short coding task with tool calls and one compaction; it fills this spec's [to test] rows and the first captured fixtures. A feature test, not a lab; a few dollars of Bedrock spend. | no code beyond fixes |
| **P4, not v1** | AWS credentials (signing, refresh, SSO); the live model list to grey out; Codex and OpenCode on Bedrock. | each its own spec |

## 7. Edge cases and their tests

Each has a test with a stub upstream (the gateway's test base-URL hook) unless noted.

| # | Case | Behaviour | Test |
|---|---|---|---|
| 1 | No key in the Vault | 503 with "Bedrock has no usable key: add \"Bedrock API key\" in the Vault"; a spawned or moved agent waits as "Needs a key" until it exists. | the existing route-key tests, run for `bedrock` |
| 2 | Key expired, revoked or the wrong kind (a 403 for an unrecognized or expired token) | One sentence: "Bedrock refused the key; it may have expired. Replace the \"Bedrock API key\" entry in the Vault." The key value is in no log line. | stub answers 403 in AWS's shape; the answer is the sentence in the Anthropic error shape |
| 3 | Model not enabled for the account, or the key's user may not invoke it (a 403 access-denied) | "Bedrock refused <model> for this key: turn on access to it in the Bedrock console, and let the key's IAM user invoke <profile>." | stub 403 access-denied |
| 4 | Throttling (429) or the account's quota used up | The 429 and its retry hint pass through (the harness backs off), with "Bedrock throttled this request (quota)". Ergo reserves its whole output limit against the quota, which is why 4.3 caps it. | stub 429 |
| 5 | A model removed | The upstream's "invalid model identifier" becomes "<model> is no longer served here; pick another." The panel's rule for a retired model applies: migrate within the route only. | stub 400 |
| 6 | Region without the model, or the base model id used | "Amazon Ergo is served only through the global and us profiles, from the regions AWS lists; set model:bedrock_region." The gateway always sends a profile id, so the base-id error cannot come from a catalog model; a hand-edited model id gets the text. | stub 400 |
| 7 | A small `max_tokens` on Ergo | Upstream receives at least 8,192; the answer is not empty. | adapter unit test on the request body |
| 8 | Thinking off or absent on Ergo | Upstream receives `low`, never `none`. | adapter unit test |
| 9 | Earlier-turn thinking blocks, server-side tools, `tool_result` ordering | Dropped, dropped, preserved in order. | adapter unit tests |
| 10 | Streaming | Chat chunks (text, reasoning, parallel tool calls with split arguments) become valid Messages events whatever the chunking; the usage tap reads the same totals; a stream cut mid-tool-call ends the turn with an error event, never a half-valid tool call. | adapter tests over fixtures, chunked at several sizes (as `usage.rs` does) |
| 11 | Spend | Usage from an adapted answer counts at the model's price; a cap reached is a 402 before the request leaves; the `us` profile counts at +10 percent. | spend and cap tests with the stub |
| 12 | Another harness, another route's token on this route | Refused by the existing validation and token checks. | existing tests, run for `bedrock` |
| 13 | A container agent | Same path; the stub sees the key only on the upstream request; the container's environment and files hold none. | the existing container-gateway tests, run for `bedrock` |
| 14 | The panel | Bedrock is the second route row; closed it names the current model and "billed to your key"; with no key it says "key missing"; the Ergo row shows 1M context, $1.00 in / $3.00 out per million, "tools, thinking" and no "images". | frontend tests beside `AgentRuntimeDropup.routes.test.tsx` |
| 15 | The person's account, not ours | No AWS identifier, region or key location is in the code or the catalog beyond the documented defaults; every value comes from the person's Vault and settings. | review; a grep gate in the PR |

## 8. Out of scope

AWS credentials (SigV4, profiles, SSO); the live model list; Codex, OpenCode and other harnesses on Bedrock; `bedrock-mantle`; Converse and InvokeModel; Bedrock Guardrails, knowledge bases and batch inference; Anthropic's server-side tools on any Bedrock model; image input for Ergo; application inference profiles; moving an agent between OpenRouter and Bedrock automatically (the person picks, as for any route change).

## 9. Needs the operator

- **Spend:** P3's real sessions bill the Bedrock key (a few dollars) and P0's, if done first, the OpenRouter key.
- **A Bedrock API key in the Vault** for P3 (a Vault request card; nobody pastes it into a message). The IAM and account setup for our own use is not in this public spec; it goes to AgentY in a private note.
- **Approval of decisions 1 to 11**, in particular 1 (Ergo through OpenRouter first), 2 (key now, AWS credentials later) and 7 (Claude Code only).

## 10. Revisions made at build (2026-12-02)

What the build changed from the text above, and why. Everything else in the spec stands.

1. **P0 is dropped.** The operator chose the Bedrock route with its own list under OpenRouter's, and no change to OpenRouter's catalog. Decision 1 is answered "no"; Ergo arrives with the adapter (P2).
2. **`count_tokens` is answered by the gateway on the Bedrock route, for the Claude models too.** AWS's model cards list a count call as not supported on `bedrock-runtime`, and document one only on `bedrock-mantle`. Claude Code's sizing call is answered with an estimate from the request's text (an image counts for a fixed amount), with no key and no upstream request. Section 4.3 said this for Ergo alone.
3. **The Claude models, read from AWS's model cards on 2026-12-02:** `anthropic.claude-fable-5-2`, `anthropic.claude-opus-5-5`, `anthropic.claude-sonnet-5-5` and `anthropic.claude-haiku-5-5`, each with a `global.` profile and a `us.` profile, each 1M tokens of context, with tool use and image input. Their cards list the Messages API as supported on `bedrock-runtime`. The cards state no prices, so each model is counted at its family's price on the Anthropic key route (the dearest the family has charged), and the AWS pricing page is where a later price change is read. The default model of the route is Sonnet 5.5.
4. **The beta flags** (decision 10): `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS=1` is in the environment of an agent on the route. Whether Bedrock still refuses a flag stays [to test] for P3.
5. **`v1/models` is answered by the gateway** from the route's own list, in the shape a Messages harness reads, for every model of the route. The cards say nothing of a models list on Bedrock's Messages path, and Ergo's path has none; a harness that asks must not get a 404.
6. **The error words** (section 7, edges 2 to 6) are built for the Claude models in P1, from the shapes AWS documents; what Bedrock says that the words do not name goes to the harness as Bedrock said it. Each is tested with a stand-in upstream.
7. **The Connectors key pointer** (section 4.2, P1) is not in this PR. The guide's key pointers hang on an agent the guide lists (`OTHER_AGENTS`), and a route's key belongs to no agent in it; where the pointer goes is a question for the owner of Connectors. The person learns the key's label from the Vault request an agent makes, and the route's row says "key missing".
8. **The `us` profile's price** is counted at 1.1 times the listed price, in the gateway's spend count; the model panel lists the base price. The panel does not show the profile's premium yet.
9. **Ergo, built in P2** (`model_gateway/chat_adapter.rs`, the wire in `bedrock.rs`, the path in `server/model_gateway_bedrock.rs`): `amazon.ergo-1.0`, first in the route's list, 1M context, tools and thinking, no images, counted at $1.00 in, $3.00 out and $0.03 cached read per million (the global profile; `us` at 1.1 times). A model whose base name does not start `anthropic.` is reached through Chat Completions at `bedrock-runtime`'s `/openai/v1/chat/completions` with the bearer key, no header of the harness's own protocol going up. The request half follows section 4.3; the answer is translated back as it arrives (a stream), or as one body for a caller that did not ask for a stream. A tool call is handed on whole, when the model says its answer is finished (its pieces may arrive between those of another call, or under a reused index, and the harness's block order allows one open block): its arguments are one `input_json_delta`, and a call whose arguments are not whole JSON, in a stream or a whole answer, is an error and never a half call or an empty one. An error the upstream sends in its stream ends the answer as an error with its own words. An answer the gateway ends in an error still carries the usage the upstream reported (a top-level `usage` on the error event or body, which the usage meter reads), because the generation was charged; whether Claude Code tolerates that extra key is [to test] in P3. The model that is asked for decides the wire, whichever model the agent is set to, and is the model that is counted. Refusals of section 7 are the same sentences on both wires; any other error is shown with Bedrock's own message in the Anthropic error shape.
10. **What P3 settles** (still [to test]): whether Bedrock refuses a beta flag with `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS=1` set, whether Ergo's output cap of 32,768 suits the account's quota, whether Claude Code accepts a thinking block whose signature is empty, and whether chat usage reports cached tokens as the adapter reads them (`prompt_tokens_details.cached_tokens`). For DeepSeek V3.2: whether tool calls work on `bedrock-runtime`'s chat path, and whether it accepts `max_completion_tokens` (else the field must be `max_tokens`).

11. **DeepSeek V3.2, read from AWS's model card and pricing page on 2026-12-02.** `deepseek.v3.2`, last in the route's list: text only, a 164K-token context, an answer of at most 8K tokens, tool use (the card lists client-side tool calling for `bedrock-mantle` and does not say it for `bedrock-runtime`: [to test]), no reasoning field stated, so the model is listed without thinking. It is reached through Chat Completions on `bedrock-runtime`, the adapter unchanged except that the request's rules are now the model's own (`ChatRules`): an output limit held to 8,192 and no `reasoning_effort` (Ergo's floor and effort do not apply to a model that does not reason first). AWS lists it in its own region only, with no global or geographic profile, so the base name goes up as it is and the profile setting changes neither its name nor its price. It is counted at the standard on-demand price of the pricing page, $0.62 in and $1.85 out per million; no cached price is listed, so a cached token counts as an input token. **Not added, and why:** DeepSeek-R1 is served only on Invoke and Converse (no Chat Completions) and its card lists no tool use, so it cannot work as a coding agent through this route without a Converse adapter; DeepSeek-V3.1 is a legacy model (end of life 2027-03-30), the card does not settle whether its Chat Completions name is `deepseek.v3.1` or `deepseek.v3-v1:0`, and the pricing page lists it only for one region outside the US. Either can be a row later by a catalog line, once its id and price are settled.
12. **What the first real session settled (P3, 2026-12-03).** Native agents on the route, each given one short coding task with tool calls (write a function and its test, run it) and one compaction. **Ergo:** the task passed, the compaction ran (83K tokens to 5K in about 11 s) and the session answered after it; requests carrying the 32,000-token output ceiling were accepted, but no answer came near it, so the account's quota at that size is untested. **DeepSeek V3.2:** tool calls work on `bedrock-runtime`'s chat path, `max_completion_tokens` is accepted, and `Agents compact` ran. **Chat usage reports cached tokens** as the adapter reads them (`prompt_tokens_details.cached_tokens`), for both models. **Claude models:** Bedrock refused Haiku 5.5 and Sonnet 5.5 for the key with a 403 saying model access and the key's permission to invoke the model were missing; the gateway's words for it were clear. So three rows stay [to test] until a key can call a Claude model: whether Bedrock refuses a beta flag with `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS=1` set, whether Claude Code accepts a thinking block whose signature is empty, and whether an error event carries an extra top-level usage key. Ergo and DeepSeek V3.2 sent no thinking block in the session. Seen on the way and filed as tasks: a model-access 403 leaves the agent signed out, and Claude Code's own cost figure for these model ids has no price basis (the gateway's counter is right).

13. **A refusal is the route's, not a sign-in; cost and window are the catalog's (2026-12-03).** A 401 or 403 the gateway relays for a route agent is classed `route_refused`, carrying the provider's sentence: the agent stays able to take messages, a model change, a restart or a retry clears it, and an agent left signed out by an older build is cleared at its next launch. Every figure in a route agent's `result` frame is the gateway's count, including the harness's per-model `costUSD`, and a route agent no response has settled for yet shows none of the harness's. A model whose catalog window is under the 200K the harness assumes (DeepSeek V3.2, 164K) is told its own window for the harness's compaction, the frame's `modelUsage` window reads the catalog's, and the context hint is sized by it.

14. **Proposal, no build: the startup context of a route agent.** Each model call re-sends the harness's startup context (its system prompt, the tool definitions, AgentMux's own memory and instructions), about 80K tokens, which is most of a short session's tokens. *Does prompt caching on the route cover it?* Partly, and by route: the chat path reports cached tokens for both models, and the counter prices them at the catalog's cache-read price. Ergo's is a thirtieth of its input price, so the repeated prefix is cheap there. DeepSeek V3.2's equals its input price in the catalog, so a cache hit there saves time, not money as counted. The Messages path (Claude models) carries the harness's own cache markers and prices reads and writes at Anthropic's rates; it is untested until a key can call a Claude model. *Can it be trimmed?* Likely, for a route agent whose work is short: measure first what the 80K holds (system prompt, tool definitions, composed memory, skill and command lists), then try in this order: a smaller tool set for route agents (the harness defers tools it is told to defer); the memory entries composed at launch cut to those a route agent needs; the skill list left out. Each is a saving only if the measured share is large, and each changes what an agent can do, so it waits on the measurement and on the operator's choice of defaults.

15. **Hermes Agent on the route (2026-12-19).** Bedrock now serves Chat Completions to the harness that speaks it. The gateway sends such a request to Bedrock's Chat Completions path as it is, made safe for the model (`chat_request_with`: the model under the profile, an output limit within the model's rules, a reasoning effort of low, medium or high when the model takes one, the fields the model takes and no others, a stream that carries its usage), and passes the answer on unchanged through the meter. It reaches only the models that answer on that wire (Ergo, DeepSeek V3.2): nothing translates Chat Completions to Messages, so a Claude model is refused for Hermes at the catalog (`Route::reaches`) and again at the gateway, and Hermes's default on the route is the first model it can reach. A model with images in the conversation is refused for the text-only models, as for a Messages harness.

## Sources

- [Amazon Ergo-1.0 model card](https://docs.aws.amazon.com/bedrock/latest/userguide/model-card-amazon-ergo-1-0.html) and [Use Amazon Ergo-1.0 with coding tools](https://docs.aws.amazon.com/bedrock/latest/userguide/model-card-amazon-ergo-1-0-coding-tools.html)
- [Inference endpoints supported by Amazon Bedrock](https://docs.aws.amazon.com/bedrock/latest/userguide/endpoints.html), [Endpoint availability](https://docs.aws.amazon.com/bedrock/latest/userguide/models-endpoint-availability.html) and [Inference using the Anthropic Messages API](https://docs.aws.amazon.com/bedrock/latest/userguide/inference-messages-api.html)
- [Claude in Amazon Bedrock (bedrock-mantle)](https://platform.claude.com/docs/en/build-with-claude/claude-in-amazon-bedrock)
- OpenRouter's public models API and the endpoints list of `amazon/ergo-1.0`, read 2026-12-01.

Agent: Naki-2@narko
