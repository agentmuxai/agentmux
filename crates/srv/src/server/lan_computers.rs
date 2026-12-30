// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What one of my other computers may do here now
//! (`docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md` sections 5 and 6): its list, as the person
//! ticked it, cut to nothing while every computer is blocked or while the install is not one of mine.
//!
//! The list is stored in `wan.db` (`storage::wan_identity::computers`); which install is one of mine is the LAN gate's
//! rule (`server::lan_gate::classify`).

use std::sync::Arc;

use crate::backend::storage::wan_identity::computers::ComputerGrant;
use crate::backend::storage::wan_identity::pairings::Relation;
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::backend::viewer::audit;
use crate::server::lan_gate::classify;
use crate::server::AppState;

/// The setting that refuses every computer, whatever its list says. Off by default; only the person changes it.
pub(crate) const SETTING_BLOCK_COMPUTERS: &str = "viewer:blockcomputers";

pub(crate) fn blocked(state: &AppState) -> bool {
    state.config_watcher.get_settings().extra.get(SETTING_BLOCK_COMPUTERS).and_then(|v| v.as_bool()).unwrap_or(false)
}

pub(crate) fn identity(state: &AppState) -> Option<Arc<WanIdentityStore>> {
    state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)
}

/// Where LAN discovery has `install_id` now. An announcement proves nothing: what is connected to there is held to
/// the pinned certificate.
pub(crate) fn addresses_of(state: &AppState, install_id: &str) -> Vec<String> {
    let mut found: Vec<String> =
        state.lan_discovery.get_all_instances().into_iter().filter(|i| i.install_id == install_id).map(|i| i.address).collect();
    found.sort();
    found.dedup();
    found
}

/// Whether an install is one of my own computers, as far as is known now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    /// Not revoked, and either the account's directory listed it within the last ten minutes or it is paired here as
    /// my own.
    Mine,
    /// A definite answer: revoked, or the directory says it does not list it and it is not paired as my own.
    NotMine,
    /// Nothing definite: the directory could not be asked, or has not been.
    Unknown,
}

fn revoked(wan: &WanIdentityStore, install_id: &str) -> bool {
    matches!(wan.known_instance_get(install_id), Ok(Some(k)) if k.revoked_at.is_some())
}

fn standing_in(wan: &WanIdentityStore, install_id: &str, now: i64) -> Standing {
    match wan.known_instance_get(install_id) {
        Ok(Some(k)) if k.revoked_at.is_some() => return Standing::NotMine,
        Err(_) => return Standing::Unknown,
        _ => {}
    }
    if classify::listed_within_answer_ttl(install_id, now) {
        return Standing::Mine;
    }
    match wan.lan_pairing_get(install_id) {
        Ok(Some(p)) if p.relation == Relation::Own => return Standing::Mine,
        Err(_) => return Standing::Unknown,
        _ => {}
    }
    if classify::answered_not_listed(install_id, now) {
        Standing::NotMine
    } else {
        Standing::Unknown
    }
}

/// What is known of `install_id` now, without asking anything.
pub(crate) fn standing(state: &AppState, install_id: &str) -> Standing {
    identity(state).map_or(Standing::Unknown, |wan| standing_in(&wan, install_id, agentmux_common::time::now_secs()))
}

/// Whether `install_id` is one of my own computers now, from what is already known.
pub(crate) fn is_mine_now(state: &AppState, install_id: &str) -> bool {
    standing(state, install_id) == Standing::Mine
}

/// What `install_id` may do now, from what is already known: for a check that cannot wait (a feed's next event).
/// Nothing is ticked in the answer when the computer may do nothing.
pub(crate) fn allowed_now(state: &AppState, install_id: &str) -> ComputerGrant {
    let nothing = ComputerGrant { install_id: install_id.to_string(), ..Default::default() };
    if blocked(state) || !is_mine_now(state, install_id) {
        return nothing;
    }
    identity(state).and_then(|wan| wan.lan_grant_get(install_id).ok()).unwrap_or(nothing)
}

/// The first eight characters of an install id, which is a hash of its key, in two groups.
pub(crate) fn short_fingerprint(install_id: &str) -> String {
    let head: Vec<char> = install_id.chars().take(8).collect();
    head.chunks(4).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join(" ")
}

/// What the Audit calls a computer: the name it is paired or announced under, with the start of its key's id.
fn name(state: &AppState, install_id: &str) -> String {
    let paired = identity(state)
        .and_then(|wan| wan.lan_pairing_get(install_id).ok().flatten())
        .map(|p| if p.nickname.is_empty() { p.host_hint } else { p.nickname });
    let announced = || state.lan_discovery.get_all_instances().into_iter().find(|i| i.install_id == install_id).map(|i| i.hostname);
    match paired.or_else(announced) {
        Some(name) => format!("{name} ({})", short_fingerprint(install_id)),
        None => short_fingerprint(install_id),
    }
}

fn devices_changed(state: &AppState) {
    state.broker.publish_event::<crate::backend::mps_events::ViewerDevicesChanged>(&(), vec![], 0);
}

/// A computer is using its pairing here (it connected, or opened a view): what stood in the way of telling it no
/// longer does, and the panel is told.
pub(crate) fn in_use(state: &AppState, install_id: &str) {
    state.viewer.offer_trouble.lock().remove(install_id);
    devices_changed(state);
}

/// Store a computer's list and do at once what follows from it here: its views close, or its right to send changes.
/// The Audit gets a row when the list is not what it was. `by` is who changed it and `why` what for.
pub(crate) fn change(state: &AppState, install_id: &str, watch: bool, drive: bool, by: &str, why: &str) -> Result<ComputerGrant, String> {
    let error = |e: crate::backend::storage::StoreError| format!("the computer's list: {e}");
    let wan = identity(state).ok_or("this computer has no identity store")?;
    let was = wan.lan_grant_get(install_id).map_err(error)?;
    let grant = wan.lan_grant_set(install_id, watch, drive, agentmux_common::time::now_ms()).map_err(error)?;
    for device_id in wan.lan_grant_devices(install_id).map_err(error)? {
        if grant.watch {
            state.mstore.viewer_device_set_can_send(&device_id, grant.drive).map_err(error)?;
        } else {
            crate::server::app_api::viewer::revoke_impl(state, &device_id)?;
        }
    }
    if !grant.watch {
        state.viewer.offer_trouble.lock().remove(install_id);
    }
    if (was.watch, was.drive) != (grant.watch, grant.drive) {
        audit::list_changed(by, &name(state, install_id), (was.watch, was.drive), (grant.watch, grant.drive), why);
        tracing::info!(%install_id, watch = grant.watch, drive = grant.drive, why, "lan computers: a list changed");
    }
    devices_changed(state);
    Ok(grant)
}

/// The computer is no longer one of mine: its list goes, its paired devices are revoked and their views close. Call it
/// before the pairing record ends, so the Audit still has its name and what it had.
pub(crate) fn end_list(state: &AppState, install_id: &str, by: &str, why: &str) {
    let Some(wan) = identity(state) else { return };
    let was = wan.lan_grant_get(install_id).unwrap_or_default();
    for device_id in wan.lan_grant_devices(install_id).unwrap_or_default() {
        if let Err(e) = crate::server::app_api::viewer::revoke_impl(state, &device_id) {
            tracing::warn!(error = %e, "lan computers: could not revoke a computer's device");
        }
    }
    if let Err(e) = wan.lan_grant_delete(install_id) {
        tracing::warn!(error = %e, "lan computers: could not drop a computer's list");
    }
    state.viewer.offer_trouble.lock().remove(install_id);
    if was.watch {
        audit::list_changed(by, &name(state, install_id), (was.watch, was.drive), (false, false), why);
    }
    devices_changed(state);
}

/// What is done about computers with a list as time passes. One the account revoked loses its list. One with a view
/// open is asked about again before the last answer is too old to count, and its views close on a definite "not mine".
/// A computer that is only switched off or signed out is not listed either, so that alone ends no list.
pub(crate) async fn keep(state: &AppState) {
    let Some(wan) = identity(state) else { return };
    for grant in wan.lan_grants_list().unwrap_or_default() {
        let id = grant.install_id;
        let devices = wan.lan_grant_devices(&id).unwrap_or_default();
        if grant.watch && devices.iter().any(|d| state.viewer.has_feed(d)) {
            classify::renew(state, &id).await;
            if standing(state, &id) == Standing::NotMine {
                for device_id in &devices {
                    state.viewer.close_device_feeds(device_id);
                }
            }
        }
        if revoked(&wan, &id) {
            end_list(state, &id, "srv", "the account revoked it");
        }
    }
}

/// [`allowed_now`], after asking the gate what the install is (the account's directory, when its answer is stale).
pub(crate) async fn allowed(state: &AppState, install_id: &str) -> ComputerGrant {
    refresh(state, install_id).await;
    allowed_now(state, install_id)
}

/// How many computers this machine has no record of [`ask_about`] asks the account about in a minute: for one announcing
/// address, and in all.
const ANNOUNCED_PER_ADDRESS: u32 = 10;
const ANNOUNCED_IN_ALL: u32 = 20;
/// How many of [`ask_about`]'s questions are out at once.
static ASKING_OUT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

/// Whether one more computer announced at `address` may be asked about this minute; counts it when it may.
fn may_ask_announced(state: &AppState, address: &str) -> bool {
    let mut asks = state.viewer.announced_asks.lock();
    let now = std::time::Instant::now();
    if asks.0.is_none_or(|since| now.duration_since(since) >= std::time::Duration::from_secs(60)) {
        *asks = (Some(now), Default::default());
    }
    if asks.1.values().sum::<u32>() >= ANNOUNCED_IN_ALL {
        return false;
    }
    let count = asks.1.entry(address.to_string()).or_default();
    if *count >= ANNOUNCED_PER_ADDRESS {
        return false;
    }
    *count += 1;
    true
}

/// Ask, in the background, about those of the computers `seen` on the network (install id and address) that are mine or
/// not known either way: for Fleet's rows, which say which computers are mine. Without it a computer of my account that
/// was never paired is known as one only for a while after something else asked. A read of the Fleet does not wait; what
/// is learnt shows at the next one. A listing getting old is asked about again, so a row does not lose its mark between
/// two answers. Computers this machine has no record of are asked about only so often, and few questions are out at once.
pub(crate) fn ask_about(state: &AppState, seen: Vec<(String, String)>) -> tokio::task::JoinHandle<()> {
    let wan = identity(state);
    let pins = wan.as_ref().map(|wan| classify::pinned_installs(state, wan)).unwrap_or_default();
    let seen: std::collections::BTreeMap<String, String> = seen.into_iter().filter(|(id, _)| !id.is_empty()).collect();
    let mut ids = Vec::new();
    for (id, address) in seen {
        if standing(state, &id) == Standing::NotMine {
            continue;
        }
        let free = classify::answer_kept(&id) || wan.as_ref().is_some_and(|wan| classify::recorded(wan, &pins, &id));
        if free || may_ask_announced(state, &address) {
            ids.push(id);
        }
    }
    let asked = ids.into_iter().map(|id| {
        let state = state.clone();
        async move {
            let _one = ASKING_OUT.acquire().await;
            classify::renew(&state, &id).await
        }
    });
    tokio::spawn(futures_util::FutureExt::map(futures_util::future::join_all(asked), |_| ()))
}

/// Bring what is known of `install_id` up to date. The gate keeps the directory's answer for ten minutes, so this
/// asks no more often than that.
pub(crate) async fn refresh(state: &AppState, install_id: &str) {
    let _ = classify::classify(state, install_id).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::wan_identity::pairings::{Made, Pairing};

    #[tokio::test]
    async fn an_account_computer_counts_for_ten_minutes_after_the_directory_listed_it_and_another_persons_never() {
        let state = crate::server::tests::test_state();
        // The identity store the lists are kept in.
        let _ = crate::server::lan_gate::test_support::peer_id(&state);
        let wan = identity(&state).unwrap();
        let ticked = |id: &str| wan.lan_grant_set(id, true, false, 1).unwrap();
        ticked("list-account-computer");
        assert!(!allowed_now(&state, "list-account-computer").watch, "never listed");
        classify::seed_listing_age_for_test("list-account-computer", 590);
        assert!(allowed_now(&state, "list-account-computer").watch);
        classify::seed_listing_age_for_test("list-account-computer", 610);
        assert!(!allowed_now(&state, "list-account-computer").watch, "the directory has not said so lately");

        ticked("list-persons-computer");
        wan.lan_pairing_put(&Pairing { install_id: "list-persons-computer".into(), public_key: String::new(), host_hint: "theirs".into(), person_id: "loc:them".into(), person_name: "Them".into(), nickname: "theirs".into(), relation: Relation::Other, made: Made::Hand, paired_at: 1, last_seen_at: 1, seal: String::new() }).unwrap();
        assert!(!allowed_now(&state, "list-persons-computer").watch, "whatever a stored list says");
    }

    use crate::backend::storage::viewer_devices::DeviceKind;
    use crate::server::lan_gate::classify::Dir;

    #[tokio::test]
    async fn the_first_read_of_the_fleet_does_not_wait_for_the_account_and_the_next_one_knows() {
        let state = crate::server::tests::test_state();
        let _ = crate::server::lan_gate::test_support::peer_id(&state);
        classify::directory_says_for_test("fleet-account-computer", Dir::Live);
        classify::directory_says_for_test("fleet-stranger", Dir::NotLive);
        let seen = || {
            ["fleet-account-computer", "fleet-stranger", ""].map(|id| (id.to_string(), "192.0.2.7".to_string())).to_vec()
        };
        // As after a restart: nothing has been asked yet, and asking does not hold the read up.
        let asking = ask_about(&state, seen());
        assert_eq!(standing(&state, "fleet-account-computer"), Standing::Unknown);
        asking.await.unwrap();
        assert_eq!(standing(&state, "fleet-account-computer"), Standing::Mine);
        assert_eq!(standing(&state, "fleet-stranger"), Standing::NotMine);
        // A listing getting old is asked about again while it still counts.
        classify::seed_listing_age_for_test("fleet-account-computer", 500);
        ask_about(&state, seen()).await.unwrap();
        assert!(classify::listing_age_for_test("fleet-account-computer").is_some_and(|age| age < 60));
    }

    #[tokio::test]
    async fn computers_with_no_record_are_asked_about_only_so_often_and_a_real_one_is_still_marked() {
        let state = crate::server::tests::test_state();
        let _ = crate::server::lan_gate::test_support::peer_id(&state);
        let at = |id: &str, address: &str| (id.to_string(), address.to_string());
        let mut seen: Vec<(String, String)> = (0..40).map(|n| at(&format!("announced-unknown-{n}"), "192.0.2.66")).collect();
        for (id, _) in &seen {
            classify::directory_says_for_test(id, Dir::NotLive);
        }
        let unknown: Vec<String> = seen.iter().map(|(id, _)| id.clone()).collect();
        let asked = || unknown.iter().filter(|id| standing(&state, id) == Standing::NotMine).count();
        // A new one of mine at its own address, and one the account listed before, at the busy address.
        classify::directory_says_for_test("announced-new-computer", Dir::Live);
        classify::directory_says_for_test("announced-listed-before", Dir::Live);
        identity(&state).unwrap().lan_live_seen("announced-listed-before", agentmux_common::time::now_secs()).unwrap();
        seen.push(at("announced-new-computer", "192.0.2.7"));
        seen.push(at("announced-listed-before", "192.0.2.66"));
        ask_about(&state, seen.clone()).await.unwrap();
        assert_eq!(asked(), 10, "one address is asked about only so often");
        assert_eq!(standing(&state, "announced-new-computer"), Standing::Mine);
        assert_eq!(standing(&state, "announced-listed-before"), Standing::Mine);
        ask_about(&state, seen).await.unwrap();
        assert_eq!(asked(), 10, "and no more at the next read");
    }

    #[tokio::test]
    async fn a_tick_comes_off_while_the_computer_cannot_be_shown_to_be_mine_and_none_goes_on() {
        let state = crate::server::tests::test_state();
        let _ = crate::server::lan_gate::test_support::peer_id(&state);
        // The account can't be asked, and the account does not list it.
        for (id, said) in [("untick-unreachable-computer", Dir::Unknown), ("untick-unlisted-computer", Dir::NotLive)] {
            classify::directory_says_for_test(id, said);
            identity(&state).unwrap().lan_grant_set(id, true, true, 1).unwrap();
            let set = |watch: bool, drive: bool| {
                let cmd = crate::backend::rpc_types::CommandLanComputersSetData { install_id: id.to_string(), watch, drive };
                let state = state.clone();
                async move { crate::server::app_api::lan_computers::set_impl(&state, &cmd).await }
            };
            assert!(!set(true, false).await.expect("Drive comes off").drive, "{id}");
            assert!(set(true, true).await.is_err(), "{id}: Drive does not go back on");
            assert!(!set(false, false).await.expect("Watch comes off").watch, "{id}");
            assert!(set(true, false).await.is_err(), "{id}: Watch does not go back on");
        }
    }

    /// An account computer that is ticked, last listed `age` seconds ago, with a view open.
    fn watching(id: &str, age: i64) -> (AppState, crate::backend::viewer::FeedLease) {
        let state = crate::server::tests::test_state();
        let _ = crate::server::lan_gate::test_support::peer_id(&state);
        let wan = identity(&state).unwrap();
        wan.lan_grant_set(id, true, false, 1).unwrap();
        let device = format!("{id}-device");
        wan.lan_grant_device_add(&device, id).unwrap();
        state.mstore.viewer_device_insert_kind(&device, &device, "laptop", "", 1, DeviceKind::Computer).unwrap();
        classify::seed_listing_age_for_test(id, age);
        let lease = state.viewer.open_feed(&device, None).unwrap();
        (state, lease)
    }

    #[tokio::test]
    async fn an_open_view_is_asked_about_before_its_listing_runs_out_and_goes_on_while_the_answers_are_good() {
        let id = "keep-good-answers";
        let (state, lease) = watching(id, 590);
        classify::directory_says_for_test(id, Dir::Live);
        keep(&state).await;
        assert!(classify::listing_age_for_test(id).unwrap() < 60, "good for another ten minutes");
        assert!(!lease.token.is_cancelled());
        assert!(allowed_now(&state, id).watch);
    }

    #[tokio::test]
    async fn a_definite_not_listed_closes_the_view_at_once_and_keeps_the_ticks() {
        let id = "keep-not-listed";
        let (state, lease) = watching(id, 500);
        classify::directory_says_for_test(id, Dir::NotLive);
        keep(&state).await;
        assert!(lease.token.is_cancelled());
        assert!(!allowed_now(&state, id).watch);
        // Switched off and signed out read the same, so this alone ends no list.
        assert!(identity(&state).unwrap().lan_grant_get(id).unwrap().watch);
    }

    #[tokio::test]
    async fn a_directory_that_cannot_be_reached_leaves_the_view_its_ten_minutes() {
        let id = "keep-unreachable";
        let (state, lease) = watching(id, 590);
        classify::directory_says_for_test(id, Dir::Unknown);
        keep(&state).await;
        assert!(!lease.token.is_cancelled());
        assert!(allowed_now(&state, id).watch, "still within the ten minutes");
        classify::seed_listing_age_for_test(id, 610);
        assert!(!allowed_now(&state, id).watch, "and no longer");
    }

    #[tokio::test]
    async fn a_revoked_computer_loses_its_list_its_device_and_its_view() {
        let id = "keep-revoked";
        let (state, lease) = watching(id, 500);
        classify::directory_says_for_test(id, Dir::Revoked);
        keep(&state).await;
        assert!(lease.token.is_cancelled());
        assert!(!identity(&state).unwrap().lan_grant_get(id).unwrap().watch);
        assert!(state.mstore.viewer_device_list().unwrap().is_empty());
    }

    #[tokio::test]
    async fn can_drive_answers_what_was_stored_not_what_was_asked() {
        let id = "drive-without-watch";
        let (state, _lease) = watching(id, 10);
        identity(&state).unwrap().lan_grant_set(id, false, false, 2).unwrap();
        let answered = crate::server::app_api::viewer::can_send_impl(&state, &format!("{id}-device"), true).unwrap();
        assert!(!answered.can_send, "Drive is kept only with Watch");
    }

    #[tokio::test]
    async fn a_change_of_a_list_writes_an_audit_row_that_says_what_from_and_to() {
        let state = crate::server::tests::test_state();
        let _ = crate::server::lan_gate::test_support::peer_id(&state);
        let id = "audit-a1b2c3d4";
        change(&state, id, true, false, "operator", "set by the person at this computer").unwrap();
        change(&state, id, true, false, "operator", "set by the person at this computer").unwrap();
        let rows: Vec<String> = crate::backend::reactive::get_global_handler()
            .get_audit_log(2000)
            .into_iter()
            .filter(|e| e.outcome.as_deref() == Some("viewer.list") && e.source_agent.as_deref() == Some("operator"))
            .filter_map(|e| e.reason)
            .filter(|r| r.starts_with("audi t-a1;"))
            .collect();
        assert_eq!(rows, ["audi t-a1; Watch off, Drive off -> Watch on, Drive off; set by the person at this computer"], "one row, for the change only");
    }
}
