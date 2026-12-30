// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The rules `classify` tries, in order, to name a failure. A rule answers `Some` failure when the
//! evidence is its cause, `None` when it is not.

use super::*;

/// What a classification rests on: the run's exit evidence and the text it left.
pub(super) struct Evidence<'a> {
    pub(super) exit_code: Option<i32>,
    pub(super) signal: Option<i32>,
    pub(super) result_frame: Option<&'a Value>,
    pub(super) frame_reported_error: bool,
    /// The stderr, and the terminal frame's error text after it.
    pub(super) combined: String,
    /// `combined`, lower-cased once for the keyword matches.
    pub(super) hay: String,
    /// The last lines of `combined`, kept as the failure's evidence.
    pub(super) tail: String,
}

impl Evidence<'_> {
    /// A failure of this class, carrying the exit evidence and the stderr tail.
    fn failure(&self, code: FailureClass, title: &str, detail: &str, retryable: bool) -> AgentFailure {
        build(code, title, detail, retryable, self.exit_code, self.signal, &self.tail)
    }
}

type Rule = fn(&Evidence<'_>) -> Option<AgentFailure>;

/// The rules, most specific first. Order matters: rate-limit and overload are checked
/// before usage-limit because the server-side rate-limit message
/// literally contains "not your usage limit".
pub(super) const RULES: [Rule; 21] = [
    turn_cap_frame,
    killed,
    rate_limited,
    overloaded,
    missing_account,
    open_in_other_pane,
    live_elsewhere,
    agent_deleted,
    ambient_home,
    unprotected_config,
    route_refused,
    model_not_available,
    no_model_provider,
    account_refused,
    container_runtime_down,
    not_authenticated,
    route_credits,
    context_exceeded,
    turn_cap_text,
    usage_limit,
    network,
];

/// The terminal frame says the turn cap was reached.
fn turn_cap_frame(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // Explicit terminal-frame subtype: turn cap reached.
    if ev.result_frame
        .and_then(|f| f.get("subtype"))
        .and_then(|v| v.as_str())
        .is_some_and(|s| s.contains("max_turns"))
    {
        return Some(ev.failure(
            FailureClass::MaxTurns,
            "Hit the turn limit",
            "The agent reached its configured `--max-turns` cap before finishing. Raise the cap or split the task.",
            false,
        ));
    }
    None
}

/// Killed by a signal (the OOM killer or an external stop).
fn killed(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // Killed by a signal (OOM killer or external stop). 137 == 128 + SIGKILL(9).
    if ev.signal.is_some() || ev.exit_code == Some(137) {
        return Some(ev.failure(
            FailureClass::Killed,
            "Agent process was killed",
            "Terminated by a signal — most often the OS out-of-memory killer or an external stop. Reduce concurrent load / memory pressure and retry.",
            false,
        ));
    }
    None
}

/// Server-side rate limit: transient, and not the account quota. A 429 that names the plan's own limit ("HTTP 429
/// You've hit your 5-hour limit") is the quota, whatever the status says: it stays for `usage_limit`.
fn rate_limited(ev: &Evidence<'_>) -> Option<AgentFailure> {
    if names_plan_limit(&ev.hay) && !names_server_throttle(&ev.hay) {
        return None;
    }
    if ev.hay.contains("rate limited")
        || ev.hay.contains("temporarily limiting requests")
        || ev.hay.contains("rate limit exceeded")
        || ev.hay.contains("too many requests")
        || ev.hay.contains("rate_limit")
        // Vertex's 429 ("Resource exhausted. Please try again later"): busy, and the same call goes through a little later.
        || ev.hay.contains("resource exhausted")
        || ev.hay.contains("resource_exhausted")
        || mentions_http_status(&ev.hay, "429")
    {
        return Some(ev.failure(
            FailureClass::RateLimited,
            "Rate-limited by the API",
            "Server-side rate limit — transient, and not your account quota. Retry shortly; consider lowering parallelism.",
            true,
        ));
    }
    None
}

/// The API is overloaded (HTTP 529).
fn overloaded(ev: &Evidence<'_>) -> Option<AgentFailure> {
    if ev.hay.contains("overloaded") || mentions_http_status(&ev.hay, "529") {
        return Some(ev.failure(
            FailureClass::Overloaded,
            "API temporarily overloaded",
            "The API reported it is overloaded (HTTP 529). Transient — retry with backoff.",
            true,
        ));
    }
    None
}

/// The identity spawn gate refused: no account is bound.
fn missing_account(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // The identity spawn gate's own refusal (identity/resolver/errors.rs's
    // `SpawnGateError::MissingCredentials` Display impl — a deliberate,
    // spec-owned wording per SPEC_ACCOUNT_DELETE_DEAUTH_LAYERS_2_4_2026_07_14.md
    // §2.2, not third-party CLI/API output, so matching on it is as stable
    // as matching our own code). This never reaches the API at all — the
    // spawn was refused before any CLI process existed to report a 401 —
    // so it's checked separately from the `not_authenticated` rule with its own
    // wording, but classifies the same way: no account bound is exactly as
    // actionable as a rejected credential, and needs the same relogin UI.
    // Before this, the message had no recognized keyword and fell through
    // to `UnknownNonZero`, which offers only "Retry" — a retry can never
    // succeed against a gate that blocks every respawn identically, so the
    // agent pane got stuck showing a dead-end error with no way out.
    // "in the armory" is the wording before the Armory became Connectors
    // (SPEC_RETIRE_ARMORY_CONNECTORS_AND_KNOWLEDGE_PANES_2026_10_05.md §4.4);
    // a failure recorded then still has to classify.
    if ev.hay.contains("bind an account for this provider in connectors")
        || ev.hay.contains("bind an account for this provider in the armory")
    {
        // codex P2 on PR #2413: this branch matches EVERY oauth-class
        // provider's MissingCredentials refusal (Codex, Gemini, OpenClaw,
        // Copilot — not just Claude), but a prior version of this message
        // hardcoded "No Claude account is bound". Extract the provider id
        // from the gate's own wording ("no credentials for {provider}: …")
        // instead of assuming — falls back to generic phrasing if the
        // extraction ever misses (wording drift in errors.rs), rather than
        // asserting a specific, possibly wrong, provider name.
        let provider_phrase = extract_spawn_gate_provider(&ev.combined)
            .map(|p| format!("No {} account", capitalize_provider(&p)))
            .unwrap_or_else(|| "No account".to_string());
        return Some(ev.failure(
            FailureClass::Auth,
            NO_ACCOUNT_LINKED_TITLE,
            &format!(
                "{provider_phrase} is bound to this agent — the spawn was refused before it could run. \
                 Sign in to link one."
            ),
            false,
        ));
    }
    None
}

/// Another pane of this AgentMux holds the agent.
fn open_in_other_pane(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // Another pane of this AgentMux holds the agent (`held_elsewhere_error`).
    // Checked before the instance refusal: both can name "another" holder.
    if let Some(holder) = open_in_other_pane_holder(&ev.combined) {
        let mut f = ev.failure(
            FailureClass::OpenInOtherPane,
            "Open in another pane",
            "This agent is already open in another pane. Go there to keep working in it, or move it here: the other pane stops and this one resumes the same conversation.",
            false,
        );
        f.holder_block_id = Some(holder);
        return Some(f);
    }
    None
}

/// Another AgentMux instance holds the agent.
fn live_elsewhere(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // A single-live-instance refusal (backend::agent_admission — our own
    // wording, recognised by the same markers that module uses). Checked
    // before the generic classes: its text is not provider output, and a
    // Retry cannot succeed while the other instance holds the agent.
    if crate::backend::agent_admission::is_admission_refusal(&ev.combined) {
        let taken_over = ev.hay.contains("was taken over by another agentmux instance");
        return Some(ev.failure(
            FailureClass::LiveElsewhere,
            if taken_over { "Taken over by another AgentMux instance" } else { "Running in another AgentMux instance" },
            frame_or_stderr_line(&ev.combined),
            false,
        ));
    }
    None
}

/// The identity spawn gate refused: the pane's agent was deleted.
fn agent_deleted(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // The identity spawn gate's deleted-agent refusal (identity/resolver/
    // errors.rs's `SpawnGateError::AgentDeleted` Display — our own wording).
    // Its own class, never Retry: the gate refuses every respawn the same
    // way, so a Retry would be the same dead end as the `missing_account` rule.
    if ev.hay.contains("was deleted, so this pane cannot start") {
        return Some(ev.failure(
            FailureClass::AgentDeleted,
            "Agent was deleted",
            "This pane's agent was deleted, so it cannot start. Close the pane, \
             or go back to the picker and launch another agent in it.",
            false,
        ));
    }
    None
}

/// The identity spawn gate refused: the identity points at the personal login directory.
fn ambient_home(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // The identity spawn gate's ambient-home-dir refusal (identity/resolver/
    // errors.rs's `SpawnGateError::AmbientHomeDirNotAllowed` Display impl —
    // same reasoning as the `missing_account` rule: this never
    // reaches the API, and a bare "Retry" would be a dead end since the
    // gate blocks every respawn identically until the identity is rebound.
    if ev.hay.contains("instead of an isolated agentmux account") {
        let provider_phrase = extract_ambient_home_provider(&ev.combined)
            .map(|p| format!("This agent's {} identity", capitalize_provider(&p)))
            .unwrap_or_else(|| "This agent's identity".to_string());
        return Some(ev.failure(
            FailureClass::Auth,
            "Identity points at your personal login",
            &format!(
                "{provider_phrase} is bound directly to your personal CLI login \
                 directory, which AgentMux no longer allows. Re-bind it to an \
                 isolated account in Connectors \u{2192} Accounts, then retry."
            ),
            false,
        ));
    }
    None
}

/// The identity spawn gate refused: the config directory could not be isolated.
fn unprotected_config(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // The identity spawn gate's CLAUDE.md isolation-seed refusal
    // (identity/resolver/errors.rs's `SpawnGateError::ClaudeMdSeedFailed`
    // Display impl — same reasoning as the `missing_account` and `ambient_home` rules: this never
    // reaches the API, so it needs its own title/detail instead of falling
    // through to the generic UnknownNonZero fallback. ReAgent P2 on PR
    // #2854 — added alongside the `ambient_home` rule but
    // initially missed for this newer variant.
    if ev.hay.contains("refusing to spawn with an unprotected config dir") {
        let provider_phrase = extract_claude_md_seed_provider(&ev.combined)
            .map(|p| format!("This agent's {} config directory", capitalize_provider(&p)))
            .unwrap_or_else(|| "This agent's config directory".to_string());
        return Some(ev.failure(
            FailureClass::Auth,
            "Could not isolate this agent's config",
            &format!(
                "{provider_phrase} could not be prepared for isolated use — the spawn was \
                 refused rather than risk it silently reading your personal CLI config. \
                 Retry, and check the directory's permissions if it persists."
            ),
            false,
        ));
    }
    None
}

/// The model route's provider refused the request: a route agent has no sign-in to fix, so the harness's "authentication
/// failed" for an HTTP 401 or 403 the gateway relayed is the provider's reason, not a lapsed login.
fn route_refused(ev: &Evidence<'_>) -> Option<AgentFailure> {
    let sentence = route_refusal_sentence(&ev.combined, &ev.hay)?;
    Some(ev.failure(
        FailureClass::RouteRefused,
        ROUTE_REFUSED_TITLE,
        &format!("{sentence} This agent runs on a model route, so there is no sign-in to fix: change its model, or send the message again once the route allows it."),
        true,
    ))
}

/// A harness that sent a model request with credentials that were never meant for models, as Pi did with an agent's AWS access
/// for its own reads: the cloud provider's refusal names the account and the role, which the pane does not show.
fn model_not_available(ev: &Evidence<'_>) -> Option<AgentFailure> {
    if ev.hay.contains("accessdeniedexception") && (ev.hay.contains("bedrock:") || ev.hay.contains("inference profile")) {
        // No stderr tail either: the provider's message is the one that names the account and the role.
        return Some(build(
            FailureClass::UnknownNonZero,
            "This model isn't available to this agent",
            "Pick another model for this agent, or sign it in to a provider it can use.",
            false,
            ev.exit_code,
            ev.signal,
            "",
        ));
    }
    None
}

/// A harness that opens with no model provider to talk to, as Hermes Agent does before its first sign-in: "No LLM
/// provider configured. Run `hermes model` to select a provider, or run `hermes setup` for first-time configuration."
/// It is the harness's sign-in, not a rejected credential, so the pane offers its login rather than a raw error.
fn no_model_provider(ev: &Evidence<'_>) -> Option<AgentFailure> {
    if ev.hay.contains("no llm provider configured") {
        return Some(ev.failure(
            FailureClass::Auth,
            "Not signed in",
            "This agent has no model provider yet. Sign in (Nous Portal, or a provider key of your own) to start.",
            false,
        ));
    }
    None
}

/// The provider refused the account, not the sign-in (Antigravity with a Google Workspace account): "You do not have a valid
/// license of this product. Please contact your administrator to request a license.", or an eligibility refusal. Signing in again
/// changes nothing, so it is not `Auth`, which would send the person round the sign-in; it is checked before it.
fn account_refused(ev: &Evidence<'_>) -> Option<AgentFailure> {
    let (title, fix) = if ev.hay.contains("valid license of this product") || ev.hay.contains("request a license") {
        (
            ACCOUNT_NO_LICENSE_TITLE,
            "Google says this account has no license for the product. With a Google Workspace account, the admin assigns a Gemini Enterprise license (and turns on AI developer tools for the region), and the agent signs in with a Google Cloud project (the panel's \"Use a Google Cloud project\"). Or use a personal Google account.",
        )
    } else if ev.hay.contains("not eligible for antigravity") || ev.hay.contains("account is ineligible") || ev.hay.contains("eligibility check failed") {
        (
            ACCOUNT_NOT_ELIGIBLE_TITLE,
            "Google says this account may not use Antigravity: a Workspace admin turned off access for individuals, or the account's country or age does not qualify. Ask the Workspace admin to enable it, or use a personal Google account.",
        )
    } else {
        return None;
    };
    Some(ev.failure(FailureClass::AccountRefused, title, fix, false))
}

/// A container agent's turn that could not start because no Docker or Podman answered (the text `ContainerError::NoRuntime` gives:
/// "Container agents need Docker or Podman, and none answered..."). It says "connection refused" about the runtime's socket, so
/// it is checked before `network`, which would call it a failure to reach the API; it has no API to reach and no retry to wait for.
fn container_runtime_down(ev: &Evidence<'_>) -> Option<AgentFailure> {
    if ev.hay.contains("container agents need docker or podman") {
        return Some(ev.failure(
            FailureClass::SpawnFailure,
            CONTAINER_RUNTIME_DOWN_TITLE,
            "Container agents need Docker or Podman, and none answered. Start it, then send the agent a message again, or run this agent on this computer instead.",
            false,
        ));
    }
    None
}

/// The title of a container agent's turn that found no running Docker or Podman.
const CONTAINER_RUNTIME_DOWN_TITLE: &str = "Docker or Podman isn't running";

/// What GitHub Copilot answers (HTTP 403) when the account is signed in but its plan does not include a feature the
/// session asked for (Connected Connectors on a plan without them). The sign-in worked: the person has nothing to
/// sign in to again.
const COPILOT_FEATURE_REFUSAL: &str = "unauthorized: not authorized to use this copilot feature";

/// The API rejected the credentials.
fn not_authenticated(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // A quota refusal or a plan limit is the plan's, whatever status or word comes with it: it falls through to
    // `usage_limit`.
    if names_quota_refusal(&ev.hay) || names_plan_limit(&ev.hay) {
        return None;
    }
    // The words "unauthorized" in a feature refusal are not a rejected credential: leave them out of the match, so a
    // real rejection beside them still counts.
    let hay = ev.hay.replace(COPILOT_FEATURE_REFUSAL, "");
    // The CLI holds no sign-in at all (Claude: "Not logged in · Please run /login"): it sent nothing, so nothing was
    // rejected. The pane and the Swarm read this title, and say "not signed in" rather than "refused". The whole line
    // and no 401: a harness shows a refused request as "HTTP 401 Not logged in", and other tools say "not logged into".
    // Claude Code words a key refused behind a gateway the same way, with the 401 only on its result frame.
    let refused = mentions_http_status(&hay, "401")
        || ev.result_frame.and_then(|f| f.get("api_error_status")).and_then(|s| s.as_i64()) == Some(401);
    if hay.contains("not logged in") && hay.contains("please run /login") && !refused {
        return Some(ev.failure(FailureClass::Auth, "Not signed in", "This agent isn't signed in. Sign in to start it.", false));
    }
    if hay.contains("authentication_error")
        || hay.contains("authentication_failed")
        || hay.contains("invalid authentication")
        || hay.contains("invalid api key")
        || hay.contains("invalid x-api-key")
        || hay.contains("unauthorized")
        || hay.contains("please run /login")
        // A harness that refuses its first session until it has a sign-in (Pi: -32000 "Authentication required"), not
        // a proxy asking for the person's own credentials (HTTP 407).
        || (hay.contains("authentication required") && !hay.contains("proxy authentication required"))
        // A login whose session ended: "Failed to authenticate: OAuth session expired and could not be
        // refreshed", also as the cause of "Prompt is too long · automatic compaction failed: …".
        || hay.contains("failed to authenticate")
        || hay.contains("oauth session expired")
        || mentions_http_status(&hay, "401")
    {
        return Some(ev.failure(
            FailureClass::Auth,
            "Not authenticated",
            "The API rejected the credentials (HTTP 401). Re-authenticate via the Identity tab or `claude /login`.",
            false,
        ));
    }
    None
}

/// The model route's key has no credits left (HTTP 402). Every agent on the route fails the same way until
/// someone adds credits, so this is a `UsageLimit` with a title of its own (`ROUTE_CREDITS_TITLE`).
fn route_credits(ev: &Evidence<'_>) -> Option<AgentFailure> {
    if names_route_credits(&ev.hay) {
        let fix = if ev.hay.contains("prepayment credits") { AI_STUDIO_CREDITS_FIX } else { ROUTE_CREDITS_FIX };
        return Some(ev.failure(FailureClass::UsageLimit, ROUTE_CREDITS_TITLE, fix, false));
    }
    None
}

const ROUTE_CREDITS_FIX: &str = "The model route this agent uses answered HTTP 402: its key has no credits left. Every agent on the route is stopped by it. Add credits to the route's key in the provider's account; messages wait and a turn tries again in a few minutes.";

/// What Google AI Studio answers (HTTP 402, "Your prepayment credits are depleted") to a Gemini API key whose project has no prepaid
/// balance there. That balance is AI Studio's own: a Google Cloud credit (a free-trial credit, a grant) does not pay it. Cloud credit
/// pays Vertex AI, which an Antigravity agent reaches with a Google Cloud project instead of a key (a service account in the Vault, or the project and Application Default Credentials set in its Environment).
const AI_STUDIO_CREDITS_FIX: &str = "The Gemini API key this agent uses bills Google AI Studio's own prepaid balance (HTTP 402: its prepayment credits are depleted), and a Google Cloud credit does not pay it. Add prepaid credit in AI Studio, or run the agent on a Google Cloud project instead of the key: Google Cloud credits apply through Vertex (give the agent a service account kept in the Vault with AGY_VERTEX_CREDENTIALS_ENTRY in its Environment, or a Google Cloud project: the Antigravity section of the docs on accounts says how). Messages wait and a turn tries again in a few minutes.";

/// The conversation outgrew the context window.
fn context_exceeded(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // "Prompt is too long · automatic compaction failed: You've hit your weekly limit": the CLI
    // couldn't compact because the account is out of quota, so the limit is the cause, and
    // a move to an account with quota (failover) is what fixes it. It falls through to the `usage_limit` rule.
    // Go's "context deadline exceeded" is a timeout, nothing to do with the conversation's size.
    let hay = ev.hay.replace("context deadline", "");
    if !names_plan_limit(&hay)
        && (hay.contains("model_context_window_exceeded")
            || hay.contains("prompt is too long")
            || (hay.contains("context") && (hay.contains("exceed") || hay.contains("window") || hay.contains("too long"))))
    {
        return Some(ev.failure(
            FailureClass::ContextExceeded,
            "Context window exceeded",
            "The conversation exceeded the model's context window. Clear or compact the agent's history and retry.",
            false,
        ));
    }
    None
}

/// The turn cap, named in the text.
fn turn_cap_text(ev: &Evidence<'_>) -> Option<AgentFailure> {
    if ev.hay.contains("max turns") || ev.hay.contains("max-turns") || ev.hay.contains("maximum number of turns") {
        return Some(ev.failure(
            FailureClass::MaxTurns,
            "Hit the turn limit",
            "The agent reached its configured `--max-turns` cap before finishing. Raise the cap or split the task.",
            false,
        ));
    }
    None
}

/// The plan or usage limit is reached.
fn usage_limit(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // Claude's plan limits read "You've hit your weekly limit · resets …" (or
    // "session limit", or "monthly spend limit · raise it at …"), with no
    // "usage" in them.
    if names_plan_limit(&ev.hay)
        || ev.hay.contains("quota")
        || ev.hay.contains("billing")
        || ev.hay.contains("insufficient")
    {
        return Some(ev.failure(
            FailureClass::UsageLimit,
            "Usage limit reached",
            "Your plan or usage limit appears to be reached. Check plan / billing — retrying won't help until it resets.",
            false,
        ));
    }
    None
}

/// A network error reached the API.
fn network(ev: &Evidence<'_>) -> Option<AgentFailure> {
    // Claude Code ends a turn whose retries ran out with "API Error:
    // Connection refused — … (ECONNREFUSED)" when the network is down,
    // or "Unable to connect to API (ConnectionRefused)" when nothing listens.
    if ev.hay.contains("apiconnectionerror")
        || ev.hay.contains("unable to connect to api")
        || ev.hay.contains("connection error")
        || ev.hay.contains("connection refused")
        || ev.hay.contains("could not resolve")
        || ev.hay.contains("econnreset")
        || ev.hay.contains("econnrefused")
        || ev.hay.contains("enotfound")
        || ev.hay.contains("enetunreach")
        || ev.hay.contains("ehostunreach")
        || ev.hay.contains("etimedout")
        || ev.hay.contains("network")
        || ev.hay.contains("timed out")
        || ev.hay.contains("timeout")
        || ev.hay.contains("dns")
    {
        return Some(ev.failure(
            FailureClass::Network,
            "Network error reaching the API",
            "A network/connection error occurred talking to the API. Check connectivity and retry.",
            true,
        ));
    }
    None
}

/// No rule named a cause: say what is known.
pub(super) fn fallback(ev: &Evidence<'_>) -> AgentFailure {
    // Fallbacks.
    if ev.frame_reported_error {
        return ev.failure(
            FailureClass::UnknownNonZero,
            "Agent reported an error",
            "The agent reported a terminal error with no recognized cause. The raw output tail is included below.",
            false,
        );
    }
    if ev.exit_code == Some(0) {
        return ev.failure(
            FailureClass::NoOutput,
            "Agent produced no output",
            "The agent exited cleanly (code 0) but never produced a final result. Inspect the transcript / sidecar log.",
            false,
        );
    }
    ev.failure(
        FailureClass::UnknownNonZero,
        "Agent failed",
        "The agent exited with a non-zero status and no recognized error. The raw stderr tail is included below.",
        false,
    )
}

/// No rule named a cause, and the process ended while its turn ran. Outside Unix a kill looks like any other exit.
pub(super) fn cut_off(ev: &Evidence<'_>) -> AgentFailure {
    let code = if ev.exit_code == Some(0) { FailureClass::NoOutput } else { FailureClass::UnknownNonZero };
    ev.failure(
        code,
        super::CUT_OFF_TITLE,
        "It crashed, quit, or was stopped from outside AgentMux; the exit code does not say which.",
        false,
    )
}
