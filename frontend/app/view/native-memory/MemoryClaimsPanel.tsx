// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * MemoryClaimsPanel — "Memory folders this agent claims", collapsed, above
 * an agent's file grid in Memory → Personal
 * (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.1.2, the human "release
 * this folder" action).
 *
 * A claim keeps a folder away from every other agent. It is released on
 * its own when the agent is deleted, not when it moves on — this is how a
 * human releases a stale one. Like adoption, "Release…" only asks, in a
 * modal over this pane (`memory-confirms.tsx`); it can't release by itself.
 */

import { createEffect, createSignal, For, on, Show, type JSX } from "solid-js";
import { RpcApi, type NativeMemoryClaimList, type NativeMemoryClaimedFolder } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { Button } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { askInPane, ReleaseConfirm } from "./memory-confirms";

interface MemoryClaimsPanelProps {
    agentId: string;
    agentName: string;
}

export type ReleaseOutcome = { status: "done" | "declined" | "failed"; text: string };

export function releaseOutcome(payload: any): ReleaseOutcome | null {
    switch (payload?.status) {
        case "done":
            return {
                status: "done",
                text:
                    payload?.report?.released === false
                        ? t("nativeMemory.claims.gone")
                        : t("nativeMemory.claims.released"),
            };
        case "declined":
            return { status: "declined", text: t("nativeMemory.claims.cancelled") };
        case "failed":
            return { status: "failed", text: t("nativeMemory.claims.failed", { error: payload?.error ?? t("nativeMemory.unknownError") }) };
        default:
            return null;
    }
}

export function claimedSince(ms: number, now = Date.now()): string {
    const days = Math.floor((now - ms) / 86_400_000);
    if (days <= 0) return t("nativeMemory.claims.today");
    if (days === 1) return t("nativeMemory.claims.yesterday");
    return t("nativeMemory.claims.daysAgo", { count: days });
}

export const MemoryClaimsPanel = (props: MemoryClaimsPanelProps): JSX.Element => {
    const [list, setList] = createSignal<NativeMemoryClaimList | null>(null);
    const [open, setOpen] = createSignal(false);
    const [waiting, setWaiting] = createSignal<number | null>(null);
    const [outcome, setOutcome] = createSignal<ReleaseOutcome | null>(null);

    const load = (agentId: string) => {
        RpcApi.NativeMemoryClaimsCommand(TabRpcClient, { agent_id: agentId })
            .then((r) => {
                if (agentId === props.agentId) setList(r);
            })
            .catch(() => setList(null));
    };
    createEffect(on(() => props.agentId, (id) => {
        setOutcome(null);
        load(id);
    }));

    let root: HTMLElement | undefined;

    const folders = () => list()?.folders ?? [];

    const release = async (f: NativeMemoryClaimedFolder) => {
        const l = list();
        if (!l || waiting() !== null) return;
        setOutcome(null);
        setWaiting(f.index);
        const agentId = props.agentId;
        const act = () =>
            RpcApi.NativeMemoryReleaseCommand(TabRpcClient, { agent_id: agentId, list_id: l.list_id, index: f.index }).then(
                (report) => void setOutcome(releaseOutcome({ status: "done", report })),
                (e) => void setOutcome(releaseOutcome({ status: "failed", error: e instanceof Error ? e.message : String(e) }))
            );
        const ended = await askInPane(root, ReleaseConfirm, { agentName: props.agentName, dir: f.dir ?? undefined }, act, {
            summary: t("nativeMemory.claims.askSummary", { name: props.agentName }),
            text: t("nativeMemory.claims.askText"),
            what: t("nativeMemory.claims.askWhat"),
        });
        setWaiting(null);
        if (ended === "no-pane") return void setOutcome({ status: "failed", text: t("nativeMemory.noPane") });
        if (ended === "declined") setOutcome(releaseOutcome({ status: "declined" }));
        load(agentId);
    };

    return (
        <Show when={folders().length > 0 || outcome()}>
            <section ref={root} class="memory-claims-panel" aria-label={t("nativeMemory.claims.aria")}>
                <Show when={folders().length > 0}>
                    <Button
                        density="compact"
                        icon={open() ? "chevron-down" : "chevron-right"}
                        class="memory-adoption-panel-toggle"
                        onClick={() => setOpen(!open())}
                    >
                        {t("nativeMemory.claims.header", { count: String(folders().length) })}
                    </Button>
                </Show>
                <Show when={open() && folders().length > 0}>
                    <div class="memory-adoption-panel-list">
                        <For each={folders()}>
                            {(f) => (
                                <div class="memory-claims-panel-folder">
                                    <span class="memory-claims-panel-dir" {...tip(f.dir ?? undefined)}>
                                        {f.dir ?? t("nativeMemory.claims.noDir")}
                                    </span>
                                    <span class="memory-claims-panel-meta">
                                        {claimedSince(f.claimed_at_ms)}
                                        {f.others > 0 ? ` · ${t("nativeMemory.claims.shared", { count: f.others })}` : ""}
                                    </span>
                                    <Button disabled={waiting() !== null} onClick={() => void release(f)}>
                                        {waiting() === f.index ? t("nativeMemory.claims.waiting") : t("nativeMemory.claims.release")}
                                    </Button>
                                </div>
                            )}
                        </For>
                    </div>
                </Show>
                <Show when={outcome()}>
                    {(o) => <p class={`memory-adoption-panel-outcome is-${o().status}`}>{o().text}</p>}
                </Show>
            </section>
        </Show>
    );
};

MemoryClaimsPanel.displayName = "MemoryClaimsPanel";
