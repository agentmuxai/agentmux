// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Static provider registry — Rust equivalent of
//! `frontend/app/view/agent/providers/index.ts`.
//!
//! All string data is `&'static str` / `&'static [&'static str]` so lookups
//! are zero-allocation.  The registry is initialised once via `LazyLock` and
//! then read-only for the lifetime of the process.

use std::collections::HashMap;
use std::sync::LazyLock;

// ─── Controller type ─────────────────────────────────────────────────────────

/// How the provider process is managed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControllerType {
    /// A single long-running process; input is streamed to stdin.
    Persistent,
    /// A fresh subprocess is spawned for every turn; prior sessions are
    /// resumed via `resume_flag`.
    Subprocess,
    /// Agent Client Protocol (ACP): JSON-RPC 2.0 over stdio.
    /// Sessions are managed by the protocol — no resume flags needed.
    Acp,
    /// Muse Session Protocol (MSP, `muse serve`): Muse Code's own JSON-RPC
    /// 2.0 over stdio, driven by the `msp` controller (blockcontroller/msp.rs).
    Msp,
    /// Provider-specific App Server protocol over a persistent JSONL stdio
    /// transport. Protocol semantics are selected by [`AppServerKind`].
    #[allow(dead_code)] // Off by default until SPEC_CODEX_APP_SERVER_FIRST_CLASS_PROVIDER_2026_09_12.md §15 Slice 6.
    AppServer,
    /// The CLI's own interactive UI in a terminal pane (view `term`, the
    /// shell controller's `cmd` mode), for a CLI with no structured
    /// interface: no transcript, tokens or resume of AgentMux's own.
    /// SPEC_NINE_NEW_HARNESSES_2026_10_14.md §4.
    Terminal,
}

/// Protocol spoken by a provider-neutral App Server controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppServerKind {
    Codex,
}

/// Optional App Server capability advertised by a provider. Presence does not
/// select the controller: `controller_type` remains the rollout switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppServerConfig {
    pub kind: AppServerKind,
    pub launch_args: &'static [&'static str],
    pub fallback_controller: ControllerType,
    pub fallback_output_format: &'static str,
}

/// How a harness got here: built in (`FirstClass`, the standard harnesses: every built-in one) or registered by the
/// person with a manifest (`Custom`). It decides nothing about containers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    FirstClass,
    /// A harness the person registered with a manifest (`providers_custom.rs`): AgentMux promises nothing about it.
    Custom,
}

impl Tier {
    /// The name the frontend catalog and block metadata use.
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::FirstClass => "first_class",
            Tier::Custom => "custom",
        }
    }
}

// ─── ProviderConfig ──────────────────────────────────────────────────────────

/// All configuration needed to launch, authenticate, and stream output from
/// a provider CLI.
#[derive(Debug)]
pub struct ProviderConfig {
    /// Canonical provider identifier (e.g. `"claude"`).
    pub id: &'static str,
    /// Built in or registered by the person (`Tier`). Kept equal to the frontend catalog's `tier`.
    pub tier: Tier,
    /// Executable name on PATH (e.g. `"claude"`).
    pub cli_command: &'static str,
    /// Whether the provider keeps a persistent subprocess or spawns per turn.
    pub controller_type: ControllerType,
    /// Rich-client App Server capability, when the provider exposes one.
    /// Kept separate from `controller_type` so the transport can land behind a
    /// disabled-by-default rollout gate.
    pub app_server: Option<AppServerConfig>,
    /// Complete CLI args for a single-turn (subprocess) invocation.
    /// The user prompt is written to the process's stdin.
    pub launch_args: &'static [&'static str],
    /// CLI args for persistent (long-running) mode.
    /// `None` when `controller_type` is `Subprocess`.
    pub persistent_launch_args: Option<&'static [&'static str]>,
    /// Flag passed to resume a prior session, e.g. `"--resume"`.
    /// `None` when the provider does not support simple-flag resume.
    pub resume_flag: Option<&'static str>,
    /// JSON field name in the CLI's init event that carries the session /
    /// thread ID, e.g. `"session_id"` or `"thread_id"`.
    pub session_id_field: &'static str,
    /// Output format produced by the CLI in styled / streaming mode.
    pub styled_output_format: &'static str,
    // ── Auth isolation ───────────────────────────────────────────────────────
    /// Environment variable that redirects the provider's config / auth
    /// directory, e.g. `"CLAUDE_CONFIG_DIR"`.
    pub auth_config_dir_env_var: &'static str,
    /// Sub-directory name for this provider's auth/config dir, e.g. `"claude"`.
    /// Resolved under `shared/providers/<name>/` (the default, account-wide and
    /// instance-independent) and `shared/identities/<bundle>/<name>/` (per-identity)
    /// — see `DataPaths::provider_auth_dir` and `identity_dir`.
    pub auth_dir_name: &'static str,
    /// Sub-directory (relative to this provider's config/auth dir) that
    /// actually holds its native session/transcript history — e.g.
    /// Claude's `"projects"`, Codex's `"sessions"`, Gemini's `"history"`.
    /// `None` for providers with no simple directory-based history to
    /// isolate/link (ACP providers — openclaw/pi/copilot — expose history
    /// through the live protocol stream instead, not a fixed on-disk
    /// path). Per-provider, filesystem-verified table:
    /// `docs/specs/SPEC_UNIFIED_AGENT_HISTORY_STORE_2026-06-10.md` §2.1.
    /// Used by `identity/auth_dirs.rs` to redirect an isolated identity's
    /// history to the always-global
    /// `DataPaths::identity_history_dir` — reagentx P1 on PR #2605 caught
    /// that hardcoding `"projects"` there only worked for `claude`,
    /// silently leaving every other OAuth-class provider's history
    /// channel-local and unlinked.
    pub history_native_subdir: Option<&'static str>,
    /// Extra environment variables required for auth isolation.
    /// Each entry is a `(key, value)` pair.
    pub auth_extra_env: &'static [(&'static str, &'static str)],
    /// Environment variables that must be *unset* before launching the CLI
    /// (guards against nested-session issues, etc.).
    pub unset_env: &'static [&'static str],
    // ── npm install ──────────────────────────────────────────────────────────
    /// npm package name used for local installation, e.g.
    /// `"@anthropic-ai/claude-code"`.
    pub npm_package: &'static str,
    /// Version string passed to `npm install`, e.g. `"latest"` or `"0.116.0"`.
    pub pinned_version: &'static str,
    // ── Model vendor (harness vs. model vendor decoupling) ──────────────────
    /// Environment variable this harness reads to redirect its model vendor
    /// backend (e.g. Claude Code's `ANTHROPIC_BASE_URL`, pointing it at a
    /// proxy/Bedrock/OpenRouter instead of Anthropic's default endpoint).
    /// `None` when a harness isn't confirmed to support redirection — the
    /// harness (CLI driving the session) and the model vendor (LLM backend
    /// actually serving responses) are independent dimensions; this is the
    /// declared capability side of that split. Set only where independently
    /// verified, not guessed. See docs/specs for the harness/vendor concept.
    pub base_url_env_var: Option<&'static str>,
    /// Intelligence model vendors this harness talks to, most-default-first
    /// (e.g. claude → `&["anthropic"]`, openclaw → `&["openai", "anthropic",
    /// "google"]` since it's model-agnostic). Purely descriptive/display
    /// data — drives the dual-icon vendor badge and the picker's default
    /// vendor inference (`resolveEffectiveVendor` on the frontend); does not
    /// gate anything at spawn time. The one thing that DOES gate spawn-time
    /// behavior is `base_url_env_var` above — a provider can be redirected
    /// to a custom endpoint independent of whether that endpoint's vendor
    /// is even listed here.
    pub supported_vendors: &'static [&'static str],
    /// Path (relative to the agent's working directory) this provider
    /// natively auto-discovers its startup instructions from — e.g.
    /// `"CLAUDE.md"`, `"AGENTS.md"`, `".pi/APPEND_SYSTEM.md"`. `None` when
    /// no native file-based convention is confirmed to exist (currently
    /// only `kimi`) — `build_config_files` skips writing the instructions
    /// file entirely in that case rather than writing inert content nobody
    /// reads. Set only where independently verified against the provider's
    /// own docs, not guessed — same discipline as `base_url_env_var` above.
    /// See docs/specs/SPEC_PROVIDER_AWARE_STARTUP_INSTRUCTIONS_2026_08_24.md §2.
    pub startup_instructions_filename: Option<&'static str>,
    /// Every path (relative to the agent's working directory) this provider
    /// **reads** as project instructions — which is not the same question as
    /// `startup_instructions_filename` above, and is usually a superset of it.
    ///
    /// That field names the one file AgentMux *writes*: the canonical target
    /// it picked per provider. This one names what the provider will pick up
    /// on its own, whether AgentMux put it there or the repository did.
    /// Copilot is the clearest case — it reads
    /// `.github/copilot-instructions.md`, `CLAUDE.md` and `GEMINI.md` besides
    /// the `AGENTS.md` chosen as the write target — and pi reads
    /// `.pi/SYSTEM.md` as well as the `.pi/APPEND_SYSTEM.md` written to.
    ///
    /// Phase 3 of `SPEC_INSTRUCTION_AND_MEMORY_PORTABILITY_2026_09_09.md`
    /// resolves this set to answer "what will this agent actually read", which
    /// the write target alone cannot (Codex, PR #3144). Nothing writes these
    /// paths — tracking is read-only by design, and the ownership protection
    /// in `SPEC_CLAUDE_MD_OWNERSHIP_PROTECTION_2026_08_22.md` still governs
    /// the one file AgentMux does write.
    ///
    /// **Same evidence rule as the field above: listed only where verified
    /// against the provider's own docs, never guessed.** Where the only
    /// confirmed source is the write target, that is the whole list — an
    /// under-complete list means Phase 3 shows the operator less than the
    /// truth, which is recoverable; a guessed one means it shows them
    /// something false, which is not.
    pub native_instruction_sources: &'static [&'static str],
    /// Directories a provider scans for instruction files, for the providers
    /// whose convention is a pattern rather than a fixed path.
    ///
    /// Copilot's `.github/instructions/**/*.instructions.md` is the reason
    /// this exists: those are path-scoped instructions that genuinely reach
    /// the agent, so a resolver reading only `native_instruction_sources`
    /// above would produce an incomplete answer for any repository using them
    /// (Codex, PR #3154), verified in
    /// `docs/archive/research-cli-context-files-2026-04-23-copilot-verification.md`
    /// claim 3.
    ///
    /// Structured rather than a glob string, because there is no glob engine
    /// in the tree and one dependency for one pattern shape is a poor trade.
    /// It also forces the two things a glob leaves implicit — whether to
    /// descend, and what actually qualifies — to be stated.
    ///
    /// Same evidence rule as the two fields above.
    pub native_instruction_dirs: &'static [InstructionDirScan],
}

/// A directory a provider reads instruction files out of.
#[derive(Debug, Clone, Copy)]
pub struct InstructionDirScan {
    /// Working-directory-relative, e.g. `".github/instructions"`.
    pub dir: &'static str,
    /// Only files ending in this qualify, e.g. `".instructions.md"`.
    pub suffix: &'static str,
    /// Whether subdirectories are scanned too — Copilot's `**` says yes.
    pub recursive: bool,
}

/// The model a freshly opened pane of this provider starts on, or `None` for a
/// provider whose model the runtime menu does not wire (it passes no `--model`).
///
/// Mirrors the `default: true` row of the frontend catalog
/// (`frontend/app/view/agent/providers/catalog.ts`), which is where the menu's
/// default comes from; `providers/runtime-defaults-consistency.test.ts` fails when the two disagree.
/// srv needs its own copy because `agent.open` builds a pane without going
/// through the frontend, and a pane opened with no `--model` runs on the CLI's
/// own default while its menu reads this one.
pub fn default_model_for(provider_id: &str) -> Option<&'static str> {
    match provider_id {
        "claude" => Some("sonnet"),
        "codex" => Some("gpt-6-astra"),
        _ => None,
    }
}

impl ProviderConfig {
    /// Return the controller type as the string used in block metadata.
    pub fn controller_type_str(&self) -> &'static str {
        match self.controller_type {
            ControllerType::Persistent => "persistent",
            ControllerType::Subprocess => "subprocess",
            ControllerType::Acp => "acp",
            ControllerType::Msp => "msp",
            ControllerType::AppServer => "app-server",
            ControllerType::Terminal => "cmd",
        }
    }

    /// Return the provider-specific continuation argv strategy stored in pane
    /// metadata. Codex uses an `exec resume` subcommand; existing providers
    /// append their configured flag.
    pub fn resume_strategy_str(&self) -> &'static str {
        if self.id == "codex" {
            "codex-exec"
        } else if self.resume_flag.is_some() {
            "flag"
        } else {
            "none"
        }
    }

    /// Packages installed next to `npm_package`, in the same `npm install` and
    /// the same pinned dir: `(name, version)`. Pi's adapter (`pi-acp`) runs
    /// the `pi` CLI, which is its own package (`@earendil-works/...`; the old
    /// `@mariozechner/...` name stops at 0.73.1).
    pub fn companion_npm_packages(&self) -> &'static [(&'static str, &'static str)] {
        match self.id {
            "pi" => &[("@earendil-works/pi-coding-agent", pins::PI_EARENDIL_WORKS_PI_CODING_AGENT)],
            _ => &[],
        }
    }

    /// Every `name@version` an install of this provider passes to npm: the
    /// pinned package (at `pin`, the effective pin) and its companions.
    pub fn npm_install_specs(&self, pin: &str) -> Vec<String> {
        let main = if pin.is_empty() {
            self.npm_package.to_string()
        } else {
            format!("{}@{}", self.npm_package, pin)
        };
        std::iter::once(main)
            .chain(self.companion_npm_packages().iter().map(|(n, v)| format!("{n}@{v}")))
            .collect()
    }

    /// The flag that passes the prompt as an argument, for a CLI that doesn't
    /// read it from stdin. No built-in provider needs one now, so the prompt
    /// goes on stdin for all of them; the spawn path still honours the flag
    /// stored in pane meta as `agent:prompt_arg_flag` (the frontend's
    /// `promptArgFlag` mirrors it).
    pub fn prompt_arg_flag(&self) -> Option<&'static str> {
        None
    }
}

// ─── Provider definitions ────────────────────────────────────────────────────
//
// One file per provider under providers/, so adding a provider adds a file.

mod pins;
pub mod claude;
pub mod codex;
pub mod gemini;
pub mod pi;
pub mod copilot;
pub mod dsh;
pub mod grok;
pub mod muse;
pub mod hermes;
pub mod agy;
pub mod opencode;

use claude::CLAUDE;
use codex::CODEX;
use gemini::GEMINI;
use pi::PI;
use copilot::COPILOT;
use dsh::DSH;
use grok::GROK;
use muse::MUSE;
use hermes::HERMES;
use agy::AGY;
use opencode::OPENCODE;

// ─── Static registry ─────────────────────────────────────────────────────────

static REGISTRY: LazyLock<HashMap<&'static str, &'static ProviderConfig>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    m.insert(CLAUDE.id, &CLAUDE);
    m.insert(CODEX.id, &CODEX);
    m.insert(GEMINI.id, &GEMINI);
    m.insert(PI.id, &PI);
    m.insert(COPILOT.id, &COPILOT);
    m.insert(OPENCODE.id, &OPENCODE);
    m.insert(GROK.id, &GROK);
    m.insert(DSH.id, &DSH);
    m.insert(MUSE.id, &MUSE);
    m.insert(HERMES.id, &HERMES);
    m.insert(AGY.id, &AGY);
    m
});

// Aliases for provider IDs from older databases or alternate naming.
static ALIASES: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    m.insert("claude-code", "claude");
    m.insert("claude_code", "claude");
    m.insert("codex-cli", "codex");
    m.insert("gemini-cli", "gemini");
    m.insert("copilot-cli", "copilot");
    m.insert("github-copilot", "copilot");
    m.insert("copilot_cli", "copilot");
    m.insert("opencode-ai", "opencode");
    m.insert("open-code", "opencode");
    m.insert("grok-build", "grok");
    m.insert("grok-cli", "grok");
    m.insert("deepseek-harness", "dsh");
    m.insert("muse-code", "muse");
    m.insert("hermes-agent", "hermes");
    m.insert("hermes-cli", "hermes");
    m.insert("agy-cli", "agy");
    m.insert("antigravity-cli", "agy");
    m
});

// ─── Public API ──────────────────────────────────────────────────────────────

/// Resolve a provider alias to its canonical ID.
///
/// Returns `id` unchanged if it is not a known alias.
pub fn resolve_provider_alias(id: &str) -> &'static str {
    ALIASES.get(id).copied().unwrap_or_else(|| {
        // If the id itself is a canonical key return the interned key, otherwise
        // return a best-effort static ref. The caller should treat the return
        // value as a lookup key only.
        REGISTRY
            .get_key_value(id)
            .map(|(k, _)| *k)
            .unwrap_or("") // unknown — get_provider will return None
    })
}

/// Where a PATH-only provider's own installer puts its CLI, for the case
/// where that folder is not on this process's PATH yet. A provider's
/// installer adds its folder to the user's PATH, but an AgentMux that is
/// already running keeps the PATH it started with, so without this the CLI
/// would read as missing until AgentMux restarts.
pub fn known_install_paths(provider_id: &str) -> Vec<std::path::PathBuf> {
    match resolve_provider_alias(provider_id) {
        "grok" => grok_install_paths(agentmux_common::home::dir()),
        "muse" => muse_install_paths(
            std::env::var_os("MUSE_INSTALL_DIR")
                .or_else(|| std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("Programs").join("muse").into()))
                .map(std::path::PathBuf::from),
            agentmux_common::home::dir(),
        ),
        "agy" => agy_install_paths(std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from), agentmux_common::home::dir()),
        "hermes" => hermes_install_paths(std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from), agentmux_common::home::dir()),
        _ => Vec::new(),
    }
}

/// A terminal-tier provider's pane (`agent.open`): a terminal running the
/// CLI's own UI, started at once. The frontend's `TERMINAL_PANE_META` is the same.
pub fn apply_terminal_pane_meta(provider: &ProviderConfig, meta: &mut crate::backend::obj::MetaMapType) {
    if provider.controller_type == ControllerType::Terminal {
        meta.insert("view".to_string(), serde_json::json!("term"));
        meta.insert("cmd:interactive".to_string(), serde_json::json!(true));
        meta.insert("cmd:runonstart".to_string(), serde_json::json!(true));
    }
}

/// Where Google's installer puts the Antigravity CLI (its `install.ps1` and `install.sh`, when no `--dir` is given):
/// `%LOCALAPPDATA%\agy\bin\agy.exe` on Windows, `~/.local/bin/agy` elsewhere. Used only for a copy the person installed, or
/// had Google's installer put in place at their request: AgentMux never bundles it. A copy installed with `--dir` is on PATH.
fn agy_install_paths(local_app_data: Option<std::path::PathBuf>, home: Option<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    if cfg!(windows) {
        local_app_data.map(|d| d.join("agy").join("bin").join("agy.exe")).into_iter().collect()
    } else {
        home.map(|h| h.join(".local").join("bin").join("agy")).into_iter().collect()
    }
}

/// Where Hermes Agent's own installer puts its program: the venv of its checkout, `%LOCALAPPDATA%\hermes\hermes-agent`
/// on Windows and `~/.hermes/hermes-agent` elsewhere, and on Linux and macOS the link it leaves in `~/.local/bin`.
/// Used only for a copy the person installed themselves and chose to use.
fn hermes_install_paths(local_app_data: Option<std::path::PathBuf>, home: Option<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    if cfg!(windows) {
        local_app_data
            .map(|d| d.join("hermes").join("hermes-agent").join("venv").join("Scripts").join("hermes.exe"))
            .into_iter()
            .collect()
    } else {
        home.map(|h| vec![h.join(".local").join("bin").join("hermes"), h.join(".hermes").join("hermes-agent").join("venv").join("bin").join("hermes")])
            .unwrap_or_default()
    }
}

/// Where xAI's installers put Grok Build: `~/.grok/bin`.
fn grok_install_paths(home: Option<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    let exe = if cfg!(windows) { "grok.exe" } else { "grok" };
    home.map(|h| h.join(".grok").join("bin").join(exe)).into_iter().collect()
}

/// Muse Code's native binary, not its launcher: on Windows the launcher is a
/// `.cmd` a terminal pane can't run, and it would update itself hourly. The
/// launcher records the version it installed in `.muse-version` beside
/// `muse-bin-<version>.exe`. Elsewhere the launcher is a script that runs.
fn muse_install_paths(install_dir: Option<std::path::PathBuf>, home: Option<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    if cfg!(windows) {
        let Some(dir) = install_dir else { return Vec::new() };
        let Ok(version) = std::fs::read_to_string(dir.join(".muse-version")) else { return Vec::new() };
        let version = version.trim();
        if version.is_empty() || version.contains(['/', '\\']) {
            return Vec::new();
        }
        vec![dir.join(format!("muse-bin-{version}.exe"))]
    } else {
        home.map(|h| h.join(".local").join("bin").join("muse")).into_iter().collect()
    }
}

/// The `pi` installed next to `cmd` when `cmd` is pi-acp, for
/// `PI_ACP_PI_COMMAND` (blockcontroller/acp.rs) and the auth check (`run_auth_check`). Without it pi-acp runs whatever `pi` is on PATH, often
/// none (the managed install's `.bin` isn't on PATH) or an older one.
/// SPEC_PI_HARNESS_VIA_PI_ACP_2026_10_06.md.
pub fn pi_beside_pi_acp(cmd: &str) -> Option<String> {
    if !is_pi_acp(cmd) {
        return None;
    }
    let path = std::path::Path::new(cmd);
    let dir = path.parent()?;
    let names: &[&str] = if cfg!(windows) { &["pi.cmd", "pi.exe", "pi"] } else { &["pi"] };
    names
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// Whether `cmd` (a path or bare name) is the pi-acp adapter.
pub fn is_pi_acp(cmd: &str) -> bool {
    std::path::Path::new(cmd)
        .file_stem()
        .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case("pi-acp"))
}

/// A harness AgentMux no longer offers, with the one sentence an agent that used it is told. Such an agent is kept (its
/// definition and history stay) and does not start; a pane that is still running it is refused at its next turn.
/// `None` for every provider that is offered. The earlier Antigravity integration (`antigravity`): it used Google's login
/// outside Google's own program, which its terms do not allow; Antigravity CLI (`agy`) runs Google's own program and is offered. The nine removed for the beta (Aider, Cline, Crush, Goose, Kilo, Kimi,
/// MuxCode, OpenClaw, Qwen Code) are narrowed to the harnesses AgentMux keeps working.
pub fn retired_reason(provider_id: &str) -> Option<&'static str> {
    match provider_id.trim().to_ascii_lowercase().as_str() {
        "antigravity" | "antigravity_cli" => Some(RETIRED_ANTIGRAVITY),
        "aider" | "aider-chat" => Some(RETIRED_AIDER),
        "cline" | "cline-cli" => Some(RETIRED_CLINE),
        "crush" | "crush-cli" => Some(RETIRED_CRUSH),
        "goose" | "goose-cli" => Some(RETIRED_GOOSE),
        "kilo" | "kilocode" | "kilo-code" => Some(RETIRED_KILO),
        "kimi" | "kimi-cli" | "kimi_code" => Some(RETIRED_KIMI),
        "muxcode" | "mux-code" | "mux_code" => Some(RETIRED_MUXCODE),
        "openclaw" | "openclaw-cli" | "open-claw" => Some(RETIRED_OPENCLAW),
        "qwen" | "qwen-code" | "qwen3-coder" => Some(RETIRED_QWEN),
        _ => None,
    }
}

/// A harness that still runs but is no longer offered for a new agent, and the one that replaces it. Gemini CLI stopped serving
/// personal Google accounts, so only a Gemini API key or an enterprise licence reaches it; Antigravity CLI (`agy`) replaces it.
/// Agents already on it are kept as they are and keep working: they are not retired, so nothing here refuses them.
pub fn superseded_by(provider_id: &str) -> Option<&'static str> {
    match provider_id.trim().to_ascii_lowercase().as_str() {
        "gemini" | "gemini-cli" => Some("agy"),
        _ => None,
    }
}

/// Why an agent that names `provider_id` cannot start in this build, or `None` when the harness is here. A harness AgentMux
/// retired gives its own sentence ([`retired_reason`]); any other that is not here (an agent written by a newer AgentMux, or a
/// harness taken out) says so. Either way the agent is kept with its history, and can be changed to another harness or deleted.
/// This is the one place a removed harness is said: a harness that is taken out is added to [`retired_reason`], not given a
/// message of its own.
pub fn harness_unusable_reason(provider_id: &str) -> Option<String> {
    if get_provider(provider_id).is_some() {
        return None;
    }
    Some(match retired_reason(provider_id) {
        Some(why) => why.to_string(),
        None => format!(
            "This agent uses the harness '{}', which this version of AgentMux does not have. It is kept as it is, with its history: change it to another harness, or delete it.",
            provider_id.trim()
        ),
    })
}

/// What a pane that used a retired harness is told, by the output format it was opened with. Panes record that format
/// at launch (`agentOutputFormat`), so a pane restored from before the harness was removed is recognised without its
/// definition. Only a format that one harness alone wrote can say so: the formats Aider, Cline, Crush, Goose, Kilo,
/// MuxCode and OpenClaw wrote (`raw`, `acp`, `claude-stream-json`) are shared with harnesses that are offered.
pub fn retired_reason_for_output_format(format: &str) -> Option<&'static str> {
    match format {
        "agy-stream-json" => Some(RETIRED_ANTIGRAVITY),
        "kimi-stream-json" => Some(RETIRED_KIMI),
        "qwen-stream-json" => Some(RETIRED_QWEN),
        _ => None,
    }
}

const RETIRED_ANTIGRAVITY: &str = "The earlier Antigravity integration is no longer available in AgentMux: it ran Google's login outside Google's own program, which its terms do not allow. Change this agent to Antigravity CLI (it runs Google's own agy), or to another harness.";
const RETIRED_AIDER: &str = "Aider is no longer available in AgentMux: it was removed in this version. Change this agent to another harness, or delete it.";
const RETIRED_CLINE: &str = "Cline is no longer available in AgentMux: it was removed in this version. Change this agent to another harness, or delete it.";
const RETIRED_CRUSH: &str = "Crush is no longer available in AgentMux: it was removed in this version. Change this agent to another harness, or delete it.";
const RETIRED_GOOSE: &str = "Goose is no longer available in AgentMux: it was removed in this version. Change this agent to another harness, or delete it.";
const RETIRED_KILO: &str = "Kilo is no longer available in AgentMux: it was removed in this version. Change this agent to another harness, or delete it.";
const RETIRED_KIMI: &str = "Kimi is no longer available in AgentMux: it was removed in this version. Change this agent to another harness, or delete it.";
const RETIRED_MUXCODE: &str = "MuxCode is no longer available in AgentMux: it was removed in this version. Change this agent to another harness, or delete it.";
const RETIRED_OPENCLAW: &str = "OpenClaw is no longer available in AgentMux: it was removed in this version. Change this agent to another harness, or delete it.";
const RETIRED_QWEN: &str = "Qwen Code is no longer available in AgentMux: it was removed in this version. Change this agent to another harness, or delete it.";

/// Look up a provider by canonical ID or alias.
///
/// Returns `None` when the ID (and any resolved alias) does not match a known
/// provider.
pub fn get_provider(id: &str) -> Option<&'static ProviderConfig> {
    // Direct lookup first.
    if let Some(p) = REGISTRY.get(id) {
        return Some(p);
    }
    // Fall back to alias resolution.
    if let Some(canonical) = ALIASES.get(id).copied() {
        return REGISTRY.get(canonical).copied();
    }
    // A registered custom harness: its id always starts `custom-`, so it never shadows a built-in or an alias.
    super::providers_custom::get_custom_provider(id)
}

/// Every registered provider, for callers that must act on all of them
/// rather than look one up by id — e.g. a migration backfilling
/// conversation history for every provider that has a linkable native
/// history directory ([`ProviderConfig::history_native_subdir`]), so a
/// future provider gains that behavior automatically instead of needing
/// a follow-up patch to an id list maintained elsewhere.
pub fn all_providers() -> impl Iterator<Item = &'static ProviderConfig> {
    REGISTRY.values().copied()
}

/// True when `dir` resolves to `provider`'s literal ambient home directory
/// (e.g. `~/.claude` for Claude Code) rather than an AgentMux-isolated dir.
/// Used to block identity bindings/spawns from ever pointing a spawned
/// agent at the operator's own global CLI login — a real, currently-live
/// instance of exactly this was found in this repo's own data (an account's
/// `secret_ref.dir` set to the literal ambient path — see
/// `docs/status/STATUS_IDENTITY_ISOLATION_GATE_NOT_ENFORCING_2026_08_20.md`
/// §8), which nothing in the codebase previously validated against. See
/// `docs/specs/SPEC_BLOCK_AMBIENT_HOME_DIR_IDENTITY_BINDING_2026_08_25.md`.
///
/// Canonicalizes both sides when possible (defeats `..`, symlink, and
/// Windows `\\?\`-prefix tricks — same approach `identity::cleanup`'s
/// containment check already uses); falls back to a normalized lexical
/// comparison when either path doesn't exist yet on disk (e.g. validating a
/// not-yet-materialized dir at account-creation time), so a not-yet-created
/// ambient path can't slip past the guard just by not existing at check
/// time.
pub fn is_provider_ambient_home_dir(provider: &ProviderConfig, dir: &str) -> bool {
    let ambient = crate::backend::base::get_home_dir().join(format!(".{}", provider.auth_dir_name));
    paths_resolve_to_same_dir(&ambient, dir)
}

/// Placeholder written by `seed_claude_md_placeholder_if_missing` — explains
/// itself so an operator who opens the file isn't confused by an unexplained
/// empty one.
const CLAUDE_MD_ISOLATION_PLACEHOLDER: &str = "<!--\n\
AgentMux: intentionally empty.\n\
\n\
This is an isolated Claude Code config directory (CLAUDE_CONFIG_DIR),\n\
separate from your personal ~/.claude/CLAUDE.md, so this agent never\n\
silently inherits your personal global instructions. To give every\n\
agent shared instructions, use Memory -> Global instead --\n\
those compose into this agent's own project-level CLAUDE.md at launch,\n\
not this file. See SPEC_ISOLATE_HOST_CLAUDE_MD_2026_08_31.md.\n\
-->\n";

/// Seeds an empty placeholder `CLAUDE.md` into an isolated Claude Code
/// `CLAUDE_CONFIG_DIR` the first time it's used, so Claude Code CLI's own
/// user-level `CLAUDE.md` discovery always finds *something* there instead
/// of silently falling through to the operator's real
/// `$HOME/.claude/CLAUDE.md`. `CLAUDE_CONFIG_DIR` relocates credential/
/// session/project storage but AgentMux never wrote a `CLAUDE.md` into the
/// relocated dir — verified live on a real machine: 18+ isolated `claude`
/// config dirs, none with a `CLAUDE.md`, and a session whose
/// `CLAUDE_CONFIG_DIR` was a genuinely separate (non-ambient) dir still
/// received the real host file's contents. See
/// `docs/specs/SPEC_ISOLATE_HOST_CLAUDE_MD_2026_08_31.md`.
///
/// Scoped to the `claude` provider only (`auth_dir_name == "claude"`) —
/// this is a Claude Code CLI-specific fallback behavior; whether any other
/// provider's CLI has an equivalent gap is unverified. Never overwrites an
/// existing `CLAUDE.md` — Global Bundle (or anything else) may have
/// legitimately placed real content at that path. Returns `Ok(true)` only
/// when it actually wrote the placeholder.
pub fn seed_claude_md_placeholder_if_missing(
    provider: &ProviderConfig,
    config_dir: &str,
) -> std::io::Result<bool> {
    if provider.auth_dir_name != "claude" {
        return Ok(false);
    }
    // Codex P2 on PR #2854: a blank config_dir would resolve
    // `Path::new("").join("CLAUDE.md")` relative to the server process's
    // own CWD (`create_dir_all("")` succeeds, silently no-op) instead of
    // erroring — writing an unrelated file while leaving the actual
    // (empty-string) CLAUDE_CONFIG_DIR still exposed to ambient fallback.
    // Reject before touching the filesystem so the caller's fail-closed
    // handling (both call sites now block spawn on any Err here) covers
    // this case too, rather than silently succeeding at nothing.
    if config_dir.trim().is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "config_dir is empty",
        ));
    }
    let path = std::path::Path::new(config_dir).join("CLAUDE.md");
    if path.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(config_dir)?;
    std::fs::write(&path, CLAUDE_MD_ISOLATION_PLACEHOLDER)?;
    Ok(true)
}

/// Days Claude Code keeps session transcripts in an AgentMux-owned config dir:
/// forever. 36500 days (100 years) is the most Claude Code accepts, and larger
/// values are rejected. Never 0, which deletes a transcript when its session ends.
pub const CLAUDE_TRANSCRIPT_RETENTION_DAYS: u32 = 36_500;

/// What AgentMux seeded before history was kept forever. Found in a config dir,
/// it is AgentMux's own old value rather than a choice, so it is raised.
const SUPERSEDED_TRANSCRIPT_RETENTION_DAYS: u64 = 180;

/// Days added to the idle limit for Claude's own sweep, so it is only a backstop
/// that fires after AgentMux's own proven removal would have run
/// (`docs/specs/SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 5.5).
const TRANSCRIPT_RETENTION_BACKSTOP_DAYS: u32 = 30;
/// The sidecar key that records the retention AgentMux last wrote.
const RETENTION_KEY: &str = "cleanupPeriodDays";

/// The `cleanupPeriodDays` AgentMux seeds, from the live settings.
///
/// The flag is `history:sessionfilesweep` (on unless set to false), and `proved` says the history
/// migration has settled every zone since this process started
/// ([`crate::backend::transcript::migrate_run::history_proved`]). Not both: 36500, Claude's
/// sweep never deletes. Both: the idle limit + 30 days (31 to 60), so the sweep is a
/// backstop behind AgentMux's own removal. Lowering it earlier would let the
/// sweep delete files the store does not yet hold. The value is then lowered only
/// for a config dir with no conversation file AgentMux's sweep left behind
/// ([`holds_unswept_session_file`]).
pub fn transcript_retention_days(extra: &std::collections::HashMap<String, serde_json::Value>, proved: bool) -> u32 {
    let policy = crate::backend::provider_sessions::Policy::from_extra(extra);
    if policy.enabled && proved {
        policy.idle_days + TRANSCRIPT_RETENTION_BACKSTOP_DAYS
    } else {
        CLAUDE_TRANSCRIPT_RETENTION_DAYS
    }
}

fn live_transcript_retention_days() -> u32 {
    CONFIG.get().map_or(CLAUDE_TRANSCRIPT_RETENTION_DAYS, |c| {
        transcript_retention_days(&c.get_settings().extra, crate::backend::transcript::migrate_run::history_proved())
    })
}

/// Seeds `cleanupPeriodDays` into an isolated Claude Code config dir's
/// `settings.json` when it isn't set. Claude Code's default is 30 days, and
/// its startup sweep deletes transcripts under `<config_dir>/projects`, which
/// AgentMux junctions to the account's shared history — so any channel that
/// launched an agent without this setting deleted every channel's month-old
/// conversations, leaving `--resume` nothing to find.
///
/// The value is [`transcript_retention_days`] now. Claude only. Leaves an
/// explicit `cleanupPeriodDays` alone, except values AgentMux itself wrote: the
/// 180 and the 36500 it used to seed, and the last value it recorded in
/// [`SEEDED_SIDECAR`], which follows the idle limit. Never rewrites a
/// `settings.json` it can't parse as a JSON object. Callers must only pass a dir
/// already confirmed not to be the operator's ambient home. Returns `Ok(true)`
/// only when it wrote the setting.
pub fn seed_transcript_retention_if_missing(
    provider: &ProviderConfig,
    config_dir: &str,
) -> std::io::Result<bool> {
    seed_transcript_retention(provider, config_dir, live_transcript_retention_days())
}

fn seed_transcript_retention(provider: &ProviderConfig, config_dir: &str, days: u32) -> std::io::Result<bool> {
    if provider.auth_dir_name != "claude" {
        return Ok(false);
    }
    if config_dir.trim().is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "config_dir is empty",
        ));
    }
    let dir = std::path::Path::new(config_dir);
    let path = dir.join("settings.json");
    let mut settings = match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(serde_json::Value::Object(map)) => map,
            _ => return Ok(false),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(e) => return Err(e),
    };
    // The history being proved says the store holds what it knows; it says nothing of a session file the sweep could
    // not prove (unattributed, ambiguous, failed), which may be the only copy of a conversation.
    let days = match days.checked_sub(TRANSCRIPT_RETENTION_BACKSTOP_DAYS) {
        Some(idle) if days != CLAUDE_TRANSCRIPT_RETENTION_DAYS && holds_unswept_session_file(dir, idle, std::time::SystemTime::now()) => CLAUDE_TRANSCRIPT_RETENTION_DAYS,
        _ => days,
    };
    let desired = u64::from(days);
    let current = settings.get(RETENTION_KEY);
    if let Some(v) = current {
        let recorded = read_sidecar(dir).get(RETENTION_KEY).and_then(serde_json::Value::as_u64);
        let ours = v.as_u64().is_some_and(|n| {
            n == SUPERSEDED_TRANSCRIPT_RETENTION_DAYS || n == u64::from(CLAUDE_TRANSCRIPT_RETENTION_DAYS) || Some(n) == recorded
        });
        if !ours || v.as_u64() == Some(desired) {
            return Ok(false);
        }
    }
    settings.insert(RETENTION_KEY.to_string(), serde_json::json!(desired));
    std::fs::create_dir_all(config_dir)?;
    write_json_atomically(&path, &serde_json::Value::Object(settings))?;
    // Only the new, shorter values are recorded: 36500 is told from a choice by its number.
    set_sidecar_key(dir, RETENTION_KEY, (days != CLAUDE_TRANSCRIPT_RETENTION_DAYS).then_some(desired))?;
    Ok(true)
}

/// How deep under `projects/` a conversation's files are looked for (`<folder>/<id>/subagents/<file>` is three).
const SESSION_FILE_DEPTH: u32 = 6;

/// Whether `config_dir` holds a file of a conversation that has not been written for `idle_days`. The sweep removes a
/// session file once its copy in the history is proved and it has been idle that long, so one that is still there at
/// that age has no proven copy, or none yet; Claude's clean-up must not be the one to delete it. Claude's memory
/// folders are not conversations and Claude does not clean them. A folder or file that cannot be read counts as one:
/// the value then stays as long as can be.
fn holds_unswept_session_file(config_dir: &std::path::Path, idle_days: u32, now: std::time::SystemTime) -> bool {
    let idle = std::time::Duration::from_secs(u64::from(idle_days) * 24 * 60 * 60);
    fn any_old(dir: &std::path::Path, depth: u32, idle: std::time::Duration, now: std::time::SystemTime) -> bool {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
        };
        for entry in entries {
            let Ok(entry) = entry else { return true };
            // Followed: `projects` and a folder under it may be a junction to the account's shared history.
            let Ok(meta) = std::fs::metadata(entry.path()) else { return true };
            if meta.is_dir() {
                if entry.file_name() != "memory" && (depth == 0 || any_old(&entry.path(), depth - 1, idle, now)) {
                    return true;
                }
            } else if meta.modified().map_or(true, |written| now.duration_since(written).is_ok_and(|age| age >= idle)) {
                return true;
            }
        }
        false
    }
    any_old(&config_dir.join("projects"), SESSION_FILE_DEPTH, idle, now)
}

/// `agent:compactat`: the context size, in tokens, at which Claude agents
/// auto-compact. `0` leaves Claude Code's own point (the window minus 33K,
/// about 967K on a 1M window). `docs/specs/SPEC_AGENT_SELF_COMPACTION_2026_10_23.md` §3.1.
pub const SETTING_COMPACT_AT: &str = "agent:compactat";
pub const DEFAULT_COMPACT_AT: u64 = 600_000;
/// Claude Code compacts at its auto-compact window minus this much.
const AUTO_COMPACT_MARGIN: u64 = 33_000;
/// The range Claude Code accepts for `autoCompactWindow`.
const AUTO_COMPACT_WINDOW_RANGE: (u64, u64) = (100_000, 1_000_000);
/// The value applied by hand on every host on 2026-10-23, before this setting
/// existed: AgentMux's own, so the setting may move it.
const HAND_APPLIED_AUTO_COMPACT_WINDOW: u64 = 633_000;
const AUTO_COMPACT_WINDOW_KEY: &str = "autoCompactWindow";
/// What AgentMux last wrote into a config dir's `settings.json`, so a value it
/// wrote can follow the setting while one a person chose is left alone.
const SEEDED_SIDECAR: &str = ".agentmux-seeded.json";

static CONFIG: std::sync::OnceLock<std::sync::Arc<crate::backend::wconfig::ConfigState>> = std::sync::OnceLock::new();

/// Attach the live settings (bootstrap), so [`SETTING_COMPACT_AT`] can be read.
pub fn install_config(config: std::sync::Arc<crate::backend::wconfig::ConfigState>) {
    let _ = CONFIG.set(config);
}

/// A string setting now, when it is set and not empty.
pub fn live_setting_str(key: &str) -> Option<String> {
    let value = CONFIG.get()?.get_settings().extra.get(key)?.as_str()?.trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// A numeric setting now.
pub fn live_setting_u64(key: &str) -> Option<u64> {
    CONFIG.get()?.extra_u64(key)
}

/// `cli:usepath`: the ids of the providers whose CLI is the person's own copy on
/// PATH, not AgentMux's (SPEC_ISOLATED_INSTALL_FOR_NON_NPM_CLIS_2026_11_05.md §3).
pub const SETTING_USE_PATH: &str = "cli:usepath";

/// `provider_id` is listed in [`SETTING_USE_PATH`] now. Absent: AgentMux's copy.
pub fn uses_path_cli(provider_id: &str) -> bool {
    CONFIG.get().is_some_and(|c| path_listed(&c.get_settings().extra, provider_id))
}

fn path_listed(extra: &std::collections::HashMap<String, serde_json::Value>, provider_id: &str) -> bool {
    let ids = extra.get(SETTING_USE_PATH).and_then(serde_json::Value::as_array);
    ids.is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(provider_id)))
}

/// [`SETTING_COMPACT_AT`] now, or its default.
pub fn compact_at_setting() -> u64 {
    CONFIG.get().and_then(|c| c.extra_u64(SETTING_COMPACT_AT)).unwrap_or(DEFAULT_COMPACT_AT)
}

/// The `autoCompactWindow` that makes Claude Code compact at `compact_at`
/// tokens, clamped to the range it accepts; `None` for `0`, which leaves
/// Claude Code's own.
pub fn auto_compact_window(compact_at: u64) -> Option<u64> {
    (compact_at > 0).then(|| (compact_at + AUTO_COMPACT_MARGIN).clamp(AUTO_COMPACT_WINDOW_RANGE.0, AUTO_COMPACT_WINDOW_RANGE.1))
}

/// Seeds Claude Code's `autoCompactWindow` into a config dir's
/// `settings.json` from [`SETTING_COMPACT_AT`] (`compact_at`), so agents
/// compact at that size instead of near a full 1M window.
///
/// Writes it when absent, or when the present value is AgentMux's own (the
/// one recorded in [`SEEDED_SIDECAR`], or 633,000 with no sidecar); any other
/// value is a person's choice and is left alone. `compact_at` 0 removes
/// AgentMux's own value. Claude only; never rewrites a `settings.json` it
/// can't parse as a JSON object. Returns `Ok(true)` only when it wrote.
pub fn seed_auto_compact_window(provider: &ProviderConfig, config_dir: &str, compact_at: u64) -> std::io::Result<bool> {
    if provider.auth_dir_name != "claude" {
        return Ok(false);
    }
    if config_dir.trim().is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "config_dir is empty"));
    }
    let dir = std::path::Path::new(config_dir);
    let path = dir.join("settings.json");
    let mut settings = match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(serde_json::Value::Object(map)) => map,
            _ => return Ok(false),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(e) => return Err(e),
    };
    let seeded = read_sidecar(dir).get(AUTO_COMPACT_WINDOW_KEY).and_then(serde_json::Value::as_u64);
    let current = settings.get(AUTO_COMPACT_WINDOW_KEY);
    let ours = match current {
        None => true,
        Some(v) => v.as_u64().is_some_and(|n| Some(n) == seeded || (seeded.is_none() && n == HAND_APPLIED_AUTO_COMPACT_WINDOW)),
    };
    if !ours {
        return Ok(false);
    }
    let current = current.and_then(serde_json::Value::as_u64);
    let desired = auto_compact_window(compact_at);
    if current == desired && seeded == desired {
        return Ok(false);
    }
    match desired {
        Some(window) => {
            settings.insert(AUTO_COMPACT_WINDOW_KEY.to_string(), serde_json::json!(window));
            write_json_atomically(&path, &serde_json::Value::Object(settings))?;
            set_sidecar_key(dir, AUTO_COMPACT_WINDOW_KEY, Some(window))?;
            Ok(true)
        }
        None => {
            let _ = set_sidecar_key(dir, AUTO_COMPACT_WINDOW_KEY, None);
            if current.is_none() {
                return Ok(false);
            }
            settings.remove(AUTO_COMPACT_WINDOW_KEY);
            write_json_atomically(&path, &serde_json::Value::Object(settings))?;
            Ok(true)
        }
    }
}

/// What AgentMux last wrote into `dir`'s [`SEEDED_SIDECAR`]; empty when there is none.
fn read_sidecar(dir: &std::path::Path) -> serde_json::Map<String, serde_json::Value> {
    match std::fs::read_to_string(dir.join(SEEDED_SIDECAR)).ok().and_then(|t| serde_json::from_str(&t).ok()) {
        Some(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    }
}

/// Records (`Some`) or forgets (`None`) one key in the sidecar, keeping the others. The file goes when the last key does.
fn set_sidecar_key(dir: &std::path::Path, key: &str, value: Option<u64>) -> std::io::Result<()> {
    let mut record = read_sidecar(dir);
    match value {
        Some(v) => record.insert(key.to_string(), serde_json::json!(v)),
        None => record.remove(key),
    };
    let path = dir.join(SEEDED_SIDECAR);
    if record.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    write_json_atomically(&path, &serde_json::Value::Object(record))
}

fn write_json_atomically(path: &std::path::Path, value: &serde_json::Value) -> std::io::Result<()> {
    let body = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.agentmux-tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

/// Seeds every Claude setting AgentMux manages into `config_dir`'s
/// `settings.json`: transcript retention and the auto-compact window, and
/// the Explore sub-agent's model. Each
/// soft-fails on its own; returns what couldn't be written, and why.
pub fn seed_managed_claude_settings(provider: &ProviderConfig, config_dir: &str) -> Vec<(&'static str, std::io::Error)> {
    let mut failed = Vec::new();
    if let Err(e) = seed_transcript_retention_if_missing(provider, config_dir) {
        // Claude Code's 30-day default would sweep the account's shared history.
        failed.push(("transcript retention", e));
    }
    if let Err(e) = seed_auto_compact_window(provider, config_dir, compact_at_setting()) {
        failed.push(("the auto-compact window", e));
    }
    if provider.auth_dir_name == "claude" {
        if let Err(e) = crate::backend::subagent_model::seed_explore_agent(config_dir, crate::backend::subagent_model::explore_model().as_deref()) {
            failed.push(("the Explore sub-agent's model", e));
        }
    }
    failed
}

/// `provider`'s DEFAULT auth/config dir: `~/.agentmux/shared/providers/<auth_dir_name>/`
/// — account-wide and version/channel-independent, so one login is shared by
/// every instance (the structural fix for the per-channel validate-spin
/// regression). A per-account auth dir (identity_handlers) still wins
/// for explicit multi-account. Shared by agent open and `provider.ensureauthdir`.
pub fn default_auth_dir(provider: &ProviderConfig) -> Result<String, String> {
    if let Some(paths) = agentmux_common::DataPaths::from_env() {
        return Ok(paths.provider_auth_dir(provider.auth_dir_name).to_string_lossy().into_owned());
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map_err(|_| "cannot determine home directory".to_string())?;
    Ok(format!("{}/.agentmux/shared/providers/{}", home, provider.auth_dir_name))
}

/// Prepare an isolated provider auth/config directory for use as
/// `CLAUDE_CONFIG_DIR` (or a provider's equivalent): create it, then apply
/// every isolation guarantee that directory needs before a CLI is pointed
/// at it.
///
/// Exists so callers cannot obtain a usable auth dir WITHOUT its isolation
/// guarantees — the spawn paths call this instead of `create_dir_all` +
/// a separately-skippable seed step. Deleting the isolation from a spawn
/// path now means deleting the directory preparation too, which fails
/// loudly instead of silently reopening the leak. See
/// `docs/specs/SPEC_ISOLATE_HOST_CLAUDE_MD_2026_08_31.md` and
/// `docs/reports/REPORT_CLAUDE_CONFIG_DIR_ISOLATION_EVIDENCE_2026_09_01.md`
/// (the live three-arm experiment proving the leak is real and this closes
/// it).
pub fn prepare_provider_auth_dir(
    provider: &ProviderConfig,
    auth_dir: &str,
) -> std::io::Result<()> {
    if auth_dir.trim().is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "auth_dir is empty",
        ));
    }
    std::fs::create_dir_all(auth_dir)?;
    seed_claude_md_placeholder_if_missing(provider, auth_dir)?;
    for (what, e) in seed_managed_claude_settings(provider, auth_dir) {
        tracing::warn!(auth_dir, error = %e, "could not set Claude's {what}");
    }
    Ok(())
}

/// The actual comparison, split out with the reference side pre-resolved
/// (not calling `get_home_dir()` internally) so it's directly testable
/// against a tempdir instead of the real `$HOME`/`%USERPROFILE%` — same
/// "inject the path, don't resolve it internally" pattern
/// `read_claude_global_config` already uses (`agent_handlers/bundle.rs`).
fn paths_resolve_to_same_dir(reference: &std::path::Path, candidate: &str) -> bool {
    let candidate_path = std::path::Path::new(candidate);

    if let (Ok(canon_reference), Ok(canon_candidate)) =
        (std::fs::canonicalize(reference), std::fs::canonicalize(candidate_path))
    {
        return canon_reference == canon_candidate;
    }

    normalize_path_lexically(reference) == normalize_path_lexically(candidate_path)
}

/// Lexically normalizes a path with NO filesystem access (unlike
/// `canonicalize`, safe to call on a path that doesn't exist). Collapses
/// `.` and `..` components (codex P1, PR #2802: without this, a not-yet-
/// created dir like `$HOME/.claude/.` compared unequal to `$HOME/.claude`
/// under plain string comparison, bypassing the guard entirely on a fresh
/// machine — a `..` segment is normalized the same way for the same
/// reason). Never pops past a root/prefix/leading `..` — a leading `..`
/// with nothing to cancel stays literal, standard lexical-normalization
/// semantics.
fn normalize_path_lexically(p: &std::path::Path) -> String {
    use std::path::Component;

    let mut normalized: Vec<Component> = Vec::new();
    for component in p.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(normalized.last(), Some(Component::Normal(_))) {
                    normalized.pop();
                } else {
                    normalized.push(component);
                }
            }
            other => normalized.push(other),
        }
    }
    let joined: std::path::PathBuf = normalized.into_iter().collect();
    let as_str = joined.to_string_lossy().replace('\\', "/");
    let trimmed = as_str.trim_end_matches('/');

    // codex P2, PR #2802: case-fold only on platforms whose default
    // filesystem is case-insensitive (Windows, macOS). Unconditionally
    // lowercasing made a not-yet-created `$HOME/.CLAUDE` compare equal to
    // `$HOME/.claude` on Linux (case-sensitive ext4) — once both existed,
    // canonicalize would correctly tell them apart, so the guard's
    // verdict depended on creation order instead of being deterministic.
    if cfg!(target_os = "windows") || cfg!(target_os = "macos") {
        trimmed.to_lowercase()
    } else {
        trimmed.to_string()
    }
}

/// Whether `path` matches ANY registered provider's
/// `startup_instructions_filename` — used by the "click Launch" RPC write
/// path (`editor_handlers.rs`'s `WriteAgentConfig` handler), which receives
/// an already-built file list from the frontend with no accompanying
/// provider ID, so it can't otherwise tell "this is the startup
/// instructions file" from "this is some other config file" without either
/// re-deriving the mapping itself (drift risk) or checking membership here
/// (single source of truth). See
/// docs/specs/SPEC_PROVIDER_AWARE_STARTUP_INSTRUCTIONS_2026_08_24.md §3.
pub fn is_known_startup_instructions_filename(path: &str) -> bool {
    REGISTRY
        .values()
        .any(|p| p.startup_instructions_filename == Some(path))
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests;

#[cfg(test)]
mod native_instruction_sources_tests;
