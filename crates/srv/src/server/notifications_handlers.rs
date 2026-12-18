// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `notifications.record`, `.list`, `.mark_read`, `.remove` and `.clear`: the history of toasts, kept for the whole app
//! (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §4), and `.notices` and `.notice_set`: what the person has done with
//! each kind of notice (§6).
//!
//! All are **window only**: a toast is the person's own view, and an agent neither reads nor writes it. Every change to the list is
//! told to every window with `notifications:changed`, carrying the unread count, so a window sets its badge without reading the
//! list. A store that cannot be read is an error to the caller (the window keeps the row in its queue and sends it again) and
//! never stops the toast itself.

use std::sync::Arc;

use crate::backend::mps_events::NotificationsChanged;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    CommandNoticeSetData, CommandNotificationsListData, CommandNotificationsMarkReadData, CommandNotificationsRemoveData, NoArgsReq, NoticeSetResult,
    NoticesResult, NotificationRow, NotificationsListResult, NotificationsUnread, RpcContext, COMMAND_NOTIFICATIONS_CLEAR, COMMAND_NOTIFICATIONS_LIST,
    COMMAND_NOTIFICATIONS_MARK_READ, COMMAND_NOTIFICATIONS_NOTICES, COMMAND_NOTIFICATIONS_NOTICE_SET, COMMAND_NOTIFICATIONS_RECORD,
    COMMAND_NOTIFICATIONS_REMOVE,
};

use super::AppState;

const WHY: &str = "only the person reads or changes the history of notifications, in the AgentMux window";

fn unread(state: &AppState, command: &str) -> Result<NotificationsUnread, String> {
    let n = state.id_store.notification_unread().map_err(|e| format!("{command}: {e}"))?;
    let worst = state.id_store.notification_worst_unread().map_err(|e| format!("{command}: {e}"))?;
    Ok(NotificationsUnread { unread: n.max(0) as u32, worst: worst.to_string() })
}

/// Tell every window the list changed, and answer the caller with the same count.
fn changed(state: &AppState, command: &str) -> Result<NotificationsUnread, String> {
    let n = unread(state, command)?;
    state.broker.publish_event::<NotificationsChanged>(&n, vec![], 0);
    Ok(n)
}

fn record(state: &AppState, ctx: &RpcContext, row: NotificationRow) -> Result<NotificationsUnread, String> {
    const L: &str = "notifications.record";
    ctx.operator_only(WHY)?;
    state.id_store.notification_record(&row.into(), agentmux_common::time::now_ms()).map_err(|e| format!("{L}: {e}"))?;
    changed(state, L)
}

fn list(state: &AppState, ctx: &RpcContext, cmd: CommandNotificationsListData) -> Result<NotificationsListResult, String> {
    const L: &str = "notifications.list";
    ctx.operator_only(WHY)?;
    let rows = state.id_store.notification_list(cmd.limit.map(|n| n as usize)).map_err(|e| format!("{L}: {e}"))?;
    Ok(NotificationsListResult { rows: rows.into_iter().map(Into::into).collect(), unread: unread(state, L)?.unread })
}

fn mark_read(state: &AppState, ctx: &RpcContext, cmd: CommandNotificationsMarkReadData) -> Result<NotificationsUnread, String> {
    const L: &str = "notifications.mark_read";
    ctx.operator_only(WHY)?;
    let n = state.id_store.notification_mark_read(cmd.ids.as_deref()).map_err(|e| format!("{L}: {e}"))?;
    if n == 0 {
        return unread(state, L);
    }
    changed(state, L)
}

fn remove(state: &AppState, ctx: &RpcContext, cmd: CommandNotificationsRemoveData) -> Result<NotificationsUnread, String> {
    const L: &str = "notifications.remove";
    ctx.operator_only(WHY)?;
    if !state.id_store.notification_remove(&cmd.id).map_err(|e| format!("{L}: {e}"))? {
        return unread(state, L);
    }
    changed(state, L)
}

fn clear(state: &AppState, ctx: &RpcContext) -> Result<NotificationsUnread, String> {
    const L: &str = "notifications.clear";
    ctx.operator_only(WHY)?;
    state.id_store.notification_clear().map_err(|e| format!("{L}: {e}"))?;
    changed(state, L)
}

fn notices(state: &AppState, ctx: &RpcContext) -> Result<NoticesResult, String> {
    const L: &str = "notifications.notices";
    ctx.operator_only(WHY)?;
    let rows = state.id_store.notice_list().map_err(|e| format!("{L}: {e}"))?;
    Ok(NoticesResult { rows: rows.into_iter().map(Into::into).collect() })
}

fn notice_set(state: &AppState, ctx: &RpcContext, cmd: CommandNoticeSetData) -> Result<NoticeSetResult, String> {
    const L: &str = "notifications.notice_set";
    ctx.operator_only(WHY)?;
    let now = agentmux_common::time::now_ms();
    let subjects = cmd.subjects.unwrap_or_default();
    let mut fresh = 0;
    match cmd.op.as_str() {
        "told" => fresh = state.id_store.notice_told(&cmd.key, &subjects, now).map_err(|e| format!("{L}: {e}"))?,
        "snooze" => state.id_store.notice_snooze(&cmd.key, cmd.until_ms.unwrap_or(0), cmd.version.as_deref().unwrap_or(""), now).map_err(|e| format!("{L}: {e}"))?,
        "dismiss" => state.id_store.notice_dismiss(&cmd.key, &subjects, now).map_err(|e| format!("{L}: {e}"))?,
        other => return Err(format!("{L}: unknown op {other:?} (told, snooze or dismiss)")),
    }
    let rows = state.id_store.notice_list().map_err(|e| format!("{L}: {e}"))?;
    // Every window re-reads the notices when the list is told to change: the event carries the unread count it always does.
    if fresh > 0 || cmd.op != "told" {
        let n = unread(state, L)?;
        state.broker.publish_event::<NotificationsChanged>(&n, vec![], 0);
    }
    Ok(NoticeSetResult { rows: rows.into_iter().map(Into::into).collect(), fresh: fresh as u32 })
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_NOTIFICATIONS_RECORD, move |row: NotificationRow, ctx| {
        let s = s.clone();
        async move { record(&s, &ctx, row) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_NOTIFICATIONS_LIST, move |cmd: CommandNotificationsListData, ctx| {
        let s = s.clone();
        async move { list(&s, &ctx, cmd) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_NOTIFICATIONS_MARK_READ, move |cmd: CommandNotificationsMarkReadData, ctx| {
        let s = s.clone();
        async move { mark_read(&s, &ctx, cmd) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_NOTIFICATIONS_REMOVE, move |cmd: CommandNotificationsRemoveData, ctx| {
        let s = s.clone();
        async move { remove(&s, &ctx, cmd) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_NOTIFICATIONS_NOTICES, move |_req: Option<NoArgsReq>, ctx| {
        let s = s.clone();
        async move { notices(&s, &ctx) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_NOTIFICATIONS_NOTICE_SET, move |cmd: CommandNoticeSetData, ctx| {
        let s = s.clone();
        async move { notice_set(&s, &ctx, cmd) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_NOTIFICATIONS_CLEAR, move |_req: Option<NoArgsReq>, ctx| {
        let s = s.clone();
        async move { clear(&s, &ctx) }
    });
}
