// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's use of a Vault entry, waiting for the person to allow it
//! (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §6.4).
//!
//! The agent asks (`Browser` `fill` with `vault`); every window shows the person
//! the entry, the site and the field; their answer reaches srv only through the
//! host's Vault route. An agent can ask; it can never answer.
//!
//! srv keeps each request's deadline
//! (SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01.md §5): a use of an
//! API key, login or note goes ahead once if nobody answers in [`VETO`]; any
//! other entry, and a value the person must type, waits for a yes until the
//! request's own wait runs out, and is then denied. The person's activity in the
//! request holds its countdown ([`Uses::hold`]).
//!
//! Silence is a yes only while srv is there to hear a no: it decides [`MARGIN`]
//! after the countdown ends, and if it finds it stood still (more than [`LATE`]
//! past that), a new countdown of [`HOLD`] starts first. With less than that left
//! of the request's own wait, the use needs a yes.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::Serialize;
use tokio::sync::oneshot;

#[derive(Debug, Clone, Default, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct UseRequest {
    pub id: String,
    /// The agent, as its verified identity names it.
    pub agent: String,
    /// The asking agent's permanent id, empty when it has none. A window finds an agent's own row by this, never
    /// by a name, which two agents can share.
    pub agent_uid: String,
    /// The asking agent's own pane, where the person answers it; empty when it
    /// has none.
    pub block_id: String,
    /// The asking agent's own pane, whether or not a window shows it: its card is there the moment the pane opens (the
    /// toast's "Go to agent"). `block_id` stays empty while no window shows the pane, for the lists that ask in every window.
    pub pane: String,
    pub entry_id: String,
    pub entry_label: String,
    /// What is being filled: "Card number", "Social Security number".
    pub what: String,
    /// The site the field is on (its frame's origin).
    pub origin: String,
    /// The page's own origin, when the field is in another site's frame (a payment provider's hosted field): the question
    /// is then about that frame on that page, and "Always" is for the pair. Empty for a field of the page itself.
    pub page: String,
    /// The field, as a person reads it.
    pub field: String,
    /// Whether "Always on this site" is offered: only when the field looks like
    /// what the entry is.
    pub offer_always: bool,
    /// With `offer_always`: "Always" is this agent's own standing grant for this entry (see `agent_grants`): the card says
    /// "Accept always for <agent>", on this site for a fill. Not set where "Always" is for any agent on a site.
    pub agent_grant: bool,
    /// Why the person is being asked: it is a new site, or the field doesn't look
    /// like what the entry is.
    pub reason: String,
    /// The agent's own reason for asking, one line of at most 300 characters; shown as "<agent> says: ...",
    /// never used to decide anything. Empty for a use no agent asked for.
    pub agent_reason: String,
    /// There is no entry yet: the person types the value in the prompt, and may
    /// keep it in the Vault (spec section 6.5).
    pub needs_value: bool,
    /// The kind of entry that would be kept, when `needs_value`.
    pub kind: String,
    /// A command the agent runs with the value in its environment (spec section 7.3);
    /// empty for a web form. `origin` and `field` are then empty too.
    pub command: String,
    /// The command's working directory, when `command` is set.
    pub cwd: String,
    /// What `command` prints replaces the entry's value (`capture`); nothing is
    /// given to the command.
    pub replaces: bool,
    /// An agent's sign-in with a saved `login` (`Browser` `signin`): `field` is
    /// then the masked user name, and "Always" is for this agent on this site.
    pub signin: bool,
    /// With `signin`: the login belongs to another profile and the person shared it with this agent, which uses it in
    /// its own profile. Not sent to the pane: only srv reads it, to answer a card whose share was removed.
    #[serde(skip)]
    #[ts(skip)]
    pub shared: bool,
    /// A use that never goes ahead when nobody answers, whatever its kind: a one-time code (a second factor) is typed only
    /// on the person's yes or on the agent's reason. Only srv reads it.
    #[serde(skip)]
    #[ts(skip)]
    pub silence_is_no: bool,
    /// An agent's use of a passkey at a page (`Browser` `passkey`): the one use a passkey has, and the only use `no_card` lets
    /// go ahead on one. The key goes from the Vault to the browser, never to the agent. Only srv reads it.
    #[serde(skip)]
    #[ts(skip)]
    pub passkey: bool,
    /// An agent asks the person to share a login with it (`Vault` `share`): `origin` is the login's site and `field`
    /// its user name as the card shows it. Never goes ahead on silence, and offers "Always" only with `prompt`.
    pub share: bool,
    /// With `share`: the login answers a site's HTTP prompt or a proxy's, which the browser answers itself in the
    /// agent's own profile. "Always" then means the browser answers it there without asking again.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub prompt: Option<UseHttpPrompt>,
    /// An agent's new account on a sign-up form (`Browser` `generate_password`): the
    /// Vault makes the password. There is no entry yet; `origin` is the site.
    pub account: bool,
    /// With `account`: the form changes the password of an account that already exists (a
    /// `current-password` field, §7.3), so the Vault keeps the old one and the question has no "Always".
    pub change: bool,
    /// With `change`: the agent typed the new password itself and the site has taken it, so the question is whether to
    /// save it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub agent_typed: bool,
    #[ts(type = "number")]
    pub requested_ms: u64,
    /// When silence decides: it goes ahead then if `goes_ahead`, else it is
    /// denied. Set by [`Uses::ask`]; a hold moves it.
    #[ts(type = "number")]
    pub deadline_ms: u64,
    /// The latest a hold can move `deadline_ms` to: the request's own wait.
    #[ts(type = "number")]
    pub expires_ms: u64,
    /// Nobody answering lets it go ahead, once.
    pub goes_ahead: bool,
    /// The agent that set the entry's value, when an agent had the Vault read it (an import or a capture) and the person has
    /// not seen it yet (`agent_set`); empty for any other use. Such a use never goes ahead on silence, offers no *Always*, and
    /// the card says who set the value and when.
    pub set_by: String,
    /// When `set_by` set it, in ms.
    #[ts(type = "number")]
    pub set_ms: u64,
    /// What `set_by` set: `value`, `site` or `value and site` (a site, realm or proxy an agent chose for a login).
    pub set_what: String,
    /// A secret an agent wants copied into the Vault from another service (`Vault` `import`); never goes ahead on silence.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub import: Option<UseImport>,
    /// The cards the person may pick from, when the agent named none or named one the person may swap
    /// (`Browser` `fill` of a whole card): none for any other use. `entry_id` is the one preselected, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub choices: Option<Vec<UseChoice>>,
    /// Standing grants a late "Always" still saves after the caller has stopped waiting. Not sent to the pane.
    /// Empty when "Always" saves no grant.
    #[serde(skip)]
    #[ts(skip)]
    pub standing: Vec<StandingGrant>,
    /// The silence task is not started, so the caller's own wait can end first. A request the person is shown leaves it false.
    #[serde(skip)]
    #[ts(skip)]
    pub no_silence: bool,
}

/// The HTTP prompt a shared sign-in answers, as the person reads it: the realm the site names (empty when it names
/// none) and whether the prompt is a proxy's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct UseHttpPrompt {
    pub realm: String,
    pub proxy: bool,
}

/// One standing grant a late "Always" can still save. `key` is the grants-table key the in-time path writes.
/// `updated_at` set means the entry must still be as the person was shown it.
#[derive(Debug, Clone, PartialEq)]
pub struct StandingGrant {
    pub entry_id: String,
    pub label: String,
    pub key: String,
    pub created_at: i64,
    pub updated_at: Option<i64>,
    /// Save only when the answer names this entry. A late Always with no chosen card skips it.
    pub only_if_chosen: bool,
    /// When set, the grant is this agent's own, and that grant's history line is written with it.
    pub agent: Option<StandingAgent>,
}

/// The agent a [`StandingGrant`] is kept for. `what` is `agent_grants::FILL` or `agent_grants::COMMAND`.
#[derive(Debug, Clone, PartialEq)]
pub struct StandingAgent {
    pub uid: String,
    pub name: String,
    pub what: &'static str,
    pub scope: String,
}

/// One card of a picker: what the person reads of it, never a number.
#[derive(Debug, Clone, Default, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct UseChoice {
    /// The entry's id.
    pub id: String,
    pub label: String,
    /// "Visa •••• 4242, expires 03/27", or "…, expired 03/2026".
    pub detail: String,
    /// Past its month: "Always" is never offered for it.
    pub expired: bool,
    /// The person's default card.
    pub default: bool,
}

/// What an import copies, as the person reads it: where from, and where to. Nothing of the value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct UseImport {
    /// The service the secret is read from, e.g. "AWS Secrets Manager".
    pub service: String,
    pub secret: String,
    /// The field of a JSON secret, when one is picked; empty for the whole secret.
    pub key: String,
    pub region: String,
    /// What the read runs under: an AWS grant (a container agent) or a profile on this computer (a native one); empty
    /// for this computer's default login.
    pub profile: String,
    /// `profile` is a grant AgentMux mints a session for, not a profile on this computer.
    pub grant: bool,
    /// The Vault it goes into.
    pub vault: String,
    /// It replaces the value of the entry (`entry_id`), the old one kept as a version.
    pub replaces: bool,
    /// A new login's user name is read from this field of the same secret; empty when the import makes no login.
    pub user_key: String,
    /// The site the new login is saved for; empty for none.
    pub site: String,
    /// The agent asked for the new login to be shared with it: the card says so, with a tick the person can remove.
    pub share: bool,
}

/// How long a use that may go ahead on silence waits for a Deny.
pub const VETO: Duration = Duration::from_secs(30);
/// How long the person's last activity in a request holds its countdown.
pub const HOLD: Duration = Duration::from_secs(15);
/// How long past the end of a countdown silence decides, so a Deny pressed at the last moment arrives.
pub const MARGIN: Duration = Duration::from_secs(2);
/// Later than this past when silence was to decide, and srv stood still (the computer slept, the process was
/// suspended): an answer may be waiting unread. [`MARGIN`] and this stay under the caller's grace past its own wait.
pub const LATE: Duration = Duration::from_millis(1500);

/// Whether a use of a `kind` entry goes ahead when nobody answers: an API
/// key, a login or a note does; an ID, a card or a bank account never does,
/// nor does a value only the person can type.
pub fn goes_ahead_on_silence(kind: &str, needs_value: bool) -> bool {
    !needs_value && matches!(kind, "api-key" | "login" | "note")
}

/// What a drone's actor starts with: `drone:<id>`. A drone is not an agent a person is watching.
pub const DRONE_ACTOR: &str = "drone:";

/// Whether `req` goes ahead when nobody answers: [`goes_ahead_on_silence`], and never a copy of a secret from elsewhere
/// nor a new account (an agent makes one only on the person's yes), nor a
/// value an agent had the Vault read that the person has not seen, nor a drone's use: the 30 s rule assumes the person is at the desk while an agent works, and a drone often runs
/// unattended (at night, on a webhook), so for it silence is a no.
pub fn goes_ahead(req: &UseRequest) -> bool {
    req.import.is_none()
        && !req.account
        && !req.share
        && req.set_by.is_empty()
        && !req.silence_is_no
        && !req.agent.starts_with(DRONE_ACTOR)
        && goes_ahead_on_silence(&req.kind, req.needs_value)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Once,
    Always,
    Deny,
}

impl Decision {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "once" => Some(Self::Once),
            "always" => Some(Self::Always),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

/// Who decided a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Person,
    /// Nobody answered by its deadline.
    Silence,
    /// Too many of this agent's requests waited, and this was the oldest.
    Crowded,
}

/// What the person answered. `value` is what they typed when the entry didn't
/// exist; it lives only as long as the fill does.
pub struct UseAnswer {
    pub decision: Decision,
    pub value: Option<zeroize::Zeroizing<String>>,
    /// Keep the typed value in the Vault.
    pub save: bool,
    pub by: By,
    /// The card the person picked (an entry id from the request's `choices`), for a whole-card fill.
    pub choice: Option<String>,
    /// Whether the person left the share of an import's new login ticked; none for any other use.
    pub share: Option<bool>,
}

impl UseAnswer {
    pub fn of(decision: Decision) -> Self {
        Self { decision, value: None, save: false, by: By::Person, choice: None, share: None }
    }

    fn by(decision: Decision, by: By) -> Self {
        Self { by, ..Self::of(decision) }
    }
}

/// How a use request ended, as its caller tells the agent and the Activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Once,
    Always,
    /// Nobody answered in [`VETO`], so it went ahead, once.
    WentAhead,
    Denied,
    /// An entry that needs a yes, and nobody gave one.
    Expired,
    Crowded,
    /// The caller stopped waiting before srv decided.
    NoAnswer,
    /// An agent's use that goes ahead with no card needs the agent's reason, and had none (`no_card`).
    NeedsReason,
    /// An agent's use that goes ahead with no card was over the agent's pace for uses (`use_pace`): the minutes until it has room.
    OverPace(u32),
    /// An agent's use of a login at a site the login is not saved for: refused, not asked. The agent records the site first
    /// (`update`, which leaves its own line) and uses it again (`no_card`).
    WrongPlace,
    /// The person switched this agent off from using the Vault, for every entry or for this one (`agent_off`): refused, not asked.
    Off,
}

impl Ended {
    /// `answer` as it came, or `None` if the caller's own wait ran out.
    pub fn of(answer: Option<&UseAnswer>) -> Self {
        match answer.map(|a| (a.decision, a.by)) {
            None => Self::NoAnswer,
            Some((Decision::Once, By::Silence)) => Self::WentAhead,
            Some((Decision::Once, _)) => Self::Once,
            Some((Decision::Always, _)) => Self::Always,
            Some((Decision::Deny, By::Silence)) => Self::Expired,
            Some((Decision::Deny, By::Crowded)) => Self::Crowded,
            Some((Decision::Deny, By::Person)) => Self::Denied,
        }
    }

    /// Whether the caller writes a line for this ending: a refusal for a missing reason or the pace is written at most a
    /// few times an hour per agent, so an agent that keeps asking cannot fill an entry's history with its refusals.
    pub fn is_noted(self, agent: &str, now: i64) -> bool {
        !matches!(self, Self::NeedsReason | Self::OverPace(_) | Self::WrongPlace | Self::Off) || super::pace::pace().may_note_refusal(agent, now)
    }

    pub fn allowed(self) -> bool {
        matches!(self, Self::Once | Self::Always | Self::WentAhead)
    }

    /// The Activity line's outcome, saying who decided (spec §5.2).
    pub fn outcome(self) -> &'static str {
        match self {
            Self::Once | Self::Always | Self::WentAhead => "done",
            Self::Denied => "denied",
            Self::Expired => "expired",
            Self::Crowded => "dropped",
            Self::NoAnswer => "timed out",
            Self::NeedsReason | Self::OverPace(_) | Self::WrongPlace | Self::Off => "refused",
        }
    }

    /// What the agent is told when it didn't go ahead; `nothing` says what
    /// didn't happen ("nothing was typed").
    pub fn refusal(self, nothing: &str) -> String {
        match self {
            Self::Expired => format!("this use goes ahead only on a yes, and nobody gave one: {nothing}; ask the person"),
            Self::Crowded => format!("too many of your Vault requests were waiting, and this was the oldest: {nothing}; ask again"),
            Self::NoAnswer => format!("the person didn't answer in time: {nothing}; ask again when they are there"),
            Self::NeedsReason => format!("say what this is for: a use of the Vault goes ahead without a card only with your reason, which is written in the entry's record: {nothing}; ask again with a reason"),
            Self::WrongPlace => format!("this isn't used at that place (a site it isn't saved for, or a frame of another site than its page): {nothing}; record the place first with Vault update (a login's site, or also_sites for a further origin; an api-key's service as a host): a site of the same domain as one the entry has is added at once and recorded, any other goes to the super agent first; then use it again"),
            Self::Off => format!("{}: {nothing}; ask the person to turn you back on in the Vault", super::agent_off::REFUSAL),
            Self::OverPace(minutes) => format!("this agent has used the Vault more than its pace allows for now: {nothing}; there is room again in about {minutes} minute(s)"),
            _ => format!("the person said no: {nothing}"),
        }
    }
}

/// The Activity outcome of a use nobody answered that went ahead, on a line of
/// its own before the use's own line: the Vault pane filters these.
pub const WENT_AHEAD_OUTCOME: &str = "approved: no answer in 30 s";
/// What the agent is told when its use went ahead on silence.
pub const WENT_AHEAD: &str = "no one answered in 30 s, so it went ahead";

#[derive(Default)]
pub struct Uses {
    pending: Mutex<Vec<(UseRequest, oneshot::Sender<UseAnswer>)>>,
}

pub fn uses() -> &'static Uses {
    static USES: OnceLock<Uses> = OnceLock::new();
    USES.get_or_init(Uses::default)
}

/// When silence next has something to do for a request, and whether its deadline was just moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Look {
    at: u64,
    moved: bool,
}

/// When silence decides `r`.
fn decides_at(r: &UseRequest) -> u64 {
    r.deadline_ms.saturating_add(if r.goes_ahead { ms(MARGIN) } else { 0 })
}

/// At most this many of one agent's wait at once; its oldest is denied.
const MAX_PER_AGENT: usize = 16;
/// At most this many wait at once. A new one when they do pushes out its own
/// agent's oldest, never another agent's: with none of its own, it is denied.
const MAX_PENDING: usize = 64;

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

impl Uses {
    /// Asks the person; `wait` is how long the caller waits at most. Sets the
    /// request's deadline, and decides it on silence when that passes.
    pub fn ask(&'static self, req: UseRequest, wait: Duration) -> oneshot::Receiver<UseAnswer> {
        self.ask_watched(req, wait, || {})
    }

    /// [`Uses::ask`], calling `moved` when silence's own task moves the request's deadline, so the windows
    /// can be told of the new countdown.
    pub fn ask_watched(&'static self, req: UseRequest, wait: Duration, moved: impl Fn() + Send + 'static) -> oneshot::Receiver<UseAnswer> {
        let no_silence = req.no_silence;
        let (rx, id) = self.enqueue(req, wait, agentmux_common::time::now_ms_u64());
        // A test that has to see the caller's own timeout: silence would answer inside the grace.
        if no_silence {
            return rx;
        }
        if let (Some(id), Ok(rt)) = (id, tokio::runtime::Handle::try_current()) {
            rt.spawn(async move {
                let mut at = self.get(&id).map(|r| decides_at(&r));
                while let Some(next) = at {
                    let now = agentmux_common::time::now_ms_u64();
                    if next > now {
                        tokio::time::sleep(Duration::from_millis(next - now)).await;
                    }
                    let look = self.decide_unanswered(&id, agentmux_common::time::now_ms_u64());
                    if look.is_some_and(|l| l.moved) {
                        moved();
                    }
                    at = look.map(|l| l.at);
                }
            });
        }
        rx
    }

    /// Adds `req`, made at `now`, within the limits; the id to watch, if it waits.
    fn enqueue(&self, mut req: UseRequest, wait: Duration, now: u64) -> (oneshot::Receiver<UseAnswer>, Option<String>) {
        let (tx, rx) = oneshot::channel();
        req.goes_ahead = goes_ahead(&req);
        req.expires_ms = now.saturating_add(ms(wait));
        req.deadline_ms = if req.goes_ahead { now.saturating_add(ms(VETO)).min(req.expires_ms) } else { req.expires_ms };
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        pending.retain(|(_, tx)| !tx.is_closed());
        let own = pending.iter().filter(|(r, _)| r.agent == req.agent).count();
        if own >= MAX_PER_AGENT || (pending.len() >= MAX_PENDING && own > 0) {
            let i = pending.iter().position(|(r, _)| r.agent == req.agent).unwrap_or(0);
            let (_, oldest) = pending.remove(i);
            let _ = oldest.send(UseAnswer::by(Decision::Deny, By::Crowded));
        } else if pending.len() >= MAX_PENDING {
            let _ = tx.send(UseAnswer::by(Decision::Deny, By::Crowded));
            return (rx, None);
        }
        let id = req.id.clone();
        pending.push((req, tx));
        (rx, Some(id))
    }

    /// Decides `id` if silence's time for it has come by `now`: once if it may
    /// go ahead, else denied. `None` once nothing waits under `id`; else when to
    /// look again.
    fn decide_unanswered(&self, id: &str, now: u64) -> Option<Look> {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let i = pending.iter().position(|(r, _)| r.id == id)?;
        let r = &mut pending[i].0;
        let due = decides_at(r);
        if now < due {
            return Some(Look { at: due, moved: false });
        }
        // srv stood still: nobody has had the chance to say no, and a no may be waiting unread.
        if r.goes_ahead && now - due > ms(LATE) {
            let again = now.saturating_add(ms(HOLD));
            if again <= r.expires_ms {
                r.deadline_ms = again;
            } else {
                r.goes_ahead = false;
                r.deadline_ms = r.expires_ms;
            }
            if now < decides_at(r) {
                return Some(Look { at: decides_at(r), moved: true });
            }
        }
        let (r, tx) = pending.remove(i);
        let _ = tx.send(UseAnswer::by(if r.goes_ahead { Decision::Once } else { Decision::Deny }, By::Silence));
        None
    }

    /// The person is reading or acting in request `id`: its countdown holds
    /// until [`HOLD`] after now, never past its own wait. False if nothing
    /// waits under `id`.
    pub fn hold(&self, id: &str) -> bool {
        self.hold_at(id, agentmux_common::time::now_ms_u64())
    }

    fn hold_at(&self, id: &str, now: u64) -> bool {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let Some((r, _)) = pending.iter_mut().find(|(r, _)| r.id == id) else { return false };
        if r.goes_ahead {
            r.deadline_ms = r.deadline_ms.max(now.saturating_add(ms(HOLD))).min(r.expires_ms);
        }
        true
    }

    /// The request, for the host's answer to check against.
    pub fn get(&self, id: &str) -> Option<UseRequest> {
        let pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        pending.iter().find(|(r, _)| r.id == id).map(|(r, _)| r.clone())
    }

    /// The person's answer; false if nothing waits under `id` (answered, or the
    /// agent stopped waiting).
    pub fn answer(&self, id: &str, answer: UseAnswer) -> bool {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let Some(i) = pending.iter().position(|(r, _)| r.id == id) else { return false };
        let (_, tx) = pending.remove(i);
        tx.send(answer).is_ok()
    }

    /// The requests still waiting; one whose agent stopped waiting goes.
    pub fn list(&self) -> Vec<UseRequest> {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        pending.retain(|(_, tx)| !tx.is_closed());
        pending.iter().map(|(r, _)| r.clone()).collect()
    }

    /// Drops a request the agent gave up on.
    pub fn forget(&self, id: &str) {
        self.pending.lock().unwrap_or_else(|p| p.into_inner()).retain(|(r, _)| r.id != id);
    }
}

#[cfg(test)]
#[path = "uses_tests.rs"]
mod tests;
