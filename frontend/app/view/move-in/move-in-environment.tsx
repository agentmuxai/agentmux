// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Move in summary panel (§14.1): domains, agents, memory passes, cost, Vault requests, ongoing mode and
 *  the three next actions (start an agent, open the seeded board, keep importing). */

import { t } from "@/app/i18n/i18n";
import { Button, Tag } from "@/app/element/ui";
import { hasProcess } from "@/app/store/agent-runtime";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import type { VaultSection } from "@/types/rpc/VaultSection";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { createSignal, For, Show, type JSX } from "solid-js";
import { VaultEntryForm } from "@/app/view/vault/vault-entry-form";
import { vaultKind } from "@/app/view/vault/vault-kinds";

export type SummaryDomain = { id: string; name: string; sessions: number; isPrivate: boolean; isSkipped: boolean };
export type SummaryAgent = {
    proposedId: string;
    definitionId: string;
    name: string;
    domainName: string;
    sessions: number;
    tabId: string | null;
};
export type SummaryMemory = { ran: number; refused: number; held: number; waiting: number; costUsd: number | null };
export type SummaryBoard = { slug: string; name: string; tasks: number };
export type SummaryVaultRequest = {
    id: string;
    kind: string;
    label: string;
    why: string;
    tool: string;
    sessionId: string;
    line: number;
    status: string;
};
export type SummaryOngoingStore = { id: string; label: string; found: boolean; repoLevel?: boolean; enabled: boolean };
export type SummaryOngoing = {
    enabled: boolean;
    active: boolean;
    expiresMs: number;
    daysLeft: number;
    lastImported: number;
    lastFailed: number;
    lastError: string | null;
    lastSuccessMs: number | null;
};

export type SummaryProps = {
    domains: SummaryDomain[];
    agents: SummaryAgent[];
    memory: SummaryMemory;
    board: SummaryBoard | null;
    vaultRequests: SummaryVaultRequest[];
    ongoing: SummaryOngoing | null;
    ongoingStores: SummaryOngoingStore[];
    onStartAgent: (agent: SummaryAgent) => void | Promise<void>;
    onOpenBoard: (slug: string) => void;
    onOngoing: (
        action: "start" | "extend" | "stop" | "toggleStore",
        extras?: { tool?: string; enabled?: boolean; days?: number },
    ) => void | Promise<void>;
    onVaultAction: (requestId: string, action: "defer" | "resume" | "dismiss") => void | Promise<void>;
    onVaultFilled: () => void;
    /** Whether the agent already has a process (so its Start is not offered). */
    isRunning?: (definitionId: string) => boolean;
};

function agentRunning(definitionId: string): boolean {
    const row = sharedAgentRuntime().rowOf(definitionId);
    return row ? hasProcess(row.state) : false;
}

function formatWhen(ms: number): string {
    if (!Number.isFinite(ms) || ms <= 0) return "—";
    return new Date(ms).toISOString().slice(0, 10);
}

function memoryText(memory: SummaryMemory): string {
    const parts = [t("moveIn.summary.memoryRan", { count: String(memory.ran) }), t("moveIn.summary.memoryRefused", { count: String(memory.refused) })];
    if (memory.held > 0) parts.push(t("moveIn.summary.memoryHeld", { count: String(memory.held) }));
    if (memory.waiting > 0) parts.push(t("moveIn.summary.memoryWaiting", { count: String(memory.waiting) }));
    if (memory.costUsd != null) parts.push(t("moveIn.summary.cost", { cost: memory.costUsd.toFixed(2) }));
    return parts.join(" · ");
}

function requestAsVaultRequest(request: SummaryVaultRequest): VaultRequest {
    return {
        id: request.id,
        agent: "Move in",
        agent_uid: "",
        kind: request.kind,
        label: request.label,
        why: request.why,
        requested_ms: 0,
        block_id: "",
        pane: "",
        vault: "",
    };
}

function sectionOf(kind: string): VaultSection {
    return (vaultKind(kind)?.section as VaultSection | undefined) ?? "api-keys";
}

function VaultRequestsSection(props: { requests: SummaryVaultRequest[]; onAction: SummaryProps["onVaultAction"]; onFilled: () => void }): JSX.Element {
    const [filling, setFilling] = createSignal<SummaryVaultRequest | null>(null);
    const open = () => props.requests.filter((r) => r.status === "pending" || r.status === "deferred");
    return (
        <div class="move-in-summary__section">
            <h3>{t("moveIn.vault.title", { count: String(open().length) })}</h3>
            <Show when={open().length === 0}>
                <p class="move-in-muted">{t("moveIn.vault.none")}</p>
            </Show>
            <ul class="move-in-summary__list">
                <For each={open()}>
                    {(request) => (
                        <li class="move-in-summary__row">
                            <div class="move-in-summary__row-main">
                                <span class="move-in-summary__strong">{request.label}</span>
                                <span class="move-in-muted">
                                    {t("moveIn.vault.source", {
                                        tool: request.tool,
                                        session: request.sessionId,
                                        line: String(request.line),
                                    })}
                                </span>
                                <Show when={request.status === "deferred"}>
                                    <Tag tone="neutral">{t("moveIn.vault.deferred")}</Tag>
                                </Show>
                            </div>
                            <div class="move-in-actions">
                                <Button tone="accent" onClick={() => setFilling(request)}>
                                    {t("moveIn.vault.fill")}
                                </Button>
                                <Show
                                    when={request.status === "deferred"}
                                    fallback={
                                        <Button onClick={() => props.onAction(request.id, "defer")}>
                                            {t("moveIn.vault.defer")}
                                        </Button>
                                    }
                                >
                                    <Button onClick={() => props.onAction(request.id, "resume")}>
                                        {t("moveIn.vault.resume")}
                                    </Button>
                                </Show>
                                <Button tone="quiet" onClick={() => props.onAction(request.id, "dismiss")}>
                                    {t("moveIn.vault.dismiss")}
                                </Button>
                            </div>
                        </li>
                    )}
                </For>
            </ul>
            <Show when={filling()}>
                {(request) => (
                    <VaultEntryForm
                        target={{
                            mode: "new",
                            section: sectionOf(request().kind),
                            request: requestAsVaultRequest(request()),
                        }}
                        onClose={(id) => {
                            setFilling(null);
                            if (id) props.onFilled();
                        }}
                    />
                )}
            </Show>
        </div>
    );
}

function OngoingSection(props: { ongoing: SummaryOngoing | null; stores: SummaryOngoingStore[]; onOngoing: SummaryProps["onOngoing"] }): JSX.Element {
    const ongoing = () => props.ongoing;
    return (
        <div class="move-in-summary__section">
            <h3>{t("moveIn.ongoing.title")}</h3>
            <Show
                when={ongoing()?.enabled}
                fallback={
                    <>
                        <p class="move-in-muted">{t("moveIn.ongoing.offHint")}</p>
                        <div class="move-in-actions">
                            <Button tone="accent" onClick={() => props.onOngoing("start")} data-testid="move-in-ongoing-start">
                                {t("moveIn.ongoing.start")}
                            </Button>
                        </div>
                    </>
                }
            >
                <p class="move-in-muted">
                    {ongoing()!.active
                        ? t("moveIn.ongoing.active", {
                              date: formatWhen(ongoing()!.expiresMs),
                              days: String(ongoing()!.daysLeft),
                          })
                        : t("moveIn.ongoing.expired")}
                </p>
                <Show when={ongoing()!.lastError}>
                    {(why) => <p class="move-in-error">{t("moveIn.ongoing.error", { error: why() })}</p>}
                </Show>
                <Show when={ongoing()!.lastSuccessMs}>
                    <p class="move-in-muted">
                        {t("moveIn.ongoing.lastRun", {
                            imported: String(ongoing()!.lastImported),
                            failed: String(ongoing()!.lastFailed),
                        })}
                    </p>
                </Show>
                <div class="move-in-actions">
                    <Button tone="accent" onClick={() => props.onOngoing("extend", { days: 30 })} data-testid="move-in-ongoing-extend">
                        {t("moveIn.ongoing.extend")}
                    </Button>
                    <Button tone="quiet" onClick={() => props.onOngoing("stop")} data-testid="move-in-ongoing-stop">
                        {t("moveIn.ongoing.stop")}
                    </Button>
                </div>
                <ul class="move-in-summary__stores">
                    <For each={props.stores}>
                        {(store) => (
                            <li>
                                <label>
                                    <input
                                        type="checkbox"
                                        checked={store.enabled}
                                        onChange={() =>
                                            props.onOngoing("toggleStore", { tool: store.id, enabled: !store.enabled })
                                        }
                                        aria-label={t("moveIn.ongoing.store", { store: store.label })}
                                    />
                                    <span>{store.label}</span>
                                </label>
                                <Show when={store.repoLevel}>
                                    <span class="move-in-muted">{t("moveIn.repoLevel")}</span>
                                </Show>
                                <Show when={!store.found && !store.repoLevel}>
                                    <span class="move-in-muted">{t("moveIn.notFoundShort")}</span>
                                </Show>
                            </li>
                        )}
                    </For>
                </ul>
            </Show>
        </div>
    );
}

type SummarySourceAgent = {
    proposedId: string;
    definitionId: string;
    name: string;
    domainName: string;
    sessions: unknown[];
};
type SummarySourceProps = {
    domains: { id: string; name: string; sessions: unknown[]; private: boolean; skipped: boolean }[] | null;
    agents: SummarySourceAgent[];
    environment: { tabs: { proposedId: string; tabId: string }[]; board: { slug: string; name: string; tasks: unknown[] } | null } | null;
    dreaming: {
        jobs: { dreamId: string | null; state: string; checks?: { refused?: number }; costUsd: number | null }[];
    } | null;
    vaultRequests: SummaryVaultRequest[];
    ongoing: SummaryOngoing | null;
    ongoingStores: SummaryOngoingStore[];
    onStartAgent: SummaryProps["onStartAgent"];
    onOpenBoard: SummaryProps["onOpenBoard"];
    onOngoing: SummaryProps["onOngoing"];
    onVaultAction: SummaryProps["onVaultAction"];
    onVaultFilled: () => void;
};

/** One dreaming job as the summary reads it: the raw Dreams state (`partly_applied`, not the i18n key spelling). */
export type SummaryMemoryJob = { dreamId: string | null; state: string; checks?: { refused?: number }; costUsd: number | null };

/** Count the memory passes for the summary line. Ran and waiting are disjoint: a `ready` pass has not run
 *  yet, so it waits; `applied`, `partly_applied` and `rejected` passes have run. */
export function summarizeMemory(jobs: SummaryMemoryJob[]): SummaryMemory {
    const withDream = jobs.filter((j) => !!j.dreamId);
    const ran = withDream.filter((j) => ["applied", "partly_applied", "rejected"].includes(j.state)).length;
    const held = withDream.filter((j) => j.state === "held").length;
    const refused = withDream.filter((j) => ["failed", "refused"].includes(j.state) || (j.checks?.refused ?? 0) > 0).length;
    const waiting = withDream.filter((j) => ["ready", "queued", "running", "checking"].includes(j.state)).length;
    const costs = jobs.map((j) => j.costUsd).filter((c): c is number => c != null);
    return { ran, refused, held, waiting, costUsd: costs.length > 0 ? costs.reduce((a, b) => a + b, 0) : null };
}

/** Build the summary's numbers from the plan's records and render it. */
export function MoveInSummaryFromSource(props: SummarySourceProps): JSX.Element {
    const jobs = () => props.dreaming?.jobs ?? [];
    const memory = (): SummaryMemory => summarizeMemory(jobs());
    const agents = (): SummaryAgent[] =>
        props.agents.map((agent) => ({
            ...agent,
            sessions: agent.sessions.length,
            tabId: props.environment?.tabs.find((tab) => tab.proposedId === agent.proposedId)?.tabId ?? null,
        }));
    return (
        <MoveInSummary
            domains={(props.domains ?? []).map((d) => ({ id: d.id, name: d.name, sessions: d.sessions.length, isPrivate: d.private, isSkipped: d.skipped }))}
            agents={agents()}
            memory={memory()}
            board={props.environment?.board ? { slug: props.environment.board.slug, name: props.environment.board.name, tasks: props.environment.board.tasks.length } : null}
            vaultRequests={props.vaultRequests}
            ongoing={props.ongoing}
            ongoingStores={props.ongoingStores}
            onStartAgent={props.onStartAgent}
            onOpenBoard={props.onOpenBoard}
            onOngoing={props.onOngoing}
            onVaultAction={props.onVaultAction}
            onVaultFilled={props.onVaultFilled}
            isRunning={agentRunning}
        />
    );
}

export function MoveInSummary(props: SummaryProps): JSX.Element {
    const first = () => props.agents.find((agent) => !props.isRunning?.(agent.definitionId));
    return (
        <div class="move-in-summary" data-testid="move-in-summary">
            <h2>{t("moveIn.summary.title")}</h2>
            <div class="move-in-summary__next">
                <h3>{t("moveIn.summary.next")}</h3>
                <div class="move-in-actions">
                    <Show when={first()}>
                        {(agent) => (
                            <Button tone="accent" onClick={() => props.onStartAgent(agent())} data-testid="move-in-start-agent">
                                {t("moveIn.summary.startAgent", { name: agent().name })}
                            </Button>
                        )}
                    </Show>
                    <Show when={props.board}>
                        {(board) => (
                            <Button onClick={() => props.onOpenBoard(board().slug)} data-testid="move-in-open-board">
                                {t(board().tasks === 1 ? "moveIn.summary.openBoardOne" : "moveIn.summary.openBoard", {
                                    name: board().name,
                                    count: String(board().tasks),
                                })}
                            </Button>
                        )}
                    </Show>
                    <Button
                        tone={props.ongoing?.active ? "quiet" : "accent"}
                        data-testid="move-in-ongoing-summary"
                        onClick={() =>
                            props.ongoing?.active ? props.onOngoing("extend", { days: 30 }) : props.onOngoing("start")
                        }
                    >
                        {props.ongoing?.active ? t("moveIn.ongoing.extend") : t("moveIn.ongoing.start")}
                    </Button>
                </div>
            </div>
            <div class="move-in-summary__grid">
                <div class="move-in-summary__section">
                    <h3>{t("moveIn.summary.domains")}</h3>
                    <ul class="move-in-summary__list">
                        <For each={props.domains}>
                            {(domain) => (
                                <li class="move-in-summary__row">
                                    <span class="move-in-summary__strong">{domain.name}</span>
                                    <span class="move-in-muted">
                                        {t(domain.sessions === 1 ? "moveIn.summary.sessionOne" : "moveIn.summary.domainLine", {
                                            count: String(domain.sessions),
                                        })}
                                    </span>
                                    <Show when={domain.isPrivate}>
                                        <Tag tone="warn">{t("moveIn.domains.private")}</Tag>
                                    </Show>
                                    <Show when={domain.isSkipped}>
                                        <Tag tone="warn">{t("moveIn.domains.skipped")}</Tag>
                                    </Show>
                                </li>
                            )}
                        </For>
                    </ul>
                </div>
                <div class="move-in-summary__section">
                    <h3>{t("moveIn.summary.agents")}</h3>
                    <ul class="move-in-summary__list">
                        <For each={props.agents}>
                            {(agent) => (
                                <li class="move-in-summary__row">
                                    <div class="move-in-summary__row-main">
                                        <span class="move-in-summary__strong">{agent.name}</span>
                                        <span class="move-in-muted">{agent.domainName}</span>
                                        <span class="move-in-muted">
                                            {t(agent.sessions === 1 ? "moveIn.summary.sessionOne" : "moveIn.summary.agentLine", {
                                                count: String(agent.sessions),
                                            })}
                                        </span>
                                    </div>
                                    <Show when={!props.isRunning?.(agent.definitionId)}>
                                        <div class="move-in-actions">
                                            <Button tone="quiet" onClick={() => props.onStartAgent(agent)}>
                                                {t("moveIn.held.start", { name: agent.name })}
                                            </Button>
                                        </div>
                                    </Show>
                                </li>
                            )}
                        </For>
                    </ul>
                    <p class="move-in-muted">{memoryText(props.memory)}</p>
                </div>
            </div>
            <VaultRequestsSection requests={props.vaultRequests} onAction={props.onVaultAction} onFilled={props.onVaultFilled} />
            <OngoingSection ongoing={props.ongoing} stores={props.ongoingStores} onOngoing={props.onOngoing} />
        </div>
    );
}
