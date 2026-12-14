// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Reads the QR codes in an image the person pasted or dropped, in the pane itself. The image is held in memory only for
// the length of the call: it is never written to disk, never sent to srv, and never passes through anything an agent can
// call. What goes on is the text of each code, to the person's own "Add one-time code" panel.

import jsQR from "jsqr";

/** A screenshot of a whole screen can hold several; more than this in one image is not an authenticator's export. */
const MOST_CODES = 12;
/** A larger image is looked at at a smaller size. */
const MOST_PIXELS = 12_000_000;

/** The text of every QR code found in `image`, in the order they were found; none when it holds none. */
export async function readQrCodes(image: Blob): Promise<string[]> {
    const bitmap = await createImageBitmap(image);
    try {
        const scale = Math.min(1, Math.sqrt(MOST_PIXELS / Math.max(1, bitmap.width * bitmap.height)));
        const width = Math.max(1, Math.round(bitmap.width * scale));
        const height = Math.max(1, Math.round(bitmap.height * scale));
        const canvas = document.createElement("canvas");
        canvas.width = width;
        canvas.height = height;
        const ctx = canvas.getContext("2d", { willReadFrequently: true });
        if (!ctx) return [];
        ctx.drawImage(bitmap, 0, 0, width, height);
        const found: string[] = [];
        for (let n = 0; n < MOST_CODES; n++) {
            const pixels = ctx.getImageData(0, 0, width, height);
            const hit = jsQR(pixels.data, width, height);
            if (!hit) break;
            if (hit.data && !found.includes(hit.data)) found.push(hit.data);
            // The code that was read is covered, so that the next look finds another one.
            const { topLeftCorner: a, topRightCorner: b, bottomRightCorner: c, bottomLeftCorner: d } = hit.location;
            ctx.fillStyle = "#ffffff";
            ctx.beginPath();
            for (const [i, p] of [a, b, c, d].entries()) {
                if (i === 0) ctx.moveTo(p.x, p.y);
                else ctx.lineTo(p.x, p.y);
            }
            ctx.closePath();
            ctx.fill();
        }
        canvas.width = 0;
        canvas.height = 0;
        return found;
    } finally {
        bitmap.close();
    }
}
