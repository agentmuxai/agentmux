// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The listener gate: which adapter addresses the OS firewall covers, shared
//! between the firewall watcher (writer) and the LAN listener supervisor
//! (reader). SPEC_LAN_FIREWALL_SETUP_2026_10_01.md 4.2.
//!
//! The rule logic, the verdict and the watcher stay in `firewall`; this module
//! holds the one piece the listeners read, so a verdict is decided in exactly
//! one place and `firewall.rs` stays under the file-size ratchet.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::net::Ipv4Addr;
use std::path::Path;

use agentmux_common::lan_firewall_rules::CONFIGURE_FLAG;

use super::firewall::{coverage_with, Adapter, Category, Coverage, FirewallStatus, Need, Proto, Snapshot};

/// The watcher's last verdict on this computer, for a reader with no status bar (App health).
static VERDICT: std::sync::RwLock<Option<FirewallStatus>> = std::sync::RwLock::new(None);

/// The ports the watcher's verdict was last judged on, so another reading judges the same.
static NEEDS: std::sync::RwLock<Vec<Need>> = std::sync::RwLock::new(Vec::new());

pub(crate) fn note_needs(needs: &[Need]) {
    if let Ok(mut kept) = NEEDS.write() {
        *kept = needs.to_vec();
    }
}

/// What the firewall says at this moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reading {
    pub status: FirewallStatus,
    /// A connected network's profile is set to block all incoming connections, which no rule overrides.
    pub block_all: bool,
}

/// Reads the firewall now and judges it as the watcher does. `None` where that cannot be told. Blocks while it reads.
pub(crate) fn read_now() -> Option<Reading> {
    let needs = NEEDS.read().ok().map(|n| n.clone()).filter(|n| !n.is_empty())?;
    let exe = std::env::current_exe().ok()?.to_string_lossy().to_string();
    let snapshot = super::firewall::read_snapshot().ok()?;
    let block_all = snapshot.adapters.iter().filter_map(|a| a.category).any(|c| snapshot.profiles.get(c).block_all_inbound);
    Some(Reading { status: super::firewall::report(&snapshot, &exe, &needs).status, block_all })
}

/// `None`: the LAN setting is off.
pub(crate) fn note_verdict(status: Option<FirewallStatus>) {
    if let Ok(mut verdict) = VERDICT.write() {
        *verdict = status;
    }
}

/// App health's `lan_firewall` entry. `None` where there is no verdict: another system than Windows, or LAN off.
pub fn health_entry() -> Option<serde_json::Value> {
    let status = VERDICT.read().ok().and_then(|v| *v)?;
    let helper = std::env::current_exe().ok().and_then(|exe| super::firewall_setup::helper_exe(&exe));
    let program = step_program(helper.as_deref(), std::env::var_os("PATH").as_deref());
    Some(entry_for(status, &program, super::firewall_setup::server_ports()))
}

/// How the step names the helper, so that it can be pasted into Command Prompt or PowerShell: `agentmux` where that name on
/// `path_var` is this very program, else its path. A path that needs quotes goes through `cmd /c call`, since PowerShell
/// refuses a command that starts with a quoted string.
fn step_program(helper: Option<&Path>, path_var: Option<&OsStr>) -> String {
    let Some(helper) = helper else { return "agentmux.exe".to_string() };
    let named = path_var.and_then(|v| {
        std::env::split_paths(v).find_map(|dir| ["agentmux.exe", "agentmux.cmd", "agentmux.bat", "agentmux.ps1"].iter().map(|n| dir.join(n)).find(|p| p.is_file()))
    });
    if named.and_then(|p| p.canonicalize().ok()).is_some_and(|p| helper.canonicalize().is_ok_and(|h| h == p)) {
        return "agentmux".to_string();
    }
    let path = helper.display().to_string();
    if path.chars().all(|c| c.is_alphanumeric() || "\\/:._-~".contains(c)) {
        path
    } else {
        format!("cmd /c call \"{path}\"")
    }
}

/// The verdict and, when the setup can fix it, the one step that does, for someone at the computer.
fn entry_for(status: FirewallStatus, program: &str, server_ports: &[u16]) -> serde_json::Value {
    let mut entry = serde_json::json!({ "status": status.wire() });
    if matches!(status, FirewallStatus::NeedsSetup | FirewallStatus::Blocked) {
        let ports = super::firewall_setup::port_args(server_ports).join(" ");
        let ports = if ports.is_empty() { ports } else { format!(" {ports}") };
        entry["admin_step"] = format!(
            "Other computers cannot reach this one. Run this once on it and allow the administrator prompt; the state here can take up to 30 seconds to change afterwards: {program} {CONFIGURE_FLAG}{ports}"
        )
        .into();
    }
    entry
}

/// The addresses LAN listeners may bind on: the IPv4 addresses of adapters whose
/// firewall state is `Covered`. Shared between the firewall watcher (writer) and
/// the LAN listener supervisor (reader), so listeners exist only where the
/// firewall was checked (spec 4.2).
///
/// It fails closed. Until the first verdict (`None`), and whenever a snapshot
/// cannot prove coverage, the supervisor binds nothing rather than exposing an
/// adapter nobody checked.
#[derive(Debug, Default)]
pub struct FirewallGate {
    covered: std::sync::RwLock<Option<HashSet<Ipv4Addr>>>,
    changed: tokio::sync::Notify,
}

impl FirewallGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a verdict: these addresses are covered, nothing else is.
    pub fn set(&self, covered: HashSet<Ipv4Addr>) {
        if let Ok(mut g) = self.covered.write() {
            *g = Some(covered);
        }
        self.changed.notify_one();
    }

    /// Forget the verdict: no LAN listener may bind until a new one is read.
    pub fn clear(&self) {
        if let Ok(mut g) = self.covered.write() {
            *g = None;
        }
        self.changed.notify_one();
    }

    /// `None` until the first verdict, or after `clear`.
    pub fn covered(&self) -> Option<HashSet<Ipv4Addr>> {
        self.covered.read().ok().and_then(|g| g.clone())
    }

    /// Resolves at the next verdict, so a listener supervisor can bind as soon as
    /// a setup has made an adapter covered instead of waiting for its next sweep.
    pub async fn changed(&self) {
        self.changed.notified().await;
    }
}

/// Adapter addresses the firewall covers. A managed policy that stops local rules
/// applying, or a rule that could not be read, means coverage cannot be proven, so
/// nothing is covered (spec 4.3: never claim coverage that cannot be proven).
///
/// Each address is judged on its own: `coverage_with` succeeds when *any* of an
/// adapter's addresses matches a rule's local scope, so judging the adapter as a
/// whole would put an address outside that scope into the gate.
pub fn covered_addresses(snapshot: &Snapshot, exe: &str, needs: &[Need]) -> HashSet<Ipv4Addr> {
    if snapshot.local_rules_ignored || snapshot.unreadable_rules > 0 {
        return HashSet::new();
    }
    let mut covered = HashSet::new();
    for adapter in &snapshot.adapters {
        let Some(category) = adapter.category else {
            continue;
        };
        let settings = snapshot.profiles.get(category);
        for ip in &adapter.ipv4 {
            if coverage_with(&snapshot.rules, exe, needs, category, settings, &[*ip]) == Coverage::Covered {
                covered.insert(*ip);
            }
        }
    }
    covered
}

/// How long the last proven addresses may stand in behind a `NeedsSetup` verdict. After this a person
/// has to run the setup: the fallback is a bridge across an upgrade, not a way to stay unconfigured.
pub(crate) const LAST_GOOD_TTL_MS: i64 = 24 * 3_600_000;

/// How often a proven set is written again while it does not change. The in-memory stamp refreshes on
/// every proven read, so the 24 h window starts at the last proof rather than the last change.
pub(crate) const LAST_GOOD_WRITE_MS: i64 = 3_600_000;

/// The addresses the last read proved covered, kept on disk across versions so an upgrade that
/// cannot prove coverage keeps serving where the previous build did.
#[derive(serde::Serialize, serde::Deserialize)]
struct LastGood {
    addresses: Vec<String>,
    at_ms: i64,
}

pub(crate) fn load_last_good(path: &Path) -> Option<(HashSet<Ipv4Addr>, i64)> {
    let raw = std::fs::read_to_string(path).ok()?;
    let parsed: LastGood = serde_json::from_str(&raw).ok()?;
    let addresses = parsed.addresses.iter().filter_map(|a| a.parse().ok()).collect();
    Some((addresses, parsed.at_ms))
}

pub(crate) fn save_last_good(path: &Path, addresses: &HashSet<Ipv4Addr>, at_ms: i64) {
    let body = LastGood { addresses: addresses.iter().map(|a| a.to_string()).collect(), at_ms };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(text) = serde_json::to_string(&body) else { return };
    if let Err(e) = std::fs::write(path, text) {
        tracing::warn!(error = %e, "could not remember the last working LAN addresses");
    }
}

/// Whether an allow rule already lets `exe` take TCP and UDP on this address: for each protocol, at least one of the
/// ports the LAN uses is covered. That is not proof for every port (a hand-made rule for only some of them passes,
/// and Windows could still ask for the others); AgentMux's own rules name them all. Without any, the first socket bound at a new program path opens "Windows Security
/// Alert", which adds Block rules for the path until someone answers it. A headless server has nobody to, and a
/// Block then beats every Allow (SPEC_LAN_FIREWALL_SETUP_2026_10_01.md 4.2).
fn binds_without_a_prompt(snapshot: &Snapshot, exe: &str, needs: &[Need], adapter: &Adapter, ip: Ipv4Addr) -> bool {
    let Some(category) = adapter.category else {
        return false;
    };
    let settings = snapshot.profiles.get(category);
    [Proto::Tcp, Proto::Udp].iter().all(|&proto| {
        needs
            .iter()
            .filter(|n| n.proto == proto)
            .any(|&n| coverage_with(&snapshot.rules, exe, &[n], category, settings, &[ip]) == Coverage::Covered)
    })
}

/// Seed on a host with no saved set, then the addresses to bind behind a `NeedsSetup` verdict: those of the saved
/// set that Windows would let `exe` take without asking.
pub(crate) fn bind_after_read(
    snapshot: &Snapshot,
    exe: &str,
    needs: &[Need],
    status: FirewallStatus,
    path: &Path,
    last_good: &mut Option<(HashSet<Ipv4Addr>, i64)>,
    now_ms: i64,
) -> HashSet<Ipv4Addr> {
    if last_good.is_none() && status == FirewallStatus::NeedsSetup {
        let seed = seed_addresses(snapshot);
        if !seed.is_empty() {
            tracing::warn!("no last-good LAN addresses yet; seeding them from this machine's non-Public adapters until the setup is done");
            save_last_good(path, &seed, now_ms);
            *last_good = Some((seed, now_ms));
        }
    }
    let mut addresses = fallback_addresses(last_good.as_ref(), snapshot, status, now_ms, LAST_GOOD_TTL_MS);
    addresses.retain(|&ip| {
        snapshot
            .adapters
            .iter()
            .any(|a| a.ipv4.contains(&ip) && binds_without_a_prompt(snapshot, exe, needs, a, ip))
    });
    addresses
}

/// A proven set refreshes the in-memory stamp on every read; it is written when it changes or hourly.
/// `last_write_ms` is the time of the last disk write, kept apart from the in-memory proof stamp: the
/// stamp moves on every tick, so measuring the write age from it would never write again.
pub(crate) fn remember_covered(
    path: &Path,
    covered: &HashSet<Ipv4Addr>,
    last_good: &mut Option<(HashSet<Ipv4Addr>, i64)>,
    last_write_ms: &mut i64,
    now_ms: i64,
) {
    let same = last_good.as_ref().is_some_and(|(set, _)| set == covered);
    let stale = now_ms.saturating_sub(*last_write_ms) > LAST_GOOD_WRITE_MS;
    *last_good = Some((covered.clone(), now_ms));
    if !same || stale {
        save_last_good(path, covered, now_ms);
        *last_write_ms = now_ms;
    }
}

/// An adapter whose network category Windows read as a LAN one. An unknown category is not: the
/// address may be on a Public network, and a lookup that failed must never open one.
fn is_lan_category(adapter: &Adapter) -> bool {
    matches!(adapter.category, Some(Category::Private) | Some(Category::Domain))
}

/// Addresses of this machine's non-Public adapters, used once to seed the last-good set on a host
/// upgrading from a build that bound them without a proof (0.60.58 and earlier). A Public network is
/// never seeded: opening one is the person's decision.
pub(crate) fn seed_addresses(snapshot: &Snapshot) -> HashSet<Ipv4Addr> {
    snapshot
        .adapters
        .iter()
        .filter(|a| is_lan_category(a))
        .flat_map(|a| a.ipv4.iter().copied())
        .collect()
}

/// Addresses a host may keep serving while its firewall setup is outstanding: the last set a read
/// proved covered, if it is fresh and still on an adapter that is not Public. Only `NeedsSetup` falls
/// back; a `Blocked` or `Managed` verdict is a real stop, and an `Unknown` one must not expose an
/// unproven network. This is what keeps an upgrade from silently taking a working host off the LAN
/// when its rules can no longer be proven (the 0.60.59 regression): the notice still shows, and the
/// host keeps the addresses peers could reach before.
pub fn fallback_addresses(
    last_good: Option<&(HashSet<Ipv4Addr>, i64)>,
    snapshot: &Snapshot,
    status: FirewallStatus,
    now_ms: i64,
    ttl_ms: i64,
) -> HashSet<Ipv4Addr> {
    if status != FirewallStatus::NeedsSetup {
        return HashSet::new();
    }
    let Some((addresses, at_ms)) = last_good else {
        return HashSet::new();
    };
    if now_ms.saturating_sub(*at_ms) > ttl_ms {
        return HashSet::new();
    }
    let present: HashSet<Ipv4Addr> = snapshot
        .adapters
        .iter()
        .filter(|a| is_lan_category(a))
        .flat_map(|a| a.ipv4.iter().copied())
        .collect();
    addresses.intersection(&present).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::super::firewall::{lan_needs, report, FwRule, LocalScope, PortSpec, Remote, PROFILE_PRIVATE};
    use super::*;

    fn adapter(ip: &str, category: Category) -> super::super::firewall::Adapter {
        super::super::firewall::Adapter {
            id: "test-adapter".into(),
            name: "Ethernet".into(),
            ipv4: vec![ip.parse().unwrap()],
            category: Some(category),
        }
    }

    fn set(ips: &[&str]) -> HashSet<Ipv4Addr> {
        ips.iter().map(|ip| ip.parse().unwrap()).collect()
    }

    #[test]
    fn a_proven_set_is_written_when_it_changes_or_hourly_not_every_tick() {
        let dir = std::env::temp_dir().join(format!("amx-lan-last-good-{}", std::process::id()));
        let path = dir.join("last-good.json");
        let _ = std::fs::remove_dir_all(&dir);
        let mut good = None;
        let mut wrote = 0;
        let covered = set(&["203.0.113.5"]);
        remember_covered(&path, &covered, &mut good, &mut wrote, 1_000);
        assert_eq!(load_last_good(&path).unwrap().1, 1_000, "the first proof is written");
        remember_covered(&path, &covered, &mut good, &mut wrote, 2_000);
        assert_eq!(load_last_good(&path).unwrap().1, 1_000, "an unchanged set is not rewritten every tick");
        assert_eq!(good.as_ref().unwrap().1, 2_000, "the in-memory proof stamp is fresh");
        remember_covered(&path, &covered, &mut good, &mut wrote, 1_000 + LAST_GOOD_WRITE_MS + 1);
        assert_eq!(load_last_good(&path).unwrap().1, 1_000 + LAST_GOOD_WRITE_MS + 1, "the hourly rewrite");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_seed_uses_private_and_domain_adapters_only() {
        let mut unknown = adapter("203.0.113.7", Category::Private);
        unknown.category = None;
        let snapshot = Snapshot {
            adapters: vec![adapter("203.0.113.5", Category::Private), adapter("203.0.113.6", Category::Public), unknown],
            ..Default::default()
        };
        assert_eq!(seed_addresses(&snapshot), set(&["203.0.113.5"]), "an unknown category may be Public");
        assert!(seed_addresses(&Snapshot::default()).is_empty(), "nothing to seed from");
    }

    #[test]
    fn a_fresh_set_keeps_a_private_adapter_while_setup_is_outstanding() {
        let snapshot = Snapshot { adapters: vec![adapter("203.0.113.5", Category::Private)], ..Default::default() };
        let good = (set(&["203.0.113.5"]), 1_000);
        assert_eq!(fallback_addresses(Some(&good), &snapshot, FirewallStatus::NeedsSetup, 2_000, 24 * 3_600_000), set(&["203.0.113.5"]));
    }

    #[test]
    fn a_stale_set_a_block_or_a_public_network_does_not_fall_back() {
        let snapshot = Snapshot { adapters: vec![adapter("203.0.113.5", Category::Private)], ..Default::default() };
        let good = (set(&["203.0.113.5"]), 1_000);
        let day = 24 * 3_600_000;
        assert!(fallback_addresses(Some(&good), &snapshot, FirewallStatus::NeedsSetup, 2_000 + day, day).is_empty(), "stale");
        assert!(fallback_addresses(Some(&good), &snapshot, FirewallStatus::Blocked, 2_000, day).is_empty(), "a real block");
        assert!(fallback_addresses(Some(&good), &snapshot, FirewallStatus::Managed, 2_000, day).is_empty(), "a policy");
        assert!(fallback_addresses(Some(&good), &snapshot, FirewallStatus::Unknown, 2_000, day).is_empty(), "unproven");
        assert!(fallback_addresses(None, &snapshot, FirewallStatus::NeedsSetup, 2_000, day).is_empty(), "nothing proven before");
    }

    #[test]
    fn an_address_that_left_the_machine_does_not_fall_back() {
        let snapshot = Snapshot { adapters: vec![adapter("203.0.113.9", Category::Private)], ..Default::default() };
        let good = (set(&["203.0.113.5"]), 1_000);
        assert!(fallback_addresses(Some(&good), &snapshot, FirewallStatus::NeedsSetup, 2_000, 24 * 3_600_000).is_empty());
        let public = Snapshot { adapters: vec![adapter("203.0.113.5", Category::Public)], ..Default::default() };
        assert!(
            fallback_addresses(Some(&good), &public, FirewallStatus::NeedsSetup, 2_000, 24 * 3_600_000).is_empty(),
            "a Public network is the person's decision"
        );
        let mut unknown = adapter("203.0.113.5", Category::Private);
        unknown.category = None;
        let unknown = Snapshot { adapters: vec![unknown], ..Default::default() };
        assert!(
            fallback_addresses(Some(&good), &unknown, FirewallStatus::NeedsSetup, 2_000, 24 * 3_600_000).is_empty(),
            "a failed category lookup may be Public"
        );
    }

    fn allow(program: Option<&str>, proto: Proto, ports: &str) -> FwRule {
        FwRule {
            name: "test-rule".into(),
            enabled: true,
            inbound: true,
            allow: true,
            profiles: PROFILE_PRIVATE,
            program: program.map(str::to_string),
            proto,
            local_ports: PortSpec::parse(ports),
            remote: Remote::Any,
            local_addresses: LocalScope::Any,
            interface_scoped: false,
            restricted: false,
        }
    }

    /// A new version is a new program path. Binding there with no rule for it opens Windows' Security Alert, which
    /// adds Block rules for the path (seen on a headless upgrade: the LAN then stayed off).
    #[test]
    fn behind_needs_setup_nothing_is_bound_where_windows_would_ask() {
        const EXE: &str = r"C:\AgentMux\0.60.91\bin\agentmux-srv.exe";
        const OLD_EXE: &str = r"C:\AgentMux\0.60.90\bin\agentmux-srv.exe";
        let needs = lan_needs(29700, 29701, None);
        let bind = |rules: Vec<FwRule>| {
            let snapshot = Snapshot { adapters: vec![adapter("203.0.113.5", Category::Private)], rules, ..Default::default() };
            let mut good = Some((set(&["203.0.113.5"]), 1_000));
            bind_after_read(&snapshot, EXE, &needs, FirewallStatus::NeedsSetup, Path::new("unused"), &mut good, 2_000)
        };
        assert!(bind(vec![]).is_empty(), "no rule at all");
        assert!(bind(vec![allow(Some(OLD_EXE), Proto::Any, "*")]).is_empty(), "the old version's rule says nothing of this path");
        assert!(bind(vec![allow(None, Proto::Tcp, "29700-29799")]).is_empty(), "the UDP socket would still ask");
        let port_rules = vec![allow(None, Proto::Tcp, "29700-29799"), allow(None, Proto::Udp, "5353,29700,47891")];
        assert_eq!(bind(port_rules), set(&["203.0.113.5"]), "the port rules hold at any path");
        assert_eq!(bind(vec![allow(Some(EXE), Proto::Any, "*")]), set(&["203.0.113.5"]), "so does a rule for this one");
    }

    const PROGRAM: &str = r"C:\AgentMux\0.60.91\bin\agentmux-srv.exe";

    /// Bound both ways: by a fresh verdict, and by the fallback behind `NeedsSetup`.
    fn binds_as_before(rules: Vec<FwRule>) {
        let needs = lan_needs(29700, 29701, None);
        let snapshot = Snapshot { adapters: vec![adapter("203.0.113.5", Category::Private)], rules, ..Default::default() };
        assert_eq!(covered_addresses(&snapshot, PROGRAM, &needs), set(&["203.0.113.5"]));
        let mut good = Some((set(&["203.0.113.5"]), 1_000));
        let kept = bind_after_read(&snapshot, PROGRAM, &needs, FirewallStatus::NeedsSetup, Path::new("unused"), &mut good, 2_000);
        assert_eq!(kept, set(&["203.0.113.5"]));
    }

    #[test]
    fn a_host_with_the_two_port_rules_binds_as_before() {
        binds_as_before(vec![allow(None, Proto::Tcp, "29700-29799"), allow(None, Proto::Udp, "5353,29700,47891")]);
    }

    /// What "Allow access" on Windows' dialog leaves: rules naming this very program.
    #[test]
    fn a_program_the_person_allowed_binds_as_before() {
        binds_as_before(vec![allow(Some(PROGRAM), Proto::Tcp, "*"), allow(Some(PROGRAM), Proto::Udp, "*")]);
    }

    /// The limit of the check, held here so that a change to it is a choice.
    #[test]
    fn a_hand_made_rule_for_one_port_of_each_protocol_passes() {
        let rules = vec![allow(None, Proto::Tcp, "29700"), allow(None, Proto::Udp, "5353")];
        let snapshot = Snapshot { adapters: vec![adapter("203.0.113.5", Category::Private)], rules, ..Default::default() };
        let mut good = Some((set(&["203.0.113.5"]), 1_000));
        let needs = lan_needs(29700, 29701, None);
        let kept = bind_after_read(&snapshot, PROGRAM, &needs, FirewallStatus::NeedsSetup, Path::new("unused"), &mut good, 2_000);
        assert_eq!(kept, set(&["203.0.113.5"]));
    }

    #[test]
    fn app_health_names_the_one_admin_step() {
        let said = entry_for(FirewallStatus::NeedsSetup, "agentmux", &[]);
        assert_eq!(said["status"], "needs-setup");
        let step = said["admin_step"].as_str().unwrap();
        assert!(step.ends_with(": agentmux --configure-lan-firewall"), "{step}");
        assert!(step.contains("up to 30 seconds"), "{step}");
        assert!(entry_for(FirewallStatus::Ok, "agentmux", &[]).get("admin_step").is_none());
        let headless = entry_for(FirewallStatus::Blocked, "agentmux", &[7380, 7381]);
        assert!(headless["admin_step"].as_str().unwrap().ends_with("agentmux --configure-lan-firewall --lan-tcp-ports 7380,7381"), "{headless}");
    }

    #[test]
    fn the_step_names_the_helper_so_that_either_shell_runs_it() {
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("agentmux.exe");
        std::fs::write(&helper, b"").unwrap();
        assert_eq!(step_program(Some(&helper), Some(dir.path().as_os_str())), "agentmux");
        // Not on PATH, or another program of that name is: its path.
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("agentmux.exe"), b"").unwrap();
        for path_var in [None, Some(other.path().as_os_str())] {
            assert!(step_program(Some(&helper), path_var).contains(&helper.display().to_string()));
        }
        assert_eq!(step_program(Some(Path::new(r"C:\AgentMux\bin\agentmux.exe")), None), r"C:\AgentMux\bin\agentmux.exe");
        // Never a command that starts with a quote, which PowerShell reads as a string.
        assert_eq!(step_program(Some(Path::new(r"C:\Program Files\AgentMux\agentmux.exe")), None), r#"cmd /c call "C:\Program Files\AgentMux\agentmux.exe""#);
        assert_eq!(step_program(None, None), "agentmux.exe");
    }

    /// The rules the admin step leaves on a computer that had none, read as the firewall check reads them.
    fn rules_after_the_step(server_ports: &[u16]) -> Vec<FwRule> {
        use agentmux_common::lan_firewall_rules::{plan_for, Mode, Op, PROTO_TCP};
        plan_for(Mode::Configure, &[], server_ports)
            .into_iter()
            .filter_map(|op| match op {
                Op::Add(spec) => Some(FwRule { remote: Remote::LocalSubnet, ..allow(None, if spec.protocol == PROTO_TCP { Proto::Tcp } else { Proto::Udp }, &spec.local_ports) }),
                _ => None,
            })
            .collect()
    }

    /// AgentMux Headless serves on 7380 and 7381, outside the desktop's range.
    #[test]
    fn after_the_admin_step_a_headless_server_is_ok_and_binds() {
        let needs = lan_needs(7380, 7381, None);
        let after = |server_ports: &[u16]| Snapshot { adapters: vec![adapter("203.0.113.5", Category::Private)], rules: rules_after_the_step(server_ports), ..Default::default() };
        let without = after(&[]);
        assert_eq!(report(&without, PROGRAM, &needs).status, FirewallStatus::NeedsSetup, "the range alone does not reach it");
        assert!(covered_addresses(&without, PROGRAM, &needs).is_empty());
        let with = after(&[7380, 7381]);
        assert_eq!(report(&with, PROGRAM, &needs).status, FirewallStatus::Ok);
        assert_eq!(covered_addresses(&with, PROGRAM, &needs), set(&["203.0.113.5"]));
    }
}
