// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { shortcutFor, shortcutHelp, keyPlatform } from "@/app/keybindings";
import { createMemo } from "solid-js";
import { matchesEveryWord } from "@/app/util/fuzzysearch";
import { keyLabelWords } from "@/app/keybindings/help";
import { gestureLabels, tipLabel, tipsFor, type TipArea } from "@/app/keybindings/tips";
import { getPlatform } from "@/util/platformutil";
import { t } from "@/app/i18n/i18n";

/** The pane-header icons, each with the command its shortcut comes from. */
const HEADER_ICONS: { icon: string; label: string; command?: string }[] = [
    { icon: "fa-regular fa-window-maximize", get label() { return t("quicktips.icon.maximizePane"); }, command: "pane:magnify" },
    { icon: "fa-laptop", get label() { return t("quicktips.icon.changeConnection"); }, command: "pane:changeConnection" },
    { icon: "fa-cog", get label() { return t("quicktips.icon.paneSettings"); } },
    { icon: "fa-xmark", get label() { return t("blockCrash.close"); }, command: "pane:close" },
];

const MORE_TIPS: { icon: string; lead: string; text: string }[] = [
    { icon: "fa-cog", get lead() { return t("quicktips.tip.webView"); }, get text() { return t("quicktips.tip.webViewText"); } },
    { icon: "fa-cog", get lead() { return t("deeplinks.views.term"); }, get text() { return t("quicktips.tip.terminalText"); } },
];

const HELP_LINKS: { icon: string; label: string; href: string }[] = [
    { icon: "fa-brands fa-discord", get label() { return t("quicktips.link.discord"); }, href: "https://agentmux.ai/discord" },
    { icon: "fa-solid fa-sliders", get label() { return t("quicktips.link.config"); }, href: "https://docs.agentmux.ai/config" },
    { icon: "fa-solid fa-keyboard", get label() { return t("quicktips.link.keybindings"); }, href: "https://docs.agentmux.ai/keybindings" },
    { icon: "fa-solid fa-book", get label() { return t("quicktips.link.docs"); }, href: "https://docs.agentmux.ai" },
    { icon: "fa-solid fa-bug", get label() { return t("quicktips.link.bugs"); }, href: "https://github.com/agentmuxai/agentmux/issues/new" },
];

/** What the Help pane shows for the words typed in its filter: each card's items, and whether nothing is left. */
export function createQuickTips(props: { filter?: string }) {
    const query = () => props.filter ?? "";
    const filtering = () => query().trim() !== "";
    const matches = (...texts: string[]) => matchesEveryWord(query(), ...texts);

    const headerIcons = createMemo(() =>
        HEADER_ICONS.filter((it) => matches(t("quicktips.headerIcons"), it.label, keyLabelWords(it.command ? shortcutFor(it.command) : "")))
    );
    const shortcutSections = createMemo(() =>
        shortcutHelp()
            .map((section) => ({
                category: section.category,
                entries: section.entries.filter((e) => matches(section.category, e.label, ...e.keys.map(keyLabelWords))),
            }))
            .filter((section) => section.entries.length > 0)
    );
    const tips = createMemo(() => MORE_TIPS.filter((tip) => matches(t("quicktips.moreTips"), tip.lead, tip.text)));
    // The hidden tips (keybindings/tips.ts), grouped by area in table order.
    const gestureSections = createMemo(() => {
        const platform = keyPlatform();
        const byArea = new Map<TipArea, { label: string; where?: string; keys: string[][] }[]>();
        for (const tip of tipsFor(getPlatform())) {
            const keys = gestureLabels(tip, platform);
            const label = tipLabel(tip, platform);
            if (!matches(t("quicktips.gestures"), tip.area, label, tip.where ?? "", ...keys.flat().map(keyLabelWords))) continue;
            byArea.set(tip.area, [...(byArea.get(tip.area) ?? []), { label, where: tip.where, keys }]);
        }
        return [...byArea.entries()].map(([area, entries]) => ({ area, entries }));
    });
    const links = createMemo(() => HELP_LINKS.filter((l) => matches(t("quicktips.needHelp"), l.label)));
    const nothing = () =>
        headerIcons().length === 0 &&
        shortcutSections().length === 0 &&
        gestureSections().length === 0 &&
        tips().length === 0 &&
        links().length === 0;

    return { filtering, headerIcons, shortcutSections, tips, gestureSections, links, nothing };
}

export type QuickTipsState = ReturnType<typeof createQuickTips>;
