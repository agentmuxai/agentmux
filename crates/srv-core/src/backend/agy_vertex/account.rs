// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Google service account key, read from the JSON a Vault entry holds, and what AgentMux does with it: sign the
//! assertion Google exchanges for a short-lived access token. The key goes no further than this process.
//!
//! Every error says what is wrong with the entry and never quotes it: a parse error that repeated the text would
//! put a private key in a log.

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{RsaKeyPair, RSA_PKCS1_SHA256};
use serde_json::{json, Value};
use zeroize::{Zeroize, Zeroizing};

/// Where Google exchanges an assertion for a token. The only address a key's assertion is ever sent to.
pub const TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

/// The one scope of the tokens served. Vertex needs it; what the account may do is set by its role.
pub const SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";

/// How long an assertion is good for, in seconds (Google's longest).
const ASSERTION_SECONDS: u64 = 3600;

/// A service account and its signing key.
pub struct ServiceAccount {
    pub client_email: String,
    pub project_id: String,
    key_id: String,
    key: RsaKeyPair,
}

impl ServiceAccount {
    /// The account named by the key file `json`. Refused, with the reason, when it is not a service account key
    /// (an `authorized_user` file is a person's own sign-in and is never used here), names another token address
    /// than Google's, or holds a private key that cannot sign.
    pub fn parse(json: &str) -> Result<Self, String> {
        let mut doc: Value = serde_json::from_str(json).map_err(|_| "it is not JSON".to_string())?;
        // The private key is moved out of the parsed document, so no copy of it stays in `doc` when it is dropped.
        // Cleared when it goes out of scope, so a refusal below clears it too.
        let pem = Zeroizing::new(match doc.get_mut("private_key").map(Value::take) {
            Some(Value::String(pem)) => pem,
            _ => String::new(),
        });
        let text = |name: &str| doc.get(name).and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
        if text("type") != "service_account" {
            return Err("it is not a service account key (its type must be service_account)".to_string());
        }
        let token_uri = text("token_uri");
        if !token_uri.is_empty() && token_uri != TOKEN_URI {
            return Err("its token address is not Google's".to_string());
        }
        let (client_email, project_id, key_id) = (text("client_email"), text("project_id"), text("private_key_id"));
        if !client_email.contains('@') || key_id.is_empty() {
            return Err("it has no client email or key id".to_string());
        }
        if !project_ok(&project_id) {
            return Err("its project id is not a Google Cloud project id".to_string());
        }
        withhold_pem(&pem);
        let key = key_from_pem(pem.trim())?;
        Ok(Self { client_email, project_id, key_id, key })
    }

    /// The assertion to exchange for a token at `now` (seconds since 1970): a JWT for [`SCOPE`], signed RS256.
    pub fn assertion(&self, now: u64) -> Result<String, String> {
        let header = json!({ "alg": "RS256", "typ": "JWT", "kid": self.key_id });
        let claims = json!({ "iss": self.client_email, "scope": SCOPE, "aud": TOKEN_URI, "iat": now, "exp": now + ASSERTION_SECONDS });
        let part = |v: &Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let input = format!("{}.{}", part(&header), part(&claims));
        let mut signature = vec![0u8; self.key.public().modulus_len()];
        self.key.sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), input.as_bytes(), &mut signature).map_err(|_| "its private key could not sign".to_string())?;
        Ok(format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }
}

/// Withholds the key's PEM from every transcript and log line from now on: the PEM as a whole, and each line of it (a line is what a
/// transcript is read by). The file the key came from is withheld already (`mod.rs`), but a tool that printed the key by itself would
/// print it as the PEM, with its real line breaks, which the file's JSON spelling does not match.
fn withhold_pem(pem: &str) {
    let pem = pem.trim();
    let lines = pem.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("-----"));
    crate::backend::transcript::withhold::register_all(std::iter::once(pem).chain(lines));
}

/// The PEM of a 2048-bit RSA key that protects nothing: it is public, in this source, and belongs to no account. The credentials file an
/// agent is given (`mod.rs`) names it, because Google's libraries want a key in a service account file to sign with; the token endpoint
/// the file points at takes any assertion, so the key opens nothing. Put together here from its base64 so the source holds no PEM block.
pub fn stub_key_pem() -> String {
    let body = include_str!("stub_key.b64").trim();
    let lines: Vec<&str> = body.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect();
    format!("-----BEGIN {k}-----\n{}\n-----END {k}-----\n", lines.join("\n"), k = "PRIVATE KEY")
}

/// A Google Cloud project id: lowercase letters, digits and dashes, as `GOOGLE_CLOUD_PROJECT` is written in an agent's environment.
fn project_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && !id.starts_with('-') && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The signing key of a PEM private key (PKCS#8, or the older RSA form).
fn key_from_pem(pem: &str) -> Result<RsaKeyPair, String> {
    let rsa_form = pem.contains("BEGIN RSA PRIVATE KEY");
    let mut body: String = pem.lines().filter(|l| !l.starts_with("-----")).map(str::trim).collect();
    let der = STANDARD.decode(body.as_bytes());
    body.zeroize();
    let mut der = der.map_err(|_| "its private key is not valid PEM".to_string())?;
    let key = if rsa_form { RsaKeyPair::from_der(&der) } else { RsaKeyPair::from_pkcs8(&der) };
    der.zeroize();
    key.map_err(|_| "its private key is not an RSA key AgentMux can sign with".to_string())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn key_file(kind: &str, project: &str) -> String {
        json!({
            "type": kind,
            "project_id": project,
            "private_key_id": "kid-1",
            "private_key": stub_key_pem(),
            "client_email": format!("agy-vertex@{project}.iam.gserviceaccount.com"),
            "token_uri": TOKEN_URI,
        })
        .to_string()
    }

    #[test]
    fn a_service_account_key_is_read_and_signs_an_assertion_of_three_parts() {
        let account = ServiceAccount::parse(&key_file("service_account", "proj-1")).unwrap();
        assert_eq!(account.project_id, "proj-1");
        assert_eq!(account.client_email, "agy-vertex@proj-1.iam.gserviceaccount.com");
        let jwt = account.assertion(1_000_000).unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        // The signature is the account's own, over the first two parts.
        let signed = format!("{}.{}", parts[0], parts[1]);
        let public = ring::signature::UnparsedPublicKey::new(&ring::signature::RSA_PKCS1_2048_8192_SHA256, account.key.public().as_ref());
        public.verify(signed.as_bytes(), &URL_SAFE_NO_PAD.decode(parts[2]).unwrap()).expect("the assertion verifies against the key's public half");
        let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["iss"], "agy-vertex@proj-1.iam.gserviceaccount.com");
        assert_eq!(claims["scope"], SCOPE);
        assert_eq!(claims["aud"], TOKEN_URI);
        assert_eq!(claims["exp"], 1_003_600);
        let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
        assert_eq!((header["alg"].as_str(), header["kid"].as_str()), (Some("RS256"), Some("kid-1")));
    }

    #[test]
    fn the_keys_pem_and_each_line_of_it_are_withheld_once_it_is_read() {
        let (one, two) = ("WITHHELDLINEONE0123456789abcdefghijklmnopqrstuvwxyz0123456789ABCD", "WITHHELDLINETWO0123456789abcdefghijklmnopqrstuvwxyz0123456789ABCD");
        let pem = format!("-----BEGIN {k}-----
{one}
{two}
-----END {k}-----
", k = "PRIVATE KEY");
        let file = json!({ "type": "service_account", "project_id": "p-1", "private_key_id": "k", "client_email": "a@b", "private_key": pem.as_str() }).to_string();
        let _ = ServiceAccount::parse(&file);
        let printed = format!("cat key.pem\n{pem}\ndone");
        let seen = crate::backend::transcript::withhold::text(&printed);
        assert!(!seen.contains("WITHHELDLINEONE") && !seen.contains("WITHHELDLINETWO"), "{seen}");
        let one_line = crate::backend::transcript::withhold::text(one);
        assert!(!one_line.contains("WITHHELDLINEONE"), "a line of the key printed alone is withheld too: {one_line}");
    }

    #[test]
    fn a_person_s_own_sign_in_and_other_files_are_refused_without_quoting_them() {
        for (file, why) in [
            (key_file("authorized_user", "proj-1"), "service_account"),
            ("not json at all".to_string(), "not JSON"),
            (key_file("service_account", "Not A Project"), "project id"),
            (key_file("service_account", "proj-1").replace(TOKEN_URI, "https://example.test/token"), "token address"),
            (json!({ "type": "service_account", "project_id": "p-1", "private_key_id": "k", "client_email": "a@b", "private_key": format!("-----BEGIN {k}-----\nAAAA\n-----END {k}-----", k = "PRIVATE KEY") }).to_string(), "RSA key"),
        ] {
            let Err(e) = ServiceAccount::parse(&file) else { panic!("{why}: must be refused") };
            assert!(e.contains(why), "{e}");
            assert!(!e.contains("BEGIN") && !e.contains("kid-1"), "an error never quotes the file: {e}");
        }
    }
}
