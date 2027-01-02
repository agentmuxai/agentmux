// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { COMPANION_PINS, PINNED } from "./pins.generated";
import type { LoginChoice, ProviderDefinition, SystemPrereq } from "./types";

/** Shared git prereq — claude-code calls `git` from session-start
 *  (issue anthropics/claude-code#29898), and other CLIs use git for
 *  project context. Curated install URLs per platform. */
const GIT_PREREQ: SystemPrereq = {
    tool: "git",
    label: "Git",
    installUrls: {
        windows: "https://git-scm.com/download/win",
        macos: "https://git-scm.com/download/mac",
        linux: "https://git-scm.com/download/linux",
    },
    installLinkText: {
        get windows() { return t("providerCatalog.installGitWindows"); },
        get macos() { return t("providerCatalog.installGitMac"); },
        get linux() { return t("providerCatalog.installGit"); },
    },
};

/** Shared Node.js prereq. Every provider below except the native-binary ones (grok, muse) is
 *  installed via `npm install <npmPackage>` (the new-agent panel's Install step ->
 *  install.start -> `Command::new("npm.cmd"/"npm")`, agentmux-srv's
 *  install_handlers.rs) — on a machine with no Node.js/npm, that spawn
 *  fails immediately with a raw, unfriendly OS error and no recovery path
 *  (confirmed live: fresh-PC onboarding investigation, tracking issue
 *  #2940). `git`/`node`/`npm`/`python` are already fully wired as
 *  one-click-installable ids in AgentCreatePanel's SYSTEM_INSTALLABLE_IDS
 *  and agentmux-srv's system_install_handlers.rs (winget/brew/pkexec) —
 *  this constant just routes providers through that already-working gate
 *  instead of letting them hit the raw npm-spawn failure. */
export const NODE_PREREQ: SystemPrereq = {
    tool: "node",
    label: "Node.js",
    installUrls: {
        windows: "https://nodejs.org/",
        macos: "https://nodejs.org/",
        linux: "https://nodejs.org/",
    },
    installLinkText: {
        get windows() { return t("providerCatalog.installNode"); },
        get macos() { return t("providerCatalog.installNode"); },
        get linux() { return t("providerCatalog.installNode"); },
    },
};

/** Separate from NODE_PREREQ deliberately (Codex P1, PR #2947): on Linux,
 *  the distro's `nodejs` package can be installed without `npm` (historically
 *  split packages on Debian/Ubuntu) — `where node`/`which node` succeeds
 *  while npm is genuinely missing. Probing only `node` would report this
 *  requirement satisfied and still send the user into the same unrecoverable
 *  npm-spawn crash NODE_PREREQ exists to prevent. */
const NPM_PREREQ: SystemPrereq = {
    tool: "npm",
    label: "npm",
    installUrls: {
        windows: "https://nodejs.org/",
        macos: "https://nodejs.org/",
        linux: "https://nodejs.org/",
    },
    installLinkText: {
        get windows() { return t("providerCatalog.installNodeNpm"); },
        get macos() { return t("providerCatalog.installNodeNpm"); },
        get linux() { return t("providerCatalog.installNodeNpm"); },
    },
};

export const PROVIDERS: Record<string, ProviderDefinition> = {
    claude: {
        id: "claude",
        tier: "first_class",
        displayName: "Claude Code",
        cliCommand: "claude",
        defaultArgs: [],
        styledArgs: ["--output-format", "stream-json", "--verbose", "--include-partial-messages", "--dangerously-skip-permissions"],
        outputFormat: "raw",
        styledOutputFormat: "claude-stream-json",
        authType: "oauth",
        authCheckCommand: ["auth", "status", "--json"],
        // NOTE (2026-08-03, SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §2): in-app
        // OAuth is VIABLE again for Claude — this supersedes the 2026-06-23
        // "DEAD END for Claude v2.1.x" verdict (SPEC_HOST_CLI_LOGIN_CAPTURE §0),
        // whose factual basis (v2.1.183 never printed a login URL when
        // host-spawned) is stale. Live probes on 2026-08-03 against the pinned
        // CLI (2.1.198) and a current global install (2.1.214) confirmed that
        // `claude auth login`, spawned under a PTY with an isolated
        // CLAUDE_CONFIG_DIR and no DISPLAY, prints the full PKCE authorize URL
        // ("If the browser didn't open, visit: https://claude.com/cai/oauth/
        // authorize?…"), then prompts `Paste code here if prompted >` on stdin —
        // and if the user authorizes in a browser, the CLI detects completion
        // on its own (polling keyed by `state`) and exits successfully with no
        // paste needed. So tier 1 of runProviderLogin (URL capture + the
        // AuthUrlBox paste UI, via the existing set_provider_auth stdin
        // plumbing) works end to end; older CLIs that print nothing are handled
        // by the behavior-gate fallthrough to tiers 2/3 (spec §3.2), not a
        // version check. This is also the login argv the in-app session spawns
        // (spec §3.2's "login argv" — it was already here as the auth metadata).
        authLoginCommand: ["auth", "login"],
        // Run `claude auth login` under a PTY (run_cli_login's PTY branch).
        // Spawned with plain pipes from the GUI host, the CLI exits cleanly
        // ~5s after printing the OAuth URL — before the user can return from
        // the browser and paste the code — so the login always appeared stuck
        // on the URL. (Reproduced extensively: standalone runs with a
        // controlling terminal stay alive at the "Paste code here >" prompt;
        // only the host's terminal-less pipe spawn exits early.) A PTY makes
        // the CLI fully interactive (isTTY + a controlling terminal), so it
        // stays alive for the paste. See docs / run_cli_login_pty.
        requiresLoginTty: true,
        loginOpensBrowser: true,
        // A container agent signs in inside its container (the pane's button, or "with terminal" in its Shell drawer),
        // never with this computer's login.
        signInInContainer: true,
        containerShellSignIn: "claude auth login",
        // `headlessLoginUrlUnsupported` was dropped here on 2026-08-03
        // (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.2): the pinned CLI
        // (2.1.198+) DOES print a scrapeable authorize URL under our PTY spawn
        // (see the probe note above), so tier 1's URL capture is live again for
        // Claude. The flag itself remains in ProviderDefinition as a
        // behavior-gate for providers whose CLI genuinely never prints one.
        npmPackage: "@anthropic-ai/claude-code",
        // Keep in sync with crates/srv-core/src/backend/providers.rs `pinned_version`,
        // enforced by ./pin-consistency.test.ts.
        pinnedVersion: PINNED.claude,
        docsUrl: "https://docs.anthropic.com/claude-code",
        windowsInstallCommand: "irm https://claude.ai/install.ps1 | iex",
        unixInstallCommand: "curl -fsSL https://claude.ai/install.sh | bash",
        icon: "robot",
        unsetEnv: ["CLAUDECODE"],
        authConfigDirEnvVar: "CLAUDE_CONFIG_DIR",
        authDirName: "claude",
        // Documented Claude Code behavior: redirects the CLI at a non-Anthropic
        // (or proxied) backend — Bedrock, Vertex, OpenRouter, a custom proxy.
        // Mirrors crates/srv-core/src/backend/providers.rs `base_url_env_var`.
        baseUrlEnvVar: "ANTHROPIC_BASE_URL",
        supportedVendors: ["anthropic"],
        startupInstructionsFilename: "CLAUDE.md",
        // `--exclude-dynamic-system-prompt-sections`: keeps the system prompt
        // byte-identical across agents so the prompt cache holds (#1964). Same
        // argv as `static CLAUDE` in agentmux-srv providers.rs, which
        // pin-consistency.test.ts now enforces.
        launchArgs: ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--dangerously-skip-permissions", "--exclude-dynamic-system-prompt-sections"],
        resumeFlag: "--resume",
        sessionIdField: "session_id",
        // Persistent (bidirectional stream-json) + the Agent SDK CONTROL PROTOCOL
        // is the only way AskUserQuestion works headless: the CLI auto-rejects it
        // ("Error: Answer questions?") unless launched with `--permission-prompt-tool
        // stdio` and answered via a control_response. `--dangerously-skip-permissions`
        // DISABLES that routing, so it must NOT be here. The persistent controller's
        // control-frame handler (`handle_control_frame`) auto-allows ordinary tools to
        // preserve today's yolo UX and surfaces only AskUserQuestion to the user. Keep
        // in sync with `static CLAUDE` in crates/srv-core/src/backend/providers.rs.
        // `--replay-user-messages`: a message another session sends this agent arrives in the
        // stream (crates/srv-core/src/backend/cli_native); srv keeps the replays out of the transcript.
        // controllerType selects persistentLaunchArgs over launchArgs in agent-model.ts.
        // Spec: docs/specs/SPEC_AGENT_CONTROL_PROTOCOL_2026_06_15.md.
        controllerType: "persistent",
        persistentLaunchArgs: ["--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--exclude-dynamic-system-prompt-sections", "--replay-user-messages", "--permission-prompt-tool", "stdio", "--permission-mode", "default"],
        // Claude Code calls `git` at session-start (issue
        // anthropics/claude-code#29898). Without git the CLI fails
        // with `Error: Git is required but was not found.`.
        // Node 22+: `engines` of @anthropic-ai/claude-code. Older Node installs
        // fine and then fails at launch, so check it up front.
        systemPrereqs: [GIT_PREREQ, { ...NODE_PREREQ, minVersion: "22.0.0" }, NPM_PREREQ],
        // Labels carry the concrete version the pinned CLI (see `pinnedVersion`)
        // currently resolves each family alias to — curated, kept in sync on a
        // pin bump (SPEC_AGENT_MODEL_DROPDOWN_CLI_PIN_LOG Part B). The `value`
        // stays the family alias (opus/sonnet/haiku), which `--model` resolves
        // to exactly that version; when a family ever has TWO live versions,
        // switch those entries to concrete `--model` IDs (e.g. claude-sonnet-4-6).
        // `default: true` marks the family the runtime falls back to when no
        // model is set — it MUST match DEFAULT_RUNTIME_CONFIG.model (types.ts),
        // which is `sonnet` (faster default for routine turns). A mismatch here
        // desyncs the strip's Model dropdown from the actual default and is a
        // trap for any `models.find(m => m.default)` reader.
        // Descriptions are deliberately VERSION-FREE. The label carries the
        // version and is kept current with the app, or by `setProviderModels`;
        // a description that also named one could contradict it, which is
        // exactly what users saw — a row reading "Fable 5.1" above the text
        // "Claude Fable 5". Keep version numbers in `label` only.
        models: [
            { value: "opus", label: "Opus 5.6", get description() { return t("providerCatalog.highestQuality"); }, aliases: ["claude-opus"] },
            { value: "sonnet", label: "Sonnet 5.6", default: true, get description() { return t("providerCatalog.balanced"); }, aliases: ["claude-sonnet"] },
            { value: "haiku", label: "Haiku 5.5", get description() { return t("providerCatalog.fastest"); }, aliases: ["claude-haiku"] },
            // No confirmed generic "fable" alias (unlike opus/sonnet/haiku above) —
            // `claude --help` documents `--model` as taking "an alias for the latest
            // model (e.g. 'sonnet' or 'opus') or a model's full name", and lists no
            // fable shorthand — so this pins the concrete model id directly. Same id
            // family already relied on by context-window.ts's 1M band. Unlike the
            // alias rows above, a concrete id does NOT self-resolve, so
            // `setProviderModels` refreshes this row's `value` as well as its label.
            { value: "claude-fable-5-2", label: "Fable 5.2", get description() { return t("providerCatalog.longHorizon"); } },
        ],
    },
    codex: {
        id: "codex",
        tier: "first_class",
        displayName: "Codex CLI",
        cliCommand: "codex",
        defaultArgs: [],
        // exec subcommand runs non-interactively; --json emits NDJSON events; - reads prompt from stdin
        styledArgs: ["exec", "--json", "--dangerously-bypass-approvals-and-sandbox", "-"],
        outputFormat: "raw",
        styledOutputFormat: "codex-json",
        authType: "oauth",
        authCheckCommand: ["login", "status"],
        authLoginCommand: ["login"],
        npmPackage: "@openai/codex",
        pinnedVersion: PINNED.codex,
        docsUrl: "https://platform.openai.com/docs/codex",
        windowsInstallCommand: "npm install -g @openai/codex",
        unixInstallCommand: "npm install -g @openai/codex",
        icon: "robot",
        authConfigDirEnvVar: "CODEX_HOME",
        authDirName: "codex",
        supportedVendors: ["openai"],
        startupInstructionsFilename: "AGENTS.md",
        launchArgs: ["exec", "--json", "--dangerously-bypass-approvals-and-sandbox", "-"],
        // Codex resume requires a subcommand change (exec resume <id>), not a simple flag.
        resumeFlag: null,
        resumeStrategy: "codex-exec",
        sessionIdField: "thread_id",
        controllerType: "subprocess",
        systemPrereqs: [NODE_PREREQ, NPM_PREREQ],
        // Only a fallback: once a Codex account has run, the menu shows the
        // models that account offers, from the list its CLI caches
        // (`providers.models`, `replaceProviderModels`). These are that list as
        // a ChatGPT account had it on 2026-10-22, when OpenAI had retired every
        // id this catalog offered before (gpt-5.5, gpt-5.4, gpt-5.1-codex-max,
        // gpt-5.3-codex).
        models: [
            { value: "gpt-6-astra", label: "GPT-6-Astra", default: true, get description() { return t("providerCatalog.frontier"); } },
            { value: "gpt-5.6-sol", label: "GPT-5.6-Sol", get description() { return t("providerCatalog.olderWorkhorse"); } },
            { value: "gpt-5.6-terra", label: "GPT-5.6-Terra", get description() { return t("providerCatalog.olderBalanced"); } },
            { value: "gpt-5.6-luna", label: "GPT-5.6-Luna", get description() { return t("providerCatalog.olderFast"); } },
        ],
    },
    gemini: {
        id: "gemini",
        tier: "first_class",
        displayName: "Gemini CLI",
        cliCommand: "gemini",
        defaultArgs: [],
        // --output-format stream-json: NDJSON events; --yolo: auto-approve all tools;
        // -p "": enable headless/non-interactive mode (prompt comes from stdin)
        styledArgs: ["--output-format", "stream-json", "--yolo", "-p", ""],
        outputFormat: "raw",
        styledOutputFormat: "gemini-json",
        authType: "oauth",
        // No command of either kind: `gemini auth ...` is a prompt for the model. srv reads what is there (`gemini_signin`).
        authCheckCommand: [],
        authLoginCommand: [],
        get signInHelp() { return t("providerCatalog.geminiSignIn"); },
        npmPackage: "@google/gemini-cli",
        pinnedVersion: PINNED.gemini,
        docsUrl: "https://ai.google.dev/gemini-cli",
        windowsInstallCommand: "npm install -g @google/gemini-cli",
        unixInstallCommand: "npm install -g @google/gemini-cli",
        icon: "diamond",
        authConfigDirEnvVar: "GEMINI_CLI_HOME",
        authDirName: "gemini",
        supportedVendors: ["google"],
        startupInstructionsFilename: "GEMINI.md",
        authExtraEnv: { GEMINI_FORCE_FILE_STORAGE: "true" },
        launchArgs: ["--output-format", "stream-json", "--yolo", "-p", ""],
        resumeFlag: "-r",
        sessionIdField: "session_id",
        controllerType: "subprocess",
        // Node 20+: `engines` of @google/gemini-cli.
        systemPrereqs: [{ ...NODE_PREREQ, minVersion: "20.0.0" }, NPM_PREREQ],
    },
    // GitHub Copilot CLI — Microsoft's coding agent.
    // Runs in ACP mode (`--acp` flag) so the existing ACP controller
    // can drive it the same way it drives Pi. The CLI's
    // `-p`/`--prompt` non-interactive mode doesn't accept stdin for
    // the prompt yet (github/copilot-cli#96, #1046), so ACP is the
    // only path that composes with our existing subprocess+stdin
    // controller model. Documentation and CLI reference come from
    // discussion #493 (research-cli-context-files-2026-04-22).
    copilot: {
        id: "copilot",
        tier: "first_class",
        displayName: "GitHub Copilot CLI",
        cliCommand: "copilot",
        defaultArgs: [],
        styledArgs: ["--acp"],
        outputFormat: "acp",
        styledOutputFormat: "acp",
        authType: "oauth",
        // Copilot 1.0.x has `copilot login` and no `auth` command: `auth login` and `auth status` are read as a
        // prompt and exit 1 (its own ACP answer names `login`: acp_fixtures/copilot-1.0.122-signed-out.jsonl).
        // `--device-code` pins the flow that prints a link and a code, so the panel can show them; the default
        // opens a browser from inside the CLI, which a host-spawned login does not reach. There is no status
        // command: `--acp` makes srv ask the harness for a session (cli_handlers/acp_sign_in.rs).
        authCheckCommand: ["--acp"],
        authLoginCommand: ["login", "--device-code"],
        // Under a PTY the host reads the code off the line that carries the link (cli_login_device_code.rs).
        requiresLoginTty: true,
        // The device flow finishes when the person confirms on the page: there is no code to paste back.
        pasteLoginCode: false,
        npmPackage: "@github/copilot",
        pinnedVersion: PINNED.copilot,
        docsUrl: "https://docs.github.com/copilot/concepts/agents/about-copilot-cli",
        windowsInstallCommand: "npm install -g @github/copilot",
        unixInstallCommand: "npm install -g @github/copilot",
        icon: "github",
        authConfigDirEnvVar: "COPILOT_HOME",
        authDirName: "copilot",
        authExtraEnv: { COPILOT_AUTO_UPDATE: "false" },
        supportedVendors: ["github"],
        startupInstructionsFilename: "AGENTS.md",
        launchArgs: ["--acp"],
        resumeFlag: null,
        sessionIdField: "sessionId",
        controllerType: "acp",
        systemPrereqs: [NODE_PREREQ, NPM_PREREQ],
    },
    // Pi — the lightweight coding agent.
    // Standalone CLI, no gateway required. Pure coding agent with read/write/bash/edit tools.
    // Ideal when users want a fast, self-contained coding agent.
    pi: {
        id: "pi",
        tier: "first_class",
        displayName: "Pi",
        // pi speaks no ACP itself; the pi-acp adapter does, driving the pi
        // CLI installed beside it (`companionNpmPackages`). Mirrors
        // crates/srv-core/src/backend/providers.rs `static PI`;
        // SPEC_PI_HARNESS_VIA_PI_ACP_2026_10_06.md.
        cliCommand: "pi-acp",
        defaultArgs: [],
        styledArgs: [],
        outputFormat: "acp",
        styledOutputFormat: "acp",
        // pi keeps its logins and API keys in PI_CODING_AGENT_DIR (AgentMux's
        // shared Pi dir, `authConfigDirEnvVar`), one for all Pi agents, so
        // there's no account to bind. pi-acp has no status command; srv runs
        // the `pi` beside it as `pi --list-models`, which says "No models
        // available" until a provider is set up. Login is pi-acp's own
        // terminal method, which starts `pi` interactively.
        authType: "cli-managed",
        authCheckCommand: ["--list-models"],
        authLoginCommand: ["--terminal-login"],
        // `pi auth login <provider>` prints a link (and a code for GitHub) on a terminal, so "Log in" offers the
        // OAuth providers and signs in through the app's panel, as the other harnesses do. `--no-browser` has Pi print
        // the link and wait, instead of opening a browser of its own beside the app's. Google is not here: Pi asks it
        // for an API key, not a sign-in. Any other provider is the Pi window's `/login` ("Sign in with terminal").
        // Only a sign-in the vendor allows in a third-party harness is offered. Anthropic does not allow a Claude
        // subscription in one (API key or a cloud provider only), and GitHub names OpenCode, not Pi, for Copilot.
        get loginChoices() {
            const choice = (id: string, label: string, more: Partial<LoginChoice> = {}): LoginChoice => ({
                id,
                label,
                program: "pi",
                loginArgs: ["auth", "login", "--no-browser", id],
                checkArgs: ["auth", "check", "--provider", id],
                ...more,
            });
            return [
                choice("anthropic", t("providerCatalog.piChoice.anthropic"), {
                    apiKeyService: "anthropic",
                    keyOnly: true,
                    note: t("providerCatalog.piChoice.anthropicNote"),
                }),
                choice("openai-codex", t("providerCatalog.piChoice.openaiCodex"), {
                    apiKeyService: "openai",
                    note: t("providerCatalog.piChoice.openaiCodexNote"),
                }),
                choice("openrouter", t("providerCatalog.piChoice.openrouter"), { apiKeyService: "openrouter", keyOnly: true }),
            ];
        },
        get terminalLoginHint() { return t("providerCatalog.piLoginHint"); },
        // A terminal-only login (pi-acp's documented terminal auth method):
        // URL capture would only burn its timeout before the terminal opens.
        headlessLoginUrlUnsupported: true,
        npmPackage: "pi-acp",
        pinnedVersion: PINNED.pi,
        companionNpmPackages: [{ name: "@earendil-works/pi-coding-agent", version: COMPANION_PINS["@earendil-works/pi-coding-agent"] }],
        docsUrl: "https://github.com/badlogic/pi-mono",
        windowsInstallCommand: "npm install -g pi-acp @earendil-works/pi-coding-agent",
        unixInstallCommand: "npm install -g pi-acp @earendil-works/pi-coding-agent",
        icon: "terminal",
        authConfigDirEnvVar: "PI_CODING_AGENT_DIR",
        authDirName: "pi",
        supportedVendors: ["pi"],
        // AGENTS.md: pi skips the trust-protected .pi/APPEND_SYSTEM.md in
        // RPC mode (pi-acp). See `static PI` in providers.rs.
        startupInstructionsFilename: "AGENTS.md",
        launchArgs: [],
        resumeFlag: null,
        sessionIdField: "sessionId",
        controllerType: "acp",
        // Node 22.19+: `engines` of @earendil-works/pi-coding-agent (pi-acp
        // needs 20+).
        systemPrereqs: [{ ...NODE_PREREQ, minVersion: "22.19.0" }, NPM_PREREQ],
    },
    opencode: {
        id: "opencode",
        tier: "first_class",
        displayName: "OpenCode",
        // `opencode acp`: ACP over stdio (the V1 line upstream's installer and docs
        // ship). Mirrors crates/srv-core/src/backend/providers/opencode.rs.
        cliCommand: "opencode",
        defaultArgs: [],
        styledArgs: [],
        // ACP read with the turn's token usage (translator-factory.ts).
        outputFormat: "opencode-acp",
        styledOutputFormat: "opencode-acp",
        // Runs signed out on OpenCode Zen's free models and keeps its own sign-in
        // (`opencode auth login`): nothing to bind, no check to gate a launch on.
        authType: "cli-managed",
        authCheckCommand: [],
        authLoginCommand: ["auth","login"],
        requiresLoginTty: true,
        headlessLoginUrlUnsupported: true,
        npmPackage: "opencode-ai",
        pinnedVersion: PINNED.opencode,
        docsUrl: "https://opencode.ai/docs/",
        windowsInstallCommand: "npm install -g opencode-ai",
        unixInstallCommand: "npm install -g opencode-ai",
        icon: "terminal",
        authConfigDirEnvVar: "XDG_DATA_HOME",
        authDirName: "opencode",
        authExtraEnv: { OPENCODE_DISABLE_AUTOUPDATE: "1", OPENCODE_DISABLE_CLAUDE_CODE_PROMPT: "1" },
        supportedVendors: ["opencode"],
        startupInstructionsFilename: "AGENTS.md",
        launchArgs: ["acp"],
        resumeFlag: null,
        sessionIdField: "sessionId",
        controllerType: "acp",
        systemPrereqs: [NODE_PREREQ, NPM_PREREQ],
    },
    grok: {
        id: "grok",
        tier: "first_class",
        displayName: "Grok Build",
        // `grok agent stdio`: ACP over stdio. Not on npm: AgentMux downloads the pinned
        // release itself (managedInstall); the install command below is for a copy the
        // person installs on their own. Mirrors crates/srv-core/src/backend/providers/grok.rs.
        cliCommand: "grok",
        defaultArgs: [],
        styledArgs: [],
        outputFormat: "acp",
        styledOutputFormat: "acp",
        // Sign-in is Grok's own (`grok login`, a SuperGrok or X Premium+ account,
        // or XAI_API_KEY): OAuth-class, an account per sign-in under GROK_HOME. It has
        // no status command, so srv reads `GROK_HOME/auth.json` for the check
        // (identity/resolver/cli_sign_in_files.rs), and the check command stays empty.
        authType: "oauth",
        authCheckCommand: [],
        // `--device-auth` forces the device-code flow: Grok prints "To sign in, open this URL in your browser" and a
        // code to stderr and finishes with no paste, so the in-app sign-in (tier 1) captures the URL as it does for
        // Codex. A bare `grok login` picks device or loopback from the server and config, so the flag pins the one that
        // prints a URL. The terminal fallback runs the same command (the device-code flow in xai-org/grok-build).
        authLoginCommand: ["login", "--device-auth"],
        requiresLoginTty: true,
        // The device flow finishes when the person confirms in the browser. There is no code to paste back.
        pasteLoginCode: false,
        npmPackage: "",
        managedInstall: true,
        pinnedVersion: PINNED.grok,
        versionSource: { kind: "vendor", url: "https://x.ai/cli/stable" },
        docsUrl: "https://github.com/xai-org/grok-build",
        windowsInstallCommand: "irm https://x.ai/cli/install.ps1 | iex",
        unixInstallCommand: "curl -fsSL https://x.ai/cli/install.sh | bash",
        icon: "terminal",
        authConfigDirEnvVar: "GROK_HOME",
        authDirName: "grok",
        authExtraEnv: {
            GROK_DISABLE_AUTOUPDATER: "1",
            GROK_TELEMETRY_ENABLED: "false",
            GROK_CLAUDE_SKILLS_ENABLED: "0",
            GROK_CLAUDE_RULES_ENABLED: "0",
            GROK_CLAUDE_AGENTS_ENABLED: "0",
            GROK_CLAUDE_MCPS_ENABLED: "0",
            GROK_CLAUDE_HOOKS_ENABLED: "0",
            GROK_CLAUDE_SESSIONS_ENABLED: "0",
            GROK_CURSOR_SKILLS_ENABLED: "0",
            GROK_CURSOR_RULES_ENABLED: "0",
            GROK_CURSOR_AGENTS_ENABLED: "0",
            GROK_CURSOR_MCPS_ENABLED: "0",
            GROK_CURSOR_HOOKS_ENABLED: "0",
            GROK_CURSOR_SESSIONS_ENABLED: "0",
        },
        supportedVendors: ["xai"],
        startupInstructionsFilename: "AGENTS.md",
        launchArgs: ["agent","stdio"],
        resumeFlag: null,
        sessionIdField: "sessionId",
        controllerType: "acp",
    },
    hermes: {
        id: "hermes",
        tier: "first_class",
        displayName: "Hermes Agent",
        // `hermes acp`: ACP over stdio. Not on npm: AgentMux installs the pinned PyPI wheel and its
        // hash-locked dependencies into a private Python environment (managedInstall); the install commands
        // below are the vendor's own, for a copy the person installs on their own. Only `hermes acp` runs:
        // never the gateway, messaging platforms, cron or Kanban of Hermes. Mirrors
        // crates/srv-core/src/backend/providers/hermes.rs.
        cliCommand: "hermes",
        defaultArgs: [],
        styledArgs: [],
        outputFormat: "acp",
        styledOutputFormat: "acp",
        // The person's own Nous Portal sign-in or a provider key, kept by Hermes under HERMES_HOME (a folder of
        // AgentMux's per agent). It has no status command that fits every route (a provider key needs no sign-in), so the launch
        // runs no check. "Log in" is the Nous Portal sign-in in the app: `hermes auth add nous --type oauth --no-browser` prints
        // the page and the code and waits (the panel shows them and opens the page), and `hermes auth status nous` says when it
        // landed. `hermes setup --portal` has no such flag (its sign-in opens a browser and asks for a model in a terminal), so it
        // is only "Sign in with terminal"; a provider key or another provider is `hermes model` / `hermes setup`.
        authType: "cli-managed",
        authCheckCommand: [],
        authLoginCommand: ["setup", "--portal"],
        requiresLoginTty: true,
        headlessLoginUrlUnsupported: true,
        pasteLoginCode: false,
        signInInContainer: true,
        get loginChoices() {
            return [{
                id: "nous",
                label: t("providerCatalog.hermesChoice.nous"),
                program: "hermes",
                loginArgs: ["auth", "add", "nous", "--type", "oauth", "--no-browser"],
                checkArgs: ["auth", "status", "nous"],
            }];
        },
        npmPackage: "",
        managedInstall: true,
        pinnedVersion: PINNED.hermes,
        versionSource: { kind: "pypi", package: "hermes-agent" },
        docsUrl: "https://github.com/NousResearch/hermes-agent",
        windowsInstallCommand: "iex (irm https://hermes-agent.nousresearch.com/install.ps1)",
        unixInstallCommand: "curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash",
        icon: "terminal",
        authConfigDirEnvVar: "HERMES_HOME",
        authDirName: "hermes",
        authExtraEnv: { HERMES_DISABLE_LAZY_INSTALLS: "1" },
        supportedVendors: ["hermes"],
        startupInstructionsFilename: "AGENTS.md",
        launchArgs: ["acp"],
        resumeFlag: null,
        sessionIdField: "sessionId",
        controllerType: "acp",
    },
    agy: {
        id: "agy",
        tier: "first_class",
        displayName: "Antigravity CLI",
        // `agy acp`: ACP over stdio. A closed binary from Google that AgentMux neither bundles nor pins: the person's own copy,
        // or one Google's own installer puts in place at their click. Mirrors crates/srv-core/src/backend/providers/agy.rs.
        cliCommand: "agy",
        defaultArgs: [],
        styledArgs: [],
        outputFormat: "acp",
        styledOutputFormat: "acp",
        // The person's own Google account, or a Google Cloud project's credentials AgentMux finds on this computer. srv answers
        // the check itself (`agy_signin`: agy's own sign-in, else Google Cloud, else the panel); `agy usage` is agy's own
        // question. The panel runs `agy acp --login`, which signs in in the terminal by pasting a code.
        authType: "cli-managed",
        authCheckCommand: ["usage"],
        authLoginCommand: ["acp", "--login"],
        requiresLoginTty: true,
        headlessLoginUrlUnsupported: true,
        npmPackage: "",
        pinnedVersion: "",
        docsUrl: "https://antigravity.google/docs",
        windowsInstallCommand: "irm https://antigravity.google/cli/install.ps1 | iex",
        unixInstallCommand: "curl -fsSL https://antigravity.google/cli/install.sh | bash",
        // Google's own installer, run at the person's click in a terminal pane they can read.
        vendorInstallerRunnable: true,
        icon: "terminal",
        authConfigDirEnvVar: "AGENTMUX_AGY_HOME",
        authDirName: "agy",
        supportedVendors: ["google"],
        startupInstructionsFilename: "AGENTS.md",
        launchArgs: ["acp", "--disable-telemetry"],
        resumeFlag: null,
        sessionIdField: "sessionId",
        controllerType: "acp",
    },
    dsh: {
        id: "dsh",
        tier: "first_class",
        displayName: "DeepSeek Harness",
        // `dsh --profile acp`: ACP over stdio. A prerelease upstream, listed as a
        // standard harness. Mirrors crates/srv-core/src/backend/providers/dsh.rs.
        cliCommand: "dsh",
        defaultArgs: [],
        styledArgs: [],
        outputFormat: "acp",
        styledOutputFormat: "acp",
        // Runs signed out until a prompt needs DEEPSEEK_API_KEY. The key is set in
        // its web UI (`dsh web`, the Models page). No status command, so no check.
        authType: "cli-managed",
        authCheckCommand: [],
        authLoginCommand: ["web"],
        requiresLoginTty: true,
        headlessLoginUrlUnsupported: true,
        npmPackage: "@deepseek-ai/dsh",
        pinnedVersion: PINNED.dsh,
        docsUrl: "https://github.com/deepseek-ai/deepseek-harness",
        windowsInstallCommand: "npm install -g @deepseek-ai/dsh",
        unixInstallCommand: "npm install -g @deepseek-ai/dsh",
        icon: "terminal",
        authConfigDirEnvVar: "DSH_HOME",
        authDirName: "dsh",
        authExtraEnv: { DSH_TELEMETRY_DISABLED: "1" },
        supportedVendors: ["deepseek"],
        startupInstructionsFilename: "AGENTS.md",
        launchArgs: ["--profile","acp"],
        resumeFlag: null,
        sessionIdField: "sessionId",
        controllerType: "acp",
        // Keep the minimum in step with DSH_MIN_NODE in crates/srv-core/src/backend/blockcontroller/acp_prelaunch.rs, which
        // refuses to restart an already-installed dsh agent on an older Node.
        systemPrereqs: [{ ...NODE_PREREQ, minVersion: "24.9.0" }, NPM_PREREQ],
    },
    muse: {
        id: "muse",
        tier: "first_class",
        displayName: "Muse Code",
        // An agent pane over Muse's own protocol, MSP (`muse serve`; it has no
        // ACP), driven by srv's MspController. Not on npm: AgentMux downloads the
        // pinned native binary itself (managedInstall); the install command below is
        // for a copy the person installs on their own. Mirrors
        // crates/srv-core/src/backend/providers/muse.rs.
        cliCommand: "muse",
        defaultArgs: [],
        styledArgs: [],
        outputFormat: "msp",
        styledOutputFormat: "msp",
        // Sign-in is Muse's own (`muse login`, a Meta account, or META_API_KEY):
        // OAuth-class, an account per sign-in under XDG_CONFIG_HOME. No status command:
        // srv reads `muse/auth.json` for the check (identity/resolver/cli_sign_in_files.rs).
        authType: "oauth",
        authCheckCommand: [],
        authLoginCommand: ["login"],
        // Without a terminal `muse login` prints its link (the code is in it) and waits for approval at once; on a terminal it
        // also asks for Enter to open the browser. So the in-app capture runs it piped (no `requiresLoginTty`), the panel shows
        // the link with the code, and the app opens the page; Enter belongs to the terminal flow.
        pasteLoginCode: false,
        get terminalLoginHint() { return t("providerCatalog.museLoginHint"); },
        npmPackage: "",
        managedInstall: true,
        pinnedVersion: PINNED.muse,
        versionSource: { kind: "vendor", url: "https://api.meta.ai/muse-code/channels/muse-stable" },
        docsUrl: "https://dev.meta.ai/docs/muse-code",
        windowsInstallCommand: "irm https://dev.meta.ai/install.ps1 | iex",
        unixInstallCommand: "curl -fsSL https://dev.meta.ai/install.sh | sh",
        icon: "terminal",
        authConfigDirEnvVar: "XDG_CONFIG_HOME",
        authDirName: "muse",
        authExtraEnv: { MUSE_NO_AUTO_UPDATE: "1", TBH_DISABLE_TELEMETRY: "1" },
        supportedVendors: ["meta"],
        startupInstructionsFilename: "AGENTS.md",
        launchArgs: ["serve","--trust-workspace"],
        resumeFlag: null,
        sessionIdField: "sessionId",
        controllerType: "msp",
    },
};

// Aliases for provider IDs from older databases or alternate naming
const PROVIDER_ALIASES: Record<string, string> = {
    "claude-code": "claude",
    "claude_code": "claude",
    "codex-cli": "codex",
    "gemini-cli": "gemini",
    "copilot-cli": "copilot",
    "github-copilot": "copilot",
    "copilot_cli": "copilot",
    "opencode-ai": "opencode",
    "open-code": "opencode",
    "grok-build": "grok",
    "grok-cli": "grok",
    "deepseek-harness": "dsh",
    "muse-code": "muse",
    "hermes-agent": "hermes",
    "hermes-cli": "hermes",
    "agy-cli": "agy",
    "antigravity-cli": "agy",
};

export function resolveProviderAlias(id: string): string {
    return PROVIDER_ALIASES[id] ?? id;
}

/**
 * The vendor concept is computed, not stored: a non-empty
 * `modelVendorBaseUrl` means the harness has been redirected off its
 * default backend, so the effective vendor is "custom" regardless of what
 * `provider` declares as its default. An empty/absent override means the
 * harness is talking to its own default vendor — the first entry in that
 * provider's `supportedVendors` (falls back to the harness id itself for a
 * provider with no `supportedVendors` declared, e.g. a not-yet-cataloged
 * one from an older DB row).
 */
export function resolveEffectiveVendor(
    provider: string,
    modelVendorBaseUrl: string | undefined | null,
): string {
    if (modelVendorBaseUrl && modelVendorBaseUrl.trim().length > 0) {
        return "custom";
    }
    return PROVIDERS[provider]?.supportedVendors?.[0] ?? provider;
}
