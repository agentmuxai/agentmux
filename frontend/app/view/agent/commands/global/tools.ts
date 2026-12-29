// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * /tools slash command — check and install AgentMux-managed CLI tools.
 *
 * Usage:
 *   /tools          → show tool status (same as /tools status)
 *   /tools status   → print status table to the chat
 *   /tools install  → install all missing tier-1 tools
 *   /tools install jq rg fd   → install specific tools by id
 */

import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { SlashCommand, SlashCommandContext, SlashResult } from "../types";
import type { ToolStatusEntry } from "@/app/store/rpc-api";

// ── helpers ───────────────────────────────────────────────────────────────────

const STATUS_ICON: Record<string, string> = {
    installed_system:  "✓",
    installed_bundled: "✓",
    installed_managed: "✓",
    missing:           "✗",
    unavailable:       "—",
};

const STATUS_LABEL: Record<string, string> = {
    get installed_system() {
        return t("slashCmd.tools.status.system");
    },
    get installed_bundled() {
        return t("slashCmd.tools.status.bundled");
    },
    get installed_managed() {
        return t("slashCmd.tools.status.managed");
    },
    get missing() {
        return t("slashCmd.tools.status.missing");
    },
    get unavailable() {
        return t("slashCmd.tools.status.unavailable");
    },
};

function formatStatus(tools: ToolStatusEntry[]): string {
    if (tools.length === 0) return t("slashCmd.tools.empty");
    const lines = tools.map((tool) => {
        const icon = STATUS_ICON[tool.status] ?? "?";
        const label = STATUS_LABEL[tool.status] ?? tool.status;
        const ver = tool.version ? ` ${tool.version}` : "";
        const hint =
            tool.status === "missing"
                ? `  ${t("slashCmd.tools.installHint", { id: tool.id })}`
                : "";
        return `  ${icon} ${tool.display}${ver}  (${label})${hint}`;
    });
    return `${t("slashCmd.tools.availability")}\n\n${lines.join("\n")}`;
}

// ── handler ───────────────────────────────────────────────────────────────────

async function handleTools(ctx: SlashCommandContext, arg: string): Promise<SlashResult> {
    const parts = arg.trim().split(/\s+/).filter(Boolean);
    const sub = parts[0] ?? "status";

    // /tools  or  /tools status
    if (sub === "status" || sub === "") {
        try {
            const result = await RpcApi.GetToolStatusCommand(TabRpcClient, { timeout: 10000 });
            return { kind: "ok", message: formatStatus(result.tools), answer: true };
        } catch (err: any) {
            return { kind: "error", message: t("slashCmd.tools.getFailed", { error: String(err?.message ?? err) }) };
        }
    }

    // /tools install [id...]
    if (sub === "install") {
        let toolIds: string[];

        if (parts.length > 1) {
            // Specific tools named
            toolIds = parts.slice(1);
        } else {
            // Install all missing tier-1 tools
            try {
                const status = await RpcApi.GetToolStatusCommand(TabRpcClient, { timeout: 10000 });
                toolIds = status.tools
                    .filter((tool) => tool.tier === 1 && tool.status === "missing")
                    .map((tool) => tool.id);
            } catch (err: any) {
                return { kind: "error", message: t("slashCmd.tools.checkFailed", { error: String(err?.message ?? err) }) };
            }

            if (toolIds.length === 0) {
                return { kind: "ok", message: t("slashCmd.tools.allInstalled"), answer: true };
            }
        }

        try {
            const result = await RpcApi.InstallToolCommand(
                TabRpcClient,
                { tool_ids: toolIds },
                { timeout: 120000 }, // 2 min — downloads can be slow
            );

            const lines: string[] = [];
            for (const id of result.installed) {
                lines.push(`  ✓ ${t("slashCmd.tools.installed", { id })}`);
            }
            for (const f of result.failed) {
                lines.push(`  ✗ ${f.id}: ${f.error}`);
            }

            const kind = result.failed.length > 0 && result.installed.length === 0 ? "error" : "ok";
            const message = lines.join("\n") || t("slashCmd.tools.done");
            return kind === "ok" ? { kind, message, answer: true } : { kind, message };
        } catch (err: any) {
            return { kind: "error", message: t("slashCmd.tools.installFailed", { error: String(err?.message ?? err) }) };
        }
    }

    return {
        kind: "error",
        message: t("slashCmd.tools.unknownSubcommand", { sub }),
    };
}

// ── export ────────────────────────────────────────────────────────────────────

export const toolsCommand: SlashCommand = {
    name: "tools",
    category: "system",
    get description() {
        return t("slashCmd.tools.description");
    },
    arg: { kind: "freeform", placeholder: "status | install [id...]", required: false },
    availability: "any-agent",
    handler: handleTools,
};
