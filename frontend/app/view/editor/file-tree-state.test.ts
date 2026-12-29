// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DirEntry } from "@/app/store/rpc-api";
import type { FileTreeModel } from "./file-tree-model";
import { createFileTreeState, type FileTreeProps } from "./file-tree-state";

interface FakeModelOptions {
    roots?: Array<{ name: string; path: string; isHome?: boolean }>;
    expanded?: Set<string>;
    data?: Map<string, { phase: "loading" | "loaded" | "error"; entries?: DirEntry[]; error?: string }>;
    selected?: string | null;
}

function makeFakeModel(options: FakeModelOptions = {}) {
    const [roots, setRoots] = createSignal(options.roots ?? []);
    const [expanded, setExpanded] = createSignal(options.expanded ?? new Set<string>());
    const [data, setData] = createSignal(options.data ?? new Map());
    const [selected, setSelected] = createSignal(options.selected ?? null);

    const calls = {
        setSelectedPath: vi.fn((p: string | null) => setSelected(p)),
        expandFolder: vi.fn(async (p: string) => {
            const next = new Set(expanded());
            next.add(p);
            setExpanded(next);
        }),
        collapseFolder: vi.fn((p: string) => {
            const next = new Set(expanded());
            next.delete(p);
            setExpanded(next);
        }),
        toggleExpand: vi.fn(async (p: string) => {
            const next = new Set(expanded());
            if (next.has(p)) next.delete(p);
            else next.add(p);
            setExpanded(next);
        }),
        revealPath: vi.fn(async (p: string) => p),
    };

    const model = {
        rootsAtom: roots,
        selectedPath: selected,
        setSelectedPath: calls.setSelectedPath,
        isExpanded: (p: string) => expanded().has(p),
        getNodeData: (p: string) => data().get(p),
        expandFolder: calls.expandFolder,
        collapseFolder: calls.collapseFolder,
        toggleExpand: calls.toggleExpand,
        revealPath: calls.revealPath,
    } as unknown as FileTreeModel;

    return {
        model,
        calls,
        setRoots,
        setExpanded,
        setData,
        setSelected,
    };
}

function makeProps(overrides: Partial<FileTreeProps> = {}): FileTreeProps & {
    fake: ReturnType<typeof makeFakeModel>;
} {
    const fake = makeFakeModel({
        roots: [{ name: "project", path: "/project", isHome: true }],
        data: new Map([
            [
                "/project",
                {
                    phase: "loaded",
                    entries: [
                        { name: "src", is_dir: true, is_symlink: false } as DirEntry,
                        { name: "README.md", is_dir: false, is_symlink: false } as DirEntry,
                        { name: ".gitignore", is_dir: false, is_symlink: false } as DirEntry,
                        { name: "node_modules", is_dir: true, is_symlink: false } as DirEntry,
                    ],
                },
            ],
            [
                "/project/src",
                {
                    phase: "loaded",
                    entries: [
                        { name: "index.ts", is_dir: false, is_symlink: false } as DirEntry,
                    ],
                },
            ],
        ]),
        expanded: new Set(["/project"]),
    });

    const props: FileTreeProps = {
        model: fake.model,
        activeFilePath: "",
        showHidden: false,
        onFileClick: vi.fn(),
        onFileDblClick: vi.fn(),
        onToggleHidden: vi.fn(),
        onHideTree: vi.fn(),
        onContextMenu: vi.fn(),
        onStartRename: vi.fn(),
        onFocusEditor: vi.fn(),
        ...overrides,
    };

    return Object.assign(props, { fake });
}

function makeRowElement(): { el: HTMLElement; innerRow: HTMLElement; scrollIntoViewMock: any } {
    const el = document.createElement("div");
    const innerRow = document.createElement("div");
    innerRow.className = "file-tree-row";
    const scrollIntoViewMock = vi.fn();
    innerRow.scrollIntoView = scrollIntoViewMock;
    el.appendChild(innerRow);
    return { el, innerRow, scrollIntoViewMock };
}

function makeKeyboardEvent(key: string, modifiers: Partial<KeyboardEventInit> = {}): KeyboardEvent {
    return new KeyboardEvent("keydown", {
        key,
        bubbles: true,
        cancelable: true,
        ...modifiers,
    });
}

describe("file-tree-state", () => {
    beforeEach(() => {
        vi.useFakeTimers();
    });

    afterEach(() => {
        vi.restoreAllMocks();
    });

    describe("visible rows (rows memo)", () => {
        it("returns roots when nothing is expanded", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setExpanded(new Set<string>());
                const state = createFileTreeState(props);

                expect(state.rows()).toEqual([
                    {
                        path: "/project",
                        name: "project",
                        isDir: true,
                        isSymlink: false,
                        depth: 0,
                        parent: null,
                        expanded: false,
                    },
                ]);
                dispose();
            });
        });

        it("filters out hidden files and hidden directories when showHidden is false", () => {
            createRoot((dispose) => {
                const props = makeProps({ showHidden: false });
                const state = createFileTreeState(props);

                const names = state.rows().map((r) => r.name);
                expect(names).toContain("project");
                expect(names).toContain("src");
                expect(names).toContain("README.md");
                expect(names).not.toContain(".gitignore");
                expect(names).not.toContain("node_modules");
                dispose();
            });
        });

        it("includes hidden files and directories when showHidden is true", () => {
            createRoot((dispose) => {
                const props = makeProps({ showHidden: true });
                const state = createFileTreeState(props);

                const names = state.rows().map((r) => r.name);
                expect(names).toContain(".gitignore");
                expect(names).toContain("node_modules");
                dispose();
            });
        });

        it("walks nested expanded folders in depth-first order", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setExpanded(new Set(["/project", "/project/src"]));
                const state = createFileTreeState(props);

                const paths = state.rows().map((r) => r.path);
                expect(paths).toEqual([
                    "/project",
                    "/project/src",
                    "/project/src/index.ts",
                    "/project/README.md",
                ]);
                const indexRow = state.rows().find((r) => r.path === "/project/src/index.ts");
                expect(indexRow?.depth).toBe(2);
                expect(indexRow?.parent).toBe("/project/src");
                expect(indexRow?.isDir).toBe(false);
                dispose();
            });
        });

        it("recomputes rows reactively when a folder is expanded after state creation", () => {
            createRoot((dispose) => {
                const props = makeProps();
                // Initially /project/src is collapsed
                props.fake.setExpanded(new Set(["/project"]));
                const state = createFileTreeState(props);

                expect(state.rows().map((r) => r.path)).toEqual([
                    "/project",
                    "/project/src",
                    "/project/README.md",
                ]);

                // Expand /project/src after state has been created
                props.fake.setExpanded(new Set(["/project", "/project/src"]));

                // state.rows() MUST re-evaluate and include child items
                expect(state.rows().map((r) => r.path)).toEqual([
                    "/project",
                    "/project/src",
                    "/project/src/index.ts",
                    "/project/README.md",
                ]);
                dispose();
            });
        });
    });

    describe("roving tabindex (tabStop memo)", () => {
        it("returns selected row path when selected row is visible", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setSelected("/project/README.md");
                const state = createFileTreeState(props);

                expect(state.tabStop()).toBe("/project/README.md");
                dispose();
            });
        });

        it("falls back to first visible row when selectedPath is null", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setSelected(null);
                const state = createFileTreeState(props);

                expect(state.tabStop()).toBe("/project");
                dispose();
            });
        });

        it("falls back to first visible row when selectedPath is in a collapsed folder", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setExpanded(new Set(["/project"])); // src is collapsed
                props.fake.setSelected("/project/src/index.ts");
                const state = createFileTreeState(props);

                expect(state.tabStop()).toBe("/project");
                dispose();
            });
        });

        it("returns null when visible rows list is empty", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setRoots([]);
                const state = createFileTreeState(props);

                expect(state.rows()).toEqual([]);
                expect(state.tabStop()).toBeNull();
                dispose();
            });
        });
    });

    describe("registerRow", () => {
        it("registers row element when mounted is true and unregisters when false", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setSelected("/project");
                const state = createFileTreeState(props);

                const { el, scrollIntoViewMock } = makeRowElement();
                const focusSpy = vi.spyOn(el, "focus");
                state.registerRow("/project/README.md", el, true);

                // Move selection to README.md via End key
                state.handleKeyDown(makeKeyboardEvent("End"));
                expect(focusSpy).toHaveBeenCalled();
                expect(scrollIntoViewMock).toHaveBeenCalled();

                // Unmount
                focusSpy.mockClear();
                scrollIntoViewMock.mockClear();
                state.registerRow("/project/README.md", el, false);

                // Move selection away and back
                state.handleKeyDown(makeKeyboardEvent("Home"));
                state.handleKeyDown(makeKeyboardEvent("End"));
                expect(focusSpy).not.toHaveBeenCalled();
                expect(scrollIntoViewMock).not.toHaveBeenCalled();

                dispose();
            });
        });

        it("does not unregister if unmounting element does not match current registered element", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setSelected("/project");
                const state = createFileTreeState(props);

                const el1 = makeRowElement().el;
                const { el: el2, scrollIntoViewMock } = makeRowElement();
                const focusSpy2 = vi.spyOn(el2, "focus");

                state.registerRow("/project/README.md", el2, true);
                // An old element unmounts for README.md
                state.registerRow("/project/README.md", el1, false);

                // Now move selection to README.md via End key
                state.handleKeyDown(makeKeyboardEvent("End"));

                // el2 must still be registered, so focus and scrollIntoView are called on el2
                expect(focusSpy2).toHaveBeenCalled();
                expect(scrollIntoViewMock).toHaveBeenCalled();

                // Now el2 itself unmounts: it should be deleted
                focusSpy2.mockClear();
                scrollIntoViewMock.mockClear();
                state.registerRow("/project/README.md", el2, false);

                // Move selection away and back to README.md
                state.handleKeyDown(makeKeyboardEvent("Home"));
                state.handleKeyDown(makeKeyboardEvent("End"));

                expect(focusSpy2).not.toHaveBeenCalled();
                expect(scrollIntoViewMock).not.toHaveBeenCalled();
                dispose();
            });
        });
    });

    describe("preview and keep (single and double click)", () => {
        it("preview calls onFileClick and cancels pending preview timer", () => {
            createRoot((dispose) => {
                const props = makeProps({ activeFilePath: "/other/file.ts" });
                const state = createFileTreeState(props);

                state.preview("/project/README.md");
                expect(props.onFileClick).toHaveBeenCalledWith("/project/README.md");
                dispose();
            });
        });

        it("keep calls onFileDblClick when provided", () => {
            createRoot((dispose) => {
                const props = makeProps();
                const state = createFileTreeState(props);

                state.keep("/project/README.md");
                expect(props.onFileDblClick).toHaveBeenCalledWith("/project/README.md");
                expect(props.onFileClick).not.toHaveBeenCalled();
                dispose();
            });
        });

        it("keep falls back to onFileClick when onFileDblClick is omitted", () => {
            createRoot((dispose) => {
                const props = makeProps({ onFileDblClick: undefined });
                const state = createFileTreeState(props);

                state.keep("/project/README.md");
                expect(props.onFileClick).toHaveBeenCalledWith("/project/README.md");
                dispose();
            });
        });
    });

    describe("keyboard select and delayed preview", () => {
        it("updates selectedPath, focuses row with preventScroll, and scrolls into view", () => {
            createRoot((dispose) => {
                const props = makeProps();
                const state = createFileTreeState(props);

                const { el, scrollIntoViewMock } = makeRowElement();
                const focusSpy = vi.spyOn(el, "focus");
                state.registerRow("/project/src", el, true);

                // Down arrow moves from tabStop (/project) to /project/src
                state.handleKeyDown(makeKeyboardEvent("ArrowDown"));

                expect(props.fake.calls.setSelectedPath).toHaveBeenCalledWith("/project/src");
                expect(focusSpy).toHaveBeenCalledWith({ preventScroll: true });
                expect(scrollIntoViewMock).toHaveBeenCalledWith({ block: "nearest" });
                dispose();
            });
        });

        it("previews a file only after 100ms PREVIEW_DELAY_MS elapses", () => {
            createRoot((dispose) => {
                const props = makeProps();
                const state = createFileTreeState(props);

                const { el } = makeRowElement();
                state.registerRow("/project/README.md", el, true);

                props.fake.setSelected("/project/src"); // position before README
                state.handleKeyDown(makeKeyboardEvent("ArrowDown")); // moves to README.md (file)

                expect(props.onFileClick).not.toHaveBeenCalled();

                vi.advanceTimersByTime(99);
                expect(props.onFileClick).not.toHaveBeenCalled();

                vi.advanceTimersByTime(1);
                expect(props.onFileClick).toHaveBeenCalledWith("/project/README.md");
                dispose();
            });
        });

        it("does not start a preview timer when selecting a directory", () => {
            createRoot((dispose) => {
                const props = makeProps();
                const state = createFileTreeState(props);

                const { el } = makeRowElement();
                state.registerRow("/project/src", el, true);

                props.fake.setSelected("/project");
                state.handleKeyDown(makeKeyboardEvent("ArrowDown")); // moves to /project/src (dir)

                vi.advanceTimersByTime(200);
                expect(props.onFileClick).not.toHaveBeenCalled();
                dispose();
            });
        });

        it("cancels pending preview when selection moves before 100ms (overtaken timer)", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setExpanded(new Set(["/project", "/project/src"]));
                const state = createFileTreeState(props);

                const r1 = makeRowElement();
                const r2 = makeRowElement();
                state.registerRow("/project/src/index.ts", r1.el, true);
                state.registerRow("/project/README.md", r2.el, true);

                props.fake.setSelected("/project/src");
                state.handleKeyDown(makeKeyboardEvent("ArrowDown")); // moves to index.ts
                vi.advanceTimersByTime(50); // halfway

                state.handleKeyDown(makeKeyboardEvent("ArrowDown")); // moves to README.md
                vi.advanceTimersByTime(50);

                // index.ts was overtaken, so it should not have previewed
                expect(props.onFileClick).not.toHaveBeenCalledWith("/project/src/index.ts");

                vi.advanceTimersByTime(50);
                expect(props.onFileClick).toHaveBeenCalledWith("/project/README.md");
                dispose();
            });
        });

        it("clears preview timer on component cleanup", () => {
            let state!: ReturnType<typeof createFileTreeState>;
            const props = makeProps();

            createRoot((dispose) => {
                state = createFileTreeState(props);
                const { el } = makeRowElement();
                state.registerRow("/project/README.md", el, true);

                props.fake.setSelected("/project/src");
                state.handleKeyDown(makeKeyboardEvent("ArrowDown")); // moves to README.md

                dispose();
            });

            vi.advanceTimersByTime(200);
            expect(props.onFileClick).not.toHaveBeenCalled();
        });

        it("keep() cancels pending keyboard preview timer for a previously selected file", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setExpanded(new Set(["/project", "/project/src"]));
                const state = createFileTreeState(props);

                // Arrow to /project/src/index.ts: sets preview timer for 100ms
                props.fake.setSelected("/project/src");
                state.handleKeyDown(makeKeyboardEvent("ArrowDown")); // moves to index.ts

                vi.advanceTimersByTime(50);
                expect(props.onFileClick).not.toHaveBeenCalled();

                // Now user double-clicks or keep()s another file (/project/README.md)
                state.keep("/project/README.md");
                expect(props.onFileDblClick).toHaveBeenCalledWith("/project/README.md");

                // Advance timers past 100ms
                vi.advanceTimersByTime(100);

                // The waiting preview for index.ts MUST NOT have been called afterwards
                expect(props.onFileClick).not.toHaveBeenCalledWith("/project/src/index.ts");
                dispose();
            });
        });
    });

    describe("revealPath effect (autoReveal)", () => {
        it("does nothing when activeFilePath is empty", async () => {
            const [activeFile, setActiveFile] = createSignal("");
            await createRoot(async (dispose) => {
                const props = makeProps();
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                createFileTreeState(props);

                await Promise.resolve();
                expect(props.fake.calls.revealPath).not.toHaveBeenCalled();
                dispose();
            });
        });

        it("skips reveal when file was opened from this tree (openedHere)", async () => {
            const [activeFile, setActiveFile] = createSignal("");
            await createRoot(async (dispose) => {
                const props = makeProps();
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                const state = createFileTreeState(props);

                // User previews a file in tree
                state.preview("/project/README.md");

                // Parent updates activeFilePath to the clicked file
                setActiveFile("/project/README.md");
                await Promise.resolve();

                // revealPath should be skipped because openedHere matched
                expect(props.fake.calls.revealPath).not.toHaveBeenCalled();
                dispose();
            });
        });

        it("reveals, selects, and scrolls to file when opened externally and tree does not have focus", async () => {
            const [activeFile, setActiveFile] = createSignal("");
            await createRoot(async (dispose) => {
                const props = makeProps();
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                const state = createFileTreeState(props);

                const { el, scrollIntoViewMock } = makeRowElement();
                state.registerRow("/project/README.md", el, true);

                props.fake.calls.revealPath.mockResolvedValueOnce("/project/README.md");

                setActiveFile("/project/README.md");
                await Promise.resolve();
                await Promise.resolve();

                expect(props.fake.calls.revealPath).toHaveBeenCalledWith("/project/README.md");
                expect(props.fake.calls.setSelectedPath).toHaveBeenCalledWith("/project/README.md");
                expect(scrollIntoViewMock).toHaveBeenCalledWith({ block: "nearest" });
                dispose();
            });
        });

        it("scrolls to row but preserves selection when tree currently has focus", async () => {
            const [activeFile, setActiveFile] = createSignal("");
            await createRoot(async (dispose) => {
                const props = makeProps();
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                const state = createFileTreeState(props);

                const treeDiv = document.createElement("div");
                const focusedChild = document.createElement("button");
                treeDiv.appendChild(focusedChild);
                document.body.appendChild(treeDiv);
                state.setTreeRef(treeDiv);
                focusedChild.focus();

                const { el, scrollIntoViewMock } = makeRowElement();
                state.registerRow("/project/README.md", el, true);

                props.fake.calls.revealPath.mockResolvedValueOnce("/project/README.md");

                setActiveFile("/project/README.md");
                await Promise.resolve();
                await Promise.resolve();

                expect(props.fake.calls.revealPath).toHaveBeenCalledWith("/project/README.md");
                // Selection should NOT be changed because tree has focus
                expect(props.fake.calls.setSelectedPath).not.toHaveBeenCalledWith("/project/README.md");
                // But scrollIntoView is still called
                expect(scrollIntoViewMock).toHaveBeenCalledWith({ block: "nearest" });

                document.body.removeChild(treeDiv);
                dispose();
            });
        });

        it("ignores late reveal response when activeFilePath changed before reveal settled", async () => {
            const [activeFile, setActiveFile] = createSignal("");
            await createRoot(async (dispose) => {
                const props = makeProps();
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                const state = createFileTreeState(props);

                let resolveReveal!: (p: string) => void;
                props.fake.calls.revealPath.mockReturnValueOnce(new Promise((r) => (resolveReveal = r)));

                setActiveFile("/project/first.ts");
                await Promise.resolve();

                // Active file switches to something else before first reveal completes
                setActiveFile("/project/second.ts");

                resolveReveal("/project/first.ts");
                await Promise.resolve();
                await Promise.resolve();

                // Should not select first.ts because it is no longer the open file
                expect(props.fake.calls.setSelectedPath).not.toHaveBeenCalledWith("/project/first.ts");
                dispose();
            });
        });

        it("re-evaluates reveal when roots change", async () => {
            const [activeFile, setActiveFile] = createSignal("/project/README.md");
            await createRoot(async (dispose) => {
                const props = makeProps();
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                const state = createFileTreeState(props);

                await Promise.resolve();
                expect(props.fake.calls.revealPath).toHaveBeenCalledTimes(1);

                props.fake.setRoots([
                    { name: "project", path: "/project", isHome: true },
                    { name: "other", path: "/other", isHome: false },
                ]);
                await Promise.resolve();
                expect(props.fake.calls.revealPath).toHaveBeenCalledTimes(2);
                dispose();
            });
        });

        it("does not set openedHere when clicked file is already the active file", async () => {
            const [activeFile, setActiveFile] = createSignal("/project/README.md");
            await createRoot(async (dispose) => {
                const props = makeProps();
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                const state = createFileTreeState(props);

                await Promise.resolve();
                props.fake.calls.revealPath.mockClear();

                // Click the already open file
                state.preview("/project/README.md");

                // External code re-opens / reveals /project/README.md later (e.g. roots change or external re-selection)
                props.fake.setRoots([
                    { name: "project", path: "/project", isHome: true },
                ]);
                await Promise.resolve();

                // revealPath MUST be called because openedHere was not set on the already-open file
                expect(props.fake.calls.revealPath).toHaveBeenCalledWith("/project/README.md");
                dispose();
            });
        });

        it("clears openedHere after skipping reveal so subsequent external open of that file reveals it", async () => {
            const [activeFile, setActiveFile] = createSignal("");
            await createRoot(async (dispose) => {
                const props = makeProps();
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                const state = createFileTreeState(props);

                // 1. Open file A from tree
                state.preview("/project/src/index.ts");
                setActiveFile("/project/src/index.ts");
                await Promise.resolve();

                // Skipped because openedHere matched
                expect(props.fake.calls.revealPath).not.toHaveBeenCalled();

                // 2. Outside switches to file B
                setActiveFile("/project/README.md");
                await Promise.resolve();
                expect(props.fake.calls.revealPath).toHaveBeenCalledWith("/project/README.md");
                props.fake.calls.revealPath.mockClear();

                // 3. Outside switches back to file A
                setActiveFile("/project/src/index.ts");
                await Promise.resolve();

                // Must be revealed now because openedHere was cleared
                expect(props.fake.calls.revealPath).toHaveBeenCalledWith("/project/src/index.ts");
                dispose();
            });
        });

        it("only skips reveal when openedHere matches the active file (not an unrelated external file)", async () => {
            const [activeFile, setActiveFile] = createSignal("");
            await createRoot(async (dispose) => {
                const props = makeProps();
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                const state = createFileTreeState(props);

                // Click file A
                state.preview("/project/src/index.ts");

                // External code opens file B
                setActiveFile("/project/README.md");
                await Promise.resolve();

                // File B must be revealed (not skipped)
                expect(props.fake.calls.revealPath).toHaveBeenCalledWith("/project/README.md");
                dispose();
            });
        });

        it("leaves selection intact when revealPath resolves to null", async () => {
            const [activeFile, setActiveFile] = createSignal("");
            await createRoot(async (dispose) => {
                const props = makeProps();
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                props.fake.setSelected("/project/src");
                const state = createFileTreeState(props);

                props.fake.calls.revealPath.mockResolvedValueOnce(null);

                setActiveFile("/nonexistent.ts");
                await Promise.resolve();
                await Promise.resolve();

                expect(props.fake.calls.revealPath).toHaveBeenCalledWith("/nonexistent.ts");
                expect(props.fake.calls.setSelectedPath).not.toHaveBeenCalledWith(null);
                expect(props.fake.calls.setSelectedPath).not.toHaveBeenCalled();
                expect(props.model.selectedPath()).toBe("/project/src");
                dispose();
            });
        });
    });

    describe("a preview that Escape or F2 overtakes", () => {
        it.each(["Escape", "F2"])("%s within the wait stops the preview", async (key) => {
            vi.useFakeTimers();
            await createRoot(async (dispose) => {
                const props = makeProps();
                const state = createFileTreeState(props);
                props.fake.setSelected("/project/src");
                // Onto README.md, a file: it previews after the wait.
                state.handleKeyDown(makeKeyboardEvent("ArrowDown"));
                expect(props.fake.calls.setSelectedPath).toHaveBeenLastCalledWith("/project/README.md");
                state.handleKeyDown(makeKeyboardEvent(key));
                await vi.advanceTimersByTimeAsync(200);
                expect(props.onFileClick).not.toHaveBeenCalled();
                dispose();
            });
            vi.useRealTimers();
        });
    });

    describe("a reveal that outlives the tree", () => {
        it("neither selects nor scrolls once the tree is gone", async () => {
            let found: (row: string) => void = () => {};
            const [activeFile, setActiveFile] = createSignal("");
            const { el, scrollIntoViewMock } = makeRowElement();
            let fake!: ReturnType<typeof makeFakeModel>;
            const dispose = createRoot((dispose) => {
                const props = makeProps();
                fake = props.fake;
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                props.fake.calls.revealPath.mockReturnValue(new Promise<string>((r) => (found = r)));
                createFileTreeState(props).registerRow("/project/README.md", el, true);
                return dispose;
            });
            setActiveFile("/project/README.md");
            expect(fake.calls.revealPath).toHaveBeenCalledWith("/project/README.md");
            dispose();
            found("/project/README.md");
            await Promise.resolve();
            await Promise.resolve();
            expect(fake.calls.setSelectedPath).not.toHaveBeenCalled();
            expect(scrollIntoViewMock).not.toHaveBeenCalled();
        });
    });

    describe("an open from the tree that does not change the open file", () => {
        it.each([
            ["is ignored", () => {}],
            [
                "fails",
                () => {
                    throw new Error("no such file");
                },
            ],
        ])("is not remembered when it %s: the file opened from elsewhere later is revealed", async (_how, open) => {
            const [activeFile, setActiveFile] = createSignal("");
            await createRoot(async (dispose) => {
                const props = makeProps({ onFileClick: open });
                Object.defineProperty(props, "activeFilePath", { get: () => activeFile() });
                const state = createFileTreeState(props);
                try {
                    state.preview("/project/README.md");
                } catch {
                    // the failing open
                }
                await Promise.resolve();
                setActiveFile("/project/README.md");
                await Promise.resolve();
                expect(props.fake.calls.revealPath).toHaveBeenCalledWith("/project/README.md");
                dispose();
            });
        });
    });

    describe("background context menu", () => {
        it("calls onContextMenu(null, false, e) with preventDefault and stopPropagation", () => {
            createRoot((dispose) => {
                const props = makeProps();
                const state = createFileTreeState(props);

                const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
                const preventSpy = vi.spyOn(event, "preventDefault");
                const stopSpy = vi.spyOn(event, "stopPropagation");

                state.handleBackgroundContextMenu(event);

                expect(preventSpy).toHaveBeenCalled();
                expect(stopSpy).toHaveBeenCalled();
                expect(props.onContextMenu).toHaveBeenCalledWith(null, false, event);
                dispose();
            });
        });

        it("does nothing safely when onContextMenu is undefined", () => {
            createRoot((dispose) => {
                const props = makeProps({ onContextMenu: undefined });
                const state = createFileTreeState(props);

                const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
                const preventSpy = vi.spyOn(event, "preventDefault");

                state.handleBackgroundContextMenu(event);
                expect(preventSpy).not.toHaveBeenCalled();
                dispose();
            });
        });
    });

    describe("keyboard handling (handleKeyDown)", () => {
        it("ignores modified keys (ctrl, meta, alt) and defaultPrevented events", () => {
            createRoot((dispose) => {
                const props = makeProps();
                const state = createFileTreeState(props);

                for (const mod of [{ ctrlKey: true }, { metaKey: true }, { altKey: true }]) {
                    const e = makeKeyboardEvent("ArrowDown", mod);
                    state.handleKeyDown(e);
                    expect(e.defaultPrevented).toBe(false);
                }

                const prevEvent = makeKeyboardEvent("ArrowDown");
                prevEvent.preventDefault();
                state.handleKeyDown(prevEvent);

                expect(props.fake.calls.setSelectedPath).not.toHaveBeenCalled();
                dispose();
            });
        });

        it("key handling calls both preventDefault and stopPropagation on handled events", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setSelected("/project");
                const state = createFileTreeState(props);

                const e = makeKeyboardEvent("ArrowDown");
                const stopSpy = vi.spyOn(e, "stopPropagation");
                state.handleKeyDown(e);

                expect(e.defaultPrevented).toBe(true);
                expect(stopSpy).toHaveBeenCalled();
                dispose();
            });
        });

        it("does not prevent or stop non-character keys like F5 or Shift", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setSelected("/project");
                const state = createFileTreeState(props);

                for (const key of ["F5", "Shift", "Tab", "Backspace"]) {
                    const e = makeKeyboardEvent(key);
                    const stopSpy = vi.spyOn(e, "stopPropagation");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(false);
                    expect(stopSpy).not.toHaveBeenCalled();
                }
                dispose();
            });
        });

        describe("WAI-ARIA navigation keys", () => {
            it("ArrowDown selects the next visible row", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setSelected("/project");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("ArrowDown");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.fake.calls.setSelectedPath).toHaveBeenCalledWith("/project/src");
                    dispose();
                });
            });

            it("ArrowUp selects the previous visible row", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setSelected("/project/src");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("ArrowUp");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.fake.calls.setSelectedPath).toHaveBeenCalledWith("/project");
                    dispose();
                });
            });

            it("ArrowRight on collapsed directory expands it", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setExpanded(new Set(["/project"])); // src is collapsed
                    props.fake.setSelected("/project/src");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("ArrowRight");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.fake.calls.expandFolder).toHaveBeenCalledWith("/project/src");
                    dispose();
                });
            });

            it("ArrowRight on already expanded directory moves selection to its first child", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setExpanded(new Set(["/project", "/project/src"])); // src is expanded
                    props.fake.setSelected("/project/src");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("ArrowRight");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.fake.calls.setSelectedPath).toHaveBeenCalledWith("/project/src/index.ts");
                    dispose();
                });
            });

            it("ArrowLeft on expanded directory collapses it", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setExpanded(new Set(["/project", "/project/src"]));
                    props.fake.setSelected("/project/src");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("ArrowLeft");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.fake.calls.collapseFolder).toHaveBeenCalledWith("/project/src");
                    dispose();
                });
            });

            it("ArrowLeft on child or collapsed folder moves to parent", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setExpanded(new Set(["/project", "/project/src"]));
                    props.fake.setSelected("/project/src/index.ts");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("ArrowLeft");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.fake.calls.setSelectedPath).toHaveBeenCalledWith("/project/src");
                    dispose();
                });
            });

            it("Home moves to first row and End moves to last row", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setExpanded(new Set(["/project", "/project/src"]));
                    props.fake.setSelected("/project/src");
                    const state = createFileTreeState(props);

                    const home = makeKeyboardEvent("Home");
                    state.handleKeyDown(home);
                    expect(props.fake.calls.setSelectedPath).toHaveBeenCalledWith("/project");

                    const end = makeKeyboardEvent("End");
                    state.handleKeyDown(end);
                    expect(props.fake.calls.setSelectedPath).toHaveBeenCalledWith("/project/README.md");
                    dispose();
                });
            });

            it("PageDown and PageUp calculate page size from clientHeight and row height", () => {
                createRoot((dispose) => {
                    const fake = makeFakeModel({
                        roots: [{ name: "root", path: "/root" }],
                        data: new Map([
                            [
                                "/root",
                                {
                                    phase: "loaded",
                                    entries: Array.from({ length: 25 }, (_, i) => ({
                                        name: `file_${String(i).padStart(2, "0")}.txt`,
                                        is_dir: false,
                                        is_symlink: false,
                                    })),
                                },
                            ],
                        ]),
                        expanded: new Set(["/root"]),
                    });
                    const props = makeProps({ model: fake.model });
                    props.fake = fake;
                    const state = createFileTreeState(props);

                    // Set up container with clientHeight = 200 and row height = 20
                    const treeDiv = document.createElement("div");
                    Object.defineProperty(treeDiv, "clientHeight", { value: 200, configurable: true });
                    const rowEl = document.createElement("div");
                    rowEl.className = "file-tree-row";
                    Object.defineProperty(rowEl, "offsetHeight", { value: 20, configurable: true });
                    treeDiv.appendChild(rowEl);
                    state.setTreeRef(treeDiv);

                    // Initial selection at root (index 0)
                    fake.setSelected("/root");

                    // PageDown: size = Math.floor(200 / 20) - 1 = 9
                    // target = min(25, 0 + 9) = 9 (file_08.txt)
                    const p1 = makeKeyboardEvent("PageDown");
                    state.handleKeyDown(p1);
                    expect(p1.defaultPrevented).toBe(true);
                    expect(fake.calls.setSelectedPath).toHaveBeenCalledWith("/root/file_08.txt");

                    // PageUp from index 9 back up: target = max(0, 9 - 9) = 0
                    fake.calls.setSelectedPath.mockClear();
                    const p2 = makeKeyboardEvent("PageUp");
                    state.handleKeyDown(p2);
                    expect(p2.defaultPrevented).toBe(true);
                    expect(fake.calls.setSelectedPath).toHaveBeenCalledWith("/root");

                    dispose();
                });
            });

            it("PageDown uses default page size 10 when treeRef is missing or has no row elements", () => {
                createRoot((dispose) => {
                    const fake = makeFakeModel({
                        roots: [{ name: "root", path: "/root" }],
                        data: new Map([
                            [
                                "/root",
                                {
                                    phase: "loaded",
                                    entries: Array.from({ length: 25 }, (_, i) => ({
                                        name: `file_${String(i).padStart(2, "0")}.txt`,
                                        is_dir: false,
                                        is_symlink: false,
                                    })),
                                },
                            ],
                        ]),
                        expanded: new Set(["/root"]),
                    });
                    const props = makeProps({ model: fake.model });
                    props.fake = fake;
                    const state = createFileTreeState(props);

                    // 1. Without treeRef: defaults to 10
                    fake.setSelected("/root"); // index 0
                    state.handleKeyDown(makeKeyboardEvent("PageDown"));
                    expect(fake.calls.setSelectedPath).toHaveBeenCalledWith("/root/file_09.txt");

                    // 2. With treeRef but rowHeight <= 0 (e.g. no .file-tree-row child): defaults to 10
                    fake.calls.setSelectedPath.mockClear();
                    const treeDiv = document.createElement("div");
                    Object.defineProperty(treeDiv, "clientHeight", { value: 200, configurable: true });
                    // No child with class .file-tree-row
                    state.setTreeRef(treeDiv);

                    fake.setSelected("/root");
                    state.handleKeyDown(makeKeyboardEvent("PageDown"));
                    expect(fake.calls.setSelectedPath).toHaveBeenCalledWith("/root/file_09.txt");

                    // 3. With .file-tree-row whose offsetHeight is 0: defaults to 10
                    fake.calls.setSelectedPath.mockClear();
                    const zeroRow = document.createElement("div");
                    zeroRow.className = "file-tree-row";
                    Object.defineProperty(zeroRow, "offsetHeight", { value: 0, configurable: true });
                    treeDiv.appendChild(zeroRow);

                    fake.setSelected("/root");
                    state.handleKeyDown(makeKeyboardEvent("PageDown"));
                    expect(fake.calls.setSelectedPath).toHaveBeenCalledWith("/root/file_09.txt");

                    dispose();
                });
            });

            it("PageDown clamps page size to at least 1 when container is very short", () => {
                createRoot((dispose) => {
                    const fake = makeFakeModel({
                        roots: [{ name: "root", path: "/root" }],
                        data: new Map([
                            [
                                "/root",
                                {
                                    phase: "loaded",
                                    entries: Array.from({ length: 5 }, (_, i) => ({
                                        name: `file_${String(i).padStart(2, "0")}.txt`,
                                        is_dir: false,
                                        is_symlink: false,
                                    })),
                                },
                            ],
                        ]),
                        expanded: new Set(["/root"]),
                    });
                    const props = makeProps({ model: fake.model });
                    props.fake = fake;
                    const state = createFileTreeState(props);

                    // clientHeight = 20, rowHeight = 20 -> Math.floor(20/20) - 1 = 0 -> clamped to Math.max(1, 0) = 1
                    const treeDiv = document.createElement("div");
                    Object.defineProperty(treeDiv, "clientHeight", { value: 20, configurable: true });
                    const row = document.createElement("div");
                    row.className = "file-tree-row";
                    Object.defineProperty(row, "offsetHeight", { value: 20, configurable: true });
                    treeDiv.appendChild(row);
                    state.setTreeRef(treeDiv);

                    fake.setSelected("/root"); // index 0
                    state.handleKeyDown(makeKeyboardEvent("PageDown"));
                    // Moves by 1 item to file_00.txt (index 1)
                    expect(fake.calls.setSelectedPath).toHaveBeenCalledWith("/root/file_00.txt");

                    dispose();
                });
            });
        });

        describe("action keys: Enter, Space, F2, Escape", () => {
            it("Enter on a directory toggles its expansion", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setSelected("/project/src");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("Enter");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.fake.calls.toggleExpand).toHaveBeenCalledWith("/project/src");
                    expect(props.onFocusEditor).not.toHaveBeenCalled();
                    dispose();
                });
            });

            it("Enter and Space on empty tree return safely without throwing or preventing default", () => {
                createRoot((dispose) => {
                    const fake = makeFakeModel({ roots: [], data: new Map() });
                    const props = makeProps({ model: fake.model });
                    props.fake = fake;
                    const state = createFileTreeState(props);

                    const enterEvent = makeKeyboardEvent("Enter");
                    expect(() => state.handleKeyDown(enterEvent)).not.toThrow();
                    expect(enterEvent.defaultPrevented).toBe(false);

                    const spaceEvent = makeKeyboardEvent(" ");
                    expect(() => state.handleKeyDown(spaceEvent)).not.toThrow();
                    expect(spaceEvent.defaultPrevented).toBe(false);

                    dispose();
                });
            });

            it("Enter on a file pins it via keep and calls onFocusEditor", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setSelected("/project/README.md");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("Enter");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.onFileDblClick).toHaveBeenCalledWith("/project/README.md");
                    expect(props.onFocusEditor).toHaveBeenCalled();
                    dispose();
                });
            });

            it("Enter on a file without onFocusEditor does not throw", () => {
                createRoot((dispose) => {
                    const props = makeProps({ onFocusEditor: undefined });
                    props.fake.setSelected("/project/README.md");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("Enter");
                    expect(() => state.handleKeyDown(e)).not.toThrow();
                    expect(props.onFileDblClick).toHaveBeenCalledWith("/project/README.md");
                    dispose();
                });
            });

            it("Space on a directory toggles expansion", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setSelected("/project/src");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent(" ");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.fake.calls.toggleExpand).toHaveBeenCalledWith("/project/src");
                    dispose();
                });
            });

            it("Space on a file calls keep without focusing editor", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setSelected("/project/README.md");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent(" ");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.onFileDblClick).toHaveBeenCalledWith("/project/README.md");
                    expect(props.onFocusEditor).not.toHaveBeenCalled();
                    dispose();
                });
            });

            it("F2 on a non-root item triggers onStartRename", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setSelected("/project/README.md");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("F2");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.onStartRename).toHaveBeenCalledWith("/project/README.md");
                    dispose();
                });
            });

            it("F2 on a root item (depth 0) is ignored", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setSelected("/project"); // depth 0 root
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("F2");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(false);
                    expect(props.onStartRename).not.toHaveBeenCalled();
                    dispose();
                });
            });

            it("F2 without onStartRename handler does nothing safely", () => {
                createRoot((dispose) => {
                    const props = makeProps({ onStartRename: undefined });
                    props.fake.setSelected("/project/README.md");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("F2");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(false);
                    dispose();
                });
            });

            it("Escape calls onFocusEditor", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("Escape");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.onFocusEditor).toHaveBeenCalled();
                    dispose();
                });
            });

            it("Escape without onFocusEditor does nothing safely", () => {
                createRoot((dispose) => {
                    const props = makeProps({ onFocusEditor: undefined });
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("Escape");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(false);
                    dispose();
                });
            });
        });

        describe("type-ahead search", () => {
            it("single character key selects matching row", () => {
                createRoot((dispose) => {
                    const props = makeProps();
                    props.fake.setSelected("/project");
                    const state = createFileTreeState(props);

                    const e = makeKeyboardEvent("r");
                    state.handleKeyDown(e);

                    expect(e.defaultPrevented).toBe(true);
                    expect(props.fake.calls.setSelectedPath).toHaveBeenCalledWith("/project/README.md");
                    dispose();
                });
            });

            it("cycles through multiple rows matching the same repeated letter", () => {
                createRoot((dispose) => {
                    const fake = makeFakeModel({
                        roots: [{ name: "root", path: "/root" }],
                        data: new Map([
                            [
                                "/root",
                                {
                                    phase: "loaded",
                                    entries: [
                                        { name: "apple.txt", is_dir: false } as DirEntry,
                                        { name: "avocado.txt", is_dir: false } as DirEntry,
                                    ],
                                },
                            ],
                        ]),
                        expanded: new Set(["/root"]),
                    });
                    const props = makeProps({ model: fake.model });
                    props.fake = fake;
                    fake.setSelected("/root");

                    const state = createFileTreeState(props);

                    state.handleKeyDown(makeKeyboardEvent("a"));
                    expect(fake.calls.setSelectedPath).toHaveBeenCalledWith("/root/apple.txt");

                    state.handleKeyDown(makeKeyboardEvent("a"));
                    expect(fake.calls.setSelectedPath).toHaveBeenCalledWith("/root/avocado.txt");
                    dispose();
                });
            });

            it("allows space to extend active type-ahead buffer instead of triggering action", () => {
                createRoot((dispose) => {
                    const fake = makeFakeModel({
                        roots: [{ name: "root", path: "/root" }],
                        data: new Map([
                            [
                                "/root",
                                {
                                    phase: "loaded",
                                    entries: [
                                        { name: "my folder", is_dir: true } as DirEntry,
                                    ],
                                },
                            ],
                        ]),
                        expanded: new Set(["/root"]),
                    });
                    const props = makeProps({ model: fake.model });
                    props.fake = fake;
                    fake.setSelected("/root");

                    const state = createFileTreeState(props);

                    // Type 'm'
                    state.handleKeyDown(makeKeyboardEvent("m"));
                    // Type 'y'
                    state.handleKeyDown(makeKeyboardEvent("y"));
                    // Type ' ' (space) within 500ms
                    state.handleKeyDown(makeKeyboardEvent(" "));

                    // Should NOT have called toggleExpand on the selected row
                    expect(fake.calls.toggleExpand).not.toHaveBeenCalled();
                    dispose();
                });
            });
        });

        it("handles (prevents and stops) single character key even when there is no matching item", () => {
            createRoot((dispose) => {
                const props = makeProps();
                props.fake.setSelected("/project");
                const state = createFileTreeState(props);

                const e = makeKeyboardEvent("z");
                const stopSpy = vi.spyOn(e, "stopPropagation");
                state.handleKeyDown(e);

                expect(e.defaultPrevented).toBe(true);
                expect(stopSpy).toHaveBeenCalled();
                // Selection did not change
                expect(props.fake.calls.setSelectedPath).not.toHaveBeenCalled();
                dispose();
            });
        });
    });
});
