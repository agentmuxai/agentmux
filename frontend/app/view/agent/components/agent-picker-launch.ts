// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What a click in the agent picker starts: reattaching a My agents row, attaching to one that runs with no
// pane, forking one, opening a history tab, and launching the agent a template's form created. Split out of
// AgentPicker.tsx (#13044 S6).

import { refusalWords } from "@/app/notification/action-failed";
import { noteOpenedByPerson } from "@/app/store/agent-open-note";
import { setBlockMeta } from "@/app/store/block-meta";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import type { AgentDefinition } from "@/app/store/rpc-api";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { refreshAccountCache } from "@/app/view/identity/identity-model";
import type { RecentSessionRow } from "@/types/rpc/RecentSessionRow";
import { createEffect, createSignal, type Accessor } from "solid-js";
import { resolveEffectiveLaunchProvider } from "../agent-launch-env";
import type { AgentViewModel } from "../agent-model";
import { pathSlug } from "../agent-slug";
import { realAccountIdOrEmpty } from "../identity-carry-over";
import { openOrFocusHistoryTab } from "../open-history-tab";
import { beginAgentOpen, finishAgentOpen } from "../open-trace";
import { getProvider } from "../providers";
import { copyForkHistory, forkCarriesHistory, forkHistoryMeta } from "../quick-fork";
import type { CreatedAgent } from "./AgentCreateForm";
import type { SwitchToExistingResult } from "./MyAgentsList";
import { switchToExistingAgent } from "./agent-switch";
import { createdAgentStub } from "./created-agent-stub";
import { t } from "@/app/i18n/i18n";
import { isContainerAgentType } from "@/util/runtime-kind";
import { Logger } from "@/util/logger";
import { attachRunningAgent } from "./attach-target";
import type { HeldLaunch } from "../agent-model";
import {
    declineAskedOpen,
    goAheadWithSharedFolder,
    OPEN_ASK_META,
    openIntoPane,
    sharedFolderOverlaps,
    type SharedFolderAsk,
} from "../shared-folder-ask";

/** What srv names in `degraded` when it could not read whether an agent has run, or the agent itself. */
const RUN_SOURCES = ["registry", "local_instances", "transcript", "snapshot_stat", "agent_defs"];

/**
 * The agent of a clicked My agents row, and its row, as srv has them now. The list can be older than the agent's last run
 * (another agent may have started it since), and the row's folder and session decide where its work goes on. Throws, in words
 * for the person, when they can't be read: a new folder must never stand in for one that wasn't found.
 */
async function readForReattach(clicked: RecentSessionRow): Promise<{ row: RecentSessionRow; def: AgentDefinition }> {
    const agent = clicked.instance_name || clicked.definition_name;
    const unread = (reason: string) => new Error(t("agentPicker.notices.reopenUnread", { agent, reason }));
    const [listed, defs] = await Promise.all([
        RpcApi.ListRecentSessionsCommand(TabRpcClient, { definition_id: clicked.definition_id }),
        RpcApi.ListAgentDefinitionsCommand(TabRpcClient),
    ]).catch((e) => {
        throw unread(e instanceof Error ? e.message : String(e));
    });
    const rows = listed.rows.filter((r) => r.definition_id === clicked.definition_id);
    const row = rows.find((r) => r.instance_id === clicked.instance_id) ?? rows[0];
    const def = defs.find((a) => a.id === clicked.definition_id);
    const missed = listed.degraded.filter((source) => RUN_SOURCES.includes(source));
    if (!row || !def) throw missed.length > 0 ? unread(missed.join(", ")) : new Error(t("agentPicker.notices.reopenGone", { agent }));
    // "Never ran" is believed only when nothing that could say otherwise is missing.
    if (!row.working_directory?.trim() && !hasRun(row) && missed.length > 0) throw unread(missed.join(", "));
    return { row, def };
}

function hasRun(row: RecentSessionRow): boolean {
    return !!row.block_id_hint || !!row.session_id || row.has_snapshot;
}

/**
 * The folder a My agents row opens in: its saved one, else srv's default. A row with none that has run was only ever opened
 * by agents (`agent.open`), there, and would otherwise start in a new, empty folder. One that never ran has no folder yet:
 * `undefined` lets the launch give it a free one, not what a deleted agent of the same name left in the default.
 */
function reattachFolder(row: RecentSessionRow, def: AgentDefinition): string | undefined {
    const saved = row.working_directory?.trim();
    if (saved) return saved;
    return hasRun(row) ? `~/.agentmux/agents/${pathSlug(def.name)}` : undefined;
}

/** The fork of a row's agent. One that is to carry the row's conversation says so before anything is made: srv makes
 *  nothing when a locked keyring would leave its history behind. */
async function forkFromRow(def: AgentDefinition, row: RecentSessionRow, branchLabel: string) {
    const providerId = row.session_id ? (getProvider(await resolveEffectiveLaunchProvider(def))?.id ?? "") : "";
    return RpcApi.ForkAgentDefinitionCommand(TabRpcClient, {
        source_id: row.definition_id,
        branch_label: branchLabel,
        ...(forkCarriesHistory(row.session_id ?? "", providerId) ? { carries_history: true } : {}),
    });
}

/**
 * What a launch leaves in the picker: why it aborted (identity M4b-3: its row could not be recorded), and a launch held
 * for the person, a host agent that opens in a folder a container agent can write (`shared-folder-ask.ts`).
 */
function createLaunchNotices(model: AgentViewModel, setLaunching: (id: string | null) => void, agents: Accessor<AgentDefinition[]>) {
    const [launchError, setLaunchError] = createSignal<string | null>(null);
    const [sharedFolder, setSharedFolder] = createSignal<SharedFolderAsk<HeldLaunch> | null>(null);
    // Taken after every launch attempt, so a later attempt that did not abort clears the notice instead of leaving it
    // up (review of #3583).
    const take = () => {
        setLaunchError(model.launchError);
        model.launchError = null;
        setSharedFolder(model.sharedFolder);
        model.sharedFolder = null;
    };
    const keepSharedFolderApart = () => {
        const held = sharedFolder()?.launch;
        setSharedFolder(null);
        if (held?.reopen && held.targetBlockId) void declineAskedOpen(held.targetBlockId, held.agent.id);
    };
    const goAheadWithSharedFolderAsk = async () => {
        const ask = sharedFolder();
        if (!ask) return;
        const { agent, overrides, targetBlockId, targetTabId, reopen } = ask.launch;
        setLaunching(agent.id);
        try {
            await goAheadWithSharedFolder(ask.overlaps);
            setSharedFolder(null);
            if (reopen && targetBlockId) {
                noteOpenedByPerson(agent.id);
                await openIntoPane(agent.id, targetBlockId, agent.name);
                return;
            }
            await model.launchAgentDefinition(agent, overrides, targetBlockId, targetTabId);
            take();
        } catch (e) {
            setLaunchError(refusalWords(e instanceof Error ? e.message : String(e)));
        } finally {
            setLaunching(null);
        }
    };
    /** This pane is to open `agent` and srv held it for a shared folder: ask here, then open it into this pane. */
    const holdOpen = async (agent: AgentDefinition) => {
        const overlaps = await sharedFolderOverlaps(agent.id, agent.agent_type, agent.working_directory ?? "");
        if (!overlaps) return;
        setSharedFolder({
            hostName: agent.name,
            overlaps,
            launch: { agent, overrides: undefined, targetBlockId: model.blockId, targetTabId: undefined, reopen: true },
        });
    };
    askWhenThePaneIsToOpenAnAgent(model, agents, holdOpen);
    return { launchError, sharedFolder, take, keepSharedFolderApart, goAheadWithSharedFolderAsk };
}

/**
 * A pane that a restore, an import or a window open could not open for a shared folder carries the agent
 * (`layout:agent`): ask the person here, once for that agent.
 */
function askWhenThePaneIsToOpenAnAgent(
    model: AgentViewModel,
    agents: Accessor<AgentDefinition[]>,
    hold: (agent: AgentDefinition) => Promise<void>
): void {
    const block = model.blockAtom;
    let asked = "";
    createEffect(() => {
        const wanted = block()?.meta?.[OPEN_ASK_META];
        const agent = typeof wanted === "string" && wanted !== asked ? agents().find((a) => a.id === wanted) : undefined;
        if (!agent) return;
        asked = agent.id;
        void hold(agent).catch((e) => console.warn(`[agent-picker] asking about ${agent.name} failed`, e));
    });
}

export function createPickerLaunch(
    props: { model: AgentViewModel },
    d: {
        agents: Accessor<AgentDefinition[]>;
        refreshOpenDefinitions: () => void;
        forgetTemplate: (templateId: string) => void;
    }
) {
    const { agents, refreshOpenDefinitions } = d;
    const [launching, setLaunching] = createSignal<string | null>(null);
    const [nodejsError, setNodejsError] = createSignal<string | null>(null);
    const { take: takeLaunchError, ...notices } = createLaunchNotices(props.model, setLaunching, agents);

    // Cascade follow-up (2026-05-23) — reattach via Recent Sessions.
    // No form: the row carries the account and bundle, so this calls
    // launchAgentDefinition directly with `continueOfInstanceId +
    // workDirOverride`. That keeps the continuation path single-sourced:
    // same backend RPCs, same CreateAgentInstance lineage, same env
    // injection. The agent and its row are read again first; when they
    // can't be, or the agent is gone, the picker says so and starts nothing.
    // See: MyAgentsList.tsx file header for the full mechanism
    // discussion.
    const handleReattach = async (clicked: RecentSessionRow) => {
        setLaunching(clicked.definition_id);
        const openBlockId = props.model.blockId;
        beginAgentOpen(openBlockId, clicked.definition_name, "my-agents");
        const fresh = await readForReattach(clicked).catch((e: Error) => {
            props.model.launchError = e.message;
            return null;
        });
        if (!fresh) {
            finishAgentOpen(openBlockId, "failed");
            takeLaunchError();
            setLaunching(null);
            return;
        }
        const { row, def } = fresh;
        // The person opened it from My Agents: the resumed agent opens with its update.
        noteOpenedByPerson(def.id);
        try {
            const launched = await props.model.launchAgentDefinition(def, {
                instanceName: row.instance_name,
                agentType: (def.agent_type as "host" | "container") || "host",
                environment: isContainerAgentType(def.agent_type) ? "docker" : "local",
                // #2463 Finding 1: a legacy row's identity_id can carry a
                // stale/legacy value from before the account-linking system
                // — forwarding it unfiltered as accountId crashes the
                // write-through's FOREIGN KEY insert (see
                // identity-carry-over.ts's realAccountIdOrEmpty).
                // refreshAccountCache() (not the synchronous loadAccounts()
                // cache, which can still be mid-priming — reagentx P2 on
                // #2464) guarantees a fresh list to check against.
                // memory_id does NOT need this: unlike account_id it has no
                // FK constraint, and legitimate bundle ids are routinely
                // non-UUID ("blank", "seed-*" — storage/bundles.rs /
                // app_api/bundle/mod.rs) rather than legacy garbage, so
                // filtering it would silently drop a real carry-over.
                accountId: realAccountIdOrEmpty(
                    row.identity_id,
                    (await refreshAccountCache()).map((a) => a.id)
                ),
                bundleId: row.memory_id,
                continueOfInstanceId: row.instance_id,
                workDirOverride: reattachFolder(row, def),
                // Carry the CLI-emitted session id forward so the new
                // block's spawn sees `--resume <sid>` on the FIRST
                // turn — otherwise the CLI starts a fresh session
                // and re-injects the startup context (the 2026-05-24
                // "click Maks → startup context replayed" report).
                continueSessionId: row.session_id ?? "",
            });
            if (!launched) finishAgentOpen(openBlockId, "failed");
            takeLaunchError();
        } catch (e) {
            finishAgentOpen(openBlockId, "failed");
            throw e;
        } finally {
            setLaunching(null);
        }
    };

    // Each agent's runtime state, shared with the status bar and the Swarm; one agent's row wakes only what reads it.
    const runtimeStore = sharedAgentRuntime();
    const runtimeOf = (agentId: string) => runtimeStore.rowOf(agentId);
    // An agent that runs but that no window shows: attach to it rather than start another process (attach-target.ts).
    const handleAttach = (row: RecentSessionRow): Promise<void> => attachRunningAgent(row, runtimeOf(row.definition_id));
    const handleFork = async (row: RecentSessionRow, branchLabel: string): Promise<void> => {
        const def = agents().find((a) => a.id === row.definition_id);
        if (!def) return;
        setLaunching(row.definition_id);
        try {
            const forkedDef = await forkFromRow(def, row, branchLabel);
            // refreshOpenDefinitions after fork so the new def won't
            // also show as "active" before it's actually launched.
            refreshOpenDefinitions();
            // A fork is an exact copy: its pane opens with the parent's
            // history, when it continues the parent's conversation.
            let notCopied: string | null = null;
            if (row.session_id) {
                const providerId = getProvider(await resolveEffectiveLaunchProvider(forkedDef))?.id ?? "";
                notCopied = await copyForkHistory(forkedDef.id, row.definition_id, row.session_id, providerId);
            }
            const launched = await props.model.launchAgentDefinition(forkedDef, {
                instanceName: branchLabel,
                agentType: (forkedDef.agent_type as "host" | "container") || "host",
                environment: isContainerAgentType(forkedDef.agent_type) ? "docker" : "local",
                // #2463 Finding 1 — see handleReattach's comment above.
                // bundleId intentionally unfiltered — same reasoning.
                accountId: realAccountIdOrEmpty(
                    row.identity_id,
                    (await refreshAccountCache()).map((a) => a.id)
                ),
                bundleId: row.memory_id,
                // Carry the parent conversation's history forward — without
                // these two, forking only clones the agent *definition*
                // (config/instructions/skills) and starts a brand new
                // conversation, silently dropping the whole point of a
                // "fork" (SPEC_AGENT_QUICK_FORK_NEW_TAB_2026_08_21.md §2).
                // `forkSession: true` is what makes launchAgentDefinition
                // append `--fork-session` (Claude only; every other
                // provider's launchAgentDefinition ignores both fields and
                // falls back to a true fresh start — reagent + Codex's
                // review of PR #2725 found that used to not hold: passing
                // `forkSession` with an empty session id pushed a bare
                // `--fork-session` with nothing to resume from, and for a
                // non-Claude provider `continueSessionId` alone (with
                // `forkSession` silently ignored) resumed the SAME live
                // session as the parent instead of falling back — both
                // fixed at the source in launchAgentDefinition, and guarded
                // here too: only request a fork when there's an actual
                // session to fork from.
                ...(row.session_id ? { continueSessionId: row.session_id, forkSession: true } : {}),
            });
            takeLaunchError();
            if (launched && notCopied) {
                await setBlockMeta(props.model.blockId, forkHistoryMeta(forkedDef.id, notCopied)).catch((e: unknown) =>
                    Logger.warn("agent-picker", "failed to set the history note on the fork's pane", { error: String(e) }),
                );
            }
        } finally {
            setLaunching(null);
        }
    };

    // The agent may be in another window tab, a background tab of a multi-tab pane, or parked: see agent-switch.ts.
    const handleSwitchToExisting = (blockId: string): Promise<SwitchToExistingResult> =>
        switchToExistingAgent(blockId);

    // My Agents row menu → View History (docs/specs/SPEC_AGENT_DELETE_2026_09_16.md
    // §4.3). openOrFocusHistoryTab needs a "current pane" to push the
    // history tab onto as a sibling tab — this picker's OWN blockId (it's
    // the blank/picker tab itself, pre-launch) is exactly that pane.
    const handleViewHistory = (row: RecentSessionRow): void => {
        void openOrFocusHistoryTab({
            currentBlockId: props.model.blockId,
            agentId: row.definition_id,
            provider: row.provider,
            agentName: row.definition_name,
        });
    };

    /** Launch the agent the panel's form created from `template`. */
    const launchCreated = async (template: AgentDefinition, created: CreatedAgent) => {
        setLaunching(created.definitionId);
        try {
            await props.model.launchAgentDefinition(createdAgentStub(template, created), {
                instanceName: created.name,
                agentType: created.agentType,
                environment: isContainerAgentType(created.agentType) ? "docker" : "local",
                accountId: created.identityId,
                bundleId: created.memoryId,
                // No `continueOfInstanceId`: the new definition has no session.
                // The model the user picked (empty when the harness has no
                // list) seeds the first launch's agent:runtime block meta.
                model: created.model || undefined,
            });
            if (props.model.nodejsError) {
                setNodejsError(props.model.nodejsError);
                props.model.nodejsError = null;
            }
            takeLaunchError();
        } finally {
            setLaunching(null);
            // The agent exists now, whether or not it started (a launch can
            // stop short, e.g. for a missing Node.js, without throwing): close
            // the panel and forget what was typed, so a second Create can't
            // collide with it. It is in My Agents, and the notice above says
            // why it didn't start.
            d.forgetTemplate(template.id);
        }
    };

    const busy = () => launching() !== null;

    return {
        launching,
        nodejsError,
        setNodejsError,
        ...notices,
        busy,
        runtimeOf,
        handleReattach,
        handleAttach,
        handleFork,
        handleSwitchToExisting,
        handleViewHistory,
        launchCreated,
    };
}

type PickerLaunch = ReturnType<typeof createPickerLaunch>;
