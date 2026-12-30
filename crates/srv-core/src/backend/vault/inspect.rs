// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent can ask the Vault about an entry and about the Vault itself: `show`, `update` (details only),
//! `verify` and `health` (docs/specs/SPEC_VAULT_PARITY_ENTRY_HISTORY_REASONS_AND_IMPORT_2026_11_06.md §8). Every
//! answer is ids, names, states and counts: no sealed value, tail or hash of one. A problem line says what is wrong
//! in fixed words and never quotes a field's value.

use std::collections::BTreeMap;

use agentmux_common::time::now_ms;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use super::source_link::{self, Link};
use super::{agent_set, expiry, history, kinds, linked, record_line, seal, shares, signins, signups, validate, vaults, Line, Parts};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault_changes::DetailsKept;
use crate::backend::storage::vault::{VaultActivityRow, VaultRow, VALUE_SETTING};

/// The Activity action of a change to an entry's label, plain fields or tags.
pub const CHANGED_DETAILS: &str = "changed details";
/// An entry expiring within this many days counts as expiring soon.
const SOON_DAYS: i64 = 14;
/// An entry nobody has used for this long counts as unused.
const UNUSED_DAYS: i64 = 90;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// The Vault key, or why it couldn't be read: what `verify` and `health` open the sealed rows with.
pub type KeyResult = Result<seal::Key, String>;

/// Every entry in a Vault `agent` may use (`None`: one that isn't proven, which sees the Vaults open to every agent).
pub(super) fn usable(store: &Store, agent: Option<&str>) -> Result<Vec<VaultRow>, String> {
    let vaults = store.vaults().map_err(|e| e.to_string())?;
    let rows = store.vault_list().map_err(|e| e.to_string())?;
    Ok(rows.into_iter().filter(|r| vaults::open_to(vaults.iter().find(|v| v.id == r.vault_id), &r.vault_id, agent)).collect())
}

/// `id`'s entry if `agent` may use it; anything else is "no entry", as for an id that isn't there.
pub(super) fn entry_for(store: &Store, id: &str, agent: Option<&str>) -> Result<VaultRow, String> {
    let no_entry = || format!("no entry {id}");
    let row = store.vault_get(id.trim()).map_err(|e| e.to_string())?.ok_or_else(no_entry)?;
    if !vaults::entry_row_usable(store, &row.vault_id, agent)? {
        return Err(no_entry());
    }
    Ok(row)
}

fn fields_of(row: &VaultRow) -> BTreeMap<String, String> {
    serde_json::from_str(&row.fields).unwrap_or_default()
}

/// An entry as `show` gives it.
#[derive(Debug, Serialize, PartialEq)]
pub struct Shown {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub vault: String,
    pub fields: BTreeMap<String, String>,
    pub tags: Vec<String>,
    /// Which secret parts hold a value: names only. Empty when the Vault key can't open the entry (`readable` false).
    pub parts_set: Vec<String>,
    pub readable: bool,
    /// The date its value stops working, when it has one.
    pub expires: Option<String>,
    /// `none`, `ok`, `soon` (within 14 days) or `expired`.
    pub expiry: &'static str,
    pub days_left: Option<i64>,
    /// How many times its value was set (the version it is on now). 0 for an entry a file import made: its history
    /// has one summary line for the whole file, not one of its own.
    pub value_version: i64,
    /// Earlier values kept for 7 days.
    pub kept_versions: usize,
    pub created_at: i64,
    pub updated_at: i64,
    /// 0 when it was never used.
    pub last_used_at: i64,
    /// The entry is a link: it holds no value, and its fields say where the key lives and who reads it. A use of it is
    /// refused.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub link_only: bool,
    /// The entry is backed by AWS Secrets Manager: the Vault keeps no value, and each use reads it there.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub backed: bool,
    /// The newest check of the place its fields name, when there is one of the entry as it is now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<source_link::VaultSourceCheck>,
    /// A login the person shared with this agent's own browser profile (never with whom else, A8).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shared_with_you: bool,
}

fn expiry_state(row: &VaultRow, today: chrono::NaiveDate) -> (&'static str, Option<i64>) {
    let Some(date) = expiry::of(row) else { return ("none", None) };
    let left = (date - today).num_days();
    let state = if expiry::expired(row, today) { "expired" } else if left <= SOON_DAYS { "soon" } else { "ok" };
    (state, Some(left))
}

/// `show`: the entry's kind, label, plain fields, tags, which parts are set, expiry state, Vault, version counts and
/// last use, for an entry in a Vault `agent` may use. It is what an agent is given, so the login the entry's machine
/// copy is read under is not among the fields, as in `list`.
pub fn show(store: &Store, id: &str, agent: Option<&str>, key: &KeyResult, today: chrono::NaiveDate) -> Result<Shown, String> {
    show_as(store, id, (agent, None), key, today)
}

/// [`show`], telling the agent `(name, permanent uid)` whether the login is shared with it.
pub fn show_as(store: &Store, id: &str, (agent, uid): (Option<&str>, Option<&str>), key: &KeyResult, today: chrono::NaiveDate) -> Result<Shown, String> {
    let row = entry_for(store, id, agent)?;
    let shared_with_you = uid.is_some_and(|u| shares::names(&fields_of(&row), u));
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {} has an unknown kind", row.id))?;
    let (parts_set, readable) = match key.as_ref().ok().and_then(|k| seal::open(k, &row.id, &row.sealed).ok()) {
        Some(mut parts) => {
            let set = kind.parts.iter().filter(|p| parts.get(p).is_some_and(|v| !v.is_empty())).map(|p| p.to_string()).collect();
            parts.0.values_mut().for_each(|v| v.zeroize());
            (set, true)
        }
        None => (Vec::new(), false),
    };
    let (expiry, days_left) = expiry_state(&row, today);
    let value_version = store.vault_activity_for_entry(&row.id, &VALUE_SETTING, row.created_at, 1).map_err(|e| e.to_string())?.first().map_or(0, |r| r.version);
    let kept_versions = store.vault_versions(&row.id, row.created_at).map_err(|e| e.to_string())?.len();
    let vault = store.vault_info(&row.vault_id).map_err(|e| e.to_string())?.map(|v| v.name).unwrap_or_default();
    Ok(Shown {
        link_only: linked::is_linked_row(&row) && !linked::is_backed_row(&row),
        backed: linked::is_backed_row(&row),
        checked: Link::of_row(&row).and_then(|link| source_link::last_check(store, &row, &link)),
        fields: source_link::fields_for_agent(fields_of(&row)),
        tags: serde_json::from_str(&row.tags).unwrap_or_default(),
        expires: expiry::of(&row).map(|d| d.to_string()),
        id: row.id,
        kind: row.kind,
        label: row.label,
        vault,
        parts_set,
        readable,
        expiry,
        days_left,
        value_version,
        kept_versions,
        created_at: row.created_at,
        updated_at: row.updated_at,
        last_used_at: row.last_used_at,
        shared_with_you,
    })
}

/// What an agent asks `update` for: a new label, plain fields (an empty value removes one) and a new set of tags.
/// Never a value: that is `rotate`, `generate`, `import` with `id` or `capture`.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateRequest {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub reason: Option<String>,
    /// The asking agent's own pane, set by srv from who asked and never read from the call.
    #[serde(skip)]
    pub pane: String,
}

/// One place an agent asked to add that waits for the super agent and the person's countdown.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Held {
    pub field: String,
    pub value: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Updated {
    pub id: String,
    pub label: String,
    /// A site or extra origin of another registrable domain than the login has, or a tag or label that would let a model
    /// route use an api-key: not made. The caller files it as a sensitive request; the agent is told so.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<Held>,
    /// What changed, as the history line says it: `label`, `field notes`, `expires 2027-01-31`, `tags`.
    pub changed: Vec<String>,
}

/// Fields that say where a saved sign-in is offered (the site, the realm, which browser profile, a proxy): the
/// person's to set, like choosing a sign-in Vault. An agent that could change them could point a login's password at
/// a site of its own.
/// What an agent is told when it names a field only the person sets.
pub(super) fn person_only_refusal(name: &str) -> String {
    if name == signins::PROFILE {
        return format!("{name} is your own browser profile, which AgentMux sets for a login you make with a site: leave it out");
    }
    if name == shares::SHARED {
        return format!("{name} decides where a saved sign-in is offered, and to whom: the person sets it in the Vault pane (an agent asks to be given a login with Vault share)");
    }
    if name == signins::ALSO {
        return format!("{name} lists further origins a login may be used on: once the login exists, set it with update (fields {name}); the change is recorded and the person sees it");
    }
    format!("{name} decides where a saved sign-in is offered: the person sets it in the Vault pane")
}

/// Who may use a login is a grant of use, and a use asks: not an edit (R10).
fn person_only(field: &str) -> bool {
    field == shares::SHARED
}

/// Fields that say where a login is offered. An agent changes them on any login it may use, recorded; its own profile only on a login it made.
fn is_place(field: &str) -> bool {
    [signins::SITE, signins::REALM, signins::PROXY, signins::PROFILE, signins::ALSO].contains(&field)
}

/// A site an agent gives: an exact origin (scheme, host, optional port; no path, query, user information or wildcard),
/// kept in its canonical form. Empty is allowed for a field that can be removed (`allow_empty`).
pub(super) fn agent_origin(site: &str) -> Result<String, String> {
    let site = site.trim();
    if site.contains('*') {
        return Err(format!("a site is one exact origin, like https://example.com: {site:?} has a wildcard"));
    }
    agentmux_common::allowed_origins::bare_origin(site).ok_or_else(|| format!("a site is one exact origin, like https://example.com (scheme, host and optional port; no path, query or user information): {site:?} is not"))
}

/// Tags that are the person's or AgentMux's to set, never an agent's: AgentMux keeps a sign-in from being offered (the site
/// refused it, or it was made on a sign-up and not yet sent) and marks the sign-in box the person said yes to, and the person says which logins are test accounts, which a
/// lease is given on at once, which are master, which are never leased, and which are person-only, which always ask the
/// person before an agent uses them. An agent can neither add nor clear them.
const RESERVED_TAGS: [&str; 7] =
    [signins::REFUSED, signups::UNCONFIRMED, signups::SENT, signins::APPROVED_USE, super::login_tags::TEST_TAG, super::login_tags::MASTER_TAG, super::no_card::PERSON_ONLY_TAG];

/// Whether `tag` is one of [`RESERVED_TAGS`], however it is written (a lease reads its tags without regard to case).
fn reserved(tag: &str) -> bool {
    RESERVED_TAGS.iter().any(|r| r.eq_ignore_ascii_case(tag.trim())) || signins::is_refusal(&tag.trim().to_lowercase())
}

/// The tags after `asked` replaces `now`: the reserved ones the entry has stay, and asking for one it lacks is refused.
fn apply_tags(now: &[String], asked: &[String]) -> Result<Vec<String>, String> {
    if let Some(tag) = asked.iter().find(|t| reserved(t) && !now.iter().any(|n| n.trim().eq_ignore_ascii_case(t.trim()))) {
        return Err(format!("the tag {tag:?} is set by AgentMux or the person, not by an agent"));
    }
    let mut tags: Vec<String> = asked.iter().filter(|t| !reserved(t)).cloned().collect();
    tags.extend(now.iter().filter(|t| reserved(t)).cloned());
    Ok(tags)
}

/// The fields after `asked` is applied to `now`: a value is trimmed, an empty one removes the field.
fn apply_fields(kind: &kinds::Kind, now: &BTreeMap<String, String>, asked: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, String> {
    let mut fields = now.clone();
    for (name, value) in asked {
        if person_only(name) {
            return Err(person_only_refusal(name));
        }
        if !kind.fields.contains(&name.as_str()) && !source_link::is_field(name) && !linked::is_field(name) {
            return Err(format!("a {} entry has no field {name:?}", kind.name));
        }
        match value.trim() {
            "" => fields.remove(name),
            v => fields.insert(name.clone(), v.to_string()),
        };
    }
    source_link::settle_kind(&mut fields, asked);
    if linked::mark(&fields) != linked::mark(now) {
        return Err(linked::SET_WHEN_MADE.into());
    }
    Ok(fields)
}

/// What differs between an entry's details before and after, named the way its history line names it. A field's value
/// is never in it, except an expiry date (no secret, and the person is told of it anyway).
fn what_changed(row: &VaultRow, label: &str, fields: &BTreeMap<String, String>, tags: &[String]) -> Vec<String> {
    let before = fields_of(row);
    let mut out = Vec::new();
    if label != row.label {
        out.push("label".to_string());
    }
    for name in before.keys().chain(fields.keys()).collect::<std::collections::BTreeSet<_>>() {
        if before.get(name) == fields.get(name) {
            continue;
        }
        out.push(match (name.as_str(), fields.get(name)) {
            (expiry::FIELD, Some(date)) => format!("expires {date}"),
            (expiry::FIELD, None) => "no expiry date".to_string(),
            _ => format!("field {name}"),
        });
    }
    let old_tags: Vec<String> = serde_json::from_str(&row.tags).unwrap_or_default();
    if old_tags != tags {
        out.push("tags".to_string());
    }
    out
}

/// An `update` that has been checked: the entry as read, and what it would become.
struct Planned {
    row: VaultRow,
    reason: String,
    label: String,
    fields: BTreeMap<String, String>,
    tags: Vec<String>,
    changed: Vec<String>,
    /// A site or extra origin of another registrable domain: not made, asked of the super agent (field, value).
    held: Vec<(String, String)>,
    /// A site, realm, proxy or extra origin the agent changes in this call.
    place_changed: bool,
}

/// The actions an agent's creation of an entry leaves as its first line.
const CREATING: [&str; 3] = ["generated", "imported", "captured"];
/// How long after an entry's creation its creation line is written: the two are made in one call.
const CREATION_LINE_MS: i64 = 10_000;

/// Whether the entry's first history line is `agent`'s creation of it: the login is one it made. The line must be a creation
/// (an entry with no local creation line, one taken from another machine or imported in bulk, is nobody's here: an agent's
/// later `import` over it is not its making) and written when the entry was.
fn made_by(store: &Store, row: &VaultRow, agent: &str) -> bool {
    created_by(store, row, agent, |_| true)
}

/// [`made_by`] for a creation of one kind: `generated` is a value the Vault made itself, which nobody had before.
fn created_by(store: &Store, row: &VaultRow, agent: &str, kind: impl Fn(&str) -> bool) -> bool {
    let first = store.vault_activity_first(&row.id, row.created_at).ok().flatten();
    first.is_some_and(|line| line.actor_kind == "agent" && history::actor_label(&line.actor) == history::actor_label(agent) && is_creation(&line, row) && kind(&line.action))
}

/// Whether an api-key's `service` may be changed from `current` to `wanted` at once: to a host of the same registrable
/// domain as the host it already names. A name (`Stripe`) or no service names no host to compare with, so a host is held;
/// removing what is recorded is held too, since a key with no service is filled on any site.
fn service_is_free(current: &str, wanted: &str) -> bool {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return current.trim().is_empty();
    }
    match (super::no_card::host_in(current), super::no_card::host_in(wanted)) {
        (Some(old), Some(new)) => agentmux_common::popup_rules::same_site(&format!("https://{old}"), &format!("https://{new}")),
        _ => false,
    }
}

/// Whether the origins in `settled` (a login's site, or its extra origins, comma separated) may be added to `row` at once: each is
/// https (or already on the login) and of the same registrable domain as an origin the login has, so that `us-east-2.signin.
/// aws.amazon.com` joins `signin.aws.amazon.com` and `amazon.com.evil.io` does not. A login with no origin yet takes its first one
/// at once only when the agent generated its value: a value the person or another service gave is not typed into a place of the
/// agent's choosing. Any other place goes to the super agent as a sensitive request (`vault_place_add`).
fn place_is_free(store: &Store, row: &VaultRow, agent: &str, settled: &str) -> bool {
    let existing = super::login_tags::own_origins(row);
    let new: Vec<&str> = settled.split(',').map(str::trim).filter(|o| !o.is_empty()).collect();
    if new.is_empty() {
        return true;
    }
    if existing.is_empty() {
        return created_by(store, row, agent, |action| action == "generated");
    }
    new.iter().all(|n| (n.starts_with("https://") || existing.iter().any(|e| e == n)) && existing.iter().any(|e| agentmux_common::popup_rules::same_site(n, e)))
}

/// Whether `line`, the first local line of `row`, is the creation of it: a creating action written when the entry was. An
/// entry with no local creation line (taken from another machine, imported in bulk) has none, and its first line is an edit.
pub(super) fn is_creation(line: &VaultActivityRow, row: &VaultRow) -> bool {
    CREATING.contains(&line.action.as_str()) && (0..=CREATION_LINE_MS).contains(&(line.at - row.created_at))
}

/// Splits the place fields out of what an agent asked for and settles each: a site, realm, proxy or extra origin is set on
/// any login the agent may use, and the change is recorded and left unseen for the person ([`update_details_for`]); a profile
/// is set only to the agent's own, and only where a login it made has none. A site or extra origin that [`place_is_free`] does not
/// let in goes back as held, with what the agent asked, unless the change is `approved`. The rest of the asked fields come back.
fn settle_place(store: &Store, row: &VaultRow, asked: &BTreeMap<String, String>, agent: &str, own_profile: Option<&str>, approved: bool) -> Result<(BTreeMap<String, String>, Vec<(String, String)>), String> {
    let mut rest: BTreeMap<String, String> = asked.iter().filter(|(k, _)| !is_place(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    let place: Vec<(&String, &String)> = asked.iter().filter(|(k, _)| is_place(k)).collect();
    let mut held = Vec::new();
    // An api-key's `service` is where the key is meant to go: another registrable domain than the one it has waits like a site.
    if row.kind == "api-key" && !approved {
        let current = fields_of(row).get("service").cloned().unwrap_or_default();
        if let Some(wanted) = rest.get("service").map(|v| v.trim().to_string()).filter(|v| *v != current.trim() && !service_is_free(&current, v)) {
            rest.remove("service");
            held.push(("service".to_string(), wanted));
        }
    }
    if place.is_empty() {
        return Ok((rest, held));
    }
    if row.kind != "login" {
        return Err(format!("a {} entry has no field {:?}", row.kind, place[0].0));
    }
    let mine = made_by(store, row, agent);
    let have = fields_of(row);
    for (field, value) in place {
        let value = value.trim();
        if field == signins::PROFILE {
            let current = have.get(signins::PROFILE).map(String::as_str).filter(|p| !p.is_empty());
            let fits = mine && (current == Some(value) || (current.is_none() && own_profile == Some(value)));
            if !fits {
                return Err(format!("{field} says whose browser may use a saved sign-in, which is a share: ask for it with Vault share (a login you made for your own profile already has it)"));
            }
            rest.insert(field.clone(), value.to_string());
            continue;
        }
        let settled = if value.is_empty() && field != signins::SITE {
            String::new()
        } else if field == signins::ALSO {
            signins::settle_also(value)?.join(", ")
        } else if field == signins::SITE {
            agent_origin(value)?
        } else {
            value.to_string()
        };
        let origins = field == signins::SITE || field == signins::ALSO;
        if origins && !approved && have.get(field.as_str()).map(String::as_str).unwrap_or("") != settled && !place_is_free(store, row, agent, &settled) {
            held.push((field.clone(), settled));
            continue;
        }
        rest.insert(field.clone(), settled);
    }
    Ok((rest, held))
}

/// Every check of an `update`, with nothing written: the reason, that the agent may use the entry, and that the new
/// details are ones the entry can have and differ from what it has.
fn planned(store: &Store, req: &UpdateRequest, agent: &str, own_profile: Option<&str>, approved: bool) -> Result<Planned, String> {
    let reason = history::require_reason(req.reason.as_deref())?;
    let row = entry_for(store, &req.id, Some(agent))?;
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {} has an unknown kind", row.id))?;
    if let Some(field) = (row.kind == super::passkeys::KIND).then(|| req.fields.keys().find(|k| k.as_str() != "notes")).flatten() {
        return Err(format!("a passkey's {field} is fixed when the browser makes it: only its label, notes and tags change"));
    }
    let label = req.label.as_deref().map(str::trim).filter(|l| !l.is_empty()).unwrap_or(&row.label).to_string();
    let (asked, mut held) = settle_place(store, &row, &req.fields, agent, own_profile, approved)?;
    let fields = apply_fields(kind, &fields_of(&row), &asked)?;
    let had: Vec<String> = serde_json::from_str(&row.tags).unwrap_or_default();
    let tags = match &req.tags {
        Some(tags) => apply_tags(&had, &tags.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect::<Vec<_>>())?,
        None => had,
    };
    // What would newly let a model route use an api-key waits for review, like a site of another domain.
    let (label, tags) = if approved {
        (label, tags)
    } else {
        let (label, tags, bound) = super::route_key::hold_new_binding(&row, label, tags);
        held.extend(bound);
        (label, tags)
    };
    validate(kind, &label, &fields, &tags, &Parts::default())?;
    let changed = what_changed(&row, &label, &fields, &tags);
    // An api-key's `service` is where a key is meant to go: a change of it is a place the person has not seen, like a login's site.
    let place_changed = changed.iter().any(|c| matches!(c.as_str(), "field site" | "field realm" | "field proxy" | "field service" | "field also_sites"));
    if changed.is_empty() && held.is_empty() {
        return Err("nothing to change: give a new label, a field's new value or tags that differ from what the entry has".into());
    }
    Ok(Planned { row, reason, label, fields, tags, changed, held, place_changed })
}

/// What an `update` that passed every check is about, for the line a refusal of it leaves.
pub struct Checked {
    pub id: String,
    pub label: String,
    pub reason: String,
}

/// Every check of an `update` with nothing written, so a refusal that follows (the pace) is only ever written for a call
/// that was valid: a reason, an entry the agent may use, and a change.
pub fn check_update(store: &Store, req: &UpdateRequest, agent: &str, own_profile: Option<&str>) -> Result<Checked, String> {
    let planned = planned(store, req, agent, own_profile, false)?;
    Ok(Checked { id: planned.row.id, label: planned.row.label, reason: planned.reason })
}

/// `update`: changes an entry's label, plain fields and tags, with the agent's reason, for an entry in a Vault it may
/// use. The sealed value is not opened or touched. Nobody is asked, a change to where the entry's machine copy is
/// included: it records one `changed details` line, which is the record
/// (docs/specs/SPEC_VAULT_AGENT_ADDS_AND_EDITS_WITHOUT_ASKING_2026_11_25.md).
pub fn update_details(store: &Store, req: &UpdateRequest, agent: &str) -> Result<Updated, String> {
    update_details_for(store, req, agent, None)
}

/// [`update_details`] for an agent whose own browser profile is `own_profile` (`profile:<id>`): on a login it made, it may
/// set that profile where the login has none. A site, realm, proxy or extra origin is set at once on any login the agent may
/// use, recorded with its reason and marked unseen for the person (`agent_set`). The details a change replaces are kept 7
/// days, in the same transaction.
pub fn update_details_for(store: &Store, req: &UpdateRequest, agent: &str, own_profile: Option<&str>) -> Result<Updated, String> {
    update_inner(store, req, agent, own_profile, false)
}

/// The update that makes one held change (`field`, `value`) of entry `id`: a site or extra origin, a route tag added
/// to the tags the entry has now, or a label.
pub fn held_update(store: &Store, id: &str, field: &str, value: &str, agent: &str, reason: &str) -> Result<UpdateRequest, String> {
    let mut req = UpdateRequest { id: id.to_string(), label: None, fields: BTreeMap::new(), tags: None, reason: Some(reason.to_string()), pane: String::new() };
    match field {
        "label" => req.label = Some(value.to_string()),
        "tags" => {
            let mut tags: Vec<String> = serde_json::from_str(&entry_for(store, id, Some(agent))?.tags).unwrap_or_default();
            tags.push(value.to_string());
            req.tags = Some(tags);
        }
        _ => {
            req.fields.insert(field.to_string(), value.to_string());
        }
    }
    Ok(req)
}

/// [`update_details_for`] for a change the super agent approved and the person did not veto (`vault_place_add`,
/// `vault_route_bind`): a site or extra origin of another registrable domain, or a model route's binding, is made. It is
/// recorded as the agent's, with its reason.
pub fn update_details_approved(store: &Store, req: &UpdateRequest, agent: &str, own_profile: Option<&str>) -> Result<Updated, String> {
    update_inner(store, req, agent, own_profile, true)
}

fn update_inner(store: &Store, req: &UpdateRequest, agent: &str, own_profile: Option<&str>, approved: bool) -> Result<Updated, String> {
    let plan = planned(store, req, agent, own_profile, approved)?;
    let Planned { row, reason, label, fields, tags, changed, held, place_changed } = plan;
    let id = row.id.clone();
    if !changed.is_empty() {
        let (was, was_fields) = (row.sealed.clone(), row.fields.clone());
        let kept = DetailsKept {
            id: 0,
            entry_id: row.id.clone(),
            entry_created_at: row.created_at,
            label: row.label.clone(),
            fields: row.fields.clone(),
            tags: row.tags.clone(),
            changed_at: now_ms(),
            changed_by: history::actor_label(agent),
            what: changed.join(", "),
        };
        let new = VaultRow {
            label: label.clone(),
            fields: serde_json::to_string(&fields).map_err(|e| e.to_string())?,
            tags: serde_json::to_string(&tags).map_err(|e| e.to_string())?,
            // Always later than what was read, so two changes in one millisecond are not taken for one revision.
            updated_at: now_ms().max(row.updated_at + 1),
            ..row
        };
        // A place the person never saw is marked in the same transaction: a use there never goes ahead on silence (R9).
        let mark = place_changed.then_some(agent);
        if !store.vault_update_details_kept(&new, &was, &was_fields, &kept, mark).map_err(|e| e.to_string())? {
            return Err(format!("{label} changed while this was being saved, so nothing was changed: look at it again"));
        }
        let target = changed.join(", ");
        record_line(store, Line { entry_id: &new.id, label: &label, actor: agent, action: CHANGED_DETAILS, target: &target, outcome: "done", reason: &reason });
    }
    Ok(Updated { id, label, changed, held: held.into_iter().map(|(field, value)| Held { field, value }).collect() })
}

/// One thing `verify` found wrong. `id` is empty for the history as a whole.
#[derive(Debug, Serialize, PartialEq)]
pub struct Problem {
    pub id: String,
    pub problem: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Verified {
    /// How many entries were looked at.
    pub checked: usize,
    pub ok: bool,
    pub problems: Vec<Problem>,
}

/// What is wrong with an entry's structure and its sealed row, in fixed words: its kind, its plain fields, its main
/// part, and that the Vault key opens it. Never a value. A removed history line is found by the chain, not here.
fn entry_problems(row: &VaultRow, key: &KeyResult, today: chrono::NaiveDate) -> Vec<String> {
    let Some(kind) = kinds::kind(&row.kind) else { return vec![format!("its kind {:?} isn't one this AgentMux knows", row.kind)] };
    let mut out = Vec::new();
    if row.label.trim().is_empty() {
        out.push("it has no label".to_string());
    }
    for (name, value) in fields_of(row) {
        if !kind.fields.contains(&name.as_str()) && !source_link::is_field(&name) && !linked::is_field(&name) && !shares::is_field(kind.name, &name) {
            out.push(format!("it has a field a {} entry doesn't have: {name}", kind.name));
        } else if name == expiry::FIELD && expiry::parse(&value).is_err() {
            out.push("its expiry date isn't a date (YYYY-MM-DD)".to_string());
        } else if name == signins::PROFILE && !signins::is_profile(&value) {
            out.push("its profile field isn't a browser profile".to_string());
        }
    }
    if let Some(date) = expiry::of(row).filter(|_| expiry::expired(row, today)) {
        out.push(format!("its value expired on {date}: rotate or replace it"));
    }
    if source_link::validate(&fields_of(row)).is_err() {
        out.push("where its machine copy is isn't written the way that kind of place is".to_string());
    }
    if linked::validate(&fields_of(row), false).is_err() {
        out.push("what it records about its key (link, readers, rotated, copies) isn't written the way those are".to_string());
    }
    out.extend(sealed_problems(row, kind, key));
    out
}

fn sealed_problems(row: &VaultRow, kind: &kinds::Kind, key: &KeyResult) -> Option<String> {
    let key = match key {
        Ok(key) => key,
        Err(_) => return Some("its sealed value can't be checked: the Vault key can't be read".to_string()),
    };
    let Ok(mut parts) = seal::open(key, &row.id, &row.sealed) else {
        return Some("its sealed value doesn't open with this computer's Vault key (it was sealed by another key, or it is damaged)".to_string());
    };
    let main = kind.parts[0];
    // A login that holds only a one-time code key (made by `add_code`, its password to come) is not missing its password.
    let code_only = kind.name == "login" && parts.get("totp").is_some_and(|v| !v.is_empty());
    let missing = !parts.get(main).is_some_and(|v| !v.is_empty()) && !code_only;
    let extra: Vec<String> = parts.0.keys().filter(|p| !kind.parts.contains(&p.as_str())).cloned().collect();
    parts.0.values_mut().for_each(|v| v.zeroize());
    // A link is the one entry with no value: having one is what is wrong with it.
    if linked::is_linked_row(row) {
        return (!missing).then(|| "it is a link, which holds no value, and it has one".to_string());
    }
    if missing {
        return Some(format!("its {main} isn't set"));
    }
    (!extra.is_empty()).then(|| format!("it has a part a {} entry doesn't have: {}", kind.name, extra.join(", ")))
}

/// `verify`: each entry (the one named, else every entry `agent` may use) and, without an id, the whole history's
/// chain. `key` is the Vault key as read (or why it couldn't be). An expired entry is a problem.
pub fn verify(store: &Store, id: Option<&str>, agent: Option<&str>, key: &KeyResult, today: chrono::NaiveDate) -> Result<Verified, String> {
    let rows = match id.map(str::trim).filter(|i| !i.is_empty()) {
        Some(id) => vec![entry_for(store, id, agent)?],
        None => usable(store, agent)?,
    };
    let mut problems = Vec::new();
    for row in &rows {
        for problem in entry_problems(row, key, today) {
            problems.push(Problem { id: row.id.clone(), problem });
        }
    }
    if id.is_none_or(|i| i.trim().is_empty()) {
        let chain = history::check(store)?;
        if !chain.intact {
            let at = chain.broken_at.map(|s| format!(" at line {s}")).unwrap_or_default();
            problems.push(Problem { id: String::new(), problem: format!("the history's chain doesn't hold{at}: {}", chain.problem) });
        }
    }
    Ok(Verified { checked: rows.len(), ok: problems.is_empty(), problems })
}

#[derive(Debug, Serialize, PartialEq)]
pub struct KeyStore {
    pub readable: bool,
    pub backend: String,
    pub problem: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct HistoryState {
    pub intact: bool,
    pub checked: usize,
    pub before_chain: usize,
    pub unchained_after: usize,
    pub head_checked: bool,
    pub problem: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Health {
    pub key_store: KeyStore,
    /// Over the Vaults `agent` may use.
    pub entries: usize,
    pub vaults: usize,
    pub expiring_within_14_days: usize,
    pub expired: usize,
    pub unused_for_90_days: usize,
    /// Linked entries (they hold no value, and say where a key lives), and how their newest checks stand: the place
    /// changed since the date recorded or is missing; never checked, or not for 30 days.
    pub linked: usize,
    pub linked_changed_or_missing: usize,
    pub linked_unchecked_for_30_days: usize,
    pub history: HistoryState,
    /// This agent's own, still waiting for the person.
    pub pending_requests: usize,
    pub pending_uses: usize,
    pub schema_revision: usize,
}

/// `health`: the key store, counts over the Vaults `agent` may use, the history chain, this agent's pending asks and
/// the schema revision. No value.
pub fn health(store: &Store, agent: Option<&str>, key: &KeyResult, backend: &str, today: chrono::NaiveDate) -> Result<Health, String> {
    let rows = usable(store, agent)?;
    let vaults = store.vaults().map_err(|e| e.to_string())?.iter().filter(|v| vaults::may_use(v, agent)).count();
    let (mut soon, mut expired, mut unused) = (0, 0, 0);
    let (mut links, mut links_off, mut links_unchecked) = (0, 0, 0);
    let stale_before = now_ms() - UNUSED_DAYS * DAY_MS;
    for row in &rows {
        // A link is never used through the Vault, so it is not counted as unused: its check says how it stands.
        if let Some((standing, unchecked)) = linked::standing(store, row) {
            links += 1;
            links_off += usize::from(standing == linked::Standing::NeedsALook);
            links_unchecked += usize::from(unchecked);
        } else if row.last_used_at.max(row.created_at) < stale_before {
            unused += 1;
        }
        match expiry_state(row, today).0 {
            "expired" => expired += 1,
            "soon" => soon += 1,
            _ => {}
        }
    }
    let chain = history::check(store)?;
    let me = |a: &str| agent.is_some_and(|me| me == a);
    Ok(Health {
        key_store: KeyStore { readable: key.is_ok(), backend: backend.to_string(), problem: key.as_ref().err().cloned().unwrap_or_default() },
        entries: rows.len(),
        vaults,
        expiring_within_14_days: soon,
        expired,
        unused_for_90_days: unused,
        linked: links,
        linked_changed_or_missing: links_off,
        linked_unchecked_for_30_days: links_unchecked,
        history: HistoryState {
            intact: chain.intact,
            checked: chain.checked,
            before_chain: chain.before_chain,
            unchained_after: chain.unchained_after,
            head_checked: chain.head_checked,
            problem: chain.problem,
        },
        pending_requests: super::requests::requests().list().iter().filter(|r| me(&r.agent)).count(),
        pending_uses: super::uses::uses().list().iter().filter(|u| me(&u.agent)).count(),
        schema_revision: crate::backend::storage::vault::schema_revision(),
    })
}

#[cfg(test)]
#[path = "inspect_tests.rs"]
mod tests;
