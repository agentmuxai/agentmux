use super::*;
use crate::backend::memory::dream_runners::Caps;
use crate::backend::memory::dream_select::reason;
use serde_json::json;

fn extra(pairs: &[(&str, Value)]) -> HashMap<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

fn route_cfg(route: &str, model: &str) -> RunnerConfig {
    RunnerConfig {
        id: "r1".into(),
        kind: Kind::Route,
        harness: String::new(),
        route: route.into(),
        connection: String::new(),
        model: model.into(),
        credential: Credential::Vault { label: None },
        caps: Caps::default(),
        spend_down: false,
    }
}

fn harness_cfg(harness: &str) -> RunnerConfig {
    RunnerConfig {
        id: "h1".into(),
        kind: Kind::Harness,
        harness: harness.into(),
        route: String::new(),
        connection: String::new(),
        model: "m".into(),
        credential: Credential::Own,
        caps: Caps::default(),
        spend_down: false,
    }
}

fn need(level: Privacy) -> Need<'static> {
    Need { kind: PassKind::Personal, agent_level: level, agent_on_deepseek: false, proposer_maker: None, autonomous: false, max_window_percent: 90, now_ms: 0 }
}

#[test]
fn a_route_runner_has_no_tools_so_its_hard_tool_switch_is_true_and_it_is_metered_at_its_routes_level() {
    let model = crate::backend::model_gateway::catalog::route("bedrock").unwrap().default_model;
    let r = runner_of(&extra(&[]), &route_cfg("bedrock", model), false);
    assert!(r.hard_tool_switch);
    assert_eq!((r.level, r.quota, r.test_fresh, r.own_account), (Privacy::Private, Quota::Metered, None, false));
    assert!(!r.maker.is_empty(), "the maker is read from the catalog");
}

#[test]
fn the_hard_tool_switch_of_a_harness_runner_is_the_adapters_so_claude_has_one_and_muse_has_none() {
    let claude = runner_of(&extra(&[]), &harness_cfg("claude"), false);
    let muse = runner_of(&extra(&[]), &harness_cfg("muse"), false);
    assert!(claude.hard_tool_switch);
    assert!(!muse.hard_tool_switch, "only a preset keeps Muse's tools off, so it is not a hard switch");
    assert_eq!((claude.maker.as_str(), muse.maker.as_str()), ("anthropic", "meta"));
}

#[test]
fn a_harness_with_no_adapter_counts_as_having_no_hard_switch() {
    assert!(!runner_of(&extra(&[]), &harness_cfg("nonesuch"), false).hard_tool_switch);
}

#[test]
fn a_muse_runner_is_kept_out_of_a_pass_until_a_fresh_test_passes_and_a_claude_runner_is_not() {
    let runners = [runner_of(&extra(&[]), &harness_cfg("muse"), false), {
        let mut c = runner_of(&extra(&[]), &harness_cfg("claude"), false);
        c.id = "c1".into();
        c
    }];
    let steps = plan(&runners, Role::Proposer, &need(Privacy::Limited), Order::Fixed).steps;
    assert_eq!(steps[0].refused, Some(reason::NOT_TESTED));
    assert_eq!(steps[1].refused, None);
}

#[test]
fn a_harness_runner_on_the_agents_own_account_is_marked_so_and_uses_its_providers_level() {
    let r = runner_of(&extra(&[("provider:privacy:claude", json!("limited"))]), &harness_cfg("claude"), true);
    assert!(r.own_account && r.capped);
    assert_eq!(r.level, Privacy::Limited, "the person's setting is what counts");
}

#[test]
fn a_deepseek_runner_is_marked_on_a_harness_and_on_a_route() {
    assert!(runner_of(&extra(&[]), &harness_cfg("dsh"), false).deepseek);
    assert!(!runner_of(&extra(&[]), &harness_cfg("claude"), false).deepseek);
}

#[test]
fn the_vault_label_names_the_key_and_any_other_credential_names_none() {
    let mut cfg = route_cfg("openrouter", "m");
    cfg.credential = Credential::Vault { label: Some("spare".into()) };
    assert_eq!(key_label(&cfg), Some("spare"));
    cfg.credential = Credential::Vault { label: None };
    assert_eq!(key_label(&cfg), None);
    cfg.credential = Credential::Own;
    assert_eq!(key_label(&cfg), None);
}


fn ctx(checkers: Vec<RunnerConfig>, answered_by: &str, level: Privacy) -> Ctx {
    Ctx {
        proposers: Vec::new(),
        checkers,
        mode: Some(Mode::Autonomous),
        answered: Mutex::new((!answered_by.is_empty()).then(|| Answered { maker: answered_by.to_string(), cfg: route_cfg("bedrock", "m") })),
        trusted: Arc::new(AtomicBool::new(true)),
        held: Mutex::new(Vec::new()),
        assistant: tokio::sync::Mutex::new(HashMap::new()),
        short: None,
        state: None,
        own: super::super::dream_harness_call::OwnAccount::unset(),
        extra: extra(&[]),
        dream_id: "d1".into(),
        agent_id: "agent-a".into(),
        kind: PassKind::Personal,
        agent_level: level,
        agent_on_deepseek: false,
        autonomous: true,
        now_ms: 1_800_000_000_000,
    }
}

#[test]
fn a_walk_that_goes_away_without_finishing_ends_its_passs_hold_on_the_sweep() {
    use crate::server::assistant::dream_inflight::{is_assistant_pass, note_pass};
    let mut walk = ctx(Vec::new(), "", Privacy::Private);
    walk.dream_id = "d-walk-dropped".into();
    note_pass("d-walk-dropped");
    assert!(is_assistant_pass("d-walk-dropped"));
    drop(walk);
    assert!(!is_assistant_pass("d-walk-dropped"), "a panic or an abort drops the walk, and the sweep may take the dream");
}

#[tokio::test]
async fn a_walk_that_goes_away_closes_the_tasks_its_pass_made_for_assistants() {
    use crate::backend::storage::work_queue::work_state;
    use crate::server::assistant::entry::Entry;
    let state = crate::server::tests::test_state();
    let entry = Entry {
        id: "conn_abcd1234".into(),
        name: "Claude".into(),
        vendor: "claude".into(),
        scopes: vec!["dreams:propose".into()],
        status: "active".into(),
        created_at: 0,
        last_used_at: None,
        paused_for: None,
        paused_until: None,
        expires_at: None,
        home: None,
    };
    let work_id = crate::server::assistant::dream_pass::make_task(&state, &entry).unwrap();
    let mut walk = ctx(Vec::new(), "", Privacy::Private);
    walk.dream_id = "d-walk-dropped-tasks".into();
    walk.state = Some(state.clone());
    walk.assistant.lock().await.insert(entry.id.clone(), work_id.clone());
    drop(walk);
    let item = state.work_store.work_queue_get(&work_id).unwrap().unwrap();
    assert_eq!(item.state, work_state::CANCELLED, "a panic or an abort leaves no open task for the assistant to claim");
}

fn runs(state: &AppState) -> Vec<crate::backend::storage::dream_runs::DreamRun> {
    state.id_store.dream_runs_of("d1").unwrap()
}

#[tokio::test]
async fn a_checker_of_the_maker_that_answered_is_kept_out_on_record_and_no_check_is_made() {
    let state = crate::server::tests::test_state();
    let model = crate::backend::model_gateway::catalog::route("bedrock").unwrap().default_model;
    let maker = family_of("bedrock", model).unwrap();
    let c = ctx(vec![route_cfg("bedrock", model)], maker, Privacy::Private);
    let failed = walk_check(&state, &c, "prompt".into()).await.unwrap_err();
    assert!(failed.skip, "nothing is approved and the pass waits");
    assert_eq!(failed.reason, reason::SAME_MAKER);
    let rows = runs(&state);
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].role.as_str(), rows[0].outcome.as_str(), rows[0].reason.as_str()), ("checker", "skipped", reason::SAME_MAKER));
}

#[tokio::test]
async fn a_pass_whose_proposer_never_answered_has_no_maker_to_differ_from_so_no_checker_is_called() {
    let state = crate::server::tests::test_state();
    let model = crate::backend::model_gateway::catalog::route("bedrock").unwrap().default_model;
    let c = ctx(vec![route_cfg("bedrock", model)], "", Privacy::Private);
    let failed = walk_check(&state, &c, "prompt".into()).await.unwrap_err();
    assert_eq!(failed.reason, reason::MAKER_UNKNOWN);
    assert_eq!(runs(&state)[0].outcome, "skipped");
}

#[tokio::test]
async fn a_checker_that_would_see_more_than_its_level_allows_is_kept_out_with_the_privacy_code() {
    let state = crate::server::tests::test_state();
    // OpenRouter is limited; the notes are private: the floor keeps it out whatever its maker.
    let model = crate::backend::model_gateway::catalog::route("openrouter").unwrap().default_model;
    let c = ctx(vec![route_cfg("openrouter", model)], "anthropic", Privacy::Private);
    let failed = walk_check(&state, &c, "prompt".into()).await.unwrap_err();
    assert_eq!(failed.reason, reason::PRIVACY_REFUSED);
}

#[tokio::test]
async fn a_harness_checker_of_another_maker_is_recorded_as_not_walked_yet_and_approves_nothing() {
    let state = crate::server::tests::test_state();
    let mut c = ctx(vec![harness_cfg("claude")], "meta", Privacy::Limited);
    // A pass that waits for a person needs no lab result, so the harness step is the one that stops it.
    c.autonomous = false;
    let failed = walk_check(&state, &c, "prompt".into()).await.unwrap_err();
    assert!(failed.skip);
    assert_eq!(failed.reason, HARNESS_NOT_WALKED);
    assert_eq!(runs(&state)[0].harness, "claude");
}

#[test]
fn a_pass_checks_only_when_its_group_lists_a_checker_and_its_mode_asks_for_one() {
    let model = crate::backend::model_gateway::catalog::route("bedrock").unwrap().default_model;
    let mut c = ctx(vec![route_cfg("bedrock", model)], "", Privacy::Private);
    assert!(c.checks());
    c.mode = None;
    assert!(!c.checks(), "wait for me: no second check");
    c.mode = Some(Mode::Review);
    c.checkers.clear();
    assert!(!c.checks(), "a mode with no checker to read the pass is not a check");
}

#[test]
fn the_groups_mode_wins_then_the_setting_and_with_neither_a_pass_waits_for_review() {
    assert_eq!(mode_of(Some("review"), Some(Mode::Autonomous), true), Some(Mode::Review));
    assert_eq!(mode_of(Some("autonomous"), None, false), Some(Mode::Autonomous));
    assert_eq!(mode_of(None, Some(Mode::Review), false), Some(Mode::Review));
    assert_eq!(mode_of(None, None, true), Some(Mode::Review), "nothing chosen: the person reviews, nothing is applied on its own");
    assert_eq!(mode_of(None, Some(Mode::Autonomous), true), Some(Mode::Review), "a default the setting resolved is not a choice");
    assert_eq!(mode_of(None, Some(Mode::Autonomous), false), Some(Mode::Autonomous), "a chosen mode stands");
}

#[test]
fn a_group_that_waits_for_the_person_and_a_setting_turned_off_have_no_second_check() {
    assert_eq!(mode_of(Some("wait"), Some(Mode::Autonomous), true), None);
    assert_eq!(mode_of(None, None, false), None, "an explicit off is a choice");
}

#[test]
fn a_checker_with_no_lab_result_is_kept_in_for_a_pass_that_waits_for_a_person_and_out_of_an_autonomous_one() {
    let model = crate::backend::model_gateway::catalog::route("bedrock").unwrap().default_model;
    let runners = [runner_of(&extra(&[]), &route_cfg("bedrock", model), false)];
    let asked = |autonomous| plan(&runners, Role::Checker, &Need { proposer_maker: Some("openai"), autonomous, ..need(Privacy::Private) }, Order::Fixed).steps[0].refused;
    assert_eq!(asked(false), None);
    assert_eq!(asked(true), Some(reason::TRUST_REVIEW_ONLY));
}

#[tokio::test]
async fn what_a_failed_proposer_attempt_cost_is_kept_until_the_result_is_recorded_then_added_to_it() {
    use crate::backend::storage::dreams::DreamResult;
    let state = crate::server::tests::test_state();
    let store = &state.id_store;
    store.dream_insert(&Dream::queued("d1", memory_kind::PERSONAL, "agent-a", trigger::NIGHTLY, 1)).unwrap();
    let c = ctx(Vec::new(), "", Privacy::Private);
    let spent = ModelAnswer { text: String::new(), model: "m".into(), account_id: "a".into(), input_tokens: 100, output_tokens: 20, cost_usd: Some(0.5) };
    let mut failed = CallFailed { reason: "cut off".into(), spent: Some(spent), skip: false };
    count_spent(&state, &c, &mut failed);
    assert!(failed.spent.is_none(), "the failure no longer carries what is counted");
    assert_eq!(store.dream_get("d1").unwrap().unwrap().input_tokens, 0, "held while no proposer has answered");
    // The answering call's result is recorded over the totals, then the held cost is added.
    store.dream_set_result("d1", &DreamResult { model: "m".into(), input_tokens: 10, output_tokens: 5, cost: Some(0.25), ..Default::default() }).unwrap();
    c.add_held_spend(&state);
    let got = store.dream_get("d1").unwrap().unwrap();
    assert_eq!((got.input_tokens, got.output_tokens), (110, 25));
    assert!((got.cost_usd - 0.75).abs() < 1e-9 && got.cost_known);
    c.add_held_spend(&state);
    assert_eq!(store.dream_get("d1").unwrap().unwrap().input_tokens, 110, "added once");
}

fn assistant_cfg(connection: &str) -> RunnerConfig {
    RunnerConfig {
        id: "a1".into(),
        kind: Kind::Assistant,
        harness: String::new(),
        route: String::new(),
        connection: connection.into(),
        model: "assistant".into(),
        credential: Credential::Own,
        caps: Caps::default(),
        spend_down: false,
    }
}

#[tokio::test]
async fn an_assistant_that_is_not_a_live_connection_is_recorded_as_kept_out_and_the_pass_waits() {
    let state = crate::server::tests::test_state();
    let mut c = ctx(Vec::new(), "", Privacy::Limited);
    c.proposers = vec![assistant_cfg("conn_nobody")];
    let failed = walk(&state, &c, "prompt".into()).await.unwrap_err();
    assert!(failed.skip, "{}", failed.reason);
    let rows = runs(&state);
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].role.as_str(), rows[0].kind.as_str(), rows[0].outcome.as_str(), rows[0].reason.as_str()), ("proposer", "assistant", "skipped", "assistant_not_connected"));
    assert!(c.assistant.lock().await.is_empty(), "no task was made for a connection that is not there");
}

/// A live connection that may be offered passes.
fn live_connection(id: &str) -> crate::server::assistant::entry::Entry {
    let entry = crate::server::assistant::entry::Entry {
        id: id.into(),
        name: "Claude".into(),
        vendor: "claude".into(),
        scopes: vec!["dreams:propose".into()],
        status: "active".into(),
        created_at: 0,
        last_used_at: None,
        paused_for: None,
        paused_until: None,
        expires_at: None,
        home: None,
    };
    crate::server::assistant::roster::remember_also(&entry);
    entry
}

#[tokio::test]
async fn a_prompt_too_long_for_an_assistant_puts_nothing_on_its_board_and_goes_on_at_once() {
    use crate::server::assistant::dream_ask::MAX_PROMPT;
    let state = crate::server::tests::test_state();
    let mut c = ctx(Vec::new(), "", Privacy::Limited);
    c.dream_id = "d-walk-too-long".into();
    c.proposers = vec![assistant_cfg(&live_connection("conn_too_long").id)];
    let walked = tokio::time::timeout(std::time::Duration::from_secs(5), walk(&state, &c, "x".repeat(MAX_PROMPT + 1)));
    let failed = walked.await.expect("nobody is waited for").unwrap_err();
    assert!(failed.reason.contains("longer than an assistant can be shown"), "{}", failed.reason);
    assert!(c.assistant.lock().await.is_empty(), "no task was made");
}

/// The pass of a memory of 60 notes of 1 KB, more than an assistant can be shown.
fn large_pass<'a>(files: &'a [crate::backend::memory::dream_proposal::MemoryFile]) -> crate::backend::memory::dream_runner::Pass<'a> {
    crate::backend::memory::dream_runner::Pass {
        dream_id: "d-walk-short",
        memory_kind: "personal",
        files,
        sessions: &[],
        protected: &[],
        caps: crate::backend::memory::dream_prompt::Caps::default(),
        max_file_bytes: 10_000,
        lessons: false,
        offers: &[],
        today: "2026-12-16",
        targets: &[],
        source_agent: "agent-a",
        held: &[],
        pointers: &[],
        routing: false,
        global_titles: &[],
        short: None,
    }
}

#[tokio::test(start_paused = true)]
async fn an_assistant_is_handed_a_prompt_it_can_be_shown_and_any_other_runner_the_whole_one() {
    use crate::backend::memory::dream_proposal::MemoryFile;
    use crate::backend::storage::work_queue::ClaimFilter;
    use crate::server::assistant::dream_ask::MAX_PROMPT;
    use crate::server::assistant::dream_exchange::{exchange, Next};
    let state = crate::server::tests::test_state();
    let entry = live_connection("conn_short");
    let files: Vec<MemoryFile> = (0..60).map(|i| MemoryFile { name: format!("n{i}.md"), hash: format!("h{i}"), text: "x".repeat(1000) }).collect();
    let short = Arc::new(Short::of(&large_pass(&files), MAX_PROMPT).unwrap());
    let mut c = ctx(Vec::new(), "", Privacy::Limited).with_short(Some(short.clone()));
    c.dream_id = "d-walk-short".into();
    c.proposers = vec![assistant_cfg(&entry.id)];
    let whole = "y".repeat(MAX_PROMPT + 1);
    assert!(c.short_for(&route_cfg("bedrock", "m"), &whole).is_none(), "a route runner reads the pass's own prompt");
    assert!(c.short_for(&c.proposers[0], "a prompt that fits").is_none());

    let every = std::time::Duration::from_secs(1);
    let assistant = async {
        let task = loop {
            if let Some(id) = c.assistant.lock().await.get(&entry.id).cloned() {
                break id;
            }
            tokio::time::sleep(every).await;
        };
        let filter = ClaimFilter { agent_id: entry.holder(), ..Default::default() };
        state.work_store.work_claim_one(&task, &filter, agentmux_common::time::now_ms(), 60_000).unwrap().unwrap();
        loop {
            if let Next::Got { prompt: Some(p), .. } = exchange().next(&task) {
                exchange().submit(&task, 1, "{}".into());
                break p;
            }
            tokio::time::sleep(every).await;
        }
    };
    let both = async { tokio::join!(walk(&state, &c, whole), assistant) };
    let (answer, shown) = tokio::time::timeout(every * 600, both).await.expect("the assistant is handed a prompt");
    assert_eq!(answer.unwrap().text, "{}");
    assert!(shown.len() <= MAX_PROMPT && shown == short.prompt());
    assert!(short.is_answered(), "the pass holds the answer against the notes the assistant was shown");
}

#[tokio::test]
async fn a_conversation_history_or_global_pass_is_never_offered_to_an_assistant() {
    let state = crate::server::tests::test_state();
    for kind in [PassKind::History, PassKind::Global] {
        let mut c = ctx(Vec::new(), "", Privacy::Limited);
        c.kind = kind;
        c.proposers = vec![assistant_cfg("conn_x")];
        let failed = walk(&state, &c, "prompt".into()).await.unwrap_err();
        assert!(failed.skip);
        assert_eq!(failed.reason, reason::PRIVACY_REFUSED, "the floor for a pass that is not one agent's own notes keeps it out");
        // And if the rules were ever bypassed, the call itself refuses.
        let direct = assistant_call(&state, &c, &c.proposers[0], "prompt".into()).await.unwrap_err();
        assert_eq!(direct.reason, "assistant_personal_notes_only");
    }
}

#[tokio::test]
async fn a_runner_whose_calls_report_no_cost_still_reaches_its_day_cap_by_its_tokens() {
    use crate::backend::memory::dream_runner::ModelAnswer;
    use crate::backend::storage::dream_runs::role;
    use crate::backend::storage::dreams::{memory_kind, trigger, Dream};
    let state = crate::server::tests::test_state();
    let now = 1_800_000_000_000;
    state.id_store.dream_insert(&Dream::queued("d1", memory_kind::PERSONAL, "a", trigger::NIGHTLY, now)).unwrap();
    let mut cfg = harness_cfg("claude");
    cfg.id = "capped-claude".into();
    cfg.model = "claude-haiku-5-5".into();
    cfg.caps.agent_day_usd = Some(0.5);
    let runner = rec::harness_runner(&extra(&[]), role::PROPOSER, &cfg.id, "claude", &cfg.model, "own");
    let answer = |tokens| Ok(ModelAnswer { text: String::new(), model: cfg.model.clone(), account_id: String::new(), input_tokens: tokens, output_tokens: 0, cost_usd: None });
    rec::record(&state.id_store, "d1", 1, &runner, now - 2, now - 1, &answer(10));
    assert!(!capped(&state, &cfg, "a", now), "a few tokens are far under half a dollar");
    // A million input tokens of Haiku at the key route's price is a dollar, though the call reported no cost.
    rec::record(&state.id_store, "d1", 2, &runner, now - 2, now - 1, &answer(1_000_000));
    assert!(capped(&state, &cfg, "a", now));
    assert!(!capped(&state, &cfg, "another-agent", now), "the cap is the agent's own spend of the day");
}

#[test]
fn a_runner_with_a_lower_input_cap_than_the_prompt_is_not_sent_it() {
    let prompt = "x".repeat(2_200);
    // 2,200 bytes at the measured 2.2 bytes a token is 1,000 tokens.
    let mut cfg = harness_cfg("claude");
    assert!(!over_input_cap(&cfg, &prompt), "no cap of its own: the pass's cap built the prompt");
    cfg.caps.max_input_tokens = Some(1_000);
    assert!(!over_input_cap(&cfg, &prompt), "a prompt exactly at the cap fits");
    cfg.caps.max_input_tokens = Some(999);
    assert!(over_input_cap(&cfg, &prompt));
    assert_eq!(reason::INPUT_CAP, "input_cap");
}
