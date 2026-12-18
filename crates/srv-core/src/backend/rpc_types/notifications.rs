// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The history of toasts (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §4). All of it is window only: a toast is
//! the person's own view of what happened, and an agent has no business reading or writing it.

use serde::{Deserialize, Serialize};

use crate::backend::storage::notice_state::NoticeState;
use crate::backend::storage::notification_history::Row;

/// One kept toast. `message_params` and `action` are JSON text (`""` for none), written and read by the window.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotificationRow {
    pub id: String,
    #[ts(type = "number")]
    pub at_ms: i64,
    pub source: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub icon: String,
    pub title: String,
    pub text: String,
    pub message_key: String,
    pub message_params: String,
    pub action: String,
    pub state: String,
}

impl From<Row> for NotificationRow {
    fn from(r: Row) -> Self {
        NotificationRow {
            id: r.id,
            at_ms: r.at_ms,
            source: r.source,
            kind: r.kind,
            icon: r.icon,
            title: r.title,
            text: r.text,
            message_key: r.message_key,
            message_params: r.message_params,
            action: r.action,
            state: r.state,
        }
    }
}

impl From<NotificationRow> for Row {
    fn from(r: NotificationRow) -> Self {
        Row {
            id: r.id,
            at_ms: r.at_ms,
            source: r.source,
            kind: r.kind,
            icon: r.icon,
            title: r.title,
            text: r.text,
            message_key: r.message_key,
            message_params: r.message_params,
            action: r.action,
            state: r.state,
        }
    }
}

/// `notifications.list`: the kept toasts, newest first, at most `limit` (200 when none).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandNotificationsListData {
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub limit: Option<u32>,
}

/// The answer of `notifications.list`: the rows, and how many of all of them are unread.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotificationsListResult {
    pub rows: Vec<NotificationRow>,
    #[ts(type = "number")]
    pub unread: u32,
}

/// `notifications.mark_read`: these rows are read, or every row when `ids` is left out.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandNotificationsMarkReadData {
    #[serde(default)]
    #[ts(optional)]
    pub ids: Option<Vec<String>>,
}

/// `notifications.remove`: this row goes.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandNotificationsRemoveData {
    pub id: String,
}

/// How many kept toasts are unread and the worst type among them (`error`, else `warning`, else none): the answer of every change to the list, and the payload of `notifications:changed`.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotificationsUnread {
    #[ts(type = "number")]
    pub unread: u32,
    pub worst: String,
}

/// What is kept for one kind of notice (§6): the subjects the person was told about, the subjects dismissed for good, and a snooze.
/// Subjects are ids, never values.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NoticeStateRow {
    pub key: String,
    pub told: Vec<String>,
    pub dismissed: Vec<String>,
    /// Hidden until this time, in milliseconds (0: none).
    #[ts(type = "number")]
    pub snooze_until_ms: i64,
    /// Hidden while the app is still this version (empty: none).
    pub snooze_version: String,
}

impl From<NoticeState> for NoticeStateRow {
    fn from(s: NoticeState) -> Self {
        NoticeStateRow { key: s.key, told: s.told, dismissed: s.dismissed, snooze_until_ms: s.snooze_until_ms, snooze_version: s.snooze_version }
    }
}

/// The answer of `notifications.notices`: what is kept for every kind of notice.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NoticesResult {
    pub rows: Vec<NoticeStateRow>,
}

/// `notifications.notice_set`: `op` is `told` (the person was told about `subjects`), `snooze` (until `until_ms`, or while the app is
/// `version`) or `dismiss` (never raise `subjects` again).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandNoticeSetData {
    pub key: String,
    pub op: String,
    #[serde(default)]
    #[ts(optional)]
    pub subjects: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub until_ms: Option<i64>,
    #[serde(default)]
    #[ts(optional)]
    pub version: Option<String>,
}

/// The answer of `notifications.notice_set`: what is kept now, and for `told`, how many subjects were not told before.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NoticeSetResult {
    pub rows: Vec<NoticeStateRow>,
    #[ts(type = "number")]
    pub fresh: u32,
}
