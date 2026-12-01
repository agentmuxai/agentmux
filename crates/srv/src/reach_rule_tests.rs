// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux status` tells the person whether this computer is listed among their devices, by its own copy of the presence
//! rule (the command does not link the server). This holds the copy to `wan_presence::policy` over every combination of the
//! things the rule reads.

use serde_json::{json, Map, Value};

use crate::reach_cli::from_parts;

fn settings(publish: Option<bool>) -> Map<String, Value> {
    match publish {
        Some(b) => json!({ "cloud:publishpresence": b }).as_object().cloned().unwrap(),
        None => Map::new(),
    }
}

#[test]
fn the_status_command_reads_the_presence_rule_as_the_server_does() {
    let mut cases = 0;
    for channel in ["stable", "dev-abc"] {
        for publish in [None, Some(true), Some(false)] {
            for home in [None, Some(""), Some("/tmp/h")] {
                for harness in [None, Some("1")] {
                    for no_relay in [None, Some("")] {
                        for force in [None, Some("1"), Some("true")] {
                            let vars: Vec<(&str, &str)> = [
                                ("AGENTMUX_HOME_OVERRIDE", home),
                                ("AGENTMUX_TEST_HARNESS", harness),
                                ("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER", no_relay),
                                ("AGENTMUX_PUBLISH_PRESENCE", force),
                            ]
                            .into_iter()
                            .filter_map(|(k, v)| v.map(|v| (k, v)))
                            .collect();
                            let var = |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
                            let map = settings(publish);
                            let server = agentmux_srv_core::muxbus::wan_presence::policy::off_reason_from(channel.to_string(), var, &map);
                            let command = from_parts(channel, &map, var).presence_off;
                            assert_eq!(
                                server.map(|r| serde_json::to_value(r).unwrap()),
                                command.map(|r| Value::String(r.name().to_string())),
                                "{channel} {publish:?} {vars:?}"
                            );
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 2 * 3 * 3 * 2 * 2 * 3);
}
