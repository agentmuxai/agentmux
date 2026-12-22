// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * MemoryAdoptionPanel — "Earlier memory found under N accounts", above an
 * agent's file grid in Memory → Personal
 * (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.1.4).
 *
 * Lists the agent's memory folders under its earlier accounts (and files
 * held at first sighting), lets the human pick some, and asks them to confirm
 * in a modal over this pane (`memory-confirms.tsx`). An agent can reach this
 * panel's buttons (they're Memory pane chrome), so they only ask: the modal
 * and srv's `agent:memory:adopt` are the person's alone.
 *
 * Renders nothing when there is nothing to offer.
 */

import { createEffect, createSignal, For, on, Show, type JSX } from "solid-js";
import { RpcApi, type NativeMemoryAdoptionCandidate, type NativeMemoryAdoptionList } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { accountLabel, AdoptConfirm, askInPane } from "./memory-confirms";

interface MemoryAdoptionPanelProps {
    agentId: string;
    agentName: string;
    /** Called after an adoption so the file grid can refresh. */
    onAdopted?: () => void;
}

type Outcome = { status: "adopted" | "declined" | "failed"; text: string };

/** Adopting reads the chosen folders and writes the record under the agent's reconcile lease. */
const ADOPT_TIMEOUT_MS = 30_000;

export function outcomeText(payload: any): Outcome | null {
    switch (payload?.status) {
        case "done":
        case "adopted": {
            const r = payload.report ?? {};
            const parts = [
                r.files_added ? t("nativeMemory.adopt.filesAdded", { n: String(r.files_added) }) : null,
                r.index_lines_added ? t("nativeMemory.adopt.indexLinesAdded", { n: String(r.index_lines_added) }) : null,
                r.versions_kept ? t("nativeMemory.adopt.versionsKept", { n: String(r.versions_kept) }) : null,
            ].filter(Boolean);
            return {
                status: "adopted",
                text: t("nativeMemory.adopt.adopted", { summary: parts.length ? parts.join(", ") : t("nativeMemory.adopt.nothingNew") }),
            };
        }
        case "declined":
            return { status: "declined", text: t("nativeMemory.adopt.cancelled") };
        case "failed":
            return {
                status: "failed",
                text: String(payload.error ?? "").startsWith("changed")
                    ? t("nativeMemory.adopt.changed")
                    : t("nativeMemory.adopt.failed", { error: payload.error ?? t("nativeMemory.unknownError") }),
            };
        default:
            return null;
    }
}

/** What the headline means, for a human who hasn't read the spec. */
export function adoptionHint(accounts: number, held: number): string {
    const parts = [];
    if (accounts > 0) {
        parts.push(t("nativeMemory.adopt.hintAccounts"));
    }
    if (held > 0) {
        parts.push(t("nativeMemory.adopt.hintHeld"));
    }
    return parts.join(" ");
}

export const MemoryAdoptionPanel = (props: MemoryAdoptionPanelProps): JSX.Element => {
    const [list, setList] = createSignal<NativeMemoryAdoptionList | null>(null);
    const [open, setOpen] = createSignal(false);
    const [chosen, setChosen] = createSignal<Set<number>>(new Set());
    const [waiting, setWaiting] = createSignal(false);
    const [outcome, setOutcome] = createSignal<Outcome | null>(null);
    const [error, setError] = createSignal<string | null>(null);

    const load = (agentId: string) => {
        RpcApi.NativeMemoryAdoptionListCommand(TabRpcClient, { agent_id: agentId })
            .then((r) => {
                if (agentId !== props.agentId) return;
                setList(r.list ?? null);
                setChosen(new Set<number>());
            })
            .catch(() => setList(null));
    };
    createEffect(on(() => props.agentId, (id) => {
        setOutcome(null);
        setError(null);
        load(id);
    }));

    let root: HTMLElement | undefined;

    const candidates = () => list()?.candidates ?? [];
    const toggle = (index: number) => {
        const next = new Set(chosen());
        next.has(index) ? next.delete(index) : next.add(index);
        setChosen(next);
    };

    const adopt = async () => {
        const l = list();
        const picked = candidates().filter((c) => chosen().has(c.index));
        if (!l || picked.length === 0 || waiting()) return;
        setError(null);
        setOutcome(null);
        setWaiting(true);
        const agentId = props.agentId;
        const act = () =>
            RpcApi.NativeMemoryAdoptCommand(
                TabRpcClient,
                { agent_id: agentId, list_id: l.list_id, choices: picked.map((c) => ({ index: c.index, dir_hash: c.dir_hash })) },
                { timeout: ADOPT_TIMEOUT_MS }
            ).then(
                (report) => {
                    setOutcome(outcomeText({ status: "done", report }));
                    props.onAdopted?.();
                },
                (e) => void setOutcome(outcomeText({ status: "failed", error: e instanceof Error ? e.message : String(e) }))
            );
        const folders = picked.map((c) => ({ account: c.account, files: c.files.map((f) => f.name) }));
        const ended = await askInPane(root, AdoptConfirm, { agentName: props.agentName, folders }, act, {
            summary: t("nativeMemory.adopt.askSummary", { name: props.agentName }),
            text: t("nativeMemory.adopt.askText"),
            what: t("nativeMemory.adopt.askWhat"),
        });
        setWaiting(false);
        if (ended === "no-pane") return void setError(t("nativeMemory.noPane"));
        if (ended === "declined") setOutcome(outcomeText({ status: "declined" }));
        load(agentId);
    };

    const count = () => candidates().filter((c) => c.account !== "held").length;
    const heldCount = () => candidates().filter((c) => c.account === "held").length;
    const headline = () => {
        const parts = [];
        if (count() > 0) parts.push(t("nativeMemory.adopt.headline", { count: count() }));
        if (heldCount() > 0) parts.push(t("nativeMemory.adopt.headlineHeld"));
        return parts.join(t("nativeMemory.adopt.headlineJoin"));
    };

    return (
        <Show when={candidates().length > 0 || outcome()}>
            <section ref={root} class="memory-adoption-panel" aria-label={t("nativeMemory.adopt.aria")}>
                <Show when={candidates().length > 0}>
                    <Button
                        density="compact"
                        icon={open() ? "chevron-down" : "chevron-right"}
                        class="memory-adoption-panel-toggle"
                        onClick={() => setOpen(!open())}
                    >
                        {headline()}
                    </Button>
                    <p class="memory-adoption-panel-hint">{adoptionHint(count(), heldCount())}</p>
                </Show>
                <Show when={open() && candidates().length > 0}>
                    <div class="memory-adoption-panel-list">
                        <For each={candidates()}>
                            {(c: NativeMemoryAdoptionCandidate) => (
                                <label class="memory-adoption-panel-candidate">
                                    <input
                                        type="checkbox"
                                        checked={chosen().has(c.index)}
                                        onChange={() => toggle(c.index)}
                                        disabled={waiting()}
                                    />
                                    <span class="memory-adoption-panel-account">{accountLabel(c.account)}</span>
                                    <span class="memory-adoption-panel-files">
                                        {c.files.map((f) => f.name).join(", ")}
                                    </span>
                                </label>
                            )}
                        </For>
                        <div class="memory-adoption-panel-actions">
                            <Button disabled={chosen().size === 0 || waiting()} onClick={() => void adopt()}>
                                {waiting() ? t("nativeMemory.adopt.waiting") : t("nativeMemory.adopt.button")}
                            </Button>
                        </div>
                    </div>
                </Show>
                <Show when={error()}>
                    <p class="memory-adoption-panel-error">{error()}</p>
                </Show>
                <Show when={outcome()}>
                    {(o) => <p class={`memory-adoption-panel-outcome is-${o().status}`}>{o().text}</p>}
                </Show>
            </section>
        </Show>
    );
};

MemoryAdoptionPanel.displayName = "MemoryAdoptionPanel";
