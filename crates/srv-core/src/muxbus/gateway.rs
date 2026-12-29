// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which AgentMux Cloud gateway this install talks to: the `cloud:gateway` setting.
//!
//! - **`production`** (the default, and what a missing or empty value means): the relay AgentMux runs.
//! - **`staging`**: AgentMux's own staging relay.
//! - **an `https` address**: a gateway someone else runs (a bare host name: no port, path, user name or password). It has to
//!   serve the discovery document (`discovery::DISCOVERY_PATH`), which is where its sign-in and its WebSocket come from.
//!
//! The environment variable `AGENTMUX_MUXBUS_REST_URL` (tests, a local relay) wins over the setting and changes nothing else:
//! with it set, sign-in storage and the compiled defaults behave as they always did.
//!
//! The gateway is read once, when srv starts. A change in the settings file is noted ([`settings_changed`]) and applies the next
//! time srv starts: every part of an install that talks to the cloud (the relay base, the sign-in, the leases) then agrees
//! on one gateway for the whole run, and nothing signed in to one gateway is ever offered to another.
//!
//! A sign-in belongs to one gateway. For anything but production, [`sign_in_scope`] is the part the sign-in's storage names
//! (the keychain entry, the database row, the agents' credential rows) add, so switching to another gateway finds that
//! gateway's own sign-in (none, the first time), and switching back finds the old one. The compiled sign-in and WebSocket
//! addresses are production's: they are used only while production, or the environment variable, is the gateway
//! ([`compiled_defaults_apply`]).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::RwLock;

use super::discovery::{PRODUCTION_HOSTS, STAGING_HOSTS};

/// The setting's key in `settings.json`.
pub const SETTING_KEY: &str = "cloud:gateway";
/// The environment override (tests, a local relay): it wins over the setting.
pub const ENV_VAR: &str = "AGENTMUX_MUXBUS_REST_URL";
/// AgentMux's staging relay: the REST base `staging` stands for.
pub const STAGING_BASE: &str = "https://muxbus.staging.agentmux.ai";

/// A gateway the setting can name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gateway {
    Production,
    Staging,
    /// Someone's own: the lower-case host name of its `https` address.
    Custom(String),
}

impl Gateway {
    /// The setting's text as a gateway: `production`, `staging` or a bare `https` host. Empty means production. The
    /// error says what is wrong with the text, never anything else.
    pub fn parse(text: &str) -> Result<Gateway, String> {
        let text = text.trim();
        match text.to_ascii_lowercase().as_str() {
            "" | "production" => return Ok(Gateway::Production),
            "staging" => return Ok(Gateway::Staging),
            _ => {}
        }
        // The reason never repeats the text: it may hold a password someone pasted.
        let url = url::Url::parse(text).map_err(|_| "a gateway is production or an https address".to_string())?;
        if url.scheme() != "https" {
            return Err("a gateway of your own must be an https address".to_string());
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err("a gateway's address has no user name or password in it".to_string());
        }
        if url.port().is_some() {
            return Err("a gateway's address is a host name without a port".to_string());
        }
        if url.query().is_some() || url.fragment().is_some() || !matches!(url.path(), "" | "/") {
            return Err("a gateway's address is only its host: no path, query or fragment".to_string());
        }
        let Some(url::Host::Domain(host)) = url.host() else {
            return Err("a gateway's address names a host, not an IP address".to_string());
        };
        let host = host.to_ascii_lowercase();
        // AgentMux's own hosts are the two gateways above, however they are written.
        Ok(if PRODUCTION_HOSTS.contains(&host.as_str()) {
            Gateway::Production
        } else if STAGING_HOSTS.contains(&host.as_str()) {
            Gateway::Staging
        } else {
            Gateway::Custom(host)
        })
    }

    /// The relay REST base this gateway is.
    pub fn base(&self) -> String {
        match self {
            Gateway::Production => super::cloud_subscriber::MUXBUS_REST_URL.to_string(),
            Gateway::Staging => STAGING_BASE.to_string(),
            Gateway::Custom(host) => format!("https://{host}"),
        }
    }

    /// What the person is told: `production`, `staging` or the host.
    pub fn label(&self) -> String {
        match self {
            Gateway::Production => "production".to_string(),
            Gateway::Staging => "staging".to_string(),
            Gateway::Custom(host) => host.clone(),
        }
    }

    pub fn is_production(&self) -> bool {
        *self == Gateway::Production
    }

    /// The part of a sign-in's storage names that belongs to this gateway; none for production, whose names are the ones
    /// every install has always had. Letters, digits, `.` and `-` only.
    pub fn scope(&self) -> Option<String> {
        match self {
            Gateway::Production => None,
            Gateway::Staging => Some("staging".to_string()),
            Gateway::Custom(host) => Some(host.clone()),
        }
    }
}

/// Where the gateway in use came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `AGENTMUX_MUXBUS_REST_URL`.
    Environment,
    /// `cloud:gateway`.
    Setting,
    /// Nothing named one: production.
    Default,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Environment => "environment variable",
            Source::Setting => "setting",
            Source::Default => "default",
        }
    }
}

#[derive(Debug, Clone)]
struct State {
    /// The gateway srv started with.
    active: Gateway,
    /// Whether `active` came from the setting (rather than being the default).
    from_setting: bool,
    /// The setting's text as it is now in the file.
    wanted: Option<String>,
    /// Why the setting's text is not a gateway.
    refused: Option<String>,
}

/// Set once the channel is known to carry its gateway record, so later sign-in reads skip the file.
static BOUND: AtomicBool = AtomicBool::new(false);
/// Set at start when the channel's recorded gateway differs from the one in use ([`super::gateway_binding`]).
static MISMATCH: RwLock<Option<super::gateway_binding::Mismatch>> = RwLock::new(None);
/// Bumped when the binding is cleared, so a mismatch recomputed from the record that clear just removed is
/// discarded instead of stored again.
static MISMATCH_GEN: AtomicU64 = AtomicU64::new(0);

static STATE: RwLock<State> = RwLock::new(State { active: Gateway::Production, from_setting: false, wanted: None, refused: None });

fn state() -> State {
    STATE.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn text_of(setting: Option<&str>) -> Option<String> {
    setting.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string)
}

/// Read the setting when srv starts: the gateway for this run. A text that is not a gateway is refused (production is
/// used and the reason is kept, [`Status::refused`]); the file is not changed.
pub fn init(setting: Option<&str>) {
    let wanted = text_of(setting);
    let parsed = Gateway::parse(wanted.as_deref().unwrap_or(""));
    let mut s = STATE.write().unwrap_or_else(|e| e.into_inner());
    match parsed {
        Ok(gateway) => {
            s.active = gateway;
            s.from_setting = wanted.is_some();
            s.refused = None;
        }
        Err(why) => {
            tracing::warn!(reason = %why, "cloud:gateway is not a gateway; using production");
            s.active = Gateway::Production;
            s.from_setting = false;
            s.refused = Some(why);
        }
    }
    s.wanted = wanted;
    drop(s);
    let mismatch = compute_mismatch();
    if let Some(m) = &mismatch {
        tracing::warn!(bound = %m.bound, active = %m.active, "this channel's cloud state belongs to another gateway; it starts signed out of the cloud");
    }
    *MISMATCH.write().unwrap_or_else(|e| e.into_inner()) = mismatch;
}

/// The recorded-gateway mismatch against the gateway in use, read from the state root now.
fn compute_mismatch() -> Option<super::gateway_binding::Mismatch> {
    let active = active().label();
    crate::registry::resolve_state_root().and_then(|dir| super::gateway_binding::check_in(&dir, &active, env_override().is_some()))
}

/// The mismatch [`init`] found, recomputed on demand while none is stored and the channel's record is not yet known
/// ([`BOUND`]): `init` runs once, so a state root that resolves after it, or a record written after it, would otherwise
/// leave the channel answering as signed in to another gateway's for the whole run.
fn mismatch() -> Option<super::gateway_binding::Mismatch> {
    {
        let found = MISMATCH.read().unwrap_or_else(|e| e.into_inner()).clone();
        if found.is_some() || BOUND.load(Ordering::Relaxed) {
            return found;
        }
    }
    let gen = MISMATCH_GEN.load(Ordering::Relaxed);
    let Some(m) = compute_mismatch() else { return None };
    let mut stored = MISMATCH.write().unwrap_or_else(|e| e.into_inner());
    if stored.is_none() && MISMATCH_GEN.load(Ordering::Relaxed) == gen {
        tracing::warn!(bound = %m.bound, active = %m.active, "this channel's cloud state belongs to another gateway; it starts signed out of the cloud");
        *stored = Some(m);
    }
    stored.clone()
}

/// Why this channel is signed out of the cloud because `cloud:gateway` names another gateway than the one its cloud state
/// belongs to, or `None` when it is not.
pub fn signed_out_reason() -> Option<String> {
    mismatch().map(|m| m.message())
}

/// Whether the channel starts signed out of the cloud for that reason: its stored sign-in is not read and none is begun.
pub fn signed_out_by_binding() -> bool {
    mismatch().is_some()
}

/// The gateway recorded in `cloud-gateway.json` when it differs from the gateway in use, as its label and the storage
/// scope its sign-in lives under (`None` scope = production's ordinary names). A sign-out here must clear that
/// gateway's sign-in as well as the gateway in use: clearing only the latter leaves the recorded gateway's sign-in
/// to reconnect when the channel next starts on it.
pub fn bound_mismatch() -> Option<(String, Option<String>)> {
    let m = mismatch()?;
    let scope = scope_of_label(&m.bound)?;
    Some((m.bound, scope))
}

/// A recorded label's storage scope: production has none, every other label is its own scope. A label that parses
/// neither way (a hand-edited record) has no scope to clear under: `None` here, so the bound clear is skipped
/// rather than falling through to production's names.
fn scope_of_label(label: &str) -> Option<Option<String>> {
    match Gateway::parse(label) {
        Ok(g) => Some(g.scope()),
        Err(_) => Gateway::parse(&format!("https://{label}")).ok().map(|g| g.scope()),
    }
}

/// Record the gateway in use as this channel's, when it has none yet (a sign-in was just read or made). Best effort: a channel
/// that cannot write its folder is simply not bound.
pub fn bind_if_unbound() {
    if env_override().is_some() || BOUND.load(Ordering::Relaxed) {
        return;
    }
    let Some(dir) = crate::registry::resolve_state_root() else { return };
    if super::gateway_binding::read_in(&dir).is_none() {
        if let Err(e) = super::gateway_binding::write_in(&dir, &active().label()) {
            tracing::warn!(error = %e, "could not record which gateway this channel's cloud state belongs to");
            return;
        }
    }
    BOUND.store(true, Ordering::Relaxed);
}

/// Forget the recorded gateway, when the person signs out here: the next sign-in binds to the gateway then in use.
pub fn clear_binding() {
    MISMATCH_GEN.fetch_add(1, Ordering::Relaxed);
    BOUND.store(false, Ordering::Relaxed);
    if let Some(dir) = crate::registry::resolve_state_root() {
        super::gateway_binding::clear_in(&dir);
    }
    *MISMATCH.write().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The setting changed in the file: noted for the status; the gateway in use does not change until srv starts again.
pub fn settings_changed(setting: Option<&str>) {
    let wanted = text_of(setting);
    let refused = Gateway::parse(wanted.as_deref().unwrap_or("")).err();
    let mut s = STATE.write().unwrap_or_else(|e| e.into_inner());
    if s.wanted != wanted {
        tracing::info!(setting = ?wanted, active = %s.active.label(), "cloud:gateway changed; it applies when AgentMux starts again");
    }
    s.wanted = wanted;
    s.refused = refused;
}

/// Whether the gateway this run will use is production, read from the environment and `settings.json` before srv's
/// settings are loaded (the work store is chosen first). The environment override counts as a gateway of its own; a
/// setting that is not a gateway reads as production, as [`init`] treats it. Read once per run, like the gateway itself:
/// a change in the file applies when srv starts again, so the work store and its media folder never disagree.
pub fn configured_is_production() -> bool {
    #[cfg(not(test))]
    {
        static AT_START: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *AT_START.get_or_init(read_configured_is_production)
    }
    #[cfg(test)]
    read_configured_is_production()
}

fn read_configured_is_production() -> bool {
    if env_override().is_some() {
        return false;
    }
    let dir = crate::backend::config_watcher_fs::resolve_settings_dir();
    let read = crate::backend::wconfig::read_settings_file(&dir.join(crate::backend::wconfig::SETTINGS_FILE));
    let text = read.settings.extra.get(SETTING_KEY).and_then(serde_json::Value::as_str);
    Gateway::parse(text.unwrap_or("")).map(|g| g.is_production()).unwrap_or(true)
}

/// The environment override, when one is set.
fn env_override() -> Option<String> {
    std::env::var(ENV_VAR).ok().filter(|v| !v.is_empty())
}

/// Whether the environment override is set (a cloud of the developer's own).
pub fn has_env_override() -> bool {
    env_override().is_some()
}

/// The gateway srv is using, not counting the environment override.
pub fn active() -> Gateway {
    state().active
}

/// The relay REST base: the environment override, else the gateway in use.
pub fn rest_base_url() -> String {
    env_override().unwrap_or_else(|| active().base())
}

/// The gateway's part of the sign-in's storage names ([`Gateway::scope`]); none with the environment override, which has
/// always used the install's ordinary names.
pub fn sign_in_scope() -> Option<String> {
    if env_override().is_some() {
        return None;
    }
    active().scope()
}

/// `name` (a keychain namespace or a database row id of the MuxBus sign-in) for the gateway in use: unchanged for production,
/// and for the environment override, so those names are the ones every install has always had.
pub fn scoped(name: String) -> String {
    scoped_in(name, sign_in_scope().as_deref())
}

/// [`scoped`] for the prefix of the agents' credential rows (which ends in `/` when it is not empty).
pub fn scoped_prefix(prefix: String) -> String {
    scoped_prefix_in(prefix, sign_in_scope().as_deref())
}

pub(crate) fn scoped_in(name: String, scope: Option<&str>) -> String {
    match scope {
        Some(gateway) => format!("{name}@gateway:{gateway}"),
        None => name,
    }
}

pub(crate) fn scoped_prefix_in(prefix: String, scope: Option<&str>) -> String {
    match scope {
        Some(gateway) => format!("{prefix}gateway:{gateway}/"),
        None => prefix,
    }
}

/// Whether the addresses compiled into this build (production's sign-in and WebSocket) are the ones to use when the cloud
/// publishes no settings: yes for production and for the environment override (tests, a local relay), no for any other
/// gateway, whose sign-in must come from its own document and never from production's.
pub fn compiled_defaults_apply() -> bool {
    defaults_apply(&active(), env_override().is_some())
}

fn defaults_apply(active: &Gateway, env_override: bool) -> bool {
    env_override || active.is_production()
}

/// What Settings and the status bar say about the gateway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// `production`, `staging` or the host: the gateway in use (the override's host when it is set).
    pub label: String,
    /// The relay REST base in use.
    pub base: String,
    pub source: Source,
    /// The setting names another gateway than the one in use: it applies when srv starts again.
    pub pending_restart: bool,
    /// Why the setting's text is not a gateway.
    pub refused: Option<String>,
}

fn status_of(s: &State, env: Option<String>) -> Status {
    if let Some(base) = env {
        let label = base.trim_end_matches('/').split("://").last().unwrap_or("").to_string();
        return Status { label, base, source: Source::Environment, pending_restart: false, refused: s.refused.clone() };
    }
    let pending = match Gateway::parse(s.wanted.as_deref().unwrap_or("")) {
        Ok(wanted) => wanted != s.active,
        Err(_) => false,
    };
    Status {
        label: s.active.label(),
        base: s.active.base(),
        source: if s.from_setting { Source::Setting } else { Source::Default },
        pending_restart: pending,
        refused: s.refused.clone(),
    }
}

/// The gateway in use and what is pending.
pub fn status() -> Status {
    status_of(&state(), env_override())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom(host: &str) -> Gateway {
        Gateway::Custom(host.to_string())
    }

    #[test]
    fn the_setting_is_production_staging_or_a_bare_https_host() {
        for text in ["", "  ", "production", "Production", " PRODUCTION "] {
            assert_eq!(Gateway::parse(text), Ok(Gateway::Production), "{text:?}");
        }
        assert_eq!(Gateway::parse("staging"), Ok(Gateway::Staging));
        assert_eq!(Gateway::parse("https://gateway.example.org"), Ok(custom("gateway.example.org")));
        assert_eq!(Gateway::parse("https://Gateway.Example.org/"), Ok(custom("gateway.example.org")), "case and a closing slash do not matter");
        // AgentMux's own hosts are its own gateways, however they are written.
        assert_eq!(Gateway::parse("https://cloud.agentmux.ai"), Ok(Gateway::Production));
        assert_eq!(Gateway::parse("https://muxbus.agentmux.ai"), Ok(Gateway::Production));
        assert_eq!(Gateway::parse("https://muxbus.staging.agentmux.ai"), Ok(Gateway::Staging));
    }

    #[test]
    fn a_gateway_of_your_own_is_refused_unless_it_is_https_and_only_a_host() {
        for text in [
            "http://gateway.example.org",
            "ftp://gateway.example.org",
            "gateway.example.org",
            "https://gateway.example.org:8443",
            "https://user:pw@gateway.example.org",
            "https://user@gateway.example.org",
            "https://gateway.example.org/path",
            "https://gateway.example.org/?a=1",
            "https://gateway.example.org/#x",
            "https://203.0.113.5",
            "https://[::1]",
            "somewhere else",
        ] {
            assert!(Gateway::parse(text).is_err(), "{text:?} must be refused");
        }
        // The reason never repeats a user name or password the text held.
        let why = Gateway::parse("https://user:hunter2@gateway.example.org").unwrap_err();
        assert!(!why.contains("hunter2"), "{why}");
    }

    #[test]
    fn a_gateway_has_its_own_base_label_and_sign_in_scope_and_production_has_no_scope() {
        assert_eq!(Gateway::Production.scope(), None);
        assert_eq!(Gateway::Production.base(), "https://muxbus.agentmux.ai");
        assert_eq!(Gateway::Staging.base(), STAGING_BASE);
        assert_eq!(Gateway::Staging.scope().as_deref(), Some("staging"));
        let own = custom("gateway.example.org");
        assert_eq!((own.base().as_str(), own.label().as_str()), ("https://gateway.example.org", "gateway.example.org"));
        assert_eq!(own.scope().as_deref(), Some("gateway.example.org"));
        // Two gateways never share a scope.
        assert_ne!(Gateway::Staging.scope(), own.scope());
        assert_ne!(own.scope(), custom("other.example.org").scope());
        assert!(own.scope().unwrap().chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'));
    }

    fn state_with(active: Gateway, from_setting: bool, wanted: Option<&str>) -> State {
        State { active, from_setting, wanted: wanted.map(str::to_string), refused: wanted.and_then(|w| Gateway::parse(w).err()) }
    }

    #[test]
    fn the_environment_override_wins_over_the_setting_and_the_status_says_so() {
        let s = state_with(custom("gateway.example.org"), true, Some("https://gateway.example.org"));
        let with_env = status_of(&s, Some("http://127.0.0.1:3100".to_string()));
        assert_eq!((with_env.source, with_env.base.as_str(), with_env.pending_restart), (Source::Environment, "http://127.0.0.1:3100", false));
        assert_eq!(with_env.label, "127.0.0.1:3100");
        let without = status_of(&s, None);
        assert_eq!((without.source, without.base.as_str()), (Source::Setting, "https://gateway.example.org"));
    }

    #[test]
    fn a_changed_setting_is_pending_until_srv_starts_again_and_a_refused_one_is_never_pending() {
        // Started on production; the file now says staging.
        let pending = status_of(&state_with(Gateway::Production, false, Some("staging")), None);
        assert_eq!((pending.label.as_str(), pending.source, pending.pending_restart), ("production", Source::Default, true));
        // Started on staging; the file still says staging.
        let same = status_of(&state_with(Gateway::Staging, true, Some("staging")), None);
        assert_eq!((same.source, same.pending_restart), (Source::Setting, false));
        // Started on staging; the file was emptied: production is pending.
        assert!(status_of(&state_with(Gateway::Staging, true, None), None).pending_restart);
        // A text that is not a gateway: nothing is pending, and the reason is shown.
        let refused = status_of(&state_with(Gateway::Production, false, Some("http://nope.example.org")), None);
        assert!(!refused.pending_restart && refused.refused.is_some(), "{refused:?}");
    }

    #[test]
    fn a_sign_in_belongs_to_one_gateway_in_every_name_it_is_stored_under() {
        // Production keeps the names every install has always had.
        assert_eq!(scoped_in("muxbus:global".to_string(), None), "muxbus:global");
        assert_eq!(scoped_in("global".to_string(), None), "global");
        assert_eq!(scoped_prefix_in(String::new(), None), "");
        // Another gateway has its own keychain entry, its own row and its own agents' credential rows.
        let names = |scope: &str| {
            (scoped_in("muxbus:global".to_string(), Some(scope)), scoped_in("global".to_string(), Some(scope)), scoped_prefix_in(String::new(), Some(scope)))
        };
        let (staging, own) = (names("staging"), names("gateway.example.org"));
        assert_eq!(staging.0, "muxbus:global@gateway:staging");
        assert_eq!(own.1, "global@gateway:gateway.example.org");
        assert_eq!(own.2, "gateway:gateway.example.org/");
        // They differ from each other and from production's, so one gateway never reads or is offered another's sign-in.
        assert!(staging.0 != own.0 && staging.1 != own.1 && staging.2 != own.2);
        assert!(own.0 != "muxbus:global" && own.1 != "global" && !own.2.is_empty());
        // A channel's own sign-in is scoped the same way and stays apart from the stable one's.
        assert_eq!(scoped_in("muxbus:channel:local-main-x".to_string(), Some("staging")), "muxbus:channel:local-main-x@gateway:staging");
        assert_eq!(scoped_prefix_in("local-main-x/".to_string(), Some("staging")), "local-main-x/gateway:staging/");
    }

    #[test]
    fn nothing_but_production_uses_the_compiled_addresses() {
        assert!(defaults_apply(&Gateway::Production, false));
        assert!(defaults_apply(&custom("gateway.example.org"), true), "the override keeps the old behaviour");
        assert!(!defaults_apply(&Gateway::Staging, false));
        assert!(!defaults_apply(&custom("gateway.example.org"), false));
    }

    #[test]
    fn a_record_written_after_init_is_found_when_the_status_is_asked() {
        if crate::test_support::ran_in_own_process() {
            return;
        }
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let saved: Vec<(&str, Option<std::ffi::OsString>)> = ["AGENTMUX_STATE_DIR", "AGENTMUX_HOME_OVERRIDE", "AGENTMUX_SHARED_DIR", ENV_VAR]
            .iter()
            .map(|k| (*k, std::env::var_os(k)))
            .collect();
        std::env::set_var("AGENTMUX_STATE_DIR", dir.path());
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
        std::env::remove_var("AGENTMUX_SHARED_DIR");
        std::env::remove_var(ENV_VAR);
        BOUND.store(false, Ordering::Relaxed);

        init(Some("staging"));
        assert!(!signed_out_by_binding(), "nothing is recorded yet");

        // The record arrives after init: a fresh home's setup finishes, or the file is written by hand.
        super::super::gateway_binding::write_in(dir.path(), "production").unwrap();
        assert!(signed_out_by_binding(), "the next ask recomputes the mismatch init found none of");
        let reason = signed_out_reason().unwrap();
        assert!(reason.contains("production") && reason.contains("staging"), "{reason}");

        for (key, value) in saved {
            match value {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        *STATE.write().unwrap_or_else(|e| e.into_inner()) = State { active: Gateway::Production, from_setting: false, wanted: None, refused: None };
        *MISMATCH.write().unwrap_or_else(|e| e.into_inner()) = None;
        BOUND.store(false, Ordering::Relaxed);
    }

    #[test]
    fn the_bound_mismatch_names_the_recorded_gateways_scope_and_skips_an_unparsable_record() {
        if crate::test_support::ran_in_own_process() {
            return;
        }
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let set_bound = |bound: &str| {
            *MISMATCH.write().unwrap_or_else(|e| e.into_inner()) = Some(super::super::gateway_binding::Mismatch { bound: bound.to_string(), active: "staging".to_string() });
        };
        set_bound("gateway.example.org");
        assert_eq!(bound_mismatch(), Some(("gateway.example.org".to_string(), Some("gateway.example.org".to_string()))));
        set_bound("production");
        assert_eq!(bound_mismatch(), Some(("production".to_string(), None)), "production's scope is the ordinary names");
        set_bound("https://user:pw@gateway.example.org");
        assert_eq!(bound_mismatch(), None, "a hand-edited record with no scope is skipped, never production's names");
        *MISMATCH.write().unwrap_or_else(|e| e.into_inner()) = None;
    }
}
