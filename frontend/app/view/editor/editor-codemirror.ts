// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createMemo, on, onCleanup, onMount, untrack, type Accessor } from "solid-js";
import { EditorView, basicSetup } from "codemirror";
import { Compartment, EditorState, type Extension } from "@codemirror/state";
import { keymap } from "@codemirror/view";
import { search } from "@codemirror/search";
import { lintGutter } from "@codemirror/lint";
import { focusManager } from "@/app/store/focusManager";
import { codeMirrorKeys } from "@/app/keybindings";
import { keybindingsVersion } from "@/app/keybindings/registry";
import { noteResolved } from "@/app/keybindings/app-api";
import type { CmHandle } from "./editor-cm-handle";
import { EDITOR_STATE_FIELDS, provideEditorStates, takeMovedEditorState } from "./editor-doc-tabs";
import { userIsTypingElsewhereIn } from "./editor-focus-guard";
import { LspSession } from "./editor-lsp-session";
import type { EditorViewModel } from "./editor-model";
import { editorTheme, isLightPolarity } from "./editor-theme";
import { cursorAtLine } from "./open-at-line";
import { isLightTheme } from "@/app/menu/base-menus";

// ── Language loader ─────────────────────────────────────────────────────────
// Lazy-load language extensions to keep initial bundle small.

async function loadLanguage(lang: string): Promise<Extension | null> {
    try {
        switch (lang) {
            case "typescript":
            case "javascript": {
                const { javascript } = await import("@codemirror/lang-javascript");
                return javascript({ typescript: lang === "typescript", jsx: true });
            }
            case "python": {
                const { python } = await import("@codemirror/lang-python");
                return python();
            }
            case "rust": {
                const { rust } = await import("@codemirror/lang-rust");
                return rust();
            }
            case "html": {
                const { html } = await import("@codemirror/lang-html");
                return html();
            }
            case "css": {
                const { css } = await import("@codemirror/lang-css");
                return css();
            }
            case "json": {
                const { json } = await import("@codemirror/lang-json");
                return json();
            }
            case "markdown": {
                const { markdown } = await import("@codemirror/lang-markdown");
                return markdown();
            }
            default:
                return null;
        }
    } catch {
        return null;
    }
}

interface CodeMirrorDeps {
    model: EditorViewModel;
    cm: CmHandle;
    root: () => HTMLDivElement | undefined;
    container: Accessor<HTMLDivElement | undefined>;
    /** Keeps the markdown preview in step with the CodeMirror document. */
    setLiveDoc: (text: string) => void;
    runEditorCommand: (command: string) => boolean;
}

/**
 * CodeMirror for one Editor pane: building and rebuilding the view, keeping each tab's
 * state across switches, and following live changes to word wrap, the theme and the
 * save keys. The view itself is `cm.view`, shared with the pane's commands.
 */
export class CodeMirrorSession {
    readonly lintCompartment = new Compartment();
    /** Word wrap is a pane-wide setting, not per tab: a stale per-tab snapshot must not bring back an old value. */
    private readonly wordWrapCompartment = new Compartment();
    /** The Save keys come from the shortcut table and follow live changes to the user's keybindings. */
    private readonly saveKeysCompartment = new Compartment();
    /** CodeMirror's light/dark base styles follow the app theme's polarity, which can change while tabs are open. */
    private readonly themeCompartment = new Compartment();
    /** A tab's language can change under its live state: a rename with another extension swaps it in place. */
    private readonly languageCompartment = new Compartment();
    /** The language each tab's state was last given. */
    private readonly builtLanguage = new Map<string, string>();
    readonly lsp: LspSession;
    /** Per-tab CodeMirror state: cursor, selection, scroll and undo history across tab switches. */
    private readonly cmStates = new Map<string, EditorState>();
    private activeTabIdForCm: string | null = null;
    /** The file the view was last built, restored or renamed for: a preview tab keeps its id when it moves on to another. */
    private shownPath: string | undefined;
    /** Guards `setup` against concurrent calls (see there). */
    private setupGeneration = 0;
    /**
     * The viewer in front, as a memo: `activeViewer()` reads the whole tab object, so read directly
     * in the tab-change effect it re-ran on the first edit's dirty flip and rebuilt the view from
     * disk, losing the edit (#3260, #5016). A memo only passes on a change of the viewer itself.
     */
    private readonly viewer: Accessor<string>;

    constructor(private readonly d: CodeMirrorDeps) {
        this.lsp = new LspSession(d.model, d.cm, this.lintCompartment);
        this.viewer = createMemo(() => d.model.activeViewer());
    }

    private themeExtension(): Extension {
        return editorTheme(isLightPolarity());
    }

    /**
     * Resyncs the theme when the app theme's light/dark side flips, once the theme has settled after its paint (never
     * in the click that asked for it: SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.4). `surfaceTheme` is the pane's
     * visibility-gated accessor, so a hidden editor does not re-theme on the settle and does so when shown (§4.5).
     */
    watchPolarity(surfaceTheme: Accessor<string>): void {
        // The document's marker is already right when the session is built; the settled theme below is what moves it.
        let light = isLightPolarity();
        createEffect(
            on(
                surfaceTheme,
                (theme) => {
                    const next = isLightTheme(theme);
                    if (next === light) return;
                    light = next;
                    this.d.cm.view?.dispatch({ effects: this.themeCompartment.reconfigure(this.themeExtension()) });
                },
                { defer: true }
            )
        );
    }

    /** A tab moving to another Editor takes its state from here: the live one for the tab in front, the saved one for the rest. */
    provideStates(): void {
        const { model, cm } = this.d;
        onCleanup(provideEditorStates(model, (tabId) => (tabId === this.activeTabIdForCm ? cm.view?.state : this.cmStates.get(tabId))));
    }

    /** Keys from the shortcut table (`editor:save`, `editor:saveAs`). */
    private saveKeymap(): Extension {
        const run = (command: string) => () => {
            // False when the command does not apply (Save As on a non-scratch tab), so the
            // key is not swallowed. Noted only when it applied, or PressKeys counts a key
            // that did nothing as resolved.
            const ran = this.d.runEditorCommand(command);
            if (ran) noteResolved(command, "editor");
            return ran;
        };
        return keymap.of([
            ...codeMirrorKeys("editor:save").map((key) => ({ key, run: run("editor:save") })),
            ...codeMirrorKeys("editor:saveAs").map((key) => ({ key, run: run("editor:saveAs") })),
        ]);
    }

    private wrapExtension(): Extension {
        return this.d.model.wordWrapAtom() ? [EditorView.lineWrapping] : [];
    }

    private buildExtensions(readOnly: boolean): Extension[] {
        const { model, setLiveDoc } = this.d;
        const extensions: Extension[] = [
            basicSetup,
            this.themeCompartment.of(this.themeExtension()),
            search(),
            // lintGutter installs the lint state field behind the inline diagnostic
            // underlines (LSP pushes via setDiagnostics); its gutter column is hidden in CSS.
            lintGutter(),
            this.lintCompartment.of([]),
            this.wordWrapCompartment.of(this.wrapExtension()),
            EditorView.updateListener.of((update) => {
                if (update.docChanged) {
                    const content = update.state.doc.toString();
                    model.onContentChange(content);
                    setLiveDoc(content); // keep the markdown preview in sync
                    this.lsp.scheduleChange(content);
                }
            }),
            // Ctrl+S → save; on scratch tabs triggers Save As instead.
            // Ctrl+Shift+S → Save As for scratch tabs only (Phase 1; non-scratch Save As is Phase 2).
            this.saveKeysCompartment.of(this.saveKeymap()),
        ];
        if (readOnly) {
            extensions.push(EditorState.readOnly.of(true));
        }
        return extensions;
    }

    private destroyView(): void {
        const { cm, model } = this.d;
        if (cm.view) {
            cm.view.destroy();
            cm.view = null;
            model.cmViewRef.current = null;
        }
    }

    /** The state a tab moved in from another Editor brings (its undo history and selection), if it is still the text shown. */
    private movedState(tabId: string | undefined, content: string, extensions: Extension[]): EditorState | undefined {
        // Taken only past the superseded check, so a superseded build leaves it for the next one.
        const moved = tabId ? takeMovedEditorState(this.d.model, tabId) : undefined;
        // Only when it is the text shown: a clean tab is read fresh on arrival, and its file may have changed meanwhile.
        if (moved === undefined || (moved as { doc?: unknown }).doc !== content) return undefined;
        try {
            return EditorState.fromJSON(moved, { extensions }, EDITOR_STATE_FIELDS);
        } catch {
            return undefined; // its text is still `content`
        }
    }

    /**
     * Builds or rebuilds CodeMirror. It is async and awaits `loadLanguage()` BETWEEN destroying the
     * previous view and constructing the new one, so two calls that both start before either constructs
     * would both find no view, both skip the destroy, and both append an EditorView to the same
     * container, orphaning one. The effects call it on container mount and again when loading flips,
     * ~2 ms apart, so `setupGeneration` lets only the newest call build.
     */
    async setup(content: string, language: string, readOnly: boolean): Promise<void> {
        const { model, cm, container, root, setLiveDoc } = this.d;
        const parent = container();
        if (!parent) return;
        const gen = ++this.setupGeneration;
        const tabId = untrack(model.activeIdAtom);

        this.destroyView();

        const extensions = this.buildExtensions(readOnly);

        // Load language extension
        const langExt = await loadLanguage(language);
        extensions.push(this.languageCompartment.of(langExt ?? []));

        // A later setup() started while we awaited loadLanguage(): it owns the view.
        if (gen !== this.setupGeneration) return;
        // Defensive: any view present now was constructed during our await, so drop it rather than stack another.
        this.destroyView();

        const state = this.movedState(tabId, content, extensions);
        cm.view = new EditorView({
            state: state ?? EditorState.create({ doc: content, extensions }),
            parent,
        });
        if (tabId) this.builtLanguage.set(tabId, language);
        // The extensions were built before the language loaded; the theme may have changed polarity since.
        cm.view.dispatch({ effects: this.themeCompartment.reconfigure(this.themeExtension()) });
        setLiveDoc(content); // seed preview from the freshly-built doc
        // Runs on every (re)build, not just the pane's first mount, so switching the in-pane
        // file-tab strip re-lands the caret too (SPEC_PANE_SELECT_AUTOFOCUS_2026_09_22.md §3a).
        model.cmViewRef.current = cm.view;
        // Opened at a line (pane.open's `line`): the cursor goes there once.
        const openAt = model.takeOpenAtLine(model.filePathAtom());
        if (openAt) cm.view.dispatch(cursorAtLine(cm.view.state, openAt));
        // Not while the user types in this pane's own file tree: a reload landing mid-keystroke
        // there must not yank the caret into CodeMirror (the spec's §5 constraint 1).
        if (!userIsTypingElsewhereIn(root(), document.activeElement)) {
            focusManager.claimFocusOnMount(model.blockId, () => model.giveFocus());
        }
    }

    /** Builds the first view when the pane mounts with a file already open. */
    mountInitial(): void {
        const { model, setLiveDoc } = this.d;
        onMount(() => {
            const content = model.contentAtom();
            const lang = model.languageAtom();
            const readOnly = model.readOnlyAtom();
            if (content || model.filePathAtom()) {
                setLiveDoc(content); // seed before async setup to avoid a blank preview
                void this.setup(content, lang, readOnly);
            }
        });
    }

    /** The effects that keep the view in step with the model: tab changes, word wrap, the user's keybindings. */
    useLiveEffects(): void {
        const { model, cm } = this.d;
        createEffect(() => this.onTabChange());
        this.watchRename();

        // Live-toggle word wrap (right-click menu → model.toggleWordWrap()) on
        // whichever tab is currently showing, without rebuilding CodeMirror.
        createEffect(() => {
            const wrap = model.wordWrapAtom();
            if (!cm.view) return;
            cm.view.dispatch({ effects: this.wordWrapCompartment.reconfigure(wrap ? [EditorView.lineWrapping] : []) });
        });

        // Follow live changes to the user's keybindings without rebuilding CodeMirror.
        createEffect(
            on(
                keybindingsVersion,
                () => cm.view?.dispatch({ effects: this.saveKeysCompartment.reconfigure(this.saveKeymap()) }),
                { defer: true }
            )
        );
    }

    /**
     * Rebuilds CodeMirror on tab change. Tracks activeIdAtom (not just filePathAtom) so each tab
     * gets a unique trigger; the outgoing tab's state is snapshotted into cmStates BEFORE the
     * rebuild so it can be restored on the next switch back.
     */
    private onTabChange(): void {
        const { model, cm, container } = this.d;
        const activeId = model.activeIdAtom(); // reactive: tab change
        const loading = model.loadingAtom(); // reactive: wait for content
        // Reactive on purpose (#3260): an external change to a CLEAN active tab
        // replaces the buffer and bumps _contentVersion without moving `loading`, so the content
        // itself is tracked or the pane would show stale text and a later save could overwrite the
        // change. Typing cannot re-trigger this: onContentChange() does NOT bump _contentVersion
        // (CodeMirror is the source of truth for the live buffer), and a dirty tab is never reloaded.
        model.contentAtom();
        // A tab in another viewer (an image, a video) has no CodeMirror buffer: keep the outgoing
        // text tab's state for when it comes back, and leave CodeMirror as it is, hidden.
        if (this.viewer() !== "text") {
            untrack(() => {
                if (this.activeTabIdForCm && cm.view) this.cmStates.set(this.activeTabIdForCm, cm.view.state);
                this.activeTabIdForCm = null;
            });
            return;
        }
        // container() is reactive: when the body <Show> mounts the container after content loads,
        // this effect re-runs and proceeds (fixes the first-open blank-preview race).
        if (!activeId || loading || !container()) return;

        untrack(() => this.restoreOrBuild(activeId));
    }

    private restoreOrBuild(activeId: string): void {
        const { model, cm, setLiveDoc } = this.d;
        const path = model.filePathAtom();
        const content = model.contentAtom();
        const lang = model.languageAtom();
        const readOnly = model.readOnlyAtom();

        // The body unmounts the container while a file loads. Back on the tab before it has, the view is still in the
        // old one: move it into the new one, so it keeps its caret and undo history.
        const parent = this.d.container();
        if (parent && cm.view && cm.view.dom.parentElement !== parent) parent.appendChild(cm.view.dom);

        // Another tab's file was read again, and the tab in front already shows its own text: building or
        // restoring it would lose the caret and the undo history.
        const shown = this.activeTabIdForCm === activeId && this.shownPath === path ? cm.view : null;
        if (shown?.state.doc.toString() === content) return;

        // Snapshot outgoing tab's CodeMirror state for cursor/scroll/undo preservation.
        // Skipped on first mount (no prevId).
        if (this.activeTabIdForCm && this.activeTabIdForCm !== activeId && cm.view) {
            this.cmStates.set(this.activeTabIdForCm, cm.view.state);
        }
        this.activeTabIdForCm = activeId;
        this.shownPath = path;

        // A saved state for this tab is restored via setState on the existing view (no destroy);
        // otherwise a fresh one is built. The snapshot is dropped when the tab's content was
        // reloaded underneath us (#3260): cmStates is only cleared on
        // TabClosed, so restoring a stale one would never reach setup() with the freshly-read
        // content and a later save would clobber the external change. Compare the SNAPSHOT against
        // the content, not the live view (it still holds the OUTGOING tab). The content is the tab's
        // newest text, typed or read, so this holds for a dirty tab too. Used once: from here on the
        // live view has the tab's state.
        let saved = this.cmStates.get(activeId);
        this.cmStates.delete(activeId);
        if (saved && saved.doc.toString() !== content) saved = undefined;
        if (saved && cm.view) {
            cm.view.setState(saved);
            // Resync the pane-wide settings: the restored state was snapshotted with whatever
            // wrap value was active at that time, which may be stale.
            cm.view.dispatch({
                effects: [
                    this.wordWrapCompartment.reconfigure(this.wrapExtension()),
                    this.saveKeysCompartment.reconfigure(this.saveKeymap()),
                    this.themeCompartment.reconfigure(this.themeExtension()),
                ],
            });
            setLiveDoc(saved.doc.toString()); // seed preview from restored doc
            // Opened at a line while it sat in the background (pane.open's `line`): the saved caret yields, once.
            const openAt = model.takeOpenAtLine(path);
            if (openAt) cm.view.dispatch(cursorAtLine(cm.view.state, openAt));
            // Renamed while it was in the background: its saved state has the old language.
            void this.applyLanguage(activeId, lang);
            // Re-wire LSP for the now-active file's content.
            void this.lsp.startIfSupported(path, lang, content);
            return;
        }
        setLiveDoc(content); // seed before async setup to avoid a blank preview
        void this.setup(content, lang, readOnly).then(() => {
            void this.lsp.startIfSupported(path, lang, content);
        });
    }

    /** Gives the tab in front `language` without rebuilding its view, so its undo history and selection stay. */
    private async applyLanguage(tabId: string, language: string): Promise<void> {
        if (this.builtLanguage.get(tabId) === language) return;
        const ext = await loadLanguage(language);
        const view = this.d.cm.view;
        if (!view || this.activeTabIdForCm !== tabId) return;
        this.builtLanguage.set(tabId, language);
        view.dispatch({ effects: this.languageCompartment.reconfigure(ext ?? []) });
    }

    /**
     * The file behind the tab in front was renamed: same tab, same text, another path and maybe another
     * language. Nothing is rebuilt (that would drop the undo history): the language is swapped in place, and
     * the language server closes the old document and opens the new one. A preview tab retargeted to
     * another file also keeps its id, but its content is read again, and the rebuild that follows does both.
     */
    private watchRename(): void {
        const { model, cm } = this.d;
        createEffect(
            on(
                () => [model.activeIdAtom(), model.filePathAtom(), model.languageAtom()] as const,
                ([id, path, lang], before) => {
                    if (!before || !id || before[0] !== id || before[1] === path) return;
                    const tab = untrack(model.activeTabAtom);
                    if (!cm.view || this.activeTabIdForCm !== id || !tab?.contentLoaded || untrack(model.loadingAtom)) return;
                    this.shownPath = path;
                    void this.applyLanguage(id, lang);
                    void this.lsp.startIfSupported(path, lang, cm.view.state.doc.toString());
                },
                { defer: true }
            )
        );
    }

    /** Clears a closed tab's cached state (so reopening the file starts fresh), and everything when the pane goes. */
    watchTabClose(): void {
        const { model, cm } = this.d;
        const unsubSliceEvents = model.onSliceEvent((event) => {
            if (event.type === "TabClosed") {
                this.cmStates.delete(event.tabId);
                this.builtLanguage.delete(event.tabId);
                // The tab in front left. It isn't the outgoing tab to snapshot when the next one
                // shows: a tab moved to another pane keeps its id, and a snapshot taken now would
                // come back over its newer text if it is moved back.
                if (this.activeTabIdForCm === event.tabId) this.activeTabIdForCm = null;
            }
        });

        onCleanup(() => {
            void this.lsp.teardown();
            unsubSliceEvents();
            this.cmStates.clear();
            cm.view?.destroy();
            cm.view = null;
            model.cmViewRef.current = null;
        });
    }
}
