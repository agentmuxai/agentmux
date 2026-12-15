// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * CLI catalog — the single source of truth for agent-pane definition
 * cards. Seeded from the research in GitHub discussion #493:
 *   https://github.com/agentmuxai/agentmux/discussions/493
 *
 * Each entry describes what a CLI *does* — the agent-pane card leads
 * with that (capability-first) and keeps the CLI brand name as a
 * secondary caption. The `popoverMarkdown` field is shown when the
 * user hovers the card's ⓘ affordance and quotes the per-CLI
 * startup / context / memory behaviour from the research doc.
 *
 * Drives:
 * - `AgentCard` display (title = displayName, caption = blurb)
 * - the new-agent panel's title, and whether it offers the container
 *   runtime
 *
 * When discussion #493 is updated with new CLIs or new facts, this
 * file must be updated in lockstep; the two are versioned together.
 */

import { withMuseSandboxNote } from "./muse-sandbox-note";

export interface CliCatalogEntry {
    /** Value stored in AgentDefinition.provider. */
    provider: string;
    /** CLI brand name shown as the card's secondary caption. */
    displayName: string;
    /** Unicode glyph for the card's big left-side icon. */
    icon: string;
    /** Capability-first one-liner used as the card title. */
    blurb: string;
    /**
     * How the harness is paid for, in a few words, for the card's caption (SPEC_AGENT_HARNESS_CURATION §7): "Your Claude plan"
     * where the lab's own sign-in is the expected bill, how it signs in where its plan is not confirmed, "Your … key" where the
     * key is the bill. Absent for a harness that makes no billing claim. Kept apart from `blurb`, which other text compares with
     * (an agent's stored description equal to its harness's blurb is the default description).
     */
    billing?: string;
    /** Primary context file the CLI reads at startup — shown as a badge. */
    primaryContextFile: string;
    /** Short MCP-support summary; "none" hides the badge. */
    mcpSupport: "stdio" | "stdio+http" | "stdio+http+oauth" | "none";
    /** Long description shown in the card's ⓘ popover. Markdown-ish
     *  (one paragraph, short lines). */
    popoverMarkdown: string;
    /** Can this CLI be launched directly on the host? */
    hostSupported: boolean;
    /** Can this CLI be launched inside a container? */
    containerSupported: boolean;
    /** Default container image tag when containerSupported is true. */
    containerImage?: string;
    /**
     * False for a CLI whose usual sign-in is an account's, which a container does not carry: a new agent is then in a
     * container only when the person or the template asks for one, not by the setting. Absent counts as true. Matches
     * srv's `acp_start::container_by_default`.
     */
    containerByDefault?: boolean;
}

const CLI_CATALOG: CliCatalogEntry[] = [
    {
        provider: "claude",
        displayName: "Claude Code",
        icon: "✖",
        blurb: "Anthropic's coding agent",
        billing: "Your Claude plan",
        primaryContextFile: "CLAUDE.md",
        mcpSupport: "stdio+http",
        popoverMarkdown:
            "Anthropic's coding agent. Strong at reasoning through long sessions and explaining its thinking as it works. Good when you want it to read widely across a codebase before changing anything. Best if you already use Claude.",
        hostSupported: true,
        containerSupported: true,
        containerImage: "ghcr.io/agentmuxai/agent-base:latest",
    },
    {
        provider: "codex",
        displayName: "Codex CLI",
        icon: "✦",
        blurb: "OpenAI's coding agent",
        billing: "Your ChatGPT plan",
        primaryContextFile: "AGENTS.md",
        mcpSupport: "stdio+http+oauth",
        popoverMarkdown:
            "OpenAI's coding agent. Fast and focused — good at small, well-defined tasks and quick refactors. Can work on several files in parallel. Uses your OpenAI account.",
        hostSupported: true,
        // No container build: the image does not carry Codex. srv refuses a container Codex agent the same way
        // (`acp_start::has_container_build`), so the two lists stay one.
        containerSupported: false,
    },
    {
        provider: "gemini",
        displayName: "Gemini CLI",
        icon: "⚡",
        // Since 2026-06-18 Gemini CLI no longer serves personal Google
        // accounts (free, AI Pro, Ultra): it runs on an API key.
        blurb: "Google's coding agent, with a Gemini API key",
        billing: "Your Gemini key",
        primaryContextFile: "GEMINI.md",
        mcpSupport: "stdio+http",
        popoverMarkdown:
            "Google's coding agent. Very large context window — it can look at a lot of code at once. Defaults to reading + planning before it writes anything, so it's a safer pick when you're still deciding what to change. Needs a Gemini API key (Google AI Studio gives a free one, with daily limits) or a Gemini Enterprise key; a company can also use a Gemini Code Assist licence. Since June 2026 it no longer works with a personal Google account sign-in.",
        hostSupported: true,
        // No container image built yet — host-only until agentmux/gemini ships.
        containerSupported: false,
    },
    {
        provider: "pi",
        displayName: "Pi",
        icon: "π",
        blurb: "Minimal multi-provider coding agent",
        primaryContextFile: "AGENTS.md or CLAUDE.md",
        mcpSupport: "stdio+http",
        popoverMarkdown:
            "A flexible agent that can run on your choice of model — Claude, OpenAI, Google, and more. Pick this if you want to try different models against the same task, or if you have API keys from several providers and want to switch easily.",
        hostSupported: true,
        // Runs from a shared, read-only copy in the container (`acp_start::runs_in_container` in srv-core).
        containerSupported: true,
    },
    {
        provider: "copilot",
        displayName: "GitHub Copilot CLI",
        icon: "⛶",
        blurb: "Microsoft's coding agent",
        billing: "Your Copilot plan",
        primaryContextFile: "AGENTS.md",
        mcpSupport: "stdio+http",
        popoverMarkdown:
            "GitHub's coding agent. Integrates closely with GitHub repos and pull requests. Has a switch between Interactive, Plan, and Autopilot so you can choose how much freedom it gets. Best if you mostly work on GitHub and have a Copilot subscription.",
        hostSupported: true,
        // No container image built yet — host-only until agentmux/copilot ships.
        containerSupported: false,
    },
    {
        provider: "opencode",
        displayName: "OpenCode",
        icon: "O",
        blurb: "Open-source agent, 75+ providers",
        primaryContextFile: "AGENTS.md",
        mcpSupport: "stdio+http",
        popoverMarkdown:
            "The most-used open-source coding agent. Works with 75+ model providers and comes with free models, so it runs before you sign in. Sign in with `opencode auth login` to use your own providers.",
        hostSupported: true,
        // Runs from a shared, read-only copy in the container (`acp_start::runs_in_container` in srv-core).
        containerSupported: true,
    },
    {
        provider: "grok",
        displayName: "Grok Build",
        icon: "X",
        blurb: "xAI's coding agent",
        billing: "xAI sign-in",
        primaryContextFile: "AGENTS.md",
        mcpSupport: "stdio+http",
        popoverMarkdown:
            "xAI's coding agent. AgentMux installs it for you; then sign in with `grok login` (a Grok or X account: a SuperGrok or X Premium subscription on it is used; without one, it is free to try, with limits) or set XAI_API_KEY.",
        hostSupported: true,
        // Runs from a shared, read-only copy in the container (`acp_start::runs_in_container` in srv-core).
        containerSupported: true,
        // Its account sign-in is not carried into a container.
        containerByDefault: false,
    },
    {
        provider: "hermes",
        displayName: "Hermes Agent",
        icon: "H",
        blurb: "Nous Research's open-source agent",
        primaryContextFile: "AGENTS.md",
        mcpSupport: "stdio+http",
        popoverMarkdown:
            "Nous Research's open-source agent. AgentMux installs it for you; then Log in with your own Nous Portal account, or set a provider key such as OpenRouter with `hermes model` in a terminal, or name an OpenAI-compatible endpoint in the agent's environment (`OPENAI_BASE_URL`, and `HERMES_MODEL` for the model it serves). Only its coding agent runs: its messaging gateway, cron and Kanban are never started.",
        hostSupported: true,
        // Runs from a shared, read-only copy in the container (`acp_start::runs_in_container` in srv-core).
        containerSupported: true,
    },
    {
        provider: "agy",
        displayName: "Antigravity CLI",
        // No letter glyph: the Antigravity mark is drawn from the provider (ProviderLogo), never an "A".
        icon: "",
        blurb: "Google's coding agent",
        primaryContextFile: "AGENTS.md",
        mcpSupport: "stdio+http",
        popoverMarkdown:
            "Google's Antigravity coding agent, run unmodified through its own `agy acp`. Install it with Google's own installer (the card shows the command and can run it at your click), then sign in with your Google account (the sign-in panel runs `agy acp --login`), or let AgentMux use the Google Cloud credentials on this computer. AgentMux does not bundle it and never uses its sign-in or models outside it.",
        hostSupported: true,
        // A closed Google binary: no shared copy in a container yet.
        containerSupported: false,
    },
    {
        provider: "dsh",
        displayName: "DeepSeek Harness",
        icon: "D",
        blurb: "DeepSeek's open-source harness",
        primaryContextFile: "AGENTS.md",
        mcpSupport: "stdio+http",
        popoverMarkdown:
            "DeepSeek's open-source agent harness. Upstream ships prereleases and promises breaking changes. Set a DeepSeek API key in its web UI (`dsh web`) or as DEEPSEEK_API_KEY; in a container AgentMux puts the key from your Vault in the agent's own credential store. AgentMux turns off its session-log upload to DeepSeek.",
        hostSupported: true,
        // Runs from a shared, read-only copy in the container (`acp_start::runs_in_container` in srv-core), with the
        // Vault's DeepSeek key put in its own credential file there. Not the default: a person with no key yet chooses it.
        containerSupported: true,
        containerByDefault: false,
    },
    {
        provider: "muse",
        displayName: "Muse Code",
        icon: "M",
        blurb: "Meta's coding agent",
        billing: "Meta sign-in",
        primaryContextFile: "AGENTS.md",
        mcpSupport: "stdio+http",
        // A getter: what Muse's sandbox needs depends on the platform, which is known only when the card is drawn.
        get popoverMarkdown() {
            return withMuseSandboxNote(
                "Meta's coding agent, running Muse Spark. AgentMux installs it for you; then sign in with /login (Muse's own `muse login`) or set META_API_KEY. A Muse subscription runs in contributor mode by default, which lets Meta train on your content; change it in Muse's settings.",
            );
        },
        hostSupported: true,
        // MSP runs on the host only (`muse serve`, no container path).
        containerSupported: false,
    },
];

/**
 * Look up a catalog entry by provider id. Returns null when the
 * provider is unknown (e.g. a user-defined provider that predates
 * the catalog). Callers should render fallback values from the
 * AgentDefinition row in that case.
 */
export function getCliCatalogEntry(provider: string): CliCatalogEntry | null {
    const lower = (provider || "").toLowerCase();
    return CLI_CATALOG.find((c) => c.provider === lower) ?? null;
}

/** The caption under a harness card: how it is billed first (it is what a narrow card must not cut), then what it is. */
export function cardCaption(entry: CliCatalogEntry | null | undefined): string {
    if (!entry) return "";
    return entry.billing ? `${entry.billing} · ${entry.blurb}` : entry.blurb;
}
