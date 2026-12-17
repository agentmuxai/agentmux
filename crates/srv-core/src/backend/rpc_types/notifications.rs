// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The history of toasts (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §4). All of it is window only: a toast is
//! the person's own view of what happened, and an agent has no business reading or writing it.

use serde::{Deserialize, Serialize};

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
