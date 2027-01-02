// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The Kanban and GitHub (docs/specs/SPEC_WARDEN_KANBAN_2026_10_20.md §6.9, D5):
//!
//! - **Finding the PR.** When an agent holding one task opens a PR, the card
//!   gets the PR's address once GitHub lists it, so the card links to it
//!   without the agent naming it. A result that names one PR ("PR #12") does
//!   the same at hand-in, when that PR is from the branch the agent is on. A
//!   result that only mentions someone else's PR links nothing, so that PR's
//!   merge can't close the task. Naming the pull request already on the card
//!   records who handed the task in and leaves the address as it is. A card
//!   that names no repository keeps that address and adds the next pull
//!   request the holder opens.
//! - **Closing on merge.** A task in Review is accepted when a pull request of its own
//!   repository merged. A GitHub address on the card is that repository. A card that names no
//!   repository is judged like one of another
//!   repository: no other linked pull request is still open or was closed unmerged, and the
//!   agent who handed the task in linked it. While closing on merge is on, the task is in Review, and this
//!   merge can still accept the task, those other rows are read from GitHub before that check, each on its
//!   own wait. A pull request GitHub does not show does not keep the task in Review. One in a private
//!   repository does, until an event says it merged or someone accepts by hand. Off with the setting
//!   `kanban:closeonmerge`.
//! - **Merged, then Released** (SPEC_KANBAN_STAGES_COLOURS_AND_NARROW_VIEW_2026_10_23.md
//!   §4): a task's PR that merged is recorded with when (`work_prs.rs`), so
//!   the board can show the task in Merged even while its agent still holds
//!   it; and once a release of the repository was made from a commit at or
//!   after that merge, the task is recorded as in that release (Released).
//!   `main` is linear (a merge queue), so a release made after a merge
//!   contains it.
//!
//! srv holds no GitHub credential, so both read GitHub's public API without
//! one: they work for public repositories, and a private one stays as it was
//! (the agent links its PR with `Tasks`, the operator accepts by hand). The
//! unauthenticated API allows 60 calls an hour per address, shared with
//! everything else on the computer (several AgentMux instances run on a busy
//! one, the update check among them), so this spends at most [`HOURLY_BUDGET`]
//! and stops until GitHub's reset when told it is over. (Measured: an
//! unauthenticated 304 answer counts against the limit like a 200, so asking
//! with an ETag would save nothing.) A `task dev` build doesn't ask at all,
//! unless `AGENTMUX_KANBAN_PR_POLL` is set: it shares the computer's limit and
//! its Kanban with the instance the person uses.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::{publish_changed, CONTEXT};
use crate::backend::storage::store::Store;
use crate::backend::storage::work_board::{BoardTask, CardUpdate, WorkEvent};
use crate::backend::storage::work_card_prs::{self, CardPrState, PrReport, PrSource, WorkCardPr};
use crate::backend::storage::work_queue::work_state;

/// The setting that stops a merged PR closing its task (default on).
pub const SETTING_CLOSE_ON_MERGE: &str = "kanban:closeonmerge";
const API: &str = "https://api.github.com";
/// How often the loop looks for tasks to check.
const TICK_MS: u64 = 60_000;
/// How often one task's PR is asked about while open.
const CHECK_EVERY_MS: i64 = 10 * 60 * 1000;
/// ... and once it was closed without merging (it may be reopened).
const CLOSED_CHECK_EVERY_MS: i64 = 60 * 60 * 1000;
/// A repository GitHub doesn't show without a login isn't asked about again
/// for this long.
const PRIVATE_FOR_MS: i64 = 6 * 60 * 60 * 1000;
/// The most calls this srv makes in an hour.
pub const HOURLY_BUDGET: usize = 20;
/// When to look for a just-opened PR, in seconds after the command was seen.
const FIND_AFTER_S: [u64; 4] = [20, 60, 180, 600];
/// How often one repository's releases are asked about, while a merged task
/// of it waits to be released.
const RELEASES_EVERY_MS: i64 = 30 * 60 * 1000;

/// A PR on GitHub: `owner/repo` and its number.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PrRef {
    pub repo: String,
    pub number: u64,
}

impl PrRef {
    pub fn url(&self) -> String {
        format!("https://github.com/{}/pull/{}", self.repo, self.number)
    }
}

/// `owner/repo`, as the card stores a repository from its `origin` remote;
/// not a local folder (`local:…`).
fn github_repo(repo: &str) -> Option<String> {
    work_card_prs::github_repo(repo)
}

/// The PR a card's link names: a GitHub PR address, `owner/repo#12`, or
/// `#12` / `12` in the card's repository.
pub fn parse_pr_ref(link: &str, card_repo: &str) -> Option<PrRef> {
    let (repo, number) = work_card_prs::parse_pr_ref(link, card_repo)?;
    Some(PrRef { repo, number })
}

/// The one PR a hand-in's text names ("PR #12", a PR address), when it names
/// exactly one; `None` for none or several.
pub fn pr_in_text(text: &str, card_repo: &str) -> Option<PrRef> {
    let mut found: Vec<PrRef> = Vec::new();
    let mut add = |p: Option<PrRef>| {
        if let Some(p) = p {
            if !found.contains(&p) {
                found.push(p);
            }
        }
    };
    for word in text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';' | '<' | '>' | '[' | ']')) {
        let word = word.trim_end_matches(['.', ':', '!']);
        if word.contains("github.com/") {
            add(parse_pr_ref(word, card_repo));
        }
    }
    // "PR #12", "PR 12", "pull request #12".
    let lower = text.to_ascii_lowercase();
    for marker in ["pr #", "pr ", "pull request #", "pr#"] {
        let mut from = 0;
        while let Some(i) = lower[from..].find(marker) {
            let at = from + i;
            from = at + marker.len();
            let before_ok = at == 0 || !lower.as_bytes()[at - 1].is_ascii_alphanumeric();
            let digits: String = lower[from..].chars().take_while(char::is_ascii_digit).collect();
            if before_ok && !digits.is_empty() {
                add(parse_pr_ref(&digits, card_repo));
            }
        }
    }
    match found.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// What GitHub says about a PR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrState {
    Open,
    Merged,
    Closed,
    /// No such PR in a repository GitHub shows (a mistyped link).
    Missing,
}

/// When GitHub's answer for one PR says it merged (ms).
pub fn merged_at(v: &Value) -> Option<i64> {
    rfc3339_ms(v.get("merged_at")?.as_str()?)
}

fn rfc3339_ms(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp_millis())
}

/// The first release (oldest; not a draft) made from a commit at or after
/// `merged_ms`, from GitHub's list of a repository's releases: its tag and
/// when it was published (ms). A release's `created_at` is the date of the
/// commit it was made from.
pub fn release_containing(releases: &Value, merged_ms: i64) -> Option<(String, i64)> {
    releases
        .as_array()?
        .iter()
        .filter(|r| r.get("draft").and_then(Value::as_bool) != Some(true))
        .filter_map(|r| {
            let made = rfc3339_ms(r.get("created_at")?.as_str()?)?;
            let tag = r.get("tag_name")?.as_str()?.to_string();
            let published = r.get("published_at").and_then(Value::as_str).and_then(rfc3339_ms).unwrap_or(made);
            (made >= merged_ms).then_some((made, tag, published))
        })
        .min_by_key(|(made, ..)| *made)
        .map(|(_, tag, published)| (tag, published))
}

/// The state in GitHub's answer for one PR.
pub fn pr_state(v: &Value) -> Option<PrState> {
    if v.get("merged_at").is_some_and(|m| !m.is_null()) || v.get("merged").and_then(Value::as_bool) == Some(true) {
        return Some(PrState::Merged);
    }
    match v.get("state")?.as_str()? {
        "open" => Some(PrState::Open),
        "closed" => Some(PrState::Closed),
        _ => None,
    }
}

/// What GitHub's answer for one PR tells the card's list: its state, head, and when it was opened and last
/// changed. `None` for an answer that names no state.
pub fn report_of(pr: &PrRef, v: &Value, now_ms: i64) -> Option<PrReport> {
    let state = match pr_state(v)? {
        PrState::Open => CardPrState::Open,
        PrState::Merged => CardPrState::Merged,
        PrState::Closed => CardPrState::Closed,
        PrState::Missing => return None,
    };
    let at = |key: &str| v.get(key).and_then(Value::as_str).and_then(rfc3339_ms);
    Some(PrReport {
        repo: pr.repo.clone(),
        number: pr.number,
        state,
        head: v.pointer("/head/sha").and_then(Value::as_str).map(str::to_string),
        opened_at: at("created_at"),
        merged_at: merged_at(v),
        updated_at: at("updated_at").unwrap_or(now_ms),
    })
}

/// Why a call came back with nothing.
#[derive(Debug)]
enum Miss {
    /// Not there, or not shown without a login (a private repository).
    NotFound,
    /// Over the limit: nothing more for now.
    Limited,
    Other(String),
}

/// Calls made in the last hour, and when GitHub said to wait until.
struct Budget {
    calls: Mutex<Vec<i64>>,
    wait_until: AtomicI64,
}

static BUDGET: Budget = Budget { calls: Mutex::new(Vec::new()), wait_until: AtomicI64::new(0) };

/// Whether this srv may ask GitHub at all: a `task dev` build doesn't unless
/// `AGENTMUX_KANBAN_PR_POLL` is set.
fn polling_allowed() -> bool {
    static ALLOWED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ALLOWED.get_or_init(|| {
        let dev = matches!(agentmux_common::RuntimeMode::from_env(), Some(agentmux_common::RuntimeMode::Dev { .. }));
        let asked = std::env::var_os("AGENTMUX_KANBAN_PR_POLL").is_some_and(|v| !v.is_empty());
        let allowed = !dev || asked;
        if !allowed {
            tracing::info!("kanban: a dev build doesn't ask GitHub about PRs (AGENTMUX_KANBAN_PR_POLL=1 turns it on)");
        }
        allowed
    })
}

impl Budget {
    /// Take one call, if the hour's budget and GitHub allow it.
    fn take(&self, now_ms: i64) -> bool {
        if now_ms < self.wait_until.load(Ordering::Relaxed) {
            return false;
        }
        let mut calls = self.calls.lock().unwrap_or_else(|e| e.into_inner());
        calls.retain(|at| now_ms - at < 3_600_000);
        if calls.len() >= HOURLY_BUDGET {
            return false;
        }
        calls.push(now_ms);
        true
    }
}

async fn get(client: &reqwest::Client, path: &str, now_ms: i64) -> Result<Value, Miss> {
    if !polling_allowed() || !BUDGET.take(now_ms) {
        return Err(Miss::Limited);
    }
    let resp = client
        .get(format!("{API}{path}"))
        .header("User-Agent", concat!("AgentMux/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| Miss::Other(e.to_string()))?;
    let status = resp.status().as_u16();
    if status == 403 || status == 429 {
        let reset_s = resp
            .headers()
            .get("x-ratelimit-reset")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<i64>().ok());
        let until = reset_s.map(|s| s * 1000).unwrap_or(now_ms + 15 * 60_000).max(now_ms + 60_000);
        BUDGET.wait_until.store(until, Ordering::Relaxed);
        return Err(Miss::Limited);
    }
    if status == 404 || status == 401 {
        return Err(Miss::NotFound);
    }
    if !resp.status().is_success() {
        return Err(Miss::Other(format!("GitHub answered {status}")));
    }
    resp.json().await.map_err(|e| Miss::Other(e.to_string()))
}

fn history(identity: &Store, work_id: &str, kind: &str, from: &str, to: &str, body: &str, now_ms: i64) {
    let ev = WorkEvent {
        work_id: work_id.to_string(),
        at: now_ms,
        actor: "GitHub".into(),
        actor_kind: "system".into(),
        kind: kind.to_string(),
        from_state: from.to_string(),
        to_state: to.to_string(),
        body: body.to_string(),
        ..Default::default()
    };
    if let Err(e) = identity.work_event_add(&ev) {
        tracing::debug!(error = %e, "kanban: history line not written");
    }
}

/// Link a task to its PR, unless it has one already; `source` says whose finding it is (the holder's own
/// `gh pr create`, or a hand-in's text). A link that names another repository than the task's gives way to a pull
/// request of the task's own. A card that names no repository keeps its address and adds the holder's next
/// pull request to the list. Returns whether it did.
pub fn link(identity: &Store, work_id: &str, pr: &PrRef, source: PrSource, now_ms: i64) -> bool {
    link_as(identity, work_id, pr, source, None, now_ms)
}

/// As [`link`], and `by` is the caller who linked it. `None` leaves an id already stored. An empty one is
/// stored as a value no agent has, so the row cannot pass for one from before the column. When the card
/// already names this pull request and the address does not give way, `by` is still recorded on that row.
/// The address stays, and no new history line is written. One that is not already there is not added, except
/// the holder's next pull request on a card that names no repository.
fn link_as(identity: &Store, work_id: &str, pr: &PrRef, source: PrSource, by: Option<&str>, now_ms: i64) -> bool {
    let Ok(Some(t)) = identity.work_board_get(work_id) else { return false };
    if !t.card.pr_url.is_empty() && !crate::backend::storage::work_prs::gives_way(&t.card.repo, &t.card.pr_url, &pr.repo) {
        return keep_the_address(identity, work_id, pr, source, by, now_ms, &t);
    }
    let url = pr.url();
    let update = CardUpdate {
        pr_url: Some(url.clone()),
        pr_source: Some(source),
        pr_by: by.map(str::to_string),
        ..Default::default()
    };
    if identity.work_card_update(work_id, &update, now_ms).is_err() {
        return false;
    }
    history(identity, work_id, "linked", &t.item.state, &t.item.state, &url, now_ms);
    true
}

/// The address does not give way. Record who linked a pull request already there. On a card that names
/// no repository, add the holder's next one to the list and leave the address as it is.
fn keep_the_address(
    identity: &Store,
    work_id: &str,
    pr: &PrRef,
    source: PrSource,
    by: Option<&str>,
    now_ms: i64,
    task: &BoardTask,
) -> bool {
    if note_who_linked_this_one(identity, work_id, pr, source, by, now_ms, task) {
        return true;
    }
    if source != PrSource::Holder || !task.card.repo.trim().is_empty() {
        return false;
    }
    identity.work_card_pr_link_by(work_id, &pr.repo, pr.number, source, by, false, now_ms).unwrap_or(false)
}

/// The address does not give way. Record `by` only when this pull request is already on the card.
/// The address stays, and no new history line is written.
fn note_who_linked_this_one(
    identity: &Store,
    work_id: &str,
    pr: &PrRef,
    source: PrSource,
    by: Option<&str>,
    now_ms: i64,
    task: &BoardTask,
) -> bool {
    let Some(by) = by else { return false };
    if !crate::backend::storage::work_prs::already_linked(task, &pr.repo, pr.number) {
        return false;
    }
    identity
        .work_card_pr_link_by(work_id, &pr.repo, pr.number, source, Some(by), false, now_ms)
        .unwrap_or(false)
}

/// Whether this merge accepts the task. Its own repository does, even while another linked pull request
/// is still open or was closed unmerged. A card that names no repository does not: it counts when no other
/// linked pull request is unfinished, and the agent who handed the task in linked it, or the row has no id
/// and its source is the holder or a hand-in. Another repository counts on those same terms. A pull request
/// GitHub last called missing is not unfinished for this check. One in a private repository is. While the
/// task is in Review and closing on merge is on, the merge loop reads those other rows from GitHub before
/// this check, so one left `open` after it merged does not keep the task in Review. A row already read waits
/// its own interval.
fn merge_counts(identity: &Store, task: &BoardTask, pr: &PrRef, unseen: &Unseen) -> bool {
    let Ok(prs) = identity.work_card_prs(&task.item.id) else { return false };
    if of_the_tasks_repo(&task.card.repo, &pr.repo) {
        return true;
    }
    if another_unfinished(&prs, pr, unseen) {
        return false;
    }
    prs.iter()
        .find(|row| row.repo.eq_ignore_ascii_case(&pr.repo) && row.number == pr.number)
        .is_some_and(|row| linked_by_the_hand_in(row, task))
}

/// An unfinished row this look has not set aside. A pull request GitHub called missing does not count.
/// An open row in a private repository does. It stays on the read list.
fn another_unfinished(prs: &[WorkCardPr], pr: &PrRef, unseen: &Unseen) -> bool {
    siblings_to_refresh(prs, pr).iter().any(|row| !unseen.skips(&row.repo, row.number))
}

/// What this look learned about the other linked pull requests. `missing` is `repo#number`, already lower
/// case. A failed look is not in it, so it still blocks. An open row in a private repository is not missing.
#[derive(Default)]
struct Unseen {
    missing: HashSet<String>,
}

impl Unseen {
    fn none() -> Self {
        Self::default()
    }

    fn from_checked(checked: &Checked, work_id: &str) -> Self {
        let prefix = format!("{work_id}\n");
        let mut unseen = Self::none();
        for (key, (_, state)) in &checked.siblings {
            let Some(rest) = key.strip_prefix(&prefix) else { continue };
            if matches!(state, Some(PrState::Missing)) {
                unseen.missing.insert(rest.to_string());
            }
        }
        unseen
    }

    /// Whether this row does not block the merge. Only a pull request GitHub called missing does.
    fn skips(&self, repo: &str, number: u64) -> bool {
        self.missing.contains(&Self::key(repo, number))
    }

    fn key(repo: &str, number: u64) -> String {
        format!("{}#{number}", repo.to_ascii_lowercase())
    }
}

/// Rows the merge loop has not asked GitHub about. It asks about the card's one address, so another
/// linked pull request can stay `open` or `closed` after it merged. A row already `merged` is finished,
/// and so is the pull request this check is about.
fn siblings_to_refresh(prs: &[WorkCardPr], merging: &PrRef) -> Vec<PrRef> {
    prs.iter()
        .filter(|row| {
            let same = row.repo.eq_ignore_ascii_case(&merging.repo) && row.number == merging.number;
            !same && matches!(row.state.as_str(), "open" | "closed")
        })
        .map(|row| PrRef { repo: row.repo.clone(), number: row.number })
        .collect()
}

/// The unfinished rows of a merge that is not in the repository the card names. A card that names none
/// waits on them too. A merge of the task's own repository does not.
fn unfinished_siblings_of(identity: &Store, work_id: &str, merging: &PrRef) -> Vec<PrRef> {
    let Ok(Some(task)) = identity.work_board_get(work_id) else { return Vec::new() };
    if of_the_tasks_repo(&task.card.repo, &merging.repo) {
        return Vec::new();
    }
    identity.work_card_prs(work_id).map(|prs| siblings_to_refresh(&prs, merging)).unwrap_or_default()
}

/// The rows to read before a merge can accept the task. Closing on merge has to be on, and the task
/// has to be in Review. The cheap checks [`close_merged`] makes before it looks at the other rows
/// come first: a reopened task, one brought back since the merge, done criteria a merge does not
/// meet, or a merging row someone else linked, cannot accept the task, so the read would only spend
/// the hourly budget.
fn siblings_to_read(
    identity: &Store,
    work_id: &str,
    merging: &PrRef,
    close: bool,
    merged_ms: i64,
) -> Vec<PrRef> {
    if !close {
        return Vec::new();
    }
    let Ok(Some(task)) = identity.work_board_get(work_id) else { return Vec::new() };
    if task.item.state != work_state::REVIEW {
        return Vec::new();
    }
    if !merge_can_still_accept(identity, work_id, merging, &task, merged_ms) {
        return Vec::new();
    }
    unfinished_siblings_of(identity, work_id, merging)
}

/// Whether [`close_merged`] could still accept this merge without reading the other rows. The task's
/// own repository does not need the linker. Another repository, and a card that names none, does.
fn merge_can_still_accept(
    identity: &Store,
    work_id: &str,
    merging: &PrRef,
    task: &BoardTask,
    merged_ms: i64,
) -> bool {
    if identity.work_reopened(work_id).unwrap_or(true) || brought_back(identity, work_id, merged_ms) {
        return false;
    }
    if !identity.work_done_merge_closes(work_id, task.card.review_required).unwrap_or(false) {
        return false;
    }
    if merged_before_the_holder_took_it(identity, task, merging, merged_ms) {
        return false;
    }
    if of_the_tasks_repo(&task.card.repo, &merging.repo) {
        return true;
    }
    let Ok(prs) = identity.work_card_prs(work_id) else { return false };
    prs.iter()
        .find(|row| row.repo.eq_ignore_ascii_case(&merging.repo) && row.number == merging.number)
        .is_some_and(|row| linked_by_the_hand_in(row, task))
}

/// Reopened or sent back at or after the merge: newer word on the task than the merge is.
fn brought_back(identity: &Store, work_id: &str, merged_ms: i64) -> bool {
    identity
        .work_events(work_id, 200)
        .is_ok_and(|all| all.iter().any(|e| matches!(e.kind.as_str(), "reopened" | "sent_back") && e.at >= merged_ms))
}

/// Merged before the present holder took the task, by a pull request they did not link: not what they handed in, so it
/// accepts nothing. A claim, a start and tracked work are when a holder takes a task.
fn merged_before_the_holder_took_it(identity: &Store, task: &BoardTask, pr: &PrRef, merged_ms: i64) -> bool {
    let id = task.item.id.as_str();
    let taken = identity
        .work_events(id, 200)
        .ok()
        .and_then(|all| all.iter().filter(|e| matches!(e.kind.as_str(), "claimed" | "started" | "tracked")).map(|e| e.at).max());
    taken.is_some_and(|at| merged_ms < at)
        && !identity.work_card_prs(id).is_ok_and(|prs| {
            prs.iter().any(|row| row.repo.eq_ignore_ascii_case(&pr.repo) && row.number == pr.number && linked_by_the_hand_in(row, task))
        })
}

/// Whether this pull request is in the repository the card names. A github.com address is that
/// repository. A card that names none is not its own: the linker and the other linked pull requests
/// still decide. A named repository that is not this pull request's does not count as its own either.
fn of_the_tasks_repo(card_repo: &str, pr_repo: &str) -> bool {
    match (work_card_prs::owner_and_repo(card_repo), work_card_prs::owner_and_repo(pr_repo)) {
        (Some(card), Some(pr)) => card == pr,
        _ => false,
    }
}

/// An id matches the agent who handed the task in. A row from before the id was stored still counts when
/// its source word is the holder or a hand-in, and does not when it is anything else. No token on both
/// sides counts. The row stores no name, so two agents with none are not told apart. A hand-in with no
/// token also matches a row whose id is that agent's name.
fn linked_by_the_hand_in(row: &WorkCardPr, task: &BoardTask) -> bool {
    let uid = task.item.claimed_by_uid.as_str();
    if row.linked_by.is_empty() {
        return matches!(row.source.as_str(), "holder" | "hand_in");
    }
    if row.linked_by == uid && !uid.is_empty() && uid != work_card_prs::NO_AGENT {
        return true;
    }
    let no_token = uid.is_empty() || uid == work_card_prs::NO_AGENT;
    if row.linked_by == work_card_prs::NO_AGENT && no_token {
        return true;
    }
    uid.is_empty() && row.linked_by.eq_ignore_ascii_case(&task.item.claimed_by)
}

/// A task's PR merged at `merged_ms`: accept it, if it is still in Review, nobody has brought it back since
/// that merge, and [`merge_counts`] says this merge closes it. Returns whether it moved (another srv on this
/// computer may have got there first). A caller without the merge loop's look treats every unfinished row
/// as still in the way.
pub fn close_merged(identity: &Store, work_id: &str, pr: &PrRef, merged_ms: i64, now_ms: i64) -> bool {
    close_merged_unseen(identity, work_id, pr, merged_ms, now_ms, &Unseen::none())
}

fn close_merged_unseen(
    identity: &Store,
    work_id: &str,
    pr: &PrRef,
    merged_ms: i64,
    now_ms: i64,
    unseen: &Unseen,
) -> bool {
    // A reopened task waits for someone's accept, whatever its pull request does.
    if identity.work_reopened(work_id).unwrap_or(true) {
        return false;
    }
    if brought_back(identity, work_id, merged_ms) {
        return false;
    }
    let Some(task) = identity.work_board_get(work_id).ok().flatten() else { return false };
    // A task that says what done means closes on a merge only when that is met (`work_done.rs`).
    if !identity.work_done_merge_closes(work_id, task.card.review_required).unwrap_or(false) {
        return false;
    }
    if merged_before_the_holder_took_it(identity, &task, pr, merged_ms) || !merge_counts(identity, &task, pr, unseen) {
        return false;
    }
    match identity.work_accept(work_id, now_ms) {
        Ok(Some(m)) => {
            history(identity, work_id, "accepted", &m.from, &m.to, &format!("PR #{} merged", pr.number), now_ms);
            true
        }
        _ => false,
    }
}

/// A merge srv has seen: noted on the task, and the task accepted when closing on merge is on, which frees what waited
/// on it like an accept by hand. Whether the board changed. `unseen` is what this look learned about the other rows.
#[allow(clippy::too_many_arguments)]
fn take_merge(
    identity: &Store,
    mstore: &Store,
    work_id: &str,
    pr: &PrRef,
    merged_ms: i64,
    close: bool,
    now_ms: i64,
    unseen: &Unseen,
) -> bool {
    let noted = identity.work_pr_merged(work_id, merged_ms, now_ms).unwrap_or(false);
    let closed = close && close_merged_unseen(identity, work_id, pr, merged_ms, now_ms, unseen);
    if closed {
        crate::backend::kanban::notify_unlocked(identity, mstore, work_id);
    }
    closed || noted
}

/// Whether closing on merge is on (`kanban:closeonmerge`, default on).
pub fn close_on_merge_enabled(extra: &HashMap<String, Value>) -> bool {
    extra.get(SETTING_CLOSE_ON_MERGE).and_then(Value::as_bool).unwrap_or(true)
}

/// When each task's PR was last asked about, and what came back; when each
/// other linked pull request was; when each repository's releases were.
#[derive(Default)]
struct Checked {
    at: HashMap<String, (i64, Option<PrState>)>,
    /// `{work id}\n{repo}#{number}` for a linked pull request other than the card's address.
    siblings: HashMap<String, (i64, Option<PrState>)>,
    private_repos: HashMap<String, i64>,
    releases_at: HashMap<String, i64>,
}

fn sibling_look_key(work_id: &str, pr: &PrRef) -> String {
    format!("{work_id}\n{}#{}", pr.repo.to_ascii_lowercase(), pr.number)
}

/// Whether this linked pull request is due a look. One still open is asked about as often as the
/// card's own. One GitHub last said was closed or missing waits an hour. A repository already set
/// aside as private is not asked until that wait is up.
fn sibling_due(checked: &Checked, work_id: &str, pr: &PrRef, now_ms: i64) -> bool {
    if checked.private_repos.get(&pr.repo).is_some_and(|at| now_ms - at < PRIVATE_FOR_MS) {
        return false;
    }
    match checked.siblings.get(&sibling_look_key(work_id, pr)) {
        None => true,
        Some((at, state)) => {
            let every = match state {
                Some(PrState::Closed | PrState::Missing) => CLOSED_CHECK_EVERY_MS,
                _ => CHECK_EVERY_MS,
            };
            now_ms - at >= every
        }
    }
}

fn retain_live(checked: &mut Checked, live: &HashSet<&str>) {
    checked.at.retain(|id, _| live.contains(id.as_str()));
    checked.siblings.retain(|key, _| key.split('\n').next().is_some_and(|id| live.contains(id)));
}

/// Whether a task's PR is worth asking about: in Review (its merge closes
/// it), held with a PR in review (Review, then Merged), or finished with a
/// PR whose merge srv hasn't seen yet (its time decides its release).
fn watched(t: &BoardTask) -> bool {
    let merged = t.card.pr.as_ref().is_some_and(|p| p.merged_at.is_some());
    match t.item.state.as_str() {
        work_state::REVIEW => true,
        work_state::CLAIMED | work_state::BLOCKED | work_state::DONE => !merged,
        _ => false,
    }
}

/// The tasks whose PR is due a look, oldest look first.
fn due(tasks: &[BoardTask], checked: &Checked, now_ms: i64) -> Vec<(String, PrRef)> {
    let mut out: Vec<(i64, String, PrRef)> = tasks
        .iter()
        .filter(|t| watched(t))
        .filter_map(|t| Some((t.item.id.clone(), parse_pr_ref(&t.card.pr_url, &t.card.repo)?)))
        .filter(|(_, pr)| checked.private_repos.get(&pr.repo).is_none_or(|at| now_ms - at >= PRIVATE_FOR_MS))
        .filter_map(|(id, pr)| {
            let last = match checked.at.get(&id) {
                None => i64::MIN,
                Some((at, state)) => {
                    let every = match state {
                        Some(PrState::Closed | PrState::Missing) => CLOSED_CHECK_EVERY_MS,
                        _ => CHECK_EVERY_MS,
                    };
                    if now_ms - at < every {
                        return None;
                    }
                    *at
                }
            };
            Some((last, id, pr))
        })
        .collect();
    out.sort_by_key(|(last, ..)| *last);
    out.into_iter().map(|(_, id, pr)| (id, pr)).collect()
}

/// The merged, unreleased tasks by repository, for the repositories whose
/// releases are due a look.
fn awaiting_release(tasks: &[BoardTask], checked: &Checked, now_ms: i64) -> HashMap<String, Vec<(String, i64)>> {
    let mut out: HashMap<String, Vec<(String, i64)>> = HashMap::new();
    for t in tasks {
        let Some(pr) = t.card.pr.as_ref() else { continue };
        let (Some(merged), true) = (pr.merged_at, pr.released_in.is_empty()) else { continue };
        let Some(r) = parse_pr_ref(&t.card.pr_url, &t.card.repo) else { continue };
        if checked.releases_at.get(&r.repo).is_some_and(|at| now_ms - at < RELEASES_EVERY_MS) {
            continue;
        }
        out.entry(r.repo).or_default().push((t.item.id.clone(), merged));
    }
    out
}

/// The tasks the merge loop looks at: every one not finished, and those
/// finished within the board's window, so a task its agent completed when
/// its PR merged is still followed to its release.
fn watch_list(identity: &Store, now_ms: i64) -> Result<Vec<BoardTask>, crate::backend::storage::StoreError> {
    identity.work_board_list(now_ms - super::FINISHED_WINDOW_MS, 500, now_ms)
}

/// What one look at a linked pull request did. `Budget` means GitHub's hour is used up: stop the rest.
enum SiblingLook {
    Done(bool),
    Budget,
}

/// Ask GitHub about the unfinished rows of a merge in another repository, when this merge can accept
/// the task, and write what comes back. Each row waits its own interval. Whether a row changed.
async fn refresh_unfinished_siblings(
    client: &reqwest::Client,
    identity: &Arc<Store>,
    checked: &mut Checked,
    work_id: &str,
    merging: &PrRef,
    close: bool,
    merged_ms: i64,
) -> bool {
    if !close {
        return false;
    }
    let pending = {
        let identity = Arc::clone(identity);
        let work_id = work_id.to_string();
        let merging = merging.clone();
        tokio::task::spawn_blocking(move || siblings_to_read(&identity, &work_id, &merging, true, merged_ms))
            .await
            .unwrap_or_default()
    };
    let now = agentmux_common::time::now_ms();
    let mut changed = false;
    for sibling in pending {
        if !sibling_due(checked, work_id, &sibling, now) {
            continue;
        }
        match read_sibling(client, identity, checked, work_id, &sibling, now).await {
            SiblingLook::Done(wrote) => changed |= wrote,
            SiblingLook::Budget => break,
        }
    }
    changed
}

async fn read_sibling(
    client: &reqwest::Client,
    identity: &Arc<Store>,
    checked: &mut Checked,
    work_id: &str,
    sibling: &PrRef,
    now: i64,
) -> SiblingLook {
    let key = sibling_look_key(work_id, sibling);
    match get(client, &format!("/repos/{}/pulls/{}", sibling.repo, sibling.number), now).await {
        Ok(v) => write_sibling(identity, checked, work_id, sibling, &key, &v, now).await,
        Err(Miss::NotFound) => note_sibling_missing(client, checked, sibling, &key, now).await,
        Err(Miss::Limited) => SiblingLook::Budget,
        Err(Miss::Other(_)) => {
            checked.siblings.insert(key, (now, None));
            SiblingLook::Done(false)
        }
    }
}

async fn write_sibling(
    identity: &Arc<Store>,
    checked: &mut Checked,
    work_id: &str,
    sibling: &PrRef,
    key: &str,
    v: &Value,
    now: i64,
) -> SiblingLook {
    checked.siblings.insert(key.to_string(), (now, pr_state(v)));
    let Some(report) = report_of(sibling, v, now) else { return SiblingLook::Done(false) };
    let identity = Arc::clone(identity);
    let work_id = work_id.to_string();
    let wrote = tokio::task::spawn_blocking(move || {
        let at = agentmux_common::time::now_ms();
        identity.work_card_pr_apply(&work_id, &report, PrSource::Read, at).map(|a| a.changed).unwrap_or(false)
    })
    .await
    .unwrap_or(false);
    SiblingLook::Done(wrote)
}

/// A missing pull request. The repository missing too means GitHub does not show it without a login:
/// set that repository aside. The pull request missing in a repository GitHub does show is recorded,
/// and asked about again on the hour.
async fn note_sibling_missing(
    client: &reqwest::Client,
    checked: &mut Checked,
    sibling: &PrRef,
    key: &str,
    now: i64,
) -> SiblingLook {
    match get(client, &format!("/repos/{}", sibling.repo), now).await {
        Ok(_) => {
            checked.siblings.insert(key.to_string(), (now, Some(PrState::Missing)));
            SiblingLook::Done(false)
        }
        Err(Miss::NotFound) => {
            checked.private_repos.insert(sibling.repo.clone(), now);
            SiblingLook::Done(false)
        }
        Err(Miss::Limited) => SiblingLook::Budget,
        Err(Miss::Other(_)) => {
            checked.siblings.insert(key.to_string(), (now, None));
            SiblingLook::Done(false)
        }
    }
}

/// Record a merge, after the other linked rows have been read when this merge can accept the task,
/// and accept it when this merge closes it. A change to one of those rows counts, so the board is published.
#[allow(clippy::too_many_arguments)]
async fn note_merged_pr(
    client: &reqwest::Client,
    identity: &Arc<Store>,
    mstore: &Arc<Store>,
    checked: &mut Checked,
    work_id: &str,
    pr: &PrRef,
    merged_ms: i64,
    close: bool,
) -> bool {
    let refreshed = refresh_unfinished_siblings(client, identity, checked, work_id, pr, close, merged_ms).await;
    let unseen = Unseen::from_checked(checked, work_id);
    let identity = Arc::clone(identity);
    let mstore = Arc::clone(mstore);
    let work_id = work_id.to_string();
    let pr = pr.clone();
    let noted = tokio::task::spawn_blocking(move || {
        let now = agentmux_common::time::now_ms();
        take_merge(&identity, &mstore, &work_id, &pr, merged_ms, close, now, &unseen)
    })
    .await
    .unwrap_or(false);
    refreshed || noted
}

/// The merge loop: every minute, ask GitHub about the PRs of the tasks
/// that are due a look; record merges and releases, and accept a task in
/// Review whose PR merged. Started once, after [`super::install`].
pub async fn run_merge_loop() {
    if !polling_allowed() {
        return;
    }
    let mut checked = Checked::default();
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(TICK_MS)).await;
        let Some(ctx) = CONTEXT.get() else { continue };
        // The setting stops a merge accepting a task in Review; merges and
        // releases are still recorded, for the Merged and Released columns.
        let close_on_merge = close_on_merge_enabled(&ctx.config.get_settings().extra);
        let now = agentmux_common::time::now_ms();
        let identity = ctx.identity.clone();
        let tasks = tokio::task::spawn_blocking(move || watch_list(&identity, now)).await;
        let Ok(Ok(tasks)) = tasks else { continue };
        let live: HashSet<&str> = tasks.iter().map(|t| t.item.id.as_str()).collect();
        retain_live(&mut checked, &live);
        let mut changed = false;
        // Releases first: one call a repository, so the PR checks, one a task,
        // can't use the hour's budget up before a shipped task is seen.
        for (repo, waiting) in awaiting_release(&tasks, &checked, now) {
            match get(&ctx.http, &format!("/repos/{repo}/releases?per_page=30"), now).await {
                Ok(list) => {
                    checked.releases_at.insert(repo, now);
                    let identity = ctx.identity.clone();
                    changed |= tokio::task::spawn_blocking(move || {
                        let mut any = false;
                        for (id, merged) in waiting {
                            if let Some((tag, published)) = release_containing(&list, merged) {
                                let at = agentmux_common::time::now_ms();
                                any |= identity.work_pr_released(&id, &tag, published, at).unwrap_or(false);
                            }
                        }
                        any
                    })
                    .await
                    .unwrap_or(false);
                }
                Err(Miss::Limited) => break,
                Err(_) => {
                    checked.releases_at.insert(repo, now);
                }
            }
        }
        for (id, pr) in due(&tasks, &checked, now) {
            match get(&ctx.http, &format!("/repos/{}/pulls/{}", pr.repo, pr.number), now).await {
                Ok(v) => {
                    let state = pr_state(&v);
                    checked.at.insert(id.clone(), (now, state.clone()));
                    // The card's list takes what GitHub says (an older report than its row is ignored).
                    if let Some(report) = report_of(&pr, &v, agentmux_common::time::now_ms()) {
                        let identity = ctx.identity.clone();
                        let id = id.clone();
                        changed |= tokio::task::spawn_blocking(move || {
                            let at = agentmux_common::time::now_ms();
                            identity.work_card_pr_apply(&id, &report, PrSource::Read, at).map(|a| a.changed).unwrap_or(false)
                        })
                        .await
                        .unwrap_or(false);
                    }
                    if state == Some(PrState::Merged) {
                        let when = merged_at(&v).unwrap_or(now);
                        changed |= note_merged_pr(&ctx.http, &ctx.identity, &ctx.mstore, &mut checked, &id, &pr, when, close_on_merge)
                            .await;
                    }
                }
                // A missing PR, or a repository GitHub doesn't show without a
                // login: only the second sets the whole repository aside.
                Err(Miss::NotFound) => match get(&ctx.http, &format!("/repos/{}", pr.repo), now).await {
                    Ok(_) => {
                        checked.at.insert(id, (now, Some(PrState::Missing)));
                    }
                    Err(Miss::NotFound) => {
                        checked.private_repos.insert(pr.repo.clone(), now);
                    }
                    Err(Miss::Limited) => break,
                    Err(Miss::Other(_)) => {
                        checked.at.insert(id, (now, None));
                    }
                },
                Err(Miss::Limited) => break,
                Err(Miss::Other(e)) => {
                    checked.at.insert(id, (now, None));
                    tracing::debug!(error = %e, "kanban: a PR's state not read");
                }
            }
        }
        if changed {
            publish_changed(&ctx.broker);
        }
    }
}

/// How much earlier than the `gh pr create` srv saw a PR may say it was
/// created and still be taken for that command's: clocks differ.
const CREATED_SLACK_MS: i64 = 5 * 60 * 1000;

/// The PR a just-seen `gh pr create` opened, from a list GitHub gave: the
/// first created since `since_ms` (less [`CREATED_SLACK_MS`]), from `branch`
/// when one is given. An older PR from the same branch (merged long ago, or
/// open before this command) is not this command's.
pub fn pick_opened(list: &Value, branch: Option<&str>, since_ms: i64) -> Option<u64> {
    list.as_array()?.iter().find_map(|p| {
        let created = p.get("created_at")?.as_str()?;
        let created_ms = chrono::DateTime::parse_from_rfc3339(created).ok()?.timestamp_millis();
        if created_ms < since_ms - CREATED_SLACK_MS {
            return None;
        }
        if let Some(b) = branch {
            if p.pointer("/head/ref").and_then(Value::as_str) != Some(b) {
                return None;
            }
        }
        p.get("number")?.as_u64()
    })
}

/// An agent holding `work_id` was seen at `seen_ms` opening a PR from `branch`
/// in `repo` (from `owner`'s fork when `--head` named one): look for it on
/// GitHub a few times as it appears, and link the first found that was
/// created by then. Without `--head`, `gh` may have pushed to a fork of the
/// user's, whose owner srv doesn't know: the last look takes the newest open
/// PRs and matches the branch instead.
pub fn find_opened(work_id: String, repo: String, owner: Option<String>, branch: String, by: String, seen_ms: i64) {
    let Some(ctx) = CONTEXT.get() else { return };
    let Some(repo) = github_repo(&repo) else { return };
    let Some((repo_owner, _)) = repo.split_once('/') else { return };
    let implicit_owner = owner.is_none();
    let owner = owner.unwrap_or_else(|| repo_owner.to_string());
    let head: String = url::form_urlencoded::byte_serialize(format!("{owner}:{branch}").as_bytes()).collect();
    let by_head = format!("/repos/{repo}/pulls?head={head}&state=all&per_page=10");
    let newest = format!("/repos/{repo}/pulls?state=open&sort=created&direction=desc&per_page=30");
    tokio::spawn(async move {
        let mut waited = 0;
        for (i, after) in FIND_AFTER_S.iter().enumerate() {
            tokio::time::sleep(std::time::Duration::from_secs(after - waited)).await;
            waited = *after;
            let now = agentmux_common::time::now_ms();
            let mut number = match get(&ctx.http, &by_head, now).await {
                Ok(v) => pick_opened(&v, None, seen_ms),
                Err(Miss::NotFound) => return,
                Err(_) => None,
            };
            if number.is_none() && implicit_owner && i + 1 == FIND_AFTER_S.len() {
                number = match get(&ctx.http, &newest, now).await {
                    Ok(v) => pick_opened(&v, Some(&branch), seen_ms),
                    Err(_) => None,
                };
            }
            if let Some(number) = number {
                let pr = PrRef { repo: repo.clone(), number };
                let identity = ctx.identity.clone();
                let id = work_id.clone();
                let linked_by = by.clone();
                if tokio::task::spawn_blocking(move || {
                    link_as(&identity, &id, &pr, PrSource::Holder, Some(&linked_by), agentmux_common::time::now_ms())
                })
                .await
                .unwrap_or(false)
                {
                    publish_changed(&ctx.broker);
                }
                return;
            }
        }
    });
}

/// A hand-in named `pr` while its agent was on `branch` of `repo` (its
/// `origin`): link it if that PR is from that branch of that repository, so a
/// PR the result only mentions (someone else's, one it built on, a fork's
/// same-named branch) isn't taken for the task's own.
pub fn link_if_from(work_id: String, pr: PrRef, repo: String, branch: String, by: String) {
    let Some(ctx) = CONTEXT.get() else { return };
    if branch.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let Ok(v) = get(&ctx.http, &format!("/repos/{}/pulls/{}", pr.repo, pr.number), agentmux_common::time::now_ms()).await else {
            return;
        };
        if !is_from_branch(&v, &repo, &branch) {
            return;
        }
        let identity = ctx.identity.clone();
        if tokio::task::spawn_blocking(move || {
            link_as(&identity, &work_id, &pr, PrSource::HandIn, Some(&by), agentmux_common::time::now_ms())
        })
        .await
        .unwrap_or(false)
        {
            publish_changed(&ctx.broker);
        }
    });
}

/// Whether GitHub's answer for a PR says it is from `branch` of `repo`
/// (`owner/repo`).
pub fn is_from_branch(pr: &Value, repo: &str, branch: &str) -> bool {
    let same_ref = pr.pointer("/head/ref").and_then(Value::as_str).is_some_and(|r| !branch.is_empty() && r == branch);
    let same_repo = pr
        .pointer("/head/repo/full_name")
        .and_then(Value::as_str)
        .is_some_and(|r| !repo.is_empty() && r.eq_ignore_ascii_case(repo));
    same_ref && same_repo
}

#[cfg(test)]
#[path = "prs_tests.rs"]
mod tests;
