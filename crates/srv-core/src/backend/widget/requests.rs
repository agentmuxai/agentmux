// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agents' requests to install a widget, waiting for the user
//! (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §10).
//!
//! `WidgetInstall` copies the package in (it then needs approval like any
//! other) and asks here. The UI shows each request as a prompt; the user's
//! answer reaches srv only through the host's approval route, which answers
//! every request for that version. An agent can ask; it can never answer.

use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use super::packages::{WidgetKind, WidgetPackageInfo};

/// Who a request is from when no agent made it: the prompt has a sentence for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum WidgetAskSource {
    /// The person updated it from the catalog.
    Catalog,
    /// An update that was still waiting when srv started.
    Waiting,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetInstallRequest {
    pub id: String,
    pub hash: String,
    pub name: String,
    pub version: String,
    /// The approved version installed now, when this asks to put another in its place: the request is an update.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub installed_version: Option<String>,
    pub description: Option<String>,
    pub author: Option<String>,
    pub kind: WidgetKind,
    pub permissions: Vec<String>,
    /// Who signed it (SPEC_WIDGET_SHARING_2026_10_10.md §2.3).
    pub signature: crate::backend::widget::signature::WidgetSignatureInfo,
    /// The agent that asked.
    pub agent: String,
    /// Set when no agent asked; `agent` is empty then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source: Option<WidgetAskSource>,
    /// The asking agent's pane, for the card there; empty when it has none (an unverified asker, a bundle import).
    pub block_id: String,
    #[ts(type = "number")]
    pub requested_ms: u64,
}

impl WidgetInstallRequest {
    pub fn of(pkg: &WidgetPackageInfo, agent: &str, block_id: &str) -> Self {
        Self {
            id: pkg.id.clone(),
            hash: pkg.hash.clone(),
            name: pkg.name.clone(),
            version: pkg.version.clone(),
            installed_version: None,
            description: pkg.description.clone(),
            author: pkg.author.clone(),
            kind: pkg.kind.clone(),
            permissions: pkg.permissions.clone(),
            signature: pkg.signature.clone(),
            agent: agent.to_string(),
            source: None,
            block_id: block_id.to_string(),
            requested_ms: agentmux_common::time::now_ms_u64(),
        }
    }

    /// Says which approved version this one would replace (`WidgetPackages::approved_version`).
    pub fn updating(mut self, installed: Option<String>) -> Self {
        self.installed_version = installed;
        self
    }

    /// A request no agent made, for the window to ask.
    pub fn from_source(pkg: &WidgetPackageInfo, source: WidgetAskSource) -> Self {
        Self { source: Some(source), ..Self::of(pkg, "", "") }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Approved,
    Declined,
}

#[derive(Default)]
pub struct Requests {
    pending: Mutex<Vec<(WidgetInstallRequest, Vec<oneshot::Sender<Answer>>)>>,
}

pub fn requests() -> &'static Requests {
    static REQUESTS: OnceLock<Requests> = OnceLock::new();
    REQUESTS.get_or_init(Requests::default)
}

/// At most this many requests wait at once; the oldest goes first.
const MAX_PENDING: usize = 32;

impl Requests {
    /// Asks the user; the receiver gets their answer. Asking again for the
    /// same version (the same files and the same signing key) joins the
    /// request already waiting; any other request for the widget is
    /// replaced, its waiters declined. The key counts because `widget.sig`
    /// isn't in the hash: a re-signed package must be shown with its new
    /// signer (SPEC_WIDGET_SHARING_2026_10_10.md §2.3).
    pub fn ask(&self, req: WidgetInstallRequest) -> oneshot::Receiver<Answer> {
        let (tx, rx) = oneshot::channel();
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let same = |r: &WidgetInstallRequest| r.id == req.id && r.hash == req.hash && r.signature.fingerprint == req.signature.fingerprint;
        pending.retain_mut(|(r, waiters)| {
            if r.id != req.id || same(r) {
                return true;
            }
            for tx in waiters.drain(..) {
                let _ = tx.send(Answer::Declined);
            }
            false
        });
        if let Some((kept, waiters)) = pending.iter_mut().find(|(r, _)| same(r)) {
            // Agents in two panes wait on one request: it names no single pane, so the window asks.
            if kept.block_id != req.block_id {
                kept.block_id.clear();
            }
            waiters.push(tx);
        } else {
            if pending.len() >= MAX_PENDING {
                pending.remove(0);
            }
            pending.push((req, vec![tx]));
        }
        rx
    }

    /// The user's answer for `id` at `hash`; returns whether anything waited.
    /// Any answer about a widget also ends requests for its other versions,
    /// which the user has now seen past.
    pub fn answer(&self, id: &str, hash: &str, answer: Answer) -> bool {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let mut found = false;
        pending.retain_mut(|(r, waiters)| {
            if r.id != id {
                return true;
            }
            let this_version = r.hash == hash;
            found |= this_version;
            for tx in waiters.drain(..) {
                let _ = tx.send(if this_version { answer } else { Answer::Declined });
            }
            false
        });
        found
    }

    /// Declines every request for `id`, whatever version (its package was
    /// uninstalled); returns whether any waited.
    pub fn decline_all(&self, id: &str) -> bool {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let before = pending.len();
        pending.retain_mut(|(r, waiters)| {
            if r.id != id {
                return true;
            }
            for tx in waiters.drain(..) {
                let _ = tx.send(Answer::Declined);
            }
            false
        });
        pending.len() != before
    }

    pub fn list(&self) -> Vec<WidgetInstallRequest> {
        self.pending.lock().unwrap_or_else(|p| p.into_inner()).iter().map(|(r, _)| r.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: &str, hash: &str, agent: &str) -> WidgetInstallRequest {
        WidgetInstallRequest {
            id: id.into(),
            hash: hash.into(),
            name: id.into(),
            version: "1.0.0".into(),
            installed_version: None,
            description: None,
            author: None,
            kind: WidgetKind::Sandboxed,
            permissions: vec![],
            signature: crate::backend::widget::signature::describe(id, None, &Default::default()),
            agent: agent.into(),
            source: None,
            block_id: String::new(),
            requested_ms: 0,
        }
    }

    #[tokio::test]
    async fn a_second_asker_in_another_pane_leaves_the_request_with_no_single_pane() {
        let r = Requests::default();
        let mut first = req("acme.x", "h1", "a");
        first.block_id = "b1".into();
        let _a = r.ask(first.clone());
        let _again = r.ask(first.clone());
        assert_eq!(r.list()[0].block_id, "b1", "the same pane asking again keeps its card");
        let mut other = first.clone();
        other.agent = "b".into();
        other.block_id = "b2".into();
        let _b = r.ask(other);
        assert_eq!(r.list().len(), 1);
        assert_eq!(r.list()[0].block_id, "", "two panes wait on it: the window asks");
    }

    #[tokio::test]
    async fn a_re_signed_package_replaces_the_waiting_request() {
        let r = Requests::default();
        let first = r.ask(req("acme.x", "h1", "a"));
        let mut resigned = req("acme.x", "h1", "a");
        resigned.signature.fingerprint = Some("AAAA-BBBB-CCCC-DDDD".into());
        let second = r.ask(resigned);
        assert_eq!(first.await.unwrap(), Answer::Declined, "the old signer's prompt is gone");
        let list = r.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].signature.fingerprint.as_deref(), Some("AAAA-BBBB-CCCC-DDDD"));
        assert!(r.answer("acme.x", "h1", Answer::Approved));
        assert_eq!(second.await.unwrap(), Answer::Approved);
    }

    #[tokio::test]
    async fn the_users_answer_reaches_every_agent_that_asked_for_that_version() {
        let r = Requests::default();
        let a = r.ask(req("acme.x", "h1", "Lark"));
        let b = r.ask(req("acme.x", "h1", "Korp"));
        assert_eq!(r.list().len(), 1, "one prompt per version");
        assert!(r.answer("acme.x", "h1", Answer::Approved));
        assert_eq!(a.await.unwrap(), Answer::Approved);
        assert_eq!(b.await.unwrap(), Answer::Approved);
        assert!(r.list().is_empty());
        assert!(!r.answer("acme.x", "h1", Answer::Approved), "nothing left to answer");
    }

    #[tokio::test]
    async fn uninstalling_declines_the_widgets_requests() {
        let r = Requests::default();
        let waiting = r.ask(req("acme.x", "h1", "Lark"));
        let other = r.ask(req("acme.y", "h1", "Lark"));
        assert!(r.decline_all("acme.x"));
        assert_eq!(waiting.await.unwrap(), Answer::Declined);
        assert_eq!(r.list().iter().map(|q| q.id.as_str()).collect::<Vec<_>>(), ["acme.y"]);
        assert!(!r.decline_all("acme.x"), "nothing left for it");
        drop(other);
    }

    #[tokio::test]
    async fn a_newer_version_replaces_the_older_request() {
        let r = Requests::default();
        let old = r.ask(req("acme.x", "h1", "Lark"));
        let new = r.ask(req("acme.x", "h2", "Lark"));
        assert_eq!(old.await.unwrap(), Answer::Declined, "the old request is declined");
        assert_eq!(r.list().iter().map(|q| q.hash.as_str()).collect::<Vec<_>>(), ["h2"]);
        let other = r.ask(req("acme.y", "h9", "Lark"));
        r.answer("acme.x", "h2", Answer::Declined);
        assert_eq!(new.await.unwrap(), Answer::Declined);
        assert_eq!(r.list().len(), 1, "another widget's request stays");
        drop(other);
    }
}
