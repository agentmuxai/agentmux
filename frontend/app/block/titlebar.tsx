// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { DeclIconButton } from "@/app/element/ui/DeclIconButton";
import { Tag } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { atoms } from "@/store/global";
import { fireAndForget, isBlank, makeIconClass } from "@/util/util";
import clsx from "clsx";
import type { JSX } from "solid-js";
import { createSignal, Show } from "solid-js";
import "./titlebar.scss";
import { setBlockMeta } from "@/app/store/block-meta";
import { focusOnOpen } from "@/util/focusutil";
import { tip } from "@/app/element/tip";

interface TitleBarProps {
    blockId: string;
    blockMeta: MetaType;
    title?: string;
    icon?: string;
    color?: string;
    onTitleChange?: (newTitle: string) => void;
}

function TitleBar(props: TitleBarProps): JSX.Element {
    const [isEditing, setIsEditing] = createSignal(false);
    const [localTitle, setLocalTitle] = createSignal(props.title || "");
    const fullConfig = atoms.fullConfigAtom();

    // Check if pane labels are enabled (derived as functions for reactivity)
    const paneLabelSettings = () => fullConfig?.settings?.["pane-labels"];
    const isEnabled = () => paneLabelSettings()?.enabled ?? false;
    const displayMode = () => paneLabelSettings()?.["display-mode"] ?? "always";
    const showIcons = () => paneLabelSettings()?.["show-icons"] ?? true;
    const maxLength = () => paneLabelSettings()?.["max-length"] ?? 50;

    // Check if this specific pane has labels hidden
    const hideOverride = () => props.blockMeta?.["pane-title:hide"];

    const [isHovered, setIsHovered] = createSignal(false);

    const handleSave = () => {
        setIsEditing(false);
        const trimmedTitle = localTitle().trim();
        if (trimmedTitle !== props.title) {
            fireAndForget(async () => {
                await setBlockMeta(props.blockId, { "pane-title": trimmedTitle } as any);
            });
            props.onTitleChange?.(trimmedTitle);
        }
    };

    const handleKeyDown = (e: KeyboardEvent) => {
        if (e.key === "Enter") {
            e.preventDefault();
            handleSave();
        } else if (e.key === "Escape") {
            e.preventDefault();
            setLocalTitle(props.title || "");
            setIsEditing(false);
        }
    };

    const displayTitle = () => {
        const t = localTitle();
        const ml = maxLength();
        return t.length > ml ? t.slice(0, ml) + "..." : t;
    };
    const effectiveIcon = () => props.icon || props.blockMeta?.["pane-title:icon"];
    const effectiveColor = () => props.color || props.blockMeta?.["pane-title:color"];

    return (
        <Show when={isEnabled() && !hideOverride() && displayMode() !== "never"}>
            <Show when={displayMode() !== "on-hover" || isHovered()}>
                <div
                    class={clsx("pane-title-bar", { "is-editing": isEditing(), "is-hovered": isHovered() })}
                    onMouseEnter={() => setIsHovered(true)}
                    onMouseLeave={() => setIsHovered(false)}
                >
                    <Show when={showIcons() && effectiveIcon() && !isBlank(effectiveIcon())}>
                        <div class="pane-title-icon" style={{ color: effectiveColor() }}>
                            <i class={makeIconClass(effectiveIcon(), false, { defaultIcon: "square" })} />
                        </div>
                    </Show>
                    {/* Before the title, not at the right end: the stats badge there would cover it. */}
                    <BackendTag back={props.blockMeta?.["remote:backend"] as string | undefined} />
                    <Show
                        when={isEditing()}
                        fallback={
                            <span
                                class="pane-title-text"
                                onClick={() => setIsEditing(true)}
                                {...tip(localTitle().length > maxLength() ? localTitle() : undefined)}
                            >
                                {displayTitle() || "Untitled Pane"}
                            </span>
                        }
                    >
                        <input
                            class="pane-title-input" aria-label="Pane title"
                            data-raw-text-field="the pane header's inline title editor: it replaces the title in place and ends on Enter, Escape or blur, not a form field"
                            value={localTitle()}
                            onInput={(e) => setLocalTitle((e.target as HTMLInputElement).value)}
                            onBlur={handleSave}
                            onKeyDown={handleKeyDown}
                            maxLength={maxLength()}
                            ref={(el) => focusOnOpen(el, { select: true })}
                            placeholder="Enter pane title..."
                        />
                    </Show>
                    <Show when={isHovered() && !isEditing()}>
                        <DeclIconButton
                            className="pane-title-edit-btn"
                            decl={{ elemtype: "iconbutton", icon: "pencil", click: () => setIsEditing(true) }}
                        />
                    </Show>
                </div>
            </Show>
        </Show>
    );
}

/** The `tmux` tag a tmux-backed durable pane shows in its header (tmux support spec §4.1). */
function BackendTag(props: { back?: string }): JSX.Element {
    return (
        <Show when={props.back === "tmux"}>
            <Tag size="xs" title={t("paneTitle.tmuxTag")}>
                {t("paneTitle.tmuxChip")}
            </Tag>
        </Show>
    );
}

export { TitleBar };
