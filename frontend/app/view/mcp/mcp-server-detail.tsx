// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A catalog MCP server's details, and the form that adds or edits one, as
// they open below its card in Connectors → MCP servers
// (SPEC_CONNECTORS_CARDS_2026_10_13.md §3.4, §3.5).

import { createResource, createUniqueId, For, onCleanup, Show, type JSX } from "solid-js";

import { Button, Field, Select, StatusDot, Switch, TextArea, TextInput, type StatusTone } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { showTextInputContextMenu } from "@/app/store/contextmenu";
import { getMcpCapability, watchMcpCapability, type McpCapabilityStatus } from "@/app/store/mcp-capabilities";
import type { McpServerCatalogItem } from "@/types/rpc/McpServerCatalogItem";
import { tip } from "@/app/element/tip";
import { holdUnsaved } from "@/app/view/editor/unsaved-holders";
import { focusOnOpen } from "@/util/focusutil";
import { McpUsesList } from "./mcp-in-use";
import { reachLabel, type BoundAgent, type McpCatalogModel, type McpDraft } from "./mcp-model";
import { originLine, type AgentNameOf } from "./mcp-origin";
import type { ServerUse } from "./mcp-observed";
import { findPreloadEntryByName, MCP_PRELOAD_CATALOG } from "./mcp-preload-catalog";

// Built when drawn, so a change of language shows.
const probeOf = (status: McpCapabilityStatus): { tone: StatusTone; label: string } => {
    switch (status) {
        case "unknown":
            return { tone: "idle", label: t("mcp.probe.unknown") };
        case "checking":
            return { tone: "busy", label: t("mcp.probe.checking") };
        case "connected":
            return { tone: "ok", label: t("mcp.probe.connected") };
        case "unreachable":
            return { tone: "error", label: t("mcp.probe.unreachable") };
        case "handshake_failed":
            return { tone: "error", label: t("mcp.probe.handshakeFailed") };
        case "invalid_config":
            return { tone: "error", label: t("mcp.probe.invalidConfig") };
    }
};

/** The live probe, polled while this is mounted: only while a card is open. */
function McpProbeStatus(props: { serverId: string; serverName: string }): JSX.Element {
    onCleanup(watchMcpCapability(props.serverId));
    const cap = () => getMcpCapability(props.serverId);
    // §6 acceptance bar: a non-"connected" status pairs with the catalog's
    // static remediation text (when this server was created from a known
    // catalog entry) instead of a bare status word.
    const remediation = () => {
        const s = cap().status;
        if (s === "unknown" || s === "checking" || s === "connected") return null;
        return findPreloadEntryByName(props.serverName)?.prereqNote ?? null;
    };
    // Unlike remediation() above, this is NOT gated on status — a risk that's
    // real once the server is connected and usable must stay visible exactly
    // then, not disappear the moment the server starts working (spec §4
    // policy #2; this is what Codex flagged on #2298).
    const riskNote = () => findPreloadEntryByName(props.serverName)?.riskNote ?? null;
    const probe = () => probeOf(cap().status);

    return (
        <div class="mcp-probe">
            <span class="mcp-probe-line" data-status={cap().status}>
                <StatusDot tone={probe().tone} label={probe().label} />
                <span>
                    {probe().label}
                    <Show when={cap().status === "connected" && cap().toolCount !== undefined}>
                        {" "}· {t("mcp.probe.tools", { count: cap().toolCount })}
                    </Show>
                </span>
            </span>
            <Show when={remediation()}>
                <p class="mcp-probe-remediation">{remediation()}</p>
            </Show>
            <Show when={riskNote()}>
                <p class="mcp-probe-risk">⚠ {riskNote()}</p>
            </Show>
        </div>
    );
}

/** Who added the server and, when it was changed since, who last changed it. */
function McpOriginLines(props: { server: McpServerCatalogItem; agentNameOf: AgentNameOf }): JSX.Element {
    const server = () => props.server;
    const changed = () => server().changed_by !== server().added_by || server().updated_at !== server().created_at;
    return (
        <>
            <p class="mcp-detail-origin">{originLine("added", server().added_by, server().created_at, props.agentNameOf)}</p>
            <Show when={changed()}>
                <p class="mcp-detail-origin">
                    {originLine("changed", server().changed_by, server().updated_at, props.agentNameOf)}
                </p>
            </Show>
        </>
    );
}

/** The agents a server is bound to, each with who bound it and when, and an Unbind. */
function McpBoundAgents(props: {
    model: McpCatalogModel;
    serverId: string;
    agents: BoundAgent[];
    agentNameOf: AgentNameOf;
}): JSX.Element {
    return (
        <Show when={props.agents.length > 0}>
            <span class="mcp-detail-label">{t("mcp.detail.boundLabel")}</span>
            <ul class="mcp-bound" aria-label={t("mcp.detail.boundAria")}>
                <For each={props.agents}>
                    {(agent) => {
                        const boundBy = () => originLine("bound", agent.bound_by, agent.bound_at, props.agentNameOf);
                        return (
                            <li class="mcp-bound-agent">
                                <span class="mcp-use-agent" {...tip(agent.name)}>
                                    {agent.name}
                                </span>
                                <span class="mcp-bound-by" {...tip(boundBy())}>
                                    {boundBy()}
                                </span>
                                <Button
                                    density="compact"
                                    aria-label={t("mcp.detail.unbindAria", { name: agent.name })}
                                    onClick={() => props.model.unbindFromAgent(props.serverId, agent.id)}
                                >
                                    {t("mcp.detail.unbind")}
                                </Button>
                            </li>
                        );
                    }}
                </For>
            </ul>
        </Show>
    );
}

export function McpServerDetail(props: {
    model: McpCatalogModel;
    server: McpServerCatalogItem;
    /** Why some agent that should have it doesn't, if one doesn't. */
    notLoaded: string | null;
    uses: ServerUse[];
    onDelete: () => void;
}): JSX.Element {
    const model = props.model;
    const server = () => props.server;
    const setReach = (patch: Partial<{ all_agents: boolean; in_containers: boolean }>) =>
        void model.setReach(server().id, {
            all_agents: server().all_agents,
            in_containers: server().in_containers,
            ...patch,
        });
    // Asked again when the catalog or the agent list changes: a bind or
    // unbind refreshes the catalog.
    const [bound] = createResource(
        () => ({ server: server(), revision: model.revisionAtom(), agents: model.agentsAtom() }),
        ({ server }) => model.boundAgents(server),
    );
    // An actor label names an agent by the slug it connected as; the list carries its id and slug.
    const agentNameOf: AgentNameOf = (id) => model.agentsAtom().find((a) => a.id === id || a.slug === id)?.name;
    const agentOptions = () => [
        { value: "", label: t("mcp.detail.selectAgent") },
        ...model.agentsAtom().map((a) => ({ value: a.id, label: a.name })),
    ];

    return (
        <div class="mcp-detail">
            <p class="mcp-detail-note">
                {server().all_agents ? t("mcp.detail.everyAgent") : t("mcp.detail.boundTo", { reach: reachLabel(server()) })}
            </p>
            <McpOriginLines server={server()} agentNameOf={agentNameOf} />
            <Show when={props.notLoaded}>{(text) => <p class="mcp-not-loaded">{text()}</p>}</Show>
            <Field label={t("mcp.detail.allAgents")} description={t("mcp.detail.allAgentsHelp")}>
                <Switch checked={server().all_agents} onChange={(on) => setReach({ all_agents: on })} />
            </Field>
            <Field
                label={t("mcp.detail.containers")}
                description={t("mcp.detail.containersHelp")}
            >
                <Switch checked={server().in_containers} onChange={(on) => setReach({ in_containers: on })} />
            </Field>
            {/* Keyed on the id, not the server object (a new one on every
                refresh), so the probe restarts only for another server. */}
            <Show when={server().id} keyed>
                {(id) => <McpProbeStatus serverId={id} serverName={server().name} />}
            </Show>
            <Show when={props.uses.length > 0}>
                <McpUsesList uses={props.uses} />
            </Show>
            <McpBoundAgents model={model} serverId={server().id} agents={bound() ?? []} agentNameOf={agentNameOf} />
            <span class="mcp-detail-label">{t("mcp.detail.transport")}</span>
            <pre class="mcp-detail-value">{server().transport}</pre>
            <span class="mcp-detail-label">{t("mcp.detail.config")}</span>
            <pre class="mcp-detail-value">{server().config}</pre>
            <Field label={t("mcp.detail.bindTo")} layout="stacked">
                <div class="mcp-detail-row">
                    <Select
                        value={model.bindAgentIdAtom()}
                        onChange={(id) => model.setBindAgentId(id)}
                        options={agentOptions()}
                    />
                    <Button
                        disabled={!model.bindAgentIdAtom()}
                        onClick={() => model.bindToAgent(server().id, model.bindAgentIdAtom())}
                    >
                        {t("mcp.detail.bind")}
                    </Button>
                </div>
            </Field>
            <div class="mcp-detail-actions">
                <Button onClick={() => model.startEdit(server())}>{t("mcp.detail.edit")}</Button>
                <Button tone="danger" onClick={() => props.onDelete()}>
                    {t("mcp.detail.delete")}
                </Button>
            </div>
        </div>
    );
}

/** The add or edit form, the same fields as before it moved below the card. */
export function McpServerForm(props: { model: McpCatalogModel; draft: McpDraft }): JSX.Element {
    const model = props.model;
    const draft = () => props.draft;
    const configId = `mcp-config-${createUniqueId()}`;
    // A preset's notes come before Save: saving selects the server, which
    // starts probing (launching) it.
    const preset = () => MCP_PRELOAD_CATALOG.find((e) => e.id === draft().presetId);
    return (
        <form
            ref={holdUnsaved(() => (model.unsaved() ? t("unsaved.mcp") : null))}
            class="mcp-detail mcp-server-form"
            aria-label={draft().id ? t("mcp.form.editAria", { name: draft().name }) : t("mcp.form.newAria")}
            onSubmit={(e) => {
                e.preventDefault();
                void model.saveDraft();
            }}
        >
            <Show when={preset()}>
                {(p) => (
                    <>
                        <Show when={p().riskNote}>
                            <p class="mcp-probe-risk" role="note">
                                ⚠ {p().riskNote}
                            </p>
                        </Show>
                        <p class="mcp-probe-remediation">{p().prereqNote}</p>
                    </>
                )}
            </Show>
            <Field label={t("mcp.form.name")} layout="stacked">
                <TextInput
                    value={draft().name}
                    onInput={(e) => model.setDraft({ ...draft(), name: e.currentTarget.value })}
                    onContextMenu={showTextInputContextMenu}
                    placeholder={t("mcp.form.namePlaceholder")}
                    required
                    ref={(el) => focusOnOpen(el, { select: true })}
                />
            </Field>
            <Field label={t("mcp.detail.transport")} layout="stacked">
                <TextInput
                    value={draft().transport}
                    onInput={(e) => model.setDraft({ ...draft(), transport: e.currentTarget.value })}
                    onContextMenu={showTextInputContextMenu}
                    placeholder="stdio"
                />
            </Field>
            <Field label={t("mcp.form.config")} layout="stacked" id={configId}>
                <TextArea
                    id={configId}
                    mono
                    rows={6}
                    value={draft().config}
                    onInput={(e) => model.setDraft({ ...draft(), config: e.currentTarget.value })}
                    onContextMenu={showTextInputContextMenu}
                    spellcheck={false}
                />
            </Field>
            <div class="mcp-detail-actions">
                <Button onClick={() => model.cancelDraft()} disabled={model.savingAtom()}>
                    {t("mcp.form.cancel")}
                </Button>
                <Button type="submit" tone="accent" disabled={model.savingAtom() || !draft().name.trim()}>
                    {model.savingAtom() ? t("mcp.form.saving") : t("mcp.form.save")}
                </Button>
            </div>
        </form>
    );
}
