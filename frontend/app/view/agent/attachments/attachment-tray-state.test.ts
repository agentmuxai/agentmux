// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";
import { createRoot, createSignal } from "solid-js";
import { createAttachmentTray, type AttachmentTrayProps } from "./attachment-tray-state";
import type { AttachmentDraft, DraftAttachment, RemovedAttachment } from "./attachment-draft";

type MockAttachmentDraft = AttachmentDraft & {
    updateItems: (val: DraftAttachment[] | ((prev: DraftAttachment[]) => DraftAttachment[])) => void;
    updateMaxFiles: (n: number) => void;
    updateMaxTotalBytes: (n: number) => void;
};

function createMockDraft(initialItems: DraftAttachment[] = []): MockAttachmentDraft {
    const [items, setItems] = createSignal<DraftAttachment[]>(initialItems);
    const [flashKey, setFlashKey] = createSignal<string | null>(null);
    const [maxFiles, setMaxFiles] = createSignal(128);
    const [maxTotalBytes, setMaxTotalBytes] = createSignal(1024 * 1024 * 1024);

    const draft = {
        items,
        flashKey,
        setFlashKey,
        maxFiles,
        maxTotalBytes,
        count: () => items().length,
        totalBytes: () => items().reduce((s, i) => s + i.bytes, 0),
        processingCount: () => items().filter((i) => i.status === "processing").length,
        remove(key: string): RemovedAttachment | null {
            const list = items();
            const position = list.findIndex((i) => i.key === key);
            if (position < 0) return null;
            const item = list[position];
            setItems((prev) => prev.filter((i) => i.key !== key));
            return { item, position };
        },
        removeAll(): RemovedAttachment[] {
            const list = items();
            setItems(() => []);
            return list.map((item, position) => ({ item, position }));
        },
        restore(removed: RemovedAttachment[]) {
            setItems((prev) => {
                const next = [...prev];
                for (const r of removed) {
                    next.splice(Math.min(r.position, next.length), 0, r.item);
                }
                return next;
            });
        },
        move(key: string, delta: number) {
            setItems((prev) => {
                const from = prev.findIndex((i) => i.key === key);
                const to = from + delta;
                if (from < 0 || to < 0 || to >= prev.length) return prev;
                const next = [...prev];
                const [it] = next.splice(from, 1);
                next.splice(to, 0, it);
                return next;
            });
        },
        clearAfterSend() {
            setItems(() => []);
        },
    } as unknown as AttachmentDraft;

    return Object.assign(draft, {
        updateItems: setItems,
        updateMaxFiles: setMaxFiles,
        updateMaxTotalBytes: setMaxTotalBytes,
    });
}

describe("createAttachmentTray", () => {
    let focusComposer: ReturnType<typeof vi.fn<() => void>>;
    let registerFocusLast: (fn: () => void) => void;
    let focusLastFn: (() => void) | undefined;

    beforeEach(() => {
        vi.clearAllMocks();
        vi.useFakeTimers();
        focusComposer = vi.fn<() => void>();
        registerFocusLast = (fn) => {
            focusLastFn = fn;
        };
    });

    it("toTileModel maps items and handles byteStage progress vs zero bytes", () => {
        createRoot((dispose) => {
            const items: DraftAttachment[] = [
                {
                    key: "k1",
                    name: "img.png",
                    bytes: 1000,
                    status: "ready" as const,
                    stage: "processing" as const,
                    doneBytes: 1000,
                    info: { id: "att-1", width: 800, height: 600, kind: "image" } as any,
                },
                {
                    key: "k2",
                    name: "doc.pdf",
                    bytes: 2000,
                    status: "processing",
                    stage: "uploading",
                    doneBytes: 1000,
                },
                {
                    key: "k3",
                    name: "zero.txt",
                    bytes: 0,
                    status: "processing",
                    stage: "uploading",
                    doneBytes: 0,
                },
                {
                    key: "k4",
                    name: "fail.bin",
                    bytes: 500,
                    status: "error",
                    stage: "processing",
                    doneBytes: 0,
                    error: "Upload failed: network error",
                },
            ];

            const draft = createMockDraft(items);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer(), registerFocusLast });

            const tiles = tray.tiles();
            expect(tiles).toHaveLength(4);

            // k1: ready image, processing stage has no progress bar
            expect(tiles[0].number).toBe(1);
            expect(tiles[0].name).toBe("img.png");
            expect(tiles[0].id).toBe("att-1");
            expect(tiles[0].status).toBe("ready");
            expect(tiles[0].progress).toBeUndefined();

            // k2: uploading stage with bytes > 0 has progress (1000 / 2000 = 0.5)
            expect(tiles[1].progress).toBe(0.5);

            // k3: zero bytes should not produce NaN progress; bytes must be > 0
            expect(tiles[2].bytes).toBe(0);
            expect(tiles[2].progress).toBeUndefined();

            // k4: error status with error message
            expect(tiles[3].status).toBe("error");
            expect(tiles[3].error).toBe("Upload failed: network error");

            dispose();
        });
    });

    it("summary and limit levels track count and byte thresholds", () => {
        createRoot((dispose) => {
            const draft = createMockDraft([
                { key: "k1", name: "a.png", bytes: 100 * 1024 * 1024, status: "ready", stage: "processing", doneBytes: 0 },
            ]);
            draft.updateMaxFiles(10);
            draft.updateMaxTotalBytes(200 * 1024 * 1024);

            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer() });
            expect(tray.level()).toBe("ok");
            expect(tray.summary()).toContain("1 image · 100.0 MB / 200.0 MB");

            // Warn on count (8 of 10 is >= 80% warn threshold)
            draft.updateItems([
                ...Array.from({ length: 8 }, (_, i) => ({
                    key: `k${i + 1}`,
                    name: `f${i + 1}.png`,
                    bytes: 1024,
                    status: "ready" as const,
                    stage: "processing" as const,
                    doneBytes: 0,
                })),
            ]);
            expect(tray.level()).toBe("warn");

            // Reset count to 1, warn on bytes (170MB of 200MB is >= 80% warn threshold)
            draft.updateItems([
                { key: "k1", name: "big.png", bytes: 170 * 1024 * 1024, status: "ready", stage: "processing", doneBytes: 0 },
            ]);
            expect(tray.level()).toBe("warn");

            // Over limit
            draft.updateItems([
                { key: "k1", name: "huge.png", bytes: 210 * 1024 * 1024, status: "ready", stage: "processing", doneBytes: 0 },
            ]);
            expect(tray.level()).toBe("over");

            dispose();
        });
    });

    it("tile row layout observes width via ResizeObserver and handles overflow collapse", async () => {
        await createRoot(async (dispose) => {
            const items = Array.from({ length: 10 }, (_, i) => ({
                key: `k${i + 1}`,
                name: `f${i + 1}.png`,
                bytes: 100,
                status: "ready",
                stage: "processing",
                doneBytes: 0,
            } as DraftAttachment));
            const draft = createMockDraft(items);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer() });

            expect(tray.layout().overflow).toBeGreaterThan(0);
            expect(tray.overflowTiles().length).toBeGreaterThan(0);
            expect(tray.overflowTiles().length).toBeLessThanOrEqual(4);

            // Expand
            tray.setExpanded(true);
            expect(tray.expanded()).toBe(true);

            // Reducing items so overflow drops to 0 automatically collapses expanded
            draft.updateItems([items[0]]);
            await Promise.resolve();
            expect(tray.layout().overflow).toBe(0);
            expect(tray.expanded()).toBe(false);

            // ResizeObserver observation
            let observerCb: any;
            const originalRO = window.ResizeObserver;
            window.ResizeObserver = class {
                constructor(cb: any) {
                    observerCb = cb;
                }
                observe() {}
                disconnect() {}
                unobserve() {}
            } as any;

            const ul = document.createElement("ul");
            tray.observeList(ul);

            // Trigger resize to narrow width
            observerCb([{ contentRect: { width: 300 } }]);
            expect(tray.layout().visible).toBeGreaterThan(0);

            // Trigger resize with missing contentRect width falls back to 600px
            observerCb([{ contentRect: {} as any }]);
            expect(Number.isNaN(tray.layout().visible)).toBe(false);
            expect(tray.layout().visible).toBeGreaterThan(0);

            // When ResizeObserver is undefined, observeList returns early without error
            delete (window as any).ResizeObserver;
            expect(() => tray.observeList(ul)).not.toThrow();

            window.ResizeObserver = originalRO;
            dispose();
        });
    });

    it("batch announcements announce adding items and announce ready or failed upon completion", async () => {
        await createRoot(async (dispose) => {
            const draft = createMockDraft([]);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer() });

            // Initially empty
            expect(tray.announcement()).toBe("");

            // Adding items in processing state
            draft.updateItems([
                { key: "k1", name: "1.png", bytes: 100, status: "processing", stage: "uploading", doneBytes: 0 },
                { key: "k2", name: "2.png", bytes: 100, status: "processing", stage: "uploading", doneBytes: 0 },
            ]);
            await Promise.resolve();
            expect(tray.announcement()).toBe("Adding 2 images.");

            // Processing completes: 1 ready, 1 error
            draft.updateItems([
                { key: "k1", name: "1.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 100 },
                { key: "k2", name: "2.png", bytes: 100, status: "error", stage: "processing", doneBytes: 0, error: "fail" },
            ]);
            await Promise.resolve();
            expect(tray.announcement()).toBe("1 image ready, 1 failed.");

            // Add another processing item
            draft.updateItems((prev: any) => [
                ...prev,
                { key: "k3", name: "3.png", bytes: 100, status: "processing", stage: "uploading", doneBytes: 0 },
            ]);
            await Promise.resolve();
            expect(tray.announcement()).toBe("Adding 1 image.");

            // All succeed
            draft.updateItems([
                { key: "k1", name: "1.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 100 },
                { key: "k2", name: "2.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 100 },
                { key: "k3", name: "3.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 100 },
            ]);
            await Promise.resolve();
            expect(tray.announcement()).toBe("3 images ready.");

            dispose();
        });
    });

    it("removing a tile moves focus to right neighbour, or left neighbour when removing the last tile", async () => {
        await createRoot(async (dispose) => {
            const items: DraftAttachment[] = [
                { key: "k1", name: "first.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
                { key: "k2", name: "middle.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
                { key: "k3", name: "last.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
            ];
            const draft = createMockDraft(items);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer(), registerFocusLast });

            // Mock DOM element refs for tiles
            const focusedKeys: string[] = [];
            const createStubLi = (key: string) => {
                const li = document.createElement("li");
                const btn = document.createElement("button");
                btn.className = "agent-attachment-tile__main";
                btn.focus = () => focusedKeys.push(key);
                li.appendChild(btn);
                return li;
            };

            tray.tileEls.set("k1", createStubLi("k1"));
            tray.tileEls.set("k2", createStubLi("k2"));
            tray.tileEls.set("k3", createStubLi("k3"));

            // Remove middle tile (k2): neighbour is idx+1 (k3)
            tray.removeTile("k2", true);
            await Promise.resolve();
            expect(tray.announcement()).toBe("Removed middle.png.");
            expect(tray.undo()?.label).toBe("Removed middle.png");
            expect(focusedKeys).toEqual(["k3"]);

            // Remove last tile (k3): neighbour is idx-1 (k1)
            tray.removeTile("k3", true);
            await Promise.resolve();
            expect(tray.announcement()).toBe("Removed last.png.");
            expect(focusedKeys).toEqual(["k3", "k1"]);

            // Remove remaining tile (k1): no neighbour, focuses composer
            tray.removeTile("k1", true);
            await Promise.resolve();
            expect(focusComposer).toHaveBeenCalled();

            dispose();
        });
    });

    it("removeTile returns early and does not set undo or announcement when key is not found", () => {
        createRoot((dispose) => {
            const draft = createMockDraft([
                { key: "k1", name: "a.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
            ]);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer() });

            tray.removeTile("non-existent-key", false);

            expect(tray.undo()).toBeNull();
            expect(tray.announcement()).toBe("");
            expect(draft.count()).toBe(1);

            dispose();
        });
    });

    it("undo timer dismisses after 6000ms, paused by hover/focus, and can be dismissed immediately", () => {
        createRoot((dispose) => {
            const draft = createMockDraft([
                { key: "k1", name: "a.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
                { key: "k2", name: "b.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
            ]);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer() });

            tray.removeTile("k1", false);
            expect(tray.undo()).not.toBeNull();

            // Advance 3000ms - undo is still active
            vi.advanceTimersByTime(3000);
            expect(tray.undo()).not.toBeNull();

            // Pause undo (hover/focus)
            tray.undoState.pause();
            vi.advanceTimersByTime(4000);
            expect(tray.undo()).not.toBeNull();

            // Resume undo - now timer completes after remaining window
            tray.undoState.resume();
            vi.advanceTimersByTime(6000);
            expect(tray.undo()).toBeNull();

            // Second removal and immediate dismissal
            tray.removeTile("k2", false);
            expect(tray.undo()).not.toBeNull();
            tray.undoState.dismiss();
            expect(tray.undo()).toBeNull();

            dispose();
        });
    });

    it("clearAll removes all items, starts undo, announces count, and returns early on empty tray", () => {
        createRoot((dispose) => {
            const draft = createMockDraft([
                { key: "k1", name: "1.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
                { key: "k2", name: "2.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
            ]);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer() });

            tray.clearAll();
            expect(draft.count()).toBe(0);
            expect(tray.undo()?.label).toBe("Removed 2 images");
            expect(tray.announcement()).toBe("Removed 2 images.");
            expect(focusComposer).toHaveBeenCalled();

            // Calling clearAll on already empty tray does nothing
            focusComposer.mockClear();
            tray.undoState.dismiss();
            tray.clearAll();
            expect(tray.undo()).toBeNull();
            expect(focusComposer).not.toHaveBeenCalled();

            dispose();
        });
    });

    it("onTileKeyDown handles Backspace, Escape, and arrow navigation at boundaries", async () => {
        await createRoot(async (dispose) => {
            const items: DraftAttachment[] = [
                { key: "k1", name: "1.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
                { key: "k2", name: "2.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
            ];
            const draft = createMockDraft(items);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer(), registerFocusLast });

            const focusedKeys: string[] = [];
            const createStubLi = (key: string) => {
                const li = document.createElement("li");
                const btn = document.createElement("button");
                btn.className = "agent-attachment-tile__main";
                btn.focus = () => focusedKeys.push(key);
                li.appendChild(btn);
                return li;
            };

            tray.tileEls.set("k1", createStubLi("k1"));
            tray.tileEls.set("k2", createStubLi("k2"));

            // Escape key returns focus to composer
            const escEvent = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
            tray.onTileKeyDown("k1")(escEvent);
            expect(escEvent.defaultPrevented).toBe(true);
            expect(focusComposer).toHaveBeenCalled();

            // ArrowLeft on first tile (index 0) stays at index 0 (k1)
            const leftEvent = new KeyboardEvent("keydown", { key: "ArrowLeft", cancelable: true });
            tray.onTileKeyDown("k1")(leftEvent);
            expect(focusedKeys).toEqual(["k1"]);

            // ArrowRight on last tile (index 1) falls off and focuses composer
            focusComposer.mockClear();
            const rightEvent = new KeyboardEvent("keydown", { key: "ArrowRight", cancelable: true });
            tray.onTileKeyDown("k2")(rightEvent);
            expect(focusComposer).toHaveBeenCalled();

            // Alt+ArrowRight moves tile and announces move
            const altRightEvent = new KeyboardEvent("keydown", { key: "ArrowRight", altKey: true, cancelable: true });
            tray.onTileKeyDown("k1")(altRightEvent);
            expect(altRightEvent.defaultPrevented).toBe(true);
            expect(draft.items()[1].key).toBe("k1");
            expect(tray.announcement()).toContain("Moved");
            await Promise.resolve();

            // Backspace removes tile
            const bsEvent = new KeyboardEvent("keydown", { key: "Backspace", cancelable: true });
            tray.onTileKeyDown("k1")(bsEvent);
            await Promise.resolve();
            expect(draft.count()).toBe(1);

            dispose();
        });
    });

    it("lightbox items map 1-based number, pending status, and metadata", () => {
        createRoot((dispose) => {
            const draft = createMockDraft([
                { key: "k1", name: "1.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
                { key: "k2", name: "2.png", bytes: 200, status: "processing", stage: "uploading", doneBytes: 50 },
            ]);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer() });

            const items = tray.lightboxItems();
            expect(items).toHaveLength(2);
            expect(items[0].number).toBe(1);
            expect(items[0].pending).toBe(false);
            expect(items[1].number).toBe(2);
            expect(items[1].pending).toBe(true);

            dispose();
        });
    });

    it("registerFocusLast focuses the last tile in shown list", () => {
        createRoot((dispose) => {
            const draft = createMockDraft([
                { key: "k1", name: "1.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
                { key: "k2", name: "2.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
            ]);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer(), registerFocusLast });

            let focusedKey = "";
            const createStubLi = (key: string) => {
                const li = document.createElement("li");
                const btn = document.createElement("button");
                btn.className = "agent-attachment-tile__main";
                btn.focus = () => { focusedKey = key; };
                li.appendChild(btn);
                return li;
            };
            tray.tileEls.set("k1", createStubLi("k1"));
            tray.tileEls.set("k2", createStubLi("k2"));

            expect(focusLastFn).toBeDefined();
            focusLastFn!();
            expect(focusedKey).toBe("k2");

            dispose();
        });
    });

    it("removeFromLightbox adjusts lightboxIndex and closes when empty", () => {
        createRoot((dispose) => {
            const draft = createMockDraft([
                { key: "k1", name: "1.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
                { key: "k2", name: "2.png", bytes: 100, status: "ready", stage: "processing", doneBytes: 0 },
            ]);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer() });

            tray.setLightboxIndex(1);
            expect(tray.lightboxItems()).toHaveLength(2);

            // Removing k2 clamps index to 0
            tray.removeFromLightbox("k2");
            expect(draft.count()).toBe(1);
            expect(tray.lightboxIndex()).toBe(0);

            // Removing last item closes lightbox (sets index null)
            tray.removeFromLightbox("k1");
            expect(draft.count()).toBe(0);
            expect(tray.lightboxIndex()).toBeNull();

            dispose();
        });
    });

    it("a narrow list (300) shows fewer tiles than a wide one (2000)", () => {
        createRoot((dispose) => {
            const items = Array.from({ length: 25 }, (_, i) => ({
                key: `k${i + 1}`,
                name: `f${i + 1}.png`,
                bytes: 100,
                status: "ready" as const,
                stage: "processing" as const,
                doneBytes: 0,
            }));
            const draft = createMockDraft(items);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer() });

            let observerCb: any;
            const originalRO = window.ResizeObserver;
            window.ResizeObserver = class {
                constructor(cb: any) {
                    observerCb = cb;
                }
                observe() {}
                disconnect() {}
                unobserve() {}
            } as any;

            const ul = document.createElement("ul");
            tray.observeList(ul);

            // Width 300
            observerCb([{ contentRect: { width: 300 } }]);
            const narrowVisible = tray.layout().visible;

            // Width 2000
            observerCb([{ contentRect: { width: 2000 } }]);
            const wideVisible = tray.layout().visible;

            expect(narrowVisible).toBeLessThan(wideVisible);

            window.ResizeObserver = originalRO;
            dispose();
        });
    });

    it("setExpanded(true) with overflow: every tile is in shownKeys()", () => {
        createRoot((dispose) => {
            const items = Array.from({ length: 15 }, (_, i) => ({
                key: `k${i + 1}`,
                name: `f${i + 1}.png`,
                bytes: 100,
                status: "ready" as const,
                stage: "processing" as const,
                doneBytes: 0,
            }));
            const draft = createMockDraft(items);
            const tray = createAttachmentTray({ draft, focusComposer: () => focusComposer() });

            expect(tray.layout().overflow).toBeGreaterThan(0);
            expect(tray.shownKeys().length).toBe(tray.layout().visible);
            expect(tray.shownKeys().length).toBeLessThan(items.length);

            tray.setExpanded(true);
            expect(tray.shownKeys()).toEqual(items.map((i) => i.key));

            dispose();
        });
    });
});
