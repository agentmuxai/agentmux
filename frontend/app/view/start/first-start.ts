// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * First start: who sees its screen, its rows, and the foreman it makes
 * (SPEC_FIRST_START_PROVIDER_THEN_FOREMAN_2026_12_28.md §2, §3, §5).
 */

import { t } from "@/app/i18n/i18n";
import type { AgentDefinition } from "@/app/store/rpc-api";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import type { CreatedAgent } from "../agent/components/AgentCreateForm";
import { retiredProviderReason, supersededProvider } from "../agent/providers/retired-providers";

const FOREMAN_NAME = "Foreman";

/** The rows of screen 1. `id` is the harness; the names are the vendors' own. */
export const CHOICES = [
    { id: "claude", logo: "claude", name: "Claude", note: "firstStart.claude.note" },
    { id: "codex", logo: "openai", name: "ChatGPT", note: "firstStart.chatgpt.note" },
] as const;

export type Choice = (typeof CHOICES)[number];

export const hasForeman = (agents: AgentDefinition[]): boolean => agents.some((a) => a.seat?.role === "foreman");

/** Whether an empty agent pane shows the first start instead of the picker. */
export function wantsFirstStart(state: string, agents: AgentDefinition[]): boolean {
    // Templates are always there, so an empty list has not loaded yet.
    if (agents.length === 0 || hasForeman(agents)) return false;
    if (state === "open") return true;
    return state === "pending" && !agents.some((a) => a.is_seeded !== 1);
}

/** The template the foreman is made from: the provider's own. */
export function foremanTemplate(agents: AgentDefinition[], providerId: string): AgentDefinition | undefined {
    return agents.find(
        (a) => a.is_seeded === 1 && a.provider === providerId && !retiredProviderReason(a.provider) && !supersededProvider(a.provider),
    );
}

/** Make the foreman: cloned with no introduction turn of its own, then seated. */
export async function createForeman(template: AgentDefinition): Promise<CreatedAgent> {
    const made = await RpcApi.AgentDefCreateFromTemplateCommand(TabRpcClient, {
        template_id: template.id,
        name: FOREMAN_NAME,
        identity_id: "",
        memory_id: "",
        bundle_ids: [],
        agent_type: "host",
        greeted: true,
    });
    await RpcApi.AgentSetSeatCommand(TabRpcClient, { agent_id: made.definition_id, seat: { role: "foreman" } });
    await tellForemanItGreeted(made.definition_id);
    return {
        definitionId: made.definition_id,
        identityId: made.identity_id,
        memoryId: made.memory_id,
        name: FOREMAN_NAME,
        agentType: "host",
        model: "",
        slug: made.slug,
        modelVendorBaseUrl: "",
    };
}

/**
 * The foreman's instructions carry the words drawn for it, so it does not say them again, and its startup text:
 * no opening turn is sent to it (startupOnReady.ts).
 */
async function tellForemanItGreeted(agentId: string): Promise<void> {
    const read = (content_type: string) => RpcApi.GetAgentContentCommand(TabRpcClient, { agent_id: agentId, content_type });
    const [had, startup] = await Promise.all([read("agentmd"), read("startup")]);
    const note = [
        "## First start",
        "When you were made, AgentMux showed the person this greeting as yours. Do not introduce yourself again.",
        `"${t("firstStart.greeting.hello")} ${t("firstStart.greeting.question")}"`,
    ].join("\n");
    const content = [had?.content, startup?.content, note].flatMap((part) => (part?.trim() ? [part.trim()] : [])).join("\n\n") + "\n";
    await RpcApi.SetAgentContentCommand(TabRpcClient, { agent_id: agentId, content_type: "agentmd", content });
}
