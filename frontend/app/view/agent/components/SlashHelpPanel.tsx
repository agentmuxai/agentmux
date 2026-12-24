// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * SlashHelpPanel — overlay listing every slash command currently
 * available in the pane, grouped by category.
 *
 * Step 4 of docs/specs/SPEC_SLASH_COMMAND_ARCHITECTURE_2026_04_14.md.
 *
 * Reads the command list from props (computed by useAgentCommands via
 * registry.list(ctx)) so the panel automatically reflects new
 * registrations without any wiring here. Click a row to invoke that
 * command — for arg-less ones it runs immediately; for ones with a
 * required enum it triggers the Step 2 picker.
 */

import { type JSX, createMemo, onCleanup, onMount } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { For } from "solid-js/web";
import { CloseButton } from "@/app/element/ui";
import { eventBelongsToPaneOf } from "@/util/focusutil";
import { consumeKey } from "./consume-key";
import { isComposingKey } from "./use-panel-keys";
import type { SlashCommand, SlashCommandCategory } from "../commands/types";

interface SlashHelpPanelProps {
    commands: SlashCommand[];
    onInvoke: (cmd: SlashCommand) => void;
    onClose: () => void;
}

const CATEGORY_ORDER: SlashCommandCategory[] = [
    "runtime",
    "session",
    "auth",
    "query",
    "system",
    "help",
];

/** A category's heading, in the person's language. */
function categoryLabel(category: SlashCommandCategory): string {
    switch (category) {
        case "runtime":
            return t("slashHelp.runtime");
        case "session":
            return t("slashHelp.session");
        case "auth":
            return t("slashHelp.auth");
        case "query":
            return t("slashHelp.query");
        case "system":
            return t("slashHelp.system");
        case "help":
            return t("slashHelp.help");
    }
}

function argHint(cmd: SlashCommand): string {
    if (cmd.arg.kind === "none") return "";
    if (cmd.arg.kind === "enum") {
        const choices = typeof cmd.arg.choices === "function" ? "<choice>" : cmd.arg.choices.map((c) => c.value).join(" | ");
        return cmd.arg.required ? `<${choices}>` : `[${choices}]`;
    }
    if (cmd.arg.kind === "freeform") {
        return cmd.arg.required ? `<${cmd.arg.placeholder}>` : `[${cmd.arg.placeholder}]`;
    }
    return `<${cmd.arg.placeholder}>`;
}

export function SlashHelpPanel(props: SlashHelpPanelProps): JSX.Element {
    const grouped = createMemo(() => {
        const byCategory = new Map<SlashCommandCategory, SlashCommand[]>();
        for (const cmd of props.commands) {
            const list = byCategory.get(cmd.category) ?? [];
            list.push(cmd);
            byCategory.set(cmd.category, list);
        }
        return CATEGORY_ORDER.filter((cat) => byCategory.has(cat)).map((cat) => ({
            category: cat,
            label: categoryLabel(cat),
            commands: (byCategory.get(cat) ?? []).sort((a, b) => a.name.localeCompare(b.name)),
        }));
    });

    let rootRef: HTMLDivElement | undefined;
    const handleKeyDown = (e: KeyboardEvent): void => {
        // Escape in another pane must not close this pane's help.
        if (!eventBelongsToPaneOf(e, rootRef) || isComposingKey(e)) return;
        if (e.key === "Escape") {
            consumeKey(e);
            props.onClose();
        }
    };

    onMount(() => document.addEventListener("keydown", handleKeyDown, true));
    onCleanup(() => document.removeEventListener("keydown", handleKeyDown, true));

    return (
        <div class="slash-help" role="dialog" aria-label={t("slashHelp.label")} ref={rootRef}>
            <div class="slash-help__header">
                <span class="slash-help__title">{t("slashHelp.title")}</span>
                <CloseButton size="sm" label={t("slashHelp.close")} onClick={() => props.onClose()} />
            </div>
            <div class="slash-help__body">
                <For each={grouped()}>
                    {(group) => (
                        <div class="slash-help__group">
                            <div class="slash-help__group-label">{group.label}</div>
                            <For each={group.commands}>
                                {(cmd) => {
                                    const activate = () => props.onInvoke(cmd);
                                    const onKeyDown = (e: KeyboardEvent) => {
                                        if (e.key === "Enter" || e.key === " ") {
                                            e.preventDefault();
                                            activate();
                                        }
                                    };
                                    const aliasText = (cmd.aliases ?? []).map((a) => `/${a}`).join(" · ");
                                    return (
                                        <div
                                            class="slash-help__row"
                                            role="button"
                                            tabIndex={0}
                                            onClick={activate}
                                            onKeyDown={onKeyDown}
                                        >
                                            <span class="slash-help__name">/{cmd.name}</span>
                                            <span class="slash-help__aliases">{aliasText}</span>
                                            <span class="slash-help__arg">{argHint(cmd)}</span>
                                            <span class="slash-help__description">{cmd.description}</span>
                                        </div>
                                    );
                                }}
                            </For>
                        </div>
                    )}
                </For>
            </div>
            <div class="slash-help__hint">
                <span>{t("slashHelp.hint")}</span>
            </div>
        </div>
    );
}
