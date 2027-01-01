// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A durable action (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §4): what a row of the notifications history
 * can still do minutes or days after its toast went. A toast's button is a key into a table of closures that dies with the
 * toast, so a row keeps an action only if it can be described as data, written by the sender beside the closure
 * (`NotificationType.durableAction`). A row's button is shown only while its target exists (`targetExists`), and a toast
 * whose button only means something at the moment (an Undo, a Retry) keeps its words and no button.
 *
 * Everything that opens something is a person's own click, so it goes through the same openers the toasts' buttons use. The
 * modules that do the opening are loaded when the button is pressed: this file is read by the panel and by the toast store.
 */

export type DurableAction =
    /** Show the pane `blockId`, wherever it is. */
    | { kind: "open-pane"; blockId: string }
    /** Open Settings on a section (`page`), such as `agents` or `keyboard`. */
    | { kind: "open-settings"; page: string }
    /** Open the Vault on a section (`review`, say), or as it is without one. */
    | { kind: "open-vault"; section?: string }
    /** A link the person can already click: https only. */
    | { kind: "open-url"; url: string }
    /** Open the version panel, where the update is installed. */
    | { kind: "install-update" }
    /** Go to the agent, opening it in the active tab when it is parked. */
    | { kind: "go-to-agent"; agentId: string; name?: string }
    /** Open Connectors on a section (`accounts`, where the other agents' rows are), or as it is without one. */
    | { kind: "open-connectors"; section?: string }
    /** Start the AgentMux Cloud sign-in. */
    | { kind: "cloud-sign-in" };

type DurableKind = DurableAction["kind"];

const KINDS: readonly DurableKind[] = ["open-pane", "open-settings", "open-vault", "open-url", "install-update", "go-to-agent", "open-connectors", "cloud-sign-in"];

const MAX_FIELD = 300;

const isText = (v: unknown): v is string => typeof v === "string" && v.length > 0 && v.length <= MAX_FIELD;

/** The action a row's JSON says, or none when it says nothing valid (an unknown kind, a field of the wrong type, a link that is not https). */
export function parseDurableAction(json: string | undefined | null): DurableAction | null {
    if (!json) return null;
    let v: unknown;
    try {
        v = JSON.parse(json);
    } catch {
        return null;
    }
    if (typeof v !== "object" || v === null) return null;
    const o = v as Record<string, unknown>;
    if (!KINDS.includes(o.kind as DurableKind)) return null;
    switch (o.kind as DurableKind) {
        case "open-pane":
            return isText(o.blockId) ? { kind: "open-pane", blockId: o.blockId } : null;
        case "open-settings":
            return isText(o.page) ? { kind: "open-settings", page: o.page } : null;
        case "open-vault":
            return o.section === undefined ? { kind: "open-vault" } : isText(o.section) ? { kind: "open-vault", section: o.section } : null;
        case "open-url":
            return isText(o.url) && /^https:\/\//i.test(o.url) ? { kind: "open-url", url: o.url } : null;
        case "install-update":
            return { kind: "install-update" };
        case "cloud-sign-in":
            return { kind: "cloud-sign-in" };
        case "go-to-agent":
            return isText(o.agentId) ? { kind: "go-to-agent", agentId: o.agentId, name: isText(o.name) ? o.name : undefined } : null;
        case "open-connectors":
            return o.section === undefined ? { kind: "open-connectors" } : isText(o.section) ? { kind: "open-connectors", section: o.section } : null;
    }
}

/** The JSON a row keeps for a toast's action: empty for none, and for one the parser would not take back. */
export function durableActionJson(action: DurableAction | undefined): string {
    if (!action) return "";
    const json = JSON.stringify(action);
    return parseDurableAction(json) ? json : "";
}

/** The i18n key of a row button's label. */
export function durableLabelKey(action: DurableAction): string {
    return `statusbar.notifications.action.${action.kind}`;
}

/** What the window knows about the targets. Loaded when asked, because the stores that hold them import the toast store. */
export type TargetLookup = {
    paneExists: (blockId: string) => boolean;
    agentExists: (agentId: string) => boolean;
};

/** Whether the target of an action exists now: a pane that is open, an agent that is registered; the rest have no target to lose. */
export function targetExists(action: DurableAction, lookup: TargetLookup): boolean {
    if (action.kind === "open-pane") return lookup.paneExists(action.blockId);
    if (action.kind === "go-to-agent") return lookup.agentExists(action.agentId);
    return true;
}

/** Carry the action out, as a click of the person's. */
export async function runDurableAction(action: DurableAction): Promise<void> {
    switch (action.kind) {
        case "open-pane": {
            const { revealBlock } = await import("@/app/util/reveal-block");
            await revealBlock(action.blockId, { source: "widget" });
            return;
        }
        case "open-settings": {
            const { openSettingsAt } = await import("@/app/view/settings/open-settings");
            await openSettingsAt(action.page);
            return;
        }
        case "open-vault": {
            const { openVault } = await import("@/app/view/vault/open-vault");
            await openVault(action.section as Parameters<typeof openVault>[0]);
            return;
        }
        case "open-url": {
            const { getApi } = await import("@/util/app-api");
            getApi()?.openExternal(action.url);
            return;
        }
        case "install-update":
            // The status bar's version chip opens its panel on this event, as the backend dot's "Open Maintenance" does.
            window.dispatchEvent(new Event("agentmux:open-version-panel"));
            return;
        case "go-to-agent": {
            const { openAgentInActiveTab } = await import("@/app/store/agent-runtime-live");
            const name = action.name ?? action.agentId;
            // The opener answers with the reason when srv refuses; say it, as the toasts' own go-to-agent button does.
            const why = await openAgentInActiveTab({ agent_id: action.agentId, name });
            if (why) {
                const [{ pushNotification }, { t }] = await Promise.all([import("@/app/store/flash-notifications"), import("@/app/i18n/i18n")]);
                pushNotification({
                    icon: "triangle-exclamation",
                    type: "error",
                    title: t("openFailed.named", { name }),
                    message: why,
                    timestamp: new Date().toISOString(),
                    expiration: Date.now() + 8000,
                });
            }
            return;
        }
        case "cloud-sign-in": {
            const { signInToAgentMuxCloud } = await import("@/app/view/accounts/AgentMuxConnectPanel");
            await signInToAgentMuxCloud();
            return;
        }
        case "open-connectors": {
            const { openConnectors } = await import("@/app/store/section-panes");
            await openConnectors((action.section ?? "accounts") as Parameters<typeof openConnectors>[0]);
            return;
        }
    }
}
