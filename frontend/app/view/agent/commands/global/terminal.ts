// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { createBlockSplitVertically } from "@/app/store/block-layout-actions";
import type { SlashCommand, SlashResult } from "../types";

export const terminalCommand: SlashCommand = {
    name: "terminal",
    aliases: ["term"],
    category: "session",
    get description() {
        return t("slashCmd.terminal.description");
    },
    arg: { kind: "none" },
    handler: async (ctx): Promise<SlashResult> => {
        const cwd = ctx.block()?.meta?.["cmd:cwd"] as string | undefined;
        const blockDef = {
            meta: {
                view: "term",
                controller: "shell",
                ...(cwd ? { "cmd:cwd": cwd } : {}),
            },
        };
        await createBlockSplitVertically(blockDef, ctx.blockId, "after");
        return { kind: "ok", message: cwd ? t("slashCmd.terminal.openedAt", { cwd }) : t("slashCmd.terminal.opened") };
    },
};
