// The steps `agent.open` runs, called one at a time (agent_open_steps.rs). Nothing here installs a CLI,
// starts a controller, touches the real auth directory or reaches the network.

use super::agent_open_steps::*;
use super::*;
use crate::backend::storage::agents::test_agent_def;

fn claude() -> &'static providers::ProviderConfig {
    providers::get_provider("claude").expect("the claude provider")
}

fn store_with(def: &mut AgentDefinition) -> Store {
    let store = Store::open_in_memory().unwrap();
    store.agent_def_insert(def).unwrap();
    store
}

fn set_content(store: &Store, agent_id: &str, kind: &str, content: &str) {
    store
        .agent_content_set(&AgentContent { agent_id: agent_id.to_string(), content_type: kind.to_string(), content: content.to_string(), updated_at: 0 })
        .unwrap();
}

#[test]
fn launch_env_has_the_agents_identity_and_auth_and_the_definitions_variables_never_override_auth() {
    let mut def = test_agent_def("agent-env-1", "Env One", "claude", "host", 1, "");
    let store = store_with(&mut def);
    let auth_var = claude().auth_config_dir_env_var;
    set_content(&store, "agent-env-1", "env", &format!("FOO=bar\n{auth_var}=/evil\n"));

    let env = launch_env(&store, &def, claude(), "/auth/dir", "env-one", "persistent").unwrap();

    assert_eq!(env["AGENTMUX_AGENT_ID"], "env-one");
    assert_eq!(env["MUXBUS_AGENT_ID"], "env-one");
    assert_eq!(env["FOO"], "bar");
    if !auth_var.is_empty() {
        assert_eq!(env[auth_var], "/auth/dir");
    }
    assert!(!env.contains_key("CLAUDE_CODE_EXIT_AFTER_STOP_DELAY"), "a persistent controller has no exit delay");
}

#[test]
fn a_subprocess_controller_gets_the_exit_delay() {
    let mut def = test_agent_def("agent-env-2", "Env Two", "claude", "host", 1, "");
    let store = store_with(&mut def);
    let env = launch_env(&store, &def, claude(), "/auth/dir", "env-two", "subprocess").unwrap();
    assert_eq!(env["CLAUDE_CODE_EXIT_AFTER_STOP_DELAY"], "30000");
}

#[test]
fn pane_identity_meta_names_the_agent_and_keeps_one_colour_across_opens() {
    let mut def = test_agent_def("agent-meta-1", "Meta One", "claude", "host", 1, "");
    def.container_image = "img:1".to_string();
    def.container_volumes = r#"[{"host":"/a","container":"/b"}]"#.to_string();
    let store = store_with(&mut def);
    set_content(&store, "agent-meta-1", "ui:zoom", "1.5");

    let first = pane_identity_meta(&store, &def, claude());
    assert_eq!(first["view"], "agent");
    assert_eq!(first["agentId"], "agent-meta-1");
    assert_eq!(first["agentName"], "Meta One");
    assert_eq!(first["agentIcon"], "wand-magic-sparkles", "the default icon");
    assert_eq!(first["agent:container_image"], "img:1");
    assert_eq!(first["agent:container_volumes"], def.container_volumes);
    assert_eq!(first["term:zoom"], 1.5);
    let color = first["frame:activebordercolor"].as_str().unwrap().to_string();
    assert_eq!(store.agent_content_get("agent-meta-1", "ui:color").unwrap().unwrap().content, color, "the colour is stored");

    let second = pane_identity_meta(&store, &def, claude());
    assert_eq!(second["frame:activebordercolor"], color.as_str());
}

#[test]
fn add_launch_meta_sets_the_command_and_lets_the_callers_keys_win() {
    let mut meta = MetaMapType::new();
    meta.insert("view".to_string(), json!("agent"));
    let mut extra = MetaMapType::new();
    extra.insert("cmd:cwd".to_string(), json!("/from/the/caller"));
    let launch = LaunchMeta {
        controller_type: "persistent",
        cli_path: "/bin/claude",
        seeded: crate::backend::agent_runtime::seed_launch("claude", vec!["--x".to_string()], ""),
        pane_flags: "",
        work_dir: "/work/launch-1",
        env_vars: serde_json::Map::new(),
        resume_session_id: Some("sess-9"),
        extra_meta: extra,
    };
    add_launch_meta(&mut meta, claude(), launch);
    assert_eq!(meta["controller"], "persistent");
    assert_eq!(meta["cmd"], "/bin/claude");
    assert_eq!(meta["agent:sessionid"], "sess-9");
    assert_eq!(meta["cmd:cwd"], "/from/the/caller");
}

#[test]
fn routing_id_prefers_the_stored_slug_and_work_dir_the_set_directory() {
    let mut def = test_agent_def("agent-route-1", "Route One", "claude", "host", 1, "");
    def.slug = "route-one-stable".to_string();
    assert_eq!(routing_id(&def), "route-one-stable");
    def.slug.clear();
    assert_eq!(routing_id(&def), agentmux_common::slug::path_slug("Route One"));

    def.working_directory = "/work/route-1".to_string();
    assert_eq!(agent_work_dir(&def), "/work/route-1");
    def.working_directory.clear();
    assert_eq!(agent_work_dir(&def), crate::backend::storage::agents::default_agent_working_dir("Route One"));
}

#[test]
fn a_host_agent_opens_persistent_and_a_container_agent_opens_a_subprocess() {
    let host = test_agent_def("agent-ct-1", "Host", "claude", "host", 1, "");
    assert_eq!(open_controller_type(&host, claude()).unwrap(), "persistent");
    let container = test_agent_def("agent-ct-2", "Boxed", "claude", "container", 1, "");
    assert_eq!(open_controller_type(&container, claude()).unwrap(), "subprocess");
}

#[tokio::test]
async fn nothing_is_resumed_when_there_is_no_shared_registry() {
    let mut def = test_agent_def("agent-resume-1", "Resume One", "claude", "host", 1, "");
    let store = store_with(&mut def);
    assert_eq!(resume_session_for(&store, &def).await, None);
}

#[tokio::test]
async fn filling_a_pane_that_is_missing_or_not_an_empty_agent_pane_is_refused() {
    let state = crate::server::tests::test_state();
    let missing = uuid::Uuid::new_v4().to_string();
    let err = fill_existing_pane(&state, &missing, json!({})).await.unwrap_err();
    assert_eq!(err, format!("agent.open: no such pane: {missing}"));

    let mut term = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    term.meta.insert("view".to_string(), json!("term"));
    state.mstore.insert(&mut term).unwrap();
    let err = fill_existing_pane(&state, &term.oid, json!({})).await.unwrap_err();
    assert_eq!(err, "agent.open: the target pane is not an empty agent pane");
}

#[test]
fn a_block_with_no_controller_has_status_init() {
    assert_eq!(launch_status("no-such-block-open"), "init");
}

/// A state whose shared definition store is a folder of its own.
fn state_with_shared_definitions() -> (AppState, tempfile::TempDir) {
    let state = crate::server::tests::test_state();
    let dir = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(std::sync::Arc::new(crate::registry::DefinitionStore::open(dir.path().join("definitions")).unwrap()));
    (state, dir)
}

#[tokio::test]
async fn an_agent_whose_shared_record_a_newer_agentmux_wrote_is_not_opened_from_the_older_copy_here_and_is_left_as_it_is() {
    let (state, dir) = state_with_shared_definitions();
    let mut def = test_agent_def("nova-id", "Nova", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    assert!(pick_openable_agent(&state, "nova-id").is_ok(), "it opens while its record is one this build reads");
    let path = dir.path().join("definitions").join("nova-id.json");
    let newer = serde_json::to_vec_pretty(&json!({ "schema_version": 2, "data": { "id": "nova-id", "name": "Nova", "provider": "claude", "added_later": [1, 2] } })).unwrap();
    std::fs::write(&path, &newer).unwrap();
    let refused = pick_openable_agent(&state, "nova-id").unwrap_err();
    assert!(refused.starts_with("DEFINITION_UNREADABLE:") && refused.contains("Nova") && refused.contains("newer AgentMux"), "{refused}");
    assert!(refused.contains("can be deleted"), "{refused}");
    assert_eq!(std::fs::read(&path).unwrap(), newer, "byte for byte, the field this build has never seen included");
}

#[tokio::test]
async fn an_agent_with_no_row_here_whose_record_cannot_be_read_still_has_a_name_and_a_reason() {
    let (state, dir) = state_with_shared_definitions();
    let newer = json!({ "schema_version": 3, "data": { "id": "far-id", "name": "Faraway", "provider": "codex" } });
    std::fs::write(dir.path().join("definitions").join("far-id.json"), serde_json::to_vec_pretty(&newer).unwrap()).unwrap();
    let stand_ins = state.mstore.agent_def_unreadable_stand_ins();
    assert_eq!(stand_ins.len(), 1, "{stand_ins:?}");
    assert_eq!((stand_ins[0].id.as_str(), stand_ins[0].name.as_str(), stand_ins[0].provider.as_str()), ("far-id", "Faraway", "codex"));
    assert!(stand_ins[0].description.contains("newer AgentMux"), "{}", stand_ins[0].description);
    assert_eq!((stand_ins[0].auto_start, stand_ins[0].restart_on_crash), (0, 0), "a stand-in never starts by itself");
    assert!(state.mstore.agent_def_list().unwrap().iter().all(|d| d.id != "far-id"), "it is not in the list that starts and edits agents");
    // Asked for by its id or its name, it is refused with why, not reported as not found.
    for asked in ["far-id", "faraway"] {
        let refused = pick_openable_agent(&state, asked).unwrap_err();
        assert!(refused.starts_with("DEFINITION_UNREADABLE:") && refused.contains("Faraway") && refused.contains("newer AgentMux"), "{asked}: {refused}");
    }
    assert!(pick_openable_agent(&state, "nobody").unwrap_err().contains("AGENT_NOT_FOUND"), "a name that is nobody's is still not found");
}

#[test]
fn a_harness_this_version_does_not_have_is_said_in_one_sentence_and_a_known_one_is_not() {
    assert_eq!(providers::harness_unusable_reason("claude"), None);
    let unknown = providers::harness_unusable_reason("a-harness-from-the-future").unwrap();
    assert!(unknown.contains("a-harness-from-the-future") && unknown.contains("does not have") && unknown.contains("delete it"), "{unknown}");
    let retired = providers::harness_unusable_reason("antigravity").unwrap();
    assert!(retired.contains("no longer available"), "a harness AgentMux retired keeps its own sentence: {retired}");
}


/// A program that answers `usage` the way agy does signed in (exit 0 with the quota) or signed out (exit 1, "Please sign in").
#[cfg(unix)]
fn fake_agy(dir: &std::path::Path, signed_in: bool) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(if signed_in { "agy-in" } else { "agy-out" });
    let body = if signed_in { "echo 'Weekly Limit Remaining 99%'" } else { "echo 'Error: Please sign in to view account usage.' >&2; exit 1" };
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

/// The environment's own answers about Google Cloud, so a runner's do not reach the test.
#[cfg(unix)]
fn clear_gcloud_env() {
    for name in ["CLOUDSDK_CORE_PROJECT", "GOOGLE_APPLICATION_CREDENTIALS", "CLOUDSDK_CONFIG"] {
        std::env::remove_var(name);
    }
}

/// A gcloud configuration folder, with a project and Application Default Credentials, or neither.
#[cfg(unix)]
fn gcloud_dir(project: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    if let Some(project) = project {
        std::fs::create_dir_all(dir.path().join("configurations")).unwrap();
        std::fs::write(dir.path().join("configurations").join("config_default"), format!("[core]\nproject = {project}\n")).unwrap();
        std::fs::write(dir.path().join("application_default_credentials.json"), "{}").unwrap();
    }
    dir
}

/// The launch of an agy agent carries Google Cloud's variables only when agy has no sign-in of its own and this computer has
/// the credentials and a project; a route the person chose, and any other harness, are left as they are.
#[cfg(unix)]
#[tokio::test]
async fn an_agy_agent_launches_with_the_cloud_route_only_when_it_has_no_sign_in_of_its_own() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let (signed_in, signed_out) = (fake_agy(dir.path(), true), fake_agy(dir.path(), false));
    let (with_cloud, without) = (gcloud_dir(Some("p-found")), gcloud_dir(None));
    let agy = providers::get_provider("agy").expect("the agy provider");
    clear_gcloud_env();
    let launch = |env: &[(&str, &str)]| env.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect::<serde_json::Map<_, _>>();
    let names = |m: &serde_json::Map<String, serde_json::Value>| {
        let mut k: Vec<_> = m.keys().cloned().collect();
        k.sort();
        k
    };

    std::env::set_var("CLOUDSDK_CONFIG", with_cloud.path());
    let mut own = launch(&[]);
    apply_agy_signin(agy, &signed_in, &mut own).await;
    let mut cloud = launch(&[]);
    apply_agy_signin(agy, &signed_out, &mut cloud).await;
    let mut by_hand = launch(&[("GEMINI_API_KEY", "vault:k")]);
    apply_agy_signin(agy, &signed_out, &mut by_hand).await;
    let mut other = launch(&[]);
    apply_agy_signin(claude(), &signed_out, &mut other).await;
    std::env::set_var("CLOUDSDK_CONFIG", without.path());
    let mut asks = launch(&[]);
    apply_agy_signin(agy, &signed_out, &mut asks).await;
    std::env::remove_var("CLOUDSDK_CONFIG");

    assert!(own.is_empty(), "agy's own sign-in is used as it is");
    assert_eq!(names(&cloud), ["AGY_ADC_AUTH", "GOOGLE_CLOUD_LOCATION", "GOOGLE_CLOUD_PROJECT", "GOOGLE_CLOUD_QUOTA_PROJECT"]);
    assert_eq!((cloud["GOOGLE_CLOUD_PROJECT"].as_str(), cloud["AGY_ADC_AUTH"].as_str()), (Some("p-found"), Some("true")));
    assert_eq!(names(&by_hand), ["GEMINI_API_KEY"], "the key the person set is the route");
    assert!(other.is_empty(), "another harness is not touched");
    assert!(asks.is_empty(), "neither: nothing is set, and the panel asks the person to sign in");
}

/// An agent on Antigravity CLI with no copy of it on this computer is told where AgentMux looked and where Google's own
/// installer is, never a path inside AgentMux's version folder, and nothing is installed.
#[tokio::test]
async fn an_agy_agent_with_no_agy_on_this_computer_is_told_where_it_looked_and_where_to_get_it() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let agy = providers::get_provider("agy").expect("the agy provider");
    let found_on_this_machine = crate::server::cli_handlers::locate_provider_cli("agy").await.is_some();
    let mut def = test_agent_def("agy-missing", "Agy Missing", "agy", "host", 1, "");
    let store = store_with(&mut def);

    let result = resolve_cli_path(&store, &def.id, agy).await;
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

    if found_on_this_machine {
        assert!(result.is_ok(), "{result:?}");
    } else {
        let err = result.unwrap_err();
        assert!(err.starts_with("CLI_NOT_AVAILABLE") && err.contains("PATH") && err.contains("https://antigravity.google/cli"), "{err}");
        let folder = providers::known_install_paths("agy")[0].display().to_string();
        assert!(err.contains(&folder), "names where it looked: {err}");
        assert!(!err.contains("node_modules") && !err.contains("versions"), "no path inside AgentMux's own folder: {err}");
        assert!(!home.path().join("cli").exists(), "nothing was installed");
    }
}

/// An agent made to run the copy on this computer gets that copy or an error saying so: never an install of AgentMux's own.
/// `dsh` is a harness AgentMux installs itself, so a missing copy would otherwise start an install.
#[tokio::test]
async fn an_agent_that_runs_the_copy_on_this_computer_is_refused_rather_than_given_an_install() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let dsh = providers::get_provider("dsh").expect("the dsh provider");
    let found_on_this_machine = crate::server::cli_handlers::locate_system_cli("dsh").await.is_some();
    let mut def = test_agent_def("omarchy-dsh", "Omarchy Dsh", "dsh", "host", 1, "");
    let store = store_with(&mut def);
    store.agent_cli_source_set(&def.id, crate::backend::storage::agent_cli_source::AgentCliSource::System).unwrap();

    let result = resolve_cli_path(&store, &def.id, dsh).await;
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

    if found_on_this_machine {
        // This machine has dsh: the answer is its own path, which is still not an install.
        assert!(result.is_ok(), "{result:?}");
    } else {
        let err = result.unwrap_err();
        assert!(err.starts_with("CLI_NOT_AVAILABLE") && err.contains("this computer"), "{err}");
        assert!(!home.path().join("cli").exists(), "nothing was installed");
    }
}
