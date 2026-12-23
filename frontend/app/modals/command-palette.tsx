// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Command palette modal — opened via Ctrl+P, lists all registered commands.
// Uses the canonical `element/modal` primitive, hung from the top of the window with no backdrop; the palette's
// specific chrome (search row + scroll list) lives in the panel body.

import { commandRegistry, isCommandAvailable, type CommandEntry } from "@/app/store/command-registry";
import { recentCommandIds, rememberCommand } from "@/app/store/palette-recent";
import type { ModalCloseProps } from "@/app/store/modalmodel";
import { disableGlobalKeybindings, enableGlobalKeybindings } from "@/app/store/keymodel";
import { isKeyFor } from "@/app/keybindings";
import { SearchIcon } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { setThemeScopeActive } from "@/app/store/theme-scope";
import { Modal } from "@/element/modal";
import { createCommandSearch } from "./command-palette-search";
import { destinationEntries } from "./palette-destinations";
import { usePaletteAgents } from "./palette-agents";
import { usePaletteTasks } from "./palette-tasks";
import { usePaletteVault } from "./palette-vault";
import { usePaletteHistory } from "./palette-history";
import { FILES_GROUP, usePaletteFiles } from "./palette-files";
import { peekSettingsEntries } from "./palette-settings";
import { arrangeRecent, paletteRows, paletteSegments, sortCommands, type PaletteRowModel } from "./palette-groups";
import { watchCutLabels } from "./palette-cut-labels";
import { PaletteRow } from "./palette-row";
import { afterPaint, startInstant, INSTANT_FIRST_PAINT_MS, INSTANT_WORST_FRAME_MS } from "@/perf/instant-path";
import { paletteStats } from "@/app/store/palette-stats";
import { batch, createEffect, createMemo, createSignal, createUniqueId, For, on, onCleanup, onMount, Show, type JSX } from "solid-js";
import "./command-palette.scss";

/**
 * The row a navigation key selects from row `i` (`last` is the last row), or null for any other key. Up and Down
 * wrap at the ends (R17); a page, Home and End stop there.
 */
function selectionAfterKey(key: string, i: number, last: number, page: number): number | null {
    const to = (row: number) => Math.max(0, Math.min(row, last));
    switch (key) {
        case "ArrowDown":
            return i >= last ? 0 : i + 1;
        case "ArrowUp":
            return i <= 0 ? Math.max(last, 0) : i - 1;
        case "PageDown":
            return to(i + page);
        case "PageUp":
            return to(i - page);
        case "Home":
            return 0;
        case "End":
            return to(last);
        default:
            return null;
    }
}

/** How many rows the list shows at once, for PageUp and PageDown (at least 1). Read from the layout: only for those two keys. */
function rowsPerPage(list: HTMLElement): number {
    const row = list.querySelector<HTMLElement>(".command-palette-item");
    // instant-path: allow a page key needs the row height, and only PageUp and PageDown ask
    return row && row.offsetHeight > 0 ? Math.max(1, Math.floor(list.clientHeight / row.offsetHeight) - 1) : 8;
}

/** After a key move: the selected row in view (the first row: the list's top, padding included). */
function keepRowInView(list: HTMLElement, idx: number) {
    if (idx === 0) list.scrollTop = 0;
    // instant-path: allow the selected row must be shown: the one read an arrow key makes
    else list.querySelector(".command-palette-item.selected")?.scrollIntoView?.({ block: "nearest" });
}

type KeyIntent = { kind: "close" } | { kind: "run"; forceNew: boolean } | { kind: "move"; to: number };

/** What a key does in the palette, or null when it is none of its keys. */
function keyIntent(e: KeyboardEvent, i: number, last: number, list: HTMLElement): KeyIntent | null {
    // While text is being composed (an IME) these keys belong to the composition (R19).
    if (e.isComposing || e.keyCode === 229) return null;
    // The key that opens the palette closes it (R20). The window's own keys are off while it is open.
    if (isKeyFor(e, "view:command-palette")) return { kind: "close" };
    const to = selectionAfterKey(e.key, i, last, e.key === "PageDown" || e.key === "PageUp" ? rowsPerPage(list) : 1);
    if (to != null) return { kind: "move", to };
    return e.key === "Enter" ? { kind: "run", forceNew: e.shiftKey } : null;
}

/** A typed character's budget: its rows drawn within this of the key, and no frame over the worst-frame number after it. */
const KEYSTROKE_BUDGET = { firstPaintMs: INSTANT_FIRST_PAINT_MS / 2, worstFrameMs: INSTANT_WORST_FRAME_MS };

/** A typed character, from the key to the frame that draws its rows: a line in the log only when over the budget. */
function timeKeystroke(typed: () => void): void {
    const timing = startInstant("palette", "keystroke", KEYSTROKE_BUDGET, { quiet: true, extra: () => ({ items: paletteStats.items, matches: paletteStats.matches }) });
    typed();
    timing.handlerDone();
}

/** A typed character: the new query, the first row selected and shown, and the rows built again from the first chunk. */
function applyQuery(
    value: string,
    list: HTMLElement,
    state: { setQuery: (q: string) => void; setSelectedIdx: (i: number) => void; restart: () => void }
): void {
    timeKeystroke(() => {
        batch(() => {
            state.setQuery(value);
            state.setSelectedIdx(0);
            state.restart();
        });
        list.scrollTop = 0;
    });
}

/**
 * Runs what the person picked: remembered as recently used (R29), and run after the frame that shows the palette gone.
 * The palette's close releases the page and returns the caret after that frame too, and it asked for it first, so the
 * command finds the page live and nothing has moved the caret under it.
 */
function runPicked(cmd: CommandEntry, forceNew: boolean): void {
    rememberCommand(cmd.id);
    afterPaint(() => void Promise.resolve(cmd.execute({ forceNew })));
}

/**
 * The row the highlight is on. It stays on its command when the rows change under it (an agent starts, a task is
 * filed), so Enter never runs a neighbour; a command that left the list leaves the highlight on its row. A new pick
 * (`{ row }`) starts from that row.
 */
function followSelection(picked: () => { row: number }, cmds: () => CommandEntry[]): () => number {
    let from: { row: number } | undefined;
    let held: string | undefined;
    return createMemo((at: number) => {
        const pick = picked();
        const list = cmds();
        const same = pick === from;
        from = pick;
        let row = same && held !== undefined ? list.findIndex((c) => c.id === held) : -1;
        if (row < 0) row = Math.min(same ? at : pick.row, Math.max(list.length - 1, 0));
        held = list[row]?.id;
        return row;
    }, 0);
}

/**
 * What the palette lists for `query`, and which row is selected (held to the list when it shrinks). `live` is whether
 * the palette is on screen: a kept palette, hidden, keeps the list it has and builds it again when it is shown, so the
 * agents and commands that change meanwhile cost it nothing.
 */
function usePaletteResults(query: () => string, picked: () => { row: number }, live: () => boolean) {
    // The agents AgentMux knows, listed after the commands and found by name, seat or state.
    const agents = usePaletteAgents();
    // The Kanban's tasks and the Files pane folder's files, on the same held-snapshot pattern as the agents.
    const tasks = usePaletteTasks();
    const files = usePaletteFiles(live);
    // The Vault's labels, from the list a Vault view already loaded: no rows until it has, and the
    // palette never reads the list itself (reading it would open the Vault's key).
    const vault = usePaletteVault();
    // History, the one remote source: debounced, tagged by query, and appended below whatever the
    // local lists found, so its landing never moves the selection or delays a keystroke's rows.
    const historyRows = usePaletteHistory(query, live);
    // What can run now, in browsing order. It does not read the query: a keystroke only searches this list and never
    // sorts it again. The settings entries join it as they load (palette-settings.ts starts that load at its own
    // import, so they are normally in place before the palette opens; peekSettingsEntries() is reactive, and its
    // landing rebuilds this list once, off any keystroke).
    const available = createMemo<CommandEntry[]>((prev) => {
        return !live() && prev
            ? prev
            : sortCommands(
                  [
                      ...commandRegistry.all(),
                      ...agents(),
                      ...destinationEntries(),
                      ...peekSettingsEntries(),
                      ...tasks(),
                      ...files(),
                      ...vault(),
                  ].filter(
                      (c) => !c.hidden && isCommandAvailable(c)
                  )
              );
    });
    // The search of this list: its fuzzy index is built once, the first time a typo needs it, not on every keystroke.
    const search = createMemo(() => createCommandSearch(available()));
    const arranged = createMemo((prev?: ReturnType<typeof arrangeRecent>) => {
        // Shown again: the commands run from here meanwhile lead the list (R30), so it is arranged again, hidden it is not.
        if (!live() && prev) return prev;
        const q = query().trim();
        // Browsing, unfiltered: category+label order. Ranked while actively searching: the exact command first, then
        // commands containing what was typed (category+label order among equals); fuzzy only for a typo. See
        // command-palette-search.ts. Either way the ones the person ran from here lead (R30).
        // Files join only once a query is typed: the crawl's thousands of entries would otherwise be built as
        // browsing rows (chunk by chunk, until every one is mounted) for a folder nobody asked about yet.
        const local = arrangeRecent(
            q ? search()(q) : available().filter((c) => c.category !== FILES_GROUP),
            recentCommandIds(),
            q !== "",
        );
        // History joins only under a typed query (it has no browsing presence), below the local
        // results: the rows above it keep their places, so the selection never jumps when it lands.
        const extra = q ? historyRows() : [];
        const cmds = extra.length > 0 ? [...local.cmds, ...extra] : local.cmds;
        paletteStats.items = available().length;
        paletteStats.matches = cmds.length;
        return { cmds, recent: local.recent };
    });
    const filtered = () => arranged().cmds;
    const clampedIdx = followSelection(picked, filtered);
    const rows = createMemo(() => paletteRows(filtered(), query().trim() !== "", arranged().recent));
    // A group's name has room at the right of its first row, and the shortcuts line up beside it.
    const hasGroups = createMemo(() => rows().some((r) => r.group !== undefined));
    return { filtered, clampedIdx, rows, hasGroups };
}

/** How many rows are built a time once the first ones are up: the rest follow a chunk after each frame is drawn. */
export const ROW_CHUNK = 60;

/**
 * The rows built at once, when the palette opens and at each keystroke: about what the list shows (the box is a dozen
 * rows tall, and a row or two more is built beside them), so the first frame mounts little.
 */
export const FIRST_ROWS = 24;

/**
 * The rows built so far: the first `FIRST_ROWS` at once, then a `ROW_CHUNK` more after each frame that is drawn, until the
 * list is whole. The chunks follow the paint, not the next rendering step: they would be in the first frame otherwise.
 * A keystroke starts over from the first rows (rows that stay are kept), and a key that moves the selection past the built
 * rows builds through it before it is shown.
 */
function useBuiltRows(rows: () => PaletteRowModel[]) {
    const [built, setBuilt] = createSignal(FIRST_ROWS);
    let cancel: (() => void) | undefined;
    const grow = (): void => {
        if (cancel || built() >= rows().length) return;
        cancel = afterPaint(() => {
            cancel = undefined;
            setBuilt(built() + ROW_CHUNK);
            grow();
        });
    };
    // The rows past the first ones, a chunk a frame: from the start, and again whenever the list grows past what is built
    // (an agent starts while the palette is open), not only when a character is typed.
    createEffect(on(() => rows().length, grow));
    onCleanup(() => cancel?.());
    return {
        segments: createMemo(() => paletteSegments(rows().slice(0, built()))),
        /** The list changed: build from the first rows again, and the rest after the frames that follow. */
        restart: () => {
            setBuilt(FIRST_ROWS);
            grow();
        },
        /** Row `idx` is about to be shown: it, and a chunk after it, are built. */
        buildThrough: (idx: number) => {
            if (idx >= built()) setBuilt(idx + ROW_CHUNK);
        },
    };
}

/** The listbox: the rows in their groups (each group a screen-reader group, the unnamed first one none). */
function PaletteList(props: {
    ref: (el: HTMLDivElement) => void;
    id: string;
    segments: ReturnType<typeof paletteSegments>;
    selectedIdx: number;
    groupColumn: boolean;
    optionId: (i: number) => string;
    onPick: (row: number, shift: boolean) => void;
}): JSX.Element {
    // Groups are told apart by their name and rows by their command's id (both are the same text from one keystroke to
    // the next), so a keystroke adds the rows that now match, removes the ones that no longer do and updates the rest in
    // place. Keyed by the row objects instead, every row would be torn down and built again on every keystroke.
    const groupKeys = createMemo(() => props.segments.map((s) => s.label ?? ""));
    const groupByKey = createMemo(() => new Map(props.segments.map((s) => [s.label ?? "", s])));
    const rowById = createMemo(() => new Map(props.segments.flatMap((s) => s.rows).map((r) => [r.cmd.id, r])));
    let listEl!: HTMLDivElement;
    const cutLabels = { current: null as ReturnType<typeof watchCutLabels> | null };
    onMount(() => (cutLabels.current = watchCutLabels(listEl)));
    onCleanup(() => cutLabels.current?.stop());
    // The rows changed: which labels are cut is read again after the frame that draws them.
    createEffect(() => {
        groupKeys();
        rowById();
        cutLabels.current?.schedule();
    });
    return (
        <div
            class="command-palette-list"
            ref={(el) => {
                listEl = el;
                props.ref(el);
            }}
            id={props.id}
            role="listbox"
            aria-label={t("palette.listLabel")}
        >
            <For each={groupKeys()}>
                {(key) => {
                    const rowIds = createMemo(() => groupByKey().get(key)?.rows.map((r) => r.cmd.id) ?? []);
                    return (
                        <div role={key ? "group" : undefined} aria-label={key || undefined}>
                            <For each={rowIds()}>
                                {(id) => {
                                    // A row that is leaving can be asked once more before it is gone: it keeps its last model.
                                    let last = rowById().get(id)!;
                                    const row = () => (last = rowById().get(id) ?? last);
                                    return (
                                        <PaletteRow
                                            row={row()}
                                            id={props.optionId(row().index)}
                                            selected={row().index === props.selectedIdx}
                                            groupColumn={props.groupColumn}
                                            onPick={(e) => props.onPick(row().index, e.shiftKey)}
                                        />
                                    );
                                }}
                            </For>
                        </div>
                    );
                }}
            </For>
        </div>
    );
}

interface CommandPaletteProps extends ModalCloseProps {
    /** Whether it is shown. Absent: it is, from the moment it is built to the moment it is taken away. */
    open?: boolean;
    /** Built once and kept, hidden, while it is not `open` (command-palette-host.tsx). */
    keepMounted?: boolean;
}

/**
 * The palette's own part in being shown and hidden: its keys, and the caret in its search line, and, for a kept one, a
 * clean start at each showing (nothing typed, the first row selected, the list from its top).
 */
function useShownState(open: () => boolean, input: () => HTMLInputElement, onShown: () => void): void {
    const shown = (): void => {
        disableGlobalKeybindings();
        // Modal-v2 will focus the first focusable after Portal mount
        // (the search input). Keep a defensive explicit focus() in case
        // the order of focusable elements ever changes.
        queueMicrotask(() => input()?.focus());
    };
    onMount(() => open() && shown());
    createEffect(on(open, (isOpen) => (isOpen ? (onShown(), shown()) : enableGlobalKeybindings()), { defer: true }));
    onCleanup(() => open() && enableGlobalKeybindings());
}

/**
 * Shown again: nothing typed, the first row selected, the list from its top. The rows that were built stay (that is what
 * keeping the palette is for); only the ones a typed query cut down are built again.
 */
function startClean(
    query: () => string,
    state: { setQuery: (q: string) => void; setSelectedIdx: (i: number) => void; restart: () => void },
    list: HTMLElement | undefined
): void {
    const typed = query() !== "";
    batch(() => {
        state.setQuery("");
        state.setSelectedIdx(0);
        if (typed) state.restart();
    });
    if (list) list.scrollTop = 0;
}

const CommandPaletteModal = (props: CommandPaletteProps): JSX.Element => {
    const [query, setQuery] = createSignal("");
    // A new object at every pick, so picking row 0 again (each typed character) starts over from row 0.
    const [picked, setPicked] = createSignal({ row: 0 });
    const setSelectedIdx = (row: number) => void setPicked({ row });
    let inputRef!: HTMLInputElement;
    let listRef!: HTMLDivElement;
    const open = () => props.open ?? true;
    const { filtered, clampedIdx, rows, hasGroups } = usePaletteResults(query, picked, open);
    const { segments, restart, buildThrough } = useBuiltRows(rows);
    const listId = `command-palette-list-${createUniqueId()}`;
    const optionId = (i: number) => `${listId}-option-${i}`;

    useShownState(open, () => inputRef, () => startClean(query, { setQuery, setSelectedIdx, restart }, listRef));

    const close = () => props.close();

    function executeSelected(forceNew = false) {
        const cmds = filtered();
        const idx = clampedIdx();
        if (cmds.length === 0) return;
        const cmd = cmds[idx];
        close();
        runPicked(cmd, forceNew);
    }

    // Arrow keys + Enter are palette-specific navigation. ESC and
    // backdrop close are handled by `<Modal>` → `onClose`.
    function handleKeyDown(e: KeyboardEvent) {
        const intent = keyIntent(e, clampedIdx(), filtered().length - 1, listRef);
        if (!intent) return;
        e.preventDefault();
        if (intent.kind === "close") return close();
        if (intent.kind === "run") return executeSelected(intent.forceNew);
        buildThrough(intent.to);
        setSelectedIdx(intent.to);
        keepRowInView(listRef, intent.to);
    }

    function handleInput(e: InputEvent) {
        applyQuery((e.target as HTMLInputElement).value, listRef, { setQuery, setSelectedIdx, restart });
    }

    return (
        <Modal
            open={open()}
            keepMounted={props.keepMounted}
            onClose={close}
            placement="dropdown"
            backdrop="none"
            paintFirst
            lockPage={false}
            panelClass="command-palette-panel"
            ariaLabel={t("commandPalette.aria")}
        >
            <div class="command-palette-container" data-theme-scope ref={(el) => setThemeScopeActive(el, true)} onKeyDown={handleKeyDown}>
                <div class="command-palette-input-row">
                    <SearchIcon />
                    <input
                        ref={inputRef}
                        class="command-palette-input" aria-label={t("commandPalette.searchAria")} data-raw-text-field="the command palette's search line: it owns the arrow, Enter and Escape keys of the list below it, not a form field"
                        type="text"
                        role="combobox"
                        aria-expanded={true}
                        aria-controls={listId}
                        aria-autocomplete="list"
                        aria-activedescendant={filtered().length > 0 ? optionId(clampedIdx()) : undefined}
                        placeholder={t("commandPalette.placeholder")}
                        value={query()}
                        onInput={handleInput}
                        autocomplete="off"
                        spellcheck={false}
                    />
                </div>
                <PaletteList
                    ref={(el) => (listRef = el)}
                    id={listId}
                    segments={segments()}
                    selectedIdx={clampedIdx()}
                    groupColumn={hasGroups()}
                    optionId={optionId}
                    onPick={(row, shift) => {
                        setSelectedIdx(row);
                        executeSelected(shift);
                    }}
                />
                <Show when={filtered().length === 0}>
                    <div class="command-palette-empty" role="status">
                        {t("commandPalette.empty", { query: query() })}
                    </div>
                </Show>
            </div>
        </Modal>
    );
};

CommandPaletteModal.displayName = "CommandPaletteModal";

export { CommandPaletteModal };
