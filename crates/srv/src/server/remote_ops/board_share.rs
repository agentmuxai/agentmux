// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Shared boards in srv (SPEC_SHARED_KANBAN_ACROSS_MACHINES): switching one on and off, joining one another of the
//! person's machines offers, and the pass that writes what changed here and takes what arrived. The rules are
//! `user_sync::kanban`, `kanban_share` and `kanban_take`. Sharing is off until the person switches a board on; a
//! machine joins with no prompt only when it is proven to be their own, and any other waits for their yes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use super::sync_loop::{self, Seen};
use super::sync_ops::{self, with_ctx};
use super::{send, AppState};
use crate::backend::reactive::registry::local_host_label;
use crate::backend::storage::wan_identity::{self, WanIdentityStore};
use crate::backend::storage::work_boards::{Board, BoardEvent};
use crate::backend::user_sync::kanban::{self, Capturing};
use crate::backend::user_sync::kanban_cards;
use crate::backend::user_sync::kanban_share::{self, Shared};
use crate::backend::user_sync::kanban_take::{self, Taking};
use crate::backend::user_sync::log::Signer;
use crate::backend::user_sync::members::Kind;
use crate::backend::user_sync::ops::{Ctx, JoinReq, Joined};
use crate::backend::vault::sharing::{self, Offer};
use crate::server::reactive::lan_continuity::instance_trust;

/// Whether the last look found a shared board: a change on a board wakes the loop only then.
static SHARING: AtomicBool = AtomicBool::new(false);

/// A board changed here: if a board is shared, the other machines hear of it now and not at the next tick.
pub(crate) fn kanban_changed() {
    if SHARING.load(Ordering::Relaxed) {
        sync_loop::wake();
    }
}

fn wan(state: &AppState) -> Result<Arc<WanIdentityStore>, String> {
    state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| "this install has no identity yet".to_string())
}

/// `f` over the Kanban's store, which holds the boards' tables and their logs.
fn step<R>(state: &AppState, f: impl FnOnce(&mut Ctx) -> R) -> Result<R, String> {
    with_ctx(&state.work_store, &wan(state)?, false, f).map_err(|e| e.message)
}

/// Whether the Kanban's store has ever shared or joined a board.
fn any(state: &AppState) -> bool {
    state.work_store.conn().lock().is_ok_and(|conn| kanban_share::any(&conn))
}

/// The other machines in a board's collection.
fn members_of(ctx: &Ctx, collection: &str) -> Vec<String> {
    let Some(state) = ctx.chains.get(collection).and_then(|c| c.state(collection).ok()) else { return Vec::new() };
    state.members.values().filter(|m| m.kind == Kind::Machine && m.id != ctx.me.id).map(|m| m.id.clone()).collect()
}

/// Writes what changed on the shared boards into their logs, gives members their numbers and takes what arrived. True
/// when something shown here changed. Blocking.
pub(super) fn pass(state: &AppState) -> bool {
    if !any(state) {
        return false;
    }
    match step(state, run) {
        Ok(Ok(changed)) => changed,
        Ok(Err(e)) | Err(e) => {
            tracing::warn!(error = %e, "kanban sync: the pass did not finish");
            false
        }
    }
}

fn run(ctx: &mut Ctx) -> Result<bool, String> {
    let conn = ctx.conn;
    let boards = kanban_share::shared(conn).map_err(|e| e.to_string())?;
    SHARING.store(!boards.is_empty(), Ordering::Relaxed);
    if boards.is_empty() || !ctx.active {
        return Ok(false);
    }
    let members: Vec<(Shared, Vec<String>)> = boards.into_iter().map(|b| (b.clone(), members_of(ctx, &b.collection))).collect();
    let keys = ctx.keys;
    let ring_of = |collection: &str| keys.ring(collection);
    let label = local_host_label();
    let now = ctx.now_ms;
    let mut signer = Signer { machine: ctx.me.id, private: ctx.me.private, clock: ctx.clock };
    let with = Capturing { ring_of: &ring_of, label: &label, now_ms: now };
    kanban::capture(conn, &mut signer, &with).map_err(|e| format!("capture: {e:?}"))?;
    for (board, others) in &members {
        kanban_share::give_ranges(conn, &mut signer, &ring_of(&board.collection), board, others, now).map_err(|e| format!("numbers: {e:?}"))?;
    }
    let taken = kanban_take::take(conn, &Taking { ring_of: &ring_of, me: ctx.me.id, now_ms: now }).map_err(|e| format!("take: {e}"))?;
    Ok(taken.changed > 0)
}

fn board_of(state: &AppState, board: &str) -> Result<Board, String> {
    state.work_store.work_board_resolve(Some(board), now_ms()).map_err(|e| e.to_string())
}

/// Tells the person's other machines that there is something to look at.
fn announce(state: &AppState) {
    sync_loop::wake();
    let told = state.clone();
    tokio::spawn(async move { sync_loop::knock_peers(&told).await });
}

/// A line in the board's history for a switch of its sharing: who, and which way. `by` is an agent's name, or empty
/// for the person. A failure to write it never fails the switch itself.
fn note_switch(state: &AppState, board: &Board, on: bool, by: &str) {
    let ev = BoardEvent {
        at: now_ms(),
        actor: by.to_string(),
        actor_kind: if by.is_empty() { "operator" } else { "agent" }.to_string(),
        kind: "sharing".to_string(),
        body: format!("switched network sharing {}", if on { "on" } else { "off" }),
        detail: String::new(),
    };
    if let Err(e) = state.work_store.work_board_event_add(&board.id, &ev) {
        tracing::warn!(board = %board.slug, error = %e, "kanban sync: could not record the switch in the board's history");
    }
}

/// LAN sharing switched on for a board, by the person (`by` empty) or an agent. Blocking.
pub(crate) fn turn_on(state: &AppState, board: &str, by: &str) -> Result<(), String> {
    let board = board_of(state, board)?;
    let host = local_host_label();
    step(state, |ctx| kanban_share::turn_on(ctx, &board.id, &host, by))??;
    note_switch(state, &board, true, by);
    SHARING.store(true, Ordering::Relaxed);
    announce(state);
    Ok(())
}

/// A board's sharing switched off. Every card stays on every machine. Blocking.
pub(crate) fn turn_off(state: &AppState, board: &str, by: &str) -> Result<(), String> {
    let board = board_of(state, board)?;
    let stopped = {
        let conn = state.work_store.conn().lock().map_err(|_| "the store is busy".to_string())?;
        kanban_share::any(&conn) && kanban_share::stop(&conn, &board.id, by).map_err(|e| e.to_string())?
    };
    if stopped {
        note_switch(state, &board, false, by);
    }
    Ok(())
}

/// What an agent is told when a card it filed or moved is on a shared board: that it goes to other computers, and to how
/// many. None for any other board. Blocking.
pub(crate) fn shared_note(state: &AppState, board_id: &str) -> Option<String> {
    if !state.work_store.conn().lock().is_ok_and(|conn| kanban_share::is_shared(&conn, board_id).unwrap_or(false)) {
        return None;
    }
    let computers = step(state, |ctx| {
        let board = kanban_share::shared(ctx.conn).ok()?.into_iter().find(|b| b.board_id == board_id)?;
        Some(members_of(ctx, &board.collection).len())
    });
    Some(match computers {
        Ok(Some(0)) => "This board is shared: the card goes to the person's other computers as they join (none has yet).".to_string(),
        Ok(Some(1)) => "This board is shared: the card also goes to 1 other computer of the person's.".to_string(),
        Ok(Some(n)) => format!("This board is shared: the card also goes to {n} other computers of the person's."),
        _ => "This board is shared with the person's other computers: the card goes to them.".to_string(),
    })
}

/// The person's yes to a computer that asked to join a board. Blocking.
pub(crate) fn allow(state: &AppState, board: &str, machine: &str) -> Result<(), String> {
    let board = board_of(state, board)?;
    step(state, |ctx| kanban_share::allow(ctx, &board.id, machine))??;
    announce(state);
    Ok(())
}

/// Writes this computer's edit of another computer's card into the board's log, and takes it into the card as shown
/// here. The card's home takes it when it hears of it. Blocking.
pub(crate) fn edit_theirs(state: &AppState, board: &str, task: &str, fields: &[(&str, Value)]) -> Result<(), String> {
    step(state, |ctx| -> Result<(), String> {
        if !ctx.active {
            return Err("another AgentMux on this computer does the sharing: edit it there".to_string());
        }
        let conn = ctx.conn;
        let collection = kanban_share::collection_of(conn, board).map_err(|e| e.to_string())?.ok_or("this board is not shared")?;
        if kanban_share::switched_off(conn, &collection) {
            return Err("sharing of this board is off here, so the card's computer would not hear of the change".to_string());
        }
        let ring = ctx.keys.ring(&collection);
        let now = ctx.now_ms;
        let mut signer = Signer { machine: ctx.me.id, private: ctx.me.private, clock: ctx.clock };
        for (field, value) in fields {
            let record = format!("{task}.{field}");
            kanban::write_if_changed(conn, &mut signer, &ring, &collection, &record, value, now).map_err(|e| format!("not written: {e:?}"))?;
        }
        Ok(())
    })??;
    pass(state);
    sync_loop::wake();
    Ok(())
}

/// Why `named` (an id or a ref) can't be claimed here, when it is a card of another computer. A card of this computer
/// by that name comes first.
pub(crate) fn not_ours(state: &AppState, named: &str) -> Option<String> {
    if state.work_store.work_board_get(named).ok().flatten().is_some() {
        return None;
    }
    let conn = state.work_store.conn().lock().ok()?;
    let theirs = kanban_cards::find(&conn, named)?;
    Some(format!("{}'s home is {}: only the agents there can take it.", theirs.task.card.name(), theirs.home))
}

/// The boards this machine shares or shared (`on` says which, `by` who switched it last: an agent's name, empty for
/// the person, null for a board this computer joined), and the computers waiting for the person's yes. Blocking.
pub(crate) fn status(state: &AppState) -> Result<Value, String> {
    if !any(state) {
        return Ok(json!({ "boards": [], "waiting": [] }));
    }
    step(state, |ctx| -> Result<Value, String> {
        let boards: Vec<Value> = kanban_share::switched(ctx.conn)
            .map_err(|e| e.to_string())?
            .iter()
            .map(|s| {
                let b = &s.board;
                let dropped = kanban_share::dropped(ctx.conn, &b.collection).unwrap_or(0);
                let computers = members_of(ctx, &b.collection).len();
                json!({ "board": b.board_id, "on": s.on, "by": s.by, "founded_here": b.founder == ctx.me.id, "computers": computers, "dropped": dropped })
            })
            .collect();
        let waiting: Vec<Value> =
            kanban_share::waiting(ctx).into_iter().map(|w| json!({ "board": w.board_id, "machine": w.machine, "label": w.label })).collect();
        Ok(json!({ "boards": boards, "waiting": waiting }))
    })?
}

/// What switching a board's sharing on would send, and to which computers: how many cards, and the computers on the
/// network now that are proven to be the person's own.
pub(crate) async fn preview(state: &AppState, board: &str) -> Result<Value, String> {
    let board = board_of(state, board)?;
    let cards: i64 = {
        let conn = state.work_store.conn().lock().map_err(|_| "the store is busy".to_string())?;
        let counted: rusqlite::Result<i64> = conn.query_row("SELECT COUNT(*) FROM db_work_cards WHERE board_id = ?1", [&board.id], |r| r.get(0));
        counted.map_err(|e| e.to_string())?
    };
    let mut computers = Vec::new();
    for peer in sync_loop::seen_on_lan(state) {
        if !peer.install_id.is_empty() && sync_ops::proves_the_person(&instance_trust(state, &peer.install_id).await) {
            computers.push(peer.host.split('/').next().unwrap_or_default().to_string());
        }
    }
    computers.sort();
    computers.dedup();
    Ok(json!({ "board": board.name, "cards": cards, "computers": computers }))
}

/// Joins one board `peer` offers, if this machine takes it: asks to join, and on being added takes the chain and the
/// keys. The board appears once its founder has given this machine its numbers.
pub(super) async fn join(state: &AppState, slug: &str, peer: &Seen, offer: Offer) {
    let here = local_host_label();
    let wanted = offer.clone();
    let asked = state.clone();
    let subject = tokio::task::spawn_blocking(move || step(&asked, |ctx| kanban_share::wants(ctx, &wanted).then(|| sharing::me(ctx, &here)).flatten())).await;
    let Ok(Ok(Some(subject))) = subject else { return };
    let Ok(params) = serde_json::to_value(JoinReq { collection: offer.collection.clone(), subject }) else { return };
    // A join that waits for a person is left: this machine asks again at its next look.
    let answer = send::call(state, slug, &peer.host, "sync.join", params, sync_loop::REASON).await;
    let Ok(Joined::Added { entries, keys, sigs }) = sync_loop::answer_of::<Joined>(answer) else { return };
    let (from, taking) = (peer.install_id.clone(), state.clone());
    let arrived = tokio::task::spawn_blocking(move || step(&taking, |ctx| kanban_share::arrive(ctx, &from, &offer, entries, keys, sigs))).await;
    match arrived {
        Ok(Ok(Ok(board))) => {
            tracing::info!(board = %board, peer = %peer.host, "kanban sync: joined a board of another computer");
            SHARING.store(true, Ordering::Relaxed);
            sync_loop::wake();
        }
        Ok(Ok(Err(e))) => tracing::warn!(peer = %peer.host, error = %e, "kanban sync: a board from another computer did not arrive"),
        _ => {}
    }
}
