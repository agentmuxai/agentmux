// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `container_drift` against a stand-in runtime that answers as Docker or as Podman does.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::backend::container::image::DEFAULT_AGENT_IMAGE;
use crate::backend::container::runtime::Endpoint;
use crate::backend::container::{ContainerManager, ContainerMountSpec};

const ID: &str = "5f3c9a1e7b2d4c60a8f1e2d3c4b5a6978877665544332211ffeeddccbbaa0099";
const REASON: Option<&str> = Some("NET_RAW not dropped");

/// Docker's inspect answer, which Podman gives too.
fn docker_says(cap_drop: Value, cap_add: Value, privileged: bool) -> Value {
    json!({ "Id": ID, "HostConfig": {
        "ExtraHosts": ["host.docker.internal:host-gateway"],
        "CapDrop": cap_drop, "CapAdd": cap_add, "Privileged": privileged,
    }})
}

/// Podman's own inspect answer (the parts read).
fn podman_says(bounding: Value, effective: Value) -> Value {
    json!({ "Id": ID, "BoundingCaps": bounding, "EffectiveCaps": effective })
}

/// Podman's sets for a container made as an agent's is: its default set, which has no `NET_RAW`.
fn without_net_raw() -> Value {
    json!(["CAP_CHOWN", "CAP_DAC_OVERRIDE", "CAP_NET_BIND_SERVICE", "CAP_SYS_CHROOT"])
}

fn with_net_raw() -> Value {
    json!(["CAP_CHOWN", "CAP_NET_BIND_SERVICE", "CAP_NET_RAW"])
}

/// How the stand-in takes one question to Podman's own inspect.
#[derive(Clone)]
enum Libpod {
    Says(String),
    /// What Docker answers, having no such path.
    NotFound,
    Status(u16),
    /// Half of the answer, then the connection closes.
    CutOff(String),
    /// The connection closes with no answer.
    Closed,
    /// No answer, the connection left open.
    Silent,
}

/// The drift `container_drift` finds against a runtime that answers `compat` to Docker's inspect and takes the questions
/// to Podman's as `script` says, one after another (the last one for any further), and the paths it asked for.
async fn drift_script(compat: Value, script: Vec<Libpod>, knows_where: bool) -> (Option<&'static str>, Vec<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = asked.clone();
    let server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let (seen, compat, script) = (seen.clone(), compat.to_string(), script.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    while let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..end]).into_owned();
                        buf.drain(..end + 4);
                        let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                        let libpod = path.contains("/libpod/");
                        let nth = {
                            let mut seen = seen.lock().unwrap();
                            seen.push(path);
                            seen.iter().filter(|p| p.contains("/libpod/")).count()
                        };
                        let answer = if libpod { script[(nth - 1).min(script.len() - 1)].clone() } else { Libpod::Says(compat.clone()) };
                        let (status, body, sent) = match answer {
                            Libpod::Says(body) => (200, body.clone(), body.len()),
                            Libpod::NotFound => (404, r#"{"message":"page not found"}"#.to_string(), usize::MAX),
                            Libpod::Status(status) => (status, "{}".to_string(), usize::MAX),
                            Libpod::CutOff(body) => (200, body.clone(), body.len() / 2),
                            Libpod::Closed => return,
                            Libpod::Silent => {
                                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                                return;
                            }
                        };
                        let head = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n", body.len());
                        let part = &body.as_bytes()[..sent.min(body.len())];
                        if sock.write_all(head.as_bytes()).await.is_err() || sock.write_all(part).await.is_err() || part.len() < body.len() {
                            return;
                        }
                    }
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
            });
        }
    });
    let docker = bollard::Docker::connect_with_http(&format!("http://{addr}"), 5, bollard::API_DEFAULT_VERSION).unwrap();
    let mut manager = ContainerManager::with_docker(docker, None);
    if knows_where {
        manager = manager.at(Endpoint::Tcp { host: addr, tls: false });
    }
    let found = manager.container_drift("agentmux-a1", DEFAULT_AGENT_IMAGE, &ContainerMountSpec::default(), true).await;
    server.abort();
    let paths = asked.lock().unwrap().clone();
    (found, paths)
}

/// [`drift_script`] with one answer to Podman's inspect (`None`: 404, as Docker answers it).
async fn drift(compat: Value, libpod: Option<String>, knows_where: bool) -> (Option<&'static str>, Vec<String>) {
    drift_script(compat, vec![libpod.map_or(Libpod::NotFound, Libpod::Says)], knows_where).await
}

/// What `script` comes to for a container Docker's answer lists no drop for, and how often Podman was asked.
async fn asks(script: Vec<Libpod>) -> (Option<&'static str>, usize) {
    let (found, paths) = drift_script(docker_says(json!([]), json!([]), false), script, true).await;
    (found, paths.iter().filter(|p| p.contains("/libpod/")).count())
}

#[tokio::test]
async fn a_question_that_fails_is_asked_again() {
    let good = podman_says(without_net_raw(), Value::Null).to_string();
    for first in [Libpod::CutOff(good.clone()), Libpod::Closed, Libpod::Status(500), Libpod::Says("not json".to_string()), Libpod::Silent] {
        assert_eq!(asks(vec![first, Libpod::Says(good.clone())]).await, (None, 2));
    }
    assert_eq!(asks(vec![Libpod::Closed, Libpod::CutOff(good.clone()), Libpod::Says(good.clone())]).await, (None, 3));
}

#[tokio::test]
async fn a_question_that_keeps_failing_is_given_up_after_three_and_counts_as_not_dropped() {
    let good = podman_says(without_net_raw(), Value::Null).to_string();
    for failing in [Libpod::CutOff(good.clone()), Libpod::Closed, Libpod::Status(500)] {
        assert_eq!(asks(vec![failing.clone(), failing.clone(), failing, Libpod::Says(good.clone())]).await, (REASON, 3));
    }
}

#[tokio::test]
async fn a_clear_answer_is_not_asked_again() {
    for clear in [
        Libpod::NotFound,
        Libpod::Says(podman_says(with_net_raw(), Value::Null).to_string()),
        Libpod::Says(podman_says(Value::Null, Value::Null).to_string()),
        Libpod::Says(json!({ "Id": ID }).to_string()),
    ] {
        assert_eq!(asks(vec![clear]).await, (REASON, 1));
    }
}

fn asked_podman(paths: &[String]) -> bool {
    paths.iter().any(|p| p.contains("/libpod/"))
}

#[tokio::test]
async fn a_container_docker_lists_the_drop_for_is_kept_and_nothing_more_is_asked() {
    for drop in [json!(["NET_RAW", "NET_ADMIN"]), json!(["CAP_NET_RAW"]), json!(["ALL"])] {
        let (found, paths) = drift(docker_says(drop.clone(), Value::Null, false), None, true).await;
        assert_eq!(found, None, "{drop}");
        assert!(!asked_podman(&paths), "{paths:?}");
    }
}

#[tokio::test]
async fn an_older_docker_container_is_recreated() {
    for drop in [Value::Null, json!([]), json!(["MKNOD"])] {
        let (found, _) = drift(docker_says(drop.clone(), Value::Null, false), None, true).await;
        assert_eq!(found, REASON, "{drop}");
    }
}

#[tokio::test]
async fn a_podman_container_that_never_had_net_raw_is_kept() {
    let libpod = podman_says(without_net_raw(), without_net_raw()).to_string();
    let (found, paths) = drift(docker_says(json!([]), json!([]), false), Some(libpod), true).await;
    assert_eq!(found, None);
    assert!(paths.iter().any(|p| p.ends_with(&format!("/libpod/containers/{ID}/json"))), "asked by id: {paths:?}");
}

/// An agent's container runs as a user other than root, and Podman states no effective set for such a container. The
/// bounding set is what limits it.
#[tokio::test]
async fn a_podman_container_run_as_a_user_is_judged_by_its_bounding_set() {
    let kept = podman_says(without_net_raw(), Value::Null).to_string();
    let (found, _) = drift(docker_says(json!([]), json!([]), false), Some(kept), true).await;
    assert_eq!(found, None);
    let holds = podman_says(with_net_raw(), Value::Null).to_string();
    let (found, _) = drift(docker_says(json!([]), json!([]), false), Some(holds), true).await;
    assert_eq!(found, REASON);
}

#[tokio::test]
async fn a_podman_container_that_holds_net_raw_in_either_set_is_recreated() {
    for (bounding, effective) in [
        (with_net_raw(), with_net_raw()),
        (with_net_raw(), without_net_raw()),
        (without_net_raw(), with_net_raw()),
        (json!(["ALL"]), without_net_raw()),
        (json!(["net_raw"]), without_net_raw()),
    ] {
        let libpod = podman_says(bounding.clone(), effective.clone()).to_string();
        let (found, _) = drift(docker_says(json!([]), json!([]), false), Some(libpod), true).await;
        assert_eq!(found, REASON, "bounding {bounding} effective {effective}");
    }
}

#[tokio::test]
async fn an_answer_that_does_not_prove_it_is_gone_counts_as_not_dropped() {
    let other = json!({ "Id": "0".repeat(64), "BoundingCaps": without_net_raw(), "EffectiveCaps": without_net_raw() });
    for libpod in [
        podman_says(Value::Null, without_net_raw()).to_string(),
        json!({ "Id": ID }).to_string(),
        other.to_string(),
        "not json".to_string(),
    ] {
        let (found, _) = drift(docker_says(json!([]), json!([]), false), Some(libpod.clone()), true).await;
        assert_eq!(found, REASON, "{libpod}");
    }
    let libpod = podman_says(without_net_raw(), without_net_raw()).to_string();
    let (found, _) = drift(docker_says(json!([]), json!([]), false), Some(libpod), false).await;
    assert_eq!(found, REASON, "nowhere to ask");
    let (found, _) = drift(json!({ "Id": ID }), None, true).await;
    assert!(found.is_some(), "no host config in the answer");
}

#[tokio::test]
async fn a_container_that_has_net_raw_back_or_is_privileged_is_recreated() {
    let libpod = podman_says(with_net_raw(), with_net_raw()).to_string();
    for (compat, why) in [
        (docker_says(json!(["ALL"]), json!(["NET_RAW"]), false), "added back after dropping all"),
        (docker_says(json!(["NET_RAW"]), json!(["CAP_NET_RAW"]), false), "added back"),
        (docker_says(json!(["NET_RAW"]), json!(["ALL"]), false), "all added"),
        (docker_says(json!(["NET_RAW"]), Value::Null, true), "privileged"),
    ] {
        let (found, _) = drift(compat, Some(libpod.clone()), true).await;
        assert_eq!(found, REASON, "{why}");
    }
}
