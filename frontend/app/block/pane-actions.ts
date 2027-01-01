// Copyright 2026, Command Line Inc.
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pane context menu actions: copy, paste, split, and shared menu builder.
 * Used from both handleHeaderContextMenu (header) and onContextMenu (body) in blockframe.tsx.
 */

import { paneTabCapability } from "@/app/store/pane-tab-registry";
import { shortcutsSplitBlockDef } from "@/app/store/split-block-def";
import { getApi } from "@/app/store/global";
import { createBlockSplitHorizontally, createBlockSplitVertically } from "@/app/store/block-layout-actions";
import { readText as clipboardReadText, writeText as clipboardWriteText } from "@/util/clipboard";
import { pushNotification } from "@/app/store/flash-notifications";
import { shortcutFor } from "@/app/keybindings";
import { devModeOn } from "@/app/store/dev-mode";
import { MENU_ICON } from "@/app/util/menu-icons";
import { splitGlyph } from "./split-glyphs";
import { t } from "@/app/i18n/i18n";

/** A menu item's shortcut, from the shortcut table; undefined when it has none. */
const hint = (command: string): string | undefined => shortcutFor(command) || undefined;

/** The side of the pane the new one opens on, in the order the menu shows them. */
const SPLIT_DIRECTIONS = ["up", "down", "left", "right"] as const;
type SplitDirection = (typeof SPLIT_DIRECTIONS)[number];

// ─── Copy / Paste helpers ─────────────────────────────────────────────────────

/**
 * Get the current text selection for a pane: the tab's own
 * (`ViewModel.getSelection` — a terminal's xterm keeps its selection apart
 * from the page's, so it survives the right-click that clears the page's),
 * else the window's.
 */
function getPaneSelection(viewModel?: ViewModel): string {
    const own = viewModel?.getSelection?.();
    if (typeof own === "string") return own;
    return window.getSelection()?.toString() ?? "";
}

/**
 * Returns true if the pane accepts text input (i.e. paste makes sense) — its
 * view's `acceptsInput` capability (today: the terminal, via its PTY).
 */
function paneAcceptsInput(blockData: Block): boolean {
    return paneTabCapability(blockData.meta?.view, "acceptsInput") === true;
}

/** Say so when a menu Paste pasted nothing: an empty or unreadable clipboard must not fail silently. */
function pasteFailedNotice(message: string): void {
    pushNotification({
        id: `paste-failed-${Date.now()}`,
        icon: "clipboard",
        title: t("paneMenu.paste"),
        message,
        timestamp: new Date().toISOString(),
        type: "error",
        history: false,
    });
}

/** The pane menu's Paste: the clipboard's text into the pane, then focus it for the next keystroke. */
async function pasteFromClipboard(viewModel?: ViewModel): Promise<void> {
    try {
        const text = await clipboardReadText();
        if (!text) {
            pasteFailedNotice(t("paneMenu.pasteFailed"));
            return;
        }
        viewModel?.paste?.(text);
        // The next keystroke (usually Enter) belongs to the pane just pasted into.
        viewModel?.giveFocus?.();
    } catch (e) {
        console.error("[pane-actions] paste failed:", e);
        pasteFailedNotice(t("paneMenu.pasteError", { reason: e instanceof Error ? e.message : String(e) }));
    }
}

// ─── Split ────────────────────────────────────────────────────────────────────


/**
 * The block a split of `blockData` creates: a Shortcuts pane, whatever the pane is. Its tiles
 * start where the pane was (SPEC_SHORTCUTS_PANE_FOR_SPLITS_2026_10_28.md); the agent picker and
 * the copy of the pane it replaces are the tiles' Agent and Terminal.
 */
function splitBlockDef(blockData: Block): BlockDef {
    return shortcutsSplitBlockDef(blockData, () => ({ meta: { view: "shortcuts" } }));
}

/** Split the pane in the given direction. */
async function handleSplitPane(blockData: Block, direction: SplitDirection): Promise<void> {
    const blockDef = splitBlockDef(blockData);

    try {
        switch (direction) {
            case "left":
                await createBlockSplitHorizontally(blockDef, blockData.oid, "before");
                break;
            case "up":
                await createBlockSplitVertically(blockDef, blockData.oid, "before");
                break;
            case "down":
                await createBlockSplitVertically(blockDef, blockData.oid, "after");
                break;
            case "right":
                await createBlockSplitHorizontally(blockDef, blockData.oid, "after");
                break;
        }
    } catch (e) {
        console.error("[pane-actions] split failed:", e);
    }
}

const SPLIT_ROWS: Record<SplitDirection, { labelKey: string; icon: string }> = {
    left: { labelKey: "paneMenu.splitLeft", icon: MENU_ICON.splitRight },
    right: { labelKey: "paneMenu.splitRight", icon: MENU_ICON.splitRight },
    up: { labelKey: "paneMenu.splitUp", icon: MENU_ICON.splitDown },
    down: { labelKey: "paneMenu.splitDown", icon: MENU_ICON.splitDown },
};

/** The pane menu's one split row: a button for each side. */
function splitRow(blockData: Block): ContextMenuItem {
    return {
        label: t("paneMenu.split"),
        actions: SPLIT_DIRECTIONS.map((direction) => ({
            label: t(SPLIT_ROWS[direction].labelKey),
            icon: SPLIT_ROWS[direction].icon,
            art: splitGlyph(direction),
            shortcut: hint(`split:${direction}`),
            click: () => void handleSplitPane(blockData, direction),
        })),
    };
}

// ─── Menu builder ─────────────────────────────────────────────────────────────

/**
 * Join item groups with one separator between each pair of NON-EMPTY groups.
 * Empty groups contribute nothing (not even a separator), so callers can pass
 * conditionally-empty groups without ever producing a leading, trailing, or
 * doubled separator.
 */
export function joinMenuGroups(groups: ContextMenuItem[][]): ContextMenuItem[] {
    const menu: ContextMenuItem[] = [];
    for (const group of groups) {
        if (group.length === 0) continue;
        if (menu.length > 0) menu.push({ type: "separator" });
        menu.push(...group);
    }
    return menu;
}

/**
 * Named sections of the pane menu. A region (see context-menu-region.ts) drops
 * sections by name instead of filtering by label. `viewItems` is composed by
 * blockframe.tsx (ViewModel.getBodyContextMenuItems) ahead of these, so it is
 * honoured there rather than in buildPaneContextMenu.
 */
export type PaneMenuSection =
    | "viewItems" // viewModel.getBodyContextMenuItems()
    | "clipboard" // Copy / Paste
    | "copy" // Copy alone: the header menu leaves it out, as no text is ever selected there
    | "split" // the split row: up, down, left, right
    | "magnify" // Minimize to Header
    | "pin" // Pin to window tab / Unpin from window tab
    | "close" // Close Pane
    | "inspect"; // Inspect Element

interface PaneContextMenuOpts {
    /** "Minimize to Header": today's header chip, kept in place, where a plain minimize puts the
     *  pane's tabs into a neighbouring pane. Omit where the pane cannot minimize. */
    onMinimizeToHeader?: () => void;
    onClose: () => void;
    /** "Pin to window tab" / "Unpin from window tab" (`pin-menu.ts`), for a docked pane; omit where the pane cannot be pinned. */
    pinItems?: ContextMenuItem[];
    /** The view's own last rows (the agent's "More"). Pin rows move into a More submenu when one is present. */
    tail?: ContextMenuItem[];
    /**
     * Right-click coordinates in window-relative pixels. When supplied, the
     * menu adds an "Inspect Element" entry at the bottom that opens DevTools
     * focused on the element at those coords (CEF's
     * `show_dev_tools(..., inspect_element_at)`). Omit to suppress the entry.
     */
    inspectAt?: { x: number; y: number };
    /** Sections to leave out entirely. Separators are generated between the
     *  surviving groups, so any combination is safe. */
    omit?: ReadonlySet<PaneMenuSection>;
}

/**
 * Build the reusable pane context menu items shared between header and body right-click.
 * Pass viewModel to enable terminal-aware copy/paste.
 *
 * Layout is a list of groups joined by separators; empty groups (everything in
 * them omitted, or nothing applies) are skipped, so no combination can leave a
 * leading, trailing, or doubled separator:
 *
 *   [clipboard] ─ [split] ─ [minimize, close] ─ [inspect]
 *
 * Magnify and Dock Left / Right are not rows: they are in the control bar and on the keyboard and palette.
 */
export function buildPaneContextMenu(
    blockData: Block,
    opts: PaneContextMenuOpts,
    viewModel?: ViewModel
): ContextMenuItem[] {
    const has = (section: PaneMenuSection) => !opts.omit?.has(section);

    const clipboard: ContextMenuItem[] = [];
    if (has("clipboard") && has("copy")) {
        const selection = getPaneSelection(viewModel);
        // A view of media (an image) has its own Copy; the plain one only a text selection enables.
        const own = viewModel?.getCopyMenuItems?.(selection) ?? [];
        if (own.length > 0) {
            clipboard.push(...own);
        } else {
            // Copy — disabled when nothing is selected
            clipboard.push({
                label: t("blockFrame.copy"),
                icon: MENU_ICON.copy,
                enabled: selection.length > 0,
                click: () => {
                    if (selection) {
                        clipboardWriteText(selection).catch(console.error);
                    }
                },
            });
        }
    }
    if (has("clipboard")) {
        // Paste — only shown for input-accepting panes (terminals)
        if (paneAcceptsInput(blockData)) {
            clipboard.push({
                label: t("paneMenu.paste"),
                icon: MENU_ICON.paste,
                click: () => void pasteFromClipboard(viewModel),
            });
        }
    }

    const split: ContextMenuItem[] = has("split") ? [splitRow(blockData)] : [];

    const pin = has("pin") ? (opts.pinItems ?? []) : [];
    const hasTail = Boolean(opts.tail?.length);
    let last = hasTail ? [...opts.tail!] : [];
    const tailItem = last.at(-1);
    if (pin.length > 0 && tailItem?.submenu) {
        last = [
            ...last.slice(0, -1),
            {
                ...tailItem,
                submenu: [...pin, ...(tailItem.submenu.length > 0 ? [{ type: "separator" as const }] : []), ...tailItem.submenu],
            },
        ];
    } else if (hasTail) {
        last = [...pin, ...last];
    }
    const paneActions: ContextMenuItem[] = [
        ...(has("magnify") && opts.onMinimizeToHeader
            ? [{ label: t("paneMenu.minimizeToHeader"), icon: MENU_ICON.minimize, click: opts.onMinimizeToHeader }]
            : []),
        ...(hasTail ? [] : pin),
        ...(has("close") ? [{ label: t("paneMenu.closePane"), icon: MENU_ICON.close, sublabel: hint("pane:close"), click: opts.onClose }] : []),
    ];

    // Inspect Element — opens CEF DevTools focused on whatever was
    // under the right-click. Only appears when `inspectAt` was supplied
    // (call sites that don't capture click coords don't get the entry).
    // Shown only in dev mode (app:devmode).
    const inspect: ContextMenuItem[] =
        has("inspect") && opts.inspectAt && devModeOn()
            ? [
                  {
                      label: t("paneMenu.inspectElement"),
                      icon: MENU_ICON.inspect,
                      click: () => {
                          try {
                              getApi().inspectElementAt(opts.inspectAt!.x, opts.inspectAt!.y);
                          } catch (e) {
                              console.error("[pane-actions] inspect failed:", e);
                          }
                      },
                  },
              ]
            : [];

    return joinMenuGroups([clipboard, split, paneActions, inspect, last]);
}
