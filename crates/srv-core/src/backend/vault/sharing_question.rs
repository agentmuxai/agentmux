// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! **Which computer leaves** (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md): when the computers in a shared Vault
//! disagree about which of them are in it, nothing is shared until a person answers. Each computer asks its own person, and the
//! answer given there decides there. It is the layer's own signed answer (`ops::answer`); this file says what to ask, takes the
//! answer, and says afterwards which computers have not answered yet and which answered differently, as far as this one knows.

use std::collections::BTreeSet;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use super::seal::Key;
use super::sharing::{self, clean_label, ShareError};
use super::sharing_remove;
use crate::backend::storage::store::Store;
use crate::backend::user_sync::members::{Chain, Change, Entry, Kind};
use crate::backend::user_sync::ops::{self, OpError};
use crate::backend::user_sync::within::{within_keyed, Identity};
use crate::backend::user_sync::{chain_store, log};

/// The question open in a shared Vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct QuestionLine {
    // The computers whose removals raised it: sent back with the answer, so that only this question is answered.
    pub asked: Vec<String>,
    // The computers it is about.
    pub computers: Vec<QuestionComputer>,
    // The answers there are. None is chosen for the person.
    pub choices: Vec<QuestionChoice>,
}

/// One computer a question is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct QuestionComputer {
    pub id: String,
    pub name: String,
    // It is the computer the pane is on.
    pub here: bool,
    // The computers that removed it, by name.
    pub by: Vec<String>,
    // When this computer first heard of that; 0 when it was not noted.
    #[ts(type = "number")]
    pub heard_at: i64,
}

/// One answer to a question: the computers that leave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct QuestionChoice {
    // Sent back with the answer.
    pub out: Vec<String>,
    // Everyone who is out after it, by name.
    pub names: Vec<String>,
}

/// What is left of a question answered here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AnsweredLine {
    // Computers still in the Vault that have not been heard to answer.
    pub waiting: Vec<String>,
    // Computers that answered otherwise.
    pub differing: Vec<DifferingAnswer>,
    // With two computers, the one this answer put out: it may still ask its own person.
    #[ts(optional)]
    pub may_ask: Option<MayAsk>,
}

/// The other computer of two, put out here and not heard to have answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MayAsk {
    pub machine: String,
    // It made the Vault, so there it turns sharing off rather than stops syncing.
    pub maker: bool,
}

/// Another computer's answer that differs from this one's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DifferingAnswer {
    // The computer that gave it, by name.
    pub machine: String,
    // There, the computer the pane is on is the one that left.
    pub left_here: bool,
}

fn db(e: rusqlite::Error) -> ShareError {
    ShareError::Layer(e.to_string())
}

fn name_in(chain: &Chain, id: &str) -> String {
    chain.subject_of(id).map(|m| clean_label(&m.sealed_label)).unwrap_or_else(|| id.chars().take(8).collect())
}

/// Every entry held, the chain's first.
fn held(chain: &Chain) -> Vec<Entry> {
    chain.entries.iter().cloned().chain(chain.beside()).collect()
}

/// Notes when each entry that puts a computer out was first heard here, for the question to say.
pub fn note_heard(conn: &Connection, chain: &Chain, collection: &str, now_ms: i64) -> rusqlite::Result<()> {
    sharing::init(conn)?;
    for entry in held(chain).iter().filter(|e| !e.change.puts_out().is_empty()) {
        conn.execute("INSERT OR IGNORE INTO db_sync_vault_heard (vault, hash, heard_ms) VALUES (?1, ?2, ?3)", params![collection, entry.hash(), now_ms])?;
    }
    Ok(())
}

fn heard(conn: &Connection, collection: &str, hash: &str) -> Option<i64> {
    conn.query_row("SELECT heard_ms FROM db_sync_vault_heard WHERE vault = ?1 AND hash = ?2", params![collection, hash], |r| r.get(0)).optional().ok().flatten()
}

/// The question a person on this computer (`me`) has to answer for `collection`, if one is open. One at a time.
pub fn question(conn: &Connection, collection: &str, me: &str) -> Option<QuestionLine> {
    let chain = chain_store::load(conn, collection).ok()??;
    let open = chain.verdict(collection, me).questions.into_iter().next()?;
    let entries = held(&chain);
    let concerned: BTreeSet<String> = open.asked.union(&open.about).cloned().collect();
    let computers = concerned
        .iter()
        .map(|id| {
            let removals: Vec<&Entry> = entries.iter().filter(|e| e.signer != *id && e.change.puts_out().contains(&id.as_str())).collect();
            let by: BTreeSet<String> = removals.iter().map(|e| name_in(&chain, &e.signer)).collect();
            let heard_at = removals.iter().filter_map(|e| heard(conn, collection, &e.hash())).min().unwrap_or(0);
            QuestionComputer { id: id.clone(), name: name_in(&chain, id), here: id == me, by: by.into_iter().collect(), heard_at }
        })
        .collect();
    // Two that removed each other: either of them leaves, or, where one removed several, everyone but this computer does.
    // Otherwise the removed one stays out, alone or with those it removed.
    let outs: Vec<BTreeSet<String>> = if open.mutual {
        let others: Option<BTreeSet<String>> = concerned.contains(me).then(|| concerned.iter().filter(|id| *id != me).cloned().collect());
        concerned.iter().map(|id| BTreeSet::from([id.clone()])).chain(others).collect()
    } else {
        vec![open.asked.clone(), concerned]
    };
    // Only what would be taken here and close the question is offered, once for each set of computers it puts out.
    let mut offered = BTreeSet::new();
    let choices = outs
        .into_iter()
        .filter_map(|out| {
            let gone = ops::would_leave(&chain, collection, me, &open.asked, &out)?;
            let names: Vec<String> = gone.iter().map(|id| name_in(&chain, id)).collect();
            offered.insert(gone).then(|| QuestionChoice { names, out: out.into_iter().collect() })
        })
        .collect();
    Some(QuestionLine { asked: open.asked.into_iter().collect(), computers, choices })
}

/// What is left after this computer (`me`) answered a question in `collection`; nothing when there is nothing left to say.
pub fn answered(conn: &Connection, collection: &str, me: &str) -> Option<AnsweredLine> {
    let chain = chain_store::load(conn, collection).ok()??;
    let at = chain.entries.iter().position(|e| e.signer == me && matches!(e.change, Change::Settle { .. }))?;
    let verdict = chain.verdict(collection, me);
    let state = chain.state(collection).ok()?;
    let entries = held(&chain);
    // The computers in the Vault when the question arose: those still in it and those the answer puts out. One removed
    // long before is neither.
    let then: BTreeSet<&str> = state
        .members
        .values()
        .filter(|m| m.kind == Kind::Machine)
        .map(|m| m.id.as_str())
        .chain(chain.entries[at].change.puts_out())
        .filter(|id| *id != me)
        .collect();
    // Only computers that were in before the answer can be asked the same.
    let before: BTreeSet<&str> = chain.entries[..at]
        .iter()
        .filter_map(|e| match &e.change {
            Change::Found { member, .. } | Change::Add { member } => Some(member.id.as_str()),
            _ => None,
        })
        .collect();
    let waiting = state
        .members
        .values()
        .filter(|m| m.kind == Kind::Machine && m.id != me && before.contains(m.id.as_str()))
        .filter(|m| !entries.iter().any(|e| e.signer == m.id && matches!(e.change, Change::Settle { .. })))
        .map(|m| clean_label(&m.sealed_label))
        .collect();
    let differing = verdict
        .differing
        .iter()
        .map(|e| DifferingAnswer { machine: name_in(&chain, &e.signer), left_here: e.change.puts_out().contains(&me) })
        .collect();
    let answered_from = |id: &str| entries.iter().any(|e| e.signer == id && matches!(e.change, Change::Settle { .. }));
    let may_ask = then
        .iter()
        .find(|id| then.len() == 1 && !state.members.contains_key(**id) && !answered_from(id))
        .map(|id| MayAsk { machine: name_in(&chain, id), maker: sharing_remove::maker(conn, collection).as_deref() == Some(*id) });
    // An answer made before this computer was in the Vault, and taken on joining, was not asked of its person: only what
    // differs from it is said.
    let line = if taken_on_joining(&chain.entries, at, me) { AnsweredLine { differing, ..AnsweredLine::default() } } else { AnsweredLine { waiting, differing, may_ask } };
    (line != AnsweredLine::default()).then_some(line)
}

/// Whether the answer of `me` at `at` repeats one that another computer had signed before `me` was let in.
fn taken_on_joining(entries: &[Entry], at: usize, me: &str) -> bool {
    let said = |e: &Entry| match &e.change {
        Change::Settle { asked, out, .. } => Some((asked.clone(), out.clone())),
        _ => None,
    };
    let let_in = entries[..at].iter().rposition(|e| matches!(&e.change, Change::Found { member, .. } | Change::Add { member } if member.id == me));
    let_in.is_some_and(|joined| entries[..joined].iter().any(|e| e.signer != me && said(e) == said(&entries[at])))
}

/// A person's answer on this computer to the open question of the shared Vault `vault_id`: the computers of `out` leave.
/// `asked` and `out` are those of one of the question's choices, so that an answer to a question that has changed is refused.
pub fn answer(store: &Store, me: &Identity, key: &Key, vault_id: &str, asked: &[String], out: &[String], now_ms: i64) -> Result<(), ShareError> {
    within_keyed(store, me, false, now_ms, Some(key.clone()), |ctx| {
        if !ctx.active {
            return Err(ShareError::NotActive);
        }
        let s = sharing::get(ctx.conn, vault_id).map_err(db)?.ok_or(ShareError::NotShared)?;
        question(ctx.conn, &s.collection, ctx.me.id)
            .filter(|q| q.asked == asked && q.choices.iter().any(|c| c.out == out))
            .ok_or(ShareError::NoQuestion)?;
        // The answer names what each computer had written: not while this one is still catching up.
        if log::is_held(ctx.conn, &s.collection).map_err(db)? {
            return Err(ShareError::Busy);
        }
        let (asked, out) = (asked.iter().cloned().collect(), out.iter().cloned().collect());
        ops::answer(ctx, &s.collection, &asked, &out).map(drop).map_err(|e| match e {
            OpError::NoKey => ShareError::NoKey,
            other => ShareError::Layer(format!("{other:?}")),
        })
    })
    .map_err(ShareError::Layer)?
}
