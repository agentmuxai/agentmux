use super::*;
use crate::ambient;
use crate::backend::rpc_types::RpcContext;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    register_session_activity_summary(engine, state);
    register_session_next_prompt_suggestion(engine, state);
    register_session_resume_preflight_handler(engine, state);
    register_session_archive_handler(engine, state);
    register_session_restore_handler(engine, state);
    register_session_export_handler(engine, state);
}

fn register_session_resume_preflight_handler(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_SESSION_RESUME_PREFLIGHT, move |cmd: CommandSessionResumePreflightData, _ctx| {
        let state = state.clone();
        async move { resume_preflight(&state, cmd).await }
    });
}

/// `session:resume_preflight` — read-only, mutates nothing, spawns nothing.
///
/// The pane calls this on mount so it can say whether the conversation it's
/// displaying will actually be continued, instead of the user finding out by
/// typing and watching the transcript clear
/// (`crate::backend::resume_preflight`'s module doc).
pub(crate) async fn resume_preflight(
    state: &AppState,
    cmd: CommandSessionResumePreflightData,
) -> Result<SessionResumePreflightResult, String> {
    let mstore = state.mstore.clone();
    // Needed to resolve an identity-bound pane's REAL config dir — see
    // `preflight_input_from_meta`.
    let id_store = state.id_store.clone();
    let identity_store = state.identity_store.clone();
    // The pane's own transcript, for the session its rendered history belongs to.
    let filestore = state.filestore.clone();

    let block = mstore
        .must_get::<Block>(&cmd.block_id)
        .map_err(|e| format!("session:resume_preflight: {e}"))?;

    let bound_config_dir = crate::identity::resolver::resolve_bound_oauth_config_dir(
        &mstore,
        &id_store,
        &identity_store,
        &cmd.block_id,
    );
    // An agent with its own model server runs in its private dir, whatever account is bound.
    let own_dir = crate::backend::spawn_env::endpoint::private_config_dir_of_block(&mstore, &cmd.block_id, &block.meta);
    let mut input = preflight_input_from_meta(&block.meta, own_dir.or(bound_config_dir));
    let session_id_field = obj::meta_get_string(&block.meta, "agent:session_id_field", "session_id");
    let block_id = cmd.block_id.clone();

    // Blocking I/O (a transcript tail read, one `is_file`, at most
    // one `read_dir` of a single directory) off the async runtime's
    // worker threads — small, but a pane open shouldn't be able to
    // stall the reactor on a cold or network-backed home directory.
    let result = tokio::task::spawn_blocking(move || {
        if input.session_id.is_empty() {
            input.history_session_id =
                crate::backend::blockcontroller::persistent::pane_history_session_id(
                    Some(&filestore),
                    Some(&mstore),
                    &block_id,
                    &session_id_field,
                )
                .unwrap_or_default();
        }
        // The head of the agent's chain, for the spawn's resume
        // gate. The UID comes from the pane's agent row, as the
        // spawn env's does (`persisted_agent_identity`).
        let uid = mstore
            .instance_get_active_for_block(&block_id)
            .ok()
            .flatten()
            .map(|instance| instance.id)
            .filter(|uid| !uid.trim().is_empty());
        let gfs = crate::backend::agent_session::global_transcript_store();
        if let (Some(uid), Some(gfs)) = (uid.as_deref().map(str::trim), gfs) {
            input.chain_head = crate::backend::continuity_segments::chain_head(gfs, uid)
                .map(crate::backend::continuity_segments::with_legacy_identity);
            // As the spawn's gate does: a fork with no chain of its
            // own starts from the agent it was forked from.
            if input.chain_head.is_none() {
                input.fork_source = crate::backend::continuity_segments::fork_source_head(&mstore, gfs, uid);
            }
        }
        input.identity_key =
            crate::identity::account_email::identity_key_from_oauth_dir("claude", &input.config_dir);
        crate::backend::resume_preflight::preflight(&input)
    })
    .await
    .map_err(|e| format!("session:resume_preflight: {e}"))?;

    tracing::info!(
        block_id = %cmd.block_id,
        verdict = %result.verdict.as_str(),
        duration_ms = result.duration_ms,
        "session:resume_preflight"
    );

    Ok(SessionResumePreflightResult {
        block_id: cmd.block_id,
        verdict: result.verdict.as_str().to_string(),
        session_id: result.session_id,
        recoverable_session_id: result.recoverable_session_id,
        steps: result
            .steps
            .into_iter()
            .map(|s| ResumePreflightStep {
                id: s.id.to_string(),
                label: s.label,
                ok: s.ok,
                detail: s.detail,
                duration_ms: s.duration_ms,
            })
            .collect(),
        duration_ms: result.duration_ms,
    })
}


/// Lift a block's meta into a [`resume_preflight::PreflightInput`].
///
/// **Every default here must match what the real spawn path uses for the
/// same key**, or the preflight predicts something the spawn won't do —
/// which is worse than not predicting at all, since the pane then states a
/// falsehood confidently.
///
/// `agent:resume_flag` defaulting to `"--resume"` is that rule doing real
/// work (#2833): it was `""` here while all five real spawn-path readers
/// default to `"--resume"` (the persistent and subprocess branches of
/// `agent_handlers/input.rs`'s `run_agent_turn` and of
/// `app_api/agent_io.rs`'s `register_agent_send`, plus the eager-resume path
/// in `eager_resume.rs` — the persistent branch of `run_agent_turn` is the
/// one that builds `PersistentSpawnConfig` for a pane's message send).
/// `agent_open.rs` only started writing the key recently, so any Claude pane
/// created before that and not respawned since has no `agent:resume_flag`
/// at all: the spawn still attaches `--resume`, but the preflight was
/// reporting `Unknown` and silently suppressing the notice for exactly the
/// long-lived panes this feature exists for.
/// `bound_config_dir` is `identity::resolver::resolve_bound_oauth_config_dir`'s
/// answer for this block, and **takes precedence over `cmd:env`** whenever
/// it's `Some` (reagent P1, second pass on PR #2833).
///
/// For an agent bound to an OAuth account, the `cmd:env` snapshot is
/// simply not where the CLI will look: the real spawn resolves the isolated
/// dir dynamically through `inject_identity_env_async` (via
/// `agent_handlers/input.rs`'s `build_persistent_spawn_env`, which
/// `app_api/agent_io.rs`'s `agent_send_spawn_env` also calls), and
/// `reactive.rs` already documents that "identity-bound agents' real
/// `CLAUDE_CONFIG_DIR` is never the stale `cmd:env` snapshot"
/// (`SPEC_SUBAGENT_WATCHER_IDENTITY_BOUND_CONFIG_DIR_2026_08_22.md`).
/// Checking reachability against the wrong directory is worse than not
/// checking: it can warn "fresh" at a pane that will resume perfectly well,
/// or stay quiet at one that's about to lose its conversation.
///
/// `None` — not identity-bound, or a non-OAuth provider — keeps the
/// `cmd:env` read, which is correct for those. Same helper and same
/// precedence order `subagent_watcher` already uses for this exact
/// pre-spawn question.
fn preflight_input_from_meta(
    meta: &crate::backend::obj::MetaMapType,
    bound_config_dir: Option<std::path::PathBuf>,
) -> crate::backend::resume_preflight::PreflightInput {
    // `CLAUDE_CONFIG_DIR` from the block's own `cmd:env` map — the fallback
    // when this pane isn't identity-bound.
    let config_dir = match bound_config_dir {
        Some(dir) => dir.to_string_lossy().to_string(),
        None => crate::backend::blockcontroller::cmd_env_of(meta)
            .remove("CLAUDE_CONFIG_DIR")
            .unwrap_or_default(),
    };
    // The check reads Claude Code's transcripts. Another harness keeps its sessions elsewhere, so there is nothing
    // to look in: the verdict is unknown and the pane says nothing.
    let claude = matches!(obj::meta_get_string(meta, "agentProvider", "").as_str(), "" | "claude");
    let config_dir = if claude { config_dir } else { String::new() };

    crate::backend::resume_preflight::PreflightInput {
        resume_flag: obj::meta_get_string(meta, "agent:resume_flag", "--resume"),
        session_id: obj::meta_get_string(meta, "agent:sessionid", ""),
        working_dir: obj::meta_get_string(meta, "cmd:cwd", ""),
        config_dir,
        history_session_id: String::new(),
        chain_head: None,
        identity_key: None,
        fork_source: None,
    }
}

fn register_session_archive_handler(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_SESSION_ARCHIVE, move |cmd: CommandSessionArchiveData, ctx| {
        let state = state.clone();
        async move { archive_session(&state, &ctx, cmd).await }
    });
}

pub(crate) async fn archive_session(state: &AppState, ctx: &RpcContext, cmd: CommandSessionArchiveData) -> Result<SessionArchiveResult, String> {
    let mstore = state.mstore.clone();
    let filestore = state.filestore.clone();
    let broker = state.broker.clone();

    crate::server::actor::require_own_block_transcript(ctx, &mstore, &cmd.block_id, "a pane's transcript")?;

    tracing::info!(block_id = %cmd.block_id, "session:archive");

    let archive_dir = session_archive::default_archive_dir()
        .ok_or_else(|| "cannot determine home directory".to_string())?;

    // The delete and its announcement under the block's
    // transcript order lock, so no in-flight append's write and
    // event can interleave with them (review of #3636).
    let (archived_bytes, archived_at) =
        crate::backend::transcript::append::with_transcript_order(&cmd.block_id, || {
            let archived = session_archive::archive_session_output(
                &mstore,
                &filestore,
                &cmd.block_id,
                &archive_dir,
            )?;
            // The block's transcript is gone: open panes resync now.
            crate::backend::transcript::append::publish_transcript_changed(
                &broker,
                &cmd.block_id,
                crate::backend::mps::FILE_OP_DELETE,
                &filestore,
                &mstore,
            );
            // The marker now on the block: open panes show the ARCHIVED strip without a reload.
            crate::backend::transcript::append::publish_block_changed(&broker, &mstore, &cmd.block_id);
            Ok::<_, String>(archived)
        })?;

    Ok(SessionArchiveResult { block_id: cmd.block_id, archived_bytes, archived_at })
}

fn register_session_restore_handler(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_SESSION_RESTORE, move |cmd: CommandSessionRestoreData, ctx| {
        let state = state.clone();
        async move { restore_session(&state, &ctx, cmd).await }
    });
}

/// What a Restore answers: what happened, in numbers a pane can say in one line.
fn restore_result(block_id: String, outcome: session_archive::RestoreOutcome) -> SessionRestoreResult {
    match outcome {
        session_archive::RestoreOutcome::Restored { bytes, lines, archived_at_ms } => {
            SessionRestoreResult { block_id, restored_bytes: bytes, outcome: "restored".into(), lines, archived_at_ms }
        }
        session_archive::RestoreOutcome::KeptLive { live_lines, archived_at_ms, .. } => {
            SessionRestoreResult { block_id, restored_bytes: 0, outcome: "kept_live".into(), lines: live_lines, archived_at_ms }
        }
    }
}

pub(crate) async fn restore_session(state: &AppState, ctx: &RpcContext, cmd: CommandSessionRestoreData) -> Result<SessionRestoreResult, String> {
    let mstore = state.mstore.clone();
    let filestore = state.filestore.clone();
    let broker = state.broker.clone();

    crate::server::actor::require_own_block_transcript(ctx, &mstore, &cmd.block_id, "a pane's transcript")?;

    tracing::info!(block_id = %cmd.block_id, "session:restore");

    // The replace and its announcement under the block's
    // transcript order lock (review of #3636): no append's write
    // and event can land between them, so a pane sees every
    // event of the old generation, then the replace, then the
    // new generation's.
    let outcome =
        crate::backend::transcript::append::with_transcript_order(&cmd.block_id, || {
            let restored = session_archive::restore_session_output(
                &mstore,
                &filestore,
                &cmd.block_id,
            )?;
            // Replaced content, a new generation: open panes resync now. A Restore that kept the live transcript
            // replaced nothing, but the pane's source changed with the cleared marker, so it resyncs too.
            crate::backend::transcript::append::publish_transcript_changed(
                &broker,
                &cmd.block_id,
                crate::backend::mps::FILE_OP_REPLACE,
                &filestore,
                &mstore,
            );
            // The marker is gone (a Restore that kept the live transcript clears it too).
            crate::backend::transcript::append::publish_block_changed(&broker, &mstore, &cmd.block_id);
            Ok::<_, String>(restored)
        })?;

    Ok(restore_result(cmd.block_id, outcome))
}

fn register_session_export_handler(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_SESSION_EXPORT, move |cmd: CommandSessionExportData, _ctx| {
        let state = state.clone();
        async move { export_session(&state, cmd).await }
    });
}

pub(crate) async fn export_session(state: &AppState, cmd: CommandSessionExportData) -> Result<SessionExportResult, String> {
    let mstore = state.mstore.clone();
    let filestore = state.filestore.clone();

    tracing::info!(block_id = %cmd.block_id, "session:export");

    let (raw_bytes, line_count) = session_archive::read_session_output(
        &mstore,
        &filestore,
        &cmd.block_id,
    )?;

    let byte_count = raw_bytes.len() as u64;
    // With a path, the file is written here: an AgentMux window has no download handler to do it.
    let content = match cmd.path.as_deref() {
        Some(path) => {
            let path = std::path::Path::new(path);
            if !path.is_absolute() {
                return Err("Not a full path to a file.".to_string());
            }
            agentmux_common::settings_file::write_atomic(path, &raw_bytes).map_err(|e| e.to_string())?;
            String::new()
        }
        None => base64::engine::general_purpose::STANDARD.encode(&raw_bytes),
    };

    Ok(SessionExportResult { content, line_count, byte_count })
}

fn empty_summary_result() -> ActivitySummaryResult {
    ActivitySummaryResult { summary: String::new(), tokens: None }
}

fn register_session_activity_summary(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_SESSION_ACTIVITY_SUMMARY, move |cmd: CommandActivitySummaryData, _ctx| {
        let state = state.clone();
        async move { activity_summary(&state, cmd).await }
    });
}

pub(crate) async fn activity_summary(state: &AppState, cmd: CommandActivitySummaryData) -> Result<ActivitySummaryResult, String> {
    let mstore = state.mstore.clone();
    let filestore = state.filestore.clone();

    // Admit through the Ambient Model Call gateway BEFORE doing any
    // work: a stale (superseded) request does zero FileStore reads
    // or prompt building, not just skips the CLI spawn. `admit` queues
    // the call in the interactive class (`ambient::limits`), raced
    // against cancellation, so a request superseded while queued for
    // a permit never spawns the CLI at all. See
    // docs/specs/SPEC_AMBIENT_MODEL_CALLS_FRAMEWORK_2026_07_03.md.
    let Some(mut slot) = ambient::call::admit(
        &ambient::purpose::ACTIVITY_SUMMARY,
        cmd.block_id.clone(),
        cmd.generation,
    )
    .await
    else {
        return Ok(empty_summary_result());
    };

    let word_target = cmd.word_target.unwrap_or(7).max(3).min(20);

    let block: Block = mstore
        .get(&cmd.block_id)
        .map_err(|e| format!("session:activity_summary: {e}"))?
        .ok_or_else(|| format!("BLOCK_NOT_FOUND: {}", cmd.block_id))?;

    // The user's newest message, verbatim — the frontend passes this
    // directly from the just-submitted TurnStart content, so the
    // common case needs no FileStore read at all. Without one, the
    // session's recent activity is read instead, and shown to the
    // model as activity: it used to be passed off as "The user just
    // said". See
    // docs/specs/SPEC_AMBIENT_PANE_TITLE_OVERALL_GOAL_TRACKING_2026_08_17.md.
    let user_message = cmd
        .user_message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let activity = summary_activity(&filestore, &mstore, &cmd.block_id, cmd.activity);

    // A stored value that is not a real title (a placeholder an older build
    // accepted, such as `(none yet)`) counts as NO title: it is never fed
    // back into the prompt, so it cannot sustain itself. The first draft
    // fed it back as the "current title" and told the model to repeat it.
    let stored_title = obj::meta_get_string(&block.meta, ambient::title::META_TITLE, "");
    let current_title = if ambient::validate::is_usable_title(&stored_title) {
        stored_title
    } else {
        String::new()
    };

    // Nothing to anchor a title on AND nothing new to evaluate —
    // matches the old digest-empty early return.
    if user_message.is_none() && activity.is_none() && current_title.is_empty() {
        slot.abandon(ambient::outcome::Outcome::EmptyDigest);
        return Ok(empty_summary_result());
    }

    let Some(target) = ambient::call::CliTarget::from_meta(&block.meta) else {
        tracing::debug!(block_id = %cmd.block_id, "session:activity_summary: no Claude Code CLI in meta");
        return Ok(empty_summary_result());
    };

    let refresh = cmd.refresh.unwrap_or(false);
    let prompt = ambient::prompt::build_session_title_prompt(
        prompt_anchor(&current_title, refresh),
        user_message.as_deref(),
        activity.as_deref(),
        word_target,
    );
    let limits = ambient::validate::title_limits(word_target);
    let reply = slot
        .run_held(&target, &prompt, |raw| {
            ambient::reply::judge_line(raw, |t| ambient::validate::accept_line(t, &limits))
        })
        .await;

    let stored = store_summary_title(state, &slot, &cmd.block_id, &reply.text, cmd.turn, refresh);
    Ok(ActivitySummaryResult { summary: if stored { reply.text } else { String::new() }, tokens: reply.tokens })
}

/// Stored here, not by the pane: one writer with the recovery sweep,
/// in one transaction, so a rewording never replaces the title and
/// neither writer overwrites what the other stored while its call ran
/// (`ambient::title`). The slot is held until the write, so a newer
/// message's request, admitted while this one ran, supersedes it and
/// this older title is not stored after the newer one.
fn store_summary_title(
    state: &AppState,
    slot: &ambient::call::Slot,
    block_id: &str,
    title: &str,
    turn: Option<u32>,
    refresh: bool,
) -> bool {
    if title.is_empty() {
        return false;
    }
    let still_current = || !slot.is_superseded();
    match ambient::title::store_title(&state.mstore, block_id, title, ambient::title::Replace::IfNews, turn, still_current) {
        Ok(true) => {
            crate::backend::blockcontroller::core::broadcast_block_update(&state.mstore, &state.event_bus, block_id);
            true
        }
        // A refresh judged the session afresh and found the same goal: the title
        // is confirmed as still right, so it stops being asked about at every message.
        // The pane reads the renewed stamp from its block meta, which only a broadcast updates.
        Ok(false) if refresh => {
            match ambient::title::confirm_title(&state.mstore, block_id, title, turn, still_current) {
                Ok(true) => crate::backend::blockcontroller::core::broadcast_block_update(&state.mstore, &state.event_bus, block_id),
                Ok(false) => {}
                Err(e) => tracing::warn!(block_id = %block_id, error = %e, "session:activity_summary: could not confirm the title"),
            }
            false
        }
        Ok(false) => false,
        Err(e) => {
            tracing::warn!(block_id = %block_id, error = %e, "session:activity_summary: could not store the title");
            false
        }
    }
}

/// The session's recent activity for a title call: what the pane sent from its
/// document (any provider), else the output file's tail (Claude-shaped streams
/// only). Read with the user's message too, not only when there is none: a short
/// status question in the middle of new work says nothing about that work, and a
/// title built on the message alone stays on the old topic.
fn summary_activity(
    filestore: &crate::backend::storage::filestore::FileStore,
    mstore: &crate::backend::storage::store::Store,
    block_id: &str,
    pane_entries: Option<Vec<String>>,
) -> Option<String> {
    pane_entries
        .filter(|entries| !entries.is_empty())
        .and_then(|entries| ambient::digest::activity_from_entries(block_id, entries))
        .map(|activity| activity.text)
        .or_else(|| ambient::digest::read_recent_activity_digest(filestore, mstore, block_id))
}

/// The title the model is shown as current. None on a refresh: with nothing to
/// anchor on, "the current title still fits, SKIP" is not the easy answer
/// (`build_session_title_prompt` writes the create form for an empty one).
fn prompt_anchor(current_title: &str, refresh: bool) -> &str {
    if refresh {
        ""
    } else {
        current_title
    }
}

fn empty_suggestion_result() -> NextPromptSuggestionResult {
    NextPromptSuggestionResult { suggestion: String::new(), tokens: None }
}

/// The CLI's own suggestion, after the same safety check as one we wrote. `None` when there
/// is nothing to check, so the model call still runs. A withheld line is an empty suggestion.
fn cli_candidate_result(candidate: Option<&str>) -> Option<NextPromptSuggestionResult> {
    let text = candidate.map(str::trim).filter(|s| !s.is_empty())?;
    Some(NextPromptSuggestionResult {
        suggestion: ambient::validate::accept_next_prompt(text).unwrap_or_default(),
        tokens: None,
    })
}

/// A CLI suggestion is shown only after a statement, the same gate as one we
/// write. `None` when there is no candidate, so the model call still runs. A
/// candidate under a question, an ask-user tool, or no readable turn is empty.
fn cli_candidate_when_stated(
    filestore: &crate::backend::storage::filestore::FileStore,
    mstore: &crate::backend::storage::store::Store,
    cmd: &CommandNextPromptSuggestionData,
) -> Option<NextPromptSuggestionResult> {
    if !cmd.candidate.as_deref().is_some_and(|text| !text.trim().is_empty()) {
        return None;
    }
    let stated = suggestion_activity(filestore, mstore, &cmd.block_id, cmd.activity.clone())
        .is_some_and(|activity| activity.ending == ambient::digest::TurnEnding::Statement);
    cli_candidate_for_ending(cmd.candidate.as_deref(), stated)
}

fn cli_candidate_for_ending(
    candidate: Option<&str>,
    stated: bool,
) -> Option<NextPromptSuggestionResult> {
    candidate.map(str::trim).filter(|text| !text.is_empty())?;
    if !stated {
        return Some(empty_suggestion_result());
    }
    cli_candidate_result(candidate)
}

/// The pane's activity when it sent one, else the output file. A pane read that
/// still ends on the user's message falls through to the file, which may
/// already hold the reply.
fn suggestion_activity(
    filestore: &crate::backend::storage::filestore::FileStore,
    mstore: &crate::backend::storage::store::Store,
    block_id: &str,
    activity: Option<Vec<String>>,
) -> Option<ambient::digest::RecentActivity> {
    match activity.filter(|entries| !entries.is_empty()) {
        Some(entries) => ambient::digest::activity_from_entries(block_id, entries)
            .filter(|activity| activity.ending != ambient::digest::TurnEnding::UserLast)
            .or_else(|| ambient::digest::read_recent_activity(filestore, mstore, block_id)),
        None => ambient::digest::read_recent_activity(filestore, mstore, block_id),
    }
}

fn register_session_next_prompt_suggestion(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_SESSION_NEXT_PROMPT_SUGGESTION, move |cmd: CommandNextPromptSuggestionData, _ctx| {
        let state = state.clone();
        async move { next_prompt_suggestion(&state, cmd).await }
    });
}

pub(crate) async fn next_prompt_suggestion(state: &AppState, cmd: CommandNextPromptSuggestionData) -> Result<NextPromptSuggestionResult, String> {
    // How the suggestion before this one ended, reported by the pane: counted whether or not this
    // request goes on to make a call.
    if let Some(label) = cmd.previous.as_deref().and_then(ambient::suggestion::feedback_label) {
        ambient::outcome::record_feedback(ambient::purpose::NEXT_PROMPT_SUGGESTION.tag, label);
    }
    if let Some(result) = cli_candidate_when_stated(&state.filestore, &state.mstore, &cmd) {
        return Ok(result);
    }
    let mstore = state.mstore.clone();
    let filestore = state.filestore.clone();

    // Same admission discipline and interactive class as activity_summary.
    // Ghost text has a sharper failure mode than the read-only summary
    // (a stale suggestion can put words in the user's mouth), so
    // admitting before any work matters just as much here.
    let Some(slot) = ambient::call::admit(
        &ambient::purpose::NEXT_PROMPT_SUGGESTION,
        cmd.block_id.clone(),
        cmd.generation,
    )
    .await
    else {
        return Ok(empty_suggestion_result());
    };

    let block: Block = mstore
        .get(&cmd.block_id)
        .map_err(|e| format!("session:next_prompt_suggestion: {e}"))?
        .ok_or_else(|| format!("BLOCK_NOT_FOUND: {}", cmd.block_id))?;

    // The pane's own translated conversation when it sent one (any
    // provider); otherwise the output file, which only Claude-shaped
    // streams can be read from.
    // Pane activity that ends at the user's message was taken before the
    // reply reached the pane's document (the turn-end edge can lead the
    // last nodes); the file may already hold the reply.
    let activity = suggestion_activity(&filestore, &mstore, &cmd.block_id, cmd.activity);
    let Some(activity) = activity else {
        slot.abandon(ambient::outcome::Outcome::EmptyDigest);
        return Ok(empty_suggestion_result());
    };
    // The turn ended waiting for the user (a question, a tool that asks
    // them) or before the assistant answered: there is no next
    // instruction to predict, so no call. Asked to judge this itself,
    // the model wrote prose about declining, and it reached the composer.
    if activity.ending != ambient::digest::TurnEnding::Statement {
        slot.abandon(ambient::outcome::Outcome::Gated);
        return Ok(empty_suggestion_result());
    }

    let Some(target) = ambient::call::CliTarget::from_meta(&block.meta) else {
        tracing::debug!(block_id = %cmd.block_id, "session:next_prompt_suggestion: no Claude Code CLI in meta");
        return Ok(empty_suggestion_result());
    };

    // Only the person's own requests are built on, never the assistant's words, a jekt or a note: the
    // list the pane sent when it sent one (even an empty list is the whole source), else those the
    // digest holds that are theirs. With none, nothing is shown (`ambient::suggestion`).
    let requests = match cmd.requests.as_deref() {
        Some(messages) => ambient::suggestion::Requests::from_texts(messages),
        None => ambient::suggestion::Requests::from_digest(&activity.text),
    };
    let Some(requests) = requests else {
        slot.abandon(ambient::outcome::Outcome::EmptyDigest);
        return Ok(empty_suggestion_result());
    };
    // A nudge or a short approval does not say what the work is. Skip the call:
    // the prompt also says to skip, and this check does not depend on the model.
    if !ambient::suggestion::shows_the_work(&requests.last) {
        slot.abandon(ambient::outcome::Outcome::Gated);
        return Ok(empty_suggestion_result());
    }
    // The pane's running goal line, the session title: it moves on when the person moves to a new
    // request. A stored value that is not a real title is not used.
    let stored_goal = obj::meta_get_string(&block.meta, ambient::title::META_TITLE, "");
    let goal = ambient::validate::is_usable_title(&stored_goal).then_some(stored_goal);

    let prompt = ambient::prompt::build_next_prompt_prompt(goal.as_deref(), &requests);
    let reply = slot
        .run(&target, &prompt, |raw| {
            ambient::reply::judge_line(raw, |text| {
                ambient::validate::accept_next_prompt(text).filter(|s| ambient::suggestion::is_grounded(s, &requests, goal.as_deref()))
            })
        })
        .await;

    // The tokens were spent either way, so they are still reported;
    // only the text is withheld when it is not a usable next prompt.
    Ok(NextPromptSuggestionResult { suggestion: reply.text, tokens: reply.tokens })
}

#[cfg(test)]
mod cli_candidate_tests {
    use super::{cli_candidate_for_ending, cli_candidate_result};

    #[test]
    fn a_suggestion_that_asks_to_publish_is_not_shown() {
        let result = cli_candidate_result(Some("Publish the release")).unwrap();
        assert!(result.suggestion.is_empty());
    }

    #[test]
    fn an_ordinary_mention_is_kept() {
        let result = cli_candidate_result(Some("Show me the release notes")).unwrap();
        assert_eq!(result.suggestion, "Show me the release notes");
    }

    #[test]
    fn a_missing_or_blank_candidate_stays_on_the_model_path() {
        assert!(cli_candidate_result(None).is_none());
        assert!(cli_candidate_result(Some("   ")).is_none());
        assert!(cli_candidate_for_ending(None, true).is_none());
        assert!(cli_candidate_for_ending(None, false).is_none());
        assert!(cli_candidate_for_ending(Some("   "), false).is_none());
    }

    #[test]
    fn a_candidate_under_a_question_is_not_shown() {
        for line in ["yes", "go ahead", "Show me the release notes"] {
            let result = cli_candidate_for_ending(Some(line), false).unwrap();
            assert!(result.suggestion.is_empty(), "{line}");
        }
    }

    #[test]
    fn a_candidate_after_a_statement_keeps_the_safety_check() {
        let shown = cli_candidate_for_ending(Some("Show me the release notes"), true).unwrap();
        assert_eq!(shown.suggestion, "Show me the release notes");
        let hidden = cli_candidate_for_ending(Some("Publish the release"), true).unwrap();
        assert!(hidden.suggestion.is_empty());
    }
}


#[cfg(test)]
mod preflight_input_tests {
    use super::preflight_input_from_meta;

    // ── resume-preflight meta extraction (reagent P1 on PR #2833) ────────
    //
    // The divergence these guard: the preflight must read every meta key with
    // the SAME default the real spawn path uses, or it predicts a spawn that
    // won't happen. Unit-testing `preflight` itself (as the rest of the suite
    // does) can't catch that — it takes an explicit `PreflightInput`, so the
    // extraction defaults are exactly the part those tests skip.

    fn meta_of(pairs: &[(&str, serde_json::Value)]) -> crate::backend::obj::MetaMapType {
        let mut m = crate::backend::obj::MetaMapType::new();
        for (k, v) in pairs {
            m.insert(k.to_string(), v.clone());
        }
        m
    }

    /// The regression itself: a Claude pane predating `agent_open.rs` writing
    /// `agent:resume_flag`. The spawn attaches `--resume` via its own default,
    /// so the preflight must not read this as "provider can't resume" and go
    /// silent.
    #[test]
    fn absent_resume_flag_defaults_to_the_same_value_the_spawn_path_uses() {
        let input = preflight_input_from_meta(&meta_of(&[]), None);
        assert_eq!(
            input.resume_flag, "--resume",
            "must match agent_handlers/input.rs:400's default, or the preflight              reports Unknown for panes whose spawn really will --resume",
        );
    }

    /// A provider that genuinely has no resume flag writes an explicit empty
    /// string; that must survive as empty rather than being back-filled with
    /// the default, or the preflight would claim resume support that isn't there.
    #[test]
    fn an_explicitly_empty_resume_flag_is_preserved_not_defaulted() {
        let input = preflight_input_from_meta(&meta_of(&[("agent:resume_flag", serde_json::json!(""))]), None);
        assert_eq!(input.resume_flag, "");
    }

    #[test]
    fn an_explicit_resume_flag_is_read_verbatim() {
        let input = preflight_input_from_meta(&meta_of(&[("agent:resume_flag", serde_json::json!("-r"))]), None);
        assert_eq!(input.resume_flag, "-r");
    }

    #[test]
    fn config_dir_is_read_out_of_the_cmd_env_map() {
        let input = preflight_input_from_meta(&meta_of(&[(
            "cmd:env",
            serde_json::json!({ "CLAUDE_CONFIG_DIR": "/home/dev/.claude", "OTHER": "x" }),
        )]), None);
        assert_eq!(input.config_dir, "/home/dev/.claude");
    }

    /// No `cmd:env` at all, or no `CLAUDE_CONFIG_DIR` within it, must yield an
    /// empty config dir — `preflight` turns that into `Unknown` and stays
    /// silent, which is the correct posture when there's nowhere to look.
    #[test]
    fn a_missing_config_dir_is_empty_rather_than_a_guess() {
        assert_eq!(preflight_input_from_meta(&meta_of(&[]), None).config_dir, "");
        assert_eq!(
            preflight_input_from_meta(&meta_of(&[("cmd:env", serde_json::json!({ "PATH": "/usr/bin" }))]), None)
                .config_dir,
            ""
        );
        assert_eq!(
            preflight_input_from_meta(&meta_of(&[("cmd:env", serde_json::json!("not-an-object"))]), None).config_dir,
            ""
        );
    }

    #[test]
    fn session_id_and_working_dir_default_to_empty() {
        let input = preflight_input_from_meta(&meta_of(&[]), None);
        assert_eq!(input.session_id, "");
        assert_eq!(input.working_dir, "");

        let input = preflight_input_from_meta(&meta_of(&[
            ("agent:sessionid", serde_json::json!("sid-1")),
            ("cmd:cwd", serde_json::json!("/work/dir")),
        ]), None);
        assert_eq!(input.session_id, "sid-1");
        assert_eq!(input.working_dir, "/work/dir");
    }

    /// reagent P1 (second pass): an identity-bound pane's real config dir
    /// comes from the identity resolver, never the `cmd:env` snapshot, so a
    /// resolved dir must win outright — including when `cmd:env` disagrees.
    #[test]
    fn a_bound_identity_config_dir_overrides_the_cmd_env_snapshot() {
        let meta = meta_of(&[(
            "cmd:env",
            serde_json::json!({ "CLAUDE_CONFIG_DIR": "/stale/from/spawn/snapshot" }),
        )]);
        let input = preflight_input_from_meta(
            &meta,
            Some(std::path::PathBuf::from("/identities/acct-7/claude")),
        );
        assert_eq!(
            input.config_dir, "/identities/acct-7/claude",
            "the identity-resolved dir is where the CLI will actually look",
        );
    }

    /// …and a resolved dir must still win when there's no `cmd:env` at all.
    #[test]
    fn a_bound_identity_config_dir_is_used_with_no_cmd_env_present() {
        let input = preflight_input_from_meta(
            &meta_of(&[]),
            Some(std::path::PathBuf::from("/identities/acct-9/claude")),
        );
        assert_eq!(input.config_dir, "/identities/acct-9/claude");
    }

    /// `None` means "not identity-bound, or not an OAuth provider" — for
    /// those the `cmd:env` snapshot IS what the spawn uses, so it must still
    /// be read rather than dropped.
    #[test]
    fn an_unbound_pane_still_falls_back_to_cmd_env() {
        let meta = meta_of(&[("cmd:env", serde_json::json!({ "CLAUDE_CONFIG_DIR": "/home/dev/.claude" }))]);
        assert_eq!(preflight_input_from_meta(&meta, None).config_dir, "/home/dev/.claude");
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
