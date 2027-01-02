// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A system tool the provider's CLI needs at runtime. Examples: Claude
 * Code calls `git` from inside session-start; the GitHub Copilot CLI
 * wraps `gh`; every npm-installed provider needs Node.js/npm to reach
 * `npm install -g <npmPackage>` before it exists at all (`NODE_PREREQ`/
 * `NPM_PREREQ`, catalog.ts).
 *
 * Node/npm are ALSO checked at launch time by `checkNodejsForProvider`
 * (agent-launch-env.ts), through the same srv `resolve.prereqs` command —
 * a secondary check (e.g. Node removed after install), not the primary gate
 * (tracking issue #2940).
 *
 * Probed pre-launch via the `resolve.prereqs` RPC. Missing prereqs
 * show as the Tools step of the new-agent panel, with platform-aware install links.
 * See docs/specs/SPEC_PROVIDER_SYSTEM_PREREQS_2026_05_18.md.
 */
export interface SystemPrereq {
    /** Binary name to look up via `where` (Windows) / `which` (Unix). */
    tool: string;
    /** Display label in the banner. Defaults to `tool` if omitted. */
    label?: string;
    /** Per-platform official install URLs. Curated landing pages so
     *  the link reads as intentional, not a generic Google search. */
    installUrls: {
        windows: string;
        macos: string;
        linux: string;
    };
    /** Anchor text shown for the install link, per platform. Falls
     *  back to "Install {label}" when omitted. */
    installLinkText?: {
        windows?: string;
        macos?: string;
        linux?: string;
    };
    /** Lowest version the provider's CLI runs on, e.g. "24.16.0". When set,
     *  the pre-launch check also reads the installed version and treats an
     *  older one like a missing tool. See prereq-check.ts. */
    minVersion?: string;
}

/** One selectable model for a provider's `--model` flag. */
export interface ProviderModel {
    value: string;          // the model string passed to the CLI (e.g. "opus", "gpt-5.5")
    label: string;          // UI label
    default?: boolean;      // the default model for this provider
    description?: string;   // optional one-liner shown in the /model picker
    aliases?: string[];     // optional /model aliases (e.g. "claude-opus")
    /** The reasoning efforts this model takes, in the CLI's order, when the
     *  account's own list says (Codex: `low` … `ultra`, different per model).
     *  Absent: the provider's own levels (Claude's five). */
    efforts?: string[];
    /** The effort the CLI uses when none is passed (Codex, from the same list). */
    defaultEffort?: string;
}

/** A built-in harness: every one is standard (there is no preview tier). srv's `Tier` also has `Custom`, for a harness
 *  the person registers, which is not in this catalog; catalog-parity.test.ts keeps the two equal. */
export type ProviderTier = "first_class";

/** One sign-in a harness offers in its "Log in" menu. */
export interface LoginChoice {
    id: string;
    /** The menu row's text. */
    label: string;
    /** The sign-in program, found in the folder of the harness's own command (`pi` beside `pi-acp`). */
    program: string;
    loginArgs: string[];
    /** The check that says the sign-in worked (its exit status). */
    checkArgs: string[];
    /** See `ProviderDefinition.loginEnterFirst`. */
    enterFirst?: boolean;
    /** The service an API key for this provider is kept as (an account of the Connectors' key accounts: "anthropic", "openai"). Absent: the provider takes no key through the harness. */
    apiKeyService?: string;
    /** Who this provider signs in through, when only that (GitHub Copilot: "GitHub"): the panel says so and offers no key box. */
    signInOnlyVia?: string;
    /** The provider has no sign-in, only a key (OpenRouter): picking it opens the panel's key box and runs no login. */
    keyOnly?: boolean;
    /** A plain line the panel shows under the sign-in's own text (why only a key, or what the sign-in is). */
    note?: string;
}

export interface ProviderDefinition {
    id: string;
    /** Always `first_class` for a built-in harness; it decides nothing about containers. */
    tier: ProviderTier;
    displayName: string;
    cliCommand: string;
    defaultArgs: string[];
    styledArgs: string[];        // CLI flags for JSON streaming mode (documentation; use launchArgs for actual invocation)
    outputFormat: "claude-stream-json" | "qwen-stream-json" | "gemini-json" | "codex-json" | "kimi-stream-json" | "agy-stream-json" | "acp" | "opencode-acp" | "msp" | "raw";
    styledOutputFormat: "claude-stream-json" | "qwen-stream-json" | "gemini-json" | "codex-json" | "kimi-stream-json" | "agy-stream-json" | "acp" | "opencode-acp" | "msp" | "raw";
    // "oauth": a per-account login AgentMux isolates and binds to the agent
    // (launch is blocked until an account is chosen). "api-key": a key from
    // the agent's bound account. "cli-managed": the CLI keeps its own sign-in for
    // the whole machine (Grok's, OpenCode's), so there is nothing to bind;
    // the auth check still runs.
    authType: "oauth" | "api-key" | "cli-managed";
    authCheckCommand: string[];  // e.g. ["auth", "status", "--json"]
    authLoginCommand: string[];  // e.g. ["auth", "login"]
    /** Set for a harness with no sign-in command: what the person is told to add. Nothing is run to sign it in. */
    signInHelp?: string;
    // What to do in the terminal window the login opens, for a CLI whose login shows no link or code of its own (Pi's
    // is its interactive screen). Shown beside "Waiting for you to finish logging in…".
    terminalLoginHint?: string;
    npmPackage: string;          // npm package name for local install
    // AgentMux downloads this CLI's pinned release itself (not an npm package):
    // srv's registry (`backend/cli_download.rs`) names the file and its hash, the
    // client only asks. With `npmPackage` empty this is what makes Install appear.
    managedInstall?: boolean;
    // Packages installed with `npmPackage`, in the same npm run and dir (Pi's
    // pi-acp adapter runs the `pi` package). Display only: srv adds them from
    // its own registry (`ProviderConfig::companion_npm_packages`).
    companionNpmPackages?: { name: string; version: string }[];
    pinnedVersion: string;       // version to install ("latest" or specific)
    // Where the newest release is published, for a CLI that isn't on npm
    // (with npm, `npmPackage` says it). Read by the version drift report from
    // this file, so keep each on one line.
    versionSource?: { kind: "pypi" | "github-release" | "vendor"; package?: string; repo?: string; url?: string };
    docsUrl: string;
    windowsInstallCommand: string;  // official installer for Windows (powershell)
    unixInstallCommand: string;      // official installer for macOS/Linux (bash)
    // The install step may run that command for the person, in a terminal pane they can read, when they click (the vendor's
    // own installer, which AgentMux neither fetches nor pins). Off: the step shows the command to copy.
    vendorInstallerRunnable?: boolean;
    icon: string;
    unsetEnv?: string[];         // env vars to unset before launching (e.g. nested-session guards)
    // Auth isolation — each provider gets its own versioned config dir
    authConfigDirEnvVar: string;        // env var that redirects the provider's config/auth dir
    authDirName: string;                // subdir name under {dataDir}/auth/ (e.g. "claude")
    authExtraEnv?: Record<string, string>;  // extra env vars needed for auth isolation (e.g. GEMINI_FORCE_FILE_STORAGE)
    // Launch args — the complete CLI args for a single turn (replaces hardcoded ["-p", ...styledArgs])
    // The user message is written to subprocess stdin; these args put the CLI in non-interactive mode.
    launchArgs: string[];
    // Set for a CLI that ignores stdin and takes the prompt as an argument
    // (`<cli> -p <prompt>`): the flag that carries it. No provider sets it now. Written to pane meta as
    // `agent:prompt_arg_flag`; mirrors `ProviderConfig::prompt_arg_flag` in
    // crates/srv-core/src/backend/providers.rs.
    promptArgFlag?: string;
    // Resume flag — how to pass a session ID for multi-turn continuity.
    // null means this provider does not support simple-flag resume (e.g. Codex uses a subcommand).
    resumeFlag: string | null;
    // Provider-specific session continuation argv strategy. Omitted providers
    // infer "flag" from resumeFlag or "none" when resumeFlag is null.
    resumeStrategy?: "none" | "flag" | "codex-exec";
    // JSON field name containing the session/thread ID in the CLI's init event.
    sessionIdField: string;
    // Controller type: "persistent" keeps a long-running process with stdin streaming,
    // "subprocess" spawns a fresh process per turn with --resume,
    // "acp" uses the Agent Client Protocol (JSON-RPC 2.0 over stdio).
    // "msp": Muse Code's own protocol (`muse serve`, JSON-RPC 2.0 over stdio).
    // "terminal": the CLI's own UI in a terminal pane (no structured interface).
    controllerType: "persistent" | "subprocess" | "acp" | "msp" | "terminal";
    // Launch args for persistent mode (--input-format stream-json, no -p).
    // Only used when controllerType is "persistent".
    persistentLaunchArgs?: string[];
    // Spawn the auth login subprocess under a PTY (instead of plain
    // piped stdio). Required by providers whose auth subcommand checks
    // `isatty()` and refuses to run otherwise — currently OpenClaw's
    // `openclaw models auth login --provider <id>`. The host's
    // `run_cli_login` reads this flag and chooses the PTY branch.
    requiresLoginTty?: boolean;
    /** The login command opens its own sign-in page, so on this computer AgentMux opens none (`force-login.ts`). */
    loginOpensBrowser?: boolean;
    /** When false, the sign-in panel hides the paste-code step. A device login finishes once the person confirms in the browser. Omitted means the step is shown. */
    pasteLoginCode?: boolean;
    // Set when this provider's login subcommand is known to NEVER print a
    // scrapeable OAuth URL (distinct from requiresLoginTty — OpenClaw needs a
    // TTY but does print a URL through it). When true, runProviderLogin's
    // tier-1 PTY/pipe URL-capture attempt is skipped entirely instead of
    // burning its ~15s capture timeout on a documented dead end.
    //
    // No catalog entry sets this anymore: Claude was the only one, and its
    // pinned CLI (2.1.198+) now prints the authorize URL under our PTY spawn
    // (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §2, 2026-08-03 probes) —
    // so the flag was dropped there. Kept as a behavior-gate mechanism: a
    // future provider whose CLI genuinely prints nothing should set it rather
    // than reintroducing per-call-site skipTier1 hardcoding.
    headlessLoginUrlUnsupported?: boolean;
    /** A harness that fronts several providers' sign-ins (Pi): "Log in" opens a menu of them, and the one picked runs
     *  in place of `authLoginCommand` and `authCheckCommand`. */
    loginChoices?: LoginChoice[];
    /** The login's first output is a question the app answers with Enter (Pi's GitHub Copilot asks for an Enterprise
     *  domain, blank for github.com), before the link and code come. */
    loginEnterFirst?: boolean;
    /** The harness's own sign-in runs in the agent's container when the agent is a container agent (srv's `auth.start` with
     *  `containerBlockId`: Claude's, and Hermes's Nous Portal sign-in). Without it this computer's sign-in never reaches a container agent. */
    signInInContainer?: boolean;
    /** A container agent's sign-in runs in its container, never this computer's: the pane's sign-in buttons and `/login`
     *  run it from the pane (`flows/container-sign-in.ts`), and "Sign in with terminal" types this command into its Shell
     *  drawer (`flows/shell-sign-in.ts`). */
    containerShellSignIn?: string;
    /** System tools the provider's CLI needs at runtime. Probed before
     *  the user launches the agent so we can show install links
     *  instead of letting the CLI fail with cryptic stderr. */
    systemPrereqs?: SystemPrereq[];
    // No `contextWindow`: a window belongs to a model (and its session
    // configuration), not a provider. The context meter takes it from the
    // CLI's own report, else the model-name table, else shows it as unknown
    // (store/agent-pane-state/context-reading.ts). A provider-wide constant
    // put "200k" under every Claude model, Sonnet 5.5's 1M included.
    /**
     * AgentMux-side model choices for this provider's `--model` flag. Drives the
     * `/model` slash command (and, for Claude, the control-bar dropdown). Mark one
     * `default`. Omit for providers whose model is chosen in their own config
     * (muxcode/openclaw/pi/copilot) — those show no AgentMux model picker.
     * NOTE: model strings move with the upstream provider — keep current; see
     * docs/providers/PROVIDER_MODELS_EFFORT_SETTINGS_2026-06.md.
     */
    models?: ProviderModel[];
    /**
     * Env var this harness reads to redirect its model vendor backend (e.g.
     * Claude Code's `ANTHROPIC_BASE_URL`, pointing it at a proxy/Bedrock/
     * OpenRouter instead of Anthropic's default endpoint). Omit when a
     * harness isn't confirmed to support redirection — the harness (CLI
     * driving the session) and the model vendor (LLM backend actually
     * serving responses) are independent dimensions; this is the declared
     * capability side of that split. Mirrors Rust's
     * `ProviderConfig::base_url_env_var` — set only where independently
     * verified, not guessed.
     */
    baseUrlEnvVar?: string;
    /**
     * Intelligence model vendors this harness talks to, most-default-first
     * (e.g. claude → `["anthropic"]`, openclaw → `["openai", "anthropic",
     * "google"]` since it's model-agnostic). Purely descriptive/display
     * data — drives the dual-icon vendor badge and `resolveEffectiveVendor`'s
     * default-vendor inference; does not gate anything at launch. Mirrors
     * Rust's `ProviderConfig::supported_vendors`.
     */
    supportedVendors?: string[];
    /**
     * Path (relative to the agent's working directory) this provider
     * natively auto-discovers its startup instructions from — e.g.
     * `"CLAUDE.md"`, `"AGENTS.md"`, `".pi/APPEND_SYSTEM.md"`. Omitted when
     * no native file-based convention is confirmed to exist (a provider
     * with none leaves this unset) — `build_config_files` (srv) skips writing the instructions
     * file entirely in that case. Mirrors Rust's
     * `ProviderConfig::startup_instructions_filename` — set only where
     * independently verified against the provider's own docs, not
     * guessed. See
     * docs/specs/SPEC_PROVIDER_AWARE_STARTUP_INSTRUCTIONS_2026_08_24.md §2.
     */
    startupInstructionsFilename?: string;
}
