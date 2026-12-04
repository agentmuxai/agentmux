// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * Small reads of this renderer's own size, shared by the periodic lines that
 * a long session is read from (renderer-state-diagnostic.ts, the atom-cache
 * line, the tab-switch line). Each read is one property or one live-collection
 * length; none walks the page's data.
 */

/** The window this renderer shows, as the host knows it. */
export function windowLabel(): string {
    // A line that reports on a tab switch must never be the thing that throws, so no page is not an error.
    if (typeof window === "undefined") return "main";
    return new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
}

export interface HeapMb {
    used: number;
    total: number;
    limit: number;
}

interface ChromiumMemory {
    usedJSHeapSize: number;
    totalJSHeapSize: number;
    jsHeapSizeLimit: number;
}

const MB = 1024 * 1024;

/** The JS heap in whole MB, or null where the engine doesn't report it. */
export function heapMb(): HeapMb | null {
    if (typeof performance === "undefined") return null;
    const m = (performance as unknown as { memory?: ChromiumMemory }).memory;
    if (!m || typeof m.usedJSHeapSize !== "number") return null;
    return {
        used: Math.round(m.usedJSHeapSize / MB),
        total: Math.round(m.totalJSHeapSize / MB),
        limit: Math.round(m.jsHeapSizeLimit / MB),
    };
}

/** Elements in the document. A live collection's length: no tree copy, a walk of the page once. */
export function domNodes(): number {
    if (typeof document === "undefined") return 0;
    return document.getElementsByTagName("*").length;
}

export interface MediaMb {
    /** Images in the document (`<img>`) that have loaded, and the memory their decoded pixels would take at most (4 bytes a pixel). */
    img: { n: number; mb: number };
    /** Canvases in the document and their backing stores (4 bytes a pixel). */
    cv: { n: number; mb: number };
}

/**
 * What the page's pictures can hold outside the JS heap: a decoded image or a canvas's bitmap is native memory, which
 * the heap figures do not show. An upper bound for images (the engine may have dropped some decodes); two live
 * collections walked once, nothing copied.
 */
export function mediaMb(): MediaMb {
    const out: MediaMb = { img: { n: 0, mb: 0 }, cv: { n: 0, mb: 0 } };
    if (typeof document === "undefined") return out;
    let imgBytes = 0;
    for (const img of document.images) {
        if (!img.complete) continue;
        out.img.n++;
        imgBytes += img.naturalWidth * img.naturalHeight * 4;
    }
    let cvBytes = 0;
    for (const cv of document.getElementsByTagName("canvas")) {
        out.cv.n++;
        cvBytes += cv.width * cv.height * 4;
    }
    out.img.mb = Math.round(imgBytes / MB);
    out.cv.mb = Math.round(cvBytes / MB);
    return out;
}
