// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Sending a Jekt v2 service envelope from a signer this install is configured with (part 4): a script the person runs, such as
//! a build hook, notifies an agent here without building the envelope by hand.
//!
//! The signers are `jekt_service_signers.json` in the AgentMux root, written by the person:
//! `{ "signers": [ { "name": "ci", "key_file": "ci.key" } ] }`. A key file holds one line, the service's 32-byte signing seed as
//! unpadded base64url. A relative path is read from the AgentMux root. Only srv reads the file and the key; the service's name
//! must also be in this install's registry (`backend::jekt_services`), which decides whether the notice is accepted, for which
//! kinds and recipients, and at which tier. A name with no signer, or no registry entry, sends nothing.

use ed25519_dalek::SigningKey;
use jekt_core::envelope::{self, Envelope, Recipient, Reply, Sender, Tier};
use jekt_core::keys;
use serde_json::Value;
use std::path::Path;

use super::jekt_v2::PREFIX;

pub use jekt_core::envelope::Kind;
pub use jekt_core::keys::b64url;

/// The file name of the signers, in the AgentMux root.
pub const FILE: &str = "jekt_service_signers.json";

/// The kinds a service notice may be: what a service says about the world, never work or a question for the agent.
pub const KINDS: [&str; 3] = ["info", "status", "result"];

/// A configured signer: the service's name and the key it signs with.
pub struct Signer {
    pub name: String,
    seed: [u8; 32],
}

impl std::fmt::Debug for Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signer").field("name", &self.name).finish_non_exhaustive()
    }
}

impl Signer {
    /// A signer for `name` with the key made from `seed`.
    pub fn new(name: &str, seed: [u8; 32]) -> Signer {
        Signer { name: name.to_string(), seed }
    }

    /// The public key a registry entry lists for this signer.
    pub fn verifying_key(&self) -> ed25519_dalek::VerifyingKey {
        SigningKey::from_bytes(&self.seed).verifying_key()
    }

    /// The public key, as the registry lists it (unpadded base64url).
    pub fn public_key(&self) -> String {
        super::jekt_services::public_key_of(&self.seed)
    }
}

/// The AgentMux root the signers file and relative key files are read from.
pub fn root() -> Option<std::path::PathBuf> {
    crate::srv_info::agentmux_root()
}

/// The signer named `name` in the signers file of `root`. The sentence says what is wrong, never what a key file holds.
pub fn load(root: &Path, name: &str) -> Result<Signer, String> {
    let text = std::fs::read_to_string(root.join(FILE)).map_err(|_| format!("there is no {FILE} in the AgentMux root, so no service can send from here"))?;
    let doc: Value = serde_json::from_str(&text).map_err(|_| format!("{FILE} is not valid JSON"))?;
    let entry = doc
        .get("signers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|s| s.get("name").and_then(Value::as_str) == Some(name))
        .ok_or_else(|| format!("{FILE} has no signer named {name}"))?;
    let file = entry.get("key_file").and_then(Value::as_str).filter(|f| !f.is_empty()).ok_or_else(|| format!("the signer {name} names no key_file"))?;
    let key_text = std::fs::read_to_string(root.join(file)).map_err(|_| format!("the key file of the signer {name} can't be read"))?;
    let seed: [u8; 32] = keys::b64url_decode(key_text.trim())
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| format!("the key file of the signer {name} is not one line of base64url holding a 32-byte key"))?;
    Ok(Signer::new(name, seed))
}

/// What a service says, and to whom.
#[derive(Debug, Clone, Copy)]
pub struct Notice<'a> {
    pub to: &'a str,
    pub kind: &'a str,
    pub text: &'a str,
    /// The service declares the notice `sensitive`, so the receiving agent stops for its person (a service can only make its
    /// notice more careful than its registry entry allows, never less).
    pub sensitive: bool,
    /// Seconds from now after which it must not be delivered.
    pub expires_in: Option<u64>,
}

/// The envelope for `notice`, signed by `signer` and carried as text (`PREFIX` and the signed envelope on one line). `instance` is
/// the id of the install the service runs on, `msgid` the message's id and `now` the time it is made. The sentence says why it
/// could not be made.
pub fn make(signer: &Signer, notice: &Notice<'_>, msgid: &str, instance: &str, now: i64) -> Result<String, String> {
    let kind = match notice.kind {
        "info" => Kind::Info,
        "status" => Kind::Status,
        "result" => Kind::Result,
        other => return Err(format!("a service notice is one of {}, not {other:?}", KINDS.join(", "))),
    };
    let key = SigningKey::from_bytes(&signer.seed);
    let from = Sender { agent: signer.name.clone(), key: keys::key_id(&key.verifying_key().to_bytes()), instance: instance.to_string() };
    let mut env = Envelope::new(msgid, from, Recipient { agent: notice.to.to_string(), instance: None }, now, kind, notice.text);
    env.reply = Reply::Never;
    env.service = Some(signer.name.clone());
    env.crit = Some(vec!["service".to_string()]);
    if notice.sensitive {
        env.tier = Tier::Sensitive;
    }
    if let Some(secs) = notice.expires_in {
        let secs = i64::try_from(secs).ok().filter(|s| (1..=jekt_core::MAX_EXPIRY_SECS).contains(s)).ok_or_else(|| format!("expires_in is 1 to {} seconds", jekt_core::MAX_EXPIRY_SECS))?;
        env.expires = Some(now + secs);
    }
    let signed = envelope::sign(&env, &key).map_err(|_| "the notice could not be signed: its words or recipient are outside what an envelope holds".to_string())?;
    let line = serde_json::to_string(&signed.to_value()).map_err(|e| e.to_string())?;
    if line.len() > jekt_core::MAX_WIRE_BYTES {
        return Err("the notice is too long for an envelope".to_string());
    }
    Ok(format!("{PREFIX}{line}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::jekt_services::Services;
    use crate::backend::jekt_v2::{open_with, Expect, Inbound};
    use jekt_core::service::Entry;
    use jekt_core::Refusal;

    const NOW: i64 = 1_796_000_000;
    const ID: &str = "svc-send-0001";
    const INSTANCE: &str = "abcdefghijklmnopqrstuvwxyz";

    fn signer() -> Signer {
        Signer::new("ci", [7; 32])
    }

    fn notice<'a>() -> Notice<'a> {
        Notice { to: "parlo", kind: "status", text: "the build passed", sensitive: false, expires_in: None }
    }

    fn registry(kinds: Vec<Kind>, to: &str) -> Services {
        Services(vec![Entry {
            name: "ci".into(),
            keys: vec![SigningKey::from_bytes(&[7; 32]).verifying_key()],
            kinds,
            max_tier: Tier::Info,
            to: vec![to.into()],
        }])
    }

    fn opened(text: &str, registry: &Services) -> Inbound {
        let expect = Expect { msgid: ID, source: "ci", target: "parlo", key: None, now: NOW + 2, window_secs: 600, quote_tie: None, seal_secret: None };
        open_with(text, &expect, registry)
    }

    #[test]
    fn a_notice_made_by_a_signer_opens_as_that_service_for_a_registry_that_lists_it() {
        let text = make(&signer(), &notice(), ID, INSTANCE, NOW).unwrap();
        assert!(text.starts_with(PREFIX) && !text.contains('\n'));
        let Inbound::V2 { text, delivery } = opened(&text, &registry(vec![Kind::Status], "*")) else { panic!("opens") };
        assert_eq!((text.as_str(), delivery.kind, delivery.reply), ("the build passed", "status", "none"));
        let admitted = delivery.service.expect("admitted as a service");
        assert_eq!((admitted.name.as_str(), admitted.tier), ("ci", Tier::Info));
        assert_eq!(signer().public_key(), crate::backend::jekt_services::public_key_of(&[7; 32]));
    }

    #[test]
    fn the_registry_decides_a_signer_with_no_entry_is_not_certified_and_a_kind_or_recipient_it_does_not_allow_is_not_permitted() {
        let text = make(&signer(), &notice(), ID, INSTANCE, NOW).unwrap();
        assert!(matches!(opened(&text, &Services(Vec::new())), Inbound::Refused(Refusal::NotCertified)), "a signer the registry does not hold");
        assert!(matches!(opened(&text, &registry(vec![Kind::Info], "*")), Inbound::Refused(Refusal::NotPermitted)), "a kind the entry does not allow");
        assert!(matches!(opened(&text, &registry(vec![Kind::Status], "someone-else")), Inbound::Refused(Refusal::NotPermitted)), "a recipient it does not allow");
        let mut other_key = registry(vec![Kind::Status], "*");
        other_key.0[0].keys = vec![SigningKey::from_bytes(&[9; 32]).verifying_key()];
        assert!(matches!(opened(&text, &other_key), Inbound::Refused(Refusal::NotCertified)), "a key the entry does not list");
    }

    #[test]
    fn a_notice_can_declare_itself_sensitive_and_expire_and_nothing_else_can_be_asked_of_it() {
        let careful = Notice { sensitive: true, expires_in: Some(600), ..notice() };
        let text = make(&signer(), &careful, ID, INSTANCE, NOW).unwrap();
        let Inbound::V2 { delivery, .. } = opened(&text, &registry(vec![Kind::Status], "*")) else { panic!("opens") };
        assert_eq!((delivery.service.unwrap().tier, delivery.expires), (Tier::Sensitive, Some(NOW + 600)));
        for kind in ["work", "question", "urgent", ""] {
            let err = make(&signer(), &Notice { kind, ..notice() }, ID, INSTANCE, NOW).unwrap_err();
            assert!(err.contains("info, status, result"), "{kind}: {err}");
        }
        for secs in [0, jekt_core::MAX_EXPIRY_SECS as u64 + 1, u64::MAX] {
            assert!(make(&signer(), &Notice { expires_in: Some(secs), ..notice() }, ID, INSTANCE, NOW).is_err(), "{secs}");
        }
        assert!(make(&signer(), &notice(), "short", INSTANCE, NOW).is_err(), "an id outside the envelope's bounds");
    }

    #[test]
    fn a_signer_is_read_from_the_signers_file_and_its_key_file_and_a_bad_one_says_what_is_wrong_without_the_key() {
        let dir = std::env::temp_dir().join(format!("amx-signers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let seed_text = keys::b64url(&[7; 32]);
        std::fs::write(dir.join("ci.key"), format!("{seed_text}\n")).unwrap();
        std::fs::write(dir.join("short.key"), "AAAA").unwrap();
        std::fs::write(
            dir.join(FILE),
            r#"{"signers":[{"name":"ci","key_file":"ci.key"},{"name":"short","key_file":"short.key"},{"name":"nofile","key_file":"missing.key"},{"name":"nokey"}]}"#,
        )
        .unwrap();
        assert_eq!(load(&dir, "ci").unwrap().public_key(), signer().public_key());
        for (name, says) in [("other", "no signer named other"), ("short", "32-byte key"), ("nofile", "can't be read"), ("nokey", "names no key_file")] {
            let err = load(&dir, name).unwrap_err();
            assert!(err.contains(says) && !err.contains(&seed_text), "{name}: {err}");
        }
        assert!(load(&dir.join("nowhere"), "ci").unwrap_err().contains("no service can send from here"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
