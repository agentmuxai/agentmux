// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Windows Firewall rules that let LAN peers reach AgentMux, and what to change to get from the rules a machine
//! has to those rules (`docs/specs/SPEC_LAN_FIREWALL_SETUP_2026_10_01.md` 4.1). Pure: it reads and writes nothing.
//! The elevated helper in the launcher reads the machine's rules into [`Existing`], asks [`plan`] what to do and
//! applies the answer; running it twice changes nothing the second time.

use std::borrow::Cow;
use std::collections::BTreeSet;

/// The inbound TCP rule: the fixed block LAN listeners and the viewer take their ports from.
pub const TCP_RULE_NAME: &str = "AgentMux LAN (TCP)";
/// The inbound UDP rule: mDNS, the desktop peer discovery and the mobile broadcast responder.
pub const UDP_RULE_NAME: &str = "AgentMux LAN (UDP)";
/// `lan::ports::LAN_PORT_RANGE` as the firewall spells a range.
pub const TCP_PORTS: &str = "29700-29799";
/// The flag that names the TCP ports a server listens on outside that range (`--lan-tcp-ports 7380,7381`): AgentMux Headless
/// serves on a port of its own choosing, and its LAN listeners use the same one, so the TCP rule names it too.
pub const TCP_PORTS_FLAG: &str = "--lan-tcp-ports";
/// The most ports a run adds to the range, and the most a rule may have beyond what a run asks for and still be kept: two
/// servers' web and websocket ports.
pub const MAX_EXTRA_PORTS: usize = 4;
/// mDNS (5353), the desktop discovery port (29700) and the mobile responder (47891).
pub const UDP_PORTS: &str = "5353,29700,47891";
/// `NET_FW_PROFILE2_DOMAIN | NET_FW_PROFILE2_PRIVATE`. Public is never in these rules: a Public network is the
/// person's decision, one network at a time (spec 4.4).
pub const PROFILES_PRIVATE_DOMAIN: i32 = 1 | 2;
/// What the firewall calls "my own subnet".
pub const REMOTE_LOCAL_SUBNET: &str = "LocalSubnet";
/// IANA protocol numbers, which is how the firewall stores them.
pub const PROTO_TCP: i32 = 6;
pub const PROTO_UDP: i32 = 17;

/// The flag that starts the helper (`agentmux.exe --configure-lan-firewall`): the launcher answers it, and the server runs
/// it when the person asks for the setup.
pub const CONFIGURE_FLAG: &str = "--configure-lan-firewall";
/// The helper's exit codes, which is how it says how it went. The rules are as asked, or were already.
pub const EXIT_OK: i32 = 0;
/// The administrator answered no to Windows' prompt (`ERROR_CANCELLED`).
pub const EXIT_CANCELLED: i32 = 1223;
/// A policy decides the firewall's rules: local rules are ignored, so nothing the helper does can help.
pub const EXIT_MANAGED: i32 = 2;
/// Anything else; the reason is on stderr.
pub const EXIT_FAILED: i32 = 3;
/// The rules are as asked, but some of the firewall's rules could not be read, so it cannot be said that none of them
/// blocks AgentMux (or, when removing, is one of ours). Not a success: the count is on stderr.
pub const EXIT_UNVERIFIED: i32 = 4;

/// One rule to create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub name: &'static str,
    pub protocol: i32,
    pub local_ports: Cow<'static, str>,
}

/// The two port rules, in the order they are created.
pub const SPECS: [Spec; 2] = [
    Spec { name: TCP_RULE_NAME, protocol: PROTO_TCP, local_ports: Cow::Borrowed(TCP_PORTS) },
    Spec { name: UDP_RULE_NAME, protocol: PROTO_UDP, local_ports: Cow::Borrowed(UDP_PORTS) },
];

/// A `LocalPorts` list as a set; `None` for any port (`*` or empty) and for anything that is not ports and ranges.
fn port_set(spec: &str) -> Option<BTreeSet<u16>> {
    let mut ports = BTreeSet::new();
    for part in spec.split(',') {
        let (low, high) = part.split_once('-').unwrap_or((part, part));
        let (low, high) = (low.trim().parse::<u16>().ok()?, high.trim().parse::<u16>().ok()?);
        if low > high {
            return None;
        }
        ports.extend(low..=high);
    }
    Some(ports)
}

/// A set of ports as the firewall spells a list: ascending, neighbours joined into ranges.
fn port_list(ports: &BTreeSet<u16>) -> String {
    let mut ranges: Vec<(u16, u16)> = Vec::new();
    for &port in ports {
        match ranges.last_mut() {
            Some((_, high)) if high.checked_add(1) == Some(port) => *high = port,
            _ => ranges.push((port, port)),
        }
    }
    ranges.iter().map(|&(low, high)| if low == high { low.to_string() } else { format!("{low}-{high}") }).collect::<Vec<_>>().join(",")
}

/// The two port rules for a server that also listens on `server_ports` (none, or ports inside the range, for the desktop).
pub fn specs(server_ports: &[u16]) -> [Spec; 2] {
    let [mut tcp, udp] = SPECS;
    if let Some(mut ports) = port_set(TCP_PORTS) {
        ports.extend(server_ports.iter().take(MAX_EXTRA_PORTS));
        tcp.local_ports = Cow::Owned(port_list(&ports));
    }
    [tcp, udp]
}

/// The rule that replaces `replaced`: `spec`, and in the TCP rule the ports those rules named beyond the range, which a
/// server of another channel on this computer may serve on. The run's own ports come first, and no more than
/// [`MAX_EXTRA_PORTS`] are held in all. A list widened past that, or one naming a privileged port, hands nothing on.
fn keeping_ports(spec: &Spec, replaced: &[&Existing]) -> Spec {
    let mut kept = spec.clone();
    let (Some(range), Some(mut ports)) = (port_set(TCP_PORTS), port_set(&spec.local_ports)) else { return kept };
    if spec.protocol != PROTO_TCP {
        return kept;
    }
    for have in replaced.iter().filter_map(|r| port_set(&r.local_ports)) {
        let added: Vec<u16> = have.difference(&range).copied().collect();
        if added.len() > MAX_EXTRA_PORTS || added.iter().any(|&p| p < 1024) {
            continue;
        }
        for port in added {
            if ports.difference(&range).count() < MAX_EXTRA_PORTS {
                ports.insert(port);
            }
        }
    }
    kept.local_ports = Cow::Owned(port_list(&ports));
    kept
}

/// A rule the machine already has, as far as the plan needs to know it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Existing {
    pub name: String,
    pub enabled: bool,
    pub inbound: bool,
    pub allow: bool,
    /// `NET_FW_PROFILE2_*` bits.
    pub profiles: i32,
    /// The program the rule is bound to; empty for any program.
    pub program: String,
    pub protocol: i32,
    pub local_ports: String,
    pub remote: String,
    /// The rule's local addresses; empty or `*` for any.
    pub local_addresses: String,
    /// The rule names adapters (`Interfaces`).
    pub interfaces_named: bool,
    /// The rule's interface types: empty or `All` for every kind of adapter.
    pub interface_types: String,
    /// The rule is bound to something besides a port and a program: a service, a Store app, particular users or machines,
    /// or secure traffic only. A restriction that could not be read counts as one.
    pub bound: bool,
    /// The program file is still on disk. Meaningless when `program` is empty.
    pub program_exists: bool,
}

/// What the helper is asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Make the machine's rules the ones above, remove the blocks a cancelled prompt left, and the rules of programs
    /// that are gone.
    Configure,
    /// Remove the two port rules and nothing else (uninstall).
    Remove,
}

/// One change, in the order to make it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// Remove every rule of this name, whatever else is wrong with it.
    RemoveNamed(&'static str),
    /// Remove the rule at this position of the list given to [`plan`]. A name another rule shares cannot say which
    /// one, so the rule is switched off instead and its block stops counting.
    Delete(usize),
    /// Create this rule.
    Add(Spec),
}

/// Whether a rule path is one of our own binaries: `agentmux.exe`, `agentmux-srv-<version>-....exe`, and so on.
pub fn is_agentmux_program(path: &str) -> bool {
    let base = path.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    base.starts_with("agentmux") && base.ends_with(".exe")
}

/// Whether a rule's port list holds what `spec` asks for: every one of them, and at most [`MAX_EXTRA_PORTS`] more, which is
/// what a run for a server on another port added. So the desktop's run keeps the rule a Headless one on this computer needs,
/// and a list widened past that is not it.
fn holds_ports(have: &str, spec: &str) -> bool {
    match (port_set(have), port_set(spec)) {
        (Some(have), Some(want)) => want.is_subset(&have) && have.len() - want.len() <= MAX_EXTRA_PORTS,
        _ => false,
    }
}

/// A local address list that names no address: empty or `*`.
fn any_address(s: &str) -> bool {
    matches!(s.trim(), "" | "*")
}

/// An interface-type list that names no kind: empty or `All`.
fn any_interface_type(s: &str) -> bool {
    s.trim().is_empty() || s.trim().eq_ignore_ascii_case("all")
}

/// Whether `rules` already hold `spec`, once and exactly: enabled, inbound, Allow, Private and Domain only, any
/// program, our ports, the local subnet, and no narrowing to an address, an adapter, a kind of adapter, a service, an app
/// package or a user. One that differs in any way (a widened profile, another port list, one address) is not it.
fn satisfied(spec: &Spec, rules: &[&Existing]) -> bool {
    match rules {
        [r] => {
            any_address(&r.local_addresses)
                && !r.interfaces_named
                && any_interface_type(&r.interface_types)
                && !r.bound
                && r.enabled
                && r.inbound
                && r.allow
                && r.profiles == PROFILES_PRIVATE_DOMAIN
                && r.program.trim().is_empty()
                && r.protocol == spec.protocol
                && holds_ports(&r.local_ports, &spec.local_ports)
                && r.remote.trim().eq_ignore_ascii_case(REMOTE_LOCAL_SUBNET)
        }
        _ => false,
    }
}

/// How a run ended, once it has looked at the machine again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// Nothing is left to change and every rule could be read.
    Done,
    /// Nothing is left to change, but `unreadable` rules could not be read, so it cannot be said that none of them blocks
    /// AgentMux (or, when removing, is one of ours). Never an unqualified success.
    Unverifiable { unreadable: u32 },
    /// The plan still has work after the change was made: it did not take.
    Differs,
}

/// What a run came to: `left` is the plan made from the machine as it is now, `unreadable` the rules that could not be read.
pub fn settled(left: &[Op], unreadable: u32) -> Settled {
    if !left.is_empty() {
        Settled::Differs
    } else if unreadable > 0 {
        Settled::Unverifiable { unreadable }
    } else {
        Settled::Done
    }
}

/// What to change so that `existing` is what `mode` asks for. Empty when nothing needs changing, which is how the
/// helper knows to ask for no elevation.
pub fn plan(mode: Mode, existing: &[Existing]) -> Vec<Op> {
    plan_for(mode, existing, &[])
}

/// [`plan`] for a server that also listens on `server_ports`: a TCP rule that does not name them is not in place.
pub fn plan_for(mode: Mode, existing: &[Existing], server_ports: &[u16]) -> Vec<Op> {
    let mut removals = Vec::new();
    let mut additions = Vec::new();
    for spec in &specs(server_ports) {
        let ours: Vec<&Existing> = existing.iter().filter(|e| e.name == spec.name).collect();
        match mode {
            Mode::Remove if !ours.is_empty() => removals.push(Op::RemoveNamed(spec.name)),
            Mode::Configure if !satisfied(spec, &ours) => {
                if !ours.is_empty() {
                    removals.push(Op::RemoveNamed(spec.name));
                }
                additions.push(Op::Add(keeping_ports(spec, &ours)));
            }
            _ => {}
        }
    }
    if mode == Mode::Configure {
        let is_ours = |e: &Existing| SPECS.iter().any(|s| s.name == e.name);
        for (i, e) in existing.iter().enumerate() {
            // A rule already switched off is as good as gone: the helper switches off what it cannot remove by name.
            if is_ours(e) || !e.enabled || !e.inbound || !is_agentmux_program(&e.program) {
                continue;
            }
            // A Block a cancelled Windows prompt left overrides every Allow, ours included. An Allow of a program
            // that is gone matches nothing, and the 600 of them on a machine that built a lot are noise.
            if !e.allow || !e.program_exists {
                removals.push(Op::Delete(i));
            }
        }
    }
    removals.extend(additions);
    removals
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRV: &str = r"C:\Users\user\AppData\Local\AgentMux\runtime\agentmux-srv-0.60.49-windows.x64.exe";

    fn ours(spec: &Spec) -> Existing {
        Existing {
            name: spec.name.into(),
            enabled: true,
            inbound: true,
            allow: true,
            profiles: PROFILES_PRIVATE_DOMAIN,
            program: String::new(),
            protocol: spec.protocol,
            local_ports: spec.local_ports.to_string(),
            remote: REMOTE_LOCAL_SUBNET.into(),
            local_addresses: "*".into(),
            interfaces_named: false,
            interface_types: "All".into(),
            bound: false,
            program_exists: false,
        }
    }

    fn both() -> Vec<Existing> {
        SPECS.iter().map(ours).collect()
    }

    fn prompt_rule(allow: bool, exists: bool) -> Existing {
        Existing {
            name: "agentmux-srv-0.60.49-windows.x64.exe".into(),
            enabled: true,
            inbound: true,
            allow,
            profiles: 4,
            program: SRV.into(),
            protocol: 256,
            local_ports: "*".into(),
            remote: "*".into(),
            local_addresses: "*".into(),
            interfaces_named: false,
            interface_types: "All".into(),
            bound: false,
            program_exists: exists,
        }
    }

    /// Apply a plan to a model of the machine's rules, as the helper does: positions are those of the list the plan
    /// was made from, so they are taken before anything is removed by name; a rule whose name another rule shares is
    /// switched off, since a name cannot say which one to remove.
    fn apply(rules: Vec<Existing>, ops: &[Op]) -> Vec<Existing> {
        let before = rules.clone();
        let mut rules = rules;
        let mut gone = Vec::new();
        for op in ops {
            if let Op::Delete(i) = op {
                if before.iter().filter(|r| r.name == before[*i].name).count() == 1 {
                    gone.push(*i);
                } else {
                    rules[*i].enabled = false;
                }
            }
        }
        let mut rules: Vec<Existing> = rules.into_iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, r)| r).collect();
        for op in ops {
            match op {
                Op::RemoveNamed(n) => rules.retain(|r| r.name != *n),
                Op::Add(s) => rules.push(ours(s)),
                Op::Delete(_) => {}
            }
        }
        rules
    }

    #[test]
    fn a_machine_with_no_rules_gets_both_and_a_second_run_changes_nothing() {
        let first = plan(Mode::Configure, &[]);
        assert_eq!(first, vec![Op::Add(SPECS[0].clone()), Op::Add(SPECS[1].clone())]);
        let after = apply(Vec::new(), &first);
        assert_eq!(plan(Mode::Configure, &after), Vec::new(), "idempotent");
    }

    #[test]
    fn the_rules_already_right_ask_for_nothing_so_no_elevation_is_asked() {
        assert_eq!(plan(Mode::Configure, &both()), Vec::new());
    }

    #[test]
    fn a_rule_that_differs_in_any_way_is_replaced_not_kept() {
        let wrong: Vec<(&str, Box<dyn Fn(&mut Existing)>)> = vec![
            ("public added", Box::new(|e| e.profiles = 7)),
            ("private only", Box::new(|e| e.profiles = 2)),
            ("disabled", Box::new(|e| e.enabled = false)),
            ("outbound", Box::new(|e| e.inbound = false)),
            ("block", Box::new(|e| e.allow = false)),
            ("one program", Box::new(|e| e.program = SRV.into())),
            ("other ports", Box::new(|e| e.local_ports = "29700-29710".into())),
            ("any remote", Box::new(|e| e.remote = "*".into())),
            ("other protocol", Box::new(|e| e.protocol = 256)),
            ("one local address", Box::new(|e| e.local_addresses = "198.51.100.7".into())),
            ("a named adapter", Box::new(|e| e.interfaces_named = true)),
            ("one kind of adapter", Box::new(|e| e.interface_types = "Wireless".into())),
            ("a service, package or user", Box::new(|e| e.bound = true)),
        ];
        for (what, change) in wrong {
            let mut rules = both();
            change(&mut rules[0]);
            let ops = plan(Mode::Configure, &rules);
            assert!(ops.contains(&Op::RemoveNamed(TCP_RULE_NAME)) && ops.contains(&Op::Add(SPECS[0].clone())), "{what}: {ops:?}");
            assert!(!ops.iter().any(|o| matches!(o, Op::Add(s) if s.name == UDP_RULE_NAME)), "{what}: the other rule is right");
            assert_eq!(plan(Mode::Configure, &apply(rules, &ops)), Vec::new(), "{what}: not idempotent");
        }
    }

    #[test]
    fn the_spellings_of_any_are_any() {
        for (address, kind) in [("", ""), ("*", "All"), (" * ", "all"), ("", "ALL")] {
            let mut rules = both();
            rules[0].local_addresses = address.into();
            rules[0].interface_types = kind.into();
            assert_eq!(plan(Mode::Configure, &rules), Vec::new(), "{address:?} {kind:?}");
        }
    }

    #[test]
    fn a_run_is_done_only_when_nothing_is_left_and_nothing_was_unreadable() {
        assert_eq!(settled(&[], 0), Settled::Done);
        assert_eq!(settled(&[], 3), Settled::Unverifiable { unreadable: 3 });
        let left = vec![Op::RemoveNamed(TCP_RULE_NAME)];
        assert_eq!(settled(&left, 0), Settled::Differs);
        assert_eq!(settled(&left, 3), Settled::Differs, "a change that did not take is the worse news");
    }

    #[test]
    fn two_rules_of_our_name_are_one_after_a_run() {
        let mut rules = both();
        rules.push(rules[0].clone());
        let ops = plan(Mode::Configure, &rules);
        assert_eq!(apply(rules, &ops).iter().filter(|r| r.name == TCP_RULE_NAME).count(), 1);
    }

    #[test]
    fn a_block_a_cancelled_prompt_left_is_removed_and_a_live_allow_is_kept() {
        let mut rules = both();
        rules.push(prompt_rule(false, true));
        rules.push(prompt_rule(true, true));
        let ops = plan(Mode::Configure, &rules);
        assert_eq!(ops, vec![Op::Delete(2)], "{ops:?}");
    }

    #[test]
    fn rules_that_share_a_name_are_switched_off_and_the_next_plan_asks_for_nothing() {
        // What a cancelled Windows prompt leaves: a TCP and a UDP rule under the file's name, one name for both.
        let mut rules = both();
        rules.push(prompt_rule(false, true));
        rules.push(prompt_rule(false, true));
        rules.push(prompt_rule(true, false));
        let ops = plan(Mode::Configure, &rules);
        assert_eq!(ops, vec![Op::Delete(2), Op::Delete(3), Op::Delete(4)]);
        let after = apply(rules, &ops);
        assert_eq!(after.len(), 5, "a shared name cannot be removed one rule at a time, so none was");
        assert!(after[2..].iter().all(|r| !r.enabled));
        assert_eq!(plan(Mode::Configure, &after), Vec::new(), "idempotent: a rule that is off is not planned again");
    }

    #[test]
    fn an_allow_for_a_program_that_is_gone_is_removed() {
        let mut rules = both();
        rules.push(prompt_rule(true, false));
        assert_eq!(plan(Mode::Configure, &rules), vec![Op::Delete(2)]);
    }

    #[test]
    fn rules_of_other_programs_are_never_touched() {
        let mut rules = both();
        for program in [r"C:\Program Files\Google\Chrome\Application\chrome.exe", r"C:\tools\agentmuxish.dll", r"C:\x\my-agentmux.exe", ""] {
            rules.push(Existing { program: program.into(), allow: false, program_exists: false, ..prompt_rule(false, false) });
        }
        assert_eq!(plan(Mode::Configure, &rules), Vec::new());
        // An outbound block of ours is not an inbound problem.
        rules.push(Existing { inbound: false, ..prompt_rule(false, true) });
        assert_eq!(plan(Mode::Configure, &rules), Vec::new());
    }

    #[test]
    fn a_program_name_is_ours_by_its_file_name_whatever_the_slash() {
        assert!(is_agentmux_program(SRV));
        assert!(is_agentmux_program("C:/x/AgentMux.EXE"));
        assert!(!is_agentmux_program(r"C:\agentmux\tools\other.exe"));
        assert!(!is_agentmux_program(""));
    }

    #[test]
    fn remove_takes_our_two_rules_and_nothing_else() {
        let mut rules = both();
        rules.push(prompt_rule(false, false));
        let ops = plan(Mode::Remove, &rules);
        assert_eq!(ops, vec![Op::RemoveNamed(TCP_RULE_NAME), Op::RemoveNamed(UDP_RULE_NAME)]);
        assert_eq!(plan(Mode::Remove, &apply(rules, &ops)), Vec::new());
        assert_eq!(plan(Mode::Remove, &[]), Vec::new(), "nothing to remove asks for no elevation");
    }

    #[test]
    fn replacing_the_tcp_rule_keeps_the_ports_another_channels_server_added() {
        let after = |have: &str, ports: &[u16], disabled: bool| {
            let mut old = both();
            old[0].local_ports = have.into();
            old[0].enabled = !disabled;
            plan_for(Mode::Configure, &old, ports)
        };
        let replaced_by = |ports: &str| vec![Op::RemoveNamed(TCP_RULE_NAME), Op::Add(Spec { name: TCP_RULE_NAME, protocol: PROTO_TCP, local_ports: ports.to_string().into() })];
        let one = "7380-7381,29700-29799";
        assert_eq!(after(one, &[7500, 7501], false), replaced_by("7380-7381,7500-7501,29700-29799"));
        // A desktop run that has to replace the rule hands the server's ports on too.
        assert_eq!(after(one, &[], true), replaced_by(one));
        // A third server: its own ports come first, within the few a rule may hold.
        assert_eq!(after("7380-7381,7500-7501,29700-29799", &[7600, 7601], false), replaced_by("7380-7381,7600-7601,29700-29799"));
        // A list no run of the helper makes hands nothing on.
        assert_eq!(after("1-65535", &[7500, 7501], false), replaced_by("7500-7501,29700-29799"));
        assert_eq!(after("445,29700-29799", &[7500, 7501], false), replaced_by("7500-7501,29700-29799"));
    }

    #[test]
    fn a_headless_servers_ports_are_part_of_the_tcp_rule_and_an_older_rule_is_not_in_place() {
        let old = both();
        let ops = plan_for(Mode::Configure, &old, &[7380, 7381]);
        let tcp = Spec { name: TCP_RULE_NAME, protocol: PROTO_TCP, local_ports: "7380-7381,29700-29799".into() };
        assert_eq!(ops, vec![Op::RemoveNamed(TCP_RULE_NAME), Op::Add(tcp.clone())], "asked once more, for the TCP rule only");
        let new = vec![ours(&tcp), ours(&SPECS[1])];
        assert_eq!(plan_for(Mode::Configure, &new, &[7380, 7381]), Vec::new(), "idempotent");
        // The desktop's run on the same computer keeps it: it holds everything the desktop asks for.
        assert_eq!(plan(Mode::Configure, &new), Vec::new());
        // However Windows spells the same ports, and for a port inside the range there is nothing to add.
        let mut spelled = new.clone();
        spelled[0].local_ports = "29700-29799, 7380, 7381".into();
        assert_eq!(plan_for(Mode::Configure, &spelled, &[7380, 7381]), Vec::new());
        assert_eq!(specs(&[29700, 29701])[0].local_ports, TCP_PORTS);
        assert_eq!(specs(&[])[0].local_ports, TCP_PORTS);
        // A list widened past a server's ports is not ours to keep.
        let mut wide = new;
        wide[0].local_ports = "1-65535".into();
        assert!(!plan(Mode::Configure, &wide).is_empty());
    }

    #[test]
    fn the_port_lists_are_the_ones_the_listeners_use() {
        // The range the listeners take their ports from, and the ports the firewall check needs, are in the rules:
        // see `srv-core` `lan::firewall` for the test that pins them to `LAN_PORT_RANGE` and the discovery ports.
        assert_eq!(TCP_PORTS, "29700-29799");
        assert_eq!(UDP_PORTS, "5353,29700,47891");
    }
}
