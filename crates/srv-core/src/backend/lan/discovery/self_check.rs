// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a peer found on the network is this instance itself, and which of a peer's addresses to record.
//!
//! An address alone doesn't say which computer it is: some are on many at once (`fe80::1` on every Mac's loopback
//! interface, a tunnel interface's link-local one, a container bridge's IPv4 one), and each announces them with the
//! rest. So two computers on one port would each take the other for itself. The name a service is registered under
//! (its computer's name and port) tells them apart.

use std::collections::{BTreeSet, HashSet};
use std::net::IpAddr;

use super::one_per_instance::keep_better_address;

/// Whether `resolved`, the full name a service was found under, can't be this instance's, which registered `own`:
/// the first label differs, and is not ours with the " (2)" a name already taken gets. Nothing is said when there is
/// no name of our own to compare.
pub(super) fn names_another_computer(resolved: &str, own: &str) -> bool {
    let label = |full: &str| full.split('.').next().unwrap_or_default().to_ascii_lowercase();
    let (theirs, ours) = (label(resolved), label(own));
    !ours.is_empty() && theirs != ours && !theirs.starts_with(&format!("{ours} ("))
}

/// Pure predicate behind `LanDiscovery::resolves_to_this_instance`, split out
/// so it can be tested without standing up an mDNS `ServiceDaemon`. It is asked
/// of a service [`names_another_computer`] doesn't rule out, and of a UDP reply.
///
/// `any` rather than `all` on the address match: a resolution for our own
/// service can legitimately carry an address that interface enumeration missed
/// (they race), and requiring every address to be ours would let that one
/// stray entry resurrect the phantom. Another AgentMux instance on this same
/// host does share our addresses, but never our port.
pub(super) fn is_self_resolution(
    resolved_port: u16,
    resolved_addrs: &[IpAddr],
    own_port: u16,
    own_addrs: &HashSet<IpAddr>,
) -> bool {
    if resolved_port != own_port || own_addrs.is_empty() {
        return false;
    }
    resolved_addrs.iter().any(|a| own_addrs.contains(a))
}

/// How many addresses [`note_shared`] holds before it drops those this computer no longer has.
const SHARED_KEPT: usize = 32;

/// Add to `shared` the addresses of this announcement that this computer has too. They are kept when this computer loses
/// them: a peer on this computer has only our addresses, and an old one of ours would look like the peer's own. It is in
/// announcements for up to two minutes after it is gone, as nobody takes it back.
pub(super) fn note_shared<'a>(shared: &mut BTreeSet<IpAddr>, addrs: impl Iterator<Item = &'a IpAddr>, own_addrs: &HashSet<IpAddr>) {
    if shared.len() >= SHARED_KEPT {
        shared.retain(|a| own_addrs.contains(a));
    }
    shared.extend(addrs.filter(|a| own_addrs.contains(a)));
}

/// How good an address is to hold for a peer, the best first: one that is not ours (ours would reach us, not the peer), one
/// we have too (a peer on this host has no other), one we had too and have lost (`shared`).
fn whose(address: &IpAddr, own_addrs: &HashSet<IpAddr>, shared: &BTreeSet<IpAddr>) -> u8 {
    match (own_addrs.contains(address), shared.contains(address)) {
        (false, false) => 0,
        (true, _) => 1,
        (false, true) => 2,
    }
}

/// The address to record a peer at, of those one resolution carried: the best as [`whose`] says, an IPv4 one before an IPv6
/// one. Empty when there is none.
pub(super) fn address_to_record<'a>(
    addrs: impl Iterator<Item = &'a IpAddr>,
    own_addrs: &HashSet<IpAddr>,
    shared: &BTreeSet<IpAddr>,
) -> String {
    addrs.min_by_key(|a| (whose(a, own_addrs, shared), !a.is_ipv4())).map(|a| a.to_string()).unwrap_or_default()
}

/// The address to hold for a peer after a resolution that gave `new`: `current` stays when it is a better one, as [`whose`]
/// says (a resolution can carry only the addresses of one interface, one we have too among them); otherwise as
/// [`keep_better_address`] says.
pub(super) fn next_address(current: &str, new: String, own_addrs: &HashSet<IpAddr>, shared: &BTreeSet<IpAddr>) -> String {
    let rank = |a: &str| a.parse().map_or(u8::MAX, |a| whose(&a, own_addrs, shared));
    if rank(current) < rank(&new) {
        return current.to_string();
    }
    keep_better_address(current, new)
}

/// `is_self_resolution` — the guard that stops this instance inserting itself
/// as a LAN peer.
///
/// The scenario these encode was measured, not imagined: `LAN peer discovered`
/// events with an empty `peer_id`, all on this instance's own port, each at an
/// address of this host (IPv4 and IPv6 link-local). A skip by fullname alone did
/// not catch them.
#[cfg(test)]
mod tests {
    use super::{address_to_record, is_self_resolution, names_another_computer, next_address, note_shared, SHARED_KEPT};
    use std::collections::{BTreeSet, HashSet};
    use std::net::IpAddr;

    fn own() -> HashSet<IpAddr> {
        ["192.0.2.230", "198.51.100.1", "fe80::5c1e", "fe80::1", "127.0.0.1"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect()
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    /// The exact observed case, one per address the log showed.
    #[test]
    fn our_own_addresses_on_our_own_port_are_self() {
        for addr in ["192.0.2.230", "198.51.100.1", "fe80::5c1e"] {
            assert!(
                is_self_resolution(55019, &[ip(addr)], 55019, &own()),
                "{addr}:55019 is this host on this instance's port — must be skipped"
            );
        }
    }

    /// A real peer: different machine, so its addresses are not ours. Sharing
    /// our ephemeral port by coincidence must NOT be enough to discard it —
    /// that would silently drop a genuine peer, which is far worse than the
    /// phantom this guard exists to remove.
    #[test]
    fn a_remote_peer_on_a_coincidentally_equal_port_is_not_self() {
        assert!(!is_self_resolution(55019, &[ip("192.0.2.77")], 55019, &own()));
    }

    /// Another AgentMux instance on THIS host does share our addresses — it is
    /// the port that distinguishes it. Two instances never hold the same port.
    #[test]
    fn a_sibling_instance_on_this_host_is_not_self() {
        assert!(
            !is_self_resolution(51095, &[ip("192.0.2.230")], 55019, &own()),
            "same host, different port — a real sibling instance, not us"
        );
    }

    /// `any`, not `all`: interface enumeration and mDNS resolution race, so a
    /// resolution of our own service can carry one address we didn't enumerate.
    /// Requiring every address to match would let that stray entry resurrect
    /// the phantom.
    #[test]
    fn one_matching_address_is_enough_even_beside_an_unknown_one() {
        assert!(is_self_resolution(
            55019,
            &[ip("203.0.113.99"), ip("198.51.100.1")],
            55019,
            &own()
        ));
    }

    /// Enumeration failing means "we cannot prove any address is ours". Degrade
    /// to the old behaviour (a phantom peer) rather than to something worse —
    /// an empty set must never make everything look like self.
    #[test]
    fn an_empty_own_set_never_claims_self() {
        assert!(!is_self_resolution(55019, &[ip("192.0.2.230")], 55019, &HashSet::new()));
    }

    #[test]
    fn a_resolution_with_no_addresses_is_not_self() {
        assert!(!is_self_resolution(55019, &[], 55019, &own()));
    }

    #[test]
    fn only_our_own_name_can_be_us() {
        let ours = "agentmux-studio-mac-29703._agentmux._tcp.local.";
        assert!(names_another_computer("agentmux-kitchen-mac-29703._agentmux._tcp.local.", ours));
        assert!(!names_another_computer(ours, ours));
        assert!(!names_another_computer("agentmux-Studio-Mac-29703._agentmux._tcp.local.", ours), "DNS names ignore case");
        assert!(!names_another_computer("agentmux-studio-mac-29703 (2)._agentmux._tcp.local.", ours), "renamed on a conflict");
        assert!(!names_another_computer("agentmux-kitchen-mac-29703._agentmux._tcp.local.", ""), "no name of our own");
    }

    #[test]
    fn an_address_we_also_have_does_not_replace_one_that_is_the_peers() {
        let next = |current: &str, new: &str| next_address(current, new.to_string(), &own(), &BTreeSet::new());
        assert_eq!(next("192.0.2.77", "198.51.100.1"), "192.0.2.77");
        assert_eq!(next("192.0.2.77", "192.0.2.78"), "192.0.2.78", "its own new address replaces the old");
        assert_eq!(next("", "198.51.100.1"), "198.51.100.1", "better than none");
        assert_eq!(next("192.0.2.230", "198.51.100.1"), "198.51.100.1", "a peer on this host has only ours");
        assert_eq!(next("198.51.100.1", "192.0.2.77"), "192.0.2.77");
    }

    #[test]
    fn a_peer_is_recorded_at_an_address_we_do_not_have_ourselves() {
        let pick = |addrs: &[&str]| address_to_record(addrs.iter().map(|s| ip(s)).collect::<Vec<_>>().iter(), &own(), &BTreeSet::new());
        assert_eq!(pick(&["fe80::1", "192.0.2.77"]), "192.0.2.77");
        assert_eq!(pick(&["198.51.100.1", "fe80::77"]), "fe80::77", "a shared IPv4 address is passed over too");
        assert_eq!(pick(&["fe80::77", "192.0.2.77"]), "192.0.2.77");
        assert_eq!(pick(&["fe80::1", "192.0.2.230"]), "192.0.2.230", "a peer on this host has only ours");
        assert_eq!(pick(&[]), "");
    }

    /// Where a peer is listed, over the announcements it makes, while this computer's own addresses may change.
    #[derive(Default)]
    struct Listed {
        at: String,
        shared: BTreeSet<IpAddr>,
    }

    impl Listed {
        fn after(&mut self, announced: &[&str], ours: &[&str]) -> &str {
            let announced: Vec<IpAddr> = announced.iter().map(|s| ip(s)).collect();
            let ours: HashSet<IpAddr> = ours.iter().map(|s| ip(s)).collect();
            note_shared(&mut self.shared, announced.iter(), &ours);
            let new = address_to_record(announced.iter(), &ours, &self.shared);
            self.at = next_address(&self.at, new, &ours, &self.shared);
            &self.at
        }
    }

    /// This computer gets another address. A second AgentMux on it stayed listed at the old one for as long as discovery ran.
    #[test]
    fn a_peer_on_this_computer_follows_its_address() {
        let mut peer = Listed::default();
        assert_eq!(peer.after(&["192.0.2.10"], &["192.0.2.10", "127.0.0.1"]), "192.0.2.10");
        assert_eq!(peer.after(&["192.0.2.20"], &["192.0.2.20", "127.0.0.1"]), "192.0.2.20");
        // The old address is still announced for a while, beside the new one.
        assert_eq!(peer.after(&["192.0.2.20", "192.0.2.30"], &["192.0.2.30", "127.0.0.1"]), "192.0.2.30");
        assert_eq!(peer.after(&["192.0.2.30"], &["192.0.2.30", "127.0.0.1"]), "192.0.2.30");
    }

    /// A computer on two networks leaves one of them, and its address there is still announced for a while.
    #[test]
    fn a_peer_on_this_computer_is_not_listed_at_an_address_this_computer_has_lost() {
        let (docked, away) = ("192.0.2.10", "198.51.100.15");
        let mut peer = Listed::default();
        peer.after(&[docked, away], &[docked, away]);
        assert_eq!(peer.after(&[away], &[docked, away]), away);
        assert_eq!(peer.after(&[docked, away], &[away]), away);
        assert_eq!(peer.after(&[docked], &[away]), away);
    }

    /// A peer on another computer keeps its own address through the same changes, also when it announces only one that this
    /// computer has too.
    #[test]
    fn a_peer_elsewhere_keeps_its_own_address_when_ours_changes() {
        let bridge = "198.51.100.1";
        let mut peer = Listed::default();
        assert_eq!(peer.after(&[bridge], &["192.0.2.10", bridge]), bridge, "better than none");
        assert_eq!(peer.after(&["192.0.2.77", bridge], &["192.0.2.10", bridge]), "192.0.2.77");
        assert_eq!(peer.after(&[bridge], &["192.0.2.20", bridge]), "192.0.2.77");
        assert_eq!(peer.after(&[bridge], &["192.0.2.20"]), "192.0.2.77", "nor when this computer has lost the shared one");
        assert_eq!(peer.after(&["192.0.2.78"], &["192.0.2.20", bridge]), "192.0.2.78", "its own new address replaces the old");
    }

    #[test]
    fn the_shared_addresses_kept_are_bounded() {
        let mut shared = BTreeSet::new();
        for n in 0..=255u8 {
            let address = IpAddr::from([192, 0, 2, n]);
            note_shared(&mut shared, [address].iter(), &HashSet::from([address]));
            assert!(shared.contains(&address) && shared.len() <= SHARED_KEPT);
        }
    }
}
