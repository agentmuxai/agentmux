// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading a tool's arguments, the one way every tool reads a piece of text.

use serde_json::Value;

/// The text of the argument `key`, trimmed. `None` when it is missing, is not a string (a number
/// or a flag is not read as text), or is blank.
pub(super) fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// [`arg_str`], owned.
pub(super) fn str_arg(args: &Value, key: &str) -> Option<String> {
    arg_str(args, key).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_is_trimmed_and_anything_else_is_absent() {
        let args = json!({ "name": "  Mirin \n", "blank": "   ", "empty": "", "count": 3, "flag": true, "none": null, "list": ["a"] });
        assert_eq!(arg_str(&args, "name"), Some("Mirin"));
        assert_eq!(str_arg(&args, "name"), Some("Mirin".to_string()));
        for absent in ["blank", "empty", "count", "flag", "none", "list", "missing"] {
            assert_eq!(arg_str(&args, absent), None, "{absent}");
            assert_eq!(str_arg(&args, absent), None, "{absent}");
        }
        assert_eq!(arg_str(&json!("not an object"), "name"), None);
    }
}
