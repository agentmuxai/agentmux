// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";
import { open, teardown } from "./pdf-viewer-load";
import { RANGE_CHUNK, WHOLE_FILE_MAX_BYTES, type PdfViewerProps } from "./pdf-viewer-model";
import { fetchMediaBlob, fetchMediaRange } from "@/app/element/local-media";
import { loadRange } from "./pdf-range";
import { takeOpenPosition } from "../../open-position";
import { fitToWidth } from "./pdf-viewer-zoom";

vi.mock("@/app/element/local-media", () => ({
    fetchMediaBlob: vi.fn(),
    fetchMediaRange: vi.fn(),
}));

vi.mock("./pdf-range", () => ({
    loadRange: vi.fn(),
}));

vi.mock("../../open-position", () => ({
    takeOpenPosition: vi.fn(),
}));

vi.mock("./pdf-viewer-zoom", () => ({
    fitToWidth: vi.fn(),
}));

class MockEventBus {
    listeners = new Map<string, Function[]>();
    on(event: string, fn: Function) {
        if (!this.listeners.has(event)) this.listeners.set(event, []);
        this.listeners.get(event)!.push(fn);
    }
    dispatch(event: string, data?: any) {
        for (const fn of this.listeners.get(event) ?? []) {
            fn(data);
        }
    }
}

class MockPDFViewer {
    container: any;
    viewer: any;
    eventBus: any;
    linkService: any;
    findController: any;
    currentPageNumber = 1;
    pagesCount = 10;
    currentScale = 1;
    setDocument = vi.fn();
    constructor(opts: any) {
        Object.assign(this, opts);
    }
}

class MockPDFLinkService {
    eventBus: any;
    setViewer = vi.fn();
    setDocument = vi.fn();
    constructor(opts: any) {
        this.eventBus = opts.eventBus;
    }
}

class MockPDFFindController {
    constructor(_opts: any) {}
}

class MockPDFDataRangeTransport {
    length: number;
    initialData: Uint8Array;
    requestDataRange?: (begin: number, end: number) => void;
    onDataRange = vi.fn();
    constructor(length: number, initialData: Uint8Array) {
        this.length = length;
        this.initialData = initialData;
    }
}

let mockLoadingTask: any;
let mockPdfjsModules: any;

function resetMockPdfjs() {
    mockLoadingTask = {
        promise: Promise.resolve({ numPages: 5 }),
        destroy: vi.fn().mockResolvedValue(undefined),
        onPassword: null,
    };
    mockPdfjsModules = {
        pdfjs: {
            AnnotationMode: { ENABLE: 1 },
            PasswordResponses: { INCORRECT_PASSWORD: 1 },
            PDFDataRangeTransport: MockPDFDataRangeTransport,
            getDocument: vi.fn().mockReturnValue(mockLoadingTask),
        },
        viewer: {
            EventBus: MockEventBus,
            PDFLinkService: MockPDFLinkService,
            PDFFindController: MockPDFFindController,
            PDFViewer: MockPDFViewer,
        },
    };
}

vi.mock("./pdfjs-runtime", () => ({
    SAFE_DOCUMENT_OPTIONS: { isSafe: true },
    loadPdfjs: vi.fn(() => Promise.resolve(mockPdfjsModules)),
}));

function createTestState(propsOverrides: Partial<PdfViewerProps> = {}) {
    const s: any = {
        props: {
            path: "/docs/test.pdf",
            revision: 1,
            size: 1024,
            bar: {} as any,
            onOpenLink: vi.fn(),
            blockId: "block-pdf-1",
            zoom: () => 1,
            ...propsOverrides,
        },
        status: "loading",
        setStatus: vi.fn(function (this: any, st: string) {
            this.status = st;
        }),
        error: "",
        setError: vi.fn(function (this: any, err: string) {
            this.error = err;
        }),
        page: 1,
        setPage: vi.fn(function (this: any, p: number) {
            this.page = p;
        }),
        pages: 0,
        setPages: vi.fn(function (this: any, ps: number) {
            this.pages = ps;
        }),
        scale: 1,
        setScale: vi.fn(function (this: any, sc: number) {
            this.scale = sc;
        }),
        matches: null,
        setMatches: vi.fn(function (this: any, m: any) {
            this.matches = m;
        }),
        wrongPassword: false,
        setWrongPassword: vi.fn(function (this: any, wp: boolean) {
            this.wrongPassword = wp;
        }),
        container: {} as any,
        viewerEl: {} as any,
        passwordInput: { focus: vi.fn() },
        mods: null,
        viewer: null,
        eventBus: null,
        loadingTask: null,
        doc: null,
        sendPassword: null,
        generation: 0,
        viewerSignal: { signal: new AbortController().signal },
        readAbort: null,
        keep: null,
        fitWidth: 0,
    };
    return s;
}

describe("teardown", () => {
    it("stops the read, destroys the loading task, forgets password sender, and clears doc/viewer", async () => {
        const s = createTestState();
        const abortCtrl = new AbortController();
        const abortSpy = vi.spyOn(abortCtrl, "abort");
        const destroyMock = vi.fn().mockResolvedValue(undefined);
        const setDocMock = vi.fn();

        s.sendPassword = vi.fn();
        s.readAbort = abortCtrl;
        s.loadingTask = { destroy: destroyMock } as any;
        s.viewer = { setDocument: setDocMock } as any;
        s.doc = { numPages: 4 } as any;

        teardown(s);

        expect(s.sendPassword).toBeNull();
        expect(abortSpy).toHaveBeenCalledOnce();
        expect(s.readAbort).toBeNull();
        expect(destroyMock).toHaveBeenCalledOnce();
        expect(s.loadingTask).toBeNull();
        expect(setDocMock).toHaveBeenCalledWith(null);
        expect(s.doc).toBeNull();
    });

    it("tolerates a rejecting destroy call without throwing", () => {
        const s = createTestState();
        s.loadingTask = { destroy: vi.fn().mockRejectedValue(new Error("destroy failed")) } as any;
        expect(() => teardown(s)).not.toThrow();
        expect(s.loadingTask).toBeNull();
    });
});

describe("open - source reading and limits", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mockLoadingTask = {
            promise: Promise.resolve({ numPages: 5 }),
            destroy: vi.fn().mockResolvedValue(undefined),
            onPassword: null,
        };
        mockPdfjsModules = {
            pdfjs: {
                AnnotationMode: { ENABLE: 1 },
                PasswordResponses: { INCORRECT_PASSWORD: 1 },
                PDFDataRangeTransport: MockPDFDataRangeTransport,
                getDocument: vi.fn().mockReturnValue(mockLoadingTask),
            },
            viewer: {
                EventBus: MockEventBus,
                PDFLinkService: MockPDFLinkService,
                PDFFindController: MockPDFFindController,
                PDFViewer: MockPDFViewer,
            },
        };
    });

    it("reads directly from props.file when a File object is provided", async () => {
        const fileContent = new Uint8Array([1, 2, 3, 4]);
        const file = new File([fileContent], "local.pdf");
        const s = createTestState({ file });

        await open(s);

        expect(fetchMediaBlob).not.toHaveBeenCalled();
        expect(fetchMediaRange).not.toHaveBeenCalled();
        expect(mockPdfjsModules.pdfjs.getDocument).toHaveBeenCalledWith(
            expect.objectContaining({
                data: expect.any(Uint8Array),
                isSafe: true,
            })
        );
        expect(s.status).toBe("ready");
        expect(s.pages).toBe(5);
    });

    it("reads the whole file up to and exactly at WHOLE_FILE_MAX_BYTES", async () => {
        const blobData = new Uint8Array([10, 20, 30]);
        const blob = new Blob([blobData]);
        vi.mocked(fetchMediaBlob).mockResolvedValue(blob as any);

        // Size below limit
        const sBelow = createTestState({ size: 1000 });
        await open(sBelow);
        expect(fetchMediaBlob).toHaveBeenCalledWith("/docs/test.pdf", expect.any(Object));
        expect(fetchMediaRange).not.toHaveBeenCalled();

        vi.clearAllMocks();
        mockPdfjsModules.pdfjs.getDocument.mockReturnValue(mockLoadingTask);

        // Size is undefined: defaults to 0 and reads whole file
        const sUndefSize = createTestState({ size: undefined });
        await open(sUndefSize);
        expect(fetchMediaBlob).toHaveBeenCalledWith("/docs/test.pdf", expect.any(Object));
        expect(fetchMediaRange).not.toHaveBeenCalled();

        vi.clearAllMocks();
        mockPdfjsModules.pdfjs.getDocument.mockReturnValue(mockLoadingTask);

        // Exactly at WHOLE_FILE_MAX_BYTES
        const sLimit = createTestState({ size: WHOLE_FILE_MAX_BYTES });
        await open(sLimit);
        expect(fetchMediaBlob).toHaveBeenCalledWith("/docs/test.pdf", expect.any(Object));
        expect(fetchMediaRange).not.toHaveBeenCalled();
    });

    it("uses range transport when size exceeds WHOLE_FILE_MAX_BYTES and range response has blob", async () => {
        const rangeBlob = new Blob([new Uint8Array([1, 2, 3])]);
        vi.mocked(fetchMediaRange).mockResolvedValue({ total: 50_000_000, blob: rangeBlob } as any);

        const s = createTestState({ size: WHOLE_FILE_MAX_BYTES + 1 });
        await open(s);

        expect(fetchMediaRange).toHaveBeenCalledWith("/docs/test.pdf", 0, RANGE_CHUNK - 1, expect.any(Object));
        expect(fetchMediaBlob).not.toHaveBeenCalled();
        expect(mockPdfjsModules.pdfjs.getDocument).toHaveBeenCalledWith(
            expect.objectContaining({
                range: expect.any(MockPDFDataRangeTransport),
                length: 50_000_000,
                rangeChunkSize: RANGE_CHUNK,
                disableAutoFetch: true,
            })
        );
    });

    it("falls back to reading whole file when range transport response has no blob", async () => {
        vi.mocked(fetchMediaRange).mockResolvedValue({ total: 50_000_000, blob: null } as any);
        const blob = new Blob([new Uint8Array([5, 6, 7])]);
        vi.mocked(fetchMediaBlob).mockResolvedValue(blob as any);

        const s = createTestState({ size: WHOLE_FILE_MAX_BYTES + 100 });
        await open(s);

        expect(fetchMediaRange).toHaveBeenCalledWith("/docs/test.pdf", 0, RANGE_CHUNK - 1, expect.any(Object));
        expect(fetchMediaBlob).toHaveBeenCalledWith("/docs/test.pdf", expect.any(Object));
        expect(s.status).toBe("ready");
    });

    it("wires range requestDataRange to loadRange and teardowns on error when not superseded", async () => {
        const rangeBlob = new Blob([new Uint8Array([1, 2])]);
        vi.mocked(fetchMediaRange).mockResolvedValue({ total: 40_000_000, blob: rangeBlob } as any);

        const s = createTestState({ size: WHOLE_FILE_MAX_BYTES + 10 });
        await open(s);

        const getDocCall = mockPdfjsModules.pdfjs.getDocument.mock.calls[0][0];
        const rangeTransport = getDocCall.range as MockPDFDataRangeTransport;
        expect(rangeTransport.requestDataRange).toBeDefined();

        // Trigger requestDataRange
        rangeTransport.requestDataRange!(0, 100);
        expect(loadRange).toHaveBeenCalledWith(
            expect.any(Function),
            0,
            100,
            expect.any(Function),
            expect.any(Function)
        );

        // Test error callback from loadRange
        const onRangeError = vi.mocked(loadRange).mock.calls[0][4];
        onRangeError("Chunk download failed");
        expect(s.error).toBe("Chunk download failed");
        expect(s.status).toBe("error");

        // When superseded, error callback does nothing
        s.generation = 999;
        s.setError.mockClear();
        s.setStatus.mockClear();
        onRangeError("Another failure");
        expect(s.setError).not.toHaveBeenCalled();
        expect(s.setStatus).not.toHaveBeenCalled();
    });
});

describe("open - password step", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mockLoadingTask = {
            promise: new Promise(() => {}), // stays pending
            destroy: vi.fn().mockResolvedValue(undefined),
            onPassword: null,
        };
        mockPdfjsModules = {
            pdfjs: {
                AnnotationMode: { ENABLE: 1 },
                PasswordResponses: { INCORRECT_PASSWORD: 1 },
                PDFDataRangeTransport: MockPDFDataRangeTransport,
                getDocument: vi.fn().mockReturnValue(mockLoadingTask),
            },
            viewer: {
                EventBus: MockEventBus,
                PDFLinkService: MockPDFLinkService,
                PDFFindController: MockPDFFindController,
                PDFViewer: MockPDFViewer,
            },
        };
        vi.mocked(fetchMediaBlob).mockResolvedValue(new Blob([new Uint8Array([1])]) as any);
    });

    it("asks for password initially, and asks again after a wrong password", async () => {
        const s = createTestState();
        const openPromise = open(s);

        await vi.waitFor(() => {
            expect(mockLoadingTask.onPassword).toBeTypeOf("function");
        });

        const updatePasswordFn = vi.fn();
        // First attempt (reason = 0 / NEED_PASSWORD)
        mockLoadingTask.onPassword(updatePasswordFn, 0);

        expect(s.sendPassword).toBe(updatePasswordFn);
        expect(s.wrongPassword).toBe(false);
        expect(s.status).toBe("password");

        await Promise.resolve();
        expect(s.passwordInput.focus).toHaveBeenCalled();

        // Second attempt: wrong password (reason = INCORRECT_PASSWORD)
        const updatePasswordFn2 = vi.fn();
        mockLoadingTask.onPassword(updatePasswordFn2, mockPdfjsModules.pdfjs.PasswordResponses.INCORRECT_PASSWORD);

        expect(s.sendPassword).toBe(updatePasswordFn2);
        expect(s.wrongPassword).toBe(true);
        expect(s.status).toBe("password");
    });
});

describe("open - error handling and supersession", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        resetMockPdfjs();
    });

    it("shows error message when load fails, but drops it if superseded", async () => {
        mockLoadingTask = {
            promise: Promise.reject(new Error("Corrupt PDF file")),
            destroy: vi.fn().mockResolvedValue(undefined),
            onPassword: null,
        };
        mockPdfjsModules = {
            pdfjs: {
                AnnotationMode: { ENABLE: 1 },
                PasswordResponses: { INCORRECT_PASSWORD: 1 },
                PDFDataRangeTransport: MockPDFDataRangeTransport,
                getDocument: vi.fn().mockReturnValue(mockLoadingTask),
            },
            viewer: {
                EventBus: MockEventBus,
                PDFLinkService: MockPDFLinkService,
                PDFFindController: MockPDFFindController,
                PDFViewer: MockPDFViewer,
            },
        };
        vi.mocked(fetchMediaBlob).mockResolvedValue(new Blob([new Uint8Array([1])]) as any);

        const s = createTestState();
        await open(s);

        expect(s.error).toBe("Corrupt PDF file");
        expect(s.status).toBe("error");

        // Superseded before error catch
        const sSuperseded = createTestState();
        const runtime = await import("./pdfjs-runtime");
        const origLoad = runtime.loadPdfjs;
        vi.mocked(runtime.loadPdfjs).mockImplementationOnce(async () => {
            sSuperseded.generation = 999;
            throw new Error("Late error");
        });

        await open(sSuperseded);
        expect(sSuperseded.error).not.toBe("Late error");
        expect(sSuperseded.status).not.toBe("error");
    });

    it("drops superseded load at each await boundary and destroys loadingTask", async () => {
        let resolveTaskPromise: any;
        const taskPromise = new Promise((resolve) => {
            resolveTaskPromise = resolve;
        });
        const destroySpy = vi.fn().mockResolvedValue(undefined);
        mockLoadingTask = {
            promise: taskPromise,
            destroy: destroySpy,
            onPassword: null,
        };
        mockPdfjsModules = {
            pdfjs: {
                AnnotationMode: { ENABLE: 1 },
                PasswordResponses: { INCORRECT_PASSWORD: 1 },
                PDFDataRangeTransport: MockPDFDataRangeTransport,
                getDocument: vi.fn().mockReturnValue(mockLoadingTask),
            },
            viewer: {
                EventBus: MockEventBus,
                PDFLinkService: MockPDFLinkService,
                PDFFindController: MockPDFFindController,
                PDFViewer: MockPDFViewer,
            },
        };
        vi.mocked(fetchMediaBlob).mockResolvedValue(new Blob([new Uint8Array([1])]) as any);

        const s = createTestState();
        const openPromise = open(s);

        // Wait until task is created and loaded
        await vi.waitFor(() => {
            expect(s.loadingTask).toBe(mockLoadingTask);
        });

        // Change generation before task.promise resolves
        s.generation = 999;
        resolveTaskPromise({ numPages: 10 });
        await openPromise;

        expect(destroySpy).toHaveBeenCalledOnce();
        expect(s.status).not.toBe("ready");
        expect(s.doc).toBeNull();
    });

    it("aborts when superseded during runtime loading or source reading", async () => {
        // Superseded during loadPdfjs
        const sMod = createTestState();
        let resolveLoadPdfjs: any;
        const loadPromise = new Promise((res) => {
            resolveLoadPdfjs = res;
        });
        vi.mocked((await import("./pdfjs-runtime")).loadPdfjs).mockImplementationOnce(() => loadPromise as any);
        const modOpenPromise = open(sMod);
        await vi.waitFor(() => expect(resolveLoadPdfjs).toBeTypeOf("function"));
        sMod.generation = 999;
        resolveLoadPdfjs(mockPdfjsModules);
        await modOpenPromise;
        expect(sMod.status).not.toBe("ready");
        expect(sMod.viewer).toBeNull();

        // Superseded during source reading (L112)
        const sSrc = createTestState();
        sSrc.mods = mockPdfjsModules;
        const getDocSpy = vi.spyOn(mockPdfjsModules.pdfjs, "getDocument");

        let blobCalled = false;
        let resolveBlob: any;
        const blobPromise = new Promise((res) => {
            resolveBlob = res;
        });
        vi.mocked(fetchMediaBlob).mockImplementationOnce(() => {
            blobCalled = true;
            return blobPromise as any;
        });

        const srcOpenPromise = open(sSrc);
        await vi.waitFor(() => expect(blobCalled).toBe(true));
        sSrc.generation = 999;
        resolveBlob(new Blob([new Uint8Array([1, 2, 3])]));
        await srcOpenPromise;

        expect(getDocSpy).not.toHaveBeenCalled();
        expect(sSrc.loadingTask).toBeNull();
        expect(sSrc.status).not.toBe("ready");
    });

    it("keeps previous page when viewer and doc exist before reload", async () => {
        mockLoadingTask = {
            promise: Promise.resolve({ numPages: 8 }),
            destroy: vi.fn().mockResolvedValue(undefined),
            onPassword: null,
        };
        mockPdfjsModules = {
            pdfjs: {
                AnnotationMode: { ENABLE: 1 },
                PasswordResponses: { INCORRECT_PASSWORD: 1 },
                PDFDataRangeTransport: MockPDFDataRangeTransport,
                getDocument: vi.fn().mockReturnValue(mockLoadingTask),
            },
            viewer: {
                EventBus: MockEventBus,
                PDFLinkService: MockPDFLinkService,
                PDFFindController: MockPDFFindController,
                PDFViewer: MockPDFViewer,
            },
        };
        vi.mocked(fetchMediaBlob).mockResolvedValue(new Blob([new Uint8Array([1])]) as any);

        const s = createTestState();
        s.viewer = new MockPDFViewer({}) as any;
        s.viewer.currentPageNumber = 4;
        s.doc = { numPages: 10 } as any;

        await open(s);

        expect(s.keep).toEqual({ page: 4 });

        // When viewer exists but doc is null (never finished loading), keep is not set
        const sNoDoc = createTestState();
        sNoDoc.viewer = new MockPDFViewer({}) as any;
        sNoDoc.viewer.currentPageNumber = 2;
        sNoDoc.doc = null;

        await open(sNoDoc);
        expect(sNoDoc.keep).toBeNull();
    });
});

describe("createPageViewer and eventBus wiring", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mockLoadingTask = {
            promise: Promise.resolve({ numPages: 10 }),
            destroy: vi.fn().mockResolvedValue(undefined),
            onPassword: null,
        };
        mockPdfjsModules = {
            pdfjs: {
                AnnotationMode: { ENABLE: 1 },
                PasswordResponses: { INCORRECT_PASSWORD: 1 },
                PDFDataRangeTransport: MockPDFDataRangeTransport,
                getDocument: vi.fn().mockReturnValue(mockLoadingTask),
            },
            viewer: {
                EventBus: MockEventBus,
                PDFLinkService: MockPDFLinkService,
                PDFFindController: MockPDFFindController,
                PDFViewer: MockPDFViewer,
            },
        };
        vi.mocked(fetchMediaBlob).mockResolvedValue(new Blob([new Uint8Array([1])]) as any);
    });

    it("pagesinit: asked page beats kept page; page past end clamps to pagesCount", async () => {
        const s = createTestState();
        await open(s);

        const eventBus = s.eventBus as MockEventBus;
        const viewer = s.viewer as MockPDFViewer;
        viewer.pagesCount = 10;

        // When s.viewer is null on pagesinit, returns safely without calling fitToWidth
        vi.mocked(fitToWidth).mockClear();
        s.viewer = null;
        expect(() => eventBus.dispatch("pagesinit")).not.toThrow();
        expect(fitToWidth).not.toHaveBeenCalled();
        s.viewer = viewer;

        // Case 1: asked page beats kept page
        vi.mocked(takeOpenPosition).mockReturnValue(3);
        s.keep = { page: 1 };
        eventBus.dispatch("pagesinit");

        expect(fitToWidth).toHaveBeenCalledWith(s);
        expect(viewer.currentPageNumber).toBe(3);
        expect(s.keep).toBeNull();

        // Case 2: no asked page, uses kept page
        vi.mocked(takeOpenPosition).mockReturnValue(undefined);
        s.keep = { page: 5 };
        eventBus.dispatch("pagesinit");
        expect(viewer.currentPageNumber).toBe(5);

        // Case 3: asked page past end clamps to pagesCount
        vi.mocked(takeOpenPosition).mockReturnValue(999);
        eventBus.dispatch("pagesinit");
        expect(viewer.currentPageNumber).toBe(10);
    });

    it("wires pagechanging, scalechanging, and find match events", async () => {
        const s = createTestState();
        await open(s);

        const eventBus = s.eventBus as MockEventBus;

        eventBus.dispatch("pagechanging", { pageNumber: 7 });
        expect(s.setPage).toHaveBeenCalledWith(7);

        eventBus.dispatch("scalechanging", { scale: 1.5 });
        expect(s.setScale).toHaveBeenCalledWith(1.5);

        eventBus.dispatch("updatefindmatchescount", { matchesCount: { current: 2, total: 5 } });
        expect(s.setMatches).toHaveBeenCalledWith({ current: 2, total: 5 });

        eventBus.dispatch("updatefindcontrolstate", { matchesCount: { current: 3, total: 8 } });
        expect(s.setMatches).toHaveBeenCalledWith({ current: 3, total: 8 });

        // updatefindcontrolstate without matchesCount does nothing
        s.setMatches.mockClear();
        eventBus.dispatch("updatefindcontrolstate", {});
        expect(s.setMatches).not.toHaveBeenCalled();
    });
});
