// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away: the computer checks a browser's grant itself.
//!
//! A grant is a compact signed token AgentMux Cloud mints for one person, one pairing and one computer, valid for two
//! minutes and bound to the browser's own key. The relay checks it before it passes a request on; this computer checks it
//! again: a request the cloud passed on is not let in on its word. A request with no grant, a grant signed by no pinned key, one
//! for another account, computer or pairing, an expired one, one used before, or one issued before this srv started opens nothing.
//! What a grant proves is who it was minted for; that the browser sending it holds the key it is bound to (`cnf.jkt`, checked
//! present here) is proved with the stream, before anything but watching.
//!
//! [`verify_grant`] is the only way to make an [`AwayGrant`], and the gate ([`super::away`]) takes nothing else.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};

/// The audience of a grant for AgentMux Away; a token meant for anything else is refused.
pub const GRANT_AUDIENCE: &str = "agentmux-remote";
/// How far the two clocks may differ, in seconds, on the grant's issue time and expiry.
pub const GRANT_LEEWAY_S: i64 = 30;
/// The longest a grant may live, in seconds (it is minted for 120).
pub const GRANT_MAX_LIFETIME_S: i64 = 300;
const MAX_TOKEN_CHARS: usize = 4096;

/// A grant that passed every check. Only [`verify_grant`] makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwayGrant {
    pairing_id: String,
    jti: String,
    jkt: String,
    issued_ms: i64,
    expires_ms: i64,
}

impl AwayGrant {
    pub fn pairing_id(&self) -> &str {
        &self.pairing_id
    }

    /// The grant's own id, kept so the same grant is not used twice.
    pub fn jti(&self) -> &str {
        &self.jti
    }

    /// The thumbprint of the browser key the grant is bound to.
    pub fn jkt(&self) -> &str {
        &self.jkt
    }

    /// When the cloud issued the grant (unix ms, whole seconds).
    pub fn issued_at_ms(&self) -> i64 {
        self.issued_ms
    }

    /// When the grant stops counting (unix ms): a view ends here unless a fresh grant arrives.
    pub fn expires_at_ms(&self) -> i64 {
        self.expires_ms
    }

    #[cfg(test)]
    pub(crate) fn for_test(pairing_id: &str, jti: &str, issued_ms: i64, expires_ms: i64) -> Self {
        Self::for_test_jkt(pairing_id, jti, issued_ms, expires_ms, "test-thumbprint")
    }

    #[cfg(test)]
    pub(crate) fn for_test_jkt(pairing_id: &str, jti: &str, issued_ms: i64, expires_ms: i64, jkt: &str) -> Self {
        Self { pairing_id: pairing_id.to_string(), jti: jti.to_string(), jkt: jkt.to_string(), issued_ms, expires_ms }
    }
}

/// Why a grant was refused. The words are for this computer's log, never for the browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantRefused {
    Format,
    Signature,
    Audience,
    Expiry,
    Claims,
    /// The grant is for another account than the one this computer is signed in to.
    Account,
    /// The grant is for another computer.
    Computer,
    /// This computer has no sign-in or identity to compare against.
    NoIdentity,
    /// No grant key is pinned for the cloud this computer talks to: nothing is let in.
    NoKey,
}

/// What the computer holds the grant against.
pub struct GrantExpect<'a> {
    /// The grant keys pinned in this build for the cloud in use, as uncompressed P-256 points ([`pinned_grant_keys`]): the grant must
    /// verify against one of them.
    pub key_points: &'a [[u8; 65]],
    /// The account this computer is signed in to AgentMux Cloud as.
    pub account_sub: &'a str,
    /// This computer's own install id.
    pub computer_id: &'a str,
    pub now_ms: i64,
}

/// The grant keys this build trusts for one cloud: the one in use, and the one that takes over next. A rotation puts the new key
/// in `next` in one release and moves it to `current` in a later one, so no installed version is ever left without the key.
/// The keys are pinned here, never fetched: whoever can change what the cloud answers cannot change what this computer trusts.
pub struct PinnedKeys {
    pub current: Option<[u8; 65]>,
    pub next: Option<[u8; 65]>,
}

impl PinnedKeys {
    pub fn points(&self) -> Vec<[u8; 65]> {
        [self.current, self.next].into_iter().flatten().collect()
    }
}

/// The public half of the staging cloud's grant key (P-256, uncompressed point).
const STAGING_CURRENT: [u8; 65] = [
    0x04, 0x14, 0x01, 0xeb, 0x83, 0xba, 0xff, 0x32, 0x86, 0x77, 0xdf, 0xa0, 0x3e, 0x98, 0x9e, 0xa1,
    0xd5, 0xc4, 0x99, 0x0c, 0x5e, 0x7a, 0x02, 0x0b, 0x67, 0xb1, 0xe1, 0x52, 0xf0, 0xf6, 0x5f, 0xd8,
    0x00, 0xee, 0xe1, 0x8c, 0x2f, 0x13, 0x8d, 0xe9, 0x76, 0x1d, 0xcb, 0xe0, 0x62, 0x8a, 0x41, 0x5f,
    0x17, 0xb5, 0xb3, 0x22, 0x5a, 0x95, 0xaf, 0x9b, 0x5d, 0xdc, 0x92, 0x44, 0xbe, 0x08, 0xcb, 0xe2,
    0xa8,
];
/// The staging cloud's grant keys. AgentMux Away is staging-only.
pub const STAGING_KEYS: PinnedKeys = PinnedKeys { current: Some(STAGING_CURRENT), next: None };
/// The production cloud's grant keys. None: AgentMux Away is not on production.
pub const PRODUCTION_KEYS: PinnedKeys = PinnedKeys { current: None, next: None };

/// The grant keys pinned for the cloud this srv talks to. A cloud of someone's own, or the environment override, has none, so
/// nothing is let in there.
pub fn pinned_grant_keys() -> Vec<[u8; 65]> {
    use crate::muxbus::gateway::{active, has_env_override, Gateway};
    if has_env_override() {
        return Vec::new();
    }
    match active() {
        Gateway::Staging => STAGING_KEYS.points(),
        Gateway::Production => PRODUCTION_KEYS.points(),
        Gateway::Custom(_) => Vec::new(),
    }
}

/// The uncompressed point inside a P-256 `SubjectPublicKeyInfo` (the form a key service hands out), or `None` for any other key.
pub fn point_from_spki(der: &[u8]) -> Option<[u8; 65]> {
    // SEQUENCE { SEQUENCE { id-ecPublicKey, prime256v1 }, BIT STRING 0x00 || point }
    const PREFIX: [u8; 26] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03,
        0x42, 0x00,
    ];
    if der.len() != PREFIX.len() + 65 || der[..PREFIX.len()] != PREFIX || der[PREFIX.len()] != 0x04 {
        return None;
    }
    let mut point = [0u8; 65];
    point.copy_from_slice(&der[PREFIX.len()..]);
    Some(point)
}

fn non_empty(v: Option<&serde_json::Value>) -> Option<&str> {
    v.and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty())
}

/// Check a grant: the signature with the pinned algorithm and key (the header is not read), the audience, the times, the claims
/// the rest relies on, and then that it names this account and this computer. In that order.
pub fn verify_grant(token: &str, expect: &GrantExpect) -> Result<AwayGrant, GrantRefused> {
    if token.len() > MAX_TOKEN_CHARS {
        return Err(GrantRefused::Format);
    }
    let parts: Vec<&str> = token.split('.').collect();
    let [h, p, s] = parts[..] else { return Err(GrantRefused::Format) };
    if [h, p, s].iter().any(|part| part.is_empty()) {
        return Err(GrantRefused::Format);
    }
    let signature = URL_SAFE_NO_PAD.decode(s).map_err(|_| GrantRefused::Format)?;
    if signature.len() != 64 {
        return Err(GrantRefused::Signature);
    }
    let signed = format!("{h}.{p}");
    if expect.key_points.is_empty() {
        return Err(GrantRefused::NoKey);
    }
    let signed_by_a_pinned_key =
        expect.key_points.iter().any(|point| UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, point).verify(signed.as_bytes(), &signature).is_ok());
    if !signed_by_a_pinned_key {
        return Err(GrantRefused::Signature);
    }

    let body = URL_SAFE_NO_PAD.decode(p).map_err(|_| GrantRefused::Format)?;
    let claims: serde_json::Value = serde_json::from_slice(&body).map_err(|_| GrantRefused::Claims)?;
    let claims = claims.as_object().ok_or(GrantRefused::Claims)?;

    if claims.get("aud").and_then(|v| v.as_str()) != Some(GRANT_AUDIENCE) {
        return Err(GrantRefused::Audience);
    }

    let (Some(exp), Some(iat)) = (claims.get("exp").and_then(|v| v.as_i64()), claims.get("iat").and_then(|v| v.as_i64())) else {
        return Err(GrantRefused::Expiry);
    };
    let now_s = expect.now_ms.div_euclid(1000);
    if exp + GRANT_LEEWAY_S < now_s || iat - GRANT_LEEWAY_S > now_s || exp - iat <= 0 || exp - iat > GRANT_MAX_LIFETIME_S {
        return Err(GrantRefused::Expiry);
    }

    let jkt = non_empty(claims.get("cnf").and_then(|c| c.get("jkt")));
    let (Some(sub), Some(computer), Some(pairing), Some(jti), Some(jkt)) = (
        non_empty(claims.get("sub")),
        non_empty(claims.get("computerId")),
        non_empty(claims.get("pairingId")),
        non_empty(claims.get("jti")).filter(|j| j.len() >= 16),
        jkt,
    ) else {
        return Err(GrantRefused::Claims);
    };

    if expect.account_sub.trim().is_empty() || expect.computer_id.trim().is_empty() {
        return Err(GrantRefused::NoIdentity);
    }
    if sub != expect.account_sub {
        return Err(GrantRefused::Account);
    }
    if computer != expect.computer_id {
        return Err(GrantRefused::Computer);
    }
    Ok(AwayGrant { pairing_id: pairing.to_string(), jti: jti.to_string(), jkt: jkt.to_string(), issued_ms: iat * 1000, expires_ms: exp * 1000 })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};

    pub(crate) const NOW_MS: i64 = 1_800_000_000_000;
    pub(crate) const SUB: &str = "account-sub-1";
    pub(crate) const COMPUTER: &str = "install-1";

    pub(crate) struct Signer {
        pair: EcdsaKeyPair,
    }

    impl Signer {
        pub(crate) fn new() -> Self {
            let rng = SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
            Self { pair: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap() }
        }

        pub(crate) fn point(&self) -> [u8; 65] {
            self.pair.public_key().as_ref().try_into().unwrap()
        }

        pub(crate) fn token(&self, claims: serde_json::Value) -> String {
            let head = URL_SAFE_NO_PAD.encode(br#"{"alg":"ES256","typ":"JWT"}"#);
            let body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
            let input = format!("{head}.{body}");
            let sig = self.pair.sign(&SystemRandom::new(), input.as_bytes()).unwrap();
            format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig.as_ref()))
        }
    }

    pub(crate) fn claims() -> serde_json::Value {
        let iat = NOW_MS / 1000;
        serde_json::json!({
            "aud": GRANT_AUDIENCE, "sub": SUB, "computerId": COMPUTER, "pairingId": "pairing-one",
            "jti": "0123456789abcdef0123", "cnf": { "jkt": "thumb" }, "iat": iat, "exp": iat + 120,
        })
    }

    fn expect<'a>(points: &'a [[u8; 65]]) -> GrantExpect<'a> {
        GrantExpect { key_points: points, account_sub: SUB, computer_id: COMPUTER, now_ms: NOW_MS }
    }

    fn with(mut claims: serde_json::Value, key: &str, value: serde_json::Value) -> serde_json::Value {
        claims[key] = value;
        claims
    }

    #[test]
    fn the_pinned_staging_key_is_the_one_the_key_service_holds_and_production_has_none() {
        use base64::engine::general_purpose::STANDARD;
        // The key as the key service gives it (a SubjectPublicKeyInfo).
        let spki = STANDARD.decode("MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEFAHrg7r/MoZ336A+mJ6h1cSZDF56AgtnseFS8PZf2ADu4YwvE43pdh3L4GKKQV8XtbMiWpWvm13ckkS+CMviqA==").unwrap();
        let point = point_from_spki(&spki).unwrap();
        assert_eq!(STAGING_KEYS.points(), vec![point]);
        assert!(p256::PublicKey::from_sec1_bytes(&point).is_ok(), "a point on the curve");
        assert!(PRODUCTION_KEYS.points().is_empty());
    }

    #[test]
    fn a_good_grant_is_accepted_and_names_its_pairing_and_expiry() {
        let k = Signer::new();
        let point = [k.point()];
        let g = verify_grant(&k.token(claims()), &expect(&point)).unwrap();
        assert_eq!(g.pairing_id(), "pairing-one");
        assert_eq!(g.issued_at_ms(), NOW_MS / 1000 * 1000);
        assert_eq!(g.jkt(), "thumb");
        assert_eq!(g.expires_at_ms(), (NOW_MS / 1000 + 120) * 1000);
    }

    #[test]
    fn a_grant_signed_by_another_key_is_refused() {
        let k = Signer::new();
        let other = Signer::new();
        let point = [other.point()];
        assert_eq!(verify_grant(&k.token(claims()), &expect(&point)).err(), Some(GrantRefused::Signature));
    }

    #[test]
    fn a_changed_claim_breaks_the_signature() {
        let k = Signer::new();
        let point = [k.point()];
        let token = k.token(claims());
        let mut parts: Vec<String> = token.split('.').map(str::to_string).collect();
        parts[1] = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&with(claims(), "pairingId", "someone-elses".into())).unwrap());
        assert_eq!(verify_grant(&parts.join("."), &expect(&point)).err(), Some(GrantRefused::Signature));
    }

    #[test]
    fn the_wrong_audience_account_or_computer_is_refused() {
        let k = Signer::new();
        let point = [k.point()];
        let e = expect(&point);
        assert_eq!(verify_grant(&k.token(with(claims(), "aud", "agentmux-relay".into())), &e).err(), Some(GrantRefused::Audience));
        assert_eq!(verify_grant(&k.token(with(claims(), "sub", "another-account".into())), &e).err(), Some(GrantRefused::Account));
        assert_eq!(verify_grant(&k.token(with(claims(), "computerId", "install-2".into())), &e).err(), Some(GrantRefused::Computer));
    }

    #[test]
    fn an_expired_future_or_overlong_grant_is_refused_and_thirty_seconds_of_clock_drift_is_not() {
        let k = Signer::new();
        let point = [k.point()];
        let e = expect(&point);
        let iat = NOW_MS / 1000;
        let at = |iat: i64, exp: i64| verify_grant(&k.token(with(with(claims(), "iat", iat.into()), "exp", exp.into())), &e).err();
        assert_eq!(at(iat - 200, iat - 100), Some(GrantRefused::Expiry), "expired");
        assert_eq!(at(iat + 100, iat + 220), Some(GrantRefused::Expiry), "issued in the future");
        assert_eq!(at(iat, iat + 1000), Some(GrantRefused::Expiry), "lives too long");
        assert_eq!(at(iat, iat), Some(GrantRefused::Expiry), "never valid");
        assert_eq!(at(iat - 150, iat - 20), None, "expired 20 s ago is inside the drift");
        assert_eq!(at(iat + 20, iat + 140), None, "issued 20 s ahead is inside the drift");
    }

    #[test]
    fn a_grant_without_the_browsers_key_or_a_usable_id_is_refused() {
        let k = Signer::new();
        let point = [k.point()];
        let e = expect(&point);
        assert_eq!(verify_grant(&k.token(with(claims(), "cnf", serde_json::json!({}))), &e).err(), Some(GrantRefused::Claims));
        assert_eq!(verify_grant(&k.token(with(claims(), "jti", "short".into())), &e).err(), Some(GrantRefused::Claims));
        assert_eq!(verify_grant(&k.token(with(claims(), "pairingId", "".into())), &e).err(), Some(GrantRefused::Claims));
    }

    #[test]
    fn nothing_passes_when_this_computer_has_no_account_or_identity() {
        let k = Signer::new();
        let point = [k.point()];
        let token = k.token(claims());
        let none = |sub: &str, computer: &str| {
            verify_grant(&token, &GrantExpect { key_points: &point, account_sub: sub, computer_id: computer, now_ms: NOW_MS }).err()
        };
        assert_eq!(none("", COMPUTER), Some(GrantRefused::NoIdentity));
        assert_eq!(none(SUB, ""), Some(GrantRefused::NoIdentity));
    }

    #[test]
    fn a_token_that_is_not_three_parts_or_too_long_is_refused() {
        let k = Signer::new();
        let point = [k.point()];
        let e = expect(&point);
        assert_eq!(verify_grant("a.b", &e).err(), Some(GrantRefused::Format));
        assert_eq!(verify_grant("a..c", &e).err(), Some(GrantRefused::Format));
        assert_eq!(verify_grant(&"x".repeat(5000), &e).err(), Some(GrantRefused::Format));
    }

    #[test]
    fn a_grant_signed_by_either_pinned_slot_is_accepted_and_with_no_key_pinned_nothing_is() {
        let current = Signer::new();
        let next = Signer::new();
        let points = [current.point(), next.point()];
        let e = expect(&points);
        assert!(verify_grant(&current.token(claims()), &e).is_ok(), "the key in use");
        assert!(verify_grant(&next.token(claims()), &e).is_ok(), "the key that takes over next");
        assert_eq!(verify_grant(&Signer::new().token(claims()), &e).err(), Some(GrantRefused::Signature), "a key that is in neither slot");
        assert_eq!(verify_grant(&current.token(claims()), &expect(&[])).err(), Some(GrantRefused::NoKey));
        assert_eq!(PinnedKeys { current: None, next: None }.points().len(), 0);
        assert_eq!(PinnedKeys { current: Some(points[0]), next: None }.points(), vec![points[0]]);
        assert_eq!(PinnedKeys { current: Some(points[0]), next: Some(points[1]) }.points(), vec![points[0], points[1]]);
    }

    #[test]
    fn the_point_comes_out_of_a_p256_spki_and_nothing_else() {
        let k = Signer::new();
        let point = k.point();
        let mut der = vec![
            0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03,
            0x42, 0x00,
        ];
        der.extend_from_slice(&point);
        assert_eq!(point_from_spki(&der), Some(point));
        der[10] ^= 1;
        assert_eq!(point_from_spki(&der), None, "another key type");
        assert_eq!(point_from_spki(&der[..90]), None, "short");
    }
}
