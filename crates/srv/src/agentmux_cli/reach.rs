// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who can reach this computer, in the words `agentmux status` and `agentmux setup` use. A headless server joins the local
//! network and the relay as the desktop app does, with the same settings, so the person is told plainly: on the local network
//! or not, through the relay or not, and whether this computer is listed among their devices (presence).
//!
//! Read from the settings file and the environment this command runs in (the server was started from the same place), not
//! from the running server. This command is a thin one and does not link the server's code, so the presence rule is written out
//! again here; `reach_rule_tests.rs` (in the server's tests) holds it to `wan_presence::policy`.

use std::path::Path;

use serde_json::{json, Map, Value};

/// Turns the cloud subscriber (the relay link) off. Present at all counts, as it does in the server.
const RELAY_OFF_ENV: &str = "AGENTMUX_DISABLE_CLOUD_SUBSCRIBER";

/// `network:lan_discovery`: off until the person turns it on.
const LAN_SETTING: &str = "network:lan_discovery";

#[derive(Debug, PartialEq, Eq)]
pub struct Reach {
    /// Other AgentMux computers on the local network can find this one.
    pub lan: bool,
    /// This computer takes part in the relay: other devices of the account reach it through it.
    pub relay: bool,
    /// Why this computer is not listed among the account's devices; `None` when it is.
    pub presence_off: Option<Off>,
}

/// Why this computer is not listed among the account's devices (`PresenceOffReason` in the server, less the unused `Headless`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Off {
    Setting,
    DevBuild,
    IsolatedHome,
    TestHarness,
}

impl Off {
    /// The name the server's `PresenceOffReason` serializes to.
    pub fn name(self) -> &'static str {
        match self {
            Off::Setting => "setting",
            Off::DevBuild => "dev_build",
            Off::IsolatedHome => "isolated_home",
            Off::TestHarness => "test_harness",
        }
    }
}

/// What the settings and the environment say, for the channel `channel`. A settings file that cannot be read says nothing: the
/// defaults, as the server does with one it cannot read.
pub fn read(channel: &str, settings: &Path, var: impl Fn(&str) -> Option<String>) -> Reach {
    let values = agentmux_common::settings_file::read(settings).ok().flatten().map(|l| l.values).unwrap_or_default();
    from_parts(channel, &values, var)
}

/// `wan_presence::policy`'s rule: the setting off always wins; `AGENTMUX_PUBLISH_PRESENCE=1` overrides the install's own default
/// (a test harness, an isolated home, a development build).
pub(crate) fn from_parts(channel: &str, settings: &Map<String, Value>, var: impl Fn(&str) -> Option<String>) -> Reach {
    let setting_on = settings.get("cloud:publishpresence").and_then(Value::as_bool).unwrap_or(true);
    let present = |name: &str| var(name).is_some();
    let presence_off = if !setting_on {
        Some(Off::Setting)
    } else if var("AGENTMUX_PUBLISH_PRESENCE").as_deref() == Some("1") {
        None
    } else if present("AGENTMUX_TEST_HARNESS") || present(RELAY_OFF_ENV) {
        Some(Off::TestHarness)
    } else if var("AGENTMUX_HOME_OVERRIDE").is_some_and(|v| !v.is_empty()) {
        Some(Off::IsolatedHome)
    } else if channel.starts_with("dev-") {
        Some(Off::DevBuild)
    } else {
        None
    };
    Reach {
        lan: settings.get(LAN_SETTING).and_then(Value::as_bool).unwrap_or(false),
        relay: !present(RELAY_OFF_ENV),
        presence_off,
    }
}

/// The lines `status` and `setup` print. `settings` is the file that holds the choices, named where one can be changed.
pub fn lines(r: &Reach, settings: &Path) -> Vec<String> {
    let lan = if r.lan {
        "local network: yes. Other AgentMux computers here can find this one (they still need your approval to pair)".to_string()
    } else {
        format!("local network: no. To let other AgentMux computers here find it, turn on `{LAN_SETTING}` in {}", settings.display())
    };
    let relay = if r.relay {
        "relay: yes, once an AgentMux account is connected. Your other devices on that account can then reach this computer".to_string()
    } else {
        format!("relay: no, because {RELAY_OFF_ENV} is set")
    };
    let presence = match &r.presence_off {
        None => "listed among your devices: yes, once an AgentMux account is connected (the setting `cloud:publishpresence` turns it off)".to_string(),
        Some(why) => format!("listed among your devices: no, because {}", why_off(why)),
    };
    vec![lan, relay, presence]
}

fn why_off(why: &Off) -> &'static str {
    match why {
        Off::Setting => "the setting `cloud:publishpresence` is off",
        Off::DevBuild => "this is a development build",
        Off::IsolatedHome => "this server runs on a folder of its own (`--home`), which is kept out of the list",
        Off::TestHarness => "a test setting is on (AGENTMUX_TEST_HARNESS or AGENTMUX_DISABLE_CLOUD_SUBSCRIBER)",
    }
}

/// `status --json`'s `reach` object.
pub fn json(r: &Reach) -> Value {
    json!({
        "lan": r.lan,
        "relay": r.relay,
        "presence": r.presence_off.is_none(),
        "presence_off_reason": r.presence_off.map(Off::name),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn a_fresh_install_is_off_the_local_network_on_the_relay_and_listed() {
        let r = from_parts("stable", &map(json!({})), env(&[]));
        assert_eq!(r, Reach { lan: false, relay: true, presence_off: None });
    }

    #[test]
    fn the_choices_are_read() {
        let r = from_parts("stable", &map(json!({ "network:lan_discovery": true, "cloud:publishpresence": false })), env(&[]));
        assert!(r.lan);
        assert_eq!(r.presence_off, Some(Off::Setting));
        let r = from_parts("stable", &map(json!({})), env(&[("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER", "1")]));
        assert!(!r.relay);
    }

    #[test]
    fn a_home_of_its_own_is_not_listed_unless_forced() {
        let r = from_parts("stable", &map(json!({})), env(&[("AGENTMUX_HOME_OVERRIDE", "/tmp/h")]));
        assert_eq!(r.presence_off, Some(Off::IsolatedHome));
        let r = from_parts("stable", &map(json!({})), env(&[("AGENTMUX_HOME_OVERRIDE", "/tmp/h"), ("AGENTMUX_PUBLISH_PRESENCE", "1")]));
        assert_eq!(r.presence_off, None);
    }

    #[test]
    fn every_line_says_yes_or_no_plainly() {
        let file = Path::new("/x/settings.json");
        let all_on = lines(&Reach { lan: true, relay: true, presence_off: None }, file);
        assert!(all_on.iter().all(|l| l.contains(": yes")), "{all_on:?}");
        let all_off = lines(&Reach { lan: false, relay: false, presence_off: Some(Off::Setting) }, file);
        assert!(all_off.iter().all(|l| l.contains(": no")), "{all_off:?}");
        assert!(all_off[0].contains("/x/settings.json"), "the file to change is named: {all_off:?}");
    }

    #[test]
    fn the_lines_that_need_an_account_say_so() {
        // With no account connected the server publishes nothing, and the relay carries nothing: a plain "yes" would
        // tell a fresh install that device discovery already works.
        let on = lines(&Reach { lan: true, relay: true, presence_off: None }, Path::new("/x/settings.json"));
        assert!(on[1].contains("once an AgentMux account is connected"), "{on:?}");
        assert!(on[2].contains("once an AgentMux account is connected"), "{on:?}");
    }

    #[test]
    fn the_json_names_the_reason() {
        let j = json(&Reach { lan: false, relay: true, presence_off: Some(Off::IsolatedHome) });
        assert_eq!(j, serde_json::json!({ "lan": false, "relay": true, "presence": false, "presence_off_reason": "isolated_home" }));
    }
}
