// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `bundle.import`, `bundle.import.preview`, `bundle.import.commit`: the ABF
//! file/bytes intake path, its size and warning budgets, and the two-phase
//! preview/commit flow.

use super::*;

#[derive(serde::Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub(super) struct BundleImportReq {
    #[serde(default)]
    #[ts(optional)]
    pub(super) zip_base64: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub(super) files: Option<Vec<FileEntry>>,
}

/// Response for `bundle.import`.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub(crate) struct BundleImportResponse {
    pub(crate) bundle_id: String,
    pub(crate) imported_skill_ids: Vec<String>,
    pub(crate) skipped_skills: Vec<String>,
    pub(crate) resolved_requirement_ids: Vec<String>,
    pub(crate) unresolved_requirements: Vec<crate::backend::rpc_types::BundleImportUnresolvedRequirement>,
    pub(crate) warnings: Vec<String>,
}

/// Parses the two intake shapes of `bundle.import` -- `zip_base64` or a raw
/// `files` list, exactly one -- into the file list plus the intake warnings.
fn bundle_import_intake(
    req: BundleImportReq,
) -> Result<(Vec<crate::backend::bundle_import::BundleImportFile>, Vec<String>), String> {
    match (req.zip_base64, req.files) {
        (Some(_), Some(_)) => {
            Err("bundle.import: exactly one of zip_base64/files must be present, got both".to_string())
        }
        (None, None) => {
            Err("bundle.import: exactly one of zip_base64/files must be present, got neither".to_string())
        }
        (Some(b64), None) => {
            use base64::Engine as _;
            let zip_bytes = base64::engine::general_purpose::STANDARD
                .decode(&b64)
                .map_err(|e| format!("bundle.import: invalid zip_base64: {e}"))?;
            crate::backend::bundle_import::unzip_bundle_import(&zip_bytes)
                .map_err(|e| format!("bundle.import: {e}"))
        }
        (None, Some(files)) => {
            // reagent P1, PR #2379 round 5: the raw `files`
            // list previously skipped straight to
            // parse_bundle_import with zero size/count
            // enforcement, even though the spec treats it as
            // an equally untrusted alternate ingestion path
            // to zip_base64 — bypassing every zip-bomb/DoS
            // defense the zip path enforces.
            let raw_files: Vec<crate::backend::bundle_import::BundleImportFile> = files
                .into_iter()
                .map(|f| crate::backend::bundle_import::BundleImportFile {
                    path: f.path,
                    content: f.content,
                })
                .collect();
            crate::backend::bundle_import::enforce_raw_files_caps(raw_files)
                .map_err(|e| format!("bundle.import: {e}"))
        }
    }
}

/// Skills — global, not bound to any agent (mirrors
/// skill.catalog.upsert's own is_global: true convention for
/// a shared-resource creation path). A genuine name
/// conflict (the ONLY intentional business error
/// `skill_upsert_unique_global` returns —
/// `StoreError::Other` containing "already exists") is a
/// per-skill warning, not an aborted import. Codex P2, PR
/// #2379: any OTHER error (locked/corrupt store, I/O
/// failure) previously hit this same arm and was silently
/// treated as a skip too — turning an infrastructure
/// failure into an apparently-successful lossy import.
/// Only the confirmed-conflict shape is swallowed; anything
/// else aborts the whole RPC.
///
/// Returns `(imported_skill_ids, skipped_skills)`.
fn create_global_skills(
    state: &AppState,
    parsed: &crate::backend::bundle_import::ParsedBundleImport,
    warnings: &mut Vec<String>,
    now: i64,
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut imported_skill_ids: Vec<String> = Vec::new();
    let mut skipped_skills = parsed.skipped_skills.clone();
    for skill in &parsed.skills {
        let row = crate::backend::storage::Skill {
            id: uuid::Uuid::new_v4().to_string(),
            name: skill.slug.clone(),
            trigger: skill.slug.clone(),
            skill_type: crate::backend::agent_config::SKILL_TYPE_AGENT_SKILL.to_string(),
            description: skill.description.clone(),
            content: skill.content.clone(),
            is_global: true,
            created_at: now,
            updated_at: now,
        };
        match state.identity_store.skill_upsert_unique_global(&row) {
            Ok(()) => imported_skill_ids.push(row.id),
            Err(crate::backend::storage::error::StoreError::Other(msg))
                if msg.contains("already exists") =>
            {
                warnings.push(format!("skill \"{}\": {msg}", skill.slug));
                skipped_skills.push(skill.slug.clone());
            }
            Err(e) => {
                // Codex P2, PR #2379: roll back every skill this
                // loop already created before propagating —
                // otherwise an infra failure partway through
                // leaves orphaned global skill rows (bound to
                // no bundle, but visible/bindable by any agent)
                // behind a failed RPC.
                let rollback_errors = rollback_skills(state, &imported_skill_ids);
                let mut msg = format!(
                    "bundle.import: failed to create skill \"{}\": {e}",
                    skill.slug
                );
                if !rollback_errors.is_empty() {
                    msg.push_str(&format!(
                        "; additionally, rollback of {} previously-created skill(s) failed and may have left orphaned global skill row(s): {}",
                        rollback_errors.len(),
                        rollback_errors.join("; ")
                    ));
                }
                return Err(msg);
            }
        }
    }
    Ok((imported_skill_ids, skipped_skills))
}

/// codex P2, PR #2379 round 4: rollback previously discarded
/// every skill_delete error via `let _ = ...`, so if the SAME
/// failing store also rejects the cleanup deletes, previously-
/// inserted global skills could silently survive an RPC that
/// reports failure. No transaction primitive exists on Store
/// today, so full atomicity is out of scope here; surfacing
/// the rollback failure instead of swallowing it is the fix
/// that fits — the caller at least learns cleanup itself may
/// not have fully succeeded.
fn rollback_skills(state: &AppState, ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter_map(|id| state.mstore.skill_delete(&state.identity_store, id).err().map(|e| format!("{id}: {e}")))
        .collect()
}

/// The bundle row a parsed import becomes.
fn imported_bundle_row(
    parsed: &crate::backend::bundle_import::ParsedBundleImport,
    imported_skill_ids: &[String],
    now: i64,
) -> Bundle {
    Bundle {
        id: uuid::Uuid::new_v4().to_string(),
        name: parsed.name.clone(),
        description: parsed.description.clone(),
        is_blank: false,
        // Never imported as global — an import must not
        // silently start injecting into every agent's
        // CLAUDE.md without explicit user action (spec §4.4).
        is_global: false,
        provider: parsed.provider.clone(),
        model: parsed.model.clone(),
        instructions: parsed.instructions.clone(),
        // ABF v0.2 §2.2: every variant is stored verbatim, no
        // merge decision made at import time.
        instructions_by_provider: serde_json::to_string(&parsed.instructions_by_provider)
            .unwrap_or_else(|_| "{}".to_string()),
        // Phase 3 spec §3.0: ImportedContextFile gained a
        // stable `id` selection key alongside `path`/`content`
        // -- project it away before persisting, matching
        // `Bundle.context_files`'s existing documented
        // `[{path, content}]` shape.
        context_files: serde_json::to_string(
            &parsed.context_files.iter().map(|cf| json!({"path": cf.path, "content": cf.content})).collect::<Vec<_>>(),
        )
        .unwrap_or_else(|_| "[]".to_string()),
        // A bundle carries no MCP servers (see the warning below).
        mcp_servers: "[]".to_string(),
        skills: serde_json::to_string(imported_skill_ids)
            .unwrap_or_else(|_| "[]".to_string()),
        sort_order: 0,
        created_at: now,
        updated_at: now,
        is_system: false,
    }
}

/// `bundle.import` — ABF importer, Phase 2 of
/// docs/specs/SPEC_ABF_V0_1_SINGLE_FILE_AND_IMPORTER_2026_08_01.md. Window-
/// scoped like `bundle.export` (bundles aren't agent-specific). Accepts
/// EITHER `zip_base64` (a `.abf` archive, mirroring `bundle.export`'s own
/// `zip_base64` response field) OR `files` (a raw `[{path, content}]`
/// list) — exactly one must be present. Hands the bytes to the pure
/// `bundle_import` module for parsing/validation, then owns every Store
/// side-effect: creates the bundle row, creates one global Skill row per
/// parsed skill, and performs READ-ONLY account-requirement lookups
/// (never creates an account, never writes a secret anywhere — see the
/// spec's §4.5 correction for why this stopped short of "resolving"
/// placeholders in place).
pub(super) fn bundle_import(state: &AppState, req: BundleImportReq) -> Result<BundleImportResponse, String> {
    let (files, mut warnings) = bundle_import_intake(req)?;

    let parsed = crate::backend::bundle_import::parse_bundle_import(&files)
        .map_err(|e| format!("bundle.import: {e}"))?;
    warnings.extend(parsed.warnings.clone());

    // Account requirement resolution (§4.5) — read-only lookup
    // by provider, purely informational. Never creates an
    // account, never writes anything derived from a match.
    // Phase 3 spec §3.1: extracted into resolve_account_requirements,
    // shared with the new preview/commit RPC handlers.
    // Today's existing route keeps its response shape exactly
    // as before -- unbounded, matching its own already-shipped
    // behavior. The bounded-display projection below is a
    // Phase 3 preview/commit-only requirement.
    let resolved = resolve_account_requirements(&state.id_store, &parsed.requirements)
        .map_err(|e| format!("bundle.import: {e}"))?;
    let resolved_requirement_ids: Vec<String> =
        resolved.iter().filter(|r| r.resolved()).map(|r| r.id.clone()).collect();
    let unresolved_requirements: Vec<crate::backend::rpc_types::BundleImportUnresolvedRequirement> = resolved
        .iter()
        .filter(|r| !r.resolved())
        .map(|r| crate::backend::rpc_types::BundleImportUnresolvedRequirement {
            id: r.id.clone(),
            provider: r.provider.clone(),
            env: r.env.clone(),
            match_count: r.match_count,
        })
        .collect();

    let now = now_ms();
    let (imported_skill_ids, skipped_skills) = create_global_skills(state, &parsed, &mut warnings, now)?;

    let memory = imported_bundle_row(&parsed, &imported_skill_ids, now);
    if let Err(e) = state.id_store.bundle_upsert(&memory) {
        // Codex P2, PR #2379: same rollback as above — the
        // skills this RPC just created must not survive a
        // failed bundle creation as orphaned global rows.
        let rollback_errors = rollback_skills(state, &imported_skill_ids);
        let mut msg = format!("bundle.import: {e}");
        if !rollback_errors.is_empty() {
            msg.push_str(&format!(
                "; additionally, rollback of {} previously-created skill(s) failed and may have left orphaned global skill row(s): {}",
                rollback_errors.len(),
                rollback_errors.join("; ")
            ));
        }
        return Err(msg);
    }

    // Ref tables are authoritative — bind after the bundle row
    // exists, or this import exports empty.
    warnings.extend(bind_imported_components(
        &state.mstore,
        &state.id_store,
        &state.identity_store,
        &memory.id,
        &imported_skill_ids,
    ));
    warnings.extend(mcp_servers_not_imported_warning(&parsed.mcp_servers));

    state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    if !imported_skill_ids.is_empty() {
        state.broker.publish_event::<crate::backend::mps_events::SkillsChanged>(&(), vec![], 0);
    }

    Ok(BundleImportResponse {
        bundle_id: memory.id,
        imported_skill_ids,
        skipped_skills,
        resolved_requirement_ids,
        unresolved_requirements,
        warnings,
    })
}

pub(super) fn register_bundle_import(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_BUNDLE_IMPORT, move |req: BundleImportReq, _ctx| {
        let s = s.clone();
        async move {
            crate::backend::bundle_use::note("import");
            bundle_import(&s, req)
        }
    });
}

/// On-disk size ceiling for `file_path` input (Phase 3 spec §3.0.5, rounds
/// 4/5) — generous headroom above `MAX_TOTAL_UNCOMPRESSED_BYTES`'s 50 MiB
/// for compression/container overhead and imperfectly-compressed content.
pub(super) const MAX_ABF_FILE_SIZE_BYTES: u64 = 100 * 1024 * 1024;

/// The largest file an export with history can be. Over [`MAX_ABF_FILE_SIZE_BYTES`] only what an import reads is taken
/// from it, and the conversations are left where they are.
pub(super) const MAX_ABF_FILE_WITH_HISTORY_BYTES: u64 = MAX_ABF_FILE_SIZE_BYTES + super::export_for_agent::MAX_TOTAL_HISTORY_BYTES;

/// Reads a `file_path` input server-side (Phase 3 spec §3.0.5). Opens the
/// path with a no-follow mechanism so a symlink fails to open at all
/// rather than being silently resolved to its target (round 6) — one
/// handle, one continuous read, no second path resolution for anything to
/// race against (round 5's TOCTOU fix): metadata comes from that SAME open
/// handle and is checked against the size limits BEFORE any read
/// (round 4); the actual read is still hard-bounded via `.take(...)`
/// regardless of what the metadata claimed.
pub(super) fn read_abf_file_path(path: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;

    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .map_err(|e| format!("{path}: failed to open: {e}"))?
    };
    #[cfg(windows)]
    let mut file = {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT (0x0020_0000): opens a symlink/
        // junction AS the reparse point itself, rather than transparently
        // following it to its target — the Windows equivalent of Unix's
        // O_NOFOLLOW, in a single atomic CreateFileW call (no separate
        // path resolution for a TOCTOU window to open in). The metadata
        // check immediately below then rejects the handle outright if it
        // turns out to be a reparse point. Windows symlinks require
        // elevated privileges to create by default, narrowing (not
        // eliminating) the practical risk this guards against.
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|e| format!("{path}: failed to open: {e}"))?
    };
    #[cfg(not(any(unix, windows)))]
    let mut file = std::fs::File::open(path).map_err(|e| format!("{path}: failed to open: {e}"))?;

    let metadata = file.metadata().map_err(|e| format!("{path}: failed to stat: {e}"))?;
    #[cfg(windows)]
    if metadata.file_type().is_symlink() {
        return Err(format!("{path}: refusing to follow a symlink"));
    }
    if !metadata.is_file() {
        return Err(format!("{path}: not a regular file"));
    }
    if metadata.len() > MAX_ABF_FILE_WITH_HISTORY_BYTES {
        return Err(format!(
            "{path}: size ({} bytes) exceeds the limit ({MAX_ABF_FILE_WITH_HISTORY_BYTES} bytes)",
            metadata.len()
        ));
    }
    if metadata.len() > MAX_ABF_FILE_SIZE_BYTES {
        let input = std::io::BufReader::new(file);
        return crate::backend::bundle_import::without_history(input, MAX_ABF_FILE_SIZE_BYTES).map_err(|e| format!("{path}: {e}"));
    }

    let mut buf: Vec<u8> = Vec::new();
    let mut limited = (&mut file).take(MAX_ABF_FILE_SIZE_BYTES + 1);
    limited.read_to_end(&mut buf).map_err(|e| format!("{path}: failed to read: {e}"))?;
    if buf.len() as u64 > MAX_ABF_FILE_SIZE_BYTES {
        return Err(format!("{path}: exceeds the size limit while reading"));
    }
    Ok(buf)
}

/// Bounded warning budget shared by `bundle.import.preview`/`.commit`
/// (Phase 3 spec §3.1, round 11) — unlike the existing `bundle.import`
/// route's effectively-unbounded budget, preserved unchanged above.
pub(super) fn preview_commit_warning_budget() -> crate::backend::bundle_import::WarningBudget {
    crate::backend::bundle_import::WarningBudget::bounded(200, 300)
}

/// Final combined-list bound applied to a preview/commit response's
/// `warnings` (Phase 3 spec §3.1 round 8 / round 9's commit-response
/// generalization) — cheap defense-in-depth over an already
/// per-source-bounded list (each of `resolve_import_input`'s intake
/// warnings and `parse_bundle_import_with_budget`'s own warnings is
/// already individually bounded; concatenating two independently-bounded
/// lists can still exceed either bound alone, so one more pass caps the
/// combined total before it's ever serialized).
/// Per-entry content cap for `project_instructions` in an import preview.
///
/// Deliberately far below `MAX_INSTRUCTIONS_PREVIEW_CHARS` (50k): that cap
/// applies to ONE field, whereas a preview can carry up to
/// `MAX_IMPORTED_PROJECT_INSTRUCTIONS` (200) of these, so the same number
/// would put a 10 MB ceiling on a single response. 4k is enough to recognize a
/// file and see how it opens; the untruncated bytes are in the archive itself.
pub(super) const MAX_PROJECT_INSTRUCTION_PREVIEW_CHARS: usize = 4_000;

pub(super) fn bound_warnings_for_response(warnings: Vec<String>) -> (Vec<String>, bool) {
    const MAX_COMBINED_WARNINGS: usize = 200;
    if warnings.len() <= MAX_COMBINED_WARNINGS {
        (warnings, false)
    } else {
        let mut kept: Vec<String> = warnings.into_iter().take(MAX_COMBINED_WARNINGS).collect();
        kept.push("... additional warnings not shown".to_string());
        (kept, true)
    }
}

/// The outcome of resolving one of `file_path`/`zip_base64`/`files` into
/// intake-ready files plus the Phase 3 content digest (§3.0.5) — shared by
/// `bundle.import.preview` and `.commit` so both compute the digest
/// identically. The mode tag baked into `content_digest` (round 7) means a
/// plain digest-equality check at commit is sufficient to enforce "same
/// input mode as preview" (round 6) — no separate mode field is needed.
#[derive(Debug)]
pub(super) struct ResolvedImportInput {
    pub(crate) files: Vec<crate::backend::bundle_import::BundleImportFile>,
    pub(crate) intake_warnings: Vec<String>,
    pub(crate) content_digest: String,
    /// The archive's widgets (`widgets/<id>/`, read as bytes), out of
    /// `files` and its warnings (SPEC_WIDGET_SHARING_2026_10_10.md §3).
    pub(crate) widgets: Vec<crate::backend::bundle_widgets::BundleWidget>,
}

/// Takes a zip's widget entries out of the text files and their warnings,
/// and reads them as bytes instead.
fn split_widgets(
    raw: &[u8],
    files: &mut Vec<crate::backend::bundle_import::BundleImportFile>,
    warnings: &mut Vec<String>,
) -> Result<Vec<crate::backend::bundle_widgets::BundleWidget>, String> {
    use crate::backend::bundle_widgets as bw;
    files.retain(|f| !bw::is_widget_path(&f.path));
    warnings.retain(|w| !bw::is_widget_warning(w));
    bw::read_from_zip(raw)
}

pub(super) fn resolve_import_input(
    file_path: Option<String>,
    zip_base64: Option<String>,
    files: Option<Vec<FileEntry>>,
    warning_budget: crate::backend::bundle_import::WarningBudget,
) -> Result<ResolvedImportInput, String> {
    use crate::backend::bundle_import as bi;
    let provided = [file_path.is_some(), zip_base64.is_some(), files.is_some()]
        .iter()
        .filter(|p| **p)
        .count();
    if provided != 1 {
        return Err(format!(
            "exactly one of file_path/zip_base64/files must be present, got {provided}"
        ));
    }
    if let Some(path) = file_path {
        let raw = read_abf_file_path(&path)?;
        let content_digest = bi::content_digest_raw_bytes(bi::ImportInputMode::FilePath, &raw);
        let (mut files, mut intake_warnings) = bi::unzip_bundle_import_with_budget(&raw, warning_budget)?;
        let widgets = split_widgets(&raw, &mut files, &mut intake_warnings)?;
        return Ok(ResolvedImportInput { files, intake_warnings, content_digest, widgets });
    }
    if let Some(b64) = zip_base64 {
        use base64::Engine as _;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(&b64)
            .map_err(|e| format!("invalid zip_base64: {e}"))?;
        let content_digest = bi::content_digest_raw_bytes(bi::ImportInputMode::ZipBase64, &raw);
        let (mut files, mut intake_warnings) = bi::unzip_bundle_import_with_budget(&raw, warning_budget)?;
        let widgets = split_widgets(&raw, &mut files, &mut intake_warnings)?;
        return Ok(ResolvedImportInput { files, intake_warnings, content_digest, widgets });
    }
    let files = files.expect("exactly one input already validated present");
    let raw_files: Vec<bi::BundleImportFile> = files
        .into_iter()
        .map(|f| bi::BundleImportFile { path: f.path, content: f.content })
        .collect();
    let (capped_files, intake_warnings) = bi::enforce_raw_files_caps_with_budget(raw_files, warning_budget)?;
    let content_digest = bi::content_digest_files(&capped_files);
    // Text files can't carry a widget's bytes: widgets come only in a zip.
    Ok(ResolvedImportInput { files: capped_files, intake_warnings, content_digest, widgets: vec![] })
}

/// `bundle.import.preview` — Phase 3 of
/// docs/specs/SPEC_ABF_IMPORT_UI_PHASE3_2026_08_02.md §3.1. Pure parse plus
/// read-only collision/name-collision lookups — zero Store writes. Window-
/// scoped like the rest of `bundle.*`. Extracted from the RPC closure into
/// a directly-callable, directly-testable function (the closure itself
/// only deserializes the request and forwards).
pub(super) async fn bundle_import_preview_impl(
    id_store: &crate::backend::storage::store::Store,
    identity_store: &crate::backend::storage::store::Store,
    mstore: &crate::backend::storage::store::Store,
    req: PreviewReq,
) -> Result<crate::backend::rpc_types::BundleImportPreviewResponse, String> {
    use crate::backend::bundle_import as bi;

    let resolved = resolve_import_input(req.file_path, req.zip_base64, req.files, preview_commit_warning_budget())
        .map_err(|e| format!("bundle.import.preview: {e}"))?;

    let parsed = bi::parse_bundle_import_with_budget(&resolved.files, preview_commit_warning_budget())
        .map_err(|e| format!("bundle.import.preview: {e}"))?;

    let widgets = preview_widgets(&resolved);
    let mut all_warnings = resolved.intake_warnings;
    all_warnings.extend(parsed.warnings.clone());

    let skills = skill_previews(&parsed, identity_store, mstore).map_err(|e| format!("bundle.import.preview: {e}"))?;
    let (instructions_preview, instructions_truncated, instructions_total_chars) =
        bi::bounded_instructions_preview(&parsed.instructions);
    let requirements = requirement_previews(id_store, &parsed).map_err(|e| format!("bundle.import.preview: {e}"))?;

    // Bundle name collision -- soft, informational (§2: bundle_upsert
    // has no name uniqueness constraint, so this never blocks).
    let name_collision = id_store
        .bundle_list()
        .map_err(|e| format!("bundle.import.preview: {e}"))?
        .into_iter()
        .any(|b| b.name == parsed.name);

    let (warnings, warnings_truncated) = bound_warnings_for_response(all_warnings);

    Ok(crate::backend::rpc_types::BundleImportPreviewResponse {
        widgets,
        project_instructions: project_instruction_previews(&parsed),
        description: bounded_display(&parsed.description),
        instructions_preview,
        instructions_truncated,
        instructions_total_chars,
        context_files: context_file_previews(&parsed),
        skills,
        mcp_servers: mcp_server_previews(&parsed),
        requirements,
        warnings,
        warnings_truncated,
        name_collision,
        content_digest: resolved.content_digest,
        name: parsed.name,
    })
}

/// Skill collision detection (§3.1, two-pass): against the skills already installed, and among the bundle's own.
fn skill_previews(
    parsed: &crate::backend::bundle_import::ParsedBundleImport,
    identity_store: &crate::backend::storage::store::Store,
    mstore: &crate::backend::storage::store::Store,
) -> Result<Vec<crate::backend::rpc_types::BundleImportSkillPreview>, String> {
    use crate::backend::bundle_import as bi;
    let global_slugs: std::collections::HashSet<String> =
        mstore.skill_list_global(identity_store).map_err(|e| e.to_string())?.into_iter().map(|item| item.skill.name).collect();
    let in_bundle_dupes = bi::duplicate_in_bundle_slugs(&parsed.skills);
    Ok(parsed
        .skills
        .iter()
        .zip(crate::backend::bundle_import_skill_text::bounded_skill_previews(&parsed.skills))
        .map(|(skill, text)| {
            let collision = bi::classify_skill_collision(&skill.slug, &global_slugs, &in_bundle_dupes);
            crate::backend::rpc_types::BundleImportSkillPreview {
                source_dir: skill.source_dir.clone(),
                slug: bounded_display(&skill.slug),
                description: bounded_display(&skill.description),
                collision: collision.to_string(),
                content: text.text,
                content_truncated: text.truncated,
                content_total_chars: text.total_chars,
            }
        })
        .collect())
}

fn mcp_server_previews(
    parsed: &crate::backend::bundle_import::ParsedBundleImport,
) -> Vec<crate::backend::rpc_types::BundleImportMcpServerPreview> {
    use crate::backend::rpc_types::{BundleImportMcpServerDisplay, BundleImportMcpServerPreview};
    parsed
        .mcp_servers
        .iter()
        .map(|m| {
            // `mcp_server_display` still returns a Value (it is also used
            // elsewhere and has its own tests asserting it never leaks the full
            // config); read its two known keys back into the typed shape rather
            // than changing that function's contract here.
            let display = crate::backend::bundle_import::mcp_server_display(&m.config);
            BundleImportMcpServerPreview {
                source_path: m.source_path.clone(),
                display: BundleImportMcpServerDisplay {
                    name: display.get("name").and_then(|v| v.as_str()).map(str::to_string),
                    command: display.get("command").and_then(|v| v.as_str()).map(str::to_string),
                },
            }
        })
        .collect()
}

fn context_file_previews(
    parsed: &crate::backend::bundle_import::ParsedBundleImport,
) -> Vec<crate::backend::rpc_types::BundleImportContextFilePreview> {
    parsed
        .context_files
        .iter()
        .map(|cf| crate::backend::rpc_types::BundleImportContextFilePreview {
            id: cf.id,
            display_path: bounded_display(&cf.path),
            size_bytes: cf.content.len(),
        })
        .collect()
}

fn requirement_previews(
    id_store: &crate::backend::storage::store::Store,
    parsed: &crate::backend::bundle_import::ParsedBundleImport,
) -> Result<Vec<crate::backend::rpc_types::BundleImportRequirementPreview>, String> {
    Ok(resolve_account_requirements(id_store, &parsed.requirements)?
        .iter()
        .map(|r| crate::backend::rpc_types::BundleImportRequirementPreview {
            id: bounded_display(&r.id),
            provider: bounded_display(&r.provider),
            env: bounded_display(&r.env),
            resolved: r.resolved(),
            match_count: r.match_count,
        })
        .collect())
}

/// Phase 3, Codex P1 on PR #3163. Read-only: this is what the SOURCE agent
/// was reading, and `bundle.import.commit` has no counterpart field — the
/// entries exist to be looked at, never to be written into the importing
/// repository (spec §5.2). Each content is bounded the same way
/// `instructions_preview` is, since a snapshot can be an arbitrarily large
/// repository file and the response carries up to
/// MAX_IMPORTED_PROJECT_INSTRUCTIONS of them.
fn project_instruction_previews(
    parsed: &crate::backend::bundle_import::ParsedBundleImport,
) -> Vec<crate::backend::rpc_types::BundleImportProjectInstructionPreview> {
    parsed
        .project_instructions
        .iter()
        .map(|pi| {
            let total_chars = pi.content.chars().count();
            let truncated = total_chars > MAX_PROJECT_INSTRUCTION_PREVIEW_CHARS;
            let preview: String = if truncated {
                pi.content.chars().take(MAX_PROJECT_INSTRUCTION_PREVIEW_CHARS).collect()
            } else {
                pi.content.clone()
            };
            crate::backend::rpc_types::BundleImportProjectInstructionPreview {
                path: bounded_display(&pi.path),
                file: bounded_display(&pi.file),
                content_hash: bounded_display(&pi.content_hash),
                owner: bounded_display(&pi.owner),
                content_preview: preview,
                content_truncated: truncated,
                content_total_chars: total_chars,
            }
        })
        .collect()
}

pub(super) fn register_bundle_import_preview(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let id_store = state.id_store.clone();
    let identity_store = state.identity_store.clone();
    let mstore = state.mstore.clone();
    engine.register_typed(
        COMMAND_BUNDLE_IMPORT_PREVIEW,
        move |req: PreviewReq, _ctx| {
            let id_store = id_store.clone();
            let identity_store = identity_store.clone();
            let mstore = mstore.clone();
            async move {
                bundle_import_preview_impl(&id_store, &identity_store, &mstore, req).await
            }
        },
    );
}




/// `bundle.import.commit` — Phase 3 §3.2. Re-resolves and re-parses the
/// same input fresh (never trusts client-supplied preview data for
/// anything written), rejects on a content-digest mismatch, then writes
/// only the selected items. Shares `bundle.import`'s existing skill-write/
/// rollback logic; the differences are selection filtering, the
/// `bundle_name`/`import_as` overrides, and the digest gate. Extracted
/// from the RPC closure into a directly-callable, directly-testable
/// function (the closure itself only deserializes the request and
/// forwards).
pub(super) async fn bundle_import_commit_impl(
    id_store: &crate::backend::storage::store::Store,
    identity_store: &crate::backend::storage::store::Store,
    mstore: &crate::backend::storage::store::Store,
    broker: &crate::backend::mps::Broker,
    req: CommitReq,
) -> Result<crate::backend::rpc_types::BundleImportCommitResponse, String> {
    use crate::backend::bundle_import as bi;
    use crate::backend::rpc_types::BundleImportCommitResponse;

    let resolved = resolve_import_input(req.file_path, req.zip_base64, req.files, preview_commit_warning_budget())
        .map_err(|e| format!("bundle.import.commit: {e}"))?;

    // §3.0.5: reject BEFORE doing anything else on a mismatch -- never a partial import against
    // whatever content was actually given. The mode tag baked into content_digest also enforces
    // "same input mode as preview", so no separate mode field is needed.
    if resolved.content_digest != req.expected_content_digest {
        return Err(
            "bundle.import.commit: content changed since preview (digest mismatch) — re-select and preview again"
                .to_string(),
        );
    }

    let parsed = bi::parse_bundle_import_with_budget(&resolved.files, preview_commit_warning_budget())
        .map_err(|e| format!("bundle.import.commit: {e}"))?;

    let mut warnings = resolved.intake_warnings;
    warnings.extend(parsed.warnings.clone());

    // The bundle_name override must be substituted for parsed.name, never silently ignored.
    // Unlike parsed.name (bounded at parse time) a client-supplied override had no length cap, so
    // bound_bundle_name applies the same cap to both paths (a no-op when it is already parsed.name).
    let bundle_name = bi::bound_bundle_name(&req.bundle_name.unwrap_or_else(|| parsed.name.clone()));

    let resolved_reqs = resolve_account_requirements(id_store, &parsed.requirements)
        .map_err(|e| format!("bundle.import.commit: {e}"))?;
    let (resolved_requirement_ids, unresolved_requirements) = split_requirements(&resolved_reqs);

    let now = now_ms();
    let mut skipped_skills: Vec<String> = Vec::new();
    let imported_skill_ids = import_selected_skills(
        mstore,
        identity_store,
        &parsed,
        &req.include_skills,
        now,
        &mut warnings,
        &mut skipped_skills,
    )?;

    let memory = commit_bundle_row(&parsed, bundle_name, req.include_instructions, &req.include_context_files, &imported_skill_ids, now);
    if let Err(e) = id_store.bundle_upsert(&memory) {
        let rollback_errors = rollback_skill_rows(mstore, identity_store, &imported_skill_ids);
        return Err(with_rollback_note(format!("bundle.import.commit: {e}"), rollback_errors));
    }

    // Ref tables are authoritative — bind after the bundle row exists.
    warnings.extend(bind_imported_components(mstore, id_store, identity_store, &memory.id, &imported_skill_ids));
    warnings.extend(mcp_servers_not_imported_warning(&parsed.mcp_servers));

    broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    if !imported_skill_ids.is_empty() {
        broker.publish_event::<crate::backend::mps_events::SkillsChanged>(&(), vec![], 0);
    }

    // Bounded the same as preview's response, not left unbounded like bundle.import.
    let (bounded_warnings, warnings_truncated) = bound_warnings_for_response(warnings);

    Ok(BundleImportCommitResponse {
        widgets: vec![],
        bundle_id: memory.id,
        imported_skill_ids,
        skipped_skills,
        resolved_requirement_ids,
        unresolved_requirements,
        warnings: bounded_warnings,
        warnings_truncated,
    })
}

/// The commit response's requirement lists, using the same bounded-display projection as preview.
fn split_requirements(
    resolved_reqs: &[RequirementResolution],
) -> (Vec<String>, Vec<crate::backend::rpc_types::BundleImportUnresolvedRequirement>) {
    let resolved_ids = resolved_reqs.iter().filter(|r| r.resolved()).map(|r| bounded_display(&r.id)).collect();
    let unresolved = resolved_reqs
        .iter()
        .filter(|r| !r.resolved())
        .map(|r| crate::backend::rpc_types::BundleImportUnresolvedRequirement {
            id: bounded_display(&r.id),
            provider: bounded_display(&r.provider),
            env: bounded_display(&r.env),
            match_count: r.match_count,
        })
        .collect();
    (resolved_ids, unresolved)
}

/// Delete the skill rows a failed commit already created; returns one message per row that would
/// not delete.
fn rollback_skill_rows(
    mstore: &crate::backend::storage::store::Store,
    identity_store: &crate::backend::storage::store::Store,
    ids: &[String],
) -> Vec<String> {
    ids.iter()
        .filter_map(|id| mstore.skill_delete(identity_store, id).err().map(|e| format!("{id}: {e}")))
        .collect()
}

/// The selections to import: the client-supplied `include_skills` has no length cap and no dedup
/// by source_dir, so an unbounded or repeated array could otherwise drive an unbounded number of
/// skill_upsert_unique_global writes regardless of how many skills the archive itself parsed to
/// (parsed.skills is already bounded by MAX_IMPORTED_SKILLS). First occurrence wins per source_dir,
/// then the list is capped at the same MAX_IMPORTED_SKILLS the parser enforces.
fn dedupe_skill_selections(include_skills: &[SkillSelection]) -> Vec<&SkillSelection> {
    let mut seen_source_dirs: std::collections::HashSet<&str> = std::collections::HashSet::new();
    include_skills
        .iter()
        .filter(|s| seen_source_dirs.insert(s.source_dir.as_str()))
        .take(crate::backend::bundle_import::MAX_IMPORTED_SKILLS)
        .collect()
}

/// Write the selected skills as global skills and return the ids created. A skill whose slug
/// collides and has no non-empty rename is skipped; a name conflict at write time is a warning and
/// a skip; any other write error rolls back the skills already created and fails the commit.
///
/// The collision is recomputed server-side so §4.1 point 4 ("an empty rename on a colliding skill =
/// skip") is enforced here, not left to a client to honour: otherwise a "duplicate_in_bundle"
/// collision (not yet in the global catalog) would let the FIRST of two same-slug skills write
/// under its own slug even with an empty rename, since skill_upsert_unique_global alone would not
/// reject it until the second attempt.
fn import_selected_skills(
    mstore: &crate::backend::storage::store::Store,
    identity_store: &crate::backend::storage::store::Store,
    parsed: &crate::backend::bundle_import::ParsedBundleImport,
    include_skills: &[SkillSelection],
    now: i64,
    warnings: &mut Vec<String>,
    skipped_skills: &mut Vec<String>,
) -> Result<Vec<String>, String> {
    use crate::backend::bundle_import as bi;
    let global_slugs: std::collections::HashSet<String> = mstore
        .skill_list_global(identity_store)
        .map_err(|e| format!("bundle.import.commit: {e}"))?
        .into_iter()
        .map(|item| item.skill.name)
        .collect();
    let in_bundle_dupes = bi::duplicate_in_bundle_slugs(&parsed.skills);
    let mut imported_skill_ids: Vec<String> = Vec::new();

    for selection in dedupe_skill_selections(include_skills) {
        let Some(skill) = parsed.skills.iter().find(|s| s.source_dir == selection.source_dir) else {
            continue; // source_dir not present in this parse -- nothing to import
        };
        let collision = bi::classify_skill_collision(&skill.slug, &global_slugs, &in_bundle_dupes);
        let non_empty_rename = selection.import_as.as_deref().filter(|s| !s.is_empty());

        if collision != "none" && non_empty_rename.is_none() {
            // §4.1 point 4: never silently sent through with its original, known-conflicting slug.
            skipped_skills.push(bounded_display(&skill.slug));
            continue;
        }
        let effective_slug = non_empty_rename.map(|s| s.to_string()).unwrap_or_else(|| skill.slug.clone());

        let row = crate::backend::storage::Skill {
            id: uuid::Uuid::new_v4().to_string(),
            name: effective_slug.clone(),
            trigger: effective_slug.clone(),
            skill_type: crate::backend::agent_config::SKILL_TYPE_AGENT_SKILL.to_string(),
            description: skill.description.clone(),
            content: skill.content.clone(),
            is_global: true,
            created_at: now,
            updated_at: now,
        };
        match identity_store.skill_upsert_unique_global(&row) {
            Ok(()) => imported_skill_ids.push(row.id),
            Err(crate::backend::storage::error::StoreError::Other(msg)) if msg.contains("already exists") => {
                // effective_slug can be the caller-supplied import_as, which has no length bound
                // before this point, and msg's own text embeds that same value a second time. Use a
                // fixed message (its only informative content, "already exists", is implied by the
                // branch guard) and the shared bounded_display projection, closing both unbounded
                // paths at once rather than truncating msg in place.
                warnings.push(format!("skill \"{}\": already exists", bounded_display(&effective_slug)));
                skipped_skills.push(bounded_display(&effective_slug));
            }
            Err(e) => {
                let rollback_errors = rollback_skill_rows(mstore, identity_store, &imported_skill_ids);
                let msg = format!("bundle.import.commit: failed to create skill \"{effective_slug}\": {e}");
                return Err(with_rollback_note(msg, rollback_errors));
            }
        }
    }
    Ok(imported_skill_ids)
}

/// The bundle row a commit writes: the parsed bundle with only the selected components.
fn commit_bundle_row(
    parsed: &crate::backend::bundle_import::ParsedBundleImport,
    bundle_name: String,
    include_instructions: bool,
    include_context_files: &[usize],
    imported_skill_ids: &[String],
    now: i64,
) -> Bundle {
    let instructions = if include_instructions { parsed.instructions.clone() } else { String::new() };
    // ABF v0.2 §2.2: provider-scoped variants are part of the same "instructions" component, gated
    // by the same include_instructions flag; the preview/commit UI has no per-variant selection.
    let instructions_by_provider =
        if include_instructions { parsed.instructions_by_provider.clone() } else { std::collections::HashMap::new() };
    // include_context_files selects by the stable `id`, never by (truncatable) display_path.
    let selected_context_files: Vec<serde_json::Value> = parsed
        .context_files
        .iter()
        .filter(|cf| include_context_files.contains(&cf.id))
        .map(|cf| json!({ "path": cf.path, "content": cf.content }))
        .collect();
    Bundle {
        id: uuid::Uuid::new_v4().to_string(),
        name: bundle_name,
        description: parsed.description.clone(),
        is_blank: false,
        is_global: false,
        // Like `description` (and unlike instructions and context files), provider/model are
        // structural identity fields, not opt-in components: there is no include_provider toggle in
        // the preview/commit UI, so these always carry straight through when present.
        provider: parsed.provider.clone(),
        model: parsed.model.clone(),
        instructions,
        instructions_by_provider: serde_json::to_string(&instructions_by_provider).unwrap_or_else(|_| "{}".to_string()),
        context_files: serde_json::to_string(&selected_context_files).unwrap_or_else(|_| "[]".to_string()),
        mcp_servers: "[]".to_string(),
        skills: serde_json::to_string(imported_skill_ids).unwrap_or_else(|_| "[]".to_string()),
        sort_order: 0,
        created_at: now,
        updated_at: now,
        is_system: false,
    }
}

pub(super) fn register_bundle_import_commit(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let id_store = state.id_store.clone();
    let identity_store = state.identity_store.clone();
    let mstore = state.mstore.clone();
    let broker = state.broker.clone();
    let app = state.clone();
    engine.register_typed(
        COMMAND_BUNDLE_IMPORT_COMMIT,
        move |req: CommitReq, _ctx| {
            let id_store = id_store.clone();
            let identity_store = identity_store.clone();
            let mstore = mstore.clone();
            let broker = broker.clone();
            let app = app.clone();
            async move {
                crate::backend::bundle_use::note("import_commit");
                let widgets_input = (!req.include_widgets.is_empty())
                    .then(|| (req.file_path.clone(), req.zip_base64.clone(), req.expected_content_digest.clone(), req.include_widgets.clone()));
                let mut resp = bundle_import_commit_impl(&id_store, &identity_store, &mstore, &broker, req).await?;
                if let Some((file_path, zip_base64, digest, include)) = widgets_input {
                    resp.widgets = install_bundle_widgets(&app, file_path, zip_base64, &digest, &include).await;
                }
                Ok(resp)
            }
        },
    );
}

/// The import preview's line for each widget the bundle carries.
fn preview_widgets(resolved: &ResolvedImportInput) -> Vec<crate::backend::bundle_widgets::BundleImportWidgetPreview> {
    use crate::backend::bundle_widgets as bw;
    if resolved.widgets.is_empty() {
        return vec![];
    }
    let manifest = resolved.files.iter().find(|f| f.path == crate::backend::bundle_import::MANIFEST_FILE).map(|f| f.content.as_str());
    let declared = bw::declared(manifest);
    let svc = crate::backend::widget::packages::service();
    let installed = svc.map(|s| s.list()).unwrap_or_default();
    resolved
        .widgets
        .iter()
        .map(|w| {
            bw::preview(w, &declared, &installed, |id, signer| match svc {
                Some(s) => s.describe_signature(id, signer),
                None => crate::backend::widget::signature::describe(id, signer, &Default::default()),
            })
        })
        .collect()
}

/// After a commit: copy in the chosen widgets and ask the user to approve
/// each, the way an agent's `WidgetInstall` does. The archive is read again
/// and held to the digest the user previewed, so what installs is what they
/// saw (SPEC_WIDGET_SHARING_2026_10_10.md §3.3). A bundle never approves a
/// widget.
async fn install_bundle_widgets(
    app: &AppState,
    file_path: Option<String>,
    zip_base64: Option<String>,
    digest: &str,
    include: &[String],
) -> Vec<crate::backend::rpc_types::BundleImportWidgetResult> {
    use crate::backend::bundle_widgets as bw;
    use crate::backend::rpc_types::BundleImportWidgetResult;
    use crate::backend::widget::packages::{self as wp, WidgetState};
    let failed = |id: &str, e: String| BundleImportWidgetResult { id: id.to_string(), status: "failed".into(), error: Some(e) };
    let Some(svc) = wp::service() else {
        return include.iter().map(|id| failed(id, "widget packages aren't available on this AgentMux".into())).collect();
    };
    let resolved = match tokio::task::spawn_blocking(move || resolve_import_input(file_path, zip_base64, None, preview_commit_warning_budget())).await {
        Ok(Ok(r)) if r.content_digest == digest => r,
        Ok(Ok(_)) => return include.iter().map(|id| failed(id, "the bundle changed since the preview".into())).collect(),
        Ok(Err(e)) => return include.iter().map(|id| failed(id, e.clone())).collect(),
        Err(e) => return include.iter().map(|id| failed(id, e.to_string())).collect(),
    };
    let previews = preview_widgets(&resolved);
    let name = resolved
        .files
        .iter()
        .find(|f| f.path == crate::backend::bundle_import::MANIFEST_FILE)
        .and_then(|f| serde_json::from_str::<serde_json::Value>(&f.content).ok())
        .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(str::to_string))
        .unwrap_or_else(|| "a bundle".into());
    let mut results = Vec::new();
    let mut asking = Vec::new();
    for id in include {
        let (Some(w), Some(p)) = (resolved.widgets.iter().find(|w| &w.id == id), previews.iter().find(|p| &p.id == id)) else {
            results.push(failed(id, "the bundle doesn't carry it".into()));
            continue;
        };
        if let Some(e) = &p.error {
            results.push(failed(id, e.clone()));
            continue;
        }
        if p.same_as_installed {
            results.push(BundleImportWidgetResult { id: id.clone(), status: "unchanged".into(), error: None });
            continue;
        }
        let (dir, widget, gone) = (svc.widgets_dir.clone(), w.clone(), svc.gone());
        let installed = tokio::task::spawn_blocking(move || bw::install(&dir, &widget)).await.map_err(|e| e.to_string()).and_then(|r| r);
        let cleared = match &installed {
            Ok(_) => crate::server::widget_handlers::start_clean(app, svc, &gone, id).await,
            Err(e) => Err(e.clone()),
        };
        match cleared {
            Ok(()) => {
                asking.push(id.clone());
                results.push(BundleImportWidgetResult { id: id.clone(), status: "waiting".into(), error: None });
            }
            Err(e) => results.push(failed(id, e)),
        }
    }
    if !asking.is_empty() {
        let packages = wp::refresh_off_thread(&app.config_watcher, &app.event_bus, &app.broker).await;
        let asker = format!("The instruction set \u{201c}{name}\u{201d}");
        for id in &asking {
            // A new version of an installed widget is asked about, while the list still shows the installed one.
            let listed = packages.iter().find(|p| &p.id == id && p.state != WidgetState::Approved);
            let Some(pkg) = svc.waiting(id).or_else(|| listed.cloned()) else { continue };
            // Nobody waits on the answer: the prompt is the user's.
            let ask = crate::backend::widget::requests::WidgetInstallRequest::of(&pkg, &asker, "");
            drop(crate::backend::widget::requests::requests().ask(ask.updating(svc.approved_version(id))));
        }
        crate::server::widget_agent_handlers::publish_requests(app);
    }
    results
}
