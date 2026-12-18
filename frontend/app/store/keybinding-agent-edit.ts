// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// An agent changing the person's shortcuts, as the page does it (MuxAPI `UI` actions `bind` and `reset`,
// docs/specs/SPEC_KEYBOARD_SHORTCUTS_SETTINGS_2026_11_06.md §10): the rules are keybindings/agent-edit.ts; this
// writes the `keybindings` setting and tells the person what changed, with a button that puts it back.

import { t } from "@/app/i18n/i18n";
import { keyPlatform } from "@/app/keybindings";
import { planAgentReset, planAgentSet, type AgentEdit, type AgentResetRequest, type AgentSetRequest, type Taken } from "@/app/keybindings/agent-edit";
import { DEFAULT_KEYBINDINGS } from "@/app/keybindings/defaults";
import { formatKey, type KeyPlatform } from "@/app/keybindings/keys";
import { rowLabel } from "@/app/keybindings/labels";
import { bindingsView } from "@/app/keybindings/registry";
import { setNotificationAction } from "@/app/notification/usenotification";
import { pushNotification, settingsAtom } from "@/app/store/global";
import { openKeyboardSettings } from "@/app/store/keyboard-focus-request";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

/** What the agent is told. */
export type AgentEditResult = { changed: true; summary: string; keys: string[]; note: string } | { changed: false; reason: string; taken?: Taken[] };

/** How long the person has to press Undo on the notice. */
const UNDO_MS = 60_000;

const entriesNow = (): unknown[] => ((settingsAtom() as Record<string, unknown> | undefined)?.["keybindings"] as unknown[] | undefined) ?? [];
const write = (entries: unknown[]): Promise<unknown> => RpcApi.SetConfigCommand(TabRpcClient, { keybindings: entries } as never);
/** JSON with each object's keys in order: the setting comes back from the config file with its keys sorted. */
const canonical = (v: unknown): string =>
    JSON.stringify(v, (_k, x) => (x && typeof x === "object" && !Array.isArray(x) ? Object.fromEntries(Object.entries(x).sort(([a], [b]) => (a < b ? -1 : 1))) : x));
const same = (a: unknown[], b: unknown[]): boolean => canonical(a) === canonical(b);

// `AgentEdit.summary` is what the agent is told, in English; the person's notice says the same in their language.
const nameFor = (command: string): string => {
    const row = DEFAULT_KEYBINDINGS.find((r) => r.command === command);
    return row ? rowLabel(row) : command;
};
const keysFor = (keys: string[], platform: KeyPlatform): string => keys.map((k) => formatKey(k, platform)).join(", ") || t("shortcutNotice.noKey");

function say(id: string, title: string, message: string): void {
    pushNotification({ id, icon: "fa-keyboard", title, message, timestamp: new Date().toISOString(), type: "info", expiration: Date.now() + 8000, history: false });
}

/** Undo puts the old setting back, unless the person has changed their shortcuts since: theirs are not undone. */
async function undo(id: string, agent: string, count: number, before: unknown[], after: unknown[]): Promise<void> {
    if (!same(entriesNow(), after)) return say(`${id}:undone`, t("shortcutNotice.notUndone"), t("shortcutNotice.changedSince"));
    await write(before);
    say(`${id}:undone`, t("shortcutNotice.undone", { count, agent }), t("shortcutNotice.restored"));
}

/** Tells the person, with Undo and Show, that `agent` changed their shortcuts. */
function announce(agent: string, edit: Extract<AgentEdit, { changed: true }>, command: string | undefined, before: unknown[], message: string): void {
    const id = `shortcuts-agent:${Date.now()}`;
    setNotificationAction(`${id}:undo`, () => void undo(id, agent, edit.count, before, edit.entries));
    setNotificationAction(`${id}:show`, () => void openKeyboardSettings(command));
    pushNotification({
        id,
        icon: "fa-keyboard",
        title: edit.count === 1 ? t("shortcutNotice.changedOne", { agent }) : t("shortcutNotice.changed", { agent, count: edit.count }),
        message,
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: Date.now() + UNDO_MS,
        durableAction: { kind: "open-settings", page: "keyboard" },
        actions: [
            { label: t("filesFooter.undo"), actionKey: `${id}:undo` },
            { label: t("settings.keyboard.show"), actionKey: `${id}:show` },
        ],
    });
}

async function apply(edit: AgentEdit, agent: string, command: string | undefined, tell: (keys: string[]) => string): Promise<AgentEditResult> {
    if (edit.changed === false) return edit;
    const before = entriesNow();
    await write(edit.entries);
    announce(agent, edit, command, before, tell(edit.keys));
    return { changed: true, summary: edit.summary, keys: edit.keys, note: "The person was told and can undo it from the notice." };
}

/** `bind`: give a command exactly these keys (none unbinds it). */
export function agentSetShortcut(req: AgentSetRequest, agent: string): Promise<AgentEditResult> {
    const platform = keyPlatform();
    const command = req.command?.trim();
    return apply(planAgentSet(entriesNow(), req, platform), agent, command, (keys) => t("shortcutNotice.set", { name: nameFor(command), keys: keysFor(keys, platform) }));
}

/** `reset`: a command, or every command, back on its defaults. */
export function agentResetShortcuts(req: AgentResetRequest, agent: string): Promise<AgentEditResult> {
    const platform = keyPlatform();
    const command = req.command?.trim();
    const entries = entriesNow();
    // Counted before the write: afterwards every command is on its defaults.
    const changed = req.all ? bindingsView(platform).filter((v) => !v.devOnly && v.changed).length : 0;
    return apply(planAgentReset(entries, req, platform), agent, command, (keys) => {
        if (!req.all) return t("shortcutNotice.reset", { name: nameFor(command ?? ""), keys: keysFor(keys, platform) });
        return changed > 0 ? t("shortcutNotice.resetAll", { count: changed }) : t("shortcutNotice.cleared", { count: entries.length });
    });
}
