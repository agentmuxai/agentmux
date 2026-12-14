// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The DeepSeek API key the DeepSeek Harness (`dsh`) runs on, from the Vault, in the harness's own credential store.
//!
//! `dsh` signs in with an API key and no account: it reads `DEEPSEEK_API_KEY` from its credential store,
//! `$DSH_HOME/.credentials.yaml` (the file its `dsh web` Models page writes), and reloads that file while it runs
//! (deepseek-harness: `docs/user/guide/providers`). A key the Vault holds as an `api-key` entry labelled
//! `DeepSeek API key` is written there before the harness starts, and again when the Vault changes, so a DeepSeek
//! agent signs in without the key going into its definition, its environment or a transcript — and one key serves
//! every DeepSeek agent on the computer, as it does for the balance that `dsh_balance` reads with it.
//!
//! A file that already holds a key this module did not write (the person used `dsh web`) is left as it is until the
//! Vault holds one: then the Vault's is written over it, since that is the one the person keeps and can rotate.

use std::path::{Path, PathBuf};

use crate::backend::storage::store::Store;
use crate::backend::vault::route_key;

/// The variable `dsh` reads its key from, and the name it is stored under.
pub const KEY_NAME: &str = "DEEPSEEK_API_KEY";

/// The credential file's name, inside the harness's home.
pub const CREDENTIALS: &str = ".credentials.yaml";

/// The activity line the Vault's log shows for a use of the key: what was done with it.
const USED: &str = "put in the DeepSeek harness's credential store";

/// What a sync came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Synced {
    /// The Vault holds no DeepSeek key: nothing was written.
    NoKeyInVault,
    /// The key is in the file the harness reads.
    Written,
}

/// The credential file of the harness whose home is `home`.
pub fn path(home: &Path) -> PathBuf {
    home.join(CREDENTIALS)
}

/// Writes the Vault's DeepSeek key into the credential file of the harness whose home is `home`, as a use under
/// `agent` (the name the Vault's activity log shows). `agent` names the agent the launch is for.
pub fn sync(store: &Store, home: &Path, agent: &str) -> Result<Synced, String> {
    if !route_key::present(store, crate::backend::dsh_balance::KEY_LABEL) {
        return Ok(Synced::NoKeyInVault);
    }
    let key = route_key::for_use(store, crate::backend::dsh_balance::KEY_LABEL, agent, "deepseek harness", USED)?;
    write(home, &key.value)?;
    Ok(Synced::Written)
}

/// The Vault's DeepSeek key for a harness that runs where srv can't write its home (a container's own volume), as a use under
/// `agent`. `None` when the Vault holds none, or can't give it: the harness then runs signed out and says it has no key.
pub fn vault_key(store: Option<&Store>, agent: &str) -> Option<zeroize::Zeroizing<String>> {
    let store = store.filter(|s| route_key::present(s, crate::backend::dsh_balance::KEY_LABEL))?;
    match route_key::for_use(store, crate::backend::dsh_balance::KEY_LABEL, agent, "deepseek harness", USED_IN_CONTAINER) {
        Ok(key) => Some(key.value),
        Err(e) => {
            tracing::warn!(agent, error = %e, "the Vault's DeepSeek key could not be read for a container start");
            None
        }
    }
}

/// The Vault's activity line for the key put in a container agent's credential file.
const USED_IN_CONTAINER: &str = "put in the DeepSeek harness's credential store in the agent's container";

/// The file with `KEY_NAME` set to `key`: the line it has, or a new last line. Every other line is kept as it was,
/// so the other credentials the harness keeps there survive. The key is written as a YAML scalar; one that is not
/// plain (it holds punctuation YAML reads, a `#` among them) is quoted. The text ends with a newline, as the
/// harness's own file does, so a file written here is a whole line and not one waiting for a last line.
pub fn merge(old: &str, key: &str) -> String {
    let mut out: Vec<String> = Vec::with_capacity(old.lines().count() + 1);
    let mut replaced = false;
    for line in old.lines() {
        if line_name(line) == Some(KEY_NAME) {
            out.push(format!("{KEY_NAME}: {}", scalar(key)));
            replaced = true;
        } else {
            out.push(line.to_string());
        }
    }
    if !replaced {
        out.push(format!("{KEY_NAME}: {}", scalar(key)));
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// The name a `KEY: value` line stores under, if it is one: its text before the first colon, trimmed. Comment and
/// empty lines have none.
fn line_name(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let (name, rest) = trimmed.split_once(':')?;
    (rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t')).then_some(name.trim())
}

/// The value a `KEY_NAME:` line in `text` holds, unquoted. `None` when there is no such line.
fn value_in(text: &str) -> Option<String> {
    text.lines().find(|line| line_name(line) == Some(KEY_NAME)).map(|line| {
        let after = line.trim_start().split_once(':').map(|(_, rest)| rest).unwrap_or("");
        unquoted(after.trim())
    })
}

/// `value` without the quotes a YAML scalar may have, and with its escapes read back (the ones [`scalar`] writes).
fn unquoted(value: &str) -> String {
    if let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        }
        return out;
    }
    value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')).unwrap_or(value).to_string()
}

/// `key` as a YAML scalar: plain when it is only characters YAML reads as text, double-quoted otherwise.
fn scalar(key: &str) -> String {
    let plain = !key.is_empty()
        && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '+' | '/' | '='))
        && !key.starts_with('-')
        && !key.starts_with('.');
    if plain {
        return key.to_string();
    }
    let mut out = String::with_capacity(key.len() + 2);
    out.push('"');
    for c in key.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Puts `key` in the credential file of `home`, making the home when it is not there. The file is replaced in one
/// step (a temporary file of its own in the same folder, then a rename), so a harness that reloads it never reads half
/// of one, and a second writer — a launch beside a Vault-change sync — gets a staging file of its own instead of
/// sharing one. It is readable by its owner only from the moment it exists.
fn write(home: &Path, key: &str) -> Result<(), String> {
    if key.trim().is_empty() {
        return Err("the Vault's DeepSeek key is empty".to_string());
    }
    std::fs::create_dir_all(home).map_err(|e| format!("{} could not be made: {e}", home.display()))?;
    let file = path(home);
    let old = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{} could not be read: {e}", file.display())),
    };
    if value_in(&old).as_deref() == Some(key) {
        return Ok(());
    }
    let text = merge(&old, key);
    if text == old {
        return Ok(());
    }
    let temp = file.with_file_name(format!(".credentials.agentmux-{}.tmp", uuid::Uuid::new_v4()));
    if let Err(e) = write_private(&temp, &text) {
        let _ = std::fs::remove_file(&temp);
        return Err(e);
    }
    std::fs::rename(&temp, &file).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("{} could not be replaced: {e}", file.display())
    })
}

/// `text` in `path`, a new file its owner alone may read: made 0600 by the open itself on unix, so the key is never in
/// a file another local user could read, not even for the moment before its permissions are set.
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| format!("{} could not be made: {e}", path.display()))?;
        file.write_all(text.as_bytes()).map_err(|e| format!("{} could not be written: {e}", path.display()))?;
        file.sync_all().map_err(|e| format!("{} could not be flushed: {e}", path.display()))
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, text).map_err(|e| format!("{} could not be written: {e}", path.display()))
    }
}

/// Writes the Vault's DeepSeek key for a launch whose environment names its home, if it has one. A failure is
/// logged and the launch goes on: the harness runs signed out and says it has no key, as it did before.
pub fn at_launch(store: Option<&Store>, env: &std::collections::HashMap<String, String>, agent: &str) {
    let (Some(store), Some(home)) = (store, env.get("DSH_HOME")) else { return };
    if home.trim().is_empty() {
        return;
    }
    match sync(store, Path::new(home.trim()), agent) {
        Ok(Synced::Written) => tracing::info!(agent, "the Vault's DeepSeek key is in the harness's credential store"),
        Ok(Synced::NoKeyInVault) => {}
        Err(e) => tracing::warn!(agent, error = %e, "the Vault's DeepSeek key could not be written for the launch"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::vault::seal;

    fn store_with_key() -> (Store, String) {
        seal::use_test_key();
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        let entry: crate::backend::vault::NewEntry = serde_json::from_value(serde_json::json!({
            "kind": "api-key", "label": crate::backend::dsh_balance::KEY_LABEL, "parts": { "value": "sk-deepseek-test-0123456789" },
        }))
        .unwrap();
        let id = crate::backend::vault::create(&store, entry).unwrap();
        (store, id)
    }

    #[test]
    fn a_key_is_written_into_a_credential_file_that_did_not_exist() {
        let (store, _) = store_with_key();
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(sync(&store, dir.path(), "dee").unwrap(), Synced::Written);
        let text = std::fs::read_to_string(path(dir.path())).unwrap();
        assert_eq!(text, "DEEPSEEK_API_KEY: sk-deepseek-test-0123456789\n");
        assert_eq!(value_in(&text).as_deref(), Some("sk-deepseek-test-0123456789"));
    }

    #[test]
    fn the_other_credentials_of_the_file_are_kept_and_the_key_is_replaced_in_place() {
        let old = "# the harness's own\nDEEPSEEK_API_KEY: sk-old\nOTHER_KEY: other\n";
        let text = merge(old, "sk-new");
        assert_eq!(text, "# the harness's own\nDEEPSEEK_API_KEY: sk-new\nOTHER_KEY: other\n");
        assert_eq!(value_in(&text).as_deref(), Some("sk-new"));
    }

    #[test]
    fn a_file_without_the_key_gets_it_as_a_new_last_line_and_ends_with_a_newline() {
        assert_eq!(merge("OTHER_KEY: other", "sk-new"), "OTHER_KEY: other\nDEEPSEEK_API_KEY: sk-new\n");
        assert_eq!(merge("", "sk-new"), "DEEPSEEK_API_KEY: sk-new\n");
        assert_eq!(merge("OTHER_KEY: other\n", "sk-new"), "OTHER_KEY: other\nDEEPSEEK_API_KEY: sk-new\n");
    }

    #[test]
    fn a_key_with_characters_yaml_reads_is_quoted_and_reads_back() {
        let text = merge("", "sk-#not:a comment");
        assert_eq!(text, "DEEPSEEK_API_KEY: \"sk-#not:a comment\"\n");
        assert_eq!(value_in(&text).as_deref(), Some("sk-#not:a comment"));
    }

    #[test]
    fn a_vault_with_no_deepseek_key_writes_nothing_and_leaves_the_harnesss_own_key_alone() {
        seal::use_test_key();
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path(dir.path()), "DEEPSEEK_API_KEY: sk-from-dsh-web\n").unwrap();
        assert_eq!(sync(&store, dir.path(), "dee").unwrap(), Synced::NoKeyInVault);
        assert_eq!(std::fs::read_to_string(path(dir.path())).unwrap(), "DEEPSEEK_API_KEY: sk-from-dsh-web\n");
    }

    #[test]
    fn a_key_that_is_already_there_is_not_written_again() {
        let (store, _) = store_with_key();
        let dir = tempfile::tempdir().unwrap();
        sync(&store, dir.path(), "dee").unwrap();
        let before = std::fs::metadata(path(dir.path())).unwrap().modified().unwrap();
        sync(&store, dir.path(), "dee").unwrap();
        assert_eq!(std::fs::metadata(path(dir.path())).unwrap().modified().unwrap(), before, "the file is left as it is");
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let (store, _) = store_with_key();
        let dir = tempfile::tempdir().unwrap();
        sync(&store, dir.path(), "dee").unwrap();
        let mode = std::fs::metadata(path(dir.path())).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}
