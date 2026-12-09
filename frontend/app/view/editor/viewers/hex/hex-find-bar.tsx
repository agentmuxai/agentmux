// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The hex viewer's find strip: a pattern, its mode, next and previous, and what the search found. */

import { tip } from "@/app/element/tip";
import { CloseButton, FilterInput, IconButton, SegmentedControl } from "@/app/element/ui";
import { keyLabel } from "@/app/keybindings";
import { Show, type JSX } from "solid-js";
import { FIND_MODES, type FindMode } from "./hex-find";
import type { HexFind } from "./hex-find-state";
import { t } from "@/app/i18n/i18n";

export function HexFindBar(props: { find: HexFind }): JSX.Element {
    const f = props.find;
    const closeButton = () => <CloseButton label={t("editorFind.close")} onClick={f.close} />;
    const idle = () => f.canSearch() && !f.error() && !f.status();
    const onKeyDown = (e: KeyboardEvent) => {
        if (e.key === "Enter") {
            e.preventDefault();
            if (e.shiftKey) f.previous();
            else f.next();
        } else if (e.key === "Escape") {
            e.preventDefault();
            f.close();
        }
    };
    return (
        <div class="hex-find" role="search" aria-label={t("editorFind.aria")}>
            <FilterInput
                class="hex-find-input"
                value={f.text()}
                onInput={f.edit}
                placeholder={f.mode() === "hex" ? t("editorFind.placeholderBytes") : t("editorFind.placeholderText")}
                ariaLabel={t("editorFind.aria")}
                inputRef={f.bindInput}
                onKeyDown={onKeyDown}
                testId="hex-find"
            />
            <SegmentedControl<FindMode>
                density="compact"
                ariaLabel={t("editorFind.patternKind")}
                options={FIND_MODES.map((m) => ({ value: m.value, label: m.label }))}
                value={f.mode()}
                onChange={f.setMode}
            />
            <div class="hex-find-nav">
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
                <div class="hex-find-tail">
                    <span
                        class="hex-find-status"
                        role="status"
                        classList={{ "hex-find-error": !!f.error() }}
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
