// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a download in an agent's own browser pane may be saved without a dialog
//! (docs/specs/SPEC_BROWSER_PANE_DOWNLOADS_2026_10_14.md §7.5, D3b). The host decides inside a CEF callback
//! that can't wait for srv, so srv pushes it each pane's workspace (`browser_host_sync`), only for a pane an
//! agent owns and that the person hasn't taken over or been handed. Panes in the Personal profile, which the
//! person may use too, are sent apart: there the host saves only a download that follows the agent's own
//! action, and the person's own keeps the dialog. The host adds `downloads/` itself and checks the folder
//! before writing. Each download, saved or refused, is a row in the Audit view (`browser_dialog`).

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::server::AppState;

/// The setting that turns it off: the person is asked in the dialog as before. On unless false.
pub(crate) const SETTING: &str = "browser:downloadagentsave";

pub(crate) fn enabled(extra: &HashMap<String, Value>) -> bool {
    extra.get(SETTING).and_then(|v| v.as_bool()).unwrap_or(true)
}

/// Pane -> workspace, as the host is sent it.
pub(crate) struct Workdirs {
    /// Panes apart from the person: any download is saved.
    pub any: Value,
    /// Panes in the Personal profile: only a download that follows the agent's own action.
    pub after_agent: Value,
}

/// The panes that may save into a workspace: owned by an agent that has one, and not left out (handed to the
/// person, or not readable). `owners` is (pane, workspace), the workspace empty when the agent has none.
fn workdirs_for(owners: &[(String, String)], left_out: &[String], as_person: &[String], on: bool) -> Workdirs {
    let mut any = serde_json::Map::new();
    let mut after_agent = serde_json::Map::new();
    for (pane, workdir) in owners {
        if !on || workdir.is_empty() || left_out.contains(pane) {
            continue;
        }
        let to = if as_person.contains(pane) { &mut after_agent } else { &mut any };
        to.insert(pane.clone(), json!(workdir));
    }
    Workdirs { any: Value::Object(any), after_agent: Value::Object(after_agent) }
}

/// The folder an agent with `working_directory` (blank for a new agent) and `name` runs in, as its launch has it.
fn agents_folder(working_directory: &str, name: &str) -> String {
    let folder = if working_directory.trim().is_empty() {
        crate::backend::storage::agents::default_agent_working_dir(name)
    } else {
        working_directory.to_string()
    };
    crate::backend::base::expand_home_dir_safe(&folder).to_string_lossy().to_string()
}

/// Whether the pane with `meta` browses as the person (no identity of its own): the Personal profile.
fn browses_as_the_person(meta: &crate::backend::obj::MetaMapType) -> bool {
    crate::server::browser_identity::browsing_as(meta) == "personal"
}

/// What the host is sent: pane -> its owner's workspace on this computer (a container agent's `/workspace` is
/// bound from the same folder).
pub(crate) fn workdirs(state: &AppState, owned: &[String], handed: &[String]) -> Workdirs {
    let on = enabled(&state.config_watcher.get_full_config().settings.extra);
    // A pane we can't read is left out like a handed one: the dialog stays.
    let mut left_out: Vec<String> = handed.to_vec();
    let mut as_person: Vec<String> = Vec::new();
    for pane in owned {
        match state.mstore.get::<crate::backend::obj::Block>(pane).ok().flatten() {
            Some(b) if browses_as_the_person(&b.meta) => as_person.push(pane.clone()),
            Some(_) => {}
            None => left_out.push(pane.clone()),
        }
    }
    let owners: Vec<(String, String)> = owned
        .iter()
        .map(|pane| {
            let workdir = crate::server::browser_owner::owner_of(pane)
                .and_then(|agent| crate::backend::agent_resolve::resolve_agent_id(&state.mstore, &agent).ok())
                .and_then(|id| state.mstore.agent_def_get(&id).ok().flatten())
                .map(|def| agents_folder(&def.working_directory, &def.name))
                .unwrap_or_default();
            (pane.clone(), workdir)
        })
        .collect();
    workdirs_for(&owners, &left_out, &as_person, on)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owners() -> Vec<(String, String)> {
        vec![
            ("p1".into(), "/w/a".into()),
            ("p2".into(), "/w/b".into()),
            ("p3".into(), String::new()),
        ]
    }

    #[test]
    fn only_a_pane_with_a_workspace_that_is_not_handed_over_may_save_without_asking() {
        let w = workdirs_for(&owners(), &["p2".to_string()], &[], true);
        assert_eq!(w.any, json!({ "p1": "/w/a" }));
        assert_eq!(w.after_agent, json!({}));
    }

    #[test]
    fn a_personal_pane_is_sent_apart_from_the_panes_that_save_any_download() {
        let w = workdirs_for(&owners(), &[], &["p2".to_string()], true);
        assert_eq!((w.any, w.after_agent), (json!({ "p1": "/w/a" }), json!({ "p2": "/w/b" })));
    }

    #[test]
    fn a_new_agent_with_no_working_directory_saves_into_the_folder_it_runs_in() {
        let folder = agents_folder("", "Quill");
        assert!(folder.replace('\\', "/").ends_with("/agents/quill"), "{folder}");
    }

    #[test]
    fn a_pane_in_the_personal_profile_is_the_person_s_and_a_pane_with_its_own_jar_is_not() {
        let meta = |identity: Option<&str>| {
            let mut m = crate::backend::obj::MetaMapType::new();
            if let Some(i) = identity {
                m.insert(crate::server::browser_identity::IDENTITY_META_KEY.to_string(), json!(i));
            }
            m
        };
        assert!(browses_as_the_person(&meta(None)));
        assert!(!browses_as_the_person(&meta(Some("incognito:0123456789abcdef"))));
        assert!(!browses_as_the_person(&meta(Some("profile:agent-posa"))));
    }

    #[test]
    fn the_setting_turns_it_off_and_is_on_by_default() {
        let off = workdirs_for(&owners(), &[], &["p2".to_string()], false);
        assert_eq!((off.any, off.after_agent), (json!({}), json!({})));
        let mut extra = HashMap::new();
        assert!(enabled(&extra));
        extra.insert(SETTING.to_string(), json!(false));
        assert!(!enabled(&extra));
        extra.insert(SETTING.to_string(), json!(true));
        assert!(enabled(&extra));
    }
}
