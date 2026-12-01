// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * The message preview's state: which image or video is shown, the original file of it and, for images, of the
 * one on each side (loaded through the same authed route and cap as the inline image), and the keys
 * (SPEC_AGENT_PANE_IMAGE_ARROWS_2026_11_06.md §3).
 */

import {
    extOf,
    fetchMediaBlob,
    INLINE_AV_MAX_BYTES,
    INLINE_IMAGE_MAX_BYTES,
    MediaTooLargeError,
} from "@/app/element/local-media";
import { borrowMediaBlob, mediaShareKey } from "@/app/element/media-blob-share";
import type { MediaGalleryItem, VideoHandoff } from "@/app/element/markdown-media";
import { markEnd } from "@/perf";
import { createEffect, createSignal, on, onCleanup } from "solid-js";

/** Where an enlarged video ended: the inline player for the same file carries on from here (paused). */
export type VideoHandback = { path: string; time: number; muted: boolean };

export type MessageImageLightboxProps = {
    items: MediaGalleryItem[];
    /** The image or video the person clicked. */
    index: number;
    /** Set when a playing inline video was enlarged: the enlarged one starts from its time and sound. */
    start?: VideoHandoff;
    /** `back` is set when a video was on show: where it was. */
    onClose: (back?: VideoHandback) => void;
    /** Close, then open this file in the Editor (zoom and pan live there). */
    onOpenEditor: (path: string) => void;
    /** The agent pane the message is in: srv reads a container agent's paths from its own folders only. */
    blockId?: string;
};

const isVideo = (item: MediaGalleryItem | undefined): boolean => item?.kind === "video";

/** One file's load: a blob URL and what is known of it, or why there is none. */
export type ImageEntry =
    | { kind: "loading"; /** A video's poster frame, from the inline player, to show while the file loads. */ poster?: string; release?: () => void }
    | {
          kind: "ready";
          url: string;
          bytes: number;
          /** Set when the URL is the inline player's: let go of, not revoked. */
          release?: () => void;
          /** The poster frame kept over the player until it has drawn its own, and its hold. */
          poster?: string;
          releasePoster?: () => void;
      }
    | { kind: "too-large" }
    | { kind: "missing" };

export type MessageLightboxState = ReturnType<typeof createMessageLightbox>;

/** Steps between two positions of a ring of `n`. */
export function ringDistance(a: number, b: number, n: number): number {
    const d = Math.abs(a - b);
    return Math.min(d, n - d);
}

/** What the last load cost, for the enlarge's timing line (frontend/perf/marks.ts, `video-enlarge`). */
let lastLoad: { path: string; fetchMs: number; blobMs: number; bytes: number } | undefined;

/** The files loaded so far, by path: each one's blob URL or why there is none. */
function createImageStore(abort: AbortController, videoPaths: () => Set<string>, blockId?: () => string | undefined) {
    const [entries, setEntries] = createSignal<Record<string, ImageEntry>>({});
    const revoke = (e: ImageEntry | undefined) => {
        if (e?.kind === "ready") {
            (e.release ?? (() => URL.revokeObjectURL(e.url)))();
            e.releasePoster?.();
        } else if (e?.kind === "loading") e.release?.();
    };
    const put = (path: string, e: ImageEntry | undefined) =>
        setEntries((all) => {
            const next = { ...all };
            if (e) next[path] = e;
            else delete next[path];
            return next;
        });
    const load = async (path: string): Promise<void> => {
        if (entries()[path]) return;
        if (videoPaths().has(path)) {
            // A video the inline player has already read is shown from its bytes: no second read of up to 200 MB. One it has
            // not played shows its poster frame at once while the file loads.
            const held = borrowMediaBlob(mediaShareKey(path, blockId?.(), "file"));
            if (held) {
                lastLoad = { path, fetchMs: 0, blobMs: 0, bytes: held.bytes };
                put(path, { kind: "ready", url: held.url, bytes: held.bytes, release: held.release });
                return;
            }
            const poster = borrowMediaBlob(mediaShareKey(path, blockId?.(), "poster"));
            put(path, { kind: "loading", poster: poster?.url, release: poster?.release });
        } else {
            put(path, { kind: "loading" });
        }
        try {
            const t0 = performance.now();
            const blob = await fetchMediaBlob(path, {
                maxBytes: videoPaths().has(path) ? INLINE_AV_MAX_BYTES : INLINE_IMAGE_MAX_BYTES,
                type: extOf(path) === "svg" ? "image/svg+xml" : undefined,
                signal: abort.signal,
                blockId: blockId?.(),
            });
            const t1 = performance.now();
            // Let go of a result nobody is waiting for: the entry was dropped while it loaded.
            if (abort.signal.aborted || entries()[path]?.kind !== "loading") return;
            // Its poster stays, over the player, until the player has drawn its own frame.
            const held = entries()[path] as Extract<ImageEntry, { kind: "loading" }>;
            const url = URL.createObjectURL(blob);
            lastLoad = { path, fetchMs: t1 - t0, blobMs: performance.now() - t1, bytes: blob.size };
            put(path, { kind: "ready", url, bytes: blob.size, poster: held.poster, releasePoster: held.release });
        } catch (e) {
            if (abort.signal.aborted || entries()[path]?.kind !== "loading") return;
            put(path, { kind: e instanceof MediaTooLargeError ? "too-large" : "missing" });
        }
    };
    /**
     * Lets go of every file that is not within one step of position `i` of `paths` (a repeated file stays while
     * any of its places is). A video is only ever kept while it is the one shown: it can be 200 MB.
     */
    const dropFarFrom = (i: number, paths: string[]) => {
        const videos = videoPaths();
        const near = new Set(
            paths.filter((p, pos) => (videos.has(p) ? pos === i : ringDistance(pos, i, paths.length) <= 1)),
        );
        for (const [path, e] of Object.entries(entries())) {
            if (paths.includes(path) && !near.has(path)) {
                revoke(e);
                put(path, undefined);
            }
        }
    };
    const releaseAll = () => Object.values(entries()).forEach(revoke);
    return { entries, load, dropFarFrom, releaseAll };
}

/** The keys the preview answers to; a modifier held means a shortcut, not ours. */
function previewKeys(k: {
    close: () => void;
    go: (to: number) => void;
    at: () => number;
    last: () => number;
    editor: () => void;
    actualSize: () => void;
    playPause: () => void;
    seek: (seconds: number) => void;
}) {
    const keys: Record<string, () => void> = {
        Escape: k.close,
        ArrowLeft: () => k.go(k.at() - 1),
        ArrowRight: () => k.go(k.at() + 1),
        Home: () => k.go(0),
        End: () => k.go(k.last()),
        e: k.editor,
        E: k.editor,
        "1": k.actualSize,
        " ": k.playPause,
        j: () => k.seek(-10),
        J: () => k.seek(-10),
        l: () => k.seek(10),
        L: () => k.seek(10),
    };
    return (e: KeyboardEvent) => {
        // A button or the player itself already acts on Space (and Enter) when it has the focus.
        if (e.key === " " && (e.target instanceof HTMLButtonElement || e.target instanceof HTMLVideoElement)) return;
        const act = e.ctrlKey || e.metaKey || e.altKey ? undefined : keys[e.key];
        if (!act) return;
        e.preventDefault();
        // So Escape doesn't also close whatever is under the preview.
        if (e.key === "Escape") e.stopPropagation();
        act();
    };
}

/** Says, once the poster frame shown while a video loads is on screen, how long the press took to get there. */
function reportPosterFrame(video: HTMLVideoElement): void {
    if (typeof video.requestVideoFrameCallback !== "function") return;
    video.requestVideoFrameCallback(() => {
        const ms = markEnd("video-enlarge-poster", "painted");
        if (ms != null) console.info(`[perf] video-enlarge poster-frame ms=${Math.round(ms)}`);
    });
}

/** Says, once the enlarged video has drawn its first frame, how long the press took to get there and where it went. */
function reportFirstFrame(video: HTMLVideoElement, path: string | undefined): void {
    if (typeof video.requestVideoFrameCallback !== "function") return;
    video.requestVideoFrameCallback(() => {
        const ms = markEnd("video-enlarge", "first-frame");
        if (ms == null) return;
        const load = lastLoad?.path === path ? lastLoad : undefined;
        console.info(
            `[perf] video-enlarge first-frame ms=${Math.round(ms)} fetch-ms=${Math.round(load?.fetchMs ?? 0)}` +
                ` blob-ms=${Math.round(load?.blobMs ?? 0)} bytes=${load?.bytes ?? 0}`
        );
    });
}

/**
 * The enlarged player: the element on show, where an inline player left off (used once, for the file it was taken
 * from), and the keys' play, pause and skip. The player stands in its box from the start, hidden: the poster frame
 * is drawn over that same box until the player has the frame it will start on, so nothing jumps or flashes.
 */
function createVideoPlayer(item: () => MediaGalleryItem | undefined, start: VideoHandoff | undefined) {
    let el: HTMLVideoElement | undefined;
    let handoff = start;
    // The file the player has a frame for (the `src` it showed it from), and the poster's shape, for the box.
    const [shownSrc, setShownSrc] = createSignal<string>();
    const [shape, setShape] = createSignal<{ path?: string; w: number; h: number }>(start?.size && { path: start.path, ...start.size });
    return {
        /** The poster frame of a video that is still loading just mounted: its shape is the box the player will fill. */
        setPoster: (video: HTMLVideoElement) => {
            reportPosterFrame(video);
            const path = item()?.path;
            const take = () => video.videoWidth && setShape({ path, w: video.videoWidth, h: video.videoHeight });
            if (video.readyState >= 1) take();
            else video.addEventListener("loadedmetadata", take, { once: true });
        },
        /** True once the player has drawn the frame it starts on, for the file at `src`. */
        shownFor: (src: string | undefined) => !!src && shownSrc() === src,
        /** The shown video's own size, from its poster: the player's box before it has the file, the one it will have. */
        box: () => (shape()?.path === item()?.path ? shape() : undefined),
        /** A video element just mounted for the shown item: it carries on from the inline player's time and sound. */
        setVideo: (video: HTMLVideoElement) => {
            el = video;
            video.muted = true;
            reportFirstFrame(video, item()?.path);
            // Shown at its first frame, or, when it was sent to a time, at the frame of that time (not the one at 0).
            let seeking = false;
            const reveal = () => setShownSrc(video.getAttribute("src") ?? undefined);
            video.addEventListener("loadeddata", () => !seeking && reveal());
            video.addEventListener("seeked", () => seeking && ((seeking = false), reveal()));
            video.addEventListener("error", reveal);
            const from = handoff;
            if (!from || from.path !== item()?.path) return;
            handoff = undefined;
            video.muted = from.muted;
            video.addEventListener(
                "loadedmetadata",
                () => {
                    seeking = from.time > 0;
                    video.currentTime = from.time;
                    if (!from.paused) void video.play().catch(() => {});
                },
                { once: true },
            );
        },
        /** The shown video's place and sound, for the inline player to carry on from. */
        read: (): VideoHandback | undefined => {
            const here = item();
            if (!el?.isConnected || !isVideo(here)) return undefined;
            return { path: here.path, time: el.currentTime, muted: el.muted };
        },
        playPause: () => {
            if (!el?.isConnected) return;
            if (el.paused) void el.play().catch(() => {});
            else el.pause();
        },
        seek: (seconds: number) => {
            if (!el?.isConnected) return;
            el.currentTime = Math.max(0, Math.min(el.duration || Infinity, el.currentTime + seconds));
        },
    };
}

export function createMessageLightbox(props: MessageImageLightboxProps) {
    const [index, setIndex] = createSignal(props.index);
    const [sizes, setSizes] = createSignal<Record<string, string>>({});
    const [actual, setActual] = createSignal(false);
    const abort = new AbortController();
    const store = createImageStore(abort, () => new Set(props.items.filter(isVideo).map((it) => it.path)), () => props.blockId);
    let dialogRef: HTMLDivElement | undefined;

    const n = () => props.items.length;
    const item = () => props.items[Math.min(index(), n() - 1)];
    const player = createVideoPlayer(item, props.start);
    const at = (i: number): MediaGalleryItem | undefined => props.items[((i % n()) + n()) % n()];
    const entry = (): ImageEntry | undefined => (item() ? store.entries()[item()!.path] : undefined);

    // The shown image first, then the one on each side once it has settled, so a step is instant. An
    // image two steps away is let go.
    createEffect(
        on(index, (i) => {
            const here = item();
            if (!here) return;
            setActual(false);
            void store.load(here.path).then(() => {
                if (index() !== i) return;
                for (const d of [1, -1]) {
                    const near = at(i + d);
                    // A neighbouring video is read when it is stepped to, not ahead of time.
                    if (near && !isVideo(near)) void store.load(near.path);
                }
            });
            store.dropFarFrom(i, props.items.map((it) => it.path));
        }),
    );
    onCleanup(() => {
        abort.abort();
        store.releaseAll();
    });

    const go = (to: number) => {
        if (n() > 0) setIndex(((to % n()) + n()) % n());
    };
    const close = () => props.onClose(player.read());
    const openEditor = () => {
        const here = item();
        if (here) props.onOpenEditor(here.path);
    };
    return {
        index,
        item,
        entry,
        actual,
        toggleActual: () => !isVideo(item()) && setActual((a) => !a),
        isVideo: () => isVideo(item()),
        setVideo: player.setVideo,
        setPoster: player.setPoster,
        videoShown: player.shownFor,
        videoBox: player.box,
        close,
        label: () => {
            const here = item();
            return `${isVideo(here) ? "Video" : "Image"} ${Math.min(index(), n() - 1) + 1} of ${n()}: ${here?.alt || here?.name}`;
        },
        size: () => (item() ? sizes()[item()!.path] : undefined),
        setSize: (path: string, w: number, h: number) => setSizes((all) => ({ ...all, [path]: `${w}×${h}` })),
        count: n,
        go,
        openEditor,
        onKeyDown: previewKeys({
            close,
            go,
            at: index,
            last: () => n() - 1,
            editor: openEditor,
            actualSize: () => !isVideo(item()) && setActual((on) => !on),
            playPause: player.playPause,
            seek: player.seek,
        }),
        setDialog: (el: HTMLDivElement) => {
            dialogRef = el;
        },
        dialog: () => dialogRef,
    };
}
