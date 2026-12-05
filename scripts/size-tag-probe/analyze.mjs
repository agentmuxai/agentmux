// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// Pixel probe, step 1: classify the pixels of one captured frame (spec SPEC_PANE_ATTACHED_PANEL_SIZE_TAG_2026_12_05.md 9.3).
// A frame is raw rgb24. The page is one flat colour (red), the tag is painted one flat colour (green) by the probe.
// For each frame: how many pixels are page, tag, or something else, the bounding box of each, and the page's "holes":
// pixels inside the page's box that are not page and not tag (a band of the pane's background beside the tag, H1/H2).

export const PAGE = [255, 0, 0];
export const TAG = [0, 255, 0];
const near = (r, g, b, c, tol) => Math.abs(r - c[0]) <= tol && Math.abs(g - c[1]) <= tol && Math.abs(b - c[2]) <= tol;

/** @param {Uint8Array} rgb @param {number} w @param {number} h @param {{page?: number[], tag?: number[], tol?: number}} [o] */
export function classifyFrame(rgb, w, h, o = {}) {
    const page = o.page ?? PAGE, tag = o.tag ?? TAG, tol = o.tol ?? 24;
    const box = () => ({ x0: w, y0: h, x1: -1, y1: -1, n: 0 });
    const pb = box(), tb = box();
    const grow = (b, x, y) => { if (x < b.x0) b.x0 = x; if (y < b.y0) b.y0 = y; if (x > b.x1) b.x1 = x; if (y > b.y1) b.y1 = y; b.n++; };
    for (let y = 0; y < h; y++) {
        for (let x = 0; x < w; x++) {
            const i = (y * w + x) * 3;
            const r = rgb[i], g = rgb[i + 1], b = rgb[i + 2];
            if (near(r, g, b, page, tol)) grow(pb, x, y);
            else if (near(r, g, b, tag, tol)) grow(tb, x, y);
        }
    }
    const area = (b) => (b.n ? (b.x1 - b.x0 + 1) * (b.y1 - b.y0 + 1) : 0);
    // The page's box should be filled by page pixels, except the tag's: the rest is a hole (a band or a stale area).
    const pageArea = area(pb);
    const tagInside = tb.n && pb.n && tb.x0 >= pb.x0 && tb.x1 <= pb.x1 && tb.y0 >= pb.y0 && tb.y1 <= pb.y1 ? tb.n : 0;
    const holes = Math.max(0, pageArea - pb.n - tagInside);
    return { page: pb, tag: tb, pageArea, holes };
}

/** One row per frame, then the verdicts the spec asks for. `rects` is the pane's content rect (x,y,w,h) in the same
 * pixel space for each frame, from the page's own log aligned to the frames; `tagBox` the expected tag box. */
export function summarize(frames, rects, tol = 2) {
    let missingTag = 0, holeFrames = 0, shortFrames = 0, worstHole = 0;
    frames.forEach((f, i) => {
        const r = rects[i];
        if (!f.tag.n) missingTag++;
        if (f.holes > 4) { holeFrames++; worstHole = Math.max(worstHole, f.holes); }
        if (r && f.page.n && (f.page.x1 - f.page.x0 + 1 < r.w - tol || f.page.y1 - f.page.y0 + 1 < r.h - tol)) shortFrames++;
    });
    return { frames: frames.length, missingTag, holeFrames, worstHole, shortFrames };
}
