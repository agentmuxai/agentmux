// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { atoms } from "@/app/store/global";
import { refocusNode } from "@/app/store/block-component-registry";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { tip } from "@/app/element/tip";
import { Button as UiButton, CloseButton } from "@/element/ui";
import { fireAndForget } from "@/util/util";
import clsx from "clsx";
import { createEffect, createSignal, onCleanup, onMount, Show, on } from "solid-js";
import type { JSX } from "solid-js";
import { PaletteSwatches } from "@/app/components/palette-swatches";
import { flashElement, onActivityFlash } from "@/app/notification/activity-flash";
import { isLightThemeActive } from "../block/pane-identity";
import { tabPaint, tabSample, type TabInk } from "../theme/paint";
import { currentTabInk } from "./tab-ink";
import { appliedWindowTheme } from "../store/window-appearance";
import { slotOf } from "../theme/palette";
import { ObjectService } from "../store/services";
import { makeORef, useMuxObjectValue } from "../store/mos";
import { measureTabWidth } from "./tab-measure";
import { AnchoredPopover } from "@/app/element/anchored-popover";
import "./tab.scss";
import { cleanTabName, commitTabRename, TAB_NAME_MAX, takeKeysForRename } from "./tab-rename";
import { renameRequest, requestTabRename } from "./tab-rename-request";

// The stored hex only names a slot of the shared palette, a hue or Black or White
// (theme/palette.ts), the same slots panes, agents and browser profiles use.
// Sharing them cannot recolour a pane border: the tab is drawn from theme/paint.ts,
// the one place that says what a slot paints on a window tab in each state, and
// the picker's sample is drawn from the same call.
export function windowTabToneVars(hex: string, isLightTheme: boolean, ink?: TabInk): Record<string, string> | undefined {
    const slot = slotOf(hex);
    if (!slot) return undefined;
    const p = tabPaint(slot, isLightTheme, ink);
    return {
        "--tab-bg": p.unselected,
        "--tab-bg-hover": p.unselectedHover,
        "--tab-bg-active": p.selected,
        "--tab-bg-active-hover": p.selectedHover,
        "--tab-underline": p.bar,
    };
}

// The label is drawn in the theme's own text tokens, so the fills are made readable under them: read once the
// theme's attribute is on the document.
function windowTabToneNow(hex: string | null | undefined): Record<string, string> | undefined {
    if (!hex) return undefined;
    appliedWindowTheme();
    return windowTabToneVars(hex, isLightThemeActive(), currentTabInk());
}

interface TabContextPanelProps {
    anchor: DOMRect;
    currentColor: string | null | undefined;
    onColorSelect: (hex: string | null) => void;
    onRename: () => void;
    onClose: (e?: MouseEvent) => void;
}

const TabContextPanel = (props: TabContextPanelProps): JSX.Element => (
    // AnchoredPopover places it under the tab (a fixed rect), follows chrome zoom, cuts the hole in any browser
    // pane behind it, and dismisses it on an outside press or Esc.
    <AnchoredPopover
        anchor={props.anchor}
        placement="bottom-start"
        gutter={4}
        fitHeight
        hideUntilPlaced
        overlayKeys
        shellClass="anchored-popover--menu"
        class="tab-context-panel"
        onDismiss={() => props.onClose()}
    >
        <PaletteSwatches
            label="Tab color"
            value={props.currentColor ?? null}
            noneLabel="No color"
            sample={(slot) => tabSample(slot, isLightThemeActive(), currentTabInk())}
            onSelect={(slot) => props.onColorSelect(slot ? slot.hex : null)}
        />
        <div class="tab-context-actions">
            <UiButton density="compact" icon="pen" class="tab-context-btn" onClick={() => { props.onRename(); props.onClose(); }}>
                Rename
            </UiButton>
            <CloseButton size="sm" text="Close menu" class="tab-context-btn-close" onClick={() => props.onClose()} />
        </div>
    </AnchoredPopover>
);

interface TabProps {
    id: string;
    active: boolean;
    isFirst: boolean;
    isBeforeActive: boolean;
    isDragging: boolean;
    tabWidth: number;
    isNew: boolean;
    onSelect: () => void;
    onClose: (event: MouseEvent | null) => void;
    onDragStart: (event: DragEvent) => void;
    onLoaded: () => void;
    onNaturalWidth?: (width: number) => void;
}

function Tab(props: TabProps): JSX.Element {
    const [tabData] = useMuxObjectValue<Tab>(makeORef("tab", props.id));
    const [originalName, setOriginalName] = createSignal("");
    const [isEditable, setIsEditable] = createSignal(false);
    const [showColorPicker, setShowColorPicker] = createSignal(false);
    const [colorPickerAnchor, setColorPickerAnchor] = createSignal<DOMRect | null>(null);

    let editableRef!: HTMLDivElement;
    let tabRef!: HTMLDivElement;
    let tabInnerRef!: HTMLDivElement;
    let editableTimeoutId: ReturnType<typeof setTimeout> | null = null;
    let loadedRef = false;

    const tabColor = (): string | undefined | null => tabData()?.meta?.["tab:color"] as string | undefined | null;
    const tabTone = () => windowTabToneNow(tabColor());

    createEffect(() => {
        const name = tabData()?.name;
        if (name) {
            setOriginalName(name);
        }
    });

    createEffect(() => {
        const name = tabData()?.name;
        if (name && props.onNaturalWidth) {
            props.onNaturalWidth(measureTabWidth(name));
        }
    });

    onCleanup(() => {
        if (editableTimeoutId) {
            clearTimeout(editableTimeoutId);
        }
    });

    const selectEditableText = () => {
        if (editableRef) {
            const range = document.createRange();
            const selection = window.getSelection();
            range.selectNodeContents(editableRef);
            selection.removeAllRanges();
            selection.addRange(range);
        }
    };

    // Starts renaming this tab. The one place a rename begins: a double-click, the context panel and the shortcut
    // all ask for it with `requestTabRename`, and this tab answers. The keyboard is taken back from a browser pane
    // first (tab-rename.ts says why), then the name takes the focus.
    const beginRename = async () => {
        await takeKeysForRename();
        setIsEditable(true);
        editableRef?.focus();
        editableTimeoutId = setTimeout(() => {
            selectEditableText();
        }, 0);
    };

    createEffect(
        on(renameRequest, (req) => {
            if (req?.tabId === props.id) void beginRename();
        }, { defer: true })
    );

    const handleBlur = () => {
        // Not renaming: a blur of the name is nothing to save (and nothing to refocus).
        if (!isEditable()) return;
        const newText = cleanTabName(editableRef.innerText, originalName());
        editableRef.innerText = newText;
        setIsEditable(false);
        props.onNaturalWidth?.(measureTabWidth(newText));
        fireAndForget(() => commitTabRename(props.id, newText, originalName()));
        setTimeout(() => refocusNode(null), 10);
    };

    const handleRenameInput = () => {
        if (!editableRef || !props.onNaturalWidth) return;
        const text = editableRef.innerText || originalName();
        props.onNaturalWidth(measureTabWidth(text));
    };

    const handleKeyDown = (event: KeyboardEvent) => {
        if ((event.metaKey || event.ctrlKey) && event.key === "a") {
            event.preventDefault();
            selectEditableText();
            return;
        }
        const curLen = Array.from(editableRef.innerText).length;
        if (event.key === "Enter") {
            event.preventDefault();
            event.stopPropagation();
            if (editableRef.innerText.trim() === "") {
                editableRef.innerText = originalName();
            }
            editableRef.blur();
        } else if (event.key === "Escape") {
            editableRef.innerText = originalName();
            editableRef.blur();
            event.preventDefault();
            event.stopPropagation();
        } else if (curLen >= TAB_NAME_MAX && !["Backspace", "Delete", "ArrowLeft", "ArrowRight"].includes(event.key)) {
            event.preventDefault();
            event.stopPropagation();
        }
    };

    createEffect(() => {
        if (!loadedRef) {
            props.onLoaded();
            loadedRef = true;
        }
    });

    // The width-animation effect that used to live here wrote
    // `--initial-tab-width` / `--final-tab-width` CSS vars from
    // `props.tabWidth`, which has always been 0 (dead code). The
    // companion `expand-width-and-fade-in` keyframe in tab.scss
    // ran with `forwards`, pinning every new tab's width to 0 px
    // (clamped up to `min-width: 60px`) for its entire lifetime.
    // That was the source of the "tabs don't resize when renamed"
    // bug. The new-tab fade is now opacity-only; tabs size to
    // their content via flex layout. See the analysis at
    // docs/retro/RETRO_TAB_GAPS_ARCHITECTURE_ANALYSIS_2026_04_25.md.

    // Visual twin of a tool-call tone from any pane in THIS tab, active or
    // not — docs/specs/SPEC_AGENT_ACTIVITY_TAB_FLASH_2026_09_23.md. A subtle
    // lift of the tab's own color (tab.scss); the pane's color is its pill's.
    onMount(() => {
        const unsubscribe = onActivityFlash((target) => {
            if (tabData()?.blockids?.includes(target.blockId)) flashElement(tabInnerRef, target);
        });
        onCleanup(unsubscribe);
    });

    const handleMouseDownOnClose = (event: MouseEvent) => {
        event.stopPropagation();
    };

    // Without this, a click on the close button bubbles past the button's
    // own onClick to the parent .tab div's onClick={props.onSelect} (only
    // mousedown propagation is stopped above), spuriously selecting the tab
    // that's simultaneously being closed. That races SetActiveTab against
    // CloseTab on the backend and produces a visible select/deselect flash —
    // see docs/specs/SPEC_TAB_CLOSE_BUTTON_SELECT_FLASH_2026_08_25.md.
    const handleCloseClick = (event: MouseEvent) => {
        event.stopPropagation();
        props.onClose(event);
    };

    const handleColorSelect = (hex: string | null) => {
        const oref = makeORef("tab", props.id);
        fireAndForget(async () => {
            await ObjectService.UpdateObjectMeta(oref, { "tab:color": hex } as MetaType);
        });
        // The panel stays open (a click outside, Esc or Close menu ends it): colours are tried one after another.
    };

    const handleContextMenu = (e: MouseEvent) => {
        e.preventDefault();
        e.stopPropagation();
        const rect = tabRef?.getBoundingClientRect();
        if (rect) {
            setColorPickerAnchor(rect);
            setShowColorPicker(true);
        }
    };


    return (
        <>
            <div
                ref={tabRef!}
                class={clsx("tab", {
                    active: props.active,
                    dragging: props.isDragging,
                    "before-active": props.isBeforeActive,
                    "new-tab": props.isNew,
                    "tab-colored": !!tabTone(),
                })}
                style={tabTone() as JSX.CSSProperties | undefined}
                onClick={props.onSelect}
                onContextMenu={handleContextMenu}
                data-tab-id={props.id}
                data-drag-region="false"
            >
                <div ref={tabInnerRef!} class="tab-inner">
                    <div
                        ref={editableRef!}
                        class={clsx("name", { focused: isEditable() })}
                        contentEditable={isEditable()}
                        // Only block native drag while actively renaming — text
                        // selection/caret placement over the auto-selected name
                        // must win over pragmatic-dnd's wrapper draggable="true"
                        // there (reagent P1, PR #2148). Unset otherwise so the
                        // name area — the tab's largest surface — still starts
                        // a reorder drag normally.
                        draggable={isEditable() ? false : undefined}
                        onDblClick={(event) => {
                            event.stopPropagation();
                            requestTabRename(props.id);
                        }}
                        onBlur={handleBlur}
                        onKeyDown={handleKeyDown}
                        onInput={handleRenameInput}
                    >
                        {tabData()?.name}
                    </div>
                    <CloseButton
                        size="tab"
                        class="close"
                        label="Close tab"
                        tooltip={false}
                        {...tip("Close Tab")}
                        onClick={handleCloseClick}
                        onMouseDown={handleMouseDownOnClose}
                        draggable={false}
                    />
                </div>
            </div>
            <Show when={showColorPicker() && colorPickerAnchor()}>
                <TabContextPanel
                    anchor={colorPickerAnchor()}
                    currentColor={tabColor()}
                    onColorSelect={handleColorSelect}
                    onRename={() => requestTabRename(props.id)}
                    onClose={() => setShowColorPicker(false)}
                />
            </Show>
        </>
    );
}

export { Tab };
