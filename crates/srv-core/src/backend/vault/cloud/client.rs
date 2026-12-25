// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The desktop's calls to the cloud Vault service. This build reaches AgentMux Cloud staging only, with the developer
//! switch on, in an install whose gateway is staging. The address is compiled in: no setting, variable or document
//! names it, an answer that redirects elsewhere is not followed, and only a sign-in token that staging issued is sent.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use reqwest::Method;
use ring::rand::{SecureRandom, SystemRandom};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::push::Push;
use super::read::Row;
use super::wire::{Head, MemberList};
use super::{canon, request, wire};
use crate::backend::storage::store::Store;
use crate::muxbus::discovery::{self, CognitoSettings};
use crate::muxbus::gateway::{self, Gateway};

/// The developer switch in `settings.json`. Only the person changes it.
pub const SETTING_KEY: &str = "vault:cloud_staging";

/// The one address this build has for the service.
pub const STAGING_BASE: &str = "https://cloud.staging.agentmux.ai/vault-sync";

const TIMEOUT: Duration = Duration::from_secs(20);

/// The most of an answer that is read. The longest one is the record rows: the service keeps at most two a record, its
/// latest and the one before, which for a full Vault is under half of this.
const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;

/// The sign-in a call is made with.
pub struct SignIn {
    pub access_token: Zeroizing<String>,
    /// The account the token names.
    pub sub: String,
}

/// Why a call brought nothing back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// No answer that can be used, or one that says to wait: nothing changes here, and it is asked again later.
    Away,
    /// The answer is longer than is read. Asking again brings the same one.
    TooLong,
    /// The sign-in is not one staging issued: nothing was sent.
    OtherSignIn,
    /// The service said no, with its status and its short code.
    Refused { status: u16, code: String },
}

/// A Vault the account has in AgentMux Cloud, as the service lists it. Nothing here is signed: it is what to look at,
/// not what to believe.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Collection {
    pub id: String,
    pub state: String,
    pub generation: u64,
    /// Whether this machine is one of its members.
    pub admitted: bool,
}

pub struct Client {
    http: reqwest::Client,
    base: String,
    seed: Zeroizing<[u8; 32]>,
    /// Who must have issued a token for it to be sent.
    issuer: String,
}

/// The HTTP client for the service: no redirect is followed, and `https_only` holds it to HTTPS.
fn http_client(https_only: bool) -> Option<reqwest::Client> {
    let builder = crate::http_client::builder().https_only(https_only).redirect(reqwest::redirect::Policy::none());
    builder.timeout(TIMEOUT).build().ok()
}

/// The issuer of the sign-ins of a published pool; nothing when the pool is not published.
fn issuer_of(pool: &CognitoSettings) -> Option<String> {
    let published = !pool.region.is_empty() && !pool.user_pool_id.is_empty();
    published.then(|| format!("https://cognito-idp.{}.amazonaws.com/{}", pool.region, pool.user_pool_id))
}

/// The issuer a token names in its claims.
fn issuer_in(token: &str) -> Option<String> {
    let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?;
    serde_json::from_slice::<Value>(&claims).ok()?.get("iss")?.as_str().map(str::to_string)
}

/// Whether this install may reach the service. With the gateway set by the environment variable the stored sign-in is
/// the install's ordinary one, which is not staging's, so it is not sent.
fn allowed(switch: Option<&Value>, gateway: &Gateway, env_override: bool) -> bool {
    switch == Some(&Value::Bool(true)) && *gateway == Gateway::Staging && !env_override
}

/// Whether `id` can be a collection's: 32 lower-case hex digits, so it is one segment of a route and nothing more.
fn is_collection_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `id` can be a part version's name: it goes into a query as it is.
fn is_version_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'))
}

/// The short code of a refusal, kept to what a code is made of.
fn code_of(body: &[u8]) -> String {
    let code = serde_json::from_slice::<Value>(body).ok().and_then(|v| v.get("error")?.as_str().map(str::to_string));
    code.unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(40).collect()
}

async fn read_capped(mut answer: reqwest::Response) -> Result<Vec<u8>, Failed> {
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await.map_err(|_| Failed::Away)? {
        if body.len() + chunk.len() > MAX_ANSWER_BYTES {
            return Err(Failed::TooLong);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

impl Client {
    /// The client of this install, signing as the machine `seed` is the key of. `switch` is the value of
    /// [`SETTING_KEY`]. `None` unless that switch is on, the gateway is staging and staging publishes its sign-in pool.
    pub async fn staging(switch: Option<&Value>, seed: &[u8; 32]) -> Option<Client> {
        if !allowed(switch, &gateway::active(), gateway::has_env_override()) {
            return None;
        }
        let http = http_client(true)?;
        let issuer = issuer_of(&discovery::cloud_settings(&http).await?.cognito)?;
        Some(Client { http, base: STAGING_BASE.to_string(), seed: Zeroizing::new(*seed), issuer })
    }

    /// The sign-in to call with, refreshed when it is due. `None` when this install is signed out. Read it just before a
    /// call: the gateway is fixed while AgentMux runs, and each call checks who issued the token all the same.
    pub async fn sign_in(&self, store: &Arc<Store>) -> Option<SignIn> {
        let scheduler = crate::broker::get_global()?;
        crate::muxbus::cloud_subscriber::load_valid_token(store, &scheduler).await?;
        let store = store.clone();
        let creds = tokio::task::spawn_blocking(move || store.muxbus_load()).await.ok()?.ok()??;
        let sub = crate::muxbus::pkce::token_sub(&creds.access_token);
        (creds.is_valid() && !sub.is_empty()).then(|| SignIn { access_token: Zeroizing::new(creds.access_token), sub })
    }

    /// Tells the service this machine's key. Safe to repeat.
    pub async fn register(&self, sign_in: &SignIn) -> Result<(), Failed> {
        let body = json!({ "public_key": canon::b64u(&canon::public_of(&self.seed)), "kind": "desktop" });
        self.call(sign_in, Method::POST, "/machines", body.to_string().into_bytes()).await.map(|_| ())
    }

    /// The account's Vaults.
    pub async fn collections(&self, sign_in: &SignIn) -> Result<Vec<Collection>, Failed> {
        #[derive(Deserialize)]
        struct Answer {
            collections: Vec<Collection>,
        }
        let body = self.call(sign_in, Method::GET, "/collections", Vec::new()).await?;
        serde_json::from_slice::<Answer>(&body).map(|a| a.collections).map_err(|_| Failed::Away)
    }

    /// The current head of the collection `collection`. Like everything read here it is only what the service says:
    /// [`super::read`] checks it.
    pub async fn head(&self, sign_in: &SignIn, collection: &str) -> Result<Head, Failed> {
        #[derive(Deserialize)]
        struct Answer {
            head: Head,
        }
        self.get::<Answer>(sign_in, collection, "head").await.map(|a| a.head)
    }

    /// The heads after generation `since`, oldest first, and whether there are more.
    pub async fn heads_since(&self, sign_in: &SignIn, collection: &str, since: u64) -> Result<(Vec<Head>, bool), Failed> {
        #[derive(Deserialize)]
        struct Answer {
            heads: Vec<Head>,
            more: bool,
        }
        self.get::<Answer>(sign_in, collection, &format!("headlog?since={since}")).await.map(|a| (a.heads, a.more))
    }

    /// The member lists after the one numbered `since`, oldest first; the service gives a page of them at a time.
    pub async fn member_lists_since(&self, sign_in: &SignIn, collection: &str, since: u64) -> Result<Vec<MemberList>, Failed> {
        #[derive(Deserialize)]
        struct Answer {
            members: Vec<MemberList>,
        }
        self.get::<Answer>(sign_in, collection, &format!("members?since={since}")).await.map(|a| a.members)
    }

    /// Every record header row the service holds for the collection.
    pub async fn records(&self, sign_in: &SignIn, collection: &str) -> Result<Vec<Row>, Failed> {
        #[derive(Deserialize)]
        struct Answer {
            records: Vec<Row>,
        }
        self.get::<Answer>(sign_in, collection, "records?since_gen=0").await.map(|a| a.records)
    }

    /// The sealed bytes of part `n` under the name `version_id`.
    pub async fn part(&self, sign_in: &SignIn, collection: &str, n: u32, version_id: &str) -> Result<Vec<u8>, Failed> {
        #[derive(Deserialize)]
        struct Answer {
            data: String,
        }
        if !is_version_id(version_id) {
            return Err(Failed::Away);
        }
        let answer = self.get::<Answer>(sign_in, collection, &format!("parts/{n}?v={version_id}")).await?;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(answer.data).map_err(|_| Failed::Away)
    }

    /// The machine key the calls are signed with, for [`super::read`] to open this machine's sealed copy with.
    pub(super) fn seed(&self) -> &[u8; 32] {
        &self.seed
    }

    /// One signed read of `what` in the collection `collection`.
    async fn get<T: DeserializeOwned>(&self, sign_in: &SignIn, collection: &str, what: &str) -> Result<T, Failed> {
        if !is_collection_id(collection) {
            return Err(Failed::Away);
        }
        let body = self.call(sign_in, Method::GET, &format!("/c/{collection}/{what}"), Vec::new()).await?;
        serde_json::from_slice(&body).map_err(|_| Failed::Away)
    }

    /// A client for a stand-in of the service, which speaks plain HTTP.
    #[cfg(test)]
    pub(super) fn stand_in(base: &str, seed: &[u8; 32], issuer: &str) -> Client {
        Client { http: http_client(false).expect("a client"), base: base.to_string(), seed: Zeroizing::new(*seed), issuer: issuer.to_string() }
    }

    /// Sends a push of the collection `collection`: its parts, each on its own, and then the push that names them. The
    /// service takes it only if the head it starts from is still the current one. When it says a named part is not
    /// there, the parts and the push are sent once more.
    pub async fn push(&self, sign_in: &SignIn, collection: &str, push: &Push) -> Result<(), Failed> {
        if !is_collection_id(collection) {
            return Err(Failed::Away);
        }
        let body = serde_json::to_vec(&push.posted()).map_err(|_| Failed::Away)?;
        let route = format!("/c/{collection}/push");
        self.upload(sign_in, collection, push).await?;
        match self.call(sign_in, Method::POST, &route, body.clone()).await {
            Err(Failed::Refused { status: 409, code }) if code == "part-missing" => {
                self.upload(sign_in, collection, push).await?;
                self.call(sign_in, Method::POST, &route, body).await.map(|_| ())
            }
            answer => answer.map(|_| ()),
        }
    }

    /// Sends the parts of `push`, each under the name its bytes give it.
    async fn upload(&self, sign_in: &SignIn, collection: &str, push: &Push) -> Result<(), Failed> {
        let base = push.base_generation;
        for part in &push.parts {
            let version_id = wire::part_version_id(collection, base, part.n, &part.sha256);
            let route = format!("/c/{collection}/parts/{}?v={version_id}&base={base}", part.n);
            let body = json!({ "data": part.data, "sha256": part.sha256 });
            self.call(sign_in, Method::PUT, &route, body.to_string().into_bytes()).await?;
        }
        Ok(())
    }

    /// One signed request. `route` is what follows the base, with its query if it has one; what is signed is the path,
    /// the query and the body as they are sent.
    async fn call(&self, sign_in: &SignIn, method: Method, route: &str, body: Vec<u8>) -> Result<Vec<u8>, Failed> {
        if issuer_in(&sign_in.access_token).as_deref() != Some(self.issuer.as_str()) {
            return Err(Failed::OtherSignIn);
        }
        let url = url::Url::parse(&format!("{}{route}", self.base)).map_err(|_| Failed::Away)?;
        let ask = request::Ask {
            sub: &sign_in.sub,
            method: method.as_str(),
            path: url.path(),
            query: url.query().unwrap_or(""),
            body: &body,
        };
        let mut nonce = [0u8; 16];
        SystemRandom::new().fill(&mut nonce).map_err(|_| Failed::Away)?;
        let signed = request::headers(&self.seed, &ask, agentmux_common::time::now_secs_u64(), &nonce).ok_or(Failed::Away)?;
        let mut send = self.http.request(method, url.clone()).bearer_auth(sign_in.access_token.as_str());
        for (name, value) in signed {
            send = send.header(name, value);
        }
        if !body.is_empty() {
            send = send.header(reqwest::header::CONTENT_TYPE, "application/json").body(body);
        }
        let answer = send.send().await.map_err(|_| Failed::Away)?;
        let status = answer.status();
        let body = read_capped(answer).await?;
        if status.is_success() {
            Ok(body)
        } else if status.is_client_error() && status != reqwest::StatusCode::TOO_MANY_REQUESTS {
            Err(Failed::Refused { status: status.as_u16(), code: code_of(&body) })
        } else {
            Err(Failed::Away)
        }
    }
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
