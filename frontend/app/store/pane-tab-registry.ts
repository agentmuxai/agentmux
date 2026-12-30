// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The ONE registry of pane tab types — Pane Tab contract v1, Phase 2
 * (docs/specs/SPEC_PANE_TAB_CONTRACT_V1_2026_09_24.md §3/§4).
 *
 * Everything the host needs to know about a view type WITHOUT an instance
 * lives in its manifest: its name and aliases, label and icon, whether its
 * tabs stay mounted, and how it describes itself as a tab pill. The view →
 * ViewModel class map (`block-registry.ts`), the migration aliases
 * (`block.tsx`), the default label/icon tables (`blockutil.tsx`),
 * the keep-alive set (`pane-leaf-chrome.tsx`) and the parallel pane-tab
 * descriptor registry (`pane-tab-model.tsx`) are all derived from it.
 *
 * Pure on purpose: this module imports no view. Built-in views register in
 * `block-registry.ts`; a future user-installed widget registers the same way.
 */

import type { PaneTabDescriptor } from "@/app/element/pane-tab-model";
import type { PaneSections } from "@/app/store/pane-sections";
import type { PaneVoiceHandle } from "@/app/hook/useVoiceInput";
import type { NodeModel } from "@/layout/index";
import { createSignal, type Accessor, type JSX } from "solid-js";

/** What a view type declares instead of shared code checking its name
 *  (Pane Tab contract Phase 5, spec §2.4 #5). Every field is optional; the
 *  default is what an unlisted view type always got. */
/**
 * A part of a pane that zooms on its own (the Editor's file tree beside the document, Files' Places).
 * The pane's own level (`term:zoom`) belongs to its main part; each part here keeps a level under its
 * own meta key. Mark the part's element `data-zoom-part="<id>"` (`zoomPartAttrs`, store/zoom-parts.ts).
 */
export interface ZoomPartSpec {
    id: string;
    /** Block meta key holding this part's level. */
    metaKey: string;
    /** i18n key of the name the zoom amount shows ("File tree 130%"). */
    labelKey: string;
    /** The font size the part is drawn at (the stepper skips a step that lands on the same size). */
    baseFontSize?: number;
}

export interface PaneZoomCapability {
    baseFontSize?: number;
    /** Parts that zoom apart from the main one, which keeps `term:zoom`. */
    parts?: readonly ZoomPartSpec[];
    /** i18n key of the main part's name, shown when the pane has parts on screen. */
    mainLabelKey?: string;
}

export interface PaneTabCapabilities {
    /** Per TAB, never per pane: a `keepAlive` tab stays mounted while inactive,
     *  a `remount` tab (the default) is unmounted. */
    lifecycle?: "remount" | "keepAlive";
    /** Its view can hold typed text kept nowhere else (view/editor/unsaved-holders): a pane showing one is mounted the
     *  way that keeps more than one tab from the start, so that a first other tab does not build the view again. */
    holdsDrafts?: boolean;
    /** Its content is a native surface composited above the DOM (the browser's
     *  page): it must collapse whenever the tab isn't visible. */
    nativeSurface?: boolean;
    /** `"surface"`: an uncolored header keeps the theme's block surface (the
     *  agent pane) instead of the one fixed default header color every other
     *  pane gets. `"none"`: the view draws no header of its own (the
     *  launcher's search box is its top edge). */
    header?: "default" | "surface" | "none";
    /** A boolean setting that hides this view's CPU/memory stats badge when
     *  set to `false` (terminal: `term:showstatsbadge`). Without it the badge
     *  always shows. */
    statsBadgeSetting?: string;
    /** Where this view draws its CPU/memory readout itself, so the block frame leaves its own overlay at the
     *  pane's corner out: `"band"` is an item of the pane's top band (the agent pane); `"strip"` is a slot of
     *  its composer strip. Without it the frame draws the readout over the pane's top right corner. */
    statsBadgeIn?: "band" | "strip";
    /** The pane's color (pane-identity.ts) also paints this tab's inner
     *  active border — a terminal running an agent CLI shows that agent's color. */
    hueBorder?: boolean;
    /** Takes part in per-pane zoom (`term:zoom`, Ctrl+Scroll, the all-panes
     *  batch), scaling from `baseFontSize` (default 15) unless the block sets
     *  `term:fontsize`. */
    paneZoom?: PaneZoomCapability;
    /** Accepts typed/pasted text, so the pane menu offers Paste into it. */
    acceptsInput?: boolean;
    /** Ctrl+key combinations belong to the content (a shell), so app
     *  shortcuts that would shadow one (Ctrl+F search) stand down. */
    shellKeys?: boolean;
    /** A new block created while this one is focused starts in its
     *  `cmd:cwd`. */
    sharesCwd?: boolean;
    /** The block a split of this pane creates, instead of a copy of the
     *  pane's meta (agent: a fresh picker, the block "+" → Agent opens;
     *  editor and media: an empty pane of the same kind with the source's
     *  settings). Given the pane being split.
     *  SPEC_AGENT_PANE_SPLIT_OPENS_PICKER_2026_09_30.md,
     *  SPEC_EDITOR_MEDIA_SPLIT_OPENS_EMPTY_2026_10_10.md. */
    splitBlockDef?: (source: Block) => BlockDef;
    /** The pane runs against a connection (`meta.connection`) and its header
     *  shows the connection button (sysinfo, term). */
    connection?: boolean;
    /** The content fills the pane edge to edge — no content padding (swarm). */
    noPadding?: boolean;
}

/** What the host gives a native instance — its only way in (no raw
 *  nodeModel, MOS or RpcApi). */
export interface PaneTabHostContext {
    blockId: string;
    /** The block's meta, reactive. */
    meta: Accessor<MetaType | undefined>;
    /** Merges `patch` into the block's meta (a `null` value removes the key). */
    setMeta(patch: Record<string, unknown>): Promise<void>;
    isFocused: Accessor<boolean>;
    /** The ONE active/dormant/hidden signal (Phase 3, `usePaneTabVisibility`):
     *  a `nativeSurface` view collapses its surface whenever it isn't
     *  `"active"`. */
    visibility: Accessor<"active" | "dormant" | "windowHidden">;
    /** True while a splitter of this pane's layout is being dragged (the pane
     *  size badge is showing). A `nativeSurface` view uses it to leave the
     *  badge's corner to the DOM. Optional: hosts without a layout omit it. */
    splitterDragging?: Accessor<boolean>;
}

/** A live native tab. The host decides the header, chrome and hiding. */
export interface PaneTabInstance {
    component: (props: { ctx: PaneTabHostContext }) => JSX.Element;
    /** Live title; `placeholder: true` while it is only a stand-in. */
    liveTitle?: Accessor<{ text: string; placeholder?: boolean }>;
    /** Makes the header's title editable; called with the new name. */
    rename?(name: string): Promise<void>;
    liveFavicon?: Accessor<string>;
    /** The header's icon when it depends on state or is clickable (the
     *  editor's file-type icon); the manifest's `icon` otherwise. */
    headerIcon?: Accessor<string | IconButtonDecl>;
    headerText?: Accessor<string | HeaderElem[]>;
    headerActions?: Accessor<(IconButtonDecl | ToggleIconButtonDecl)[]>;
    contextMenu?(ctx?: unknown): ContextMenuItem[];
    /** How the body right-click menu differs from the shared pane menu: pane sections it leaves out, and its last rows
     *  (below the Pin entry). */
    menuLayout?(): { omit?: string[]; tail?: ContextMenuItem[] };
    /** True when a right-click belongs to the program in the tab (a terminal
     *  whose program asked for mouse reports), so the host skips the pane menu. */
    keepsRightClick?(e: MouseEvent): boolean;
    /** The pane menu's Copy for a view of media (an image), which has no text selection to enable the plain one; `selection` is the pane's. */
    copyMenu?(selection: string): ContextMenuItem[];
    /** Items for the header's settings menu. */
    settingsMenu?(): ContextMenuItem[];
    /** The header's background, when it follows this tab's own state (the
     *  terminal's theme). */
    background?: Accessor<MetaType>;
    /** Whether the header shows the connection button right now, for a view
     *  whose `connection` capability depends on state (a terminal running a
     *  command has none). Omitted: the capability alone decides. */
    manageConnection?: Accessor<boolean>;
    /** Voice input: the handle Ctrl+Shift+V (and the agent composer's mic)
     *  delivers transcripts to. */
    voice?(): PaneVoiceHandle;
    /** The tab's find bar (`useSearch`), for Ctrl+F / Escape. */
    search?(): SearchAtoms | undefined;
    /** Selected text, for the pane menu's Copy; omitted, the window's own
     *  selection is used. */
    selection?(): string;
    /** Paste `text` into the tab, for the pane menu's Paste
     *  (`acceptsInput` capability). */
    paste?(text: string): void;
    /** Where to portal a busy/progress indicator: the chrome's own slot, or
     *  `null` when the tab stops being the active one. */
    progressMount?(el: HTMLDivElement | null): void;
    focus?(): boolean;
    onKeyDown?(e: MuxKeyboardEvent): boolean;
    /** Fired by the host on BOTH paths when the tab becomes visible, and when
     *  it stops being visible (Phase 3b). A tab that becomes visible in a
     *  focused pane also gets `focus()`. */
    onActivate?(): void;
    onDeactivate?(): void;
    /** A widget's palette command or status item click, run in this pane
     *  (SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §6.8). */
    command?(id: string, source: "palette" | "status"): void;
    /** Runs when the host disposes the instance; its reactive root (host rule
     *  8) is disposed right after. */
    dispose?(): void;
}

export interface PaneTabManifest {
    apiVersion: 1;
    /** Load this type's code ahead of its first pane, when one is about to be opened (a pointer over
     *  its widget). Only a type whose code loads on demand has it; calling it again does nothing. */
    preload?(): void;
    /** The block's `meta.view` value. */
    view: string;
    /** Old `meta.view` values still found in persisted blocks, redirected here. */
    aliases?: string[];
    label: string;
    /**
     * The tab's title from the block's meta alone, for a view whose title is more than `label` (the
     * section a Settings pane is on, the folder Files shows). The tab strip, the header and the
     * stand-in a lazy pane shows while its code loads all read it, so a tab names itself the same
     * whether or not its view has mounted; the mounted view's live title only refines it. Return
     * undefined when the meta alone cannot say (a remote Tower's host name): the last name the tab
     * showed (`pane:label`) or `label` fills in.
     */
    title?: (meta: MetaType | undefined) => string | undefined;
    /** Font Awesome icon name. */
    icon: string;
    /** This widget type's color: a palette slot id (theme/palette.ts), the same
     *  kind of value as a pane's own "Pane Color" pick (`frame:color`). A pane
     *  with no pick and no agent color is drawn in it, unless the user set
     *  another in `pane:colors`
     *  (SPEC_WIDGET_DEFAULT_PANE_COLORS_2026_10_05.md §3.1). None: neutral. */
    defaultColor?: string;
    /** Legacy: the same as an HSL hue (0–360), read as the slot nearest it. Set
     *  by a widget package's `default_hue`; `defaultColor` wins. */
    defaultHue?: number;
    /** Set on a manifest kept only so blocks saved under an old view name still
     *  load: the view it stands in for. It takes that view's color and isn't
     *  offered as a widget of its own (Settings doesn't list it). */
    legacyOf?: string;
    /** A pane a person manages, of which one is the point: opening it brings back the one already
     *  open (an extension's `singleton`; built-in widgets say so in the widget config). */
    singleton?: boolean;
    /** Where a click looks for this pane before it opens one: this window only (the default) or every
     *  window, for a pane that holds something exclusive. */
    scope?: "window" | "app";
    capabilities?: PaneTabCapabilities;
    /** The pane's sections, when it is a row of them; the selected one is in
     *  meta under `<view>:section` (pane-sections.ts). */
    sections?: PaneSections;
    /** How a block of this view becomes a tab pill, beyond label and icon. */
    tab?: PaneTabDescriptor;
    /** What this view type contributes to the shared pane chrome while one
     *  of its tabs is the active one (Pane Tab contract Phase 4). Built once
     *  per pane, in the chrome's own reactive scope, the first time a tab of
     *  this view type is active there; `anchorBlockId` is that tab. */
    chrome?: (anchorBlockId: string, nodeModel: NodeModel) => PaneChromeModel;
    /** The instance factory. Called by the host in the instance's own
     *  reactive root (host rule 8). */
    create(ctx: PaneTabHostContext): PaneTabInstance;
}

const manifests = new Map<string, PaneTabManifest>();
const aliasToView = new Map<string, string>();
/** Bumped on every register and unregister, so `listPaneTabs()` and
 *  `getPaneTab()` are reactive. */
const [registryVersion, setRegistryVersion] = createSignal(0);

/** Registers a pane tab type. Returns its unregister function. Throws when the
 *  view or one of its aliases is already taken — a silent overwrite would let
 *  two widgets fight over the same blocks. */
export function registerPaneTab(manifest: PaneTabManifest): () => void {
    // Checked at runtime too: a widget's manifest is plain JS.
    if (typeof manifest.create !== "function") {
        throw new Error(`pane tab "${manifest.view}" needs create(ctx)`);
    }
    const names = [manifest.view, ...(manifest.aliases ?? [])];
    for (const name of names) {
        if (manifests.has(name) || aliasToView.has(name)) {
            throw new Error(`pane tab "${name}" is already registered`);
        }
    }
    manifests.set(manifest.view, manifest);
    for (const alias of manifest.aliases ?? []) aliasToView.set(alias, manifest.view);
    setRegistryVersion((v) => v + 1);
    return () => {
        if (manifests.get(manifest.view) !== manifest) return;
        manifests.delete(manifest.view);
        for (const alias of manifest.aliases ?? []) {
            if (aliasToView.get(alias) === manifest.view) aliasToView.delete(alias);
        }
        setRegistryVersion((v) => v + 1);
    };
}

/** Every registered pane tab type, in registration order. Reactive: a widget
 *  registered later (widget-loader.ts) shows up. */
export function listPaneTabs(): PaneTabManifest[] {
    registryVersion();
    return [...manifests.values()];
}

/** The canonical view for a `meta.view` value: an alias maps to its view,
 *  anything else is returned unchanged. */
export function resolvePaneTabView(view: string): string {
    return aliasToView.get(view) ?? view;
}

/** Reactive: a lookup made before a widget registers (widget-loader.ts loads
 *  them late) runs again when it does. */
export function getPaneTab(view: string | null | undefined): PaneTabManifest | undefined {
    registryVersion();
    if (!view) return undefined;
    return manifests.get(resolvePaneTabView(view));
}

export function isKeepAliveView(view: string | null | undefined): boolean {
    return getPaneTab(view)?.capabilities?.lifecycle === "keepAlive";
}

/** One declared capability of a view type (`undefined` when it doesn't
 *  declare it, or isn't registered). */
export function paneTabCapability<K extends keyof PaneTabCapabilities>(
    view: string | null | undefined,
    key: K
): PaneTabCapabilities[K] | undefined {
    return getPaneTab(view)?.capabilities?.[key];
}

export function paneTabLabelFor(view: string | null | undefined): string {
    if (!view) return "(No View)";
    return getPaneTab(view)?.label ?? view;
}

export function paneTabIconFor(view: string | null | undefined): string {
    return getPaneTab(view)?.icon ?? "square";
}
