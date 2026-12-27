// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";
import { createRoot, createSignal } from "solid-js";
import { useHistoryFollowing } from "./history-following";
import { useHistoryNavigation } from "./history-navigation";
import { HISTORY_PAGE, type HistoryReader } from "./history-reader-state";
import { RpcApi } from "@/app/store/rpc-api";
import type { HistoryAt } from "./history-start-at";

vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        BlockfileReadRangeCommand: vi.fn(),
        HistoryLocateCommand: vi.fn(),
    },
}));

function createMockReader(initialMode: "live" | "jumped" | "archive" = "jumped"): {
    reader: HistoryReader;
    setStartAt: (at: unknown) => void;
    dispose: () => void;
} {
    let disposeFn: () => void = () => {};
    let setStartAtFn: (at: unknown) => void = () => {};

    const reader = createRoot((dispose) => {
        disposeFn = dispose;
        const [mode, setMode] = createSignal<"live" | "jumped" | "archive">(initialMode);
        const [archiveZone, setArchiveZone] = createSignal<string | null>(null);
        const [endLine, setEndLine] = createSignal(100);
        const [totalLines, setTotalLines] = createSignal(1000);
        const [loadingOlder, setLoadingOlder] = createSignal(false);
        const [loadError, setLoadError] = createSignal<string | null>(null);
        const [landing, setLanding] = createSignal(false);
        const [startAt, setStartAt] = createSignal<unknown>(undefined);
        setStartAtFn = setStartAt;

        const mockReader = {
            mode,
            setMode,
            archiveZone,
            setArchiveZone,
            endLine,
            setEndLine,
            totalLines,
            setTotalLines,
            loadingOlder,
            setLoadingOlder,
            loadError,
            setLoadError,
            landing,
            setLanding,
            loadSeq: 1,
            placeSeq: 0,
            readBlockId: "block-hist-1",
            disposed: false,
            src: vi.fn(() => {
                const z = archiveZone();
                return z ? { archive_zone: z } : {};
            }),
            stampsOf: vi.fn((resp: any) => resp.lines?.map((_: any, i: number) => 1000 + i) ?? []),
            parser: {
                feed: vi.fn(),
            },
            accLines: [] as string[],
            accStamps: [] as number[],
            act: {
                publishNow: vi.fn(),
                load: vi.fn().mockResolvedValue(undefined),
                loadStatic: vi.fn().mockResolvedValue(undefined),
            } as any,
            scrollToBottom: vi.fn(),
            forgetLanding: vi.fn(),
            landOnNewest: vi.fn(),
            props: {
                startAt,
                onStartAtApplied: vi.fn(),
                outputFormat: () => "plain",
            },
        } as unknown as HistoryReader;

        useHistoryFollowing(mockReader);
        useHistoryNavigation(mockReader);
        return mockReader;
    });

    return { reader, setStartAt: setStartAtFn, dispose: disposeFn };
}

describe("useHistoryNavigation", () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    describe("loadNewer", () => {
        it("returns immediately without reading if mode is live", async () => {
            const { reader, dispose } = createMockReader("live");
            await reader.act.loadNewer();
            expect(RpcApi.BlockfileReadRangeCommand).not.toHaveBeenCalled();
            dispose();
        });

        it("returns immediately if loadingOlder is already true", async () => {
            const { reader, dispose } = createMockReader("jumped");
            reader.setLoadingOlder(true);
            await reader.act.loadNewer();
            expect(RpcApi.BlockfileReadRangeCommand).not.toHaveBeenCalled();
            dispose();
        });

        it("returns immediately if from >= total", async () => {
            const { reader, dispose } = createMockReader("jumped");
            reader.setEndLine(1000);
            reader.setTotalLines(1000);
            await reader.act.loadNewer();
            expect(RpcApi.BlockfileReadRangeCommand).not.toHaveBeenCalled();

            reader.setEndLine(1050);
            await reader.act.loadNewer();
            expect(RpcApi.BlockfileReadRangeCommand).not.toHaveBeenCalled();
            dispose();
        });

        it("reads next page with correct offset and limit bounded by HISTORY_PAGE", async () => {
            const { reader, dispose } = createMockReader("jumped");
            reader.setEndLine(200);
            reader.setTotalLines(5000); // 4800 lines remaining, exceeds HISTORY_PAGE (3000)

            let wasLoadingOlder = false;
            vi.mocked(RpcApi.BlockfileReadRangeCommand).mockImplementationOnce(async () => {
                wasLoadingOlder = reader.loadingOlder();
                return { lines: ["line200", "line201"] } as any;
            });

            await reader.act.loadNewer();

            expect(wasLoadingOlder).toBe(true);
            expect(RpcApi.BlockfileReadRangeCommand).toHaveBeenCalledWith(
                expect.anything(),
                {
                    block_id: "block-hist-1",
                    filename: "output",
                    offset: 200,
                    limit: HISTORY_PAGE,
                },
                { timeout: 15_000 }
            );
            expect(reader.parser.feed).toHaveBeenCalledWith(["line200", "line201"], [1000, 1001]);
            expect(reader.accLines).toEqual(["line200", "line201"]);
            expect(reader.accStamps).toEqual([1000, 1001]);
            expect(reader.act.publishNow).toHaveBeenCalled();
            expect(reader.endLine()).toBe(202);
            expect(reader.loadingOlder()).toBe(false);
            dispose();
        });

        it("bounds limit to total - from when remaining lines are fewer than HISTORY_PAGE", async () => {
            const { reader, dispose } = createMockReader("jumped");
            reader.setEndLine(900);
            reader.setTotalLines(1000); // only 100 remaining

            vi.mocked(RpcApi.BlockfileReadRangeCommand).mockResolvedValueOnce({
                lines: Array.from({ length: 100 }, (_, i) => `line${900 + i}`),
            } as any);

            await reader.act.loadNewer();

            expect(RpcApi.BlockfileReadRangeCommand).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({
                    offset: 900,
                    limit: 100,
                }),
                expect.anything()
            );
            expect(reader.endLine()).toBe(1000);
            dispose();
        });

        it("forwards archive_zone from src when in archive mode", async () => {
            const { reader, dispose } = createMockReader("archive");
            reader.setArchiveZone("zone-abc");
            reader.setEndLine(0);
            reader.setTotalLines(500);

            vi.mocked(RpcApi.BlockfileReadRangeCommand).mockResolvedValueOnce({
                lines: ["a1"],
            } as any);

            await reader.act.loadNewer();

            expect(RpcApi.BlockfileReadRangeCommand).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({
                    archive_zone: "zone-abc",
                }),
                expect.anything()
            );
            dispose();
        });

        it("discards response if loadSeq changed during read or reader is disposed", async () => {
            const { reader, dispose } = createMockReader("jumped");
            reader.setEndLine(100);
            reader.setTotalLines(1000);

            // Test loadSeq mismatch
            vi.mocked(RpcApi.BlockfileReadRangeCommand).mockImplementationOnce(async () => {
                reader.loadSeq = 2; // Sequence advanced while reading
                return { lines: ["stale"] } as any;
            });

            await reader.act.loadNewer();

            expect(reader.parser.feed).not.toHaveBeenCalled();
            expect(reader.act.publishNow).not.toHaveBeenCalled();
            expect(reader.endLine()).toBe(100);

            // Test disposed
            reader.loadSeq = 3;
            vi.mocked(RpcApi.BlockfileReadRangeCommand).mockImplementationOnce(async () => {
                reader.disposed = true;
                return { lines: ["stale2"] } as any;
            });

            await reader.act.loadNewer();
            expect(reader.parser.feed).not.toHaveBeenCalled();

            dispose();
        });

        it("falls back to empty lines when resp.lines is null or undefined", async () => {
            const { reader, dispose } = createMockReader("jumped");
            reader.setEndLine(100);
            reader.setTotalLines(1000);

            vi.mocked(RpcApi.BlockfileReadRangeCommand).mockResolvedValueOnce({} as any);

            await reader.act.loadNewer();

            expect(reader.parser.feed).toHaveBeenCalledWith([], []);
            expect(reader.endLine()).toBe(100);
            dispose();
        });

        it("catches read errors non-fatally and resets loadingOlder", async () => {
            const { reader, dispose } = createMockReader("jumped");
            vi.mocked(RpcApi.BlockfileReadRangeCommand).mockRejectedValueOnce(new Error("RPC timeout"));

            await reader.act.loadNewer();

            expect(reader.loadingOlder()).toBe(false);
            expect(reader.act.publishNow).not.toHaveBeenCalled();
            dispose();
        });
    });

    describe("backToLatest", () => {
        it("sets mode live, clears archiveZone, calls load, and scrolls to bottom", async () => {
            const { reader, dispose } = createMockReader("archive");
            reader.setArchiveZone("arch-1");

            await reader.act.backToLatest();

            expect(reader.mode()).toBe("live");
            expect(reader.archiveZone()).toBeNull();
            expect(reader.act.load).toHaveBeenCalled();
            expect(reader.scrollToBottom).toHaveBeenCalledWith("history-back-to-latest");
            dispose();
        });
    });

    describe("openArchive", () => {
        it("redirects to backToLatest if zone is null or empty", async () => {
            const { reader, dispose } = createMockReader("archive");
            reader.setArchiveZone("arch-1");

            reader.act.openArchive(null);
            await Promise.resolve();

            expect(reader.mode()).toBe("live");
            expect(reader.archiveZone()).toBeNull();
            expect(reader.act.load).toHaveBeenCalled();
            expect(reader.scrollToBottom).toHaveBeenCalledWith("history-back-to-latest");

            reader.setMode("archive");
            reader.setArchiveZone("arch-2");
            reader.act.openArchive("");
            await Promise.resolve();

            expect(reader.mode()).toBe("live");
            expect(reader.archiveZone()).toBeNull();
            dispose();
        });

        it("sets archiveZone, sets mode to archive, and triggers loadStatic", () => {
            const { reader, dispose } = createMockReader("jumped");

            reader.act.openArchive("arch-99");

            expect(reader.archiveZone()).toBe("arch-99");
            expect(reader.mode()).toBe("archive");
            expect(reader.act.loadStatic).toHaveBeenCalledWith();
            dispose();
        });
    });

    describe("jumpTo", () => {
        it("sets mode to jumped and calls loadStatic with line if mode is not archive", () => {
            const { reader, dispose } = createMockReader("live");

            reader.act.jumpTo(450);

            expect(reader.mode()).toBe("jumped");
            expect(reader.act.loadStatic).toHaveBeenCalledWith(450);
            dispose();
        });

        it("preserves archive mode when jumpTo is called while in archive mode", () => {
            const { reader, dispose } = createMockReader("archive");
            reader.setArchiveZone("arch-keep");

            reader.act.jumpTo(250);

            expect(reader.mode()).toBe("archive");
            expect(reader.archiveZone()).toBe("arch-keep");
            expect(reader.act.loadStatic).toHaveBeenCalledWith(250);
            dispose();
        });
    });

    describe("useStartAt / openAt", () => {
        it("ignores startAt when value cannot be parsed or n is unchanged", async () => {
            const { reader, setStartAt, dispose } = createMockReader();

            setStartAt(null);
            await Promise.resolve();
            expect(RpcApi.HistoryLocateCommand).not.toHaveBeenCalled();

            setStartAt({ invalid: "prop" });
            await Promise.resolve();
            expect(RpcApi.HistoryLocateCommand).not.toHaveBeenCalled();

            // First valid request with n = 100
            vi.mocked(RpcApi.HistoryLocateCommand).mockResolvedValueOnce({ line: 50 } as any);
            setStartAt({ at_byte: 123, n: 100 });
            await Promise.resolve();
            await Promise.resolve();
            expect(RpcApi.HistoryLocateCommand).toHaveBeenCalledTimes(1);

            // Re-send with unchanged n = 100
            setStartAt({ at_byte: 123, n: 100 });
            await Promise.resolve();
            await Promise.resolve();
            // Call count remains 1 because n was already applied
            expect(RpcApi.HistoryLocateCommand).toHaveBeenCalledTimes(1);

            dispose();
        });

        it("locates line by at_byte and loads static line when byte is given", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            vi.mocked(RpcApi.HistoryLocateCommand).mockResolvedValueOnce({ line: 320 } as any);

            setStartAt({ at_byte: 12345, n: 1 });
            await Promise.resolve();
            await Promise.resolve();

            expect(reader.forgetLanding).toHaveBeenCalled();
            expect(reader.landing()).toBe(false);
            expect(RpcApi.HistoryLocateCommand).toHaveBeenCalledWith(
                expect.anything(),
                {
                    block_id: "block-hist-1",
                    at_byte: 12345,
                }
            );
            expect(reader.archiveZone()).toBeNull();
            expect(reader.mode()).toBe("jumped");
            expect(reader.act.loadStatic).toHaveBeenCalledWith(320);
            expect(reader.props.onStartAtApplied).toHaveBeenCalled();

            dispose();
        });

        it("locates line by at_ms when at_byte is not present", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            vi.mocked(RpcApi.HistoryLocateCommand).mockResolvedValueOnce({ line: 150 } as any);

            setStartAt({ at_ms: 1700000000, n: 2 });
            await Promise.resolve();
            await Promise.resolve();

            expect(RpcApi.HistoryLocateCommand).toHaveBeenCalledWith(
                expect.anything(),
                {
                    block_id: "block-hist-1",
                    at_ms: 1700000000,
                }
            );
            expect(reader.mode()).toBe("jumped");
            expect(reader.act.loadStatic).toHaveBeenCalledWith(150);
            dispose();
        });

        it("sets mode to archive when zone is present and not :current", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            vi.mocked(RpcApi.HistoryLocateCommand).mockResolvedValueOnce({ line: 80 } as any);

            setStartAt({ at_byte: 500, zone: "agent:a1:archive:123", n: 3 });
            await Promise.resolve();
            await Promise.resolve();

            expect(RpcApi.HistoryLocateCommand).toHaveBeenCalledWith(
                expect.anything(),
                {
                    block_id: "block-hist-1",
                    archive_zone: "agent:a1:archive:123",
                    at_byte: 500,
                }
            );
            expect(reader.archiveZone()).toBe("agent:a1:archive:123");
            expect(reader.mode()).toBe("archive");
            expect(reader.act.loadStatic).toHaveBeenCalledWith(80);
            dispose();
        });

        it("ignores zone ending with :current and treats it as jumped current conversation", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            vi.mocked(RpcApi.HistoryLocateCommand).mockResolvedValueOnce({ line: 95 } as any);

            setStartAt({ at_byte: 600, zone: "agent:a1:current", n: 4 });
            await Promise.resolve();
            await Promise.resolve();

            expect(RpcApi.HistoryLocateCommand).toHaveBeenCalledWith(
                expect.anything(),
                {
                    block_id: "block-hist-1",
                    at_byte: 600,
                }
            );
            expect(reader.archiveZone()).toBeNull();
            expect(reader.mode()).toBe("jumped");
            dispose();
        });

        it("aborts openAt without setting mode if disposed while locate is in flight", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            vi.mocked(RpcApi.HistoryLocateCommand).mockImplementationOnce(async () => {
                reader.disposed = true;
                return { line: 50 } as any;
            });

            setStartAt({ at_byte: 100, n: 5 });
            await Promise.resolve();
            await Promise.resolve();

            expect(reader.act.loadStatic).not.toHaveBeenCalled();
            expect(reader.props.onStartAtApplied).toHaveBeenCalled();
            dispose();
        });

        it("records loadError and calls onStartAtApplied when locate fails", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            vi.mocked(RpcApi.HistoryLocateCommand).mockRejectedValueOnce(new Error("Block not found"));

            setStartAt({ at_byte: 100, n: 6 });
            await Promise.resolve();
            await Promise.resolve();

            expect(reader.loadError()).toBe("Block not found");
            expect(reader.props.onStartAtApplied).toHaveBeenCalled();
            dispose();
        });
    });

    describe("useStartAt / openBefore", () => {
        it("sets landing true and loads static line + LINES_PAST_LANDING when at_line is provided", async () => {
            const { reader, setStartAt, dispose } = createMockReader();

            setStartAt({ prompt: "before", at_line: 400, n: 10 });
            await Promise.resolve();
            await Promise.resolve();
            await Promise.resolve();

            expect(reader.landing()).toBe(true);
            expect(reader.mode()).toBe("jumped");
            expect(reader.archiveZone()).toBeNull();
            // LINES_PAST_LANDING is 600 -> 400 + 600 = 1000
            expect(reader.act.loadStatic).toHaveBeenCalledWith(1000, { stay: true });
            expect(reader.landOnNewest).toHaveBeenCalledWith(400, undefined);
            expect(reader.props.onStartAtApplied).toHaveBeenCalled();
            expect(typeof reader.act.again).toBe("function");

            dispose();
        });

        it("locates line via RPC when at_line is undefined, at_ms is given, and not in archive", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            vi.mocked(RpcApi.HistoryLocateCommand).mockResolvedValueOnce({ line: 250 } as any);

            setStartAt({ prompt: "before", at_ms: 1700000000, n: 11 });
            await Promise.resolve();
            await Promise.resolve();
            await Promise.resolve();

            expect(RpcApi.HistoryLocateCommand).toHaveBeenCalledWith(
                expect.anything(),
                {
                    block_id: "block-hist-1",
                    at_ms: 1700000000,
                }
            );
            expect(reader.act.loadStatic).toHaveBeenCalledWith(850, { stay: true }); // 250 + 600
            expect(reader.landOnNewest).toHaveBeenCalledWith(250, undefined);
            dispose();
        });

        it("loads with line undefined when neither at_line nor at_ms is given", async () => {
            const { reader, setStartAt, dispose } = createMockReader();

            setStartAt({ prompt: "before", n: 12 });
            await Promise.resolve();
            await Promise.resolve();
            await Promise.resolve();

            expect(RpcApi.HistoryLocateCommand).not.toHaveBeenCalled();
            expect(reader.act.loadStatic).toHaveBeenCalledWith(undefined, { stay: true });
            expect(reader.landOnNewest).toHaveBeenCalledWith(undefined, undefined);
            dispose();
        });

        it("does not locate by at_ms if archive is specified", async () => {
            const { reader, setStartAt, dispose } = createMockReader();

            setStartAt({ prompt: "before", at_ms: 1700000000, zone: "arch-1", n: 13 });
            await Promise.resolve();
            await Promise.resolve();
            await Promise.resolve();

            expect(RpcApi.HistoryLocateCommand).not.toHaveBeenCalled();
            expect(reader.mode()).toBe("archive");
            expect(reader.archiveZone()).toBe("arch-1");
            expect(reader.act.loadStatic).toHaveBeenCalledWith(undefined, { stay: true });
            dispose();
        });

        it("cancels openBefore if disposed before loadStatic", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            reader.disposed = true;

            setStartAt({ prompt: "before", at_line: 100, n: 14 });
            await Promise.resolve();
            await Promise.resolve();

            expect(reader.act.loadStatic).not.toHaveBeenCalled();
            dispose();
        });

        it("cancels openBefore if superseded by a newer open request and lands the newer one", async () => {
            const { reader, setStartAt, dispose } = createMockReader();

            let resolveFirst: () => void = () => {};
            vi.mocked(reader.act.loadStatic).mockImplementationOnce(() => new Promise((r) => { resolveFirst = r; }));

            setStartAt({ prompt: "before", at_line: 100, n: 15 });
            await Promise.resolve();

            // Fire second request before first loadStatic finishes
            setStartAt({ prompt: "before", at_line: 200, n: 16 });
            await Promise.resolve();

            resolveFirst();
            await Promise.resolve();
            await Promise.resolve();

            // landOnNewest should not be called with the superseded line 100, but lands line 200
            expect(reader.landOnNewest).not.toHaveBeenCalledWith(100, undefined);
            expect(reader.landOnNewest).toHaveBeenCalledWith(200, undefined);
            dispose();
        });

        it("sets landing false if loadError exists or landOnNewest is missing", async () => {
            // Case 1: landOnNewest is missing, loadError is null
            const { reader: reader1, setStartAt: setStartAt1, dispose: dispose1 } = createMockReader();
            (reader1 as any).landOnNewest = undefined;

            let wasLandingInFlight1 = false;
            vi.mocked(reader1.act.loadStatic).mockImplementationOnce(async () => {
                wasLandingInFlight1 = reader1.landing();
            });

            setStartAt1({ prompt: "before", at_line: 300, n: 17 });
            await Promise.resolve();
            await Promise.resolve();
            await Promise.resolve();

            expect(wasLandingInFlight1).toBe(true);
            expect(reader1.landing()).toBe(false);
            dispose1();

            // Case 2: loadError is set before loadStatic completes, landOnNewest is present
            const { reader: reader2, setStartAt: setStartAt2, dispose: dispose2 } = createMockReader();
            let wasLandingInFlight2 = false;
            vi.mocked(reader2.act.loadStatic).mockImplementationOnce(async () => {
                wasLandingInFlight2 = reader2.landing();
                reader2.setLoadError("prior error");
            });

            setStartAt2({ prompt: "before", at_line: 300, n: 18 });
            await Promise.resolve();
            await Promise.resolve();
            await Promise.resolve();

            expect(wasLandingInFlight2).toBe(true);
            expect(reader2.landing()).toBe(false);
            expect(reader2.landOnNewest).not.toHaveBeenCalled();
            dispose2();
        });

        it("ignores loadStatic error if disposed or superseded in openBefore", async () => {
            // Disposed during loadStatic failure
            const { reader: r1, setStartAt: setStartAt1, dispose: dispose1 } = createMockReader();
            vi.mocked(r1.act.loadStatic).mockImplementationOnce(async () => {
                r1.disposed = true;
                throw new Error("fail after disposed");
            });

            setStartAt1({ prompt: "before", at_line: 100, n: 19 });
            await Promise.resolve();
            await Promise.resolve();
            await Promise.resolve();

            expect(r1.loadError()).toBeNull();
            dispose1();

            // Superseded during loadStatic failure
            const { reader: r2, setStartAt: setStartAt2, dispose: dispose2 } = createMockReader();
            let rejectFirst: (err: any) => void = () => {};
            vi.mocked(r2.act.loadStatic).mockImplementationOnce(() => new Promise((_, rej) => { rejectFirst = rej; }));

            setStartAt2({ prompt: "before", at_line: 100, n: 20 });
            await Promise.resolve();

            // Fire newer request that increments opened
            setStartAt2({ prompt: "before", at_line: 200, n: 21 });
            await Promise.resolve();

            rejectFirst(new Error("first superseded failed"));
            await Promise.resolve();
            await Promise.resolve();

            expect(r2.loadError()).toBeNull();
            dispose2();
        });

        it("handles loadStatic failure in openBefore by setting loadError and landing false", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            vi.mocked(reader.act.loadStatic).mockRejectedValueOnce(new Error("Static load failed"));

            setStartAt({ prompt: "before", at_line: 300, n: 18 });
            await Promise.resolve();
            await Promise.resolve();
            await Promise.resolve();

            expect(reader.loadError()).toBe("Static load failed");
            expect(reader.landing()).toBe(false);
            expect(reader.props.onStartAtApplied).toHaveBeenCalled();

            // Calling again retries openBefore
            vi.mocked(reader.act.loadStatic).mockImplementationOnce(async () => void reader.setLoadError(null));
            const left = () => false;
            const againRes = await reader.act.again(left);
            expect(againRes).toBe(true);
            expect(reader.landOnNewest).toHaveBeenCalledWith(300, left);
            expect(reader.act.loadStatic).toHaveBeenCalledTimes(2);
            expect(reader.act.loadStatic).toHaveBeenLastCalledWith(900, { stay: true });

            dispose();
        });
    });

    describe("useStartAt / the newest position asked for wins", () => {
        const settle = () => new Promise<void>((r) => setTimeout(r));
        /** A lookup that answers when the test says so. */
        const slowLocate = () => {
            let answer: (line: number) => void = () => {};
            let fail: (message: string) => void = () => {};
            vi.mocked(RpcApi.HistoryLocateCommand).mockImplementationOnce(
                () =>
                    new Promise((resolve, reject) => {
                        answer = (line) => resolve({ line } as any);
                        fail = (message) => reject(new Error(message));
                    })
            );
            return { answer: (line: number) => answer(line), fail: (message: string) => fail(message) };
        };

        it("stays on the second of two positions when the first is located last", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            const first = slowLocate();
            const second = slowLocate();
            setStartAt({ at_byte: 100, zone: "arch-1", n: 30 });
            setStartAt({ at_byte: 200, n: 31 });

            second.answer(20);
            await settle();
            first.answer(10);
            await settle();

            expect(vi.mocked(reader.act.loadStatic).mock.calls).toEqual([[20]]);
            expect(reader.mode()).toBe("jumped");
            expect(reader.archiveZone()).toBeNull();
            dispose();
        });

        it("does not load the first of two positions when it is located before the second", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            const first = slowLocate();
            const second = slowLocate();
            setStartAt({ at_byte: 100, n: 32 });
            setStartAt({ at_byte: 200, n: 33 });

            first.answer(10);
            await settle();
            second.answer(20);
            await settle();

            expect(vi.mocked(reader.act.loadStatic).mock.calls).toEqual([[20]]);
            dispose();
        });

        it("stays where Up went when a position asked for before it is located last", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            const first = slowLocate();
            setStartAt({ at_byte: 100, zone: "arch-1", n: 34 });
            setStartAt({ prompt: "before", at_line: 400, n: 35 });
            await settle();
            first.answer(10);
            await settle();

            expect(vi.mocked(reader.act.loadStatic).mock.calls).toEqual([[1000, { stay: true }]]);
            expect(reader.landOnNewest).toHaveBeenCalledWith(400, undefined);
            expect(reader.archiveZone()).toBeNull();
            dispose();
        });

        it("stays on a position asked for after Up when Up's own is located last", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            const up = slowLocate();
            setStartAt({ prompt: "before", at_ms: 1700000000, n: 36 });
            await settle();
            const second = slowLocate();
            setStartAt({ at_byte: 200, zone: "arch-2", n: 37 });
            second.answer(20);
            await settle();
            up.answer(10);
            await settle();

            expect(vi.mocked(reader.act.loadStatic).mock.calls).toEqual([[20]]);
            expect(reader.archiveZone()).toBe("arch-2");
            expect(reader.mode()).toBe("archive");
            expect(reader.landing()).toBe(false);
            dispose();
        });

        it("does not show an older position's failure over a newer place", async () => {
            const { reader, setStartAt, dispose } = createMockReader();
            const first = slowLocate();
            const second = slowLocate();
            setStartAt({ at_byte: 100, n: 38 });
            setStartAt({ at_byte: 200, n: 39 });
            second.answer(20);
            await settle();
            first.fail("Block not found");
            await settle();

            expect(reader.loadError()).toBeNull();
            expect(vi.mocked(reader.act.loadStatic).mock.calls).toEqual([[20]]);
            dispose();
        });

        // The reader's own choices, with the place each one leaves the reader at.
        const choices: [string, (r: HistoryReader) => unknown, { mode: string; zone: string | null }][] = [
            ["Latest", (r) => r.act.backToLatest(), { mode: "live", zone: null }],
            ["an archive", (r) => r.act.openArchive("arch-mine"), { mode: "archive", zone: "arch-mine" }],
            ["a line", (r) => r.act.jumpTo(700), { mode: "jumped", zone: null }],
            ["the new messages", (r) => r.act.jumpToLatest(), { mode: "live", zone: null }],
        ];
        const reads = (r: HistoryReader) => vi.mocked(r.act.load).mock.calls.length + vi.mocked(r.act.loadStatic).mock.calls.length;

        it.each(choices)("a position still being located does not take the reader from %s", async (_name, choose, place) => {
            const { reader, setStartAt, dispose } = createMockReader("live");
            const first = slowLocate();
            setStartAt({ at_byte: 100, zone: "arch-1", n: 50 });
            void choose(reader);
            await settle();
            first.answer(10);
            await settle();

            expect(reads(reader)).toBe(1);
            expect({ mode: reader.mode(), zone: reader.archiveZone() }).toEqual(place);
            dispose();
        });

        it.each(choices)("Up still being located does not take the reader from %s, and stops landing", async (_name, choose, place) => {
            const { reader, setStartAt, dispose } = createMockReader("live");
            const up = slowLocate();
            setStartAt({ prompt: "before", at_ms: 1700000000, n: 51 });
            await settle();
            expect(reader.landing()).toBe(true);
            void choose(reader);
            expect(reader.landing()).toBe(false);
            expect(reader.forgetLanding).toHaveBeenCalled();
            up.answer(10);
            await settle();

            expect(reads(reader)).toBe(1);
            expect(reader.landOnNewest).not.toHaveBeenCalled();
            expect({ mode: reader.mode(), zone: reader.archiveZone() }).toEqual(place);
            dispose();
        });

        it.each(choices.slice(0, 3))("Up whose page is still loading does not land on %s", async (_name, choose) => {
            const { reader, setStartAt, dispose } = createMockReader("live");
            let loaded: () => void = () => {};
            vi.mocked(reader.act.loadStatic).mockImplementationOnce(() => new Promise((r) => { loaded = r; }));
            setStartAt({ prompt: "before", at_line: 400, n: 52 });
            await settle();
            void choose(reader);
            const again = vi.fn();
            reader.act.again = again;
            loaded();
            await settle();

            expect(reader.landOnNewest).not.toHaveBeenCalled();
            expect(reader.act.again).toBe(again);
            expect(reader.landing()).toBe(false);
            dispose();
        });

        it.each([choices[0], choices[3]])("%s does not scroll away from a position asked for while it loads", async (_name, choose) => {
            const { reader, setStartAt, dispose } = createMockReader("live");
            let loaded: () => void = () => {};
            vi.mocked(reader.act.load).mockImplementationOnce(() => new Promise((r) => { loaded = r; }));
            void choose(reader);
            setStartAt({ prompt: "before", at_line: 400, n: 53 });
            await settle();
            loaded();
            await settle();

            expect(reader.landOnNewest).toHaveBeenCalledWith(400, undefined);
            expect(reader.scrollToBottom).not.toHaveBeenCalled();
            dispose();
        });

        it("a choice made with nothing waiting leaves Down's way back to the conversation", async () => {
            const { reader, dispose } = createMockReader("live");
            reader.act.jumpTo(700);
            expect(reader.forgetLanding).not.toHaveBeenCalled();
            dispose();
        });
    });
});
