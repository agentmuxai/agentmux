// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The line that says which browser pane is using the camera, the microphone or the screen, with its Stop.
 *
 * Spec: `docs/specs/SPEC_BROWSER_PANE_CAMERA_ACCESS_2026_09_01.md` §4, §3.7.
 *
 * §4 makes three things non-negotiable once a pane can capture at all:
 * visible while live, revocable in one click, and a revoke that actually stops
 * the stream rather than only preventing future ones. This component is the
 * first two; the host command it calls is the third.
 *
 * # The host's word, never a guess
 *
 * What is captured comes from the host (`browser_panes/media_capture.rs`): its
 * `pane-media-capture-changed` event, and `mediaCaptures` for a window that just
 * loaded or that saw a pane go. A line is taken away only on that word, not on a
 * click or on a pane's disappearance: showing "not capturing" while something
 * captures is the lie this line exists to prevent.
 *
 * # Why it is a row of the window, not a card over it or a part of the pane
 *
 * A pane's page is a native surface: drawn over it, the line would need a hole
 * cut in it, and anything inside the pane could be imitated by the page. In a row
 * of its own above the status bar (and after the SSH approvals, whose card lies
 * over what comes before it) nothing covers it, at any zoom or width. Only
 * the "Stop?" question is asked in the pane itself, as a pane modal over the one
 * pane being stopped.
 */

import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import type { JSX } from "solid-js";
import { ConfirmModal } from "@/element/confirm-modal";
import { MOS } from "@/app/store/global";
import { openPaneModal, type PaneRequestHandle, type PaneRequestProps } from "@/app/store/pane-requests";
import { Button } from "@/element/ui";
import { revealBlock } from "@/app/util/reveal-block";
import { getApi } from "@/util/app-api";
import { Z_CAPTURE_INDICATOR } from "@/app/zindex";
import { appLocale, t } from "@/app/i18n/i18n";
import { displayOrigin } from "./pane-media-permission-prompt";
import "./pane-media-capture-indicator.scss";

/** How long the host gets to answer Stop: it takes up to 5 s itself (`UI_WAIT`, crates/cef media_capture.rs). */
const STOP_ANSWER_MS = 10_000;
/** How long a reloaded page gets to let go before the line says that it hasn't. */
const STOP_WAIT_MS = 5_000;

/** Why a pane couldn't be shown when it isn't there at all: no page to lose by stopping at once. */
const NO_PANE: ReadonlySet<string> = new Set(["not-found", "gone"]);

/** "camera and microphone": what is in use, and nothing that isn't. */
function capturedDevices(c: PaneMediaCapture): string {
    const devices: string[] = [];
    if (c.camera) devices.push(t("paneMedia.indicator.camera"));
    if (c.microphone) devices.push(t("paneMedia.indicator.microphone"));
    if (c.screen) devices.push(t("paneMedia.indicator.screen"));
    if (c.systemAudio) devices.push(t("paneMedia.indicator.systemAudio"));
    return new Intl.ListFormat(appLocale(), { type: "conjunction" }).format(devices);
}

/** "meet.example.com is using your camera and microphone". */
export function describeCapture(c: PaneMediaCapture): string {
    return t("paneMedia.indicator.using", {
        site: c.origin ? displayOrigin(c.origin) : t("paneMedia.indicator.unknownSite"),
        devices: capturedDevices(c),
    });
}

/** "Stop and reload?", drawn over the pane whose capture would stop. */
function StopCaptureConfirm(props: { devices: () => string; onStop: () => void; onCancel: () => void } & PaneRequestProps): JSX.Element {
    return (
        <ConfirmModal
            open={true}
            scope="pane"
            title={t("paneMedia.stopCapture.title", { devices: props.devices() })}
            // The reload is not an implementation detail to hide.
            // CEF cannot terminate a live capture any other way
            // (§3.7), so stopping it genuinely costs the page's
            // state, and the user should know before clicking.
            description={t("paneMedia.stopCapture.description")}
            confirmLabel={t("mediaCapture.stopAndReload")}
            destructive={true}
            onConfirm={props.onStop}
            onCancel={props.onCancel}
        />
    );
}

/** One pane's line. `onGone`: its block was deleted. */
function CaptureLine(props: { capture: PaneMediaCapture; onGone: () => void }): JSX.Element {
    const blockId = props.capture.blockId;
    const [stopping, setStopping] = createSignal(false);
    const [problem, setProblem] = createSignal("");
    // The open "Stop?" question: a second click on Stop doesn't stack another.
    let asking: PaneRequestHandle | undefined;
    let waiting: ReturnType<typeof setTimeout> | undefined;
    // Which Stop is the last one: an answer to an earlier one says nothing about it.
    let attempt = 0;
    // Not loaded yet isn't gone: only a pane that was there and then went is.
    let seen = false;
    let gone = false;
    createEffect(() => {
        const present = !!MOS.getMuxObjectAtom<Block>(`block:${blockId}`)();
        if (present) seen = true;
        else if (seen && !gone) {
            gone = true;
            props.onGone();
        }
    });
    const closeQuestion = () => {
        asking?.close();
        asking = undefined;
    };
    onCleanup(() => {
        attempt += 1;
        clearTimeout(waiting);
        closeQuestion();
    });

    const failed = (why: string) => {
        setStopping(false);
        setProblem(why);
    };
    // The line isn't taken away here: the host says when the capture is over (`onGone` asks it).
    const stop = async () => {
        closeQuestion();
        setProblem("");
        setStopping(true);
        const mine = ++attempt;
        const failAfter = (ms: number, why: string) => {
            clearTimeout(waiting);
            waiting = setTimeout(() => failed(why), ms);
        };
        // The request itself has no time limit: Stop must not stay on "Stopping" when no answer comes.
        failAfter(STOP_ANSWER_MS, t("paneMedia.indicator.stopFailed"));
        try {
            const left = await getApi().browserPanes.revokeMedia(blockId);
            // Also for an earlier Stop: it only asks the host again.
            if (!left.capturing) props.onGone();
            if (mine !== attempt) return;
            clearTimeout(waiting);
            if (!left.capturing) return;
            if (!left.live) return failed(t("paneMedia.indicator.stillOnNoPane"));
            failAfter(STOP_WAIT_MS, t("paneMedia.indicator.stillOn"));
        } catch (e) {
            console.error("[pane-media] revoke failed", e);
            if (mine !== attempt) return;
            clearTimeout(waiting);
            failed(t("paneMedia.indicator.stopFailed"));
        }
    };
    const cancel = () => {
        closeQuestion();
        setProblem("");
    };
    // Doesn't wait for the pane to be shown: Stop must answer again as soon as the question is cancelled.
    const ask = () => {
        // No page to lose and nowhere to ask.
        if (gone) return void stop();
        setProblem("");
        // The person asked by clicking Stop, so nothing else waits on them.
        asking ??= openPaneModal(blockId, StopCaptureConfirm, { devices: () => capturedDevices(props.capture), onStop: () => void stop(), onCancel: cancel }, { source: "media-stop", waits: false, operatorOnly: false, onGone: closeQuestion });
        const question = asking;
        // The pane may be in another tab: show it, so the question has somewhere to appear. Also when it was asked before.
        void revealBlock(blockId, { source: "media-stop", focusCaret: false, localOnly: true, quiet: true }).then((shown) => {
            if (shown.ok !== false || shown.reason === "superseded" || asking !== question) return;
            if (NO_PANE.has(shown.reason)) return void stop();
            // The page is there: it is reloaded only on a yes, and the question may be on screen all the same.
            setProblem(t("paneMedia.indicator.askNotShown"));
        });
    };

    return (
        <div class="pane-media-capture__line">
            <span class="pane-media-capture__dot" aria-hidden="true" />
            <span class="pane-media-capture__text">
                {describeCapture(props.capture)}
                <Show when={problem()}>
                    <span class="pane-media-capture__problem">{problem()}</span>
                </Show>
            </span>
            <Button density="compact" class="pane-media-capture__stop" disabled={stopping()} onClick={ask}>
                {stopping() ? t("paneMedia.indicator.stopping") : t("paneMedia.indicator.stop")}
            </Button>
        </div>
    );
}

export function PaneMediaCaptureIndicator(): JSX.Element {
    const [captures, setCaptures] = createSignal<ReadonlyMap<string, PaneMediaCapture>>(new Map());
    const blockIds = createMemo(() => [...captures().keys()], [], { equals: (a, b) => a.join() === b.join() });
    let events = 0;
    let disposed = false;

    // The host's whole list, again when an event came in while it was on its way.
    const refresh = async () => {
        try {
            for (let before = -1; before !== events && !disposed; ) {
                before = events;
                const now = await getApi().browserPanes.mediaCaptures();
                if (before === events && !disposed) setCaptures(new Map(now.map((c) => [c.blockId, c])));
            }
        } catch (e) {
            // What is shown stays: the host didn't say otherwise.
            console.error("[pane-media] couldn't ask what is captured", e);
        }
    };

    onMount(() => {
        let dispose: (() => void) | undefined;
        void getApi()
            .listen<PaneMediaCapture>("pane-media-capture-changed", (c) => {
                if (!c || typeof c.blockId !== "string") return;
                events += 1;
                setCaptures((prev) => {
                    const next = new Map(prev);
                    if (c.hasVideo || c.hasAudio) next.set(c.blockId, c);
                    else next.delete(c.blockId);
                    return next;
                });
            })
            .then((d) => {
                if (disposed) return d();
                dispose = d;
                // Captures that began before this window was listening.
                void refresh();
            });
        onCleanup(() => {
            disposed = true;
            dispose?.();
        });
    });

    return (
        <Show when={blockIds().length > 0}>
            <div class="pane-media-capture" role="status" aria-live="polite" style={{ "z-index": Z_CAPTURE_INDICATOR }}>
                <For each={blockIds()}>
                    {(id) => <Show when={captures().get(id)}>{(c) => <CaptureLine capture={c()} onGone={() => void refresh()} />}</Show>}
                </For>
            </div>
        </Show>
    );
}
