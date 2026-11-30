// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A deep link another program hands to AgentMux (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R18, G4e, G9;
//! build 4): a link clicked in a web page, a mail or a chat reaches the running app as `POST /api/v1/deeplink/os_open`,
//! sent by the host. Its caller is unknown and a web page can start it, so it navigates and nothing more:
//!
//! - An agent, known by its token or by its container's grant, is refused: an agent opens with `Pane` open, recorded
//!   as itself.
//! - A destination shown by path (the Editor, the Media view, Files) is refused: a page could have the browser
//!   download a file and then send the person to it in our own preview.
//! - A view whose sensitivity is not `public` (the Vault, Memory, the Audit) opens with no place in it: the pane only,
//!   with no entry or row selected.
//! - Five opens a minute, refused over it.
//! - It lands in the window the host names (the one the person used last), replaces nothing, takes no field's focus,
//!   and waits for the app to finish starting (`sagas::deeplink_open`).
//! - Every open is recorded in the Audit with its source, refused ones too.

use std::sync::OnceLock;
use std::time::Instant;

use agentmux_common::deeplinks::{self, ParsedLink, Sensitivity};
use serde::Deserialize;

use super::deeplink_guard::{label_of, refusal, Limiter, Refusal};
use super::*;
use crate::sagas::deeplink_open::{self, DeepLinkOutcome};

/// Opens the operating system may ask for in a minute (G4e).
pub(crate) const OS_RATE_LIMIT: usize = 5;

/// The body of `POST /api/v1/deeplink/os_open`.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct OsOpenRequest {
    pub link: String,
    /// The window to open it in: the one the person used last, as the host knows it. Absent, the window that has the
    /// focus takes it.
    #[serde(default)]
    pub window_id: Option<String>,
}

fn limiter() -> &'static Limiter {
    static LIMITER: OnceLock<Limiter> = OnceLock::new();
    LIMITER.get_or_init(|| Limiter::new(OS_RATE_LIMIT))
}

/// What the operating system's open of `text` may show, by the rules above, or why it is refused. `allow` is the
/// rate limit, so a test can give its own.
pub(crate) fn os_guard(text: &str, allow: impl FnOnce() -> bool) -> Result<ParsedLink, Refusal> {
    let mut link = deeplinks::parse_link(text.trim())?;
    if link.view.sensitivity == Sensitivity::Path {
        return Err(refusal("not_allowed", "a link from another program doesn't open a file or a folder", None));
    }
    if link.view.sensitivity != Sensitivity::Public {
        link.place = None;
        link.values.clear();
        link.params.clear();
        link.anchor = None;
    }
    if !allow() {
        return Err(refusal("rate_limited", format!("links from other programs open at most {OS_RATE_LIMIT} places a minute"), None));
    }
    link.canonical = deeplinks::format_link(link.view, link.place, &link.values, &link.params, link.anchor.as_deref());
    Ok(link)
}

/// G9: the open, recorded with its source.
fn record(state: &AppState, request_id: &str, link: &str, outcome: &DeepLinkOutcome) {
    let ok = matches!(outcome.outcome.as_str(), "opened" | "reused" | "queued");
    let why = outcome.reason.as_deref().map(|r| format!(": {r}")).unwrap_or_default();
    state.reactive_handler.log_fleet_action_audit(
        None,
        "",
        outcome.block_id.as_deref().unwrap_or(""),
        "pane.open_link",
        ok,
        (!ok).then_some(outcome.reason.as_deref().unwrap_or("refused")),
        request_id,
        Some(&format!("from another program: {} {link}{why}", outcome.outcome)),
    );
}

/// `POST /api/v1/deeplink/os_open`: the host hands over a link another program opened. Answers the outcome of R3 (200)
/// for every open it decided, refused ones included, each recorded; 403 for an agent.
pub(super) async fn handle_os_open_link(
    State(state): State<AppState>,
    grant: Option<axum::Extension<crate::backend::container::credential::ContainerGrant>>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(req): Json<OsOpenRequest>,
) -> impl IntoResponse {
    if grant.is_some() || caller.as_ref().and_then(|c| c.0.uid()).is_some() {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "an agent opens a deep link with Pane open; this route is the operating system's" }))).into_response();
    }
    let request_id = uuid::Uuid::new_v4().to_string();
    let link = match os_guard(&req.link, || limiter().allow("os", Instant::now()).is_ok()) {
        Ok(l) => l,
        Err(r) => {
            let outcome = DeepLinkOutcome::refused(req.link.chars().take(120).collect::<String>().as_str(), r.code, &r.text, r.remedy);
            record(&state, &request_id, &req.link.chars().take(200).collect::<String>(), &outcome);
            return (StatusCode::OK, Json(json!(outcome))).into_response();
        }
    };
    let event = crate::backend::mps_events::DeepLinkOpenEvent {
        request_id: request_id.clone(),
        link: link.canonical.clone(),
        agent_id: String::new(),
        source: Some("os".into()),
        caller_block_id: None,
        tab_id: None,
        window_id: req.window_id.filter(|w| !w.is_empty()),
        target: "beside".into(),
        expires_at_ms: agentmux_common::time::now_ms() + deeplink_open::KEEP_FOR.as_millis() as i64,
    };
    let late = {
        let (state, rid, canonical) = (state.clone(), request_id.clone(), link.canonical.clone());
        Box::new(move |o: &DeepLinkOutcome| record(&state, &rid, &canonical, o))
    };
    let label = label_of(&link);
    let outcome = match deeplink_open::carry_out(&state, event, deeplink_open::WAIT_FOR, late).await {
        Some(o) => o,
        None => DeepLinkOutcome::queued(&label, "app_starting", "the window has not carried it out yet; it opens when it can"),
    };
    record(&state, &request_id, &link.canonical, &outcome);
    let mut body = json!(outcome);
    body["link"] = json!(link.canonical);
    (StatusCode::OK, Json(body)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(link: &str) -> Result<String, Refusal> {
        os_guard(link, || true).map(|l| l.canonical)
    }

    #[test]
    fn a_public_place_opens_whole() {
        for link in ["agentmux://settings/recording#recording.engine", "agentmux://kanban/task/12", "agentmux://swarm/supervisor", "agentmux://help"] {
            assert_eq!(open(link).unwrap(), link, "{link}");
        }
    }

    #[test]
    fn a_private_or_secret_view_opens_with_no_place_in_it() {
        assert_eq!(open("agentmux://vault/entry/e_4f2a9c7b1d").unwrap(), "agentmux://vault");
        assert_eq!(open("agentmux://vault/waiting/use-4f2a").unwrap(), "agentmux://vault");
        assert_eq!(open("agentmux://memory/personal?agent=sorrel").unwrap(), "agentmux://memory");
        assert_eq!(open("agentmux://audit/agent/sorrel").unwrap(), "agentmux://audit");
    }

    #[test]
    fn a_destination_shown_by_path_is_refused() {
        for link in ["agentmux://editor/%2Fhome%2Fme%2Fa.md", "agentmux://files/%2Fhome%2Fme", "agentmux://media/%2Fhome%2Fme%2Fclip.mp4"] {
            assert_eq!(open(link).unwrap_err().code, "not_allowed", "{link}");
        }
    }

    #[test]
    fn a_link_the_parser_refuses_is_refused_with_its_reason() {
        assert_eq!(open("agentmux://settings?pane=b1").unwrap_err().code, "invalid_link");
        assert_eq!(open("agentmux://agent/a1").unwrap_err().code, "not_yet");
    }

    #[test]
    fn five_opens_a_minute_and_the_sixth_is_refused() {
        let l = Limiter::new(OS_RATE_LIMIT);
        let t0 = Instant::now();
        for i in 0..OS_RATE_LIMIT {
            assert!(os_guard("agentmux://help", || l.allow("os", t0 + std::time::Duration::from_millis(i as u64)).is_ok()).is_ok());
        }
        let e = os_guard("agentmux://help", || l.allow("os", t0 + std::time::Duration::from_secs(1)).is_ok()).unwrap_err();
        assert_eq!(e.code, "rate_limited");
    }

    #[test]
    fn a_refused_link_does_not_count_against_the_limit() {
        let l = Limiter::new(OS_RATE_LIMIT);
        let t0 = Instant::now();
        let mut asked = 0;
        for _ in 0..OS_RATE_LIMIT + 2 {
            let _ = os_guard("agentmux://files/%2Fhome", || {
                asked += 1;
                l.allow("os", t0).is_ok()
            });
        }
        assert_eq!(asked, 0, "a path is refused before the limit is asked");
    }
}
