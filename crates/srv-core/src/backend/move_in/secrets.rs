// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The pre-ingest secret scan (§7.5): every line is checked by shape before it is written, and a value that
//! looks like a credential is withheld from the stored line and never kept in the report. The report names
//! where it was (tool, session, line) so the person can put it in the Vault; it never carries the value, so an
//! agent reading the report cannot learn it.
//!
//! The scan is the one shared implementation (`agentmux_common::redact::redact_secrets`): credential
//! prefixes, PEM private keys, authorization headers, `key: value` pairs, URL user info, JWTs and AWS secret
//! keys. It is deliberately best-effort, and the store's own withhold (srv-held values) runs on top of it when
//! the store is read.

/// `line` with any secret-shaped value withheld, and whether one was found.
pub fn scrub(line: &str) -> (String, bool) {
    let clean = agentmux_common::redact::redact_secrets(line);
    (clean.clone(), clean != line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_credential_is_withheld_and_the_line_stays_json() {
        let line = r#"{"type":"user","session_id":"s1","message":{"role":"user","content":"key is sk-abcdefghijklmnopqrstuvwxyz012345"}}"#;
        let (clean, found) = scrub(line);
        assert!(found);
        assert!(!clean.contains("sk-abcdefghijklmnopqrstuvwxyz012345"), "{clean}");
        let parsed: serde_json::Value = serde_json::from_str(&clean).unwrap_or_else(|e| panic!("{e}: {clean}"));
        assert!(parsed.pointer("/message/content").is_some());
    }

    #[test]
    fn a_private_key_block_is_withheld() {
        // Built here, not written as a block in the file: a scanner reading this source should not see a key.
        let begin = ["-----BEGIN", "OPENSSH", "PRIVATE KEY-----"].join(" ");
        let end = ["-----END", "OPENSSH", "PRIVATE KEY-----"].join(" ");
        let line = format!(r#"{{"message":{{"content":"{begin}\nAAAA\n{end}"}}}}"#);
        let (clean, found) = scrub(&line);
        assert!(found);
        assert!(!clean.contains("AAAA"), "{clean}");
    }

    #[test]
    fn ordinary_text_is_left_exactly_as_it_was() {
        let line = r#"{"message":{"content":"a weekly report and a monorepo path /work/agentmux"}}"#;
        let (clean, found) = scrub(line);
        assert!(!found);
        assert_eq!(clean, line);
    }
}
