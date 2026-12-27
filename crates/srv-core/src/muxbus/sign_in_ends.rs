// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When a stored AgentMux Cloud sign-in ends, so the person can be told a few days ahead.

use base64::Engine;

use crate::backend::storage::muxbus::MuxBusCredentials;

/// How long a desktop sign-in lasts from the moment the person signed in. Renewing its access token does not extend it.
pub const SIGN_IN_LASTS_SECS: i64 = 30 * 24 * 60 * 60;

/// When `creds`' sign-in ends (unix seconds), from the `auth_time` its tokens carry, which a renewal keeps.
/// None when neither token says.
pub fn sign_in_ends_at(creds: &MuxBusCredentials) -> Option<i64> {
    [&creds.id_token, &creds.access_token]
        .into_iter()
        .find_map(|token| signed_in_at(token))
        .map(|at| at.saturating_add(SIGN_IN_LASTS_SECS))
}

/// The `auth_time` claim of a JWT, read without verifying it: it only decides when a reminder shows.
fn signed_in_at(token: &str) -> Option<i64> {
    let payload = token.split('.').nth(1)?;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    claims["auth_time"].as_i64().filter(|at| *at > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(claims: serde_json::Value) -> String {
        format!("h.{}.s", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string()))
    }

    fn creds(id_token: &str, access_token: &str) -> MuxBusCredentials {
        MuxBusCredentials { id_token: id_token.into(), access_token: access_token.into(), ..Default::default() }
    }

    #[test]
    fn a_sign_in_ends_thirty_days_after_the_person_made_it() {
        let id = token(serde_json::json!({ "auth_time": 1_000, "exp": 1_900 }));
        assert_eq!(sign_in_ends_at(&creds(&id, "")), Some(1_000 + SIGN_IN_LASTS_SECS));
        // The access token says the same when there is no id token.
        assert_eq!(sign_in_ends_at(&creds("", &id)), Some(1_000 + SIGN_IN_LASTS_SECS));
    }

    #[test]
    fn a_token_that_does_not_say_gives_no_end() {
        for bad in ["", "opaque", "h.!!!.s", &token(serde_json::json!({ "exp": 1_900 })), &token(serde_json::json!({ "auth_time": 0 }))] {
            assert_eq!(sign_in_ends_at(&creds(bad, bad)), None, "{bad}");
        }
    }
}
