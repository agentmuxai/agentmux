// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Shared find strip for the hex and Large text viewers. */

import { t } from "@/app/i18n/i18n";
import { tip } from "@/app/element/tip";
import { Button, CloseButton, FilterInput, IconButton, SegmentedControl } from "@/app/element/ui";
import { keyLabel } from "@/app/keybindings";
import { Show, type JSX } from "solid-js";
import { FIND_MODES, type FindMode } from "./hex/hex-find";
import type { HexFind } from "./hex/hex-find-state";
import type { LargeFind } from "./large/large-find-state";

export function ViewerFindBar(props: { find: HexFind | LargeFind; variant: "hex" | "large" }): JSX.Element {
    const f = props.find;
    const hex = props.variant === "hex";
    const hexFind = f as HexFind;
    const largeFind = f as LargeFind;
    const prefix = hex ? "hex-find" : "large-text-find";
    const closeButton = () => <CloseButton label={t("editorFind.close")} onClick={f.close} />;
    const idle = () => f.canSearch() && !f.error() && !f.status();
    const onKeyDown = (e: KeyboardEvent) => {
        if (e.key === "Enter") {
            e.preventDefault();
            if (e.shiftKey) f.previous();
            else f.next();
        } else if (e.key === "Escape") {
            e.preventDefault();
            if (!hex) e.stopPropagation();
            f.close();
        }
    };
    const placeholder = () => (hex && hexFind.mode() === "hex" ? t("editorFind.placeholderBytes") : t("editorFind.placeholderText"));
    return (
        <div class={prefix} role="search" aria-label={t("editorFind.aria")}>
            <FilterInput
                class={`${prefix}-input`}
                value={f.text()}
                onInput={f.edit}
                placeholder={placeholder()}
                ariaLabel={t("editorFind.aria")}
                inputRef={f.bindInput}
                onKeyDown={onKeyDown}
                testId={hex ? "hex-find" : "large-text-find"}
            />
            <Show when={hex}>
                <SegmentedControl<FindMode>
                    density="compact"
                    ariaLabel={t("editorFind.patternKind")}
                    options={FIND_MODES.map((m) => ({ value: m.value, label: m.label }))}
                    value={hexFind.mode()}
                    onChange={hexFind.setMode}
                />
            </Show>
            <div class={`${prefix}-nav`}>
                <Show when={!hex}>
                    <Button
                        density="compact"
                        class="large-text-find-toggle"
                        pressed={largeFind.matchCase()}
                        aria-label={t("editor.find.matchCase")}
                        {...tip(t("editor.find.matchCaseTip"))}
                        onClick={largeFind.toggleCase}
                    >
                        {t("editor.find.matchCaseShort")}
                    </Button>
                    <Button
                        density="compact"
                        class="large-text-find-toggle"
                        pressed={largeFind.regex()}
                        aria-label={t("editor.find.regex")}
                        {...tip(t("editor.find.regexTip"))}
                        onClick={largeFind.toggleRegex}
                    >
                        {t("editor.find.regexShort")}
                    </Button>
                </Show>
                <IconButton
                    icon="chevron-up"
                    density="compact"
                    label={t("editorFind.previous", { key: keyLabel("shift+Enter") })}
                    disabled={!f.canSearch()}
                    onClick={f.previous}
                />
                <IconButton
                    icon="chevron-down"
                    density="compact"
                    label={t("editorFind.next", { key: keyLabel("Enter") })}
                    disabled={!f.canSearch()}
                    onClick={f.next}
                />
                {/* Nothing to say yet: the close button travels with the arrows, so a narrow strip never leaves it alone. */}
                <Show when={idle()}>{closeButton()}</Show>
            </div>
            <Show when={!idle()}>
                <div class={`${prefix}-tail`}>
                    <span
                        class={`${prefix}-status`}
                        role="status"
                        classList={{ [`${prefix}-error`]: !!f.error() }}
                        {...tip(t("editorFind.tip", { key: keyLabel("mod+f") }))}
                    >
                        <Show when={f.canSearch()} fallback={t("editorFind.noPath")}>
                            {f.error() || f.status()}
                        </Show>
                    </span>
                    {closeButton()}
                </div>
            </Show>
        </div>
    );
}
