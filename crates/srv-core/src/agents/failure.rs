// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Classification of agent (Claude CLI) run failures into a small,
//! stable taxonomy with a human-readable explanation.
//!
//! `classify()` is a **pure** function: it takes the exit code, the
//! terminating signal, the tail of the child's stderr, and an optional
//! terminal `result` frame, and returns an [`AgentFailure`]. It does no
//! IO and is exhaustively unit-tested against the real Anthropic error
//! phrasings, so the "why" behind a non-zero exit can be surfaced to the
//! user instead of a bare `exit 1`.
//!
//! See `docs/specs/SPEC_AGENT_FAILURE_DIAGNOSTICS_2026_06_11.md`. This
//! is the P1 (capture + classify) slice; live-stream emission and UI
//! banners are P2/P3.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Stable failure taxonomy. Wire format is snake_case to match the rest
/// of the agent event surface (`frontend/types/srv-types.d.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    /// Server-side rate limit (HTTP 429). Transient, not the account quota.
    RateLimited,
    /// API overloaded (HTTP 529). Transient.
    Overloaded,
    /// Plan / usage / billing limit reached. Not transient.
    UsageLimit,
    /// Credentials rejected (HTTP 401).
    Auth,
    /// The model route's provider refused the request (a Bedrock model with no access, a key it no longer takes). An agent
    /// on a route has no sign-in to fix, so this is not `Auth`: the agent stays able to take messages, and a model change
    /// or a retry is what clears it.
    RouteRefused,
    /// The provider answered for the account, not the sign-in: an Antigravity account with no license, or one the provider calls
    /// not eligible (a Workspace account whose admin has not enabled it). The sign-in is fine and signing in again changes
    /// nothing: the fix is with the account's admin, or a different account.
    AccountRefused,
    /// Conversation exceeded the model's context window.
    ContextExceeded,
    /// Hit the configured `--max-turns` cap.
    MaxTurns,
    /// Network / connectivity error reaching the API.
    Network,
    /// Killed by a signal (OOM killer or external stop).
    Killed,
    /// Exited cleanly but produced no final result.
    NoOutput,
    /// Could not launch the `claude` binary at all.
    SpawnFailure,
    /// Non-zero exit with no recognized cause.
    UnknownNonZero,
    /// The identity spawn gate refused: the pane's agent was deleted
    /// (`SpawnGateError::AgentDeleted`, #3577). No process ran, and a retry
    /// is refused identically — the pane is done.
    AgentDeleted,
    /// This agent is running in another AgentMux instance on this host, or
    /// was just taken over by one
    /// (`docs/specs/SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24.md`). No
    /// process ran here; a Retry is refused identically while the other
    /// instance holds it — the recovery is Take over.
    LiveElsewhere,
    /// This agent is already open in another pane of this AgentMux, so this
    /// pane cannot run it. No process ran here; a Retry is refused identically
    /// while the other pane holds it. The recovery is to go to that pane
    /// (`AgentFailure::holder_block_id`) or move the agent here.
    OpenInOtherPane,
}

/// A classified agent failure: the class, a user-facing title + detail,
/// the raw exit evidence, the stderr tail, and whether a retry is
/// worth attempting.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct AgentFailure {
    pub code: FailureClass,
    pub title: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub signal: Option<i32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    #[ts(as = "Option<String>", optional)]
    pub stderr_tail: String,
    pub retryable: bool,
    /// When a `UsageLimit` lifts (unix ms), if the provider said
    /// (`agents::limit_reset`). Set when the failure is stored, not by
    /// [`classify`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub resets_at_ms: Option<u64>,
    /// The provider's name for the limit's window, such as `five_hour` or
    /// `seven_day`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub limit_window: Option<String>,
    /// For `OpenInOtherPane`: the block of the pane that holds the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub holder_block_id: Option<String>,
}

/// The title of an `Auth` failure when an agent has no account linked (the spawn was refused before it could run).
pub const NO_ACCOUNT_LINKED_TITLE: &str = "No account linked";

/// The title of a `UsageLimit` failure whose cause is a model route with no credits left (HTTP 402).
pub const ROUTE_CREDITS_TITLE: &str = "The model route is out of credits";

/// The titles of the two `AccountRefused` failures (the panel and the row say which fix goes with which).
pub const ACCOUNT_NO_LICENSE_TITLE: &str = "No Antigravity license for this account";
pub const ACCOUNT_NOT_ELIGIBLE_TITLE: &str = "This account is not eligible for Antigravity";

/// The title of a `UsageLimit` failure of an Antigravity agent on a Google Workspace account: that account's plan is the free starter
/// quota, which the panel says in plain words (and offers the business route for). The panel matches this title.
pub const STARTER_QUOTA_TITLE: &str = "Antigravity starter quota used up";

/// The title of a `RouteRefused` failure.
pub const ROUTE_REFUSED_TITLE: &str = "The model route refused the request";

/// What the gateway's own refusals say, lower-cased: the sentence a route agent's harness shows for a provider that refused it
/// (`bedrock::refusal`) and for a token the gateway would not serve. Each one is about the route, never about a sign-in.
const ROUTE_REFUSAL_MARKS: [&str; 7] = [
    "bedrock refused",
    // The spawn gate's own (`SpawnGateError::ModelRouteUnusable`).
    "model route can't be used",
    "this agent is not set to use that route",
    "this token is not for that model route",
    "this token is not for this container",
    // A harness that sent the gateway something other than its token (Hermes sent a placeholder), or an old one.
    "the model gateway needs the agent's gateway token",
    "this gateway token is not current",
];

/// Whether `text` is a route's refusal and not words about one: a mark leads it, or follows only the error form a harness
/// puts in front (`HTTP 401: `, `API call failed after 3 retries: HTTP 401: `, `API Error: 403 {...`), with or
/// without a warning sign before it. A quote mark in front is not one: that is words about a refusal.
pub(crate) fn leads_with_route_refusal(text: &str) -> bool {
    const FORMS: [&str; 6] = ["http ", "api call failed", "api error", "error:", "non-retryable error", "{"];
    /// What a harness puts before an error line (the last is the mark that turns a sign into an emoji).
    const SIGNS: [char; 9] = ['\u{26A0}', '\u{274C}', '\u{2716}', '\u{2717}', '\u{26D4}', '\u{1F6AB}', '\u{2757}', '\u{1F6D1}', '\u{FE0F}'];
    /// The longest such form.
    const LONGEST: usize = 120;
    let text = text.trim_start_matches(|c: char| c.is_whitespace() || SIGNS.contains(&c)).to_lowercase();
    ROUTE_REFUSAL_MARKS.iter().filter_map(|mark| text.find(mark)).any(|at| {
        let before = &text[..at];
        before.is_empty() || (before.len() <= LONGEST && FORMS.iter().any(|form| before.starts_with(form)))
    })
}

/// How long a route that answered 402 is held before a message may probe it again.
pub(crate) const ROUTE_CREDITS_RETRY_MS: u64 = 10 * 60 * 1000;

/// The title of a `RateLimited` failure that srv itself stored once it had sent a turn again after every wait and the provider was
/// still busy (a 429 that lasts). Unlike any other `RateLimited` failure it carries a reset: the agent counts as limited until then.
pub const PROVIDER_BUSY_TITLE: &str = "The provider is busy";

/// How long an agent whose provider stayed busy through every wait is held, so a message to it waits instead of starting a turn the
/// provider would turn away again.
pub const PROVIDER_BUSY_HOLD_MS: u64 = 10 * 60 * 1000;

impl AgentFailure {
    /// Whether this is the route-out-of-credits failure: the route's key has no balance, whoever asks.
    pub(crate) fn is_route_credits(&self) -> bool {
        self.code == FailureClass::UsageLimit && self.title == ROUTE_CREDITS_TITLE
    }

    /// Render the single-string explanation that becomes a run's
    /// terminal error (drone `error` column, sidecar log, future agent
    /// pane banner). Title + detail + exit evidence + retryable hint,
    /// followed by the raw stderr tail so the original text is never
    /// more than a glance away.
    pub fn explain(&self) -> String {
        let mut s = self.title.clone();
        if !self.detail.is_empty() {
            s.push_str(" — ");
            s.push_str(&self.detail);
        }
        match (self.signal, self.exit_code) {
            (Some(sig), _) => s.push_str(&format!(" [signal {sig}]")),
            (None, Some(code)) => s.push_str(&format!(" [exit {code}]")),
            (None, None) => {}
        }
        if self.retryable {
            s.push_str(" (retryable)");
        }
        if !self.stderr_tail.is_empty() {
            s.push_str("\n--- claude stderr (tail) ---\n");
            s.push_str(&self.stderr_tail);
        }
        s
    }
}

/// Classify an agent run failure.
///
/// `exit_code` / `signal` come from the child's `ExitStatus`. `stderr`
/// is the captured (capped) child stderr. `result_frame` is the
/// terminal stream-json `result` object when one was seen — the CLI
/// sometimes reports an error there while still exiting 0, so it is
/// folded into the evidence.
pub fn classify(
    exit_code: Option<i32>,
    signal: Option<i32>,
    stderr: &str,
    result_frame: Option<&Value>,
) -> AgentFailure {
    named_cause(exit_code, signal, stderr, result_frame).unwrap_or_else(|ev| rules::fallback(&ev))
}

/// What a turn that its process left unfinished is called when nothing names the cause.
pub const CUT_OFF_TITLE: &str = "Agent process ended in the middle of a turn";

/// [`classify`] for a process that ended while its turn ran.
pub fn classify_cut_off(exit_code: i32, signal: Option<i32>, stderr: &str) -> AgentFailure {
    named_cause(Some(exit_code), signal, stderr, None).unwrap_or_else(|ev| rules::cut_off(&ev))
}

/// The failure a rule recognizes, or the evidence when none does.
fn named_cause<'a>(
    exit_code: Option<i32>,
    signal: Option<i32>,
    stderr: &str,
    result_frame: Option<&'a Value>,
) -> Result<AgentFailure, rules::Evidence<'a>> {
    let frame_reported_error = result_frame.is_some_and(is_error_result_frame);
    let frame_text = result_frame.map(frame_error_text).unwrap_or_default();

    let combined = if frame_text.is_empty() {
        stderr.to_string()
    } else {
        format!("{stderr}\n{frame_text}")
    };
    let tail = tail_lines(&combined, 24, 1600);
    let hay = combined.to_ascii_lowercase();

    let evidence = rules::Evidence { exit_code, signal, result_frame, frame_reported_error, combined, hay, tail };
    rules::RULES.iter().find_map(|rule| rule(&evidence)).ok_or(evidence)
}

/// [`classify`] for a turn where the CLI also reported an error of its own on stdout (`inband`). That text names
/// the failure when it can: stderr is often noise (an MCP server's 401 in a turn that hit the plan's limit), and
/// is read with it only when the CLI's own words name nothing.
pub fn classify_turn(
    exit_code: Option<i32>,
    signal: Option<i32>,
    stderr: &str,
    inband: &str,
    result_frame: Option<&Value>,
) -> AgentFailure {
    if inband.trim().is_empty() {
        return classify(exit_code, signal, stderr, result_frame);
    }
    let both = format!("{stderr}\n{inband}");
    let mut own = classify(exit_code, signal, inband, result_frame);
    if matches!(own.code, FailureClass::UnknownNonZero | FailureClass::NoOutput) {
        return classify(exit_code, signal, &both, result_frame);
    }
    // The person still sees what stderr said.
    own.stderr_tail = tail_lines(&both, 24, 1600);
    own
}

/// Whether `hay` (lower-cased) says the plan itself is out: the phrases a usage limit uses, without
/// the broad words (`quota`, `billing`, `insufficient`) the limit branch also takes.
fn names_plan_limit(hay: &str) -> bool {
    hay.contains("usage limit")
        || hay.contains("weekly limit")
        || hay.contains("session limit")
        || hay.contains("spend limit")
        || hay.contains("out of credits")
        // Muse Code: "API error 429: Subscription quota exhausted. Your usage window resets at …", which also says
        // `rate_limit_error`: the plan's window, not a throttle.
        || hay.contains("quota exhausted")
        // "You've hit your limit", "hit your 5-hour limit", "hit your Opus limit": whatever window it names.
        || names_hit_your_limit(hay)
        || ["5-hour limit", "five-hour limit", "5 hour limit", "daily limit", "monthly limit"].iter().any(|w| hay.contains(w))
}

/// Whether `hay` (lower-cased) is a refusal for the plan's quota ("Individual quota reached. Please upgrade your subscription"):
/// it can arrive with a 401/403 status or the word "unauthorized" beside it, and is a usage limit all the same, not a sign-out.
fn names_quota_refusal(hay: &str) -> bool {
    hay.contains("quota reached") || hay.contains("individual quota") || hay.contains("quota exhausted") || hay.contains("upgrade your subscription")
}

/// "hit your <window> limit": the plan's, unless what it names is a rate: "You've hit your rate limit" (or a
/// requests-, tokens- or concurrency limit) clears in seconds and is the transient class.
fn names_hit_your_limit(hay: &str) -> bool {
    let Some(at) = hay.find("hit your") else { return false };
    let rest = &hay[at + "hit your".len()..];
    let Some(end) = rest.find("limit") else { return false };
    let named = &rest[..end];
    !["rate", "request", "token", "concurren", "per minute", "per second"].iter().any(|w| named.contains(w))
}

/// Whether `hay` (lower-cased) is the server's own throttle, which says in so many words that it is not the plan's
/// limit ("temporarily limiting requests (not your usage limit)"): it contains "usage limit" and must not read as one.
fn names_server_throttle(hay: &str) -> bool {
    hay.contains("not your usage limit") || hay.contains("not your plan limit") || hay.contains("not your quota")
}

/// Whether `hay` (lower-cased) is a provider saying the key's balance is empty: HTTP 402 with a credit or balance
/// word, or the phrases routes use for it ("This request would exceed your available credits", DeepSeek's
/// "Insufficient Balance"). A plan limit that tells the person to buy credits ("purchase more credits") is not it.
fn names_route_credits(hay: &str) -> bool {
    (mentions_http_status(hay, "402") && ["credit", "balance", "payment", "fund"].iter().any(|w| hay.contains(w)))
        || hay.contains("payment required")
        || hay.contains("exceed your available credits")
        || hay.contains("requires more credits")
        || hay.contains("insufficient credits")
        || hay.contains("insufficient balance")
        // DeepSeek Harness's words when the 402 carries no JSON body to take a message from.
        || hay.contains("request failed (402)")
}

/// The sentence of a route refusal in `text` (the gateway's own words, from where one begins to the end of its line or JSON
/// string), or `None` when the failure is not one. `lower` is `text` lower-cased. In a JSON string the sentence may hold
/// quotes of its own, written `\"`; they belong to it, and only an unescaped quote closes it.
fn route_refusal_sentence<'a>(text: &'a str, lower: &str) -> Option<std::borrow::Cow<'a, str>> {
    let at = ROUTE_REFUSAL_MARKS.iter().filter_map(|m| lower.find(m)).min()?;
    let rest = text.get(at..)?;
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let in_string = unescaped_quotes(&text[line_start..at]) % 2 == 1;
    let sentence = rest[..sentence_end(rest, in_string)].trim().trim_end_matches('\\').trim();
    let sentence = sentence.replace("\\\"", "\"");
    let cut = sentence.char_indices().nth(400).map_or(sentence.len(), |(i, _)| i);
    (!sentence.is_empty()).then(|| std::borrow::Cow::Owned(sentence[..cut].to_string()))
}

/// How many quotes of `s` are not escaped by a backslash.
fn unescaped_quotes(s: &str) -> usize {
    let mut count = 0;
    let mut escaped = false;
    for c in s.chars() {
        match c {
            '\\' if !escaped => escaped = true,
            '"' if !escaped => {
                count += 1;
                escaped = false;
            }
            _ => escaped = false,
        }
    }
    count
}

/// Where the sentence at the start of `rest` ends: at the end of its line, at the quote that closes the JSON string it is in
/// (`in_string`; an escaped quote does not), or, outside a string, at a closing brace.
fn sentence_end(rest: &str, in_string: bool) -> usize {
    let mut escaped = false;
    for (i, c) in rest.char_indices() {
        match c {
            '\n' => return i,
            '\\' if !escaped => {
                escaped = true;
                continue;
            }
            '"' if in_string && !escaped => return i,
            '}' if !in_string => return i,
            _ => {}
        }
        escaped = false;
    }
    rest.len()
}

/// A prompt the harness has had for `silent_secs` and answered with nothing: no reply, no thought, no tool call and no end of
/// turn. The cause is often outside AgentMux (the harness waiting on a model that never answers), so the row says what it
/// knows and offers a retry; it is cleared by the first answer.
pub fn no_answer_yet(provider: &str, silent_secs: u64) -> AgentFailure {
    let minutes = silent_secs / 60;
    let waited = if minutes >= 1 { format!("{minutes} min") } else { format!("{silent_secs} s") };
    let why = match provider {
        "opencode" => " OpenCode's own free models stop answering when their free usage limit is reached; run OpenCode on an OpenRouter or Bedrock route, or pick another model.",
        _ => " Its model may be slow, rate-limited or unreachable.",
    };
    build(
        FailureClass::NoOutput,
        "No answer yet",
        &format!("The agent has not answered for {waited} since your message, and it may still be working.{why} Retry sends the message again."),
        true,
        None,
        None,
        "",
    )
}

#[allow(clippy::too_many_arguments)]
fn build(
    code: FailureClass,
    title: &str,
    detail: &str,
    retryable: bool,
    exit_code: Option<i32>,
    signal: Option<i32>,
    tail: &str,
) -> AgentFailure {
    AgentFailure {
        code,
        title: title.to_string(),
        detail: detail.to_string(),
        exit_code,
        signal,
        stderr_tail: tail.to_string(),
        retryable,
        resets_at_ms: None,
        limit_window: None,
        holder_block_id: None,
    }
}

/// Pulls the provider id out of `SpawnGateError::MissingCredentials`'s own
/// Display wording ("no credentials for {provider}: the bound account was
/// deleted or is unresolvable. Bind an account for this provider in
/// Connectors → Accounts." — identity/resolver/errors.rs). Returns `None` on any mismatch
/// (e.g. that wording drifts) rather than guessing — callers fall back to
/// generic phrasing instead of asserting a specific, possibly wrong,
/// provider name.
fn extract_spawn_gate_provider(combined: &str) -> Option<String> {
    let marker = "no credentials for ";
    let start = combined.find(marker)? + marker.len();
    let rest = &combined[start..];
    let end = rest.find(':')?;
    let provider = rest[..end].trim();
    if provider.is_empty() {
        None
    } else {
        Some(provider.to_string())
    }
}

/// Pulls the provider id out of
/// `SpawnGateError::AmbientHomeDirNotAllowed`'s own Display wording
/// ("this agent's {provider} identity points directly at your personal …" —
/// identity/resolver/errors.rs). Same "return None on any mismatch rather
/// than guessing" contract as `extract_spawn_gate_provider` above.
fn extract_ambient_home_provider(combined: &str) -> Option<String> {
    let marker = "this agent's ";
    let start = combined.find(marker)? + marker.len();
    let rest = &combined[start..];
    let end = rest.find(" identity points directly")?;
    let provider = rest[..end].trim();
    if provider.is_empty() {
        None
    } else {
        Some(provider.to_string())
    }
}

/// Pulls the provider id out of
/// `SpawnGateError::ClaudeMdSeedFailed`'s own Display wording ("could not
/// isolate this agent's {provider} config directory (…): …").
fn extract_claude_md_seed_provider(combined: &str) -> Option<String> {
    let marker = "could not isolate this agent's ";
    let start = combined.find(marker)? + marker.len();
    let rest = &combined[start..];
    let end = rest.find(" config directory")?;
    let provider = rest[..end].trim();
    if provider.is_empty() {
        None
    } else {
        Some(provider.to_string())
    }
}

/// Title-cases a raw provider id ("claude" -> "Claude") for the
/// spawn-gate message. reagent P2 on PR #2413: the raw lowercase slug
/// read poorly next to catalog.ts's real display names ("Claude Code",
/// "Gemini CLI"); this doesn't reach for those (Rust has no access to
/// the frontend catalog and duplicating/syncing the full display-name
/// table across languages is disproportionate for one error string) —
/// just enough prettification that the message reads as a proper noun.
fn capitalize_provider(id: &str) -> String {
    let mut chars = id.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => id.to_string(),
    }
}

/// Best-effort error text from a terminal stream-json `result` frame: every field that can carry the cause
/// (`error.message`, a string `error`, a string `result`, the first of `errors`), each once, one per line; the
/// `subtype` only when none of them says anything. The CLI puts a cause in one of them and a generic word in
/// another, so reading only the first hid a limit sentence in `result` behind an `error` of "rate_limit"'s kind.
fn frame_error_text(frame: &Value) -> String {
    let fields = [
        frame.pointer("/error/message").and_then(|v| v.as_str()),
        frame.get("error").and_then(|v| v.as_str()),
        frame.get("result").and_then(|v| v.as_str()),
        first_cli_error(frame),
    ];
    let mut parts: Vec<&str> = Vec::new();
    for text in fields.into_iter().flatten().filter(|t| !t.trim().is_empty()) {
        if !parts.contains(&text) {
            parts.push(text);
        }
    }
    if parts.is_empty() {
        return frame.get("subtype").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    }
    parts.join("\n")
}

/// The first entry of a result frame's `errors` list, where Claude Code puts
/// its own failures before any turn ("No conversation found with session ID:
/// …").
pub(crate) fn first_cli_error(frame: &Value) -> Option<&str> {
    frame.get("errors")?.as_array()?.iter().find_map(|e| e.as_str().filter(|s| !s.is_empty()))
}

/// What a turn that ended with a tool call still pending reads as.
pub(crate) const CUT_OFF_TEXT: &str = "This turn was cut off mid-tool, so it didn't finish.";

/// What a turn cut off before the model said anything (the last entry is the
/// user's message, `stop_reason=null`) reads as.
pub(crate) const CUT_OFF_BEFORE_OUTPUT_TEXT: &str = "This turn was cut off before it began, so it didn't finish.";

/// A `result` line the CLI wrote for a turn it found cut off with a tool call
/// pending (a restart or an upgrade interrupted it): `Error [ede_diagnostic]
/// result_type=user last_content_type=n/a stop_reason=tool_use`, or, when the
/// interruption came before the model wrote anything, `... stop_reason=null`.
/// It is not a failure of the agent, so it is returned as an ordinary end of
/// turn saying so, with the CLI's own text beside it for the log. `None` for
/// any other line.
pub(crate) fn plain_cut_off(line: &str) -> Option<(String, String)> {
    if !line.contains("[ede_diagnostic]") {
        return None;
    }
    let mut frame: Value = serde_json::from_str(line).ok()?;
    // An error result only: a turn that finished and quotes the diagnostic is left as it is.
    if frame.get("type").and_then(|v| v.as_str()) != Some("result") || !is_error_result_frame(&frame) {
        return None;
    }
    let diagnostic = frame_error_text(&frame);
    if !diagnostic.contains("[ede_diagnostic]") {
        return None;
    }
    let text = if diagnostic.contains("stop_reason=tool_use") {
        CUT_OFF_TEXT
    } else if diagnostic.contains("result_type=user") && diagnostic.contains("stop_reason=null") {
        CUT_OFF_BEFORE_OUTPUT_TEXT
    } else {
        return None;
    };
    let object = frame.as_object_mut()?;
    object.insert("is_error".into(), Value::Bool(false));
    object.insert("subtype".into(), Value::String("success".into()));
    object.insert("result".into(), Value::String(text.into()));
    object.remove("errors");
    object.remove("error");
    Some((diagnostic, frame.to_string()))
}

/// True if a terminal `result` frame represents a failure.
pub(crate) fn is_error_result_frame(frame: &Value) -> bool {
    frame.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false)
        || frame
            .get("subtype")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.starts_with("error"))
}

/// Last `max_lines` non-empty lines of `s`, further capped to the last
/// `max_chars` characters (char-safe — never slices mid-codepoint).
fn tail_lines(s: &str, max_lines: usize, max_chars: usize) -> String {
    let mut lines: Vec<&str> = s
        .lines()
        .map(|l| l.trim_end())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.len() > max_lines {
        lines = lines.split_off(lines.len() - max_lines);
    }
    let joined = lines.join("\n");
    let n = joined.chars().count();
    if n > max_chars {
        joined.chars().skip(n - max_chars).collect()
    } else {
        joined
    }
}

/// True if `hay` mentions HTTP status `code` in a status-like context
/// (e.g. "http 429", "status 429", "error 429", "[429]"). Anchoring on a
/// context word avoids the false positives a bare substring would hit —
/// an ISO date like `2026-04-29` contains "429". (reagent P2 on #1353.)
fn mentions_http_status(hay: &str, code: &str) -> bool {
    [
        format!("http {code}"),
        format!("http/1.1 {code}"),
        format!("http/2 {code}"),
        format!("status {code}"),
        format!("status: {code}"),
        format!("status code {code}"),
        format!("code {code}"),
        format!("code: {code}"),
        format!("error {code}"),
        format!("error: {code}"),
        format!("[{code}]"),
        format!("({code})"),
    ]
    .iter()
    .any(|p| hay.contains(p.as_str()))
}

/// The block id in `held_elsewhere_error`'s "already open in another pane (block X)" refusal, when
/// `text` is that refusal. The wording is ours, built in one place, so this reads it back.
pub fn open_in_other_pane_holder(text: &str) -> Option<String> {
    const MARKER: &str = "is already open in another pane (block ";
    let rest = &text[text.find(MARKER)? + MARKER.len()..];
    let id = rest[..rest.find(')')?].trim();
    (!id.is_empty()).then(|| id.to_string())
}

#[path = "failure_rules.rs"]
pub mod rules;

#[cfg(test)]
#[path = "failure_order_tests.rs"]
mod order_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rate_limit_incident_string_classifies_retryable() {
        // The exact string this work was motivated by.
        let stderr =
            "API Error: Server is temporarily limiting requests (not your usage limit) · Rate limited";
        let f = classify(Some(1), None, stderr, None);
        assert_eq!(f.code, FailureClass::RateLimited);
        assert!(f.retryable);
        let e = f.explain();
        assert!(e.contains("Rate-limited"), "explain: {e}");
        assert!(e.contains("retryable"), "explain: {e}");
        assert!(e.to_lowercase().contains("rate limited"), "explain: {e}");
    }

    #[test]
    fn not_your_usage_limit_does_not_classify_as_usage_limit() {
        // Guard: the rate-limit message contains "usage limit"; it must
        // win as RateLimited (checked first), not UsageLimit.
        let f = classify(
            Some(1),
            None,
            "temporarily limiting requests (not your usage limit) · Rate limited",
            None,
        );
        assert_eq!(f.code, FailureClass::RateLimited);
    }

    /// Claude's plan limits name no "usage limit": the account is out of
    /// quota all the same (AgentMux saw this one on 2026-10-16).
    #[test]
    fn a_weekly_or_session_limit_is_the_plans_usage_limit() {
        for stderr in [
            "You've hit your weekly limit · resets Oct 19, 7pm (America/Los_Angeles)",
            "You've hit your session limit · resets 3pm",
            "Claude AI usage limit reached|1792156633",
            // Extra usage capped: it works again when the exhausted window resets.
            "You've hit your monthly spend limit · raise it at claude.ai/settings/usage",
        ] {
            let f = classify(Some(1), None, stderr, None);
            assert_eq!(f.code, FailureClass::UsageLimit, "{stderr}");
            assert!(!f.retryable, "{stderr}");
        }
    }

    /// A context failure whose compaction died on the plan's limit is the limit: failover moves the
    /// agent, and the next turn compacts on an account with quota (seen on a container agent, 0.60.7).
    #[test]
    fn a_compaction_that_failed_on_the_weekly_limit_is_a_usage_limit() {
        let stderr = "Prompt is too long · automatic compaction failed: You've hit your weekly limit · resets Nov 3";
        let f = classify(Some(1), None, stderr, None);
        assert_eq!(f.code, FailureClass::UsageLimit, "{f:?}");
        assert!(!f.retryable);
        // The same phrases with no limit in them are still the context window.
        for plain in ["Prompt is too long", "model_context_window_exceeded", "automatic compaction failed: prompt is too long"] {
            assert_eq!(classify(Some(1), None, plain, None).code, FailureClass::ContextExceeded, "{plain}");
        }
    }

    #[test]
    fn iso_date_in_stderr_does_not_false_positive() {
        // "2026-04-29" contains "429"; "2026-04-01" -> "401";
        // "2026-05-29" -> "529". A bare substring match would misclassify
        // these; anchored matching must not. (reagent P2 on #1353.)
        for stderr in [
            "panic at 2026-04-29T10:00:00: unexpected eof",
            "build 2026-04-01 failed: assertion",
            "ts=2026-05-29 fatal: segfault",
        ] {
            let f = classify(Some(2), None, stderr, None);
            assert_eq!(
                f.code,
                FailureClass::UnknownNonZero,
                "stderr {stderr:?} must not match an HTTP status"
            );
        }
    }

    #[test]
    fn anchored_http_status_still_classifies() {
        assert_eq!(
            classify(Some(1), None, "Error: HTTP 429 Too Many Requests", None).code,
            FailureClass::RateLimited
        );
        assert_eq!(
            classify(Some(1), None, "request failed with status 401", None).code,
            FailureClass::Auth
        );
    }

    #[test]
    fn overloaded_is_retryable() {
        let f = classify(Some(1), None, "overloaded_error: please retry", None);
        assert_eq!(f.code, FailureClass::Overloaded);
        assert!(f.retryable);
    }

    #[test]
    fn invalid_api_key_is_auth_not_retryable() {
        let f = classify(Some(1), None, "authentication_error: Invalid API key provided", None);
        assert_eq!(f.code, FailureClass::Auth);
        assert!(!f.retryable);
    }

    #[test]
    fn sigkill_is_killed() {
        let f = classify(None, Some(9), "", None);
        assert_eq!(f.code, FailureClass::Killed);
        assert_eq!(f.signal, Some(9));
        assert!(f.explain().contains("[signal 9]"));
    }

    /// A Windows kill leaves -1 or 1, and a process can end itself with either: say what is known, not that it was killed.
    #[test]
    fn a_turn_cut_off_without_a_named_cause_says_the_process_ended_in_it() {
        for (exit_code, code) in [(-1, FailureClass::UnknownNonZero), (1, FailureClass::UnknownNonZero), (0, FailureClass::NoOutput)] {
            let f = classify_cut_off(exit_code, None, "");
            assert_eq!((f.code, f.title.as_str(), f.exit_code), (code, CUT_OFF_TITLE, Some(exit_code)));
        }
        assert_eq!(classify_cut_off(-1, Some(9), "").code, FailureClass::Killed);
        assert_eq!(classify_cut_off(1, None, "authentication_error: Invalid API key provided").code, FailureClass::Auth);
    }

    #[test]
    fn exit_137_is_killed() {
        let f = classify(Some(137), None, "", None);
        assert_eq!(f.code, FailureClass::Killed);
    }

    #[test]
    fn context_window_exceeded_classifies() {
        let f = classify(
            Some(1),
            None,
            "prompt is too long: 1200000 tokens > 200000 maximum context window",
            None,
        );
        assert_eq!(f.code, FailureClass::ContextExceeded);
    }

    #[test]
    fn network_error_is_retryable() {
        let f = classify(Some(1), None, "APIConnectionError: Connection error.", None);
        assert_eq!(f.code, FailureClass::Network);
        assert!(f.retryable);
    }

    const CONNECTION_REFUSED: &str =
        "API Error: Connection refused — a firewall or proxy may be blocking it (ECONNREFUSED)";

    #[test]
    fn connection_refused_after_the_cli_gave_up_is_network() {
        let f = classify(Some(1), None, CONNECTION_REFUSED, None);
        assert_eq!(f.code, FailureClass::Network);
        assert!(f.retryable);
        // The same text in the result frame the persistent controller classifies.
        let frame = json!({
            "type": "result",
            "subtype": "success",
            "is_error": true,
            "result": CONNECTION_REFUSED,
        });
        let f = classify(None, None, "", Some(&frame));
        assert_eq!(f.code, FailureClass::Network);
        assert!(f.retryable);
    }

    #[test]
    fn unable_to_connect_is_network() {
        for text in [
            "Unable to connect to API (ConnectionRefused)",
            "Unable to connect to API (ECONNRESET)",
        ] {
            let f = classify(Some(1), None, text, None);
            assert_eq!(f.code, FailureClass::Network, "{text}");
            assert!(f.retryable, "{text}");
        }
    }

    #[test]
    fn unable_to_connect_elsewhere_is_not_network() {
        let f = classify(Some(1), None, "Unable to connect to MCP server", None);
        assert_ne!(f.code, FailureClass::Network);
    }

    #[test]
    fn socket_error_codes_are_network() {
        for code in ["ECONNREFUSED", "ENOTFOUND", "ENETUNREACH", "EHOSTUNREACH", "ETIMEDOUT"] {
            let f = classify(Some(1), None, &format!("Error: connect {code} api.anthropic.com"), None);
            assert_eq!(f.code, FailureClass::Network, "{code}");
            assert!(f.retryable, "{code}");
        }
    }

    #[test]
    fn clean_exit_no_output_is_no_output() {
        let f = classify(Some(0), None, "", None);
        assert_eq!(f.code, FailureClass::NoOutput);
        assert!(!f.retryable);
    }

    #[test]
    fn unknown_nonzero_is_default() {
        let f = classify(Some(2), None, "something unexpected happened", None);
        assert_eq!(f.code, FailureClass::UnknownNonZero);
        assert!(f.explain().contains("[exit 2]"));
    }

    #[test]
    fn authentication_failed_string_is_auth() {
        // In-band 401: claude wraps the error in a synthetic assistant message
        // with `"error":"authentication_failed"`. The inband_text is appended
        // to the stderr tail before classify() is called, so it must match.
        let f = classify(
            Some(0),
            None,
            "authentication_failed Failed to authenticate. API Error: 401 Invalid authentication credentials",
            None,
        );
        assert_eq!(f.code, FailureClass::Auth);
        assert!(!f.retryable);
    }

    /// A login that expired and couldn't refresh is a sign-in failure, also when it is the compaction that
    /// found out (so a move to a valid login follows, and the next turn compacts again).
    #[test]
    fn an_expired_login_is_auth_also_when_a_compaction_found_out() {
        for stderr in [
            "Failed to authenticate: OAuth session expired and could not be refreshed",
            "Prompt is too long · automatic compaction failed: Failed to authenticate: OAuth session expired and could not be refreshed",
        ] {
            assert_eq!(classify(Some(1), None, stderr, None).code, FailureClass::Auth, "{stderr}");
        }
        assert_eq!(classify(Some(1), None, "Prompt is too long", None).code, FailureClass::ContextExceeded);
    }

    /// A CLI with no sign-in at all sends no request, so nothing was refused: the title the panes and the Swarm read says so.
    #[test]
    fn a_cli_with_no_sign_in_reads_as_not_signed_in_and_a_rejected_one_does_not() {
        let never = classify(Some(1), None, "Not logged in · Please run /login", None);
        assert_eq!((never.code, never.title.as_str()), (FailureClass::Auth, "Not signed in"));
        let rejected = classify(Some(1), None, "API Error: 401 authentication_error", None);
        assert_eq!((rejected.code, rejected.title.as_str()), (FailureClass::Auth, "Not authenticated"));
        for refused in ["HTTP 401 Not logged in", "HTTP 401 Not logged in · Please run /login"] {
            let got = classify(Some(1), None, refused, None);
            assert_eq!((got.code, got.title.as_str()), (FailureClass::Auth, "Not authenticated"), "{refused}");
        }
        // Claude Code's words for a key the provider refused behind a gateway: only the frame says it was sent.
        let frame = serde_json::json!({ "type": "result", "is_error": true, "api_error_status": 401, "result": "Not logged in · Please run /login" });
        let got = classify(Some(1), None, "", Some(&frame));
        assert_eq!((got.code, got.title.as_str()), (FailureClass::Auth, "Not authenticated"));
        // Another tool's words about its own sign-in are not the agent's.
        let other_tool = classify(Some(1), None, "You are not logged into any GitHub hosts.", None);
        assert_ne!(other_tool.code, FailureClass::Auth);
    }

    /// Pi refuses `session/new` with this until a provider is signed in: the pane then offers "Log in".
    #[test]
    fn a_harness_that_requires_authentication_is_auth_but_a_proxy_is_not() {
        let refused = r#"{"code":-32000,"message":"Authentication required","data":{"authMethods":[]}}"#;
        assert_eq!(classify(None, None, refused, None).code, FailureClass::Auth);
        let proxy = "HTTP 407 Proxy Authentication Required";
        assert_ne!(classify(None, None, proxy, None).code, FailureClass::Auth);
    }

    /// An agent's brokered AWS access is for its own reads: a model request made with it is refused, and the pane says so in
    /// plain words with no account, role or resource from the provider's message.
    #[test]
    fn a_bedrock_refusal_of_an_agents_own_aws_access_reads_as_a_model_that_is_not_available() {
        let raw = "Internal error: AccessDeniedException: User: PRINCIPAL is not authorized to perform: bedrock:InvokeModelWithResponseStream \
                   on resource: RESOURCE";
        let f = classify(None, None, raw, None);
        assert_eq!(f.title, "This model isn't available to this agent");
        assert!(!f.retryable);
        let shown = format!("{} {}", f.title, f.detail);
        assert!(!shown.contains("PRINCIPAL") && !shown.contains("RESOURCE") && f.stderr_tail.is_empty(), "{shown}");
        // A gateway refusal keeps its own wording.
        assert_eq!(classify(None, None, "Bedrock refused the request", None).code, FailureClass::RouteRefused);
    }

    #[test]
    fn invalid_authentication_credentials_is_auth() {
        let f = classify(Some(0), None, "invalid authentication credentials", None);
        assert_eq!(f.code, FailureClass::Auth);
    }

    #[test]
    fn api_error_colon_401_is_auth() {
        // "API Error: 401" lowercased → "api error: 401" → matches "error: 401".
        let f = classify(Some(0), None, "api error: 401 invalid authentication credentials", None);
        assert_eq!(f.code, FailureClass::Auth);
    }

    /// #3577: the gate's deleted-agent refusal gets its own class and no
    /// Retry — a retry is refused identically, a dead end.
    #[test]
    fn spawn_gate_agent_deleted_is_its_own_class_and_not_retryable() {
        let msg = crate::identity::resolver::SpawnGateError::AgentDeleted {
            agent_id: "uid-x".to_string(),
        }
        .to_string();
        let f = classify(None, None, &msg, None);
        assert_eq!(f.code, FailureClass::AgentDeleted);
        assert!(!f.retryable);
    }

    /// SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24 Phase 2: a refusal because
    /// the agent runs elsewhere gets its own class — the row offers Take
    /// over, never a Retry that is refused identically.
    #[test]
    fn a_single_live_instance_refusal_is_its_own_class() {
        let msg = crate::backend::agent_admission::denied_message("Agent3", None);
        let f = classify(None, None, &msg, None);
        assert_eq!(f.code, FailureClass::LiveElsewhere);
        assert_eq!(f.title, "Running in another AgentMux instance");
        assert_eq!(f.detail, msg, "the detail is the refusal itself, naming the holder");
        assert!(!f.retryable);
        // Wrapped the way run_agent_turn persists it.
        let framed = format!("[AgentMux] {msg}");
        assert_eq!(classify(None, None, &framed, None).code, FailureClass::LiveElsewhere);
        let taken = "Agent3 was taken over by another AgentMux instance on this host (channel x).";
        assert_eq!(classify(None, None, taken, None).title, "Taken over by another AgentMux instance");
        assert_eq!(serde_json::to_value(FailureClass::LiveElsewhere).unwrap(), "live_elsewhere");
    }

    #[test]
    fn spawn_gate_missing_credentials_is_auth_not_unknown() {
        // Exact frame shape agent_handlers/input.rs emits for a
        // SpawnGateError::MissingCredentials refusal (identity/resolver/
        // errors.rs's Display impl) — before this branch existed, this
        // frame had no recognized keyword and fell through to
        // UnknownNonZero, which offers only "Retry" against a gate that
        // blocks every respawn identically: a permanently stuck pane with
        // no relogin affordance.
        let frame = json!({
            "type": "result",
            "is_error": true,
            "subtype": "error_during_execution",
            "error": { "message": "[AgentMux] no credentials for claude: the bound account was deleted or is unresolvable. Bind an account for this provider in Connectors → Accounts." }
        });
        let f = classify(Some(1), None, "", Some(&frame));
        assert_eq!(f.code, FailureClass::Auth);
        assert!(f.detail.contains("Claude"), "detail: {}", f.detail);
    }

    /// Both wordings of the refusal, an agent with no link and a link to a
    /// gone account, classify the same way, from the gate's own Display.
    #[test]
    fn spawn_gate_refusal_classifies_the_same_with_or_without_a_link() {
        use crate::identity::resolver::SpawnGateError;
        for linked in [false, true] {
            let refusal = SpawnGateError::MissingCredentials { provider: "codex".to_string(), linked };
            let frame = json!({
                "type": "result",
                "is_error": true,
                "subtype": "error_during_execution",
                "error": { "message": format!("[AgentMux] {refusal}") }
            });
            let f = classify(Some(1), None, "", Some(&frame));
            assert_eq!(f.code, FailureClass::Auth, "linked={linked}: {refusal}");
            assert!(f.detail.contains("Codex"), "linked={linked}: {}", f.detail);
        }
        let unlinked = SpawnGateError::MissingCredentials { provider: "claude".to_string(), linked: false };
        assert!(!unlinked.to_string().contains("deleted"), "{unlinked}");
    }

    #[test]
    fn spawn_gate_missing_credentials_from_before_the_armory_split_still_classifies() {
        // A failure recorded while the message still said "in the Armory".
        let frame = json!({
            "type": "result",
            "is_error": true,
            "subtype": "error_during_execution",
            "error": { "message": "[AgentMux] no credentials for codex: the bound account was deleted or is unresolvable. Bind an account for this provider in the Armory." }
        });
        let f = classify(Some(1), None, "", Some(&frame));
        assert_eq!(f.code, FailureClass::Auth);
        assert!(f.detail.contains("Codex"), "detail: {}", f.detail);
    }

    #[test]
    fn spawn_gate_missing_credentials_names_the_actual_provider_not_claude() {
        // codex P2 on PR #2413: this branch matches EVERY oauth-class
        // provider's refusal, not just Claude's — a prior version
        // hardcoded "No Claude account is bound" regardless of which
        // provider the gate actually named.
        let frame = json!({
            "type": "result",
            "is_error": true,
            "subtype": "error_during_execution",
            "error": { "message": "[AgentMux] no credentials for gemini: the bound account was deleted or is unresolvable. Bind an account for this provider in Connectors → Accounts." }
        });
        let f = classify(Some(1), None, "", Some(&frame));
        assert_eq!(f.code, FailureClass::Auth);
        assert!(f.detail.contains("Gemini"), "detail: {}", f.detail);
        assert!(!f.detail.contains("Claude"), "detail: {}", f.detail);
    }

    #[test]
    fn spawn_gate_ambient_home_dir_is_auth_not_unknown() {
        // docs/specs/SPEC_BLOCK_AMBIENT_HOME_DIR_IDENTITY_BINDING_2026_08_25.md
        // — same "must not fall through to a dead-end Retry" reasoning as
        // the MissingCredentials branch above, for the sibling
        // AmbientHomeDirNotAllowed gate refusal (identity/resolver/errors.rs).
        let frame = json!({
            "type": "result",
            "is_error": true,
            "subtype": "error_during_execution",
            "error": { "message": "[AgentMux] this agent's claude identity points directly at your personal claude config directory (C:\\Users\\user\\.claude) instead of an isolated AgentMux account — AgentMux no longer allows spawning an agent against your own global CLI login. Re-bind this identity to an isolated account in Connectors \u{2192} Accounts (delete the current claude account and log in again to create a fresh, isolated one), then retry." }
        });
        let f = classify(Some(1), None, "", Some(&frame));
        assert_eq!(f.code, FailureClass::Auth);
        assert!(!f.retryable, "a bare retry can never succeed against this gate");
        assert!(f.detail.contains("Claude"), "detail: {}", f.detail);
        assert!(f.title.to_lowercase().contains("identity"), "title: {}", f.title);
    }

    #[test]
    fn spawn_gate_ambient_home_dir_names_the_actual_provider_not_claude() {
        let frame = json!({
            "type": "result",
            "is_error": true,
            "subtype": "error_during_execution",
            "error": { "message": "[AgentMux] this agent's codex identity points directly at your personal codex config directory (/home/user/.codex) instead of an isolated AgentMux account — AgentMux no longer allows spawning an agent against your own global CLI login. Re-bind this identity to an isolated account in Connectors \u{2192} Accounts (delete the current codex account and log in again to create a fresh, isolated one), then retry." }
        });
        let f = classify(Some(1), None, "", Some(&frame));
        assert_eq!(f.code, FailureClass::Auth);
        assert!(f.detail.contains("Codex"), "detail: {}", f.detail);
        assert!(!f.detail.contains("Claude"), "detail: {}", f.detail);
    }

    #[test]
    fn spawn_gate_claude_md_seed_failed_is_auth_not_unknown() {
        // docs/specs/SPEC_ISOLATE_HOST_CLAUDE_MD_2026_08_31.md — ReAgent P2
        // on PR #2854: this newer SpawnGateError variant had no
        // classification branch, so it fell through to the generic
        // UnknownNonZero "Agent failed" instead of the guidance its own
        // Display text already carries. Same "must not fall through to a
        // dead-end Retry" reasoning as its MissingCredentials/
        // AmbientHomeDirNotAllowed siblings above.
        let frame = json!({
            "type": "result",
            "is_error": true,
            "subtype": "error_during_execution",
            "error": { "message": "[AgentMux] could not isolate this agent's claude config directory (C:\\Users\\user\\.agentmux\\shared\\identities\\id-1\\claude): permission denied. Refusing to spawn with an unprotected config dir — retry, and check the directory's permissions if it persists." }
        });
        let f = classify(Some(1), None, "", Some(&frame));
        assert_eq!(f.code, FailureClass::Auth);
        assert!(!f.retryable, "a bare retry may not succeed against a persistent permissions issue");
        assert!(f.detail.contains("Claude"), "detail: {}", f.detail);
        assert!(f.title.to_lowercase().contains("isolate"), "title: {}", f.title);
    }

    #[test]
    fn spawn_gate_claude_md_seed_failed_names_the_actual_provider_not_claude() {
        let frame = json!({
            "type": "result",
            "is_error": true,
            "subtype": "error_during_execution",
            "error": { "message": "[AgentMux] could not isolate this agent's codex config directory (/home/user/.agentmux/shared/providers/codex): permission denied. Refusing to spawn with an unprotected config dir — retry, and check the directory's permissions if it persists." }
        });
        let f = classify(Some(1), None, "", Some(&frame));
        assert_eq!(f.code, FailureClass::Auth);
        assert!(f.detail.contains("Codex"), "detail: {}", f.detail);
        assert!(!f.detail.contains("Claude"), "detail: {}", f.detail);
    }

    #[test]
    fn extract_claude_md_seed_provider_reads_the_provider_out_of_the_gate_wording() {
        assert_eq!(
            extract_claude_md_seed_provider(
                "could not isolate this agent's gemini config directory (/x): some io error."
            ),
            Some("gemini".to_string()),
        );
    }

    #[test]
    fn extract_claude_md_seed_provider_returns_none_on_wording_mismatch() {
        assert_eq!(extract_claude_md_seed_provider("some unrelated error text"), None);
    }

    #[test]
    fn extract_ambient_home_provider_reads_the_provider_out_of_the_gate_wording() {
        assert_eq!(
            extract_ambient_home_provider(
                "this agent's gemini identity points directly at your personal gemini config directory (/x)."
            ),
            Some("gemini".to_string()),
        );
    }

    #[test]
    fn extract_ambient_home_provider_returns_none_on_wording_mismatch() {
        assert_eq!(extract_ambient_home_provider("some unrelated error text"), None);
    }

    #[test]
    fn capitalize_provider_title_cases_the_raw_id() {
        assert_eq!(capitalize_provider("claude"), "Claude");
        assert_eq!(capitalize_provider("gemini"), "Gemini");
        assert_eq!(capitalize_provider(""), "");
    }

    #[test]
    fn spawn_gate_injection_unavailable_is_not_auth() {
        // The gate's OTHER error variant — a task-join/panic failure, not a
        // credentials problem — must not be swept into the same match.
        let frame = json!({
            "type": "result",
            "is_error": true,
            "subtype": "error_during_execution",
            "error": { "message": "[AgentMux] credential injection could not run (panic); the spawn was refused rather than falling back to the global CLI login. Retry, and check `muxlog auth` if it persists." }
        });
        let f = classify(Some(1), None, "", Some(&frame));
        assert_eq!(f.code, FailureClass::UnknownNonZero);
    }

    #[test]
    fn result_frame_max_turns_subtype() {
        let frame = json!({ "type": "result", "is_error": true, "subtype": "error_max_turns" });
        let f = classify(Some(0), None, "", Some(&frame));
        assert_eq!(f.code, FailureClass::MaxTurns);
    }

    #[test]
    fn result_frame_error_message_feeds_classification() {
        // CLI reported an overload on stdout but exited 0 — must still
        // classify, not fall through to NoOutput.
        let frame = json!({
            "type": "result",
            "is_error": true,
            "subtype": "error_during_execution",
            "error": { "message": "overloaded_error: upstream busy" }
        });
        let f = classify(Some(0), None, "", Some(&frame));
        assert_eq!(f.code, FailureClass::Overloaded);
    }

    #[test]
    fn tail_lines_keeps_last_lines_char_safe() {
        let s = (0..100).map(|i| format!("line{i}")).collect::<Vec<_>>().join("\n");
        let t = tail_lines(&s, 5, 1000);
        assert_eq!(t.lines().count(), 5);
        assert!(t.contains("line99"));
        assert!(!t.contains("line0\n"));
    }

    #[test]
    fn extract_spawn_gate_provider_reads_the_provider_out_of_the_gate_wording() {
        assert_eq!(
            extract_spawn_gate_provider(
                "no credentials for codex: the bound account was deleted or is unresolvable."
            ),
            Some("codex".to_string()),
        );
    }

    #[test]
    fn extract_spawn_gate_provider_returns_none_on_wording_mismatch() {
        assert_eq!(extract_spawn_gate_provider("some unrelated error text"), None);
    }

    /// The agent is open in another pane of this AgentMux: its own class, with that pane's block,
    /// and never a Retry (the refusal is identical while the holder runs).
    #[test]
    fn open_in_another_pane_is_its_own_class_naming_the_holder() {
        let msg = "This conversation is already open in another pane (block 96a441d2). Close it there, or switch to it, instead of opening a second copy.";
        let f = classify(None, None, msg, None);
        assert_eq!(f.code, FailureClass::OpenInOtherPane);
        assert_eq!(f.holder_block_id.as_deref(), Some("96a441d2"));
        assert!(!f.retryable);
        let framed = classify(None, None, &format!("[AgentMux] {msg}"), None);
        assert_eq!(framed.holder_block_id.as_deref(), Some("96a441d2"));
        assert_eq!(serde_json::to_value(FailureClass::OpenInOtherPane).unwrap(), "open_in_other_pane");
        assert_eq!(serde_json::to_value(&f).unwrap()["holderBlockId"], "96a441d2");
        // The closing variant is a wait, not a pane to go to.
        let closing = "This conversation's previous process (block 96a441d2) is still shutting down. Try again in a few seconds.";
        assert_eq!(classify(None, None, closing, None).holder_block_id, None);
    }

    #[test]
    fn serializes_snake_case_code_camel_fields() {
        let f = classify(Some(1), None, "Rate limited", None);
        let v = serde_json::to_value(&f).unwrap();
        assert_eq!(v["code"], json!("rate_limited"));
        assert_eq!(v["retryable"], json!(true));
        assert!(v.get("stderrTail").is_some(), "camelCase stderrTail expected: {v}");
    }

    #[test]
    fn a_turn_the_cli_found_cut_off_is_an_ordinary_end_of_turn_with_a_plain_text() {
        let raw = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"s1","errors":["Error [ede_diagnostic] result_type=user last_content_type=n/a stop_reason=tool_use"]}"#;
        let (diagnostic, plain) = plain_cut_off(raw).expect("a cut-off turn");
        assert!(diagnostic.starts_with("Error [ede_diagnostic] result_type=user"), "{diagnostic}");
        let frame: Value = serde_json::from_str(&plain).unwrap();
        assert_eq!(frame["is_error"], Value::Bool(false));
        assert_eq!(frame["result"], CUT_OFF_TEXT);
        assert_eq!(frame["session_id"], "s1", "the rest of the line is kept");
        assert!(frame.get("errors").is_none(), "{plain}");
        assert!(!plain.contains("ede_diagnostic"), "{plain}");
        // The text can be in `result` too.
        let in_result = r#"{"type":"result","is_error":true,"result":"Error [ede_diagnostic] result_type=user last_content_type=n/a stop_reason=tool_use"}"#;
        assert!(plain_cut_off(in_result).is_some());
    }

    #[test]
    fn a_turn_cut_off_before_the_model_wrote_anything_is_an_ordinary_end_of_turn_too() {
        // What an upgrade restart left in a pane: the last entry was the user's message.
        let raw = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"s1","errors":["Error [ede_diagnostic] result_type=user last_content_type=n/a stop_reason=null"]}"#;
        let (diagnostic, plain) = plain_cut_off(raw).expect("a cut-off turn");
        assert!(diagnostic.contains("stop_reason=null"), "{diagnostic}");
        let frame: Value = serde_json::from_str(&plain).unwrap();
        assert_eq!(frame["is_error"], Value::Bool(false));
        assert_eq!(frame["result"], CUT_OFF_BEFORE_OUTPUT_TEXT);
        assert_eq!(frame["session_id"], "s1");
        assert!(!plain.contains("ede_diagnostic"), "{plain}");
        // A null stop reason after an assistant entry is not this case.
        assert!(plain_cut_off(r#"{"type":"result","is_error":true,"result":"Error [ede_diagnostic] result_type=assistant last_content_type=text stop_reason=null"}"#).is_none());
    }

    #[test]
    fn only_that_diagnostic_on_a_result_line_is_rewritten() {
        // A real failure stays a failure.
        assert!(plain_cut_off(r#"{"type":"result","is_error":true,"result":"API Error: 529 overloaded"}"#).is_none());
        // Another diagnostic (not a pending tool call) stays as it is.
        assert!(plain_cut_off(r#"{"type":"result","is_error":true,"result":"Error [ede_diagnostic] result_type=assistant stop_reason=end_turn"}"#).is_none());
        // Not a result line: an assistant that quotes it is left alone.
        assert!(plain_cut_off(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Error [ede_diagnostic] stop_reason=tool_use"}]}}"#).is_none());
        assert!(plain_cut_off("not json [ede_diagnostic]").is_none());
        assert!(plain_cut_off(r#"{"type":"result","is_error":false,"result":"done"}"#).is_none());
        // A turn that finished and quotes the diagnostic in its answer is not one that was cut off.
        assert!(plain_cut_off(r#"{"type":"result","subtype":"success","is_error":false,"result":"The CLI said Error [ede_diagnostic] result_type=user stop_reason=tool_use"}"#).is_none());
    }
}

/// The one line of `text` that carries a single-live-instance refusal, with
/// any `[AgentMux] ` prefix removed — the row's detail. Falls back to the
/// whole trimmed text.
fn frame_or_stderr_line(text: &str) -> &str {
    text.lines()
        .find(|l| crate::backend::agent_admission::is_admission_refusal(l))
        .map(|l| l.trim().trim_start_matches("[AgentMux]").trim())
        .unwrap_or_else(|| text.trim())
}
