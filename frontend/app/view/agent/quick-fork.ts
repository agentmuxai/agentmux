// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Quick-fork the agent live in a pane into a NEW pane-stack tab — a sibling
 * block pushed onto the SAME pane's own `blockStack`, right there in that
 * pane's tab strip next to "Agent History" (both trigger from
 * `AgentViewModel.getBodyContextMenuItems`, `agent-model.ts`) — full
 * independent identity, conversation history carried forward.
 *
 * This is the fork action `SPEC_AGENT_PANE_FORKS_AND_AUX_PINS_2026_06_15.md`
 * §6.3 originally specced (the "`/btw` and the `+` affordance") but never
 * wired to a real trigger — `launchAgentDefinition`'s own `targetBlockId`
 * param existed for exactly this since 2026-07-20 (`agent-model.ts`'s doc
 * comment: "the fork-tab-strip `+` action") with no caller. A first
 * implementation attempt (`SPEC_AGENT_QUICK_FORK_NEW_TAB_2026_08_21.md`)
 * missed that pre-existing spec entirely and instead opened the fork in a
 * brand-new top-level WINDOW tab — corrected here per repo-owner feedback
 * back to the originally-specced destination: a pane-stack tab, using the
 * same `pane.open({stack_onto_block_id})` (create-and-place in one backend
 * step) + local `pushBlockOntoStack`
 * primitive `open-history-tab.ts`'s "Agent History" entry and the pane tab
 * strip's own "+" (`addWidgetAsPaneTab`, `layoutStack.ts`) already use.
 *
 * `getLayoutModelForStaticTab()` reads a plain global atom, not SolidJS
 * component context, so — like `open-history-tab.ts` — this is safely
 * callable from anywhere, including a ViewModel method with no reactive-
 * owner scope of its own.
 */

import { errorDetail } from "@/app/notification/toast-debug";
import { setNotificationAction } from "@/app/notification/usenotification";
import { closeBlockInStack, getLayoutModelForStaticTab, openBlockInStack } from "@/layout/index";
import { atoms, pushNotification, MOS } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { ObjectService } from "@/app/store/services";
import { resolveEffectiveLaunchProvider } from "./agent-launch-env";
import { resolveForkSessionArgs } from "./fork-session-args";
import { getRuntimeConfig } from "./buildRuntimeArgs";
import { PROVIDER_FLAGS_META_KEY } from "./launch-args";
import { effectiveRuntime } from "./runtime-capabilities";
import { harnessChoiceOf } from "./harness-options";
import { PROVIDERS, resolveProviderAlias } from "./providers";
import { lastLinkedAccountId } from "./providers/provider-id-aliases";
import type { LaunchOverrides } from "./launch-overrides";
import { Logger } from "@/util/logger";
import type { AgentDefinition } from "@/app/store/rpc-api";
import { setBlockMeta } from "@/app/store/block-meta";
import { isContainerAgentType } from "@/util/runtime-kind";
import { unlockMuxBusKeyring } from "@/app/view/accounts/muxbus-keyring-unlock";
import { reasonText, withoutErrorCode } from "@/app/util/error-code";
import { isKeyringLockedRefusal } from "./keyring-refusal";
import { t } from "@/app/i18n/i18n";

/** Block-meta key the non-Claude fallback banner (`ForkProviderFallbackBanner`,
 *  `agent-view.tsx`) reads. Set once, after a fork lands, when the
 *  provider couldn't carry conversation history forward — see
 *  `quickForkAgent`'s doc comment. */
export const FORK_NO_HISTORY_FALLBACK_META_KEY = "quickfork:noHistoryFallback";

/** Block-meta key of why a fork's pane lacks its parent's history, for the agent it names (`ForkProviderFallbackBanner`). */
export const FORK_HISTORY_NOT_COPIED_META_KEY = "quickfork:historyNotCopied";

/** Writes what `forkId`'s pane has to say about its fork (`ForkProviderFallbackBanner`); writes nothing when there is
 *  nothing to say. `notCopied` is `copyForkHistory`'s answer. A failed write is logged. */
export async function noteForkPane(blockId: string, forkId: string, notCopied: string | null, noHistoryFallback = false): Promise<void> {
    const meta: Partial<MetaType> = {
        ...(noHistoryFallback ? { [FORK_NO_HISTORY_FALLBACK_META_KEY]: true } : {}),
        ...(notCopied ? { [FORK_HISTORY_NOT_COPIED_META_KEY]: { agentId: forkId, reason: notCopied } } : {}),
    };
    if (Object.keys(meta).length === 0) return;
    await setBlockMeta(blockId, meta).catch((e: unknown) =>
        Logger.warn("quick-fork", "failed to set the history note on the fork's pane", { error: String(e) }),
    );
}

/**
 * The minimal slice of `AgentViewModel` this needs. A structural type
 * rather than importing `AgentViewModel` itself — `agent-model.ts` is the
 * caller of this module, so importing its class type back here would be a
 * cycle — and it keeps this unit-testable against a plain mock object.
 */
interface QuickForkModel {
    blockId: string;
    launchAgentDefinition: (
        agent: AgentDefinition,
        overrides?: LaunchOverrides,
        targetBlockId?: string,
        targetTabId?: string,
    ) => Promise<boolean>;
    /** Set when the launch was held for the person's answer about a folder a container agent can write. */
    sharedFolder?: { hostName: string } | null;
    /** Why the last launch did not start, when it can say. */
    launchError?: string | null;
}

/**
 * Why a fork did not start. One held for a folder a container agent can write is not asked about here, the picker
 * asks: the hold is dropped and the person is told where to go ahead.
 */
function failedForkMessage(model: QuickForkModel, name: string): string {
    const held = model.sharedFolder;
    model.sharedFolder = null;
    const why = model.launchError;
    model.launchError = null;
    if (held) return t("quickFork.sharedFolder", { name });
    return why || t("quickFork.launchFailed");
}

/** A fork srv would not make while the keyring is locked: said as it is, with the button that unlocks it. */
function sayForkWaitsForKeyring(refusal: string): void {
    const actionKey = "quick-fork-unlock-keyring";
    const say = (message: string, unlock: boolean) =>
        pushNotification({
            ...(unlock
                ? {
                      id: actionKey,
                      actions: [
                          {
                              label: t("muxbusDelivery.unlock"),
                              actionKey,
                              operatorOnly: "Only the person at this computer unlocks the keyring.",
                          },
                      ],
                  }
                : {}),
            icon: "fa-triangle-exclamation",
            title: t("quickFork.failed"),
            message,
            timestamp: new Date().toISOString(),
            type: "error",
            expiration: Date.now() + 8000,
        });
    setNotificationAction(actionKey, () => {
        void unlockMuxBusKeyring().catch((e: any) => say(String(e?.message ?? e), false));
    });
    say(withoutErrorCode(refusal), true);
}

/** Why a fork failed on an error. A locked keyring's refusal is known by its code, and offers the unlock. */
function sayForkFailed(e: unknown): void {
    const why = e instanceof Error ? e.message : String(e);
    if (isKeyringLockedRefusal(why)) {
        sayForkWaitsForKeyring(why);
        return;
    }
    pushNotification({
        icon: "fa-triangle-exclamation",
        title: t("quickFork.failed"),
        message: why,
        timestamp: new Date().toISOString(),
        type: "error",
        expiration: Date.now() + 8000,
        debug: { code: "quick-fork", detail: errorDetail(e) },
    });
}

/** The fork of a pane's agent. One that is to carry the pane's conversation says so before anything is made: srv makes
 *  nothing when a locked keyring would leave its history behind. A pane that names no provider is taken to carry it. */
async function forkPaneAgent(definitionId: string, meta: Record<string, unknown> | undefined, sessionId: string) {
    const provider = resolveProviderAlias((meta?.["agentProvider"] as string) ?? "");
    const carries = !!sessionId && (!provider || forkCarriesHistory(sessionId, provider));
    return RpcApi.ForkAgentDefinitionCommand(TabRpcClient, {
        source_id: definitionId,
        branch_label: "",
        ...(carries ? { carries_history: true } : {}),
    });
}

/** Whether a fork that continues `sessionId` on `providerId` carries its source's history, which is copied into it. */
export function forkCarriesHistory(sessionId: string, providerId: string): boolean {
    return resolveForkSessionArgs({ continueSessionId: sessionId, forkSession: true }, providerId).appendForkFlag;
}

/**
 * Give a fork its parent's history before it launches, so its pane opens as
 * an exact copy of the parent's (`copyforkhistory`,
 * `agent_session::fork_history`). Only when the launch continues the parent's
 * conversation (`resolveForkSessionArgs`: Claude, a real session); otherwise
 * the fork starts fresh and showing the parent's history would be wrong. The
 * server copies nothing unless the parent's history ends in `sessionId`, or
 * its record knows where that session ends.
 * The fork launches either way. Returns why its pane is left without the
 * history, as a person reads it, for the caller to say there
 * ([`noteForkPane`]); null when nothing is missing. Forks only: a worker
 * (the `Agents` `spawn` action) never comes here ("Fork, spawn and worker" in
 * `server/agent_handlers/mod.rs`).
 */
export async function copyForkHistory(forkId: string, sourceId: string, sessionId: string, providerId: string): Promise<string | null> {
    if (!forkCarriesHistory(sessionId, providerId)) return null;
    try {
        const result = await RpcApi.CopyForkHistoryCommand(TabRpcClient, {
            fork_id: forkId,
            source_id: sourceId,
            session_id: sessionId,
            provider: providerId,
        });
        if (result.copied || result.reason === "fork_has_history") return null;
        Logger.info("quick-fork", "fork starts without its parent's history", { forkId, reason: result.reason });
        return t("forkHistory.noRecord");
    } catch (e: unknown) {
        Logger.warn("quick-fork", "copying the parent's history failed", { forkId, error: String(e) });
        return withoutErrorCode(reasonText(e).replace(/^copyforkhistory: /, ""));
    }
}

/**
 * What a fork takes from the pane it forks, beyond the conversation: the runtime the source is running, and the model and
 * effort picked on an ACP harness pane (the harness's own strings, which the runtime cannot hold).
 */
function forkCarryOver(meta: Record<string, unknown> | undefined) {
    return {
        carryOverRuntime: effectiveRuntime(getRuntimeConfig(meta), meta?.[PROVIDER_FLAGS_META_KEY]),
        harnessChoice: harnessChoiceOf(meta),
    };
}

/**
 * Fork `model`'s own live agent into a new sibling tab in the SAME pane.
 * Full independent identity (new `AgentDefinition`, never shares
 * `AGENTMUX_AGENT_ID` or a jekt signing key with the source, per
 * `template.rs`'s `forkagentdefinition` handler), conversation history
 * carried forward via `continueSessionId`/`forkSession`, and the parent's
 * pane history copied into the fork's ([`copyForkHistory`]): a fork is an
 * exact copy of its agent.
 *
 * Always inherits the source's own bound account (spec §5, revised
 * 2026-08-22) — sourced via `ListAgentIdentitiesCommand`, filtered to the
 * fork's own canonical effective provider through `lastLinkedAccountId`
 * (NOT a raw `.find()` — `db_agent_identity_links` can hold both a
 * canonical and a legacy-alias row for the same provider at once;
 * `lastLinkedAccountId`'s own doc comment covers why the LAST such row, not
 * the first, matches the real backend spawn resolver). There is no
 * meaningfully "safer, unbound" alternative to offer as a separate action:
 * binding never copies the underlying credential — `LinkAgentIdentityCommand`
 * only inserts a `db_agent_identity_links` row; the actual OAuth config dir
 * / keychain entry lives at a path keyed by `account_id`
 * (`identities_dir().join(account_id)`), so every agent linked to that
 * account already reads and writes the exact same shared credential
 * regardless of whether the fork or the source requested the link. The
 * original two-button design (unbound-by-default + an opt-in "inherit
 * identity" variant) was removed for this reason.
 *
 * When the fork's effective provider (from the same resolver
 * `launchAgentDefinition` uses) doesn't support
 * `--fork-session`, `fork-session-args.ts`'s `resolveForkSessionArgs`
 * (invoked inside `launchAgentDefinition`) silently drops the session id
 * rather than plain-resuming the parent's live session. That's the right
 * behavior, but silent — this sets `FORK_NO_HISTORY_FALLBACK_META_KEY` on
 * the new block's meta once launch succeeds so `ForkProviderFallbackBanner`
 * can surface a visible note.
 *
 * @returns whether the fork actually launched. Never throws — failures are
 *   logged and surfaced via a toast, matching `openOrFocusHistoryTab`'s own
 *   self-contained-failure-handling convention (this has no wrapping caller
 *   of its own to push a notification on `false`).
 */
export async function quickForkAgent(model: QuickForkModel): Promise<boolean> {
    const meta = MOS.getObjectValue<Block>(MOS.makeORef("block", model.blockId))?.meta;
    const definitionId = meta?.["agentId"] as string | undefined;
    if (!definitionId) {
        Logger.warn("quick-fork", "pane has no live agent to fork", { blockId: model.blockId });
        return false;
    }
    const sessionId = (meta?.["agent:sessionid"] as string) ?? "";

    const layoutModel = getLayoutModelForStaticTab();
    const node = layoutModel.getNodeByBlockId(model.blockId);
    if (!node) return false;

    // Captured NOW, synchronously, before any `await` below — the pane
    // being right-clickable at all guarantees its own tab is the active
    // one at this exact instant. The several RPCs this function awaits
    // (fork, identity lookup, pane.open, launch) can take a while; if the
    // user switches window tabs mid-flight, `launchAgentDefinition`'s
    // `ControllerResyncCommand` uses `atoms.staticTabId()` (fixed at window
    // bootstrap, not necessarily this tab) when no override is given, and
    // would silently register the new block under the WRONG tab (Codex's
    // review of this PR). Passing this captured value through closes that
    // race. (`pane.open` itself no longer needs it: `stack_onto_block_id`
    // resolves the tab from THIS pane's own block server-side.)
    const ownerTabId = atoms.activeTabId();

    // No leaf reveal gate (SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22.md),
    // unlike `openOrFocusHistoryTab`: it hid the whole pane until the main
    // thread went quiet, which a long copied history keeps busy up to the
    // gate's cap, so the pane showed black. The cuts it hid are gone: the new
    // tab is created naming its agent (no picker), and the conversation view
    // mounts behind its own loading cover, with the tab strip still showing.

    // Declared outside the try so the catch block below can tell whether a
    // block was actually pushed onto the stack before the failure — only
    // then is there something to clean up. `launchAgentDefinition`'s own
    // doc comment claims it never throws, but that guarantee only covers
    // its OWN internal try/catches; `resolveEffectiveLaunchProvider`,
    // `checkNodejsForProvider`, and `ensureProviderAuthDir` all run unguarded
    // before those (Codex's review of this PR), so a launch can genuinely
    // reject here, not just resolve to `false`.
    let newBlockId: string | null = null;

    const cleanupPushedBlock = async () => {
        if (!newBlockId) return;
        const currentNode = layoutModel.getNodeByBlockId(model.blockId);
        if (currentNode) {
            await closeBlockInStack(layoutModel, currentNode.id, newBlockId).catch((e: any) =>
                Logger.warn("quick-fork", "failed to clean up the failed fork's block", { error: String(e) }),
            );
        } else {
            // Source pane is gone too — nothing to pop out of, just delete
            // the orphaned block directly.
            await ObjectService.DeleteBlock(newBlockId).catch(() => {});
        }
    };

    try {
        const forkedDef = await forkPaneAgent(definitionId, meta, sessionId);

        // Same resolution as launchAgentDefinition itself (agent-model.ts):
        // effective provider -> PROVIDERS lookup, with an alias fallback.
        const effectiveProvider = await resolveEffectiveLaunchProvider(forkedDef);
        const canonicalForkProvider = resolveProviderAlias(effectiveProvider);
        const provider = PROVIDERS[effectiveProvider] ?? PROVIDERS[canonicalForkProvider];

        // Spec §5 (revised 2026-08-22): always inherit the source's own
        // bound account — see this function's doc comment for why an
        // "unbound" alternative wouldn't actually be a safer/different
        // option (binding never copies the credential; it's shared by
        // account_id regardless of who links to it).
        //
        // A lookup failure here is NOT swallowed into "proceed unbound"
        // (Codex's review of PR #2756): the backend's OAuth-class layer-3
        // spawn gate (`identity/resolver/inject.rs`) blocks a definition
        // with no resolved binding at all, unless it opted into ambient
        // login — so an unresolved lookup would let `launchAgentDefinition`
        // report success while the new agent can never actually spawn its
        // first turn, silently contradicting quick-fork's own "always
        // inherits identity" promise. Rethrown into the outer catch, which
        // already handles cleanup + notification identically.
        const links = await RpcApi.ListAgentIdentitiesCommand(TabRpcClient, {
            agent_id: definitionId,
        });
        const accountId = lastLinkedAccountId(links, provider?.id ?? canonicalForkProvider) ?? "";

        // Non-Claude fallback note — only relevant when there was actually
        // a session to lose (an empty sessionId is already a fresh start
        // regardless of provider — nothing silently changed).
        const showNoHistoryFallback = !!sessionId && provider?.id !== "claude";

        // Before the pane opens: it shows the parent's history from its
        // first render.
        const notCopied = await copyForkHistory(forkedDef.id, definitionId, sessionId, provider?.id ?? canonicalForkProvider);

        // Create the new block as a tab of THIS pane. Null means the pane
        // closed while the RPCs above were in flight. Created already
        // naming its agent, so it opens on the conversation (the copied
        // history) rather than on the picker while the launch below
        // writes the rest of its meta.
        newBlockId = await openBlockInStack(layoutModel, { blockId: model.blockId }, "agent", {
            view: "agent",
            agentId: forkedDef.id,
            agentName: forkedDef.name,
            agentProvider: effectiveProvider,
            ...(forkedDef.icon ? { agentIcon: forkedDef.icon } : {}),
        });
        if (!newBlockId) return false;

        model.launchError = null;
        const launched = await model.launchAgentDefinition(
            forkedDef,
            {
                instanceName: forkedDef.name,
                agentType: (forkedDef.agent_type as "host" | "container") || "host",
                environment: isContainerAgentType(forkedDef.agent_type) ? "docker" : "local",
                accountId,
                bundleId: "",
                continueSessionId: sessionId,
                forkSession: true,
                // The fork starts as the source is RUNNING (its effective
                // model/effort/mode), not on the defaults.
                ...forkCarryOver(meta),
            },
            newBlockId,
            ownerTabId,
        );
        if (!launched) {
            Logger.warn("quick-fork", "launchAgentDefinition reported failure", { blockId: newBlockId });
            // Don't leave the user on a blank/broken pane-stack tab — pop it
            // back out and delete the block, same as the "pane closed
            // mid-flight" cleanup above (Codex P2 on PR #2746).
            await cleanupPushedBlock();
            // The cleanup above is otherwise silent — without this, the fork
            // just flashes in and back out with no indication anything went
            // wrong (Codex's second-round review of PR #2746).
            pushNotification({
                icon: "fa-triangle-exclamation",
                title: t("quickFork.failed"),
                message: failedForkMessage(model, forkedDef.name),
                timestamp: new Date().toISOString(),
                type: "error",
                expiration: Date.now() + 8000,
            });
        } else {
            await noteForkPane(newBlockId, forkedDef.id, notCopied, showNoHistoryFallback);
        }
        return launched;
    } catch (e: any) {
        Logger.error("quick-fork", "failed", { error: String(e) });
        // launchAgentDefinition's own doc comment claims it never throws,
        // but that only covers its internal try/catches — several awaited
        // calls inside it (resolveEffectiveLaunchProvider,
        // checkNodejsForProvider, ensureProviderAuthDir) run unguarded before
        // those, so a rejection here CAN happen after the block was
        // already pushed onto the stack (Codex's review of this PR).
        // cleanupPushedBlock() is a no-op if newBlockId was never set
        // (e.g. ForkAgentDefinitionCommand itself failed, before any block
        // existed to clean up).
        await cleanupPushedBlock();
        sayForkFailed(e);
        return false;
    }
}
