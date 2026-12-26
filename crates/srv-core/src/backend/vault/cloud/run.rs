// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! One run for a Vault that is kept in AgentMux Cloud: [`store::next`] says what may be done, and this does it. A push is
//! kept before it is sent, one that may have arrived is looked for before anything else is built, and a copy that was
//! written by another is left alone. No record is taken from the cloud into the Vault.
//!
//! The store's connection is held only between calls to the service, never across one.

use std::collections::{BTreeMap, BTreeSet};

use super::chain::{self, Mark};
use super::client::{Client, Failed, SignIn};
use super::local::{self, Local};
use super::part::TooLarge;
use super::push::{self, Founder, Item, NotBuilt, Push};
use super::read::{self, Fetched, NotRead, Snapshot};
use super::store::{self, KeptStore, Next};
use super::wire::{Head, HeadKind};
use super::write::{self, Merged};
use crate::backend::storage::store::Store;
use crate::backend::user_sync::log;
use crate::backend::user_sync::members::Kind;
use crate::backend::user_sync::within::{within_keyed, Identity};
use crate::backend::vault::seal::Key;
use crate::backend::vault::sync_record::Profiles;
use crate::backend::vault::{sharing, sync_capture, sync_pass};

/// What a run works on.
pub struct Run<'a> {
    /// The store that holds the Vault and its sync log.
    pub store: &'a Store,
    pub me: &'a Identity<'a>,
    /// What this computer is called.
    pub host_label: &'a str,
    /// This computer's own Vault key.
    pub key: &'a Key,
    /// Where the last head seen is kept, outside the data folder.
    pub marks: &'a dyn KeptStore,
    pub profiles: &'a dyn Profiles,
    pub vault_id: &'a str,
    pub now_ms: i64,
    /// The collections the sync loop says may be written into now (`sync_rewind`). One that lists no other computer
    /// needs no word from it: the read of its cloud copy comes first.
    pub writable: &'a BTreeSet<String>,
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The copy holds what this computer has, but for `left_out` entries that could not be opened. `sent` says whether
    /// this run wrote to it.
    Saved { sent: bool, left_out: usize },
    /// No answer to use: what was built is kept, and sent again at the next run.
    Waiting,
    /// The service said no, with its short code, and does not have the push.
    Refused(String),
    /// The Vault does not fit the cloud.
    TooLarge(TooLarge),
    /// An answer longer than is read: a fault, not a loss of the connection.
    TooLong,
    /// The sign-in is not one staging issued.
    OtherSignIn,
    /// The copy belongs to another account than the one signed in.
    OtherAccount,
    /// There is no system keychain to keep the last head seen in.
    Unmarked,
    /// What is kept here no longer opens the copy: it has to be forgotten here before another is founded.
    Unopened,
    /// The copy has been written since this computer last saw it.
    Newer,
    /// What the service gave does not check.
    NotChecked,
    /// A change made apart has to be merged first.
    MergeFirst,
    /// This computer's own changes cannot be written yet: it is catching up with its own records, has not heard the
    /// Vault's other computers since it started, or waits for the Vault's newest key.
    Held,
    /// This computer is not among the Vault's members, so what it holds is not sent.
    NotAMember,
}

impl Outcome {
    /// The word the pane knows this ending by.
    pub fn code(&self) -> &'static str {
        match self {
            Outcome::Saved { .. } => "saved",
            Outcome::Waiting => "waiting",
            Outcome::Refused(_) => "refused",
            Outcome::TooLarge(_) => "too_large",
            Outcome::TooLong => "too_long",
            Outcome::OtherSignIn => "other_sign_in",
            Outcome::OtherAccount => "other_account",
            Outcome::Unmarked => "unmarked",
            Outcome::Unopened => "unopened",
            Outcome::Newer => "newer",
            Outcome::NotChecked => "not_checked",
            Outcome::MergeFirst => "merge_first",
            Outcome::Held => "held",
            Outcome::NotAMember => "not_a_member",
        }
    }
}

/// Why a run stopped short.
enum Stop {
    Told(Outcome),
    Broke(String),
}

impl From<String> for Stop {
    fn from(why: String) -> Stop {
        Stop::Broke(why)
    }
}

impl From<Failed> for Stop {
    fn from(failed: Failed) -> Stop {
        Stop::Told(match failed {
            Failed::Away => Outcome::Waiting,
            Failed::TooLong => Outcome::TooLong,
            Failed::OtherSignIn => Outcome::OtherSignIn,
            Failed::Refused { code, .. } => Outcome::Refused(code),
        })
    }
}

impl From<NotRead> for Stop {
    fn from(not_read: NotRead) -> Stop {
        match not_read {
            NotRead::Call(failed) => failed.into(),
            NotRead::Refused(_) => Stop::Told(Outcome::NotChecked),
        }
    }
}

/// The records of the Vault as they are now.
struct Gathered {
    records: Vec<Local>,
    /// Entries that could not be opened.
    left_out: usize,
}

impl Run<'_> {
    fn locked<T>(&self, f: impl FnOnce(&rusqlite::Connection) -> Result<T, String>) -> Result<T, Stop> {
        let conn = self.store.conn().lock().map_err(|_| "the store is busy".to_string())?;
        f(&conn).map_err(Stop::Broke)
    }

    /// Gives the Vault its collection if it has none, writes what changed into its log, and reads the log's records.
    fn gather(&self) -> Result<Gathered, Stop> {
        let collection = within_keyed(self.store, self.me, false, self.now_ms, Some(self.key.clone()), |ctx| {
            sharing::turn_on_cloud(ctx, self.vault_id, self.host_label)
        })?
        .map_err(|e| e.to_string())?;
        let stop = within_keyed(self.store, self.me, false, self.now_ms, Some(self.key.clone()), |ctx| {
            // The pass writes nothing for a computer the member list does not name.
            let state = ctx.chains.get(&collection).and_then(|chain| chain.state(&collection).ok());
            let Some(state) = state.filter(|st| st.members.get(ctx.me.id).is_some_and(|m| m.kind == Kind::Machine)) else {
                return Some(Outcome::NotAMember);
            };
            // Other computers hold this one's records by their sequence numbers: a computer restored from a backup
            // would write over them, so the loop's word is waited for.
            let others = state.members.values().any(|m| m.kind == Kind::Machine && m.id != ctx.me.id);
            (others && !self.writable.contains(&collection)).then_some(Outcome::Held)
        })?;
        if let Some(outcome) = stop {
            return Err(Stop::Told(outcome));
        }
        let one = BTreeSet::from([collection.clone()]);
        let pass = sync_pass::run(self.store, self.me, self.key, self.profiles, self.now_ms, false, Some(&one))?;
        let records = within_keyed(self.store, self.me, false, self.now_ms, Some(self.key.clone()), |ctx| {
            // What the pass could not write is not in the log, which is then not what the Vault holds.
            if log::is_held(ctx.conn, &collection).map_err(|e| e.to_string())? || sync_capture::waits_for_key(ctx.conn, &collection) {
                return Ok::<_, String>(Err(Outcome::Held));
            }
            let ring = ctx.keys.ring(&collection);
            local::records(ctx.conn, &ring, &collection).map(Ok)
        })??;
        let records = records.map_err(Stop::Told)?;
        Ok(Gathered { records, left_out: pass.unreadable })
    }

    /// The service has `push`: the keychain says so, and the kept bytes go.
    fn accept(&self, push: &Push) -> Result<(), Stop> {
        let collection = push.head.collection.as_str();
        self.locked(|conn| {
            let mark = match (push.base_generation, &push.member_list) {
                (0, Some(list)) => chain::founding(collection, &push.head, list),
                _ => store::mark(conn, self.marks, self.vault_id)?.ok_or("the mark of this copy is gone")?.next(&push.head, None),
            };
            let mark = mark.map_err(|e| format!("a push of this computer's own that does not check: {e:?}"))?;
            store::taken(conn, self.marks, self.vault_id, &mark)
        })
    }
}

/// The head `hash` names, among those the service holds after generation `since`.
async fn find(client: &Client, sign_in: &SignIn, collection: &str, since: u64, hash: &str) -> Result<Option<Head>, Failed> {
    let mut after = since;
    loop {
        let (page, more) = match client.heads_since(sign_in, collection, after).await {
            // There is no such copy, so it does not have the push.
            Err(Failed::Refused { status: 404, .. }) => return Ok(None),
            answer => answer?,
        };
        let last = page.last().map_or(after, |head| head.generation);
        if let Some(head) = page.into_iter().find(|head| head.hash().as_deref() == Some(hash)) {
            return Ok(Some(head));
        }
        if !more || last <= after {
            return Ok(None);
        }
        after = last;
    }
}

/// The mark after `head`, which is this computer's own push.
async fn mark_at(run: &Run<'_>, client: &Client, sign_in: &SignIn, head: &Head) -> Result<Mark, Stop> {
    let collection = head.collection.as_str();
    let marked = match head.kind {
        HeadKind::Data => {
            let before = run.locked(|conn| store::mark(conn, run.marks, run.vault_id))?;
            before.ok_or(Stop::Told(Outcome::Unopened))?.next(head, None)
        }
        HeadKind::Members | HeadKind::Epoch => {
            let lists = client.member_lists_since(sign_in, collection, 0).await?;
            let list = lists.iter().find(|list| list.hash().as_deref() == Some(head.members_ref.as_str()));
            chain::founding(collection, head, list.ok_or(Stop::Told(Outcome::NotChecked))?)
        }
    };
    marked.map_err(|_| Stop::Told(Outcome::NotChecked))
}

/// Asks the service whether it has the push whose head is `hash`, and keeps the answer: true when it does. An error leaves
/// the push as it was.
async fn settle(run: &Run<'_>, client: &Client, sign_in: &SignIn, collection: &str, hash: &str) -> Result<bool, Stop> {
    let (opens, since) = run.locked(|conn| {
        let opens = store::held(conn, run.key, run.vault_id)?.is_some();
        Ok((opens, store::mark(conn, run.marks, run.vault_id)?.map_or(0, |mark| mark.generation)))
    })?;
    if !opens {
        return Err(Stop::Told(Outcome::Unopened));
    }
    let Some(head) = find(client, sign_in, collection, since, hash).await? else {
        run.locked(|conn| store::not_taken(conn, run.marks, run.vault_id))?;
        return Ok(false);
    };
    let mark = mark_at(run, client, sign_in, &head).await?;
    run.locked(|conn| store::taken(conn, run.marks, run.vault_id, &mark))?;
    Ok(true)
}

/// Sends the kept bytes of a push. A no from the service may be to a second sending of one it has, so it is looked for.
async fn send(run: &Run<'_>, client: &Client, sign_in: &SignIn, body: &[u8], left_out: usize) -> Result<Outcome, Stop> {
    let push: Push = serde_json::from_slice(body).map_err(|_| "the kept push cannot be read".to_string())?;
    let collection = push.head.collection.clone();
    match client.push(sign_in, &collection, &push).await {
        Ok(()) => run.accept(&push)?,
        Err(Failed::Refused { code, .. }) => {
            let hash = push.head.hash().ok_or_else(|| "a head that cannot be hashed".to_string())?;
            if !settle(run, client, sign_in, &collection, &hash).await? {
                return Ok(Outcome::Refused(code));
            }
        }
        Err(failed) => return Err(failed.into()),
    }
    Ok(Outcome::Saved { sent: true, left_out })
}

fn not_built(why: NotBuilt) -> Stop {
    match why {
        NotBuilt::TooLarge(what) => Stop::Told(Outcome::TooLarge(what)),
        NotBuilt::MergeFirst => Stop::Told(Outcome::MergeFirst),
        NotBuilt::Nothing | NotBuilt::Failed => Stop::Broke("the push could not be built".to_string()),
    }
}

/// Founds the copy, under `collection` when an earlier founding was not taken.
async fn found(run: &Run<'_>, client: &Client, sign_in: &SignIn, collection: Option<String>) -> Result<Outcome, Stop> {
    let gathered = run.gather()?;
    let collection = collection.unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
    // A copy that never held a record needs no word of its end.
    let items: Vec<Item<'_>> = gathered.records.iter().filter(|r| r.body.is_some()).map(Local::item).collect();
    let founding = push::founding(&Founder { collection: &collection, seed: client.seed() }, &items).map_err(not_built)?;
    client.register(sign_in).await?;
    let body = run.locked(|conn| store::begin(conn, run.marks, run.key, run.vault_id, &sign_in.sub, &founding, run.now_ms))?;
    send(run, client, sign_in, &body, gathered.left_out).await
}

/// The versions of the copy that this computer has had and moved on from: what it has now is written over them.
fn moved_on<'a>(records: &'a [Local], copy: &Snapshot, outer: &dyn Fn(&str) -> String) -> Vec<Merged<'a>> {
    let theirs: BTreeMap<&str, &str> = copy.headers.iter().map(|h| (h.record_id.as_str(), h.version.as_str())).collect();
    let of = |record: &'a Local| {
        let held = *theirs.get(outer(&record.id).as_str())?;
        let version = record.had.iter().find(|v| v.text() == held)?;
        Some(Merged { id: &record.id, version })
    };
    records.iter().filter_map(of).collect()
}

/// Writes what changed since the copy was last written.
async fn update(run: &Run<'_>, client: &Client, sign_in: &SignIn) -> Result<Outcome, Stop> {
    let mark = run.locked(|conn| store::mark(conn, run.marks, run.vault_id))?.ok_or(Stop::Told(Outcome::Unopened))?;
    if let Fetched::Newer { .. } = read::since(client, sign_in, &mark).await? {
        return Ok(Outcome::Newer);
    }
    let (copy, _) = read::current(client, sign_in, &mark).await?;
    let gathered = run.gather()?;
    let held = run.locked(|conn| store::held(conn, run.key, run.vault_id))?.ok_or(Stop::Told(Outcome::Unopened))?;
    let outer = |id: &str| held.secret.outer(id);
    let in_copy: BTreeSet<&str> = copy.headers.iter().map(|h| h.record_id.as_str()).collect();
    let known = gathered.records.iter().filter(|r| r.body.is_some() || in_copy.contains(outer(&r.id).as_str()));
    let items: Vec<Item<'_>> = known.map(Local::item).collect();
    let merged = moved_on(&gathered.records, &copy, &outer);
    let written = match write::changes(client.seed(), &mark, &copy, &items, &merged) {
        Ok(written) => written,
        Err(NotBuilt::Nothing) => return Ok(Outcome::Saved { sent: false, left_out: gathered.left_out }),
        Err(why) => return Err(not_built(why)),
    };
    let body = run.locked(|conn| store::begin_next(conn, run.marks, run.vault_id, &sign_in.sub, &written.push, run.now_ms))?;
    send(run, client, sign_in, &body, gathered.left_out).await
}

async fn step(run: &Run<'_>, client: &Client, sign_in: &SignIn) -> Result<Outcome, Stop> {
    let next = run.locked(|conn| store::next(conn, run.marks, run.vault_id, &sign_in.sub, run.now_ms))?;
    match next {
        Next::Found { collection } => found(run, client, sign_in, collection).await,
        Next::Ready { .. } => update(run, client, sign_in).await,
        // Once it is in, what has changed since it was built follows.
        Next::Resend { body, .. } => match send(run, client, sign_in, &body, 0).await? {
            Outcome::Saved { .. } => match update(run, client, sign_in).await? {
                Outcome::Saved { left_out, .. } => Ok(Outcome::Saved { sent: true, left_out }),
                other => Ok(other),
            },
            other => Ok(other),
        },
        // Whether it was taken or not, the run after this one goes on from what is now known.
        Next::Look { collection, head_hash } => match settle(run, client, sign_in, &collection, &head_hash).await? {
            true => update(run, client, sign_in).await,
            false => Ok(Outcome::Waiting),
        },
        Next::OtherAccount => Ok(Outcome::OtherAccount),
        Next::Unmarked { .. } => Ok(Outcome::Unmarked),
    }
}

/// One run for the Vault `run.vault_id`. An error is something broken on this computer; everything the service or the
/// state of the copy says is an [`Outcome`].
pub async fn once(run: &Run<'_>, client: &Client, sign_in: &SignIn) -> Result<Outcome, String> {
    match step(run, client, sign_in).await {
        Ok(outcome) | Err(Stop::Told(outcome)) => Ok(outcome),
        Err(Stop::Broke(why)) => Err(why),
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
