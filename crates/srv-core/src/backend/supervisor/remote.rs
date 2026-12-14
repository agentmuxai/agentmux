// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The judge's runners that are not a CLI (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md` section 4): a
//! model on a route the person set up, asked through srv's own one-shot call (registered here by the server layer, which
//! holds the stores and the key), and a model server on this computer or the person's network, asked directly.
//!
//! The digest the judge reads is an agent's conversation, so the local runner sends it only to an address on this computer
//! or the person's own network, and never to the address of srv itself.

use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::agents::TokenCounts;
use crate::backend::model_gateway::own_endpoint;

/// The most a judge's answer may be, its reasoning included.
pub const MAX_ANSWER_TOKENS: u32 = 1024;
/// The most of a local server's answer that is read.
const MAX_BODY_BYTES: usize = 1024 * 1024;

/// What a call to a model came to: its text and what it used.
pub type Answered = Result<(String, Option<TokenCounts>), String>;

/// A call to a route's model, made by the server layer.
pub trait RouteJudges: Send + Sync {
    /// Whether the route can be asked `model` now: it is in the catalog, serves the model, and has its key.
    fn ready(&self, route: &str, model: &str) -> bool;
    /// Ask `model` on `route` for `prompt`, counted to `agent` (its id) as the route's daily caps and spend count a call.
    fn ask<'a>(&'a self, agent: &'a str, route: &'a str, model: &'a str, prompt: &'a str) -> Pin<Box<dyn Future<Output = Answered> + Send + 'a>>;
}

static ROUTES: OnceLock<Arc<dyn RouteJudges>> = OnceLock::new();

/// Register the route caller. Later calls change nothing.
pub fn set_route_judges(routes: Arc<dyn RouteJudges>) {
    let _ = ROUTES.set(routes);
}

/// The route caller, once registered.
pub fn route_judges() -> Option<&'static Arc<dyn RouteJudges>> {
    ROUTES.get()
}

/// Ask a route's model through the registered caller.
pub async fn ask_route(agent: &str, route: &str, model: &str, prompt: &str) -> Answered {
    match route_judges() {
        Some(routes) => routes.ask(agent, route, model, prompt).await,
        None => Err("no route model is available".to_string()),
    }
}

/// Run `call` for at most `timeout`, and not past `cancel`: a call that is not the CLI's has no limits of its own.
pub async fn bounded(cancel: CancellationToken, timeout: Duration, call: impl Future<Output = Answered>) -> Answered {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err("cancelled".to_string()),
        answered = tokio::time::timeout(timeout, call) => answered.unwrap_or_else(|_| Err("the model did not answer in time".to_string())),
    }
}

/// The Chat Completions request a local server is asked.
pub fn chat_request(model: &str, prompt: &str) -> Value {
    json!({
        "model": model,
        "messages": [{ "role": "user", "content": prompt }],
        "max_tokens": MAX_ANSWER_TOKENS,
        "temperature": 0,
        "stream": false,
    })
}

/// The address a Chat Completions call to the server at `base` goes to: `base` may name the server (`http://192.0.2.7:11434`),
/// its API (`.../v1`), or the call itself.
pub fn chat_url(base: &str) -> String {
    let base = base.trim().trim_end_matches('/');
    if base.ends_with("/chat/completions") {
        base.to_string()
    } else if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    }
}

/// The text and the token counts of a Chat Completions answer. A model that thinks first may put its answer after the
/// thinking, in `content`; one that returns nothing there is an error, not an empty verdict.
pub fn parse_chat_answer(body: &[u8]) -> Answered {
    let value: Value = serde_json::from_slice(body).map_err(|_| "the model server's answer could not be read".to_string())?;
    if let Some(message) = value["error"]["message"].as_str().or_else(|| value["error"].as_str()) {
        return Err(format!("the model server refused the call: {message}"));
    }
    let content = &value["choices"][0]["message"]["content"];
    let text = match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        _ => String::new(),
    };
    if text.trim().is_empty() {
        return Err("the model server answered with no text".to_string());
    }
    let number = |key: &str| value["usage"][key].as_u64().unwrap_or(0);
    let tokens = (number("prompt_tokens") + number("completion_tokens") > 0)
        .then(|| TokenCounts { input: number("prompt_tokens"), output: number("completion_tokens"), ..Default::default() });
    Ok((text, tokens))
}

/// Why the judge's conversation is not sent to the model server at `base`, or `None`. An address on this computer or the
/// person's network only, and not srv's own: a name other than `localhost` could be anywhere, so it is not used.
pub fn local_problem(base: &str, own: &[String]) -> Option<String> {
    if let Some(why) = own_endpoint::address_problem(base, own) {
        return Some(why.to_string());
    }
    let url = url::Url::parse(base.trim()).ok()?;
    let near = match url.host()? {
        url::Host::Ipv4(ip) => on_this_network(IpAddr::V4(ip)),
        url::Host::Ipv6(ip) => on_this_network(IpAddr::V6(ip)),
        url::Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
    };
    (!near).then(|| "it is not an address on this computer or your network (use its IP address)".to_string())
}

fn on_this_network(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// Ask the model server at `base` for `prompt`. Gives up when `cancel` is cancelled or `timeout` passes. No proxy and no
/// redirect is followed, and no key is sent.
pub async fn ask_local(base: &str, model: &str, prompt: &str, cancel: CancellationToken, timeout: Duration) -> Answered {
    if let Some(why) = local_problem(base, &own_endpoint::srv_addresses()) {
        return Err(format!("the local judge's address is refused: {why}"));
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|_| "the local judge could not be set up".to_string())?;
    let call = async {
        let mut response = client
            .post(chat_url(base))
            .json(&chat_request(model, prompt))
            .send()
            .await
            .map_err(|e| if e.is_timeout() { "the local model did not answer in time".to_string() } else { "the local model server could not be reached".to_string() })?;
        let status = response.status();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "the local model's answer was cut off".to_string())? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_BODY_BYTES {
                return Err("the local model's answer is too large".to_string());
            }
        }
        if !status.is_success() {
            return match parse_chat_answer(&body) {
                Err(e) if e.contains("refused") => Err(e),
                _ => Err(format!("the local model server answered HTTP {}", status.as_u16())),
            };
        }
        parse_chat_answer(&body)
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err("cancelled".to_string()),
        answered = call => answered,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_call_names_the_model_asks_for_no_stream_and_a_bounded_answer() {
        let body = chat_request("llama3.2:3b", "Is it done?");
        assert_eq!(body["model"], "llama3.2:3b");
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][0]["content"], "Is it done?");
        assert_eq!(body["stream"], false);
        assert_eq!(body["max_tokens"], MAX_ANSWER_TOKENS);
    }

    #[test]
    fn the_chat_address_is_made_from_a_server_an_api_or_the_call_itself() {
        let want = "http://192.0.2.7:11434/v1/chat/completions";
        assert_eq!(chat_url("http://192.0.2.7:11434"), want);
        assert_eq!(chat_url("http://192.0.2.7:11434/"), want);
        assert_eq!(chat_url("http://192.0.2.7:11434/v1"), want);
        assert_eq!(chat_url(" http://192.0.2.7:11434/v1/chat/completions "), want);
    }

    #[test]
    fn an_answer_is_its_text_and_its_tokens() {
        let body = br#"{"choices":[{"message":{"content":"continue | It stopped to ask. | -"}}],"usage":{"prompt_tokens":2900,"completion_tokens":21}}"#;
        let (text, tokens) = parse_chat_answer(body).unwrap();
        assert_eq!(text, "continue | It stopped to ask. | -");
        let tokens = tokens.unwrap();
        assert_eq!((tokens.input, tokens.output), (2900, 21));
        let parts = br#"{"choices":[{"message":{"content":[{"type":"text","text":"done | "},{"type":"text","text":"Tests pass. | -"}]}}]}"#;
        let (text, tokens) = parse_chat_answer(parts).unwrap();
        assert_eq!(text, "done | Tests pass. | -");
        assert!(tokens.is_none(), "no usage reported");
    }

    #[test]
    fn an_answer_with_no_text_or_an_error_is_an_error_never_an_empty_verdict() {
        assert!(parse_chat_answer(br#"{"choices":[{"message":{"content":"  "}}]}"#).unwrap_err().contains("no text"));
        assert!(parse_chat_answer(br#"{"choices":[]}"#).is_err());
        assert!(parse_chat_answer(b"not json").unwrap_err().contains("could not be read"));
        let refused = parse_chat_answer(br#"{"error":{"message":"model not found"}}"#).unwrap_err();
        assert!(refused.contains("refused") && refused.contains("model not found"));
    }

    #[test]
    fn the_conversation_goes_only_to_this_computer_or_this_network_and_never_to_srv() {
        let own = vec!["http://127.0.0.1:4000".to_string()];
        assert!(local_problem("http://127.0.0.1:11434", &own).is_none());
        assert!(local_problem("http://localhost:1234/v1", &own).is_none());
        assert!(local_problem("http://[::1]:11434", &own).is_none());
        assert!(local_problem("http://203.0.113.9:11434", &own).unwrap().contains("your network"), "a public address");
        assert!(local_problem("http://models.example.com", &own).unwrap().contains("IP address"), "a name could be anywhere");
        assert!(local_problem("http://127.0.0.1:4000", &own).unwrap().contains("own"), "srv itself");
        assert!(local_problem("http://user:pass@127.0.0.1:11434", &own).is_some(), "no credentials in an address");
        assert!(local_problem("ftp://127.0.0.1", &own).is_some());
    }

    #[test]
    fn a_private_network_address_is_near_and_a_public_one_is_not() {
        use std::net::{Ipv4Addr, Ipv6Addr};
        let v4 = |a, b, c, d| IpAddr::V4(Ipv4Addr::new(a, b, c, d));
        assert!(on_this_network(v4(10, 0, 0, 5)));
        assert!(on_this_network(v4(172, 16, 0, 5)));
        assert!(on_this_network(v4(192, 168, 1, 5)));
        assert!(on_this_network(v4(127, 0, 0, 1)));
        assert!(on_this_network(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(on_this_network(IpAddr::V6("fd00::1".parse().unwrap())), "a unique local address");
        assert!(!on_this_network(v4(8, 8, 8, 8)));
        assert!(!on_this_network(v4(203, 0, 113, 9)));
        assert!(!on_this_network(IpAddr::V6("2001:db8::1".parse().unwrap())));
        assert!(on_this_network(IpAddr::V6("::ffff:a00:1".parse().unwrap())), "an IPv4 address written as IPv6 is judged as IPv4");
    }

    #[tokio::test]
    async fn a_call_to_an_address_that_is_refused_is_never_made() {
        let err = ask_local("http://203.0.113.9:1", "m", "p", CancellationToken::new(), Duration::from_secs(1)).await.unwrap_err();
        assert!(err.contains("refused"), "{err}");
    }

    #[tokio::test]
    async fn a_call_is_bounded_by_its_time_and_by_a_newer_request() {
        let ok = bounded(CancellationToken::new(), Duration::from_secs(5), async { Ok(("done | fine | -".to_string(), None)) }).await;
        assert_eq!(ok.unwrap().0, "done | fine | -");
        let slow = bounded(CancellationToken::new(), Duration::from_millis(20), std::future::pending::<Answered>()).await;
        assert!(slow.unwrap_err().contains("in time"));
        let cancel = CancellationToken::new();
        cancel.cancel();
        let cut = bounded(cancel, Duration::from_secs(5), std::future::pending::<Answered>()).await;
        assert_eq!(cut.unwrap_err(), "cancelled");
    }

    #[tokio::test]
    async fn with_no_route_caller_registered_a_route_model_is_not_asked() {
        assert!(ask_route("agent", "route", "model", "prompt").await.unwrap_err().contains("no route model"));
    }

    #[tokio::test]
    async fn a_cancelled_call_ends_at_once() {
        let cancel = CancellationToken::new();
        cancel.cancel();
        let err = ask_local("http://127.0.0.1:9", "m", "p", cancel, Duration::from_secs(30)).await.unwrap_err();
        assert_eq!(err, "cancelled");
    }
}
