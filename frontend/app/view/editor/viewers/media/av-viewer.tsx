// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Editor's audio and video viewer, moved from the retired Media pane:
 * native `<video>` / `<audio>` controls, a fade-in once the
 * first frame is there, and the browser's own error code when a file won't
 * play (a missing codec reads differently from a damaged file). Nothing
 * plays on its own. Only the tab in front is mounted, so a video behind
 * another tab stops. Loop, speed in quarter steps and (for video) a frame step
 * sit in the viewer bar and on YouTube's keys (`L`, `<` `>`, `,` `.`).
 * docs/specs/SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.4.3, §4.13.
 */

import { describeMediaError, NATIVE_PLAYER_CONTROLS_LIST } from "@/app/element/local-media";
import { formatBytes } from "@/util/format-bytes";
import { EASE_STANDARD } from "@/app/motion/tokens";
import { Button, IconButton } from "@/app/element/ui";
import { createEffect, createSignal, on, Show, type JSX } from "solid-js";
import { createFileBytes } from "../file-bytes";
import { ViewerBar, type ViewerBarProps } from "../viewer-bar";
import { formatRate } from "./av-controls";
import { createAvPlayback } from "./av-playback";
import { t } from "@/app/i18n/i18n";

export interface AvViewerProps {
    path: string;
    file?: File;
    revision: number;
    /** From the probe or the dropped file's type: audio/… or video/…. */
    mime: string;
    size?: number;
    bar: Omit<ViewerBarProps, "start" | "facts">;
}

export function AvViewer(props: AvViewerProps): JSX.Element {
    const bytes = createFileBytes(() => ({ path: props.path, file: props.file, revision: props.revision }));
    const [ready, setReady] = createSignal(false);
    const [duration, setDuration] = createSignal<number | null>(null);
    const isAudio = () => props.mime.startsWith("audio/");
    const playback = createAvPlayback({ file: () => props.path + "|" + (props.file?.name ?? ""), isAudio });
    createEffect(on(bytes.url, () => setReady(false), { defer: true }));
    const fade = () => ({ opacity: ready() ? 1 : 0, transition: `opacity var(--duration-quick) ${EASE_STANDARD}` });
    const loaded = (el: HTMLMediaElement) => {
        setReady(true);
        if (Number.isFinite(el.duration)) setDuration(el.duration);
        playback.loaded(el);
    };
    const { loop, rate, setRate, act, onKeyDown } = playback;

    const facts = (): string[] => {
        const out: string[] = [];
        const d = duration();
        if (d != null) out.push(formatDuration(d));
        const size = props.size ?? props.file?.size;
        if (size != null) out.push(formatBytes(size));
        const type = props.mime.split("/")[1]?.toUpperCase();
        if (type) out.push(type);
        return out;
    };

    return (
        <div class="editor-viewer av-viewer" onKeyDown={onKeyDown}>
            <ViewerBar
                {...props.bar}
                facts={facts()}
                start={
                    <>
                        <IconButton
                            icon="repeat"
                            density="compact"
                            pressed={loop()}
                            label={loop() ? t("editorAv.looping") : t("editorAv.loop")}
                            onClick={() => act("loop")}
                        />
                        <IconButton icon="backward" density="compact" label={t("editorAv.slower")} onClick={() => act("slower")} />
                        <Button density="compact" title={t("editorAv.normal")} pressed={rate() === 1} onClick={() => setRate(1)}>
                            {formatRate(rate())}
                        </Button>
                        <IconButton icon="forward" density="compact" label={t("editorAv.faster")} onClick={() => act("faster")} />
                        <Show when={!isAudio()}>
                            <IconButton icon="angle-left" density="compact" label={t("editorAv.frameBack")} onClick={() => act("frame-back")} />
                            <IconButton icon="angle-right" density="compact" label={t("editorAv.frameForward")} onClick={() => act("frame-forward")} />
                        </Show>
                    </>
                }
            />
            <div class="av-viewer-content">
                <Show when={bytes.error()}>
                    <div class="editor-viewer-message" role="alert">
                        {bytes.error()}
                    </div>
                </Show>
                <Show when={!bytes.error() && !bytes.url()}>
                    <div class="editor-viewer-message">{t("editorAv.loading")}</div>
                </Show>
                <Show when={!bytes.error() && bytes.url()}>
                    <Show
                        when={isAudio()}
                        fallback={
                            <video
                                ref={playback.bind}
                                class="av-viewer-video"
                                style={fade()}
                                src={bytes.url()!}
                                controls
                                controlslist={NATIVE_PLAYER_CONTROLS_LIST}
                                preload="metadata"
                                onLoadedData={(e) => loaded(e.currentTarget)}
                                onError={(e) => bytes.setError(t("editorAv.videoFailed", { reason: describeMediaError(e.currentTarget) }))}
                            />
                        }
                    >
                        <audio
                            ref={playback.bind}
                            class="av-viewer-audio"
                            style={fade()}
                            src={bytes.url()!}
                            controls
                            controlslist={NATIVE_PLAYER_CONTROLS_LIST}
                            preload="metadata"
                            onLoadedData={(e) => loaded(e.currentTarget)}
                            onError={(e) => bytes.setError(t("editorAv.audioFailed", { reason: describeMediaError(e.currentTarget) }))}
                        />
                    </Show>
                </Show>
            </div>
        </div>
    );
}

/** "1:05", "1:02:09". */
export function formatDuration(seconds: number): string {
    const s = Math.round(seconds);
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const sec = String(s % 60).padStart(2, "0");
    return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`;
}
