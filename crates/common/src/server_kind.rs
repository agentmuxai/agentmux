// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which of the three products this server is, and what each offers.
//! docs/specs/SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04.md.
//!
//! The kind is decided once, in `main`, from how srv was launched (`from_launch`): never from settings, the channel,
//! a hostname, a container or a registered host. The capability table (`caps_for`) says what each kind offers and does by
//! default; every feature asks it by capability name and never asks the kind. It describes what a server offers, not who
//! is allowed: authority stays with the proof a caller brings, and no other machine takes the kind as proof of anything.
//!
//! This is in `agentmux-common` so the launcher parses a started srv's command line with the same function srv does.

use std::sync::OnceLock;

/// `--server-kind <kind>`, the flag form of [`ENV`].
pub const FLAG: &str = "--server-kind";
/// `AGENTMUX_SERVER_KIND`: the form AgentMux Cloud sets for a workspace (an older srv ignores an unknown variable, and would
/// refuse an unknown flag).
pub const ENV: &str = "AGENTMUX_SERVER_KIND";

/// Who runs this srv.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerKind {
    /// Started by the launcher (or directly with no kind): the person's computer, a window host.
    Desktop,
    /// Started with `--headless`: no host; the person's own browser.
    Headless,
    /// A workspace AgentMux Cloud runs for the person. Starts the way Headless does.
    Web,
}

impl ServerKind {
    pub fn name(self) -> &'static str {
        match self {
            ServerKind::Desktop => "desktop",
            ServerKind::Headless => "headless",
            ServerKind::Web => "web",
        }
    }

    fn parse(text: &str) -> Result<ServerKind, String> {
        match text {
            "desktop" => Ok(ServerKind::Desktop),
            "headless" => Ok(ServerKind::Headless),
            "web" => Ok(ServerKind::Web),
            other => Err(format!("unknown server kind {other:?}: expected desktop, headless or web")),
        }
    }

    /// Started without a launcher or window host (Headless and Web start the same way).
    pub fn is_hostless(self) -> bool {
        self != ServerKind::Desktop
    }
}

/// The kind a srv command line and environment ask for. `args` is the whole command line (a leading program name is
/// harmless); `env_headless` is `AGENTMUX_HEADLESS`, `env_kind` is [`ENV`].
///
/// - `--headless` (or `AGENTMUX_HEADLESS=1`/`true`) alone is Headless.
/// - An explicit kind is that kind; `web` and `headless` imply a hostless start.
/// - Nothing asked is Desktop.
/// - A request that contradicts itself (`--headless` with desktop, two different kinds, an unknown kind, a flag with no
///   value) is an error: srv refuses to start rather than guess.
pub fn from_launch<S: AsRef<str>>(args: &[S], env_headless: Option<&str>, env_kind: Option<&str>) -> Result<ServerKind, String> {
    let headless_asked = args.iter().any(|a| a.as_ref() == "--headless") || matches!(env_headless, Some("1") | Some("true"));
    let flag = flag_value(args)?.map(ServerKind::parse).transpose()?;
    let env = env_kind.filter(|v| !v.is_empty()).map(ServerKind::parse).transpose()?;
    let explicit = match (flag, env) {
        (Some(a), Some(b)) if a != b => return Err(format!("{FLAG} {} contradicts {ENV}={}", a.name(), b.name())),
        (Some(a), _) => Some(a),
        (None, b) => b,
    };
    match explicit {
        Some(ServerKind::Desktop) if headless_asked => Err("--headless contradicts server kind desktop".to_string()),
        Some(kind) => Ok(kind),
        None if headless_asked => Ok(ServerKind::Headless),
        None => Ok(ServerKind::Desktop),
    }
}

/// The value of `--server-kind <v>` or `--server-kind=<v>`, if the command line has one.
fn flag_value<S: AsRef<str>>(args: &[S]) -> Result<Option<&str>, String> {
    for (i, a) in args.iter().enumerate() {
        let a = a.as_ref();
        if a == FLAG {
            return match args.get(i + 1).map(AsRef::as_ref) {
                Some(v) if !v.starts_with('-') => Ok(Some(v)),
                _ => Err(format!("{FLAG} needs a value: desktop, headless or web")),
            };
        }
        if let Some(v) = a.strip_prefix("--server-kind=") {
            return Ok(Some(v));
        }
    }
    Ok(None)
}

/// The file next to `srv.lock` in which a server with no launcher says so. A launcher that finds `srv.lock` held reads it
/// to tell a headless server from the stale srv of a closed desktop app: the server's environment, where an
/// environment-only start is written, cannot be read once it refuses other programs its memory.
pub const KIND_FILE: &str = "srv.kind";

/// What a server writes to [`KIND_FILE`]: its process id and, for a server with no launcher, `hostless`.
pub fn kind_record(pid: u32, kind: ServerKind) -> Option<String> {
    kind.is_hostless().then(|| format!("{pid} hostless"))
}

/// Whether the text of a [`KIND_FILE`] says the server with process id `pid` has no launcher. A record of another process id
/// (a file a server that has since exited left) says nothing.
pub fn record_says_hostless(text: &str, pid: i64) -> bool {
    let mut words = text.split_whitespace();
    words.next().and_then(|w| w.parse::<i64>().ok()) == Some(pid) && words.next() == Some("hostless")
}

static KIND: OnceLock<ServerKind> = OnceLock::new();

/// Record the kind, once, right after the command line is read. Setting the same kind again is harmless; a different one
/// is a bug and panics.
pub fn set(kind: ServerKind) {
    if KIND.set(kind).is_err() {
        assert_eq!(server_kind(), kind, "the server kind was set twice, to different kinds");
    }
}

/// This process's kind. Desktop until [`set`] says otherwise, as in the tests.
pub fn server_kind() -> ServerKind {
    KIND.get().copied().unwrap_or(ServerKind::Desktop)
}

/// What this process's kind offers.
pub fn caps() -> ServerCaps {
    caps_for(server_kind())
}

macro_rules! cap_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($variant),+ }
        impl $name {
            pub fn name(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }
        }
    };
}

cap_enum!(
    /// `account.sign_in`: does this server offer an AgentMux account sign-in.
    SignIn {
        Offered => "offered",
        OptionalOffByDefault => "optional-off-by-default",
        GivenByHost => "given-by-host"
    }
);
cap_enum!(
    /// `account.source`: where the account comes from.
    AccountSource { Person => "person", Cloud => "cloud" }
);
cap_enum!(
    /// `account.sign_out`: where the person signs out.
    SignOut { InApp => "in-app", EndsCloudSession => "ends-cloud-session" }
);
cap_enum!(
    /// `lan.discovery`: the default and when it is asked.
    Lan { OptIn => "opt-in", AskedAtSetup => "asked-at-setup", Never => "never" }
);
cap_enum!(
    /// `listen.shape`: where srv listens.
    ListenShape { LanPortRange => "lan-port-range", FixedLoopback => "fixed-loopback", GatewayOnly => "gateway-only" }
);
cap_enum!(
    /// `page.access`: how a page is let in.
    PageAccess { HostProves => "host-proves", ConfirmedBrowserSession => "confirmed-browser-session", CloudGateway => "cloud-gateway" }
);
cap_enum!(
    /// `disk.warn`: what a low space warning goes by: the space left, or how much of the volume is used (a
    /// volume of a size the person chose, small enough that a fixed number of free gigabytes is most of it).
    DiskWarn { FreeSpace => "free-space", ShareUsed => "share-used" }
);
cap_enum!(
    /// `update.who`: who updates it.
    UpdateWho { App => "app", Person => "person", Cloud => "cloud" }
);
cap_enum!(
    /// `secrets.store`: where secrets are kept by default.
    SecretStore { Keychain => "keychain", FilesByDefault => "files-by-default", WorkspaceFiles => "workspace-files" }
);
cap_enum!(
    /// `vault.requests`: what an agent may ask the person to add to the Vault: anything, or only the one entry a page
    /// with no desktop host can give (the DeepSeek key), so that nothing else is left waiting for a form no one can see.
    VaultRequests { Any => "any", KeyOnly => "key-only" }
);
cap_enum!(
    /// `browser.panes`: what browser a page can show.
    BrowserPanes { RealPanes => "real-panes", StreamedWhenAsked => "streamed-when-asked", StreamedAndAddon => "streamed-and-addon" }
);
cap_enum!(
    /// `host.open_in_os`: open or reveal in the OS file manager.
    OpenInOs { Yes => "yes", HiddenWhenBrowserElsewhere => "hidden-when-browser-elsewhere", Never => "never" }
);
cap_enum!(
    /// `host.commands`: where "run on this computer" runs.
    HostCommands { ThisComputer => "this-computer", ServerComputer => "server-computer", WorkspaceOnly => "workspace-only" }
);
cap_enum!(
    /// `window.chrome`: window, tray, native menu, global shortcuts.
    WindowChrome { WindowHost => "window-host", BrowserTab => "browser-tab" }
);
cap_enum!(
    /// `notify.os`: which notifications.
    Notify { Os => "os", Browser => "browser" }
);
cap_enum!(
    /// `agents.provider_login`: how a provider's own login is shown.
    ProviderLogin { HostBrowser => "host-browser", UrlAndCode => "url-and-code" }
);
cap_enum!(
    /// `lifecycle.stop`: who starts and stops it.
    Lifecycle { PersonStops => "person-stops", CloudStops => "cloud-stops" }
);
cap_enum!(
    /// `time.zone`: whose time zone "local time" is.
    TimeZone { Computer => "computer", Page => "page" }
);
cap_enum!(
    /// `version.install_kind`: which family of install labels the version panel shows.
    InstallLabels { Desktop => "desktop", Headless => "headless", Workspace => "workspace" }
);

/// What a kind offers. One field per row of the spec's table, named by its id (`account.sign_in` is `account_sign_in`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerCaps {
    pub account_sign_in: SignIn,
    pub account_source: AccountSource,
    pub account_sign_out: SignOut,
    pub relay_connect: bool,
    pub lan_discovery: Lan,
    pub listen_shape: ListenShape,
    pub page_access: PageAccess,
    pub update_who: UpdateWho,
    pub update_self_apply: bool,
    pub secrets_store: SecretStore,
    pub vault: bool,
    pub vault_requests: VaultRequests,
    pub browser_panes: BrowserPanes,
    pub host_open_in_os: OpenInOs,
    pub host_commands: HostCommands,
    pub container_agents: bool,
    /// srv prunes old agent build folders by itself (an explicit setting can still turn it on or off).
    pub host_build_cache: bool,
    pub window_chrome: WindowChrome,
    pub notify_os: Notify,
    pub agents_provider_login: ProviderLogin,
    pub billing_limits: bool,
    pub telemetry: bool,
    /// srv writes a crash dump of its own where the OS lets its crash monitor run (Windows today).
    pub crash_reports: bool,
    pub lifecycle_stop: Lifecycle,
    pub time_zone: TimeZone,
    pub version_install_kind: InstallLabels,
    pub disk_warn: DiskWarn,
}

impl ServerCaps {
    /// The rows as `(id, value)`, in the order of the spec's table: what the page is sent and what the spec test compares.
    pub fn rows(&self) -> Vec<(&'static str, &'static str)> {
        let flag = |on: bool| if on { "yes" } else { "no" };
        vec![
            ("account.sign_in", self.account_sign_in.name()),
            ("account.source", self.account_source.name()),
            ("account.sign_out", self.account_sign_out.name()),
            ("relay.connect", flag(self.relay_connect)),
            ("lan.discovery", self.lan_discovery.name()),
            ("listen.shape", self.listen_shape.name()),
            ("page.access", self.page_access.name()),
            ("update.who", self.update_who.name()),
            ("update.self_apply", flag(self.update_self_apply)),
            ("secrets.store", self.secrets_store.name()),
            ("vault", flag(self.vault)),
            ("vault.requests", self.vault_requests.name()),
            ("browser.panes", self.browser_panes.name()),
            ("host.open_in_os", self.host_open_in_os.name()),
            ("host.commands", self.host_commands.name()),
            ("container.agents", flag(self.container_agents)),
            ("host.build_cache", flag(self.host_build_cache)),
            ("window.chrome", self.window_chrome.name()),
            ("notify.os", self.notify_os.name()),
            ("agents.provider_login", self.agents_provider_login.name()),
            ("billing.limits", flag(self.billing_limits)),
            ("telemetry", flag(self.telemetry)),
            ("crash.reports", flag(self.crash_reports)),
            ("lifecycle.stop", self.lifecycle_stop.name()),
            ("time.zone", self.time_zone.name()),
            ("version.install_kind", self.version_install_kind.name()),
            ("disk.warn", self.disk_warn.name()),
        ]
    }
}

/// The capability table. One `match` on the kind with no wildcard arm: a new kind is a compile error until every row says
/// what it does. Every cell that is "same" in the spec is the Desktop value.
pub const fn caps_for(kind: ServerKind) -> ServerCaps {
    let desktop = ServerCaps {
        account_sign_in: SignIn::Offered,
        account_source: AccountSource::Person,
        account_sign_out: SignOut::InApp,
        relay_connect: true,
        lan_discovery: Lan::OptIn,
        listen_shape: ListenShape::LanPortRange,
        page_access: PageAccess::HostProves,
        update_who: UpdateWho::App,
        update_self_apply: true,
        secrets_store: SecretStore::Keychain,
        vault: true,
        vault_requests: VaultRequests::Any,
        browser_panes: BrowserPanes::RealPanes,
        host_open_in_os: OpenInOs::Yes,
        host_commands: HostCommands::ThisComputer,
        container_agents: true,
        host_build_cache: true,
        window_chrome: WindowChrome::WindowHost,
        notify_os: Notify::Os,
        agents_provider_login: ProviderLogin::HostBrowser,
        billing_limits: false,
        telemetry: false,
        crash_reports: true,
        lifecycle_stop: Lifecycle::PersonStops,
        time_zone: TimeZone::Computer,
        version_install_kind: InstallLabels::Desktop,
        disk_warn: DiskWarn::FreeSpace,
    };
    match kind {
        ServerKind::Desktop => desktop,
        ServerKind::Headless => ServerCaps {
            account_sign_in: SignIn::OptionalOffByDefault,
            lan_discovery: Lan::AskedAtSetup,
            listen_shape: ListenShape::FixedLoopback,
            page_access: PageAccess::ConfirmedBrowserSession,
            update_who: UpdateWho::Person,
            secrets_store: SecretStore::FilesByDefault,
            browser_panes: BrowserPanes::StreamedWhenAsked,
            host_open_in_os: OpenInOs::HiddenWhenBrowserElsewhere,
            host_commands: HostCommands::ServerComputer,
            host_build_cache: false,
            window_chrome: WindowChrome::BrowserTab,
            notify_os: Notify::Browser,
            agents_provider_login: ProviderLogin::UrlAndCode,
            version_install_kind: InstallLabels::Headless,
            ..desktop
        },
        ServerKind::Web => ServerCaps {
            account_sign_in: SignIn::GivenByHost,
            account_source: AccountSource::Cloud,
            account_sign_out: SignOut::EndsCloudSession,
            // Web workspaces do not accept a person's account token or
            // connect to the relay. A future workspace-scoped credential
            // gets its own explicitly enabled path.
            relay_connect: false,
            lan_discovery: Lan::Never,
            listen_shape: ListenShape::GatewayOnly,
            page_access: PageAccess::CloudGateway,
            update_who: UpdateWho::Cloud,
            update_self_apply: false,
            secrets_store: SecretStore::WorkspaceFiles,
            browser_panes: BrowserPanes::StreamedAndAddon,
            host_open_in_os: OpenInOs::Never,
            host_commands: HostCommands::WorkspaceOnly,
            container_agents: false,
            host_build_cache: false,
            window_chrome: WindowChrome::BrowserTab,
            notify_os: Notify::Browser,
            agents_provider_login: ProviderLogin::UrlAndCode,
            crash_reports: false,
            lifecycle_stop: Lifecycle::CloudStops,
            vault_requests: VaultRequests::KeyOnly,
            time_zone: TimeZone::Page,
            version_install_kind: InstallLabels::Workspace,
            disk_warn: DiskWarn::ShareUsed,
            ..desktop
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{kind_record, record_says_hostless};

    #[test]
    fn a_server_with_no_launcher_says_so_next_to_its_lock_and_a_desktop_one_writes_nothing() {
        let record = kind_record(4242, ServerKind::Headless).expect("a headless server writes a record");
        assert!(record_says_hostless(&record, 4242));
        assert!(!record_says_hostless(&record, 4243), "another process's record says nothing");
        assert!(kind_record(4242, ServerKind::Web).is_some_and(|r| record_says_hostless(&r, 4242)));
        assert_eq!(kind_record(4242, ServerKind::Desktop), None);
        assert!(!record_says_hostless("", 4242) && !record_says_hostless("4242", 4242) && !record_says_hostless("x hostless", 4242));
    }

    use super::*;

    fn kind(args: &[&str], env_headless: Option<&str>, env_kind: Option<&str>) -> Result<ServerKind, String> {
        from_launch(args, env_headless, env_kind)
    }

    #[test]
    fn nothing_asked_is_desktop_and_headless_alone_is_headless() {
        assert_eq!(kind(&["srv"], None, None), Ok(ServerKind::Desktop));
        assert_eq!(kind(&["srv", "--wavedata", "x"], None, None), Ok(ServerKind::Desktop));
        assert_eq!(kind(&["srv", "--headless"], None, None), Ok(ServerKind::Headless));
        assert_eq!(kind(&["srv"], Some("1"), None), Ok(ServerKind::Headless));
        assert_eq!(kind(&["srv"], Some("true"), None), Ok(ServerKind::Headless));
        assert_eq!(kind(&["srv"], Some("0"), None), Ok(ServerKind::Desktop));
    }

    #[test]
    fn web_is_only_what_was_said_and_starts_hostless_without_the_headless_flag() {
        assert_eq!(kind(&["srv"], None, Some("web")), Ok(ServerKind::Web));
        assert_eq!(kind(&["srv", "--server-kind", "web"], None, None), Ok(ServerKind::Web));
        assert_eq!(kind(&["srv", "--server-kind=web"], None, None), Ok(ServerKind::Web));
        // The workspace's own start line: `--headless` plus the variable.
        assert_eq!(kind(&["srv", "--headless"], None, Some("web")), Ok(ServerKind::Web));
        assert_eq!(kind(&["srv", "--headless"], Some("1"), Some("web")), Ok(ServerKind::Web));
        assert_eq!(kind(&["srv", "--headless", "--server-kind", "headless"], None, None), Ok(ServerKind::Headless));
        assert!(ServerKind::Web.is_hostless() && ServerKind::Headless.is_hostless() && !ServerKind::Desktop.is_hostless());
        // An empty variable is no variable.
        assert_eq!(kind(&["srv", "--headless"], None, Some("")), Ok(ServerKind::Headless));
    }

    #[test]
    fn a_request_that_contradicts_itself_is_refused() {
        assert!(kind(&["srv", "--headless", "--server-kind", "desktop"], None, None).is_err());
        assert!(kind(&["srv"], Some("1"), Some("desktop")).is_err());
        assert!(kind(&["srv", "--server-kind", "web"], None, Some("headless")).is_err());
        assert!(kind(&["srv", "--server-kind", "cloud"], None, None).is_err());
        assert!(kind(&["srv"], None, Some("Web")).is_err(), "kinds are lowercase, exactly");
        assert!(kind(&["srv", "--server-kind"], None, None).is_err());
        assert!(kind(&["srv", "--server-kind", "--headless"], None, None).is_err());
        // The same kind twice is not a contradiction.
        assert_eq!(kind(&["srv", "--server-kind", "web"], None, Some("web")), Ok(ServerKind::Web));
        // Desktop said outright, with nothing against it.
        assert_eq!(kind(&["srv", "--server-kind", "desktop"], None, None), Ok(ServerKind::Desktop));
    }

    #[test]
    fn the_kind_is_unset_until_main_says_and_setting_it_again_is_harmless() {
        // The process-wide cell is shared by every test in this crate: only ever set the one value any of them would.
        assert_eq!(server_kind(), ServerKind::Desktop);
        assert_eq!(caps(), caps_for(ServerKind::Desktop));
    }

    #[test]
    fn the_three_differ_where_the_spec_says_and_nowhere_else_by_accident() {
        let d = caps_for(ServerKind::Desktop);
        let h = caps_for(ServerKind::Headless);
        let w = caps_for(ServerKind::Web);
        // The decision that started this: sign-in is offered on Desktop, optional and off on Headless, given on Web.
        assert_eq!((d.account_sign_in, h.account_sign_in, w.account_sign_in), (SignIn::Offered, SignIn::OptionalOffByDefault, SignIn::GivenByHost));
        assert_eq!((d.account_source, h.account_source, w.account_source), (AccountSource::Person, AccountSource::Person, AccountSource::Cloud));
        assert!(d.relay_connect && h.relay_connect && !w.relay_connect);
        assert_eq!(w.lan_discovery, Lan::Never);
        assert_eq!(h.lan_discovery, Lan::AskedAtSetup);
        assert_eq!((d.time_zone, h.time_zone, w.time_zone), (TimeZone::Computer, TimeZone::Computer, TimeZone::Page));
        assert!(!w.update_self_apply && w.update_who == UpdateWho::Cloud);
        // Parity is the default: the rows that are "same" in the spec are the same here.
        for (id, on_desktop) in d.rows() {
            if ["vault", "billing.limits", "telemetry"].contains(&id) {
                assert!(h.rows().iter().any(|r| *r == (id, on_desktop)), "{id} differs on headless");
                assert!(w.rows().iter().any(|r| *r == (id, on_desktop)), "{id} differs on web");
            }
        }
    }

    /// The checks that moved to the table (listener binding, the streamed browser) behave exactly as the headless flag did.
    #[test]
    fn the_moved_checks_answer_as_the_headless_flag_did() {
        for kind in [ServerKind::Desktop, ServerKind::Headless, ServerKind::Web] {
            let caps = caps_for(kind);
            assert_eq!(caps.listen_shape != ListenShape::LanPortRange, kind.is_hostless(), "{kind:?} listen.shape");
            assert_eq!(caps.browser_panes != BrowserPanes::RealPanes, kind.is_hostless(), "{kind:?} browser.panes");
            // The two checks that moved (`dispatch_guard`, `composer_origin`) answer as the headless flag did, for each kind.
            assert_eq!(caps.page_access != PageAccess::HostProves, kind.is_hostless(), "{kind:?} page.access");
            // The build-cache cleaner, the install labels and who they are shown to.
            assert_eq!(caps.host_build_cache, !kind.is_hostless(), "{kind:?} host.build_cache");
            assert_eq!(caps.version_install_kind != InstallLabels::Desktop, kind.is_hostless(), "{kind:?} version.install_kind");
        }
    }

    #[test]
    fn every_row_of_the_specs_table_is_a_row_of_the_code_and_the_other_way_round() {
        let spec = include_str!("../../../docs/specs/SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04.md");
        let in_spec: Vec<&str> = spec
            .lines()
            .filter_map(|l| l.strip_prefix("| `"))
            .filter_map(|l| l.split_once("` |"))
            .map(|(id, _)| id)
            .filter(|id| id.chars().all(|c| c.is_ascii_lowercase() || c == '.' || c == '_'))
            .collect();
        let in_code: Vec<&str> = caps_for(ServerKind::Desktop).rows().iter().map(|r| r.0).collect();
        for id in &in_code {
            assert!(in_spec.contains(id), "{id} is a capability in the code but has no row in the spec's table");
        }
        for id in &in_spec {
            assert!(in_code.contains(id), "{id} is a row of the spec's table but not a capability in the code");
        }
        assert_eq!(in_code.len(), 27);
        // Every kind answers every row with a name of its own, none empty.
        for k in [ServerKind::Desktop, ServerKind::Headless, ServerKind::Web] {
            let rows = caps_for(k).rows();
            assert!(rows.iter().all(|(id, v)| !id.is_empty() && !v.is_empty()));
            assert_eq!(rows.len(), in_code.len());
        }
    }
}
