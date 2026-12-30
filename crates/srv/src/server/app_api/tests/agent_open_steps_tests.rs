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

/// My Agents was open before the agent's first run and went on saying that it never ran.
#[tokio::test]
async fn the_open_lists_are_told_of_an_agents_first_run_only() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let state = crate::server::tests::test_state();
    let mut def = test_agent_def("agent-first-run", "First Run", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let told = std::sync::Arc::new(AtomicUsize::new(0));
    let count = told.clone();
    state.broker.add_observer(std::sync::Arc::new(move |e: &crate::backend::mps::MuxEvent| {
        if e.event == "agents:changed" {
            count.fetch_add(1, Ordering::SeqCst);
        }
    }));
    for _ in 0..2 {
        record_launch_and_tell(&state, "agent-first-run", &uuid::Uuid::new_v4().to_string(), "/home/u/agents/first-run").unwrap();
    }
    assert_eq!(told.load(Ordering::SeqCst), 1);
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
fn an_agent_with_no_auth_dir_gets_no_config_dir_variable_of_ours() {
    let mut def = test_agent_def("agent-env-3", "Env Three", "claude", "host", 1, "");
    let store = store_with(&mut def);
    let env = launch_env(&store, &def, claude(), "", "env-three", "persistent").unwrap();
    assert!(!env.contains_key(claude().auth_config_dir_env_var), "the CLI uses the login the person already has");
    assert_eq!(env["AGENTMUX_AGENT_ID"], "env-three", "everything else is the same");
}

#[test]
fn only_omarchys_own_copy_of_claude_codex_and_grok_signs_in_at_home() {
    use crate::backend::storage::agent_cli_source::AgentCliSource;
    let pi = providers::get_provider("pi").expect("the pi provider");
    let mut def = test_agent_def("agent-home-1", "Home One", "claude", "host", 1, "");
    let store = store_with(&mut def);
    assert!(!signs_in_at_home(&store, &def, claude()), "AgentMux's own copy keeps its own config dir");
    store.agent_cli_source_set(&def.id, AgentCliSource::System).unwrap();
    // True on an Omarchy computer and nowhere else (`omarchy_tests` covers both on a made-up one).
    assert_eq!(signs_in_at_home(&store, &def, claude()), crate::backend::omarchy::Roots::here().is_omarchy());
    assert!(!signs_in_at_home(&store, &def, pi), "Pi has no account switching in Omarchy");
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
    assert_eq!(first["agentIcon"], "robot", "the default icon");
    assert_eq!(first["agent:container_image"], "img:1");
    assert_eq!(first["agent:container_volumes"], def.container_volumes);
    assert_eq!(first["term:zoom"], 1.5);
    let color = first["frame:activebordercolor"].as_str().unwrap().to_string();
    assert_eq!(store.agent_content_get("agent-meta-1", "ui:color").unwrap().unwrap().content, color, "the colour is stored");

    let second = pane_identity_meta(&store, &def, claude());
    assert_eq!(second["frame:activebordercolor"], color.as_str());
    assert_eq!(first["backdrop"]["kind"], "builtin", "born with a backdrop in its border's hue");
    assert_eq!(second["backdrop"], first["backdrop"]);
}

/// One agent in two installs that share `dir`: the shared definition is the newer install's, and the store returned has an
/// older row of it with no colour.
fn older_install(dir: &std::path::Path, db: &std::path::Path, newer_color: Option<&str>) -> (Store, AgentDefinition, crate::registry::DefinitionStore) {
    let definitions = || crate::registry::DefinitionStore::open(dir.to_path_buf()).unwrap();
    let mut new = test_agent_def("agent-two", "New name", "claude", "host", 1, "");
    new.working_directory = "/new".to_string();
    let newer = Store::open_in_memory().unwrap();
    newer.set_def_registry(std::sync::Arc::new(definitions()));
    newer.agent_def_insert(&mut new).unwrap();
    set_content(&newer, "agent-two", "agentmd", "new instructions");
    if let Some(color) = newer_color {
        set_content(&newer, "agent-two", "ui:color", color);
    }
    let mut old = test_agent_def("agent-two", "Old name", "claude", "host", 1, "");
    old.working_directory = "/old".to_string();
    let older = Store::open(db).unwrap();
    older.agent_def_insert(&mut old).unwrap();
    set_content(&older, "agent-two", "agentmd", "old instructions");
    older.set_def_registry(std::sync::Arc::new(definitions()));
    (older, old, definitions())
}

/// The shared definition without its colour and its backdrop (given the same way), and the colour it has.
fn shared_definition(shared: &crate::registry::DefinitionStore) -> (serde_json::Value, Option<String>) {
    let mut record = shared.get("agent-two").unwrap().unwrap();
    let color = record.data.content.iter().find(|b| b.content_type == "ui:color").map(|b| b.content.clone());
    record.data.content.retain(|b| b.content_type != "ui:color" && b.content_type != "ui:backdrop");
    (serde_json::to_value(&record).unwrap(), color)
}

#[test]
fn a_default_colour_adds_only_itself_to_a_newer_shared_definition() {
    let dir = tempfile::tempdir().unwrap();
    let (older, def, shared) = older_install(&dir.path().join("definitions"), &dir.path().join("objects.db"), None);
    let (before, none) = shared_definition(&shared);
    assert_eq!((&before["data"]["name"], none), (&json!("New name"), None));

    let meta = pane_identity_meta(&older, &def, claude());

    let (after, color) = shared_definition(&shared);
    assert_eq!(after, before, "the newer name, folder and instructions stay");
    assert_eq!(color.as_deref(), meta["frame:activebordercolor"].as_str());
    assert_eq!(older.agent_content_get("agent-two", "ui:color").unwrap().map(|c| c.content), color);
}

#[test]
fn a_colour_the_shared_definition_has_is_used_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (older, def, shared) = older_install(&dir.path().join("definitions"), &dir.path().join("objects.db"), Some("#336699"));
    let before = shared_definition(&shared);

    let meta = pane_identity_meta(&older, &def, claude());

    assert_eq!(meta["frame:activebordercolor"], "#336699");
    assert_eq!(shared_definition(&shared), before);
}

#[test]
fn nothing_is_saved_when_the_colour_could_not_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("objects.db");
    let (older, def, shared) = older_install(&dir.path().join("definitions"), &db, None);
    let raw = rusqlite::Connection::open(&db).unwrap();
    // A blob where text belongs: the row is there and its read fails.
    raw.execute("INSERT INTO db_agent_content (agent_id, content_type, content, updated_at) VALUES ('agent-two', 'ui:color', x'ff', 1)", []).unwrap();
    assert!(older.agent_content_get("agent-two", "ui:color").is_err());
    let before = shared_definition(&shared);

    let meta = pane_identity_meta(&older, &def, claude());

    assert!(crate::backend::agent_color::is_valid_agent_color(meta["frame:activebordercolor"].as_str().unwrap()), "the pane has a colour");
    assert_eq!(shared_definition(&shared), before);
    let kept: Vec<u8> = raw.query_row("SELECT content FROM db_agent_content WHERE content_type = 'ui:color'", [], |row| row.get(0)).unwrap();
    assert_eq!(kept, [0xff]);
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

/// A container agent of a harness that has no copy in the container (agy here, and Codex, which is not ACP) is refused with
/// where it runs, one wording for all, not opened as a Claude turn that dies with "claude: command not found" (#49916) or a
/// signed-out card with a Working timer that never ends. One that does run there is driven by ACP.
#[test]
fn a_container_agent_of_a_harness_with_no_container_copy_is_refused_and_one_with_a_copy_is_not() {
    let agy = providers::get_provider("agy").expect("agy is a provider");
    let boxed = test_agent_def("agent-ct-agy", "Boxed agy", "agy", "container", 1, "");
    let why = open_controller_type(&boxed, agy).unwrap_err();
    assert!(why.contains("agy runs on this computer, not in a container") && why.contains("Native"), "{why}");
    let codex = providers::get_provider("codex").expect("codex is a provider");
    let boxed_codex = test_agent_def("agent-ct-codex", "Boxed codex", "codex", "container", 1, "");
    let why = open_controller_type(&boxed_codex, codex).unwrap_err();
    assert_eq!(why, "codex runs on this computer, not in a container. Set this agent's runtime to Native to run it.");
    let codex_on_host = test_agent_def("agent-ct-codex2", "Host codex", "codex", "host", 1, "");
    assert!(open_controller_type(&codex_on_host, codex).is_ok());
    let on_host = test_agent_def("agent-ct-agy2", "Host agy", "agy", "host", 1, "");
    assert_eq!(open_controller_type(&on_host, agy).unwrap(), "acp");
    let hermes = providers::get_provider("hermes").expect("hermes is a provider");
    let boxed_hermes = test_agent_def("agent-ct-hermes", "Boxed hermes", "hermes", "container", 1, "");
    assert_eq!(open_controller_type(&boxed_hermes, hermes).unwrap(), "acp");
}

#[tokio::test]
async fn nothing_is_resumed_when_there_is_no_shared_registry() {
    let mut def = test_agent_def("agent-resume-1", "Resume One", "claude", "host", 1, "");
    let store = store_with(&mut def);
    assert_eq!(resume_session_for(&store, &def).await, None);
}

#[tokio::test]
async fn a_conversation_ended_on_purpose_is_not_replaced_by_an_older_records_session() {
    use crate::registry::{NamedAgentRecord, NamedAgentRecordV1, Registry};
    let mut def = test_agent_def("agent-resume-2", "Resume Two", "claude", "host", 1, "");
    let store = store_with(&mut def);
    let dir = tempfile::tempdir().unwrap();
    let registry = std::sync::Arc::new(Registry::open(dir.path().join("registry")).unwrap());
    store.set_registry(registry.clone());
    let record = |id: &str, session: Option<&str>, launched: i64| NamedAgentRecord {
        schema_version: 3,
        data: NamedAgentRecordV1 {
            instance_id: id.to_string(),
            instance_name: id.to_string(),
            definition_id: "agent-resume-2".to_string(),
            identity_id: Some("default".to_string()),
            memory_id: None,
            session_id: session.map(String::from),
            working_dir: id.to_string(),
            source_agents_base: None,
            created_at_ms: 1,
            last_launched_at_ms: launched,
            created_by_version: "(test)".to_string(),
            last_launched_by_version: "(test)".to_string(),
        },
    };

    registry.upsert(&record("older", Some("s-old"), 1)).unwrap();
    // A newer launch with no session yet says nothing: the older conversation is still the one.
    registry.upsert(&record("newer", None, 2)).unwrap();
    assert_eq!(resume_session_for(&store, &def).await.as_deref(), Some("s-old"));
    // Ended on purpose: nothing to resume, not the one before it, and not what the agent's own row still says.
    registry.upsert(&record("newer", Some(""), 2)).unwrap();
    let row = crate::backend::storage::InstanceUpdate { session_id: Some("s-row".to_string()), ..Default::default() };
    store.instance_update_partial("agent-resume-2", &row).unwrap().expect("the agent's row");
    assert_eq!(resume_session_for(&store, &def).await, None);
    assert_eq!(newest_session(&store, &def.id), None, "nor does a change of account take it for the newest");
}

/// A moved, imported or spawned agent has no name in the shared registry, so no record there: its row holds the session.
#[tokio::test]
async fn an_agent_with_no_record_in_the_registry_resumes_the_session_in_its_own_row() {
    use crate::backend::storage::InstanceUpdate;
    use crate::registry::Registry;
    let mut def = test_agent_def("agent-resume-3", "Resume Three", "codex", "host", 1, "");
    let store = store_with(&mut def);
    let dir = tempfile::tempdir().unwrap();
    store.set_registry(std::sync::Arc::new(Registry::open(dir.path().join("registry")).unwrap()));
    let save = |sid: &str| store.instance_update_partial("agent-resume-3", &InstanceUpdate { session_id: Some(sid.to_string()), ..Default::default() }).unwrap().expect("the agent's row");
    assert_eq!(resume_session_for(&store, &def).await, None, "no session yet");
    assert!(save("s-row").instance_name.is_empty(), "it has no name row");
    assert_eq!(resume_session_for(&store, &def).await.as_deref(), Some("s-row"));
    save("");
    assert_eq!(resume_session_for(&store, &def).await, None, "ended on purpose");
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

fn peer(address: &str, hostname: &str, agents: &[&str]) -> crate::backend::lan::discovery::LanInstance {
    serde_json::from_value(json!({
        "instance_id": hostname, "hostname": hostname, "version": "0.60.99", "address": address, "port": 29700, "auth_key": address,
        "agents": agents, "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": ""
    }))
    .unwrap()
}

#[tokio::test]
async fn an_agent_that_runs_on_another_computer_is_refused_with_that_computers_name() {
    let mut state = crate::server::tests::test_state();
    state.hostname = "here".to_string();
    state.lan_discovery.seed_peers_for_test(vec![
        peer("192.0.2.1", "attic", &["Wilma", "Twin"]),
        peer("192.0.2.2", "cellar", &["Twin", "Ada", "Zed-Bot", "Zed-3"]),
        peer("192.0.2.3", "here", &["Nearby"]),
    ]);
    let refused = |wanted: &str| pick_openable_agent(&state, wanted).unwrap_err();
    assert_eq!(refused("wilma"), "AGENT_ELSEWHERE: Wilma runs on attic");
    assert_eq!(refused("twin"), "AGENT_ELSEWHERE: Twin runs on attic and cellar");
    // A computer lists an agent by the name messages use, not by its display name.
    for (wanted, listed) in [("Zed Bot", "Zed-Bot"), ("zed bot", "Zed-Bot"), ("Zed#3", "Zed-3"), ("zed-3", "Zed-3")] {
        assert_eq!(refused(wanted), format!("AGENT_ELSEWHERE: {listed} runs on cellar"), "{wanted}");
    }
    assert_eq!(refused("nearby"), "AGENT_ELSEWHERE: Nearby runs in another AgentMux on this computer");
    assert!(refused("nobody").starts_with("AGENT_NOT_FOUND: "), "{}", refused("nobody"));

    let mut def = test_agent_def("ada-uid", "Ada", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    assert_eq!(pick_openable_agent(&state, "ada").unwrap().id, "ada-uid", "the one here is opened");
}

#[test]
fn a_harness_this_version_does_not_have_is_said_in_one_sentence_and_a_known_one_is_not() {
    assert_eq!(providers::harness_unusable_reason("claude"), None);
    let unknown = providers::harness_unusable_reason("a-harness-from-the-future").unwrap();
    assert!(unknown.contains("a-harness-from-the-future") && unknown.contains("does not have") && unknown.contains("delete it"), "{unknown}");
    let retired = providers::harness_unusable_reason("antigravity").unwrap();
    assert!(retired.contains("no longer available"), "a harness AgentMux retired keeps its own sentence: {retired}");
}

/// An agent on Antigravity CLI with no copy of it on this computer is told where AgentMux looked and where Google's own
/// installer is, never a path inside AgentMux's version folder. What the lookup found is given here, so what this
/// computer has installed does not matter.
#[tokio::test]
async fn an_agy_agent_with_no_agy_on_this_computer_is_told_where_it_looked_and_where_to_get_it() {
    let agy = providers::get_provider("agy").expect("the agy provider");

    let err = cli_path_from_lookup(agy, None).await.unwrap_err();

    assert!(err.starts_with("CLI_NOT_AVAILABLE") && err.contains("PATH") && err.contains("https://antigravity.google/cli"), "{err}");
    let folder = providers::known_install_paths("agy")[0].display().to_string();
    assert!(err.contains(&folder), "names where it looked: {err}");
    assert!(!err.contains("node_modules") && !err.contains("versions"), "no path inside AgentMux's own folder: {err}");
}

/// The person's own copy is the answer as it is: it needs none of AgentMux's folders, which a test program has not got.
#[tokio::test]
async fn an_agy_that_is_on_this_computer_is_run_from_where_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join(if cfg!(windows) { "agy.exe" } else { "agy" });
    std::fs::write(&copy, b"").unwrap();
    let copy = copy.to_string_lossy().into_owned();
    let agy = providers::get_provider("agy").expect("the agy provider");

    assert_eq!(cli_path_from_lookup(agy, Some(copy.clone())).await, Ok(copy));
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

#[test]
fn a_sealed_environment_that_cannot_be_opened_stops_the_launch() {
    let mut def = test_agent_def("agent-env-3", "Env Three", "claude", "host", 1, "");
    let store = store_with(&mut def);
    // A cell no key opens: the launch must say so, not start the agent without its environment.
    set_content(&store, "agent-env-3", "env", "agentmux-sealed-env:1:00ff");
    let err = launch_env(&store, &def, claude(), "/auth/dir", "env-three", "persistent").unwrap_err();
    assert!(err.contains("Env Three") && err.contains("Vault key"), "{err}");
}
