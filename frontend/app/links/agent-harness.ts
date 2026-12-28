// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Which harness the agent a link names runs on, so its logo can stand before the link (agent-marks.ts). */

import { createMemo, createRoot, type Accessor } from "solid-js";
import { classifyHref } from "@/app/element/link-target";
import { agentRoster, followAgentNames } from "@/app/store/agent-names";
import { lanInstancesAtom } from "@/app/store/global";
import { resolveProviderAlias } from "@/app/view/agent/providers/catalog";
import { addMarkStyles, hasMark } from "./agent-marks";

/** An earlier Antigravity integration's ids, which its kept agents still have; the pane header draws them the same. */
const RETIRED: Record<string, string> = { antigravity: "agy", antigravity_cli: "agy" };

/** The harness's own id for what an agent is stored as (`claude-code` is Claude Code). */
function harnessId(stored: string): string {
    const id = stored.trim().toLowerCase();
    return RETIRED[id] ?? resolveProviderAlias(id);
}

let byKey: Accessor<Map<string, string>> | undefined;

/** This computer's agents by id, slug and name, then the other computers' by name; made once, on first use. */
function harnesses(): Map<string, string> {
    byKey ??= createRoot(() =>
        createMemo(() => {
            const out = new Map<string, string>();
            const apart = new Set<string>();
            const add = (key: string | undefined, stored: string | undefined) => {
                const k = key?.trim().toLowerCase();
                if (!k || !stored || apart.has(k)) return;
                const harness = harnessId(stored);
                // Two agents of one name on different harnesses: neither logo would be right for sure.
                if (out.has(k) && out.get(k) !== harness) {
                    out.delete(k);
                    apart.add(k);
                } else out.set(k, harness);
            };
            for (const a of agentRoster()) for (const key of [a.id, a.slug, a.name]) add(key, a.provider);
            const here = new Set([...out.keys(), ...apart]);
            for (const peer of lanInstancesAtom()) {
                for (const [name, harness] of Object.entries(peer.agent_providers ?? {})) {
                    if (!here.has(name.trim().toLowerCase())) add(name, harness);
                }
            }
            return out;
        })
    );
    return byKey();
}

/** The harness of the agent a link names, for `data-harness`; undefined keeps the robot head. Reactive. */
export function linkHarness(href: string | null | undefined): string | undefined {
    const target = classifyHref(href);
    if (target.kind !== "agent") return undefined;
    const harness = harnesses().get(target.id.trim().toLowerCase());
    if (!harness || !hasMark(harness)) return undefined;
    addMarkStyles();
    return harness;
}

/** In a component that draws a link: an agent's link keeps the list of agents loaded. */
export function followHarnessOf(href: string | null | undefined): void {
    if (classifyHref(href).kind === "agent") followAgentNames();
}
