// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! WAN-tier service senders' pinned Ed25519 keys, and the two checks a receiver makes on a
//! `reagent_sig`: that it verifies against the pinned key, and that it was made by the trusted
//! production key (the only one that authorises a verified sender).
//!
//! The keys are pinned here rather than fetched: every AgentMux instance verifies these senders, so
//! the private half stays in the one signing service and only public keys ship. A development build
//! also holds the development key, so local traffic and messages from before the rotation still
//! verify; a release build does not (task #49102) and logs why when it refuses a signature.

use super::{signed_material, BASE64};
use base64::Engine as _;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};

/// The `key_id` of the development signing key [`reagent_public_key`] holds in development and
/// test builds only. A release build holds no key under this id: [`verify_reagent_jekt`] refuses a
/// signature under it, and says why in the log, so a dropped WAN jekt reads as a deliberate
/// refusal rather than as an unknown key.
const DEV_SIGNING_KEY_ID: &str = "reagent-v1-dev";

/// Pinned Ed25519 public keys for AgentMux's own WAN-tier service senders.
/// Keyed by `key_id` (carried alongside the signature in the wire format)
/// so a future key rotation can add a new entry without invalidating
/// verification of messages already in flight when signed under the old
/// key. The matching private key is never present in this repo — it is
/// the signing key held in AgentMux's private secret store, used only by
/// the signing service.
///
/// `reagent-v1-dev` was a placeholder minted during initial implementation
/// (its private half was generated in a local shell for wiring/testing
/// purposes and was treated as already-exposed from the moment it was
/// generated) — kept registered here, but the signing service no longer
/// signs under it, so no genuine production traffic uses it. Left in place only
/// so a message that happened to be signed under it before the rotation still
/// verifies in a development or test build, matching this map's whole "add,
/// don't replace" design. A release build does not compile the key in at all
/// (the arm below), so it refuses such a signature (task #49102).
///
/// `reagent-v1` (2026-08-14) is the real production key: generated so that
/// the private key was never printed, logged, or otherwise appeared in any
/// transcript — the private half is the signing key held in AgentMux's
/// private secret store, consistent with the exposure lesson
/// `reagent-v1-dev` was kept around specifically to document.
fn reagent_public_key(key_id: &str) -> Option<[u8; 32]> {
    match key_id {
        // Development and test builds only: traffic signed before the rotation to the production
        // key still verifies locally, and no released build accepts a signature under it (task #49102).
        #[cfg(debug_assertions)]
        DEV_SIGNING_KEY_ID => Some([
            104, 98, 241, 120, 99, 50, 230, 185, 228, 117, 241, 110, 130, 85, 252, 75, 141, 152,
            224, 92, 125, 154, 123, 40, 96, 149, 214, 172, 94, 120, 116, 200,
        ]),
        "reagent-v1" => Some([
            185, 72, 99, 0, 119, 36, 15, 50, 117, 0, 134, 93, 66, 39, 65, 21, 64, 229, 3, 157,
            238, 188, 79, 40, 74, 42, 99, 108, 28, 101, 243, 205,
        ]),
        "reagent-v2" => Some([
            136, 139, 32, 117, 155, 101, 11, 125, 254, 159, 66, 12, 15, 89, 229, 220, 177, 175, 184, 110, 146, 123,
            110, 234, 141, 33, 9, 195, 143, 211, 119, 193,
        ]),
        _ => None,
    }
}

/// The key ids that make a verified sender. To retire one, take it out here and out of `reagent_public_key`.
const TRUSTED_SIGNING_KEY_IDS: &[&str] = &["reagent-v1", "reagent-v2"];

/// Whether `key_id` is one of the production keys ([`TRUSTED_SIGNING_KEY_IDS`]).
/// `reagent-v1-dev` is registered in `reagent_public_key` for development
/// and test builds only (so `verify_reagent_jekt` checks its signatures
/// there), but its private half is documented above as exposed since it was
/// generated, so a signature under it proves nothing about the sender.
/// Receivers record a reagent signature as verified only through
/// [`verify_trusted_reagent_jekt`], which requires one of these keys; any other key
/// yields `reagent_verified = Some(false)` — an active verification failure,
/// forced sensitive.
pub fn is_reagent_trusted_signing_key(key_id: &str) -> bool {
    TRUSTED_SIGNING_KEY_IDS.contains(&key_id)
}

/// Verify a WAN-tier jekt's claimed `reagent_sig` against the pinned public
/// key for `key_id`. Returns `false` (never panics) for an unknown
/// `key_id`, malformed base64, a malformed/wrong-length signature, or a
/// signature that simply doesn't verify — callers should treat all of
/// these identically: "not verified," rendering `SIG=invalid` rather than
/// `SIG=verified` in the marker (see `wrap_jekt_message`'s doc comment).
///
/// This function alone does NOT make a verified sender: a message signed
/// under the production key verifies here, and receivers must still use
/// [`verify_trusted_reagent_jekt`]. A development build also verifies a
/// message signed under the development key; a release build does not hold
/// that key, refuses its signature and logs why (task #49102).
pub fn verify_reagent_jekt(
    key_id: &str,
    msgid: &str,
    source_agent: &str,
    target_agent: &str,
    ts_secs: i64,
    message: &str,
    sig_b64: &str,
) -> bool {
    let Some(pubkey_bytes) = reagent_public_key(key_id) else {
        // A release build does not hold the development key: refusing it is deliberate, and the
        // reason goes to the log so a jekt dropped here is not mistaken for an unknown key.
        #[cfg(not(debug_assertions))]
        if key_id == DEV_SIGNING_KEY_ID {
            tracing::warn!(
                key_id,
                "refusing a WAN jekt signed with the development signing key: a release build does not accept it"
            );
        }
        return false;
    };
    let Ok(verifying_key) = VerifyingKey::from_bytes(&pubkey_bytes) else { return false };
    let Ok(sig_bytes) = BASE64.decode(sig_b64) else { return false };
    let Ok(sig_arr) = <[u8; 64]>::try_from(sig_bytes.as_slice()) else { return false };
    let signature = Signature::from_bytes(&sig_arr);
    let material = signed_material(msgid, source_agent, target_agent, ts_secs, message);
    verifying_key.verify(material.as_bytes(), &signature).is_ok()
}

/// The verification result a receiver records as `reagent_verified`: the
/// signature checks out AND its key is a trusted production key. A
/// signature under any other registered key is not a verified sender.
pub fn verify_trusted_reagent_jekt(
    key_id: &str,
    msgid: &str,
    source_agent: &str,
    target_agent: &str,
    ts_secs: i64,
    message: &str,
    sig_b64: &str,
) -> bool {
    is_reagent_trusted_signing_key(key_id)
        && verify_reagent_jekt(key_id, msgid, source_agent, target_agent, ts_secs, message, sig_b64)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- verify_reagent_jekt (Ed25519) ----
    //
    // Fixture signature produced offline against the "reagent-v1-dev" pinned
    // public key's matching private key, over signed_material("msg-1",
    // "github-consumer", "agentx", 1000, "hello") — i.e. the exact material
    // `signed_material()` above constructs for those arguments. Exercises the
    // real pinned key path end to end rather than a separate test-only key.
    const FIXTURE_SIG_B64: &str =
        "QehidZjJa2jYLPIPYSsVxUlm86W5Fdbr9PV3P4HJyZwJ68/HZR9EaAL0MpcVtTuZJW2+MMGebc0RH9HITNJGCw==";

    /// The development build's half of the pair (task #49102): local development and test builds still
    /// verify traffic signed with the development key, so nothing local breaks. The release build's
    /// counterpart, `a_development_key_signature_is_refused_by_a_release_build`, is compiled in
    /// there instead.
    #[cfg(debug_assertions)]
    #[test]
    fn a_development_key_signature_verifies_in_a_development_build() {
        assert!(verify_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            FIXTURE_SIG_B64,
        ));
    }

    /// The release-build half of the pair above (task #49102): a development signature is refused, and
    /// the release build's reason is in the log line the compiled refusal carries (asserted by
    /// `the_development_signing_key_is_compiled_only_into_development_builds`).
    #[cfg(not(debug_assertions))]
    #[test]
    fn a_development_key_signature_is_refused_by_a_release_build() {
        assert!(
            !verify_reagent_jekt("reagent-v1-dev", "msg-1", "github-consumer", "agentx", 1_000, "hello", FIXTURE_SIG_B64),
            "a release build must not verify a development key's signature"
        );
        assert!(!verify_trusted_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            FIXTURE_SIG_B64,
        ));
        assert!(!is_reagent_trusted_signing_key("reagent-v1-dev"), "and it never authorises a verified sender");
    }

    // Same fixture material, signed under the real production key
    // (`reagent-v1`, provisioned 2026-08-14 — see this key's own doc comment
    // on `reagent_public_key` for how the private half was generated and
    // provisioned without ever appearing in a transcript). Proves the
    // production key is genuinely wired up and verifiable end to end, not
    // just registered as an unused map entry.
    const PROD_FIXTURE_SIG_B64: &str =
        "FCFjcvAzla329a39u8fFxOvRWaH1R2fUn8RsGtP9RaIbLbaS3aXgAQ7YB4ssWV5TDvAeGrwSkHfoeGi11iCPBg==";

    #[test]
    fn a_correctly_signed_reagent_message_verifies_under_the_production_key() {
        assert!(verify_reagent_jekt(
            "reagent-v1",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            PROD_FIXTURE_SIG_B64,
        ));
    }

    #[test]
    fn the_dev_and_prod_reagent_keys_are_not_interchangeable() {
        // The prod fixture must NOT verify against the dev key id, and
        // vice versa -- proves these are genuinely two distinct keys, not
        // the same key registered twice under different names.
        assert!(!verify_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            PROD_FIXTURE_SIG_B64,
        ));
        assert!(!verify_reagent_jekt(
            "reagent-v1",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            FIXTURE_SIG_B64,
        ));
    }

    // ---- is_reagent_trusted_signing_key ----
    //
    // The dev key verifies signatures fine (it's a real registered key) but
    // must never be treated as authorization to relax TIER=sensitive — its
    // private half is documented as exposed since generation. Only the
    // production key is "trusted" in that stronger sense.

    #[test]
    fn the_production_key_is_trusted_for_tier_relaxation() {
        assert!(is_reagent_trusted_signing_key("reagent-v1"));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn the_exposed_dev_key_is_not_trusted_for_tier_relaxation_even_though_it_verifies() {
        assert!(!is_reagent_trusted_signing_key("reagent-v1-dev"));
        // Sanity check: it's not untrusted because it's unregistered — in a development or test
        // build it genuinely verifies signatures, it's just not the trusted one.
        assert!(verify_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            FIXTURE_SIG_B64,
        ));
    }

    #[test]
    fn an_unregistered_key_id_is_not_trusted_for_tier_relaxation() {
        assert!(!is_reagent_trusted_signing_key("reagent-v2-does-not-exist"));
    }

    /// The development signing key exists only in a development or test build (task #49102): the arm
    /// that registers it is compiled under `debug_assertions` alone, the release build's refusal
    /// carries its reason, and no build configuration or workflow turns debug assertions on for a
    /// release. So the key cannot be switched back on by a setting or an environment variable.
    #[test]
    fn the_development_signing_key_is_compiled_only_into_development_builds() {
        let source = include_str!("reagent.rs");
        let lines: Vec<&str> = source.lines().collect();
        let arm = lines
            .iter()
            .position(|l| l.trim_start().starts_with("DEV_SIGNING_KEY_ID => Some("))
            .expect("the development key's registration arm");
        assert_eq!(
            lines[arm - 1].trim(),
            "#[cfg(debug_assertions)]",
            "the development key is compiled in only where debug assertions are on"
        );
        assert!(
            source.contains("a release build does not accept it"),
            "the release build's refusal names its reason in the log"
        );
        let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let mut texts = vec![std::fs::read_to_string(workspace.join("Cargo.toml")).unwrap_or_default()];
        texts.extend(["config.toml", "config"].iter().filter_map(|f| std::fs::read_to_string(workspace.join(".cargo").join(f)).ok()));
        if let Ok(dir) = std::fs::read_dir(workspace.join(".github").join("workflows")) {
            texts.extend(dir.flatten().filter_map(|f| std::fs::read_to_string(f.path()).ok()));
        }
        for text in texts {
            for line in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
                let squeezed: String = line.split_whitespace().collect();
                assert!(
                    !squeezed.contains("debug-assertions=true") && !squeezed.contains("Cdebug-assertions"),
                    "a build turns debug assertions on, which would compile the key into a release: {line}"
                );
            }
        }
    }

    // ---- verify_trusted_reagent_jekt ----

    #[test]
    fn a_production_key_signature_is_a_trusted_verification() {
        assert!(verify_trusted_reagent_jekt(
            "reagent-v1",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            PROD_FIXTURE_SIG_B64,
        ));
    }

    #[test]
    fn a_valid_dev_key_signature_is_not_a_trusted_verification() {
        assert!(!verify_trusted_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            FIXTURE_SIG_B64,
        ));
    }

    #[test]
    fn a_tampered_production_key_message_is_not_a_trusted_verification() {
        assert!(!verify_trusted_reagent_jekt(
            "reagent-v1",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello, tampered",
            PROD_FIXTURE_SIG_B64,
        ));
    }

    // The same material signed under the second built-in key.
    const V2_FIXTURE_SIG_B64: &str =
        "UiteSF3gMf8GJkMH02/Ryl1bpeCRCtVE3+/wLsMnydFvUBCmQinNtSQTlN3UQ52N4zFPcwpE0WfQgOBhElA1CQ==";

    #[test]
    fn a_signature_under_the_second_built_in_key_is_a_trusted_verification() {
        assert!(is_reagent_trusted_signing_key("reagent-v2"));
        assert!(verify_trusted_reagent_jekt("reagent-v2", "msg-1", "github-consumer", "agentx", 1_000, "hello", V2_FIXTURE_SIG_B64));
        assert!(!verify_trusted_reagent_jekt("reagent-v2", "msg-1", "github-consumer", "agentx", 1_000, "goodbye", V2_FIXTURE_SIG_B64));
    }

    #[test]
    fn each_built_in_key_verifies_only_its_own_signatures() {
        for (key_id, other) in [("reagent-v1", V2_FIXTURE_SIG_B64), ("reagent-v2", PROD_FIXTURE_SIG_B64), ("reagent-v2", FIXTURE_SIG_B64)] {
            assert!(!verify_reagent_jekt(key_id, "msg-1", "github-consumer", "agentx", 1_000, "hello", other), "{key_id}");
        }
    }

    #[test]
    fn reagent_unknown_key_id_fails_verification() {
        assert!(!verify_reagent_jekt(
            "reagent-v2-does-not-exist",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            FIXTURE_SIG_B64,
        ));
    }

    #[test]
    fn reagent_tampered_message_fails_verification() {
        assert!(!verify_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "goodbye",
            FIXTURE_SIG_B64,
        ));
    }

    #[test]
    fn reagent_wrong_target_fails_verification() {
        // Same reattribution/replay resistance as host-tier HMAC — the
        // signature is bound to target_agent, so it can't be replayed
        // claiming delivery to a different agent.
        assert!(!verify_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "github-consumer",
            "agenty",
            1_000,
            "hello",
            FIXTURE_SIG_B64,
        ));
    }

    #[test]
    fn reagent_wrong_source_fails_verification() {
        assert!(!verify_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "someone-else",
            "agentx",
            1_000,
            "hello",
            FIXTURE_SIG_B64,
        ));
    }

    #[test]
    fn reagent_wrong_timestamp_fails_verification() {
        assert!(!verify_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "github-consumer",
            "agentx",
            1_001,
            "hello",
            FIXTURE_SIG_B64,
        ));
    }

    #[test]
    fn reagent_wrong_msgid_fails_verification() {
        assert!(!verify_reagent_jekt(
            "reagent-v1-dev",
            "msg-2",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            FIXTURE_SIG_B64,
        ));
    }

    #[test]
    fn reagent_malformed_base64_signature_fails_verification_not_panics() {
        assert!(!verify_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            "not-valid-base64!!",
        ));
    }

    #[test]
    fn reagent_wrong_length_signature_fails_verification_not_panics() {
        assert!(!verify_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            "dG9vc2hvcnQ=", // "tooshort" base64 — decodes fine, wrong length
        ));
    }

    #[test]
    fn reagent_empty_signature_fails_verification() {
        assert!(!verify_reagent_jekt(
            "reagent-v1-dev",
            "msg-1",
            "github-consumer",
            "agentx",
            1_000,
            "hello",
            "",
        ));
    }
}
