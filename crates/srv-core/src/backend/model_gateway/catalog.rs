// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The routes AgentMux ships. A route's address is fixed here and never read from an agent's request.
//!
//! The model list and prices were read from OpenRouter's public models API on 2026-11-06, and the GLM, Qwen
//! and Kimi models on 2026-11-08. The GLM and Kimi models are served by many providers whose prices differ
//! several times over, so each is counted at the median price of the providers that take tool calls, not the cheapest one
//! the API lists first: the daily cap would otherwise run behind the bill. They are
//! the values the gateway counts spend with, so a price that moves upstream is a change here.

/// One model a route serves. Prices are US dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    pub context: u32,
    pub tools: bool,
    pub thinking: bool,
    pub images: bool,
    pub price_in: f64,
    pub price_out: f64,
    pub price_cache_read: f64,
}

/// The context a route agent works in before it compacts, in tokens. A long window is a capability, not a
/// reason to re-read a million tokens on every turn: each turn pays for the whole context at the route's price
/// (SPEC_ROUTE_AGENT_BRAKES_2026_11_10.md section 4, D2).
pub const COMPACT_BUDGET: u32 = 300_000;

/// The window Claude Code assumes for a model id it does not know, and compacts against: a model with a smaller one is
/// compacted too late by it.
pub const CLI_DEFAULT_WINDOW: u32 = 200_000;

impl Model {
    /// Whether the route serves it at no price (OpenRouter's `:free` variants): the person pays nothing, and the provider
    /// caps how many requests a day and a minute it takes ([`super::free_limit`]). Such a model is shown in the picker's
    /// Free group.
    pub fn is_free(&self) -> bool {
        self.price_in == 0.0 && self.price_out == 0.0
    }

    /// Where the harness should start compacting, or `None` for a model whose window is already within the budget and
    /// no smaller than the one the harness assumes. A window below that (DeepSeek V3.2's 164K) is told to it as it is.
    pub fn compact_budget(&self) -> Option<u32> {
        if self.context > COMPACT_BUDGET {
            Some(COMPACT_BUDGET)
        } else {
            (self.context < CLI_DEFAULT_WINDOW).then_some(self.context)
        }
    }
}

/// The context window the catalog gives the model the gateway serves under `id` (a `[1m]` mark is not part of it), for the
/// harness's model ids: the model of any route, never the key route's own families.
pub fn window_of_model(id: &str) -> Option<u64> {
    let id = id.trim().trim_end_matches("[1m]");
    ROUTES.iter().flat_map(|r| r.models.iter()).find(|m| m.id == id).map(|m| u64::from(m.context))
}

/// The wire protocol a harness speaks to the gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// Anthropic's Messages API.
    Messages,
    /// OpenAI's Chat Completions API.
    ChatCompletions,
    /// OpenAI's Responses API.
    Responses,
}

/// The harnesses AgentMux can point at a route, and the protocol each speaks. A harness is here once its spawn is given
/// the gateway's address ([`super::launch`]).
const HARNESSES: &[(&str, Protocol)] = &[
    ("claude", Protocol::Messages),
    ("codex", Protocol::Responses),
    ("grok", Protocol::Messages),
    ("opencode", Protocol::Messages),
    ("pi", Protocol::Messages),
    ("hermes", Protocol::ChatCompletions),
];

/// A way to reach models for the harnesses that speak one of its protocols.
#[derive(Debug, Clone, Copy)]
pub struct Route {
    pub id: &'static str,
    pub label: &'static str,
    /// The protocols it serves; they decide the paths the gateway forwards.
    pub protocols: &'static [Protocol],
    /// Where the gateway forwards to, with no trailing slash.
    pub base_url: &'static str,
    /// The start of the label of the Vault `api-key` entry that holds the route's key.
    pub key_label: &'static str,
    pub models: &'static [Model],
    pub default_model: &'static str,
}

const OPENROUTER_MODELS: &[Model] = &[
    Model {
        id: "deepseek/deepseek-v4.1-flash-1017",
        label: "DeepSeek V4.1 Flash",
        context: 1_048_576,
        tools: true,
        thinking: true,
        images: true,
        price_in: 0.15,
        price_out: 0.60,
        price_cache_read: 0.003,
    },
    Model {
        id: "deepseek/deepseek-v4-pro-0813",
        label: "DeepSeek V4 Pro",
        context: 1_048_576,
        tools: true,
        thinking: true,
        images: false,
        price_in: 0.1165,
        price_out: 4.66,
        price_cache_read: 0.111,
    },
    Model {
        id: "z-ai/glm-5.3",
        label: "GLM 5.3",
        context: 1_048_576,
        tools: true,
        thinking: true,
        images: false,
        price_in: 1.0,
        price_out: 4.2,
        price_cache_read: 0.169,
    },
    Model {
        id: "qwen/qwen3.8-max-0902",
        label: "Qwen3.8 Max",
        context: 1_000_000,
        tools: true,
        thinking: true,
        images: true,
        price_in: 2.0,
        price_out: 6.0,
        price_cache_read: 0.25,
    },
    Model {
        id: "moonshotai/kimi-k3",
        label: "Kimi K3",
        context: 1_048_576,
        tools: true,
        thinking: true,
        images: true,
        price_in: 1.95,
        price_out: 15.0,
        price_cache_read: 0.285,
    },
    Model {
        id: "moonshotai/kimi-k3.1-pro",
        label: "Kimi K3.1 Pro",
        context: 1_048_576,
        tools: true,
        thinking: true,
        images: true,
        price_in: 2.0,
        price_out: 10.0,
        price_cache_read: 0.2,
    },
    // Muse Ember 1.1 ended its free period on OpenRouter: the `:free` slug answers 400 and names this one. Read from the
    // models API on 2026-12-17.
    Model {
        id: "meta/muse-ember-1.1",
        label: "Muse Ember 1.1",
        context: 1_048_576,
        tools: true,
        thinking: true,
        images: true,
        price_in: 0.07,
        price_out: 0.35,
        price_cache_read: 0.002,
    },
    // The free group: OpenRouter's `:free` variants, read from its public models API on 2026-12-09, each run once through the
    // harness (a read, an edit and a shell command) the same day. Each is counted at no price, so it never moves an agent's or
    // the route's daily cap. The two Gemma 4 free models are listed upstream but answered `unrecognized_model` to that run, so
    // they are not here.
    Model {
        id: "nvidia/nemotron-3-ultra-550b-a55b:free",
        label: "Nemotron 3 Ultra (free)",
        context: 1_000_000,
        tools: true,
        thinking: true,
        images: false,
        price_in: 0.0,
        price_out: 0.0,
        price_cache_read: 0.0,
    },
    Model {
        id: "nvidia/nemotron-3.5-super-vl:free",
        label: "Nemotron 3.5 Super VL (free)",
        context: 1_000_000,
        tools: true,
        thinking: true,
        images: true,
        price_in: 0.0,
        price_out: 0.0,
        price_cache_read: 0.0,
    },
    Model {
        id: "recursive/flint-v1.1:free",
        label: "Flint 1.1 (free)",
        context: 262_144,
        tools: true,
        thinking: true,
        images: false,
        price_in: 0.0,
        price_out: 0.0,
        price_cache_read: 0.0,
    },
    Model {
        id: "nvidia/nemotron-3.5-lightning:free",
        label: "Nemotron 3.5 Lightning (free)",
        context: 1_000_000,
        tools: true,
        thinking: true,
        images: false,
        price_in: 0.0,
        price_out: 0.0,
        price_cache_read: 0.0,
    },
];

/// The models Bedrock serves, by their base names: the gateway asks for each under the person's profile (`global.` or `us.`,
/// [`super::bedrock`]). The Claude models answer on Bedrock's own Messages path. AWS's model cards list a 1M-token context, tool
/// use and image input for each, and no prices; each is counted at its family's price on the key route, which is the dearest the
/// family has charged, so the count errs early, never late. Amazon Ergo does not speak Messages: the gateway translates for it
/// ([`super::chat_adapter`]); its card lists a 1M-token context, text only, and the prices of its global profile. DeepSeek V3.2
/// is the same: text only, a 164K-token context, an answer of at most 8K tokens, served in its own region with no profile, at
/// the standard on-demand price of AWS's pricing page (no cached price is listed, so a cached token counts as an input token).
/// Read from the model cards on 2026-12-02; Opus 5.6 and Sonnet 5.6 (ids `global.anthropic.claude-opus-5-6` and
/// `global.anthropic.claude-sonnet-5-6`, checked against Anthropic's models overview on 2026-12-21) are counted at the same
/// price as their 5.5 entries above.
const BEDROCK_MODELS: &[Model] = &[
    Model { id: "amazon.ergo-1.0", label: "Amazon Ergo", context: 1_000_000, tools: true, thinking: true, images: false, price_in: 1.0, price_out: 3.0, price_cache_read: 0.03 },
    Model { id: "anthropic.claude-fable-5-2", label: "Claude Fable 5.2", context: 1_000_000, tools: true, thinking: true, images: true, price_in: 10.0, price_out: 50.0, price_cache_read: 0.25 },
    Model { id: "anthropic.claude-opus-5-6", label: "Claude Opus 5.6", context: 1_000_000, tools: true, thinking: true, images: true, price_in: 5.0, price_out: 25.0, price_cache_read: 0.5 },
    Model { id: "anthropic.claude-sonnet-5-6", label: "Claude Sonnet 5.6", context: 1_000_000, tools: true, thinking: true, images: true, price_in: 3.0, price_out: 15.0, price_cache_read: 0.3 },
    Model { id: "anthropic.claude-opus-5-5", label: "Claude Opus 5.5", context: 1_000_000, tools: true, thinking: true, images: true, price_in: 5.0, price_out: 25.0, price_cache_read: 0.5 },
    Model { id: "anthropic.claude-sonnet-5-5", label: "Claude Sonnet 5.5", context: 1_000_000, tools: true, thinking: true, images: true, price_in: 3.0, price_out: 15.0, price_cache_read: 0.3 },
    Model { id: "anthropic.claude-haiku-5-5", label: "Claude Haiku 5.5", context: 1_000_000, tools: true, thinking: true, images: true, price_in: 1.0, price_out: 5.0, price_cache_read: 0.1 },
    Model { id: "deepseek.v3.2", label: "DeepSeek V3.2", context: 164_000, tools: true, thinking: false, images: false, price_in: 0.62, price_out: 1.85, price_cache_read: 0.62 },
];

/// Bedrock models that srv calls itself, one request at a time, and that no agent is set to: they are in no menu. OpenAI's
/// gpt-oss-120b answers in its own region with no profile, on Chat Completions; its card lists a 128K-token context and text
/// only, and AWS's price list its price in US East (N. Virginia), with no cached price. Read on 2026-12-10.
const BEDROCK_CALL_MODELS: &[Model] = &[
    Model { id: "openai.gpt-oss-120b-1:0", label: "gpt-oss-120b", context: 128_000, tools: false, thinking: true, images: false, price_in: 0.15, price_out: 0.6, price_cache_read: 0.15 },
];

/// The routes, in the order the model panel lists them: OpenRouter, then Bedrock under it.
///
/// Google Antigravity's models are never listed here, nor its sign-in used for a route: Google's terms forbid using it as
/// a model proxy for another harness's agent loop. Antigravity CLI runs only as its own agent.
pub const ROUTES: &[Route] = &[
    Route {
        id: "openrouter",
        label: "OpenRouter",
        protocols: &[Protocol::Messages, Protocol::ChatCompletions, Protocol::Responses],
        base_url: "https://openrouter.ai/api",
        key_label: "OpenRouter API key",
        models: OPENROUTER_MODELS,
        default_model: "deepseek/deepseek-v4.1-flash-1017",
    },
    Route {
        id: super::bedrock::ROUTE_ID,
        label: "Bedrock",
        protocols: &[Protocol::Messages, Protocol::ChatCompletions],
        // The region is the person's setting (`model:bedrock_region`): `{region}` is filled at each request.
        base_url: "https://bedrock-runtime.{region}.amazonaws.com/anthropic",
        key_label: "Bedrock API key",
        models: BEDROCK_MODELS,
        default_model: "anthropic.claude-sonnet-5-6",
    },
];

/// The route with this id.
pub fn route(id: &str) -> Option<&'static Route> {
    ROUTES.iter().find(|r| r.id == id)
}

/// The id of the gateway route that carries an agent's own Anthropic API key (an account of Connectors > Accounts).
/// It is not in [`ROUTES`]: an agent is never *set* to it as a model route, it is bound to a key account, and the key
/// is read from that account at each request.
pub const KEY_ROUTE_ID: &str = "anthropic";

/// What each Claude model costs on an Anthropic API key, in USD per million tokens (input, output, cache read), one row per
/// published model: https://platform.claude.com/docs/en/about-claude/pricing, read 2026-12-24. A cache write is a multiple of
/// the input price ([`key_route_cost`]). A model that is not listed is [`UNKNOWN_PRICE`]: add its row, never let it take
/// another model's.
const KEY_ROUTE_PRICES: &[Model] = &[
    key_price("fable-5-2", "Fable 5.2", 8.0, 40.0, 0.2),
    key_price("fable-5-1", "Fable 5.1", 10.0, 50.0, 0.25),
    key_price("fable-5", "Fable 5", 10.0, 50.0, 1.0),
    key_price("mythos-5-2", "Mythos 5.2", 8.0, 40.0, 0.2),
    key_price("mythos-5-1", "Mythos 5.1", 10.0, 50.0, 0.25),
    key_price("mythos-5", "Mythos 5", 10.0, 50.0, 1.0),
    key_price("opus-5-6", "Opus 5.6", 4.0, 20.0, 0.2),
    key_price("opus-5-5", "Opus 5.5", 4.0, 20.0, 0.2),
    key_price("opus-5", "Opus 5", 5.0, 25.0, 0.5),
    key_price("opus-4-8", "Opus 4.8", 5.0, 25.0, 0.5),
    key_price("opus-4-7", "Opus 4.7", 5.0, 25.0, 0.5),
    key_price("opus-4-6", "Opus 4.6", 5.0, 25.0, 0.5),
    key_price("opus-4-5", "Opus 4.5", 5.0, 25.0, 0.5),
    key_price("opus-4-1", "Opus 4.1", 15.0, 75.0, 1.5),
    key_price("opus-4", "Opus 4", 15.0, 75.0, 1.5),
    key_price("sonnet-5-6", "Sonnet 5.6", 2.0, 10.0, 0.1),
    key_price("sonnet-5-5", "Sonnet 5.5", 2.0, 10.0, 0.1),
    key_price("sonnet-5", "Sonnet 5", 2.0, 10.0, 0.2),
    key_price("sonnet-4-6", "Sonnet 4.6", 3.0, 15.0, 0.3),
    key_price("sonnet-4-5", "Sonnet 4.5", 3.0, 15.0, 0.3),
    key_price("sonnet-4", "Sonnet 4", 3.0, 15.0, 0.3),
    key_price(HAIKU_5_5, "Haiku 5.5", 0.1, 0.5, 0.01),
    key_price("haiku-4-5", "Haiku 4.5", 1.0, 5.0, 0.1),
];

const fn key_price(id: &'static str, label: &'static str, price_in: f64, price_out: f64, price_cache_read: f64) -> Model {
    Model { id, label, context: 1_000_000, tools: true, thinking: true, images: true, price_in, price_out, price_cache_read }
}

/// A model with no published price here, and it says so. A spend cap still has to count it, so it is counted at the highest
/// rates of any model Anthropic's API still serves: a cap errs early, never late.
const UNKNOWN_PRICE: Model = key_price("unknown", "Unknown model", 10.0, 50.0, 1.0);

/// Haiku 5.5 is priced by prompt length: a request whose input, cache reads and writes included, is over 100,000 tokens pays
/// the higher rates.
const HAIKU_5_5: &str = "haiku-5-5";
const HAIKU_5_5_LONG_PROMPT: u64 = 100_000;
const HAIKU_5_5_LONG: Model = key_price(HAIKU_5_5, "Haiku 5.5", 0.5, 2.5, 0.05);

const KEY_ROUTE: Route = Route {
    id: KEY_ROUTE_ID,
    label: "Anthropic API key",
    protocols: &[Protocol::Messages],
    base_url: "https://api.anthropic.com",
    key_label: "",
    models: KEY_ROUTE_PRICES,
    default_model: "opus-5-6",
};

/// The route a request may name at the gateway: a model route, or the key route.
pub fn gateway_route(id: &str) -> Option<&'static Route> {
    route(id).or((id == KEY_ROUTE_ID).then_some(&KEY_ROUTE))
}

/// Anthropic charges a five-minute cache write 1.25 times the input price and a one-hour write 2 times.
const CACHE_WRITE_5M: f64 = 1.25;
const CACHE_WRITE_1H: f64 = 2.0;

/// Whether `model` is an Anthropic model counted by Anthropic's rules: one of the key route's, or a Claude model on Bedrock
/// (its base name starts with `anthropic.`).
fn is_anthropic_priced(model: &Model) -> bool {
    KEY_ROUTE_PRICES.iter().any(|m| m.id == model.id) || model.id == UNKNOWN_PRICE.id || model.id.starts_with("anthropic.")
}

/// Whether a response on `route` that carries no provider charge is counted at Anthropic's cache-write rates
/// ([`key_route_cost`]): the key route, and Bedrock, which reports no charge either.
pub fn counts_like_key_route(route: &str) -> bool {
    route == KEY_ROUTE_ID || route == super::bedrock::ROUTE_ID
}

/// What a million tokens written to the prompt cache cost on `model` when it is not known which kind they were: the
/// input price, except on the key route and Bedrock's Claude models, where it is the dearest rate.
pub fn cache_write_price(model: &Model) -> f64 {
    if is_anthropic_priced(model) { model.price_in * CACHE_WRITE_1H } else { model.price_in }
}

/// The cost of one response on the key route. A cache write counts at its real rate when the usage report separates the
/// five-minute and one-hour writes (`cache_split`), else at the dearest rate for all of it.
pub fn key_route_cost(model: &Model, tokens: &crate::agents::types::TokenCounts, cache_split: Option<(u64, u64)>) -> f64 {
    let model = rates_for(model, tokens.input + tokens.cache_creation + tokens.cache_read);
    let per_m = |n: u64, price: f64| n as f64 * price / 1_000_000.0;
    let writes = match cache_split {
        Some((five_min, one_hour)) => per_m(five_min, model.price_in * CACHE_WRITE_5M) + per_m(one_hour, model.price_in * CACHE_WRITE_1H),
        None => per_m(tokens.cache_creation, cache_write_price(model)),
    };
    per_m(tokens.input, model.price_in) + writes + per_m(tokens.cache_read, model.price_cache_read) + per_m(tokens.output, model.price_out)
}

/// The price of the model a request names on the key route: its own row, else [`UNKNOWN_PRICE`]. The name may carry the
/// `claude-` prefix, a dated release (`-20251001`) and `[1m]`; a bare family alias (`opus`) names no one model.
pub fn key_route_price(model: &str) -> &'static Model {
    let name = model.to_ascii_lowercase();
    let name = name.strip_suffix("[1m]").unwrap_or(&name);
    let name = name.strip_prefix("claude-").unwrap_or(name);
    let id = match name.rsplit_once('-') {
        Some((release, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => release,
        _ => name,
    };
    KEY_ROUTE_PRICES.iter().find(|m| m.id == id).unwrap_or(&UNKNOWN_PRICE)
}

/// `model`'s rates for a request with `prompt_tokens` of input, which only Haiku 5.5 is priced by.
pub fn rates_for(model: &Model, prompt_tokens: u64) -> &Model {
    if model.id == HAIKU_5_5 && prompt_tokens > HAIKU_5_5_LONG_PROMPT {
        &HAIKU_5_5_LONG
    } else {
        model
    }
}

/// A test's stand-in upstream, in place of the route's own address.
#[cfg(any(test, feature = "test-support"))]
pub static TEST_BASE_URL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

impl Route {
    /// The harnesses that can run on it.
    pub fn harnesses(&self) -> Vec<&'static str> {
        HARNESSES.iter().filter(|(_, p)| self.protocols.contains(p)).map(|(h, _)| *h).collect()
    }

    /// Whether `harness` can run on it.
    pub fn serves(&self, harness: &str) -> bool {
        self.harnesses().contains(&harness)
    }

    /// Whether `harness` can be given `model` on it. A harness that speaks Messages can use every model: Bedrock's Claude models
    /// answer on its Messages path and the gateway translates for the others ([`super::chat_adapter`]). A harness that speaks Chat
    /// Completions (Hermes) is sent to the models that answer on that wire, since nothing translates from Chat to Messages.
    pub fn reaches(&self, harness: &str, model: &Model) -> bool {
        let chat_harness = HARNESSES.iter().any(|(h, p)| *h == harness && *p == Protocol::ChatCompletions);
        !(chat_harness && self.id == super::bedrock::ROUTE_ID && super::bedrock::wire_of(model) != super::bedrock::Wire::Chat)
    }

    /// The models `harness` can be given on it, in the route's order.
    pub fn models_for<'a>(&'a self, harness: &'a str) -> impl Iterator<Item = &'static Model> + 'a {
        self.models.iter().filter(move |m| self.reaches(harness, m))
    }

    /// The model `harness` gets when it names none: the route's default where it reaches it, else the first it does.
    pub fn default_for(&self, harness: &str) -> &'static str {
        self.model(self.default_model)
            .filter(|m| self.reaches(harness, m))
            .or_else(|| self.models_for(harness).next())
            .map_or(self.default_model, |m| m.id)
    }

    /// Where the gateway forwards to: the route's own address, fixed in this file, with the person's region where the address
    /// has one (`region` is a validated name, [`super::bedrock::region`]).
    pub fn base_in(&self, region: &str) -> String {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(url) = TEST_BASE_URL.lock().unwrap().clone() {
            return url;
        }
        self.base_url.replace("{region}", region)
    }

    /// Whether the route's key goes upstream as `x-api-key` (the key route, and Bedrock's Messages path), and not as a bearer.
    pub fn key_in_x_api_key(&self) -> bool {
        self.id == KEY_ROUTE_ID || self.id == super::bedrock::ROUTE_ID
    }

    /// A model for a call srv makes itself: one the route serves agents, or one only such calls use.
    pub fn call_model(&self, id: &str) -> Option<&'static Model> {
        let only_calls = (self.id == super::bedrock::ROUTE_ID).then_some(BEDROCK_CALL_MODELS);
        self.model(id).or_else(|| only_calls?.iter().find(|m| m.id == id.trim()))
    }

    pub fn model(&self, id: &str) -> Option<&'static Model> {
        let id = id.trim().trim_end_matches("[1m]");
        self.models.iter().find(|m| m.id == id)
    }
}

/// The one validation spawn, create, update and the form share: the route must exist and serve the
/// harness, and the model must be one the route serves (empty means the route's default).
pub fn validate(harness: &str, route_id: &str, model: &str) -> Result<(&'static Route, &'static Model), String> {
    let route = route(route_id).ok_or_else(|| {
        let known: Vec<&str> = ROUTES.iter().map(|r| r.id).collect();
        format!("unknown model route {route_id:?}; the routes are {}", known.join(", "))
    })?;
    if !route.serves(harness) {
        return Err(format!("route {} does not serve {harness} (it serves {})", route.id, route.harnesses().join(", ")));
    }
    let wanted = if model.trim().is_empty() { route.default_for(harness) } else { model };
    let model = route.model(wanted).filter(|m| route.reaches(harness, m)).ok_or_else(|| {
        let known: Vec<&str> = route.models_for(harness).map(|m| m.id).collect();
        format!("route {} does not serve {wanted:?}; it serves {}", route.id, known.join(", "))
    })?;
    Ok((route, model))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_model_of_every_route_is_one_it_serves() {
        for r in ROUTES {
            assert!(r.model(r.default_model).is_some(), "{}", r.id);
        }
    }

    #[test]
    fn a_million_cache_reads_of_fable_5_on_the_key_route_cost_a_dollar() {
        let tokens = crate::agents::types::TokenCounts { cache_read: 1_000_000, ..Default::default() };
        let cost = key_route_cost(key_route_price("claude-fable-5"), &tokens, None);
        assert!((cost - 1.0).abs() < 1e-9, "{cost}");
    }

    #[test]
    fn validation_names_what_is_wrong() {
        assert!(validate("claude", "openrouter", "").is_ok());
        assert!(validate("claude", "openrouter", "deepseek/deepseek-v4-pro-0813[1m]").is_ok());
        assert!(validate("claude", "nowhere", "").unwrap_err().contains("openrouter"));
        assert!(validate("gemini", "openrouter", "").unwrap_err().contains("serves claude"));
        assert!(validate("claude", "openrouter", "gpt-5").unwrap_err().contains("deepseek/deepseek-v4.1-flash-1017"));
    }

    #[test]
    fn every_model_is_listed_once_and_counted_at_a_real_price() {
        for r in ROUTES {
            for (i, m) in r.models.iter().enumerate() {
                assert!(r.models[i + 1..].iter().all(|o| o.id != m.id), "{} is listed twice", m.id);
                assert!(m.tools, "{} cannot call tools, so no harness can use it", m.id);
                if m.is_free() {
                    assert!(m.id.ends_with(":free") && m.price_cache_read == 0.0, "{} is counted at no price but is not a free variant", m.id);
                } else {
                    assert!(m.price_in > 0.0 && m.price_out > 0.0 && m.price_cache_read > 0.0, "{}", m.id);
                }
                assert!(m.price_cache_read <= m.price_in, "{} reads its cache above its input price", m.id);
            }
        }
    }

    #[test]
    fn the_free_group_is_only_free_variants_and_is_counted_at_no_price() {
        let free: Vec<&Model> = route("openrouter").unwrap().models.iter().filter(|m| m.is_free()).collect();
        assert!(!free.is_empty());
        assert!(route("openrouter").unwrap().models.iter().filter(|m| m.id.ends_with(":free")).all(|m| m.is_free()), "a :free id has a price");
        let used = crate::agents::types::TokenCounts { input: 1_000_000, output: 1_000_000, cache_read: 1_000_000, cache_creation: 1_000_000, ..Default::default() };
        for m in free {
            assert_eq!(super::super::spend::cost(m, &used), 0.0, "{} costs nothing", m.id);
            assert_eq!(cache_write_price(m), 0.0, "{}", m.id);
        }
        assert!(!route("openrouter").unwrap().model("deepseek/deepseek-v4.1-flash-1017").unwrap().is_free());
    }

    #[test]
    fn muse_ember_is_served_under_its_paid_slug_only() {
        let or = route("openrouter").unwrap();
        let m = or.model("meta/muse-ember-1.1").expect("the paid slug is served");
        assert!(!m.is_free() && m.tools && m.context == 1_048_576);
        assert_eq!((m.price_in, m.price_out, m.price_cache_read), (0.07, 0.35, 0.002));
        assert!(or.model("meta/muse-ember-1.1:free").is_none(), "the :free slug answers 400 upstream");
    }

    /// The app's Free tag on an agent type reads this file (`defaults/free-routes.ts`): it names the harnesses that reach a
    /// free model and the free models, as the catalog has them.
    #[test]
    fn the_apps_list_of_free_models_matches_the_catalog() {
        let file = include_str!("../../../../../frontend/app/view/agent/defaults/free-route-models.json");
        let app: serde_json::Value = serde_json::from_str(file).unwrap();
        let with_free: Vec<&Route> = ROUTES.iter().filter(|r| r.models.iter().any(Model::is_free)).collect();
        assert_eq!(with_free.len(), 1, "the file names one route with free models");
        assert_eq!(app["route"], with_free[0].label);
        assert_eq!(app["keyLabel"], with_free[0].key_label);
        assert_eq!(app["harnesses"], serde_json::json!(with_free[0].harnesses()));
        let free: Vec<&str> = with_free[0].models.iter().filter(|m| m.is_free()).map(|m| m.label.trim_end_matches(" (free)")).collect();
        assert_eq!(app["models"], serde_json::json!(free));
    }

    #[test]
    fn the_bake_off_models_are_served() {
        for id in ["z-ai/glm-5.3", "qwen/qwen3.8-max-0902", "moonshotai/kimi-k3", "moonshotai/kimi-k3.1-pro"] {
            assert!(validate("claude", "openrouter", id).is_ok(), "{id}");
        }
    }
}
