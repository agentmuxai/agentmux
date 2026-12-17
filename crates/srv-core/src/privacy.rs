// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The privacy level of a provider, a model route or an agent (`docs/specs/SPEC_PRIVACY_LEVEL_PER_PROVIDER_2026_12_15.md`
//! section 3). [`privacy_of`] is the one function that answers it and the only code that reads the default table and
//! the person's overrides; everything else (Dreams, the startup context, the card, the notices) calls it.
//!
//! - **Levels** are ordered, so `a.min(b)` is the stricter: [`Privacy::Limited`] < [`Privacy::Trusted`] <
//!   [`Privacy::Private`].
//! - **Overrides** are app settings: `model:privacy:<route id>` and `provider:privacy:<provider id>`, holding
//!   `private`, `trusted` or `limited`. Anything else is ignored, and the default table answers.
//! - **Defaults are conservative:** a provider or route that the table does not name is `Limited`.
//! - **An agent's level is the lower** of its provider's and its route's.

use serde_json::Value;
use std::collections::HashMap;

/// The prefix of the app setting a route's level is kept under; the route id follows.
pub const ROUTE_SETTING: &str = "model:privacy:";
/// The prefix of the app setting a provider's level is kept under; the provider id follows.
pub const PROVIDER_SETTING: &str = "provider:privacy:";

/// How far a provider or route is trusted with a person's material. Ordered from the strictest to the most open to
/// trust, so `min` of two is the stricter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Privacy {
    /// A provider or route the person trusts less, or does not control, including one that passes the request on to a
    /// host the person did not name.
    Limited,
    /// A vendor the person has chosen to give their work to (the vendor's own CLI login).
    Trusted,
    /// The material stays on a cloud account or a machine the person owns.
    Private,
}

impl Privacy {
    /// The name the setting and the wire use.
    pub fn as_str(self) -> &'static str {
        match self {
            Privacy::Limited => "limited",
            Privacy::Trusted => "trusted",
            Privacy::Private => "private",
        }
    }

    /// A level as written in a setting; `None` for anything that is not one of the three names.
    pub fn parse(value: &Value) -> Option<Privacy> {
        match value.as_str()?.trim().to_ascii_lowercase().as_str() {
            "limited" => Some(Privacy::Limited),
            "trusted" => Some(Privacy::Trusted),
            "private" => Some(Privacy::Private),
            _ => None,
        }
    }
}

/// What a level is asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject<'a> {
    /// A model route, by its catalog id (`openrouter`, `bedrock`, `anthropic`, `own`).
    Route(&'a str),
    /// A harness or CLI login, by its provider id (`claude`, `codex`, `dsh`, ...).
    Provider(&'a str),
    /// An agent: its provider and, when it runs on a model route, that route. The result is the lower of the two.
    Agent { provider: &'a str, route: Option<&'a str> },
}

/// Harnesses that bring no vendor of their own: where the material goes is the route's choice. On a route they add
/// nothing to the route's level (unless the person set one for the harness); asked on their own, or with no route,
/// where the material goes is not known and the level is `Limited`.
const ROUTE_AGNOSTIC: &[&str] = &["pi", "opencode", "hermes"];

/// The default level of a model route. A route not named here is `Limited`.
fn route_default(id: &str) -> Privacy {
    match id {
        // The person's own cloud account, or a model server on their own machine or network.
        "bedrock" | "own" => Privacy::Private,
        // The vendor's own API, under its commercial terms.
        "anthropic" => Privacy::Trusted,
        // "openrouter" passes the request on to a host the person did not name, free and paid models alike.
        _ => Privacy::Limited,
    }
}

/// The default level of a provider. A provider not named here is `Limited`.
fn provider_default(id: &str) -> Privacy {
    match id {
        "claude" | "codex" => Privacy::Trusted,
        // "dsh", "grok", "muse", "gemini", "agy" (a personal Google sign-in), the route-agnostic harnesses asked on
        // their own (where the material goes is not known), and anything else.
        _ => Privacy::Limited,
    }
}

fn level_from(settings: &HashMap<String, Value>, prefix: &str, id: &str, default: fn(&str) -> Privacy) -> Privacy {
    settings
        .get(&format!("{prefix}{id}"))
        .and_then(Privacy::parse)
        .unwrap_or_else(|| default(id))
}

/// The privacy level of `subject`, from the person's overrides in `settings` and the default table.
pub fn privacy_of(settings: &HashMap<String, Value>, subject: Subject<'_>) -> Privacy {
    match subject {
        Subject::Route(id) => level_from(settings, ROUTE_SETTING, id, route_default),
        Subject::Provider(id) => level_from(settings, PROVIDER_SETTING, id, provider_default),
        Subject::Agent { provider, route } => {
            let provider_level = privacy_of(settings, Subject::Provider(provider));
            let Some(route) = route else { return provider_level };
            let route_level = privacy_of(settings, Subject::Route(route));
            if ROUTE_AGNOSTIC.contains(&provider) {
                // On a route the harness adds nothing of its own, unless the person set a level for it.
                let own = settings.get(&format!("{PROVIDER_SETTING}{provider}")).and_then(Privacy::parse);
                own.unwrap_or(Privacy::Private).min(route_level)
            } else {
                provider_level.min(route_level)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn none() -> HashMap<String, Value> {
        HashMap::new()
    }

    fn set(pairs: &[(&str, &str)]) -> HashMap<String, Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
    }

    /// Every `model:privacy:` and `provider:privacy:` entry in the settings schema, as (name, default).
    fn schema_entries(value: &Value, out: &mut Vec<(String, String)>) {
        let Value::Object(map) = value else { return };
        for (name, entry) in map {
            if name.starts_with(ROUTE_SETTING) || name.starts_with(PROVIDER_SETTING) {
                out.push((name.clone(), entry["default"].as_str().unwrap_or_default().to_string()));
            } else {
                schema_entries(entry, out);
            }
        }
    }

    #[test]
    fn the_settings_schema_defaults_are_the_default_table() {
        let schema: Value = serde_json::from_str(include_str!("../../../schema/settings.json")).unwrap();
        let mut entries = Vec::new();
        schema_entries(&schema, &mut entries);
        assert_eq!(entries.len(), 15, "four routes and eleven harnesses");
        for (name, default) in entries {
            let subject = match name.strip_prefix(ROUTE_SETTING) {
                Some(route) => Subject::Route(route),
                None => Subject::Provider(name.strip_prefix(PROVIDER_SETTING).unwrap()),
            };
            assert_eq!(privacy_of(&none(), subject).as_str(), default, "{name}");
        }
    }

    /// The cases `frontend/app/view/agent/privacy-level.test.ts` also reads: the card's mirror of this function gives
    /// the same answers.
    #[test]
    fn the_shared_cases_give_the_expected_levels() {
        let cases: Vec<Value> = serde_json::from_str(include_str!("privacy_cases.json")).unwrap();
        assert!(cases.len() > 20);
        for case in cases {
            let settings: HashMap<String, Value> = case["settings"].as_object().unwrap().clone().into_iter().collect();
            let provider = case["provider"].as_str().unwrap();
            let route = case["route"].as_str();
            let level = privacy_of(&settings, Subject::Agent { provider, route });
            assert_eq!(level.as_str(), case["level"].as_str().unwrap(), "{case}");
        }
    }

    #[test]
    fn levels_are_ordered_so_min_is_the_stricter() {
        assert!(Privacy::Limited < Privacy::Trusted && Privacy::Trusted < Privacy::Private);
        assert_eq!(Privacy::Private.min(Privacy::Limited), Privacy::Limited);
    }

    #[test]
    fn default_table_for_providers() {
        let s = none();
        for name in ["dsh", "grok", "muse", "gemini", "agy", "copilot", "pi", "opencode", "hermes", "somethingnew"] {
            assert_eq!(privacy_of(&s, Subject::Provider(name)), Privacy::Limited, "{name}");
        }
        for name in ["claude", "codex"] {
            assert_eq!(privacy_of(&s, Subject::Provider(name)), Privacy::Trusted, "{name}");
        }
    }

    #[test]
    fn default_table_for_routes() {
        let s = none();
        assert_eq!(privacy_of(&s, Subject::Route("openrouter")), Privacy::Limited);
        assert_eq!(privacy_of(&s, Subject::Route("bedrock")), Privacy::Private);
        assert_eq!(privacy_of(&s, Subject::Route("own")), Privacy::Private);
        assert_eq!(privacy_of(&s, Subject::Route("anthropic")), Privacy::Trusted);
        assert_eq!(privacy_of(&s, Subject::Route("unheard-of")), Privacy::Limited);
    }

    #[test]
    fn an_override_replaces_the_default_for_that_subject_only() {
        let s = set(&[("provider:privacy:claude", "limited"), ("model:privacy:openrouter", "trusted")]);
        assert_eq!(privacy_of(&s, Subject::Provider("claude")), Privacy::Limited);
        assert_eq!(privacy_of(&s, Subject::Provider("codex")), Privacy::Trusted);
        assert_eq!(privacy_of(&s, Subject::Route("openrouter")), Privacy::Trusted);
        assert_eq!(privacy_of(&s, Subject::Route("bedrock")), Privacy::Private);
    }

    #[test]
    fn a_bad_override_is_ignored_and_the_default_answers() {
        let s: HashMap<String, Value> = [
            ("provider:privacy:claude".to_string(), json!("public")),
            ("provider:privacy:codex".to_string(), json!(3)),
            ("model:privacy:openrouter".to_string(), json!(null)),
        ]
        .into();
        assert_eq!(privacy_of(&s, Subject::Provider("claude")), Privacy::Trusted);
        assert_eq!(privacy_of(&s, Subject::Provider("codex")), Privacy::Trusted);
        assert_eq!(privacy_of(&s, Subject::Route("openrouter")), Privacy::Limited);
    }

    #[test]
    fn an_override_is_read_without_regard_to_case_or_spaces() {
        let s = set(&[("provider:privacy:dsh", " Trusted ")]);
        assert_eq!(privacy_of(&s, Subject::Provider("dsh")), Privacy::Trusted);
    }

    #[test]
    fn an_agent_is_the_lower_of_its_provider_and_its_route_for_all_nine_pairs() {
        let levels = [Privacy::Limited, Privacy::Trusted, Privacy::Private];
        for provider in levels {
            for route in levels {
                let s = set(&[("provider:privacy:claude", provider.as_str()), ("model:privacy:bedrock", route.as_str())]);
                let agent = privacy_of(&s, Subject::Agent { provider: "claude", route: Some("bedrock") });
                assert_eq!(agent, provider.min(route), "provider {provider:?} on route {route:?}");
            }
        }
    }

    #[test]
    fn a_trusted_harness_on_a_limited_route_is_limited() {
        let agent = Subject::Agent { provider: "claude", route: Some("openrouter") };
        assert_eq!(privacy_of(&none(), agent), Privacy::Limited);
    }

    #[test]
    fn a_route_agnostic_harness_takes_its_routes_level() {
        let s = none();
        assert_eq!(privacy_of(&s, Subject::Agent { provider: "pi", route: Some("bedrock") }), Privacy::Private);
        assert_eq!(privacy_of(&s, Subject::Agent { provider: "pi", route: Some("openrouter") }), Privacy::Limited);
        assert_eq!(privacy_of(&s, Subject::Agent { provider: "hermes", route: Some("anthropic") }), Privacy::Trusted);
    }

    #[test]
    fn a_route_agnostic_harness_with_no_route_is_limited() {
        for provider in ["pi", "opencode", "hermes"] {
            assert_eq!(privacy_of(&none(), Subject::Agent { provider, route: None }), Privacy::Limited, "{provider}");
        }
    }

    #[test]
    fn a_route_agnostic_harness_with_no_route_follows_the_persons_override() {
        let s = set(&[("provider:privacy:pi", "trusted")]);
        assert_eq!(privacy_of(&s, Subject::Agent { provider: "pi", route: None }), Privacy::Trusted);
    }

    #[test]
    fn a_route_agnostic_harness_with_a_persons_level_is_held_to_it_on_a_route() {
        let s = set(&[("provider:privacy:pi", "limited")]);
        assert_eq!(privacy_of(&s, Subject::Agent { provider: "pi", route: Some("bedrock") }), Privacy::Limited);
        let s = set(&[("provider:privacy:pi", "trusted")]);
        assert_eq!(privacy_of(&s, Subject::Agent { provider: "pi", route: Some("bedrock") }), Privacy::Trusted);
    }

    #[test]
    fn an_agent_with_no_route_is_its_providers_level() {
        let s = none();
        assert_eq!(privacy_of(&s, Subject::Agent { provider: "claude", route: None }), Privacy::Trusted);
        assert_eq!(privacy_of(&s, Subject::Agent { provider: "dsh", route: None }), Privacy::Limited);
    }
}
