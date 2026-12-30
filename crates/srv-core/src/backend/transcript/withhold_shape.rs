// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Claude sign-in token is withheld by its shape, with no value registered ([`super::withhold`]).
//!
//! A container agent signs in on its own and srv never reads its login (`container::own_login`), so the values in it are
//! not in the registry. A line that carries a token in this shape, such as the agent printing its own login file, is
//! withheld all the same: `sk-ant-oat01-…` (access), `sk-ant-ort01-…` (refresh) and the other `sk-ant-` kinds. At least 16
//! characters follow the kind, so a mention of the prefix is left alone.

use std::sync::OnceLock;

use regex::Regex;

fn shape() -> &'static Regex {
    static SHAPE: OnceLock<Regex> = OnceLock::new();
    SHAPE.get_or_init(|| Regex::new(r"sk-ant-[a-z]{3}[0-9]{2}-[A-Za-z0-9_-]{16,}").expect("the token shape is a valid pattern"))
}

/// Whether `text` holds a Claude sign-in token.
pub fn holds(text: &str) -> bool {
    shape().is_match(text)
}

/// `text` with each Claude sign-in token replaced by `mark`, or `None` when it holds none.
pub fn replaced(text: &str, mark: &str) -> Option<String> {
    holds(text).then(|| shape().replace_all(text, regex::NoExpand(mark)).into_owned())
}

#[cfg(test)]
mod tests {
    use super::super::withhold::{holds as withheld, text, MARK};

    /// A container agent that prints its own login file is withheld by the tokens' shape, in the file's own text and in
    /// the escaped form a transcript line holds.
    #[test]
    fn a_claude_sign_in_token_is_withheld_by_its_shape_though_no_value_is_registered() {
        let access = ["sk-ant", "-oat01-", "MADEUPMADEUPMADEUP0123456789_-abcd"].concat();
        let refresh = ["sk-ant", "-ort01-", "MADEUPMADEUPMADEUP0123456789_-wxyz"].concat();
        let file = format!(r#"{{"claudeAiOauth":{{"accessToken":"{access}","refreshToken":"{refresh}","expiresAt":1}}}}"#);
        let line = serde_json::json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "content": file }] } }).to_string();
        assert!(line.contains("MADEUP"), "the test line holds the tokens");
        assert!(withheld(&line));
        for shown in [file.as_str(), line.as_str()] {
            let out = text(shown);
            assert!(!out.contains("MADEUP") && !out.contains("sk-ant-oat") && !out.contains("sk-ant-ort"), "{out}");
            assert!(out.contains(MARK), "{out}");
        }
        assert!(serde_json::from_str::<serde_json::Value>(&text(&line)).is_ok(), "the line stays JSON");
        let note = "tokens start with sk-ant- and the kind, then a long random part";
        assert_eq!(text(note), note, "a mention of the prefix is not a token");
    }
}
