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

/** Whether an empty agent pane shows the first start. `asked`: the person asked for it in that pane. */
export function wantsFirstStart(state: string, agents: AgentDefinition[], asked: boolean): boolean {
    // Templates are always there, so an empty list has not loaded yet.
    if (agents.length === 0 || hasForeman(agents)) return false;
    if (asked) return true;
    return state === "pending" && !agents.some((a) => a.is_seeded !== 1);
}

/** The template the foreman is made from: the provider's own. */
export function foremanTemplate(agents: AgentDefinition[], providerId: string): AgentDefinition | undefined {
    return agents.find(
        (a) => a.is_seeded === 1 && a.provider === providerId && !retiredProviderReason(a.provider) && !supersededProvider(a.provider),
    );
}

/** The foreman this screen has made, or is making, and the choice it was made for. */
export interface MadeForeman {
    current?: { choiceId: string; agent: Promise<CreatedAgent> };
}

/** srv's refusals of a name another agent has or had. */
const NAME_REFUSED = /already exists|is too close to|still addresses/;
const NAMES_TRIED = 9;

/** A new agent from `template`, named "Foreman", or "Foreman 2" and on where that name is taken. */
async function makeAgent(template: AgentDefinition): Promise<CreatedAgent> {
    for (let n = 1; ; n++) {
        const name = n === 1 ? FOREMAN_NAME : `${FOREMAN_NAME} ${n}`;
        try {
            const made = await RpcApi.AgentDefCreateFromTemplateCommand(TabRpcClient, {
                template_id: template.id,
                name,
                identity_id: "",
                memory_id: "",
                bundle_ids: [],
                agent_type: "host",
                greeted: true,
            });
            return {
                definitionId: made.definition_id,
                identityId: made.identity_id,
                memoryId: made.memory_id,
                name,
                agentType: "host",
                model: "",
                slug: made.slug,
                modelVendorBaseUrl: "",
            };
        } catch (e) {
            if (n >= NAMES_TRIED || !NAME_REFUSED.test(e instanceof Error ? e.message : String(e))) throw e;
        }
    }
}

/** Removes a foreman this screen made and never opened. Kept when that fails: it holds the seat. */
export async function discardForeman(made: MadeForeman): Promise<void> {
    const old = made.current;
    const agent = await old?.agent.catch(() => undefined);
    if (agent) await RpcApi.DeleteAgentDefinitionCommand(TabRpcClient, { id: agent.definitionId });
    if (made.current === old) made.current = undefined;
}

/**
 * The seated foreman for `choiceId`, made once. One made for another AI is removed first. The agent is kept as soon
 * as it exists, so a later step that fails is repeated on it, not on a second one.
 */
export async function foremanFor(choiceId: string, template: AgentDefinition, made: MadeForeman): Promise<CreatedAgent> {
    if (made.current && made.current.choiceId !== choiceId) await discardForeman(made);
    if (!made.current) {
        const agent = makeAgent(template);
        made.current = { choiceId, agent };
        agent.catch(() => {
            if (made.current?.agent === agent) made.current = undefined;
        });
    }
    const foreman = await made.current.agent;
    await RpcApi.AgentSetSeatCommand(TabRpcClient, { agent_id: foreman.definitionId, seat: { role: "foreman" } });
    await tellForemanItGreeted(foreman.definitionId);
    return foreman;
}

const NOTE_HEADING = "## First start";

/**
 * The foreman's instructions carry the words drawn for it, so it does not say them again, and its startup text:
 * no opening turn is sent to it until the person speaks (startupOnReady.ts).
 */
async function tellForemanItGreeted(agentId: string): Promise<void> {
    const read = (content_type: string) => RpcApi.GetAgentContentCommand(TabRpcClient, { agent_id: agentId, content_type });
    const [had, startup] = await Promise.all([read("agentmd"), read("startup")]);
    if (had?.content?.includes(NOTE_HEADING)) return;
    const note = [
        NOTE_HEADING,
        "When you were made, AgentMux showed the person this greeting as yours. Do not introduce yourself again.",
        `"${t("firstStart.greeting.hello")} ${t("firstStart.greeting.question")}"`,
    ].join("\n");
    const content = [had?.content, startup?.content, note].flatMap((part) => (part?.trim() ? [part.trim()] : [])).join("\n\n") + "\n";
    await RpcApi.SetAgentContentCommand(TabRpcClient, { agent_id: agentId, content_type: "agentmd", content });
}
