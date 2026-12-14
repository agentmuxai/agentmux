// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Loading local media files into the UI, shared by the Editor's image and
 * media viewers (`view/editor/viewers/`) and inline media in agent messages
 * (`markdown-media.tsx`, SPEC_AGENT_PANE_RICH_OUTPUT_2026_09_27.md §4).
 */

import { authHeaders } from "@/app/store/auth-headers";
import { getWebServerEndpoint } from "@/util/endpoints";
import { fetch } from "@/util/fetchutil";

/**
 * Includes SVG: both the Media pane and inline media only ever show it through
 * `<img>` from a blob URL, where its scripts never run.
 */
export const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "apng", "bmp", "ico"];
export const VIDEO_EXTENSIONS = ["webm", "mp4", "mov", "m4v"];
// What Chromium's <audio> plays. MP3 and AAC/M4A need the CEF build's
// proprietary-codec flag, which every build sets (scripts/cef-build/args*.gn,
// SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.4.3). Not adding mkv:
// Chromium's <video> element doesn't reliably accept the Matroska
// container itself for direct playback regardless of codec support
// (browsers generally only support WebM, a constrained Matroska profile —
// see the "Post-implementation corrections" note in SPEC_MEDIA_PANE_2026_07_26.md).
export const AUDIO_EXTENSIONS = ["wav", "mp3", "ogg", "oga", "opus", "flac", "m4a", "aac"];

/** Client-side caps for inline media (§4.2, §5); srv's own limit is 500 MB. */
/**
 * The native player's own menu entries that cannot work in AgentMux's windows, so the player does not offer them
 * (`controlslist`): "Download" (the host starts no file save from the app's own UI, which has no download handler on
 * purpose, so the entry did nothing) and the remote-playback (cast) entry. A file is taken out through Copy path, Copy
 * frame and Open in the Editor, which the right-click menu and the viewers have.
 */
export const NATIVE_PLAYER_CONTROLS_LIST = "nodownload noremoteplayback";
export const INLINE_IMAGE_MAX_BYTES = 25 * 1024 * 1024;
export const INLINE_AV_MAX_BYTES = 200 * 1024 * 1024;

export function extOf(path: string): string {
    const idx = path.lastIndexOf(".");
    return idx === -1 ? "" : path.slice(idx + 1).toLowerCase();
}

// Containing directory of `path`, matching whichever separator style it
// uses. Empty string if `path` has no separator (shouldn't happen for an
// absolute path from the native dialog, but fail closed rather than throw).
export function dirnameOf(path: string): string {
    const lastSlash = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
    return lastSlash === -1 ? "" : path.slice(0, lastSlash);
}

// File name of `path` (the part after the last separator), matching
// whichever separator style it uses. Returns `path` unchanged if it has no
// separator.
export function basenameOf(path: string): string {
    const lastSlash = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
    return lastSlash === -1 ? path : path.slice(lastSlash + 1);
}

/** What an inline reference to `path` renders as, by extension. */
export function inlineMediaKind(path: string): "image" | "video" | "audio" | null {
    const ext = extOf(path);
    if (IMAGE_EXTENSIONS.includes(ext)) return "image";
    if (VIDEO_EXTENSIONS.includes(ext)) return "video";
    if (AUDIO_EXTENSIONS.includes(ext)) return "audio";
    return null;
}

const ABSOLUTE_PATH = /^(?:[A-Za-z]:[\\/]|[\\/]|~[\\/])/;

/**
 * The file a markdown image `src` refers to: absolute (`C:/…`, `/…`, `~/…`,
 * `file:///…`) as-is, anything else relative to `baseDir`. `null` for a
 * relative path with no `baseDir` to resolve it against. Percent-escapes are
 * decoded, since the markdown pipeline encodes spaces in `<…>` paths.
 */
export function resolveMediaPath(src: string, baseDir: string): string | null {
    let path = src;
    try {
        path = decodeURI(path);
    } catch {
        // A literal `%` that isn't an escape: use the text as written.
    }
    if (/^file:\/\//i.test(path)) {
        path = path.slice("file://".length);
        if (/^\/[A-Za-z]:[\\/]/.test(path)) path = path.slice(1);
        // `file://host/share/…` names a network host: keep it one, so
        // isNetworkPath refuses it rather than it resolving as a local path.
        else if (!path.startsWith("/")) path = "//" + path;
    }
    if (ABSOLUTE_PATH.test(path)) return path;
    if (!baseDir) return null;
    return baseDir.replace(/[\\/]+$/, "") + "/" + path.replace(/^\.[\\/]/, "");
}

/**
 * A UNC path (`//host/…`, `\\host\…`). Windows opens one as an SMB connection
 * to that host, which can hand it the user's credentials, so inline media never
 * loads one (Codex P1 on #4064): a prompt-injected agent could otherwise
 * trigger that with no click, the thing the remote-image chip exists to stop.
 */
export function isNetworkPath(path: string): boolean {
    return /^[\\/]{2}/.test(path);
}

// Surfaces the browser's actual MediaError code/message instead of a
// generic "failed" string — code 4 (MEDIA_ERR_SRC_NOT_SUPPORTED) is what
// Chromium reports when it has no registered decoder for the file's codec,
// which is exactly what happens for H.264/AAC MP4s on a CEF build compiled
// without proprietary_codecs=true. Distinguishing that from a genuinely
// corrupt file (would show as code 3, MEDIA_ERR_DECODE) is the whole point
// of showing this instead of one flat message for every failure.
//
// Code 4 is also what Chromium reports when it refuses the element's address before reading it ("Media load rejected by
// URL safety check"): a page whose Content-Security-Policy has no `media-src` (the headless web UI's once had none, so
// every video and audio file failed) gets it for a file of any codec. That is not a codec problem, and says so.
const URL_REFUSED = /URL safety check/i;

export function describeMediaError(el: HTMLMediaElement | undefined): string {
    const err = el?.error;
    if (!err) return "unknown error";
    if (err.message && URL_REFUSED.test(err.message)) {
        return `the page's security policy refused the file's address before it was read (a Content-Security-Policy without media-src), so this is not a codec problem or a damaged file: MEDIA_ERR_SRC_NOT_SUPPORTED: ${err.message}`;
    }
    const codeNames: Record<number, string> = {
        1: "MEDIA_ERR_ABORTED",
        2: "MEDIA_ERR_NETWORK",
        3: "MEDIA_ERR_DECODE",
        4: "MEDIA_ERR_SRC_NOT_SUPPORTED (likely a missing/disabled codec for this container, not a corrupt file)",
    };
    const codeName = codeNames[err.code] ?? `code ${err.code}`;
    return err.message ? `${codeName}: ${err.message}` : codeName;
}

function streamUrl(path: string, blockId?: string): string {
    const pane = blockId ? "&block_id=" + encodeURIComponent(blockId) : "";
    return getWebServerEndpoint() + "/agentmux/stream-local-file?path=" + encodeURIComponent(path) + pane;
}

/** The file exists but is over the caller's `maxBytes`; nothing was downloaded. */
export class MediaTooLargeError extends Error {
    constructor(readonly size: number) {
        super(`file is ${size} bytes`);
    }
}

/** srv answered with an error status (404 for a missing file). A refusal (403) carries srv's reason. */
export class MediaFetchError extends Error {
    constructor(
        readonly status: number,
        statusText: string,
        readonly reason?: string,
    ) {
        super(`${status} ${statusText}`);
    }
}

async function fetchFailed(resp: Response): Promise<MediaFetchError> {
    let reason: string | undefined;
    if (resp.status === 403) {
        try {
            const body = (await resp.json()) as { error?: unknown };
            reason = typeof body.error === "string" ? body.error : undefined;
        } catch {
            // No reason given: the status stands.
        }
    }
    return new MediaFetchError(resp.status, resp.statusText, reason);
}

/** Why srv refused to show the file, in its words, when it said. */
export function refusalReason(e: unknown): string | undefined {
    return e instanceof MediaFetchError ? e.reason : undefined;
}

/**
 * Whose message a file path comes from: the agent pane showing it. srv reads the path of a container agent's pane
 * from that agent's own folders only (`blockId`); `confined` says a click on it must be opened by srv the same way,
 * not as a path on this computer. A pane not known to be a native agent's counts as confined.
 */
export interface MediaOwner {
    blockId?: string;
    confined?: boolean;
}

export interface FetchMediaOpts {
    /** Refuse, before downloading the body, anything larger. */
    maxBytes?: number;
    /** Force the blob's MIME type (SVG must be image/svg+xml to render). */
    type?: string;
    signal?: AbortSignal;
    /** The pane asking: one confined to a folder is served only files inside it. */
    blockId?: string;
    /**
     * Ask srv to answer `304` when the file still matches this validator (the `etag` of an earlier read). srv's
     * `stream-local-file` sends one and honours `If-None-Match`; a cached copy can then be kept without its bytes
     * being sent again, while a rewritten file is noticed on the next read.
     */
    ifNoneMatch?: string;
}

/** A local file's bytes, or srv's word that a cached copy is still current. */
export interface MediaBlobResult {
    /** `null` when srv answered `304` (only for a request with `ifNoneMatch`). */
    blob: Blob | null;
    /** srv's validator for these bytes, for a later conditional read; `null` when it sent none. */
    etag: string | null;
    notModified: boolean;
}

// `<img src>`/`<video src>` can't attach the `X-AuthKey` header
// stream-local-file requires (it lives in `authed_routes`, and the
// query-string `?authkey=` fallback is deliberately restricted to the
// `/ws` upgrade route only — see auth_middleware's 2026-05-11 audit
// comment in crates/srv/src/server/mod.rs). Fetch the bytes ourselves
// with the header (same pattern as fetchMuxFile in mux-file.ts) and
// hand the element a blob object URL instead. Caller owns revoking it.
/** Checks an OK response and reads its bytes, applying the size cap and the forced MIME type. */
async function bytesOf(resp: Response, opts: FetchMediaOpts): Promise<Blob> {
    if (!resp.ok) throw await fetchFailed(resp);
    if (opts.maxBytes != null) {
        const declared = Number(resp.headers.get("Content-Length"));
        if (declared > opts.maxBytes) {
            void resp.body?.cancel().catch(() => {});
            throw new MediaTooLargeError(declared);
        }
    }
    const blob = await resp.blob();
    if (opts.maxBytes != null && blob.size > opts.maxBytes) throw new MediaTooLargeError(blob.size);
    return opts.type && blob.type !== opts.type ? new Blob([blob], { type: opts.type }) : blob;
}

/**
 * The bytes of a local file, and srv's validator for them, or `notModified` when a conditional read (`ifNoneMatch`)
 * confirmed the bytes it already has. A caller that keeps bytes can present the validator on its next read.
 */
export async function fetchMediaBlobResult(path: string, opts: FetchMediaOpts = {}): Promise<MediaBlobResult> {
    const headers = authHeaders(opts.ifNoneMatch ? { "If-None-Match": opts.ifNoneMatch } : {});
    const resp = await fetch(streamUrl(path, opts.blockId), { headers, signal: opts.signal });
    const etag = resp.headers.get("ETag");
    if (resp.status === 304) {
        void resp.body?.cancel().catch(() => {});
        return { blob: null, etag, notModified: true };
    }
    return { blob: await bytesOf(resp, opts), etag, notModified: false };
}

/** The bytes of a local file. Throws over `maxBytes`, or srv's refusal. */
export async function fetchMediaBlob(path: string, opts: FetchMediaOpts = {}): Promise<Blob> {
    const headers = authHeaders();
    const resp = await fetch(streamUrl(path, opts.blockId), { headers, signal: opts.signal });
    return bytesOf(resp, opts);
}

export interface MediaRange {
    /** The requested bytes, or `null` if srv ignored the Range (then nothing was read). */
    blob: Blob | null;
    /** The whole file's size. */
    total: number;
}

/**
 * Reads bytes `start..=end` of a local file (srv answers `206`), and the whole
 * file's size from `Content-Range`: a poster frame or a size, without
 * downloading the file (§5).
 */
export async function fetchMediaRange(
    path: string,
    start: number,
    end: number,
    opts: { signal?: AbortSignal; type?: string; blockId?: string } = {},
): Promise<MediaRange> {
    const headers = authHeaders({ Range: `bytes=${start}-${end}` });
    const resp = await fetch(streamUrl(path, opts.blockId), { headers, signal: opts.signal });
    if (!resp.ok) throw await fetchFailed(resp);
    if (resp.status !== 206) {
        void resp.body?.cancel().catch(() => {});
        return { blob: null, total: Number(resp.headers.get("Content-Length")) || 0 };
    }
    const total = Number(/\/(\d+)\s*$/.exec(resp.headers.get("Content-Range") ?? "")?.[1] ?? 0);
    const blob = await resp.blob();
    return { blob: opts.type && blob.type !== opts.type ? new Blob([blob], { type: opts.type }) : blob, total };
}
