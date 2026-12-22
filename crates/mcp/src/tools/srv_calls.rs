// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One way for a tool to ask this agent's srv: the address, the instance key, the request and
//! the words of a failure, written once.
//!
//! An agent reads a failure's words and acts on them, so they are the ones each call has always
//! used: `request failed: ..` when srv was not reached, `<name> failed: HTTP <status> — <what srv
//! said>` when srv refused, with srv's body whole, and `response parse failed: ..` when the answer
//! is not JSON. `srv_calls_tests.rs` pins them call by call.
//!
//! The calls that word a failure the longer way (`srv_http::describe_http_error`) still go
//! through `srv_get_json` and `srv_post_json`; the tools that write their request by hand move
//! here family by family.

use serde::de::DeserializeOwned;
use serde::Serialize;

use super::*;

/// The name a call's failure carries, and the mark between the status and what srv said: a dash,
/// except in the messages that have always had a hyphen.
#[derive(Clone, Copy)]
pub(super) struct Named<'a> {
    label: &'a str,
    mark: &'a str,
}

impl<'a> Named<'a> {
    pub(super) fn with_hyphen(label: &'a str) -> Self {
        Named { label, mark: "-" }
    }
}

impl<'a> From<&'a str> for Named<'a> {
    fn from(label: &'a str) -> Self {
        Named { label, mark: "—" }
    }
}

impl ToolCtx<'_> {
    fn srv_url(&self, path: &str) -> String {
        format!("{}{path}", self.local_url.trim_end_matches('/'))
    }

    /// GET `path` with `query`: srv's answer, as JSON.
    pub(super) async fn get_json<'n>(&self, path: &str, query: &[(&str, &str)], name: impl Into<Named<'n>>) -> Result<Value> {
        let sent = self.client.get(self.srv_url(path)).header(AUTH_KEY_HEADER, self.auth_key).query(query).send().await;
        read_json(accepted(sent, name.into()).await?).await
    }

    /// POST `body` to `path`: srv's answer, as JSON.
    pub(super) async fn post_json<'n>(&self, path: &str, body: &Value, name: impl Into<Named<'n>>) -> Result<Value> {
        self.post_as(path, body, name).await
    }

    /// POST `body` to `path`: srv's answer, read as `T`.
    pub(super) async fn post_as<'n, T: DeserializeOwned>(&self, path: &str, body: &(impl Serialize + ?Sized), name: impl Into<Named<'n>>) -> Result<T> {
        let sent = self.client.post(self.srv_url(path)).header(AUTH_KEY_HEADER, self.auth_key).json(body).send().await;
        read_json(accepted(sent, name.into()).await?).await
    }

    /// [`Self::post_as`] for a call srv may hold while it asks the person: `limit` is how long this
    /// request waits, in place of the client's own limit.
    pub(super) async fn post_as_within<'n, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &(impl Serialize + ?Sized),
        name: impl Into<Named<'n>>,
        limit: std::time::Duration,
    ) -> Result<T> {
        let sent = self.client.post(self.srv_url(path)).header(AUTH_KEY_HEADER, self.auth_key).timeout(limit).json(body).send().await;
        read_json(accepted(sent, name.into()).await?).await
    }

    /// POST `body` to `path` where only srv's yes matters: the answer is not read.
    pub(super) async fn post<'n>(&self, path: &str, body: &(impl Serialize + ?Sized), name: impl Into<Named<'n>>) -> Result<()> {
        let sent = self.client.post(self.srv_url(path)).header(AUTH_KEY_HEADER, self.auth_key).json(body).send().await;
        accepted(sent, name.into()).await.map(|_| ())
    }

    /// Appends the deferred-shared-folder line to a successful Presence/Identity answer, when this srv started without
    /// the shared folder. A read that fails (an older srv without the field, or no srv) leaves the answer as it was.
    pub(super) async fn append_shared_folder_warning(&self, result: String) -> String {
        if self.local_url.trim().is_empty() || self.auth_key.is_empty() {
            return result;
        }
        let Ok(body) = self.get_json("/api/v1/work-facts", &[], "shared folder").await else { return result };
        match body
            .get("shared_folder_warning")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|w| !w.is_empty())
        {
            Some(warning) => format!("{result}\n\nWarning: {warning}"),
            None => result,
        }
    }
}

/// The response when srv was reached and said yes; otherwise the failure in the call's words.
async fn accepted(sent: reqwest::Result<reqwest::Response>, name: Named<'_>) -> Result<reqwest::Response> {
    let resp = sent.map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("{} failed: HTTP {status} {} {text}", name.label, name.mark);
    }
    Ok(resp)
}

async fn read_json<T: DeserializeOwned>(resp: reqwest::Response) -> Result<T> {
    resp.json().await.map_err(|e| anyhow::anyhow!("response parse failed: {e}"))
}
