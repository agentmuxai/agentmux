// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Reads the QR codes in an image the person pasted or dropped, in the pane itself. The image is held in memory only for
// the length of the call: it is never written to disk, never sent to srv, and never passes through anything an agent can
// call. What goes on is the text of each code, to the person's own "Add one-time code" panel.

import { scanPixels } from "./vault-qr-scan";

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
        const pixels = ctx.getImageData(0, 0, width, height);
        canvas.width = 0;
        canvas.height = 0;
        return await scanPixels({ data: pixels.data, width, height });
    } finally {
        bitmap.close();
    }
}
