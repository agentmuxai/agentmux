// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { PaneGrip } from "@/app/element/PaneGrip";
import { blockViewToIcon, blockViewToName, ConnectionButton, getBlockHeaderIcon, Input, NumActiveConnColors } from "@/app/block/blockutil";
import { paneTabCapability, paneTabLabelFor } from "@/app/store/pane-tab-registry";
import { Button } from "@/app/element/button";
import { PaneMaximizeGlyph, PaneRestoreGlyph } from "@/app/element/pane-control-glyphs";
import { redactSecrets } from "@/app/errors/redact";
import { ChangeConnectionBlockModal } from "@/app/modals/conntypeahead";
import { connBarShows } from "@/app/store/conn-status-rules";
import { CloseButton, Tag, openMenuAt } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { devModeOn } from "@/app/store/dev-mode";
import { atoms, getConnStatusAtom, getSettingsKeyAtom, MOS, useBlockAtom } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { AnchoredPopover } from "@/app/element/anchored-popover";
import { remoteSettingsMenuItems } from "@/app/view/remotes/open-remotes";
import { BlockStatsBadge, statsBadgeShown } from "@/element/blockstats";
import { ErrorBoundary } from "@/element/errorboundary";
import { ClosingLabel } from "./closing-label";
import { paneActionMenuItems } from "./pane-action-menu";
import { minimizeToHeader, useBlockConnection, useBodyContextMenu, useHeaderFit } from "./blockframe-hooks";
import { useHeaderScrollRange } from "./header-scroll-range";
import { DeclIconButton } from "@/app/element/ui/DeclIconButton";
import { NodeModel } from "@/layout/index";
import { writeText as clipboardWriteText } from "@/util/clipboard";
import { computeBgStyleFromMeta } from "@/util/muxutil";
import { backdropSubmenuItem } from "@/app/backdrop/backdrop-menu";
import { supportsBackdrop } from "@/app/backdrop/meta";
import { PaneBackdropContext } from "@/app/backdrop/pane-fit";
import { getPaneScope, identityInPane } from "@/app/backdrop/scope";
import { useResolvedBackdrop, usePaneBackdrop } from "@/app/backdrop/usePaneBackdrop";
import * as util from "@/util/util";
import { FaviconImage } from "@/app/element/FaviconImage";
import clsx from "clsx";
import type { Accessor, JSX, Setter } from "solid-js";
import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show, untrack } from "solid-js";
import { CopyButton } from "../element/copybutton";
import { getEffectiveTitle, isUsableFocusRingColor, pickReadableTextColor } from "./autotitle";
import { BlockFrameProps } from "./blocktypes";
import { floaterPaneBlockId } from "@/app/workspace/floater-panes";
import { FloatingMaximizeButton } from "./floating-maximize";
import { canTackFloatingPane, FloatingAlwaysOnTopButton, floatingOnTopMenuItems } from "./floating-ontop";
import { FloatingRedockButton } from "./floating-redock";
import { paneIsPinned } from "@/app/store/pin-actions";
import { paneIsAlone } from "@/app/element/pane-alone";
import { pinMenuItems, pinnedMenuOmit } from "./pin-menu";
import { partitionHeaderElems } from "./header-elems";
import { buildPaneContextMenu, joinMenuGroups, type PaneMenuSection } from "./pane-actions";
import { sectionPinMenuItems } from "@/app/window/section-pins";
import { applyColorToAllPanes, setPaneColor } from "./pane-color-menu";
import { blockRoleColor, isLightThemeActive, widgetColorView, type PaneIdentityOptions } from "./pane-identity";
import { isLightTheme } from "@/app/menu/base-menus";
import { usePaneSurfaceVisibility, useSurfaceTheme } from "@/app/store/surface-theme";
import { currentWindowTheme } from "@/app/store/window-appearance";
import { tabSample } from "@/app/theme/paint";
import { currentTabInk } from "@/app/tab/tab-ink";
import { PALETTE, slotOf, type PaletteSlot } from "@/app/theme/palette";
import { PaneSizeBadge } from "./pane-size-badge";
import { TitleBar } from "./titlebar";
import { UnseenTurnsDot } from "./UnseenTurnsDot";
import { MENU_ICON } from "@/app/util/menu-icons";
import { tip } from "@/app/element/tip";
import { catchPaneErrors } from "@/app/util/pane-error-scope";

/**
 * The header background a block's own assigned color resolves to (a subtle
 * tint, pane-color-scheme.ts `headerTint`) —
 * shared by BlockFrame_Header's headerStyle and PaneChrome's inactive
 * pane-tab pills (PaneTabStrip.tsx), so a pill for a background tab reads as
 * the same color its header would show if it were active. Returns
 * undefined when the block has no color at all (no pick, no
 * agent color, and its widget type has none; pane-identity.ts) — callers
 * fall back to their own default background.
 */
export function computeBlockColorBg(
    blockMeta: Block["meta"] | undefined,
    isLightTheme: boolean,
    opts?: PaneIdentityOptions
): string | undefined {
    return blockRoleColor(blockMeta, isLightTheme, "headerTint", opts);
}

// A pane-tab pill's own colours (resting, selected, hover, bar) are `theme/paint.ts`'s `tabPaint`, the call a window
// tab uses; the pill is stronger than the header tint on purpose, so a small pill is told from a neighbouring uncoloured one
// (ANALYSIS_PANE_TAB_COLOR_COLLAPSE_2026_09_21.md).

/** This block's identity at full strength for the theme: the active-tab
 * underline. Normalised in OKLCH so it clears 3:1 against the pill and header
 * surfaces for every hue (pane-color-scheme.ts). Undefined when the block has
 * no colour of its own (callers fall back to the accent colour). */
export function computeBlockIdentityColor(
    blockMeta: Block["meta"] | undefined,
    isLightTheme: boolean
): string | undefined {
    return blockRoleColor(blockMeta, isLightTheme, "identity");
}

/** Fixed header background for every non-agent pane with no other color
 * source — see headerStyle's fallback branch. The single-identity header
 * tint (pane-color-scheme.ts `headerTint`, OKLCH L 0.27) sits at this
 * colour's lightness, so a tinted and a neutral header read as the same
 * surface; low saturation so this one reads as neutral. */
const NON_AGENT_DEFAULT_HEADER_BG = "hsl(220, 12%, 16%)";

/** Opaque background for a pane-tab pill whose block has NO color of its
 * own. Must never be transparent: the pill sits on top of the header row,
 * whose background is the ACTIVE block's color — a transparent pill shows
 * that color through, so every uncolored tab appears to take on whichever
 * tab is selected (ANALYSIS_PANE_TAB_COLOR_COLLAPSE_2026_09_21.md §7).
 * Dark theme: the same fixed color this block's own header would show
 * (NON_AGENT_DEFAULT_HEADER_BG for non-agent panes). Light theme, or an
 * agent pane (whose uncolored header has no fixed color): the theme's
 * opaque block surface. */
export function computeBlockTabPillNeutralBg(blockMeta: Block["meta"] | undefined, isLightTheme: boolean): string {
    if (!isLightTheme && paneTabCapability(blockMeta?.view, "header") !== "surface") return NON_AGENT_DEFAULT_HEADER_BG;
    return "var(--block-bg-solid-color)";
}

/**
 * Header background for a pane whose tabs do NOT agree on a single color —
 * SPEC_PANE_HEADER_TAIL_COLOR_2026_09_21.md.
 *
 * Deliberately takes no block meta. `computeBlockTabPillNeutralBg` above
 * resolves to two different concrete dark-theme colors depending on
 * `meta.view` (agent vs not), which is correct for a PILL — a pill belongs
 * to exactly one block. It is wrong for the pane header, which belongs to
 * the whole pane: feeding it the ACTIVE block's meta made the tail's color
 * change when you switched between an agent tab and a terminal tab in the
 * same mixed pane — reintroducing, in the neutral branch, the exact
 * "the tail tracks the active tab" bug the spec exists to remove
 * (reagent P1, PR #3492).
 *
 * A mixed pane has no single `view` to consult, so this hardcodes the
 * non-agent side of that split: one value per theme, for every pane.
 */
export function computeMixedPaneHeaderBg(isLightTheme: boolean): string {
    return computeNonAgentHeaderBg(isLightTheme);
}

/**
 * Header background for a non-agent pane (CPU, terminal, browser, editor…)
 * with no color of its own. Dark theme: the fixed NON_AGENT_DEFAULT_HEADER_BG.
 * Light theme: the theme's own block surface, as the uncoloured pills and the
 * mixed-pane tail already use — the dark constant there was a solid slate bar
 * across a light UI (owner report 2026-10-02, the CPU pane).
 */
export function computeNonAgentHeaderBg(isLightTheme: boolean): string {
    return isLightTheme ? "var(--block-bg-solid-color)" : NON_AGENT_DEFAULT_HEADER_BG;
}

/**
 * Build the "Color" submenu — a native submenu (`type: "submenu"`). Looks and acts exactly like the rest of the context menu:
 * expands on hover, fully clickable, consistent with every other menu. Each
 * item carries an inline color swatch in its exact hue (the context menu is a
 * DOM overlay, so `swatchColor` renders a real colored square before the label
 * — see showJsContextMenu). The current color is marked with a checkmark;
 * "Default" clears it. The 12 hues come first, then Black and White in a
 * group of their own.
 */
export function buildPaneColorSubmenu(blockData: Block, live?: () => Block | undefined): ContextMenuItem[] {
    // The pane's block as it is now: with `live`, the open menu follows a pick (it stays open); without, as it was built.
    const now = () => live?.() ?? blockData;
    // The pane's own pick: a palette slot (`frame:color`), or an older HSL
    // pick (`frame:hue`) read as the slot nearest it.
    const pickOf = (b: Block) => slotOf((b?.meta?.["frame:color"] ?? b?.meta?.["frame:hue"]) as string | number | null | undefined);
    const currentSlot = pickOf(blockData);
    // Only real agent panes have an identity color to persist into — see
    // setPaneColor's own doc comment for why "Default" never passes this.
    const agentId = blockData?.meta?.agentId as string | undefined;
    const isLight = isLightThemeActive();
    // A colour pick leaves the menu open: the person tries one colour after another.
    // The swatch is the pane's selected tab pill as it will be drawn (fill and bar, theme/paint.ts), so what is picked is what is seen.
    const ink = currentTabInk();
    const colorItem = (slot: PaletteSlot): ContextMenuItem => ({
        label: slot.name,
        swatchColor: tabSample(slot, isLight, ink).fill,
        swatchBar: tabSample(slot, isLight, ink).bar,
        checked: currentSlot?.id === slot.id,
        live: () => ({ checked: pickOf(now())?.id === slot.id }),
        keepOpen: true,
        click: () => setPaneColor(blockData.oid, slot.id, agentId),
    });
    const colorItems: ContextMenuItem[] = [
        {
            label: t("settings.terminal.theme.default"),
            checked: !currentSlot,
            live: () => ({ checked: !pickOf(now()) }),
            keepOpen: true,
            click: () => setPaneColor(blockData.oid, null),
        },
        { type: "separator" as const },
        ...PALETTE.filter((slot) => !slot.neutral).map(colorItem),
        { type: "separator" as const },
        ...PALETTE.filter((slot) => slot.neutral).map(colorItem),
    ];
    // Spec §3.7. Not on agent panes: their pick is the agent's own color, and
    // widget colors don't apply to an agent with one. In a menu that follows the pane it is always there
    // (it is off until the pane has a pick), since a pick can come while the menu is open.
    const widgetView = widgetColorView(blockData?.meta?.view);
    if ((currentSlot || live) && widgetView && !agentId) {
        colorItems.push(
            { type: "separator" as const },
            {
                label: t("blockFrame.useForAll", { name: paneTabLabelFor(widgetView) }),
                icon: MENU_ICON.paneColorAll,
                live: () => ({ enabled: !!pickOf(now()) }),
                keepOpen: true,
                click: () => {
                    const pick = pickOf(now());
                    if (pick) applyColorToAllPanes(blockData.oid, widgetView, pick.id);
                },
            }
        );
    }
    // Leading separator (not trailing): the caller may append a view-settings
    // group that also starts with a separator. A trailing separator here would
    // collide with it and render two consecutive dividers for views that
    // implement getSettingsMenuItems (sysinfo).
    // A backdrop is offered on the pane types whose own colours follow it. Phase 1 is the agent pane; a terminal keeps its
    // own default text colour until phase 2 gives it the backdrop's, and would be unreadable on a pale one (spec §6, §14).
    const backdropItems = supportsBackdrop(blockData?.meta?.view) ? [backdropSubmenuItem(blockData, live)] : [];
    return [
        { type: "separator" as const },
        { label: t("blockFrame.color"), icon: MENU_ICON.paneColor, type: "submenu" as const, submenu: colorItems },
        ...backdropItems,
    ];
}

function handleHeaderContextMenu(
    e: MouseEvent,
    blockData: Block,
    viewModel: ViewModel,
    onClose: () => void,
    onMinimizeToHeader?: () => void,
    extraItems: ContextMenuItem[] = []
) {
    e.preventDefault();
    e.stopPropagation();

    // The pane type's own actions first (an agent's Find and Messages, a terminal's Restart): they are not buttons in the
    // tab, so this menu is where they are (pane-action-menu.ts). Then the shared pane actions (paste, split, minimize,
    // close). No Copy: a right-click on the header never has a selection to copy.
    // A floating window's own row ("Always on Top") comes before all of them, so a short floater shows it unscrolled.
    const menu: ContextMenuItem[] = joinMenuGroups([floatingOnTopMenuItems(blockData.oid), paneActionMenuItems(viewModel, e)]);
    menu.push(...buildPaneContextMenu(
        blockData,
        {
            onClose,
            onMinimizeToHeader,
            pinItems: pinMenuItems(blockData.oid),
            inspectAt: { x: e.clientX, y: e.clientY },
            omit: new Set<PaneMenuSection>(["copy", ...pinnedMenuOmit(blockData.oid)]),
        },
        viewModel
    ));

    // Header-only: pane color submenu
    menu.push(...buildPaneColorSubmenu(blockData, () => MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockData.oid))()));

    // Header-only: a pane on a remote links to that host's row in Remotes
    menu.push(...remoteSettingsMenuItems(blockData.oid, blockData.meta?.connection));

    // Header-only: a sectioned pane pins the section it shows to the widget bar (section-pins.ts)
    const pins = sectionPinMenuItems(blockData.meta);
    if (pins.length > 0) menu.push({ type: "separator" }, ...pins);

    // Header-only: view-specific settings (font size, theme, etc.)
    const settingsItems = viewModel?.getSettingsMenuItems?.();
    if (settingsItems && settingsItems.length > 0) menu.push({ type: "separator" }, ...settingsItems);

    // Actions of the pane's tabs as a whole (merging its document tabs)
    if (extraItems.length > 0) menu.push({ type: "separator" }, ...extraItems);

    openMenuAt(menu, e);
}

/**
 * The header menu for a pane tab's pill: the same menu a pane with a single tab gets, built for
 * that tab (`blockId`), with `extraItems` for the pane's tabs as a whole. `viewModel` is that
 * tab's own, null while it is still being brought to the front.
 */
export function showPaneTabMenu(e: MouseEvent, nodeModel: NodeModel, blockId: string, viewModel: ViewModel | null, extraItems: ContextMenuItem[]) {
    const blockData = MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId))();
    if (blockData == null) return;
    handleHeaderContextMenu(e, blockData, viewModel as ViewModel, nodeModel.onClose, minimizeToHeader(nodeModel), extraItems);
}

/** Inline editable name field shown in the pane header when the viewModel provides setViewName. */
function ViewNameEditor(props: { name: string; onSave: (v: string) => void }): JSX.Element {
    const [editing, setEditing] = createSignal(false);
    const [draft, setDraft] = createSignal(props.name);

    const commit = () => {
        const v = draft().trim();
        if (v) props.onSave(v);
        setEditing(false);
    };
    const cancel = () => {
        setDraft(props.name);
        setEditing(false);
    };

    return (
        <Show
            when={editing()}
            fallback={
                <div
                    class="block-frame-view-type block-frame-view-type--editable"
                    onClick={() => {
                        setDraft(props.name);
                        setEditing(true);
                    }}
                    onDblClick={(e) => e.stopPropagation()}
                    {...tip(t("blockFrame.clickToRename"))}
                >
                    {props.name}
                </div>
            }
        >
            <input
                class="block-frame-view-type block-frame-view-type--input" aria-label={t("blockFrame.rename", { name: props.name })}
                data-raw-text-field="the pane header's inline name editor: it replaces the label in place and ends on Enter, Escape or blur, not a form field"
                value={draft()}
                onInput={(e) => setDraft(e.currentTarget.value)}
                onBlur={commit}
                onKeyDown={(e) => {
                    if (e.key === "Enter") {
                        e.preventDefault();
                        commit();
                    }
                    if (e.key === "Escape") {
                        e.preventDefault();
                        cancel();
                    }
                    e.stopPropagation();
                }}
                onDblClick={(e) => e.stopPropagation()}
                ref={(el) =>
                    setTimeout(() => {
                        el.focus();
                        el.select();
                    }, 0)
                }
            />
        </Show>
    );
}

function getViewIconElem(viewIconUnion: string | IconButtonDecl, blockData: Block): JSX.Element {
    if (viewIconUnion == null || typeof viewIconUnion === "string") {
        const viewIcon = viewIconUnion as string;
        return <div class="block-frame-view-icon">{getBlockHeaderIcon(viewIcon, blockData)}</div>;
    } else {
        // Swallow dblclick so fast clicking on a clickable view icon (e.g.
        // the editor's tree-toggle) doesn't bubble up to the header's
        // toggleMagnify handler.
        return (
            <span onDblClick={(e) => e.stopPropagation()}>
                <DeclIconButton decl={viewIconUnion} className="block-frame-view-icon" />
            </span>
        );
    }
}

function OptMinimizeButton(props: { minimized: boolean; toggleMinimize: (opts?: { chip?: boolean }) => void }): JSX.Element {
    // OS-window minimize convention (a horizontal bar), matching the sibling
    // OptMagnifyButton's window-maximize/window-restore pairing just below —
    // the previous chevron-up/chevron-down pair read as a dropdown toggle
    // rather than a minimize control.
    const decl = createMemo<IconButtonDecl>(() => ({
        elemtype: "iconbutton",
        icon: props.minimized ? <PaneRestoreGlyph /> : "regular@window-minimize",
        title: props.minimized ? t("paneControls.restore") : t("windowControls.minimize"),
        // Shift keeps today's header chip; a plain click puts the tabs in a neighbouring pane
        // (SPEC_MINIMIZE_MERGES_INTO_EXPANDED_NEIGHBOUR_2026_10_30.md decision 4).
        click: (e) => props.toggleMinimize({ chip: e?.shiftKey === true }),
    }));
    return <DeclIconButton decl={decl()} className="block-frame-minimize" />;
}

/** Maximize / Restore. A lone pane (`alone`) already fills the window, so it has no Maximize; a magnified one keeps its Restore. */
function OptMagnifyButton(props: { magnified: boolean; toggleMagnify: () => void; disabled: boolean; alone?: boolean }): JSX.Element {
    const magnifyDecl = createMemo<IconButtonDecl>(() => ({
        elemtype: "iconbutton",
        icon: props.magnified ? <PaneRestoreGlyph /> : <PaneMaximizeGlyph />,
        title: props.magnified ? t("paneControls.restore") : t("windowControls.maximize"),
        click: props.toggleMagnify,
        disabled: props.disabled,
    }));
    return (
        <Show when={!props.alone || props.magnified}>
            <DeclIconButton decl={magnifyDecl()} className="block-frame-magnify" />
        </Show>
    );
}

function EndIcons(props: {
    nodeModel: NodeModel;
    onContextMenu: (e: MouseEvent) => void;
    /** The currently active blockId, reactive — NOT `nodeModel.blockId`
     *  (frozen for this component's mount lifetime, see NodeModel.blockId's
     *  own doc comment). Every existing caller passes
     *  `() => nodeModel.blockId`, a behavior-preserving trivial wrapper; a
     *  hoisted pane-chrome caller can instead pass `nodeModel.activeBlockId`
     *  to track a switch without remounting this component. */
    blockId: Accessor<string>;
}): JSX.Element {
    const magnified = () => props.nodeModel.isMagnified();
    const minimized = () => props.nodeModel.isMinimized();
    const ephemeral = () => props.nodeModel.isEphemeral();
    const numLeafs = () => props.nodeModel.numLeafs();
    const magnifyDisabled = () => false;
    // In a torn-off floating shell the window carries a `?windowLabel=floating-…`
    // URL param (set by the host when it opens the popup). When present, the
    // magnify button becomes an OS-window maximize/restore routed to the host
    // reducer; docked panes (no such label) keep layout magnify.
    const floatingLabel = createMemo(() => {
        const label = new URLSearchParams(window.location.search).get("windowLabel") ?? "";
        return label.startsWith("floating-") ? label : null;
    });

    // A floater's window state (maximize, "always on top") is keyed on the first
    // block of its tab, whichever tab of a stacked pane is visible, so it stays put
    // when the user switches tabs (floating-pane-workspace.tsx reads the same block).
    const floatingStateBlockId = () => {
        const tabId = atoms.activeTabId();
        return (floatingLabel() && tabId ? floaterPaneBlockId(tabId) : undefined) ?? props.blockId();
    };

    const closing = () => props.nodeModel.isClosing?.() ?? false;

    return (
        <Show when={!closing()} fallback={<ClosingLabel tabs={props.nodeModel.closingTabs?.() ?? 1} />}>
            {/* No header mic on any pane. Agent panes put their mic beside the
                composer (AgentFooter.tsx); terminals had one here, removed
                because nobody speaks into a terminal. The terminal's
                voiceHandle stays for the Ctrl+Shift+V shortcut (keymodel.ts). */}

            {/* canMinimize: the last expanded pane loses its minimize button —
                the window must always keep at least one expanded pane, so
                another pane has to be restored before this one can collapse.
                Optional call: NodeModels are cached on the LayoutModel, so a
                hot-reload can pair this (new) header with a pre-canMinimize
                cached model — degrade to showing the button (the toggle's own
                countExpandedLeaves guard still enforces the policy). */}
            {/* No pin in a docked pane's control area: the operator asked for it to live in the pane's right-click menu
                (2026-12-11). "Pin to window tab" / "Unpin from window tab" is a menu row (pin-menu.ts); the keyboard
                shortcut and MuxAPI are unchanged. A floating window keeps its "Always on top" tack (below). */}

            <Show when={!ephemeral() && numLeafs() > 1 && (props.nodeModel.canMinimize?.() ?? true)}>
                <OptMinimizeButton minimized={minimized() && !magnified()} toggleMinimize={props.nodeModel.toggleMinimize} />
            </Show>

            <Show
                when={ephemeral()}
                fallback={
                    <Show
                        when={floatingLabel()}
                        fallback={
                            <>
                                {/* A pinned pane is drawn at its own place in every tab: no Maximize. */}
                                <OptMagnifyButton magnified={magnified()} toggleMagnify={props.nodeModel.toggleMagnify} disabled={magnifyDisabled()} alone={numLeafs() <= 1 || paneIsPinned(props.blockId())} />
                            </>
                        }
                    >
                        {/* "Always on top" tack, outermost of the window controls: a floater's pin
                        (SPEC_FLOATING_PANE_ALWAYS_ON_TOP_2026_09_27 §4). Docked panes have none (their pin is a menu row). */}
                        <Show when={canTackFloatingPane(floatingLabel())}>
                            <FloatingAlwaysOnTopButton label={floatingLabel()!} blockId={floatingStateBlockId()} />
                        </Show>
                        {/* Redock just left of Maximize, part of the primary window controls
                        (SPEC_FLOATING_PANE_REDOCK_BUTTON_2026_10_15,
                        SPEC_FLOATING_PANE_WINDOW_CONTROLS_REFINEMENTS_2026_10_16 §3.1). */}
                        <FloatingRedockButton />
                        <FloatingMaximizeButton label={floatingLabel()!} blockId={floatingStateBlockId()} />
                    </Show>
                }
            >
                <DeclIconButton
                    decl={{
                        elemtype: "iconbutton",
                        icon: "circle-plus",
                        title: t("blockFrame.addToLayout"),
                        click: () => {
                            props.nodeModel.addEphemeralNodeToLayout();
                        },
                    }}
                />
            </Show>
            <CloseButton size="header" class="block-frame-default-close" tooltip={false} {...tip(t("windowControls.close"))} onClick={props.nodeModel.onClose} />
        </Show>
    );
}

/**
 * A header row's own colours, for a pane with no backdrop: the identity tint (or the fixed default of a non-agent pane) and
 * the text that reads on it. `bgOverride` is the tab strip's tail colour (set only by PaneChrome).
 */
function plainHeaderStyle(meta: Block["meta"] | undefined, bgOverride: string | undefined, isLight: boolean): JSX.CSSProperties {
    const style: JSX.CSSProperties = {};
    // One rule for every color source (pane-identity.ts): an explicit
    // "Pane Color" pick (frame:hue) wins over the agent's identity color
    // (SPEC_AGENT_COLOR_2026_08_08.md's `frame:activebordercolor`), which
    // wins over the widget type's color. Whichever it is, the header gets
    // the same subtle OKLCH tint in both themes (pane-color-scheme.ts
    // `headerTint`, since 2026-10-02).
    const isLightTheme = isLight;
    // An explicit override wins over this block's own color: the row is
    // shared with the tab strip's leftover "tail", which must not track
    // whichever tab is active when the pane's tabs disagree on a color
    // (SPEC_PANE_HEADER_TAIL_COLOR_2026_09_21.md). Set only by
    // PaneChrome; every other BlockFrame consumer leaves it undefined
    // and keeps the behavior below unchanged.
    const bg = bgOverride ?? computeBlockColorBg(meta, isLightTheme);
    if (bg) {
        style["background-color"] = bg;
        style.color = pickReadableTextColor(bg) ?? undefined;
    } else if (paneTabCapability(meta?.view, "header") !== "surface") {
        // Every non-agent pane (terminal, browser, editor, preview,
        // etc.) gets ONE fixed header color instead of the default
        // near-black (--block-bg-solid-color: rgb(0,0,0)) — a single
        // constant, not per-pane-type or randomized. User request
        // 2026-09-20. Dark theme only: see computeNonAgentHeaderBg.
        const fallback = computeNonAgentHeaderBg(isLightTheme);
        style["background-color"] = fallback;
        style.color = pickReadableTextColor(fallback) ?? undefined;
    }
    return style;
}

/** A pane with a backdrop has the backdrop's surface and ink in its header: its identity colour stays on the pill and its bar,
 * not on the row (the tinted row is a pair chosen for the window's own theme, and would not match the pane). */
const BACKDROP_HEADER_STYLE: JSX.CSSProperties = { "background-color": "var(--block-bg-solid-color)", color: "var(--main-text-color)" };

/**
 * Floating content anchored to an existing DOM ref, shown while `visible`.
 * Unlike the shared `Tooltip` component (element/tooltip.tsx), which always
 * wraps its children in a NEW div to own the hover listeners itself, this
 * attaches to a ref the caller already owns — `BlockFrame_Header`'s own
 * root div carries several existing handlers/ref assignments
 * (onContextMenu, dragHandleRef, drag-region data attrs, …), and wrapping
 * it in another div just to reuse `Tooltip` would restructure a heavily-
 * tuned, comment-dense component for no real benefit. Uses the same CSS
 * classes as `Tooltip` for visual consistency —
 * see SPEC_PANE_HEADER_TEXT_HOVER_TOOLTIP_2026_09_21.md.
 *
 * It is drawn by `AnchoredPopover` (element/anchored-popover.tsx), the one floating panel of the chrome: it
 * places the tooltip under the header (through `computeMenuPosition`, the repo-wide rule for a floating surface),
 * follows chrome zoom, and cuts a hole in any native browser pane behind it, which paints above the webview's DOM.
 */
function AnchoredTooltip(props: {
    anchor: () => HTMLElement | null;
    visible: boolean;
    content: JSX.Element;
}): JSX.Element {
    return (
        <Show when={props.visible}>
            <AnchoredPopover
                anchor={props.anchor()}
                placement="bottom"
                gutter={6}
                hideUntilPlaced
                shellClass="anchored-popover--tooltip"
                class="bg-modalbg border border-border rounded-md px-2 py-1 text-xs text-foreground shadow-xl"
            >
                {props.content}
            </AnchoredPopover>
        </Show>
    );
}

/** The `tmux` chip a pane whose durable session tmux holds shows first in its header, before the
 *  pane's tabs or identity: a narrow pane then clips its tabs, not the chip (tmux support spec
 *  §4.1). A drag preview does not carry it. */
function BackendTag(props: { back?: string; preview?: boolean }): JSX.Element {
    return (
        <Show when={!props.preview && props.back === "tmux"}>
            <span class="block-frame-backend-tag">
                <Tag size="xs" title={t("paneTitle.tmuxTag")}>
                    {t("paneTitle.tmuxChip")}
                </Tag>
            </span>
        </Show>
    );
}

function BlockFrame_Header(
    props: BlockFrameProps & { changeConnModalAtom: util.SignalAtom<boolean>; error?: Error; blockId: Accessor<string>; surfaceTheme: Accessor<string> }
): JSX.Element {
    // `getMuxObjectAtom`-in-a-memo, not `useMuxObjectValue`: the latter
    // ref-counts through onCleanup tied to THIS component's mount, and never
    // re-subscribes if `props.blockId()` later points at a different oref —
    // exactly the leak a hoisted, switch-surviving chrome caller would hit.
    // `getMuxObjectAtom` has no such lifecycle coupling; calling it fresh
    // inside a memo that re-runs when blockId changes correctly re-points at
    // live data with no leak (frontend/app/store/mos.ts).
    const blockData = createMemo(() => MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", props.blockId()))());
    // A developer aid: drawn only while dev mode is on, whatever the stored value.
    const showBlockIds = () => !!getSettingsKeyAtom("blockheader:showblockids")() && devModeOn();
    // Memos, not bare top-level reads (ReAgent P1 on PR #3157). These read
    // through `props.viewModel`, which for a HOISTED header
    // (SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md) is the
    // currently-active stack member's ViewModel and therefore CHANGES on
    // every tab switch, while this component stays mounted. Read once at
    // the top level they'd snapshot whichever member was active at first
    // mount and never update. That was invisible while only AgentViewModel
    // hoisted (it never sets `manageConnection`), but TermViewModel sets it
    // to `!isCmdController()`, which genuinely differs between a
    // cmd-controller terminal and an ordinary one in the SAME stack — so
    // the connection button would show or hide based on the wrong tab.
    const preIconButton = createMemo(() => util.useAtomValueSafe(props.viewModel?.preIconButton));
    const manageConnection = createMemo(() => util.useAtomValueSafe(props.viewModel?.manageConnection));
    const dragHandleRef = props.preview ? null : props.nodeModel.dragHandleRef;

    // SPEC_PANE_HEADER_TEXT_HOVER_TOOLTIP_2026_09_21.md: the header's own
    // informational text (a terminal's command/exit-status/OSC-title, or
    // any future viewText/frame:text user) used to render inline, full
    // width. Now that PaneHeaderTabStrip's pill strip fills most of the
    // row by default, that text gets squeezed into a thin sliver against
    // the right edge — replaced with a tooltip, shown while hovering the
    // header, instead.
    const [headerHovering, setHeaderHovering] = createSignal(false);
    let headerRef: HTMLDivElement | undefined;
    useHeaderFit(() => headerRef);
    // One horizontal range (#29325, SPEC_PANE_HEADER_SCROLL_RANGE_2026_11_10.md); the window controls stay pinned.
    const headerScroll = useHeaderScrollRange(() => headerRef);
    const viewName = createMemo(() => {
        const bd = blockData();
        if (bd?.meta?.["frame:title"]) {
            return bd.meta["frame:title"];
        }
        return util.useAtomValueSafe(props.viewModel?.viewName) ?? blockViewToName(bd?.meta?.view);
    });

    const viewIconUnion = createMemo(() => {
        const bd = blockData();
        if (bd?.meta?.["frame:icon"]) return bd.meta["frame:icon"];
        return util.useAtomValueSafe(props.viewModel?.viewIcon) ?? blockViewToIcon(bd?.meta?.view);
    });

    const headerTextUnion = createMemo(() => {
        const bd = blockData();
        if (bd?.meta?.["frame:text"]) return bd.meta["frame:text"];
        return util.useAtomValueSafe(props.viewModel?.viewText);
    });

    const onContextMenu = (e: MouseEvent) => {
        // JS overlay context menu (app/host/js-context-menu.ts; no right-click menu is an OS
        // menu). Pane color is a "Pane Color" submenu inside it (see handleHeaderContextMenu /
        // buildPaneColorSubmenu): it expands on hover and is clickable.
        handleHeaderContextMenu(
            e,
            blockData(),
            props.viewModel,
            props.nodeModel.onClose,
            minimizeToHeader(props.nodeModel)
        );
    };
    const viewFaviconUrl = createMemo(() => util.useAtomValueSafe(props.viewModel?.viewFaviconUrl));
    // All the icon draws from the block. Read whole, every write to the block rebuilt the icon.
    const iconColor = createMemo(() => blockData()?.meta?.["icon:color"]);
    const viewIconElem = createMemo(() => {
        const favUrl = viewFaviconUrl();
        iconColor();
        const bd = untrack(blockData);
        // Diag for the favicon path: one line per rebuild of a browser pane's icon.
        if (paneTabCapability(bd?.meta?.view, "nativeSurface")) {
            const vmId = (props.viewModel as any)?.__diagVmId ?? "?";
            console.log(
                `[browser-pane:diag][${(bd?.oid ?? "").slice(0, 7)} vm=${vmId}] header-render favUrl=${JSON.stringify(favUrl ?? "")}`
            );
        }
        if (favUrl) {
            return (
                <div class="block-frame-view-icon">
                    <FaviconImage
                        class="browser-pane-favicon"
                        src={favUrl}
                        size={14}
                        onLoad={() =>
                            console.log(`[browser-pane:diag][${(bd?.oid ?? "").slice(0, 7)}] favicon-load ok src=${JSON.stringify(favUrl)}`)
                        }
                    />
                </div>
            );
        }
        return getViewIconElem(viewIconUnion(), bd);
    });

    // With the tab strip in place of the iconview, the view icon itself is
    // gone. Keep it only when it's a real control, not when it's just the
    // pane's identity (the pill shows that). No built-in view uses this now,
    // but the v1 pane-tab contract lets a tab's `headerIcon` be clickable,
    // and trusted widgets register through that contract
    // (SPEC_PANE_TAB_CONTRACT_V1_2026_09_24.md).
    const viewIconControlElem = createMemo<JSX.Element>(() => {
        const vi = viewIconUnion();
        if (!props.leadingTabStrip || vi == null || typeof vi === "string") return null;
        if (vi.elemtype !== "iconbutton" || vi.noAction || !vi.click) return null;
        return (
            <span onDblClick={(e) => e.stopPropagation()}>
                <DeclIconButton decl={vi} className="block-frame-view-icon-control" />
            </span>
        );
    });
    const preIconButtonElem = createMemo<JSX.Element>(() =>
        preIconButton() ? <DeclIconButton decl={preIconButton()} className="block-frame-preicon-button" /> : null
    );

    // Only *passive* header content moves into the hover tooltip; real
    // controls keep rendering inline on the row exactly as they always
    // did. See header-elems.ts for why (reagent P1 on PR #3488: the
    // terminal's "Multi Input ON" button became unclickable, because the
    // pointer has to leave the header — dismissing the tooltip — to reach
    // it, and a persistent mode warning ended up hover-gated).
    const splitHeaderElems = createMemo(() => {
        const htu = headerTextUnion();
        // A bare string is always passive.
        if (typeof htu === "string") {
            if (util.isBlank(htu)) return { inline: [] as HeaderElem[], tooltip: [] as HeaderElem[] };
            return { inline: [] as HeaderElem[], tooltip: [{ elemtype: "text", text: htu } as HeaderElem] };
        }
        if (Array.isArray(htu)) return partitionHeaderElems(htu);
        return { inline: [] as HeaderElem[], tooltip: [] as HeaderElem[] };
    });
    const inlineHeaderElems = createMemo(() => renderHeaderElements(splitHeaderElems().inline, props.preview));
    const tooltipHeaderElems = createMemo(() => {
        const htu = headerTextUnion();
        // Preserve the plain-string rendering exactly (`.block-frame-text
        // ellipsis` + the LRM mark) rather than routing it through
        // HeaderTextElem, which wraps text differently.
        if (typeof htu === "string") {
            return util.isBlank(htu) ? [] : [<div class="block-frame-text ellipsis">&lrm;{htu}</div>];
        }
        return renderHeaderElements(splitHeaderElems().tooltip, props.preview);
    });
    // True when the textelems wrapper has visible INLINE content — the
    // error indicator, or an interactive header element that stayed on the
    // row. Passive text now only renders inside AnchoredTooltip
    // (SPEC_PANE_HEADER_TEXT_HOVER_TOOLTIP_2026_09_21.md), so it must not
    // squeeze the name region. Used to conditionally apply max-width to
    // that region — see block.scss .block-frame-default-header--has-summary.
    const hasSummary = createMemo(() => props.error != null || splitHeaderElems().inline.length > 0);
    const headerBackdrop = useResolvedBackdrop(() => (supportsBackdrop(blockData()?.meta?.view) ? { backdrop: blockData()?.meta?.backdrop, bg: blockData()?.meta?.bg } : {}));
    // Header colours are inline styles painted by CSS: a visible header follows the click's chosen theme in the same
    // frame (its view icon inherits them), while a hidden pane's header waits for its show (spec §4.5).
    const surfaceVisibility = usePaneSurfaceVisibility();
    const headerTheme = createMemo(() => (surfaceVisibility() === "active" ? currentWindowTheme() : props.surfaceTheme()));
    const headerStyle = createMemo<JSX.CSSProperties>(() => (headerBackdrop() ? BACKDROP_HEADER_STYLE : plainHeaderStyle(blockData()?.meta, props.headerBgOverride, isLightTheme(headerTheme()))));

    return (
        <div
            class="block-frame-default-header"
            classList={{
                "block-frame-default-header--agent": paneTabCapability(blockData()?.meta?.view, "header") === "surface",
                "block-frame-default-header--has-summary": hasSummary(),
                "block-frame-default-header--has-tabstrip": !!props.leadingTabStrip,
            }}
            data-role="block-header"
            data-testid="block-header"
            ref={(el) => {
                if (dragHandleRef) dragHandleRef.current = el;
                headerRef = el;
            }}
            onContextMenu={onContextMenu}
            onDblClick={() => props.nodeModel.toggleMagnify()}
            onMouseEnter={() => setHeaderHovering(true)}
            onMouseLeave={() => setHeaderHovering(false)}
            style={headerStyle()}
        >
            <div
                class="block-frame-header-scroll"
                ref={headerScroll.setRange}
                classList={{ "has-more-left": headerScroll.moreLeft(), "has-more-right": headerScroll.moreRight() }}
            >
            <div class="block-frame-header-content">
            <PinnedMark blockId={props.blockId()} preview={props.preview} />{preIconButtonElem()}
            {viewIconControlElem()}
            <BackendTag back={blockData()?.meta?.["remote:backend"] as string | undefined} preview={props.preview} />
            <Show
                when={!props.leadingTabStrip}
                fallback={<div class="block-frame-default-header-tabstrip">{props.leadingTabStrip}</div>}
            >
                <div class="block-frame-default-header-iconview">
                    {viewIconElem()}
                    <Show
                        when={props.viewModel?.setViewName}
                        fallback={<div class="block-frame-view-type">{viewName()}</div>}
                    >
                        <ViewNameEditor name={viewName()} onSave={(v) => void props.viewModel.setViewName(v)} />
                    </Show>
                    <Show when={showBlockIds()}>
                        <div class="block-frame-blockid">[{props.blockId().substring(0, 8)}]</div>
                    </Show>
                </div>
            </Show>
            {/* With a tab strip, each pill carries its own tab's dot (PaneChrome). */}
            <Show when={!props.leadingTabStrip}><UnseenTurnsDot blockId={props.blockId()} /></Show>
            {/* With a tab strip, a remote terminal's pill names its remote
                (term-pane-tab.ts) instead: a chip here showed only while that
                tab was active. The picker still opens with Change connection
                (⌘⇧G), placed by the pane. */}
            <Show when={manageConnection() && !props.leadingTabStrip}>
                <ConnectionButton
                    ref={props.connBtnRef}
                    connection={blockData()?.meta?.connection}
                    changeConnModalAtom={props.changeConnModalAtom}
                />
            </Show>
            <div class="block-frame-textelems-wrapper">
                {inlineHeaderElems()}
                <Show when={props.error != null}>
                    <div
                        class="iconbutton disabled"
                        onClick={() => clipboardWriteText(props.error.message + "\n" + props.error.stack)}
                    >
                        <i
                            class="fa-solid fa-triangle-exclamation"
                            {...tip(t("blockFrame.headerError", { error: props.error.message }), { label: true })}
                        />
                    </div>
                </Show>
            </div>
            <div class="block-frame-header-spacer" aria-hidden="true" />
            </div>
            </div>
            {/* Away from the scrolling range, so an overflow box can never clip or follow it. */}
            <AnchoredTooltip
                anchor={() => headerRef ?? null}
                visible={headerHovering() && tooltipHeaderElems().length > 0}
                content={<>{tooltipHeaderElems()}</>}
            />
            <div class="block-frame-end-icons" onDblClick={(e) => e.stopPropagation()}>
                {/* The pane's grip: first of the pinned controls, so it is the one just left of the window
                    controls in every pane, to the right of the view's own buttons and their separator, and
                    it never scrolls away with the range. The header's whole-pane drag is vetoed for a
                    magnified or ephemeral pane (TileLayout.core.tsx canDrag); the grip says so. */}
                <Show when={!props.preview}>
                    <PaneGrip dragDisabled={props.nodeModel.isMagnified() || props.nodeModel.isEphemeral()} />
                </Show>
                <EndIcons
                    nodeModel={props.nodeModel}
                    onContextMenu={onContextMenu}
                    blockId={props.blockId}
                />
            </div>
        </div>
    );
}

/** The pin lives in the pane's menu only (no tack in the control area), so a pinned pane says so by a mark in its header, not a button. */
function PinnedMark(props: { blockId: string; preview?: boolean }): JSX.Element {
    return (
        <Show when={!props.preview && paneIsPinned(props.blockId)}>
            <span class="block-frame-pinned-mark" role="img" {...tip(t("pinMenu.pinned"), { label: true })}>
                <i class="fa-solid fa-thumbtack" aria-hidden="true" />
            </span>
        </Show>
    );
}

function HeaderTextElem({ elem, preview }: { elem: HeaderElem; preview: boolean }): JSX.Element {
    if (elem.elemtype == "iconbutton") {
        return <DeclIconButton decl={elem} className={clsx("block-frame-header-iconbutton", elem.className)} />;
    } else if (elem.elemtype == "toggleiconbutton") {
        return <DeclIconButton decl={elem} className={clsx("block-frame-header-iconbutton", elem.className)} />;
    } else if (elem.elemtype == "input") {
        return <Input decl={elem} className={clsx("block-frame-input", elem.className)} preview={preview} />;
    } else if (elem.elemtype == "text") {
        return (
            <div class={clsx("block-frame-text ellipsis", elem.className, { "flex-nogrow": elem.noGrow })}>
                <span
                    ref={
                        preview
                            ? undefined
                            : (el) => {
                                  if (elem.ref) (elem.ref as any).current = el;
                              }
                    }
                    onClick={(e) => elem?.onClick?.(e)}
                >
                    &lrm;{elem.text}
                </span>
            </div>
        );
    } else if (elem.elemtype == "textbutton") {
        return (
            <Button className={elem.className} onClick={(e) => elem.onClick?.(e)} title={elem.title}>
                {elem.text}
            </Button>
        );
    } else if (elem.elemtype == "div") {
        return (
            <div
                class={clsx("block-frame-div", elem.className)}
                onMouseOver={elem.onMouseOver}
                onMouseOut={elem.onMouseOut}
            >
                <For each={elem.children}>{(child, childIdx) => <HeaderTextElem elem={child} preview={preview} />}</For>
            </div>
        );
    }
    return null;
}

function renderHeaderElements(headerTextUnion: HeaderElem[], preview: boolean): JSX.Element[] {
    const headerTextElems: JSX.Element[] = [];
    for (let idx = 0; idx < headerTextUnion.length; idx++) {
        const elem = headerTextUnion[idx];
        const renderedElement = <HeaderTextElem elem={elem} preview={preview} />;
        if (renderedElement) {
            headerTextElems.push(renderedElement);
        }
    }
    return headerTextElems;
}

function ConnStatusOverlay({
    nodeModel,
    viewModel,
    changeConnModalAtom,
}: {
    nodeModel: NodeModel;
    viewModel: ViewModel;
    changeConnModalAtom: util.SignalAtom<boolean>;
}): JSX.Element {
    const [blockData] = MOS.useMuxObjectValue<Block>(MOS.makeORef("block", nodeModel.blockId));
    const connModalOpen = changeConnModalAtom();
    const connName = createMemo(() => blockData()?.meta?.connection);
    const connStatus = createMemo(() => getConnStatusAtom(connName())());
    const isLayoutMode = atoms.controlShiftDelayAtom();
    const [width, setWidth] = createSignal<number>(null);
    let overlayRef: HTMLDivElement;
    const [showError, setShowError] = createSignal(false);

    onMount(() => {
        const rszObs = new ResizeObserver((entries) => {
            for (const entry of entries) {
                setWidth(entry.contentRect.width);
            }
        });
        if (overlayRef) rszObs.observe(overlayRef);
        onCleanup(() => rszObs.disconnect());
    });

    createEffect(() => {
        const w = width();
        if (w) {
            const cs = connStatus();
            const hasError = !util.isBlank(cs?.error);
            const show = hasError && w >= 250 && cs?.status == "error";
            setShowError(show);
        }
    });

    const handleTryReconnect = () => {
        const prtn = RpcApi.ConnConnectCommand(
            TabRpcClient,
            { host: connName(), logblockid: nodeModel.blockId },
            { timeout: 60000 }
        );
        prtn.catch((e) => console.log("error reconnecting", connName(), e));
    };

    const reconClassName = createMemo(() => {
        const w = width();
        let base = "outlined grey";
        if (w && w < 350) {
            return clsx(base, "text-[12px] py-[5px] px-[6px]");
        }
        return clsx(base, "text-[11px] py-[3px] px-[7px]");
    });

    const handleCopy = async (e: MouseEvent) => {
        const errTexts = [];
        if (showError()) {
            errTexts.push(`error: ${connStatus()?.error}`);
        }
        // SPEC_ERROR_COPY_EVERYWHERE_2026_09_24.md §5 — moved to the redacted path.
        const textToCopy = redactSecrets(errTexts.join("\n"));
        await clipboardWriteText(textToCopy);
    };

    return (
        <Show when={!isLayoutMode && connBarShows(connStatus()) && !connModalOpen}>
            <div
                class="connstatus-overlay"
                ref={(el) => {
                    overlayRef = el;
                }}
            >
                <div class="connstatus-content">
                    <div class={clsx("connstatus-status-icon-wrapper", { "has-error": showError() })}>
                        <i class="fa-solid fa-triangle-exclamation"></i>
                        <div class="connstatus-status ellipsis">
                            <div class="connstatus-status-text">{t("blockFrame.disconnectedFrom", { name: connName() })}</div>
                            <Show when={showError()}>
                                <div class="connstatus-error" style={{ "overflow-y": "auto" }}>
                                    <CopyButton className="copy-button" onClick={handleCopy} title={t("blockFrame.copy")} />
                                    <div>{t("blockFrame.connError", { error: connStatus()?.error ?? "" })}</div>
                                </div>
                            </Show>
                        </div>
                    </div>
                    <div class="connstatus-actions">
                        <Button className={reconClassName()} onClick={handleTryReconnect}>
                            <Show when={width() && width() < 350} fallback={t("blockFrame.reconnect")}>
                                <i class="fa-solid fa-rotate-right"></i>
                            </Show>
                        </Button>
                    </div>
                </div>
            </div>
        </Show>
    );
}

/**
 * The vivid, border-strength color a block's OWN color resolves to. Pane-tab
 * pills (PaneChrome) use this directly, one call per pill's own block, so each
 * pill carries its own color. Nothing tab-wide may feed into it: when a
 * tab-level override tier still existed, routing pills through it collapsed
 * every pill's underline to one color (reagent P1, PR #3484). That tier is
 * gone now (SPEC_PANE_COLOR_SYSTEM_CONSOLIDATION_2026_09_20.md §3); the rule
 * that pills are strictly per-block stays.
 *
 * frame:color (a palette slot id; the older frame:hue is read the same way) is
 * an explicit user choice from the pane-header "Pane Color"
 * picker (pane-color-menu.ts's setPaneColor); frame:activebordercolor is a
 * passive default (per-agent identity color, seeded once at launch — see
 * SPEC_AGENT_COLOR_2026_08_08.md). The explicit choice must win whenever
 * it's present, or picking a hue on an agent pane would have no visible
 * effect (reagent P1, PR #2477) — hue is therefore checked FIRST. Clearing
 * the hue picker sets frame:hue to `null` (not delete), which correctly
 * falls through here (typeof null !== "number") back to the agent's
 * default color rather than to no color at all.
 */
export function computeBlockActiveBorderColor(
    blockMeta: Block["meta"] | undefined,
    isLightTheme: boolean
): string | undefined {
    // The identity at full strength in OKLCH (pane-color-scheme.ts
    // `identity`), the same colour as the active-tab underline. Since
    // 2026-10-02; before, `hsl(h, 65%, 52%)` or the raw hex, whose perceived
    // lightness ran from 0.50 (blue) to 0.84 (yellow). A value that is not a
    // hex (nothing writes one today) is passed through as before.
    const ac = blockMeta?.["frame:activebordercolor"];
    return blockRoleColor(blockMeta, isLightTheme, "identity") ?? (ac || undefined);
}

/**
 * The border color `BlockMask` (below) paints onto `.block-mask`, and hoisted
 * pane chrome paints onto its own outer selection ring (PaneChrome), so the
 * two are IDENTICAL instead of the ring hardcoding `--accent-color`. Without
 * this, a pane's `frame:activebordercolor`/`frame:hue` (agent identity color
 * seeded at launch, SPEC_AGENT_COLOR_2026_08_08.md, or an explicit "Pane
 * Color" picker choice) would never reach the outer ring that replaced
 * `.block-mask` as the visible perimeter once chrome was hoisted outside it
 * (codex P2, reagent P2, PR #3226). Returns `undefined` when nothing
 * overrides the default — callers fall back to their own default (accent
 * when focused, the dim border color otherwise) via `var(--x, <default>)`.
 *
 * Block meta only. A tab-level tier (`bg:activebordercolor` /
 * `bg:bordercolor`, left over from Wave-era tab background presets) used to
 * sit on top of this; nothing wrote those keys any more, so it was removed
 * (SPEC_PANE_COLOR_SYSTEM_CONSOLIDATION_2026_09_20.md §3).
 */
export function computeFocusRingBorderColor(
    isFocused: boolean,
    blockMeta: Block["meta"] | undefined,
    isLightTheme: boolean
): string | undefined {
    if (isFocused) {
        // This used to inline the hue/activebordercolor check itself,
        // checking activebordercolor first and returning before ever
        // reaching hue — silently reintroducing the exact bug #2477 fixed
        // (SPEC_AGENT_HEADER_COLOR_UNIFICATION_2026_09_20.md's follow-up).
        // Now shares computeBlockActiveBorderColor's already-correct
        // hue-first precedence instead of duplicating it.
        return computeBlockActiveBorderColor(blockMeta, isLightTheme);
    }
    // Same hue-first precedence, dimmed (pane-color-scheme.ts `border`). The
    // an older pane's persisted `frame:bordercolor` snapshot is
    // used only when there is no identity to derive from.
    return blockRoleColor(blockMeta, isLightTheme, "border") ?? (blockMeta?.["frame:bordercolor"] || undefined);
}

function BlockMask({ nodeModel }: { nodeModel: NodeModel }): JSX.Element {
    const surfaceTheme = useSurfaceTheme();
    const isFocused = () => nodeModel.isFocused();
    const blockNum = () => nodeModel.blockNum();
    const isLayoutMode = () => atoms.controlShiftDelayAtom();
    const showOverlayBlockNums = () => getSettingsKeyAtom("app:showoverlayblocknums")() ?? true;
    const [blockData] = MOS.useMuxObjectValue<Block>(MOS.makeORef("block", nodeModel.blockId));

    const style = createMemo<JSX.CSSProperties>(() => {
        const light = isLightTheme(surfaceTheme());
        const color = computeFocusRingBorderColor(isFocused(), blockData()?.meta, light);
        return color ? { "border-color": color } : {};
    });

    const showBlockMask = () => isLayoutMode() && showOverlayBlockNums();

    return (
        <div class={clsx("block-mask", { "show-block-mask": showBlockMask() })} style={style()}>
            <Show when={showBlockMask()}>
                <div class="block-mask-inner">
                    <div class="bignum">{blockNum()}</div>
                </div>
            </Show>
        </div>
    );
}

/** What the pane frame and the functions that serve it share. */
interface FrameState {
    props: BlockFrameProps;
    nodeModel: NodeModel;
    blockData: Accessor<Block | undefined>;
    isFocused: () => boolean;
    isAlone: () => boolean;
    isMagnified: () => boolean;
    isEphemeral: () => boolean;
    magnifiedBlockBlur: () => SettingsType["window:magnifiedblockblurprimarypx"];
    magnifiedBlockOpacity: () => SettingsType["window:magnifiedblockopacity"];
    changeConnModalAtom: util.SignalAtom<boolean>;
    connModalOpen: () => boolean;
    connBtnRef: ReturnType<typeof useConnBtnHolder>;
    noHeader: () => boolean;
    showStatsBadge: Accessor<boolean>;
    frameEl: Accessor<HTMLDivElement | undefined>;
    setFrameEl: Setter<HTMLDivElement | undefined>;
    blockAgentColor: Accessor<string | null>;
    blockIdentityColor: Accessor<string | undefined>;
    innerStyle: () => JSX.CSSProperties;
    previewElem: JSX.Element;
    headerElem: JSX.Element;
    headerElemNoView: JSX.Element;
    onBodyContextMenu: ReturnType<typeof useBodyContextMenu>;
}

// Shared per-block holder rather than a plain local: when a pane's
// header is HOISTED out of this component (pane-leaf-chrome.tsx —
// `nodeModel.paneChromeHoisted`), the header, and therefore the
// connection button whose element this captures, renders in a different
// component tree, but the ChangeConnectionBlockModal it anchors stays
// HERE. A local ref would then never be populated and the modal would
// lose its anchor. Keyed on blockId through the block-atom cache, so
// both sides resolve the same object and it's cleaned up with the block.
function useConnBtnHolder(nodeModel: NodeModel) {
    return useBlockAtom(nodeModel.blockId, "connBtnRef", () => {
        const holder: { current: HTMLDivElement | null } = { current: null };
        return () => holder;
    })();
}

// Deliberately a plain function reference, NOT eagerly invoked here —
// this used to be `util.useAtomValueSafe(props.viewModel?.noHeader)`,
// computed once as a plain boolean at this component's own (one-time)
// setup. That silently froze the header decision forever, since
// `BlockFrame_Default_Component` itself is constructed once and never
// remounts (SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md) and
// `props.viewModel`'s underlying signal doesn't change identity on a
// block.tsx ViewModel-registry ADOPTION either (same object, so the
// signal setter is a same-reference no-op) — so a value read here once
// could never update even after `paneChromeHoisted` genuinely flipped.
// Calling `noHeader()` inline at each JSX use site (in `renderFrameInner`) instead keeps
// this a normal Solid reactive read, correctly re-deriving whenever
// `paneChromeHoisted` (now a live accessor, not a snapshot — see
// `BlockNodeModel.paneChromeHoisted`'s own doc comment) changes.
//
// The HOST decides, not each view: when pane chrome is hoisted around
// this block (`nodeModel.paneChromeHoisted`), chrome draws the header,
// so this inline one must not. Every view type used to repeat that same
// one-line `noHeader` itself, and one that forgot got a double header
// (SPEC_PANE_TAB_CONTRACT_V1_2026_09_24.md §2.4, Phase 1). A view's own
// `noHeader` can still hide the header in other cases (Launcher). A
// drag-preview thumbnail (`tabcontent.tsx`'s plain `<Block preview>` with
// the raw leaf nodeModel, no chrome around it) is never tagged, so it
// keeps this header (codex P2 on #3151).
function createNoHeader(props: BlockFrameProps): () => boolean {
    const noHeader = () =>
        (props.nodeModel as { paneChromeHoisted?: () => boolean } | undefined)?.paneChromeHoisted?.() === true ||
        (props.viewModel?.noHeader?.() ?? false);
    return noHeader;
}

// Terminal-only: "term:showstatsbadge" (Settings → Terminal). Other view
// types keep the badge unconditionally, matching prior behavior — this
// setting exists specifically for the terminal pane's CPU%/mem overlay.
// Never in a drag-preview frame (`statsBadgeShown`).
function createStatsBadge(props: BlockFrameProps, blockData: Accessor<Block | undefined>): Accessor<boolean> {
    return createMemo(() => {
        const view = blockData()?.meta?.view;
        const setting = paneTabCapability(view, "statsBadgeSetting");
        const settingOn = setting == null || getSettingsKeyAtom(setting as any)() !== false;
        // A pane that draws the readout itself (the agent pane's composer strip) has none of the frame's.
        return statsBadgeShown(!!props.preview, settingOn, paneTabCapability(view, "statsBadgeIn") != null);
    });
}

function createFrameColors(props: BlockFrameProps, blockData: Accessor<Block | undefined>) {
    // The pane's gated theme: hidden frame colours follow on show, not on the settle (§4.5).
    const surfaceTheme = useSurfaceTheme();
    // Agent color for border — matches header color and
    // computeFocusRingBorderColor's precedence on agent-loaded terminals.
    // Gated by isUsableFocusRingColor: the focused ring is the selection
    // affordance, so identity colors that would render it invisible
    // (near-black / transparent / unparseable) fall back to the accent ring.
    // The header keeps the same source (see BlockFrame_Header's headerStyle).
    //
    // Explicit "Pane Color" pick (frame:hue) wins over the agent's passive
    // persisted `frame:activebordercolor` (SPEC_AGENT_COLOR_2026_08_08.md) —
    // same precedence as computeFocusRingBorderColor and headerStyle, so a
    // hue picked on a term pane actually shows up here instead of only in
    // the header (SPEC_AGENT_HEADER_COLOR_UNIFICATION_2026_09_20.md's
    // deferred consolidation). A plain terminal pane that merely has
    // AGENTMUX_AGENT_ID exported (never a real agent-launched block, so
    // never seeded with frame:activebordercolor) no longer picks up a color
    // from that alone — only real agents (or an explicit hue pick) do.
    const blockAgentColor = createMemo(() => {
        if (!props.preview && paneTabCapability(blockData()?.meta?.view, "hueBorder")) {
            const light = isLightTheme(surfaceTheme());
            const color = computeBlockActiveBorderColor(blockData()?.meta, light);
            if (isUsableFocusRingColor(color)) {
                return color;
            }
        }
        return null;
    });

    // The pane's identity color, exactly what its tab's underline shows
    // (PaneChrome's tabColors), for content that should match the tab: the
    // agent pane's working-status text. Unset when the pane has none, so
    // consumers fall back with var(--block-identity-color, <default>).
    const blockIdentityColor = createMemo(() =>
        props.preview ? undefined : computeBlockIdentityColor(blockData()?.meta, isLightTheme(surfaceTheme()))
    );
    return { blockAgentColor, blockIdentityColor };
}

function createFrameHeaders(
    props: BlockFrameProps,
    nodeModel: NodeModel,
    connBtnRef: ReturnType<typeof useConnBtnHolder>,
    changeConnModalAtom: util.SignalAtom<boolean>
) {
    // Trivial wrapper — behavior-preserving today. A hoisted pane-chrome
    // caller (PR 3) will pass nodeModel.activeBlockId instead, to track a
    // switch without this header remounting.
    const headerBlockId: Accessor<string> = () => nodeModel.blockId;
    // The pane's gated theme: a hidden window tab's header re-tints on show, not on the settle (§4.5).
    const surfaceTheme = useSurfaceTheme();
    // Each header is built under a handler that names the pane and "chrome" in the log for a throw in it.
    const headerElem = catchPaneErrors(nodeModel.blockId, "chrome", () => (
        <BlockFrame_Header
            {...props}
            connBtnRef={connBtnRef}
            changeConnModalAtom={changeConnModalAtom}
            blockId={headerBlockId}
            surfaceTheme={surfaceTheme}
        />
    ));
    const headerElemNoView = catchPaneErrors(nodeModel.blockId, "chrome", () => (
        <BlockFrame_Header
            {...props}
            connBtnRef={connBtnRef}
            changeConnModalAtom={changeConnModalAtom}
            viewModel={null}
            blockId={headerBlockId}
            surfaceTheme={surfaceTheme}
        />
    ));
    return { headerElem, headerElemNoView };
}

function createFrameState(props: BlockFrameProps): FrameState {
    const nodeModel = props.nodeModel;
    const [blockData] = MOS.useMuxObjectValue<Block>(MOS.makeORef("block", nodeModel.blockId));
    const isFocused = () => nodeModel.isFocused();
    // With only one pane in the tab, there's nothing to distinguish
    // "focused" from "unfocused" against, so the focus ring carries no
    // signal — same reasoning as the floating-pane-workspace's always-on
    // suppression (frontend/app/workspace/floating-pane-workspace.scss).
    const isAlone = () => paneIsAlone(nodeModel);
    const manageConnection = util.useAtomValueSafe(props.viewModel?.manageConnection);
    const changeConnModalAtom = useBlockAtom(nodeModel.blockId, "changeConn", () => {
        return util.createSignalAtom(false);
    }) as util.SignalAtom<boolean>;
    const connModalOpen = () => changeConnModalAtom();
    const isMagnified = () => nodeModel.isMagnified();
    const isEphemeral = () => nodeModel.isEphemeral();
    const magnifiedBlockBlurAtom = getSettingsKeyAtom("window:magnifiedblockblurprimarypx");
    const magnifiedBlockBlur = () => magnifiedBlockBlurAtom();
    const magnifiedBlockOpacityAtom = getSettingsKeyAtom("window:magnifiedblockopacity");
    const magnifiedBlockOpacity = () => magnifiedBlockOpacityAtom();
    const connBtnRef = useConnBtnHolder(nodeModel);
    const noHeader = createNoHeader(props);
    const showStatsBadge = createStatsBadge(props, blockData);
    // Captured outer-frame ref for PaneSizeBadge. Live as long as the
    // frame is mounted; cleared on unmount via the callback ref.
    // SPEC_PANE_RESIZE_DIMENSION_OVERLAY_2026_05_26.md.
    const [frameEl, setFrameEl] = createSignal<HTMLDivElement | undefined>(undefined);

    const { blockAgentColor, blockIdentityColor } = createFrameColors(props, blockData);

    useBlockConnection({ nodeModel, manageConnection, changeConnModalAtom, blockData, preview: props.preview });

    const viewIconUnion = util.useAtomValueSafe(props.viewModel?.viewIcon) ?? blockViewToIcon(blockData()?.meta?.view);
    const viewIconElem = getViewIconElem(viewIconUnion, blockData());
    // Reactive: a background with `url(...)` is computed once its parser has
    // loaded (computeBgStyleFromMeta).
    const innerStyle = (): JSX.CSSProperties =>
        props.preview ? {} : computeBgStyleFromMeta(util.useAtomValueSafe(props.viewModel?.blockBg));
    const previewElem = <div class="block-frame-preview">{viewIconElem}</div>;
    const { headerElem, headerElemNoView } = createFrameHeaders(props, nodeModel, connBtnRef, changeConnModalAtom);

    const onBodyContextMenu = useBodyContextMenu({
        nodeModel,
        viewModel: props.viewModel,
        blockData,
        preview: props.preview,
        frameEl,
    });

    return {
        props,
        nodeModel,
        blockData,
        isFocused,
        isAlone,
        isMagnified,
        isEphemeral,
        magnifiedBlockBlur,
        magnifiedBlockOpacity,
        changeConnModalAtom,
        connModalOpen,
        connBtnRef,
        noHeader,
        showStatsBadge,
        frameEl,
        setFrameEl,
        blockAgentColor,
        blockIdentityColor,
        innerStyle,
        previewElem,
        headerElem,
        headerElemNoView,
        onBodyContextMenu,
    };
}

function renderFrameInner(s: FrameState): JSX.Element {
    const { props, nodeModel } = s;
    return (
        <div class="block-frame-default-inner" style={s.innerStyle()}>
            {s.noHeader() || <ErrorBoundary fallback={s.headerElemNoView}>{s.headerElem}</ErrorBoundary>}
            <Show when={!props.preview && s.blockData()}>
                <TitleBar
                    blockId={nodeModel.blockId}
                    blockMeta={s.blockData()?.meta}
                    title={getEffectiveTitle(
                        s.blockData(),
                        false,
                        atoms.fullConfigAtom()?.settings?.["cmd:env"] as Record<string, string> | undefined
                    )}
                />
            </Show>
            {props.preview ? s.previewElem : props.children}
            <Show when={s.showStatsBadge()}>
                <BlockStatsBadge
                    blockId={nodeModel.blockId}
                    noHeader={s.noHeader()}
                    connection={
                        // Only a terminal's badge measures a remote shell;
                        // other panes on a connection (Files, preview) have
                        // none and keep the local badge's behavior.
                        s.blockData()?.meta?.view === "term"
                            ? (s.blockData()?.meta?.connection as string | undefined)
                            : undefined
                    }
                />
            </Show>
        </div>
    );
}

function renderFrameOverlays(s: FrameState): JSX.Element {
    const { props, nodeModel } = s;
    return (
        <>
            <Show when={!props.preview && props.viewModel != null && s.connModalOpen()}>
                <ChangeConnectionBlockModal
                    blockId={nodeModel.blockId}
                    nodeModel={nodeModel}
                    viewModel={props.viewModel}
                    blockRef={props.blockModel?.blockRef}
                    changeConnModalOpen={s.changeConnModalAtom}
                    setChangeConnModalOpen={(v) => s.changeConnModalAtom._set(v)}
                    connBtnRef={s.connBtnRef}
                />
            </Show>
            {/* Pane size badge — bottom-left WxH while a splitter is
                being dragged. Gated on `isSplitterDragging` (not
                `isResizing`) so a window-resize tick doesn't flash the
                badge on every pane. The Show keeps the component (and
                its ResizeObserver) mounted only during the drag, so
                idle panes do no observer work. Codex P2 rounds 1 + 2
                on PR #1057. A browser pane's native page would cover it;
                while a splitter is dragged that page stops short of the
                badge's strip (use-pane-rect-sync.ts, SIZE_BADGE_STRIP_CSS).
                SPEC_PANE_RESIZE_DIMENSION_OVERLAY_2026_05_26.md. */}
            <Show when={!props.preview && nodeModel.isSplitterDragging()}>
                <PaneSizeBadge target={s.frameEl} blockId={nodeModel.blockId} />
            </Show>
            {/* BlockMask is last in DOM so it paints above all block content,
                including hardware-accelerated WebGL surfaces */}
            <BlockMask nodeModel={nodeModel} />
        </>
    );
}

function BlockFrame_Default_Component(props: BlockFrameProps): JSX.Element {
    const s = createFrameState(props);
    const nodeModel = props.nodeModel;
    // A pane's backdrop (spec SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md §7.3): its properties go on this frame, so the
    // header, the body and everything in them read the pane's colours. A pane with none sets nothing.
    // `bg` is the block's own meta only: a view model's `blockBg` can be its own theme's background (a terminal's), which
    // is not a backdrop. A drag preview is a second frame for the same block: it reads the live scope, never owns it.
    const backdrop = usePaneBackdrop(
        nodeModel.blockId,
        // A view that doesn't follow a backdrop yet (a terminal, a widget, the browser) gets none, whatever its meta says.
        () => (supportsBackdrop(s.blockData()?.meta?.view) ? { backdrop: s.blockData()?.meta?.backdrop, bg: s.blockData()?.meta?.bg } : {}),
        { owner: !props.preview }
    );
    const backdropVars = getPaneScope(nodeModel.blockId);

    return (
        <div
            class={clsx("block", "block-frame-default", "block-" + nodeModel.blockId, {
                "block-focused": s.isFocused() || props.preview,
                "block-preview": props.preview,
                "has-agent-color": !!s.blockAgentColor(),
                "pane-alone": s.isAlone(),
                ephemeral: s.isEphemeral(),
                magnified: s.isMagnified(),
            })}
            data-blockid={nodeModel.blockId}
            data-backdrop={backdropVars() ? (backdrop()?.id ?? "preview") : undefined}
            data-backdrop-scheme={backdropVars() ? backdrop()?.derived.scheme : undefined}
            onClick={props.blockModel?.onClick}
            onFocusIn={props.blockModel?.onFocusCapture}
            onContextMenu={s.onBodyContextMenu}
            ref={(el) => {
                s.setFrameEl(el);
                if (props.blockModel?.blockRef) {
                    props.blockModel.blockRef.current = el;
                }
            }}
            style={
                {
                    "--magnified-block-opacity": s.magnifiedBlockOpacity(),
                    "--magnified-block-blur": `${s.magnifiedBlockBlur()}px`,
                    "--block-agent-color": s.blockAgentColor() ?? "transparent",
                    // Inside a backdrop the identity colour is moved, in lightness only, to read on the pane's layers.
                    "--block-identity-color": backdrop() ? identityInPane(s.blockIdentityColor(), backdrop()!.derived) : s.blockIdentityColor(),
                    ...backdropVars(),
                } as JSX.CSSProperties
            }
            inert={props.preview || undefined}
        >
            <Show when={!props.preview && props.viewModel != null}>
                <ConnStatusOverlay
                    nodeModel={nodeModel}
                    viewModel={props.viewModel}
                    changeConnModalAtom={s.changeConnModalAtom}
                />
            </Show>
            <PaneBackdropContext.Provider value={backdrop}>{renderFrameInner(s)}</PaneBackdropContext.Provider>
            {renderFrameOverlays(s)}
        </div>
    );
}

function BlockFrame_Default(props: BlockFrameProps): JSX.Element {
    return <BlockFrame_Default_Component {...props} />;
}

function BlockFrame(props: BlockFrameProps): JSX.Element {
    const blockId = props.nodeModel.blockId;
    const [blockData] = MOS.useMuxObjectValue<Block>(MOS.makeORef("block", blockId));
    return (
        <Show when={blockId && blockData()}>
            <BlockFrame_Default {...props} />
        </Show>
    );
}

export { BlockFrame, BlockFrame_Header };
