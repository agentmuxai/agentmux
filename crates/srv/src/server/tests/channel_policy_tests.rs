// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const DESKTOP: Mode = Mode { dev_open: false, headless: false, external_host: false, local_sign_in: false };
const DEV: Mode = Mode { dev_open: true, ..DESKTOP };
const HEADLESS_ALONE: Mode = Mode { headless: true, ..DESKTOP };
const HEADLESS_SIGNED_IN: Mode = Mode { headless: true, local_sign_in: true, ..DESKTOP };
const HEADLESS_WITH_HOST: Mode = Mode { headless: true, external_host: true, ..DESKTOP };

fn refused(credential: Option<Credential>, mode: Mode, service: &str, method: &str) -> bool {
    refuse_service_call(credential, mode, service, method).is_some()
}

#[test]
fn the_instance_key_does_not_open_the_socket_of_a_desktop_srv() {
    assert!(!socket_admits_instance_key(DESKTOP, false));
    assert!(!socket_admits_instance_key(DESKTOP, true), "a host's proof header means nothing to a desktop srv");
}

#[test]
fn a_dev_build_started_open_keeps_admitting_the_instance_key() {
    assert!(socket_admits_instance_key(DEV, false));
    assert!(!refused(Some(Credential::Instance), DEV, "window", "SetWindowOpacity"));
}

#[test]
fn a_release_build_refuses_the_key_on_both_channels_even_with_the_dev_switch_given() {
    // The binary on disk is an installed one, started with the dev switch on.
    let release = Mode { dev_open: crate::server::dispatch_guard::dev_open_for(false, Some("1")), ..DESKTOP };
    assert!(!release.dev_open);
    assert!(!socket_admits_instance_key(release, false));
    assert!(refused(Some(Credential::Instance), release, "window", "GetWindow"));
    // A source-tree build started that way keeps it, as the harnesses need.
    let dev = Mode { dev_open: crate::server::dispatch_guard::dev_open_for(true, Some("1")), ..DESKTOP };
    assert!(socket_admits_instance_key(dev, false));
}

#[test]
fn a_headless_srv_admits_the_key_only_for_its_registered_hosts_connection() {
    assert!(!socket_admits_instance_key(HEADLESS_ALONE, false), "no host and no sign-in: a sign-in or a paired host comes first");
    assert!(!socket_admits_instance_key(HEADLESS_ALONE, true), "a proof header with no registered host means nothing");
    assert!(!socket_admits_instance_key(HEADLESS_SIGNED_IN, false), "a browser that can sign in has its session");
    assert!(!socket_admits_instance_key(HEADLESS_SIGNED_IN, true));
    assert!(socket_admits_instance_key(HEADLESS_WITH_HOST, true), "the registered host's connection carries its proof");
    assert!(!socket_admits_instance_key(HEADLESS_WITH_HOST, false), "another holder of the key does not");
}

#[test]
fn a_headless_srv_with_no_host_and_no_sign_in_gives_the_key_no_service_method_either() {
    for mode in [HEADLESS_ALONE, HEADLESS_SIGNED_IN, HEADLESS_WITH_HOST] {
        for (service, method) in [("window", "GetWindow"), ("object", "UpdateObject"), ("workspace", "DeleteWorkspace")] {
            assert!(refused(Some(Credential::Instance), mode, service, method), "{service}.{method}");
        }
        assert!(!refused(Some(Credential::Instance), mode, "host_ipc", "Register"), "a service that proves its caller is still reached");
    }
}

#[test]
fn the_window_credential_reaches_every_method_and_a_method_listed_nowhere_is_its_alone() {
    for (service, method) in [("window", "SetWindowOpacity"), ("object", "GetObject"), ("workspace", "CreateWorkspace"), ("new_service", "NewMethod")] {
        assert!(!refused(Some(Credential::Window), DESKTOP, service, method), "{service}.{method}");
    }
    for credential in [Credential::Instance, Credential::Host, Credential::Client] {
        assert!(refused(Some(credential), DESKTOP, "new_service", "NewMethod"), "{credential:?} is not admitted to a method no list names");
    }
}

#[test]
fn the_instance_key_reaches_only_the_services_that_prove_their_caller() {
    for (service, method) in [("window", "GetWindow"), ("window", "CreateWindow"), ("object", "UpdateObject"), ("client", "GetClientData"), ("workspace", "DeleteWorkspace")] {
        assert!(refused(Some(Credential::Instance), DESKTOP, service, method), "{service}.{method}");
    }
    for (service, method) in [("host_ipc", "Register"), ("credential", "StoreSecret")] {
        assert!(!refused(Some(Credential::Instance), DESKTOP, service, method), "{service}.{method} checks its own proof");
    }
}

#[test]
fn the_host_reaches_the_methods_it_calls_and_nothing_else() {
    for (service, method) in HOST_METHODS.iter().copied() {
        assert!(!refused(Some(Credential::Host), DESKTOP, service, method), "{service}.{method}");
    }
    assert!(!refused(Some(Credential::Host), DESKTOP, "host_ipc", "Register"));
    for (service, method) in [("window", "CreateWindow"), ("object", "UpdateObject"), ("object", "GetObject"), ("workspace", "DeleteWorkspace")] {
        assert!(refused(Some(Credential::Host), DESKTOP, service, method), "{service}.{method}");
    }
}

#[test]
fn the_launchers_client_credential_reaches_no_service_method() {
    assert!(refused(Some(Credential::Client), DESKTOP, "window", "GetWindow"));
    assert!(refused(Some(Credential::Client), DESKTOP, "host_ipc", "Register"));
}

#[test]
fn a_request_admitted_some_other_way_is_not_decided_here() {
    assert!(!refused(None, DESKTOP, "object", "UpdateObject"), "a person's session and the other grants keep their own checks");
}

#[test]
fn the_refusals_name_the_tools_to_use_instead() {
    for text in [SOCKET_REFUSED, SERVICE_REFUSED] {
        assert!(text.starts_with("FORBIDDEN"), "{text}");
        assert!(text.contains("MuxAPI tools"), "{text}");
    }
}

#[test]
fn a_source_refused_again_and_again_is_recorded_once_a_minute_with_the_count() {
    let mut counts = RefusalCounts::default();
    let start = Instant::now();
    assert_eq!(counts.note("k", start), Some(1), "the first is recorded at once");
    for second in 1..30 {
        assert_eq!(counts.note("k", start + Duration::from_secs(second)), None, "counted, not recorded");
    }
    assert_eq!(counts.note("k", start + Duration::from_secs(61)), Some(30), "29 counted, plus this one");
    assert_eq!(counts.note("k", start + Duration::from_secs(62)), None);
}

#[test]
fn another_source_or_reason_has_its_own_record() {
    let mut counts = RefusalCounts::default();
    let now = Instant::now();
    assert_eq!(counts.note("instance-key|/ws", now), Some(1));
    assert_eq!(counts.note("instance-key|/agentmux/service", now), Some(1));
    assert_eq!(counts.note("instance-key|/ws", now), None);
}

#[test]
fn the_record_of_what_was_refused_is_bounded() {
    let mut counts = RefusalCounts::default();
    let start = Instant::now();
    for n in 0..500 {
        counts.note(&format!("source-{n}"), start + Duration::from_secs(120 * n));
    }
    assert!(counts.seen.len() <= 65, "{}", counts.seen.len());
}
