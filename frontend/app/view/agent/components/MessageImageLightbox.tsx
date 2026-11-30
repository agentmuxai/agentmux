// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * Preview of one image or video of an agent's message, over the whole tab it is in, with ←/→ to step through the
 * message's other images and videos, Esc to close and Open in editor for the one shown. A click on an image
 * switches between fitting the tab and its actual size. The shell and styles are the attachment preview's
 * (attachments/AttachmentLightbox.tsx); the files are local, not attachment ids
 * (SPEC_AGENT_PANE_IMAGE_ARROWS_2026_11_06.md).
 */

import { NATIVE_PLAYER_CONTROLS_LIST } from "@/app/element/local-media";
import { showMediaCopyMenu, sourceFromUrl } from "@/app/element/media-copy";
import { Modal } from "@/app/element/modal";
import { t } from "@/app/i18n/i18n";
import { tip } from "@/app/element/tip";
import { Button, CloseButton, IconButton } from "@/app/element/ui";
import { formatBytes } from "@/util/format-bytes";
import { Show, type JSX } from "solid-js";
import { createMessageLightbox, type MessageImageLightboxProps, type MessageLightboxState } from "./message-image-lightbox-state";
import { keyLabel } from "@/app/keybindings";

const BLOCK = "agent-attachment-lightbox";

/** A video: the player stands in its box from the start, hidden, and the poster frame covers that same box until the player has its frame. */
function VideoPicture(props: { s: MessageLightboxState }): JSX.Element {
    const s = props.s;
    const url = () => (s.entry()?.kind === "ready" ? (s.entry() as { url: string }).url : undefined);
    const poster = () => {
        const e = s.entry();
        return e?.kind === "loading" || e?.kind === "ready" ? e.poster : undefined;
    };
    const gone = () => s.entry()?.kind === "missing" || s.entry()?.kind === "too-large";
    // The player has the box it will have from its first layout and keeps it once shown: it adds the video's width to what the
    // shrink-to-fit panel is sized from, and fills the panel's width (a video narrower than the panel's least width is stretched
    // to it). Hidden and shown is one rule, so the panel and the picture cannot change when the frame arrives, in any engine.
    const playerBox = (): JSX.CSSProperties | undefined => {
        const b = s.videoBox();
        return b ? { width: `${b.w}px`, "min-width": "100%", "max-width": "100%", height: "auto", "aspect-ratio": `${b.w} / ${b.h}` } : undefined;
    };
    return (
        <Show when={!gone()} fallback={<span class={`${BLOCK}__missing`}>{t("mediaPreview.videoGone")}</span>}>
            <video
                ref={s.setVideo}
                src={url()}
                classList={{ [`${BLOCK}__player--pending`]: !s.videoShown(url()) }}
                style={playerBox()}
                controls
                controlslist={NATIVE_PLAYER_CONTROLS_LIST}
                playsinline
                aria-label={s.item()?.alt || s.item()?.name}
                onContextMenu={(e) => {
                    // Read now: by the time a menu item is picked the event is over and has no currentTarget.
                    const video = e.currentTarget;
                    const src = url();
                    if (src) showMediaCopyMenu(e, sourceFromUrl(src, { kind: "video", path: s.item()?.path, element: () => video }));
                }}
                onLoadedMetadata={(e) => s.setSize(s.item()!.path, e.currentTarget.videoWidth, e.currentTarget.videoHeight)}
            />
            <Show when={!s.videoShown(url())}>
                <div class={`${BLOCK}__cover`}>
                    <Show when={poster()}>
                        {(p) => <video ref={s.setPoster} src={`${p()}#t=0.1`} preload="auto" muted playsinline aria-hidden="true" />}
                    </Show>
                    <span class={`${BLOCK}__missing`}>{t("mediaPreview.loading")}</span>
                </div>
            </Show>
        </Show>
    );
}

function Picture(props: { s: MessageLightboxState }): JSX.Element {
    const s = props.s;
    const url = () => (s.entry()?.kind === "ready" ? (s.entry() as { url: string }).url : undefined);
    return (
        <Show when={!s.isVideo()} fallback={<VideoPicture s={s} />}>
            <Show
                when={url()}
                fallback={
                    <span class={`${BLOCK}__missing`}>
                        {s.entry()?.kind === "missing" || s.entry()?.kind === "too-large" ? t("mediaPreview.imageGone") : t("mediaPreview.loading")}
                    </span>
                }
            >
                {(src) => (
                    <img
                        src={src()}
                        alt={s.item()?.alt || s.item()?.name || ""}
                        classList={{ "is-actual": s.actual() }}
                        {...tip(s.actual() ? "Fit to the window (1)" : "Actual size (1)")}
                        onClick={s.toggleActual}
                        onContextMenu={(e) => showMediaCopyMenu(e, sourceFromUrl(src(), { path: s.item()?.path }))}
                        onLoad={(e) => s.setSize(s.item()!.path, e.currentTarget.naturalWidth, e.currentTarget.naturalHeight)}
                    />
                )}
            </Show>
        </Show>
    );
}

function Meta(props: { s: MessageLightboxState }): JSX.Element {
    const e = () => props.s.entry();
    const bytes = () => (e()?.kind === "ready" ? formatBytes((e() as { bytes: number }).bytes) : undefined);
    // A video's panel is as wide as its bar needs: the size and weight appear when the file has arrived, so their room is
    // kept from the start (the stylesheet), and the panel does not widen, nor the bar unwrap, when they do.
    return (
        <Show when={bytes() || props.s.isVideo()}>
            <span class={`${BLOCK}__meta`} classList={{ [`${BLOCK}__meta--reserved`]: props.s.isVideo() }}>
                <span class={`${BLOCK}__meta-text`}>{[props.s.size(), bytes()].filter(Boolean).join(" · ")}</span>
            </span>
        </Show>
    );
}
function Actions(props: { s: MessageLightboxState; onClose: () => void }): JSX.Element {
    const s = props.s;
    return (
        <span class={`${BLOCK}__actions`}>
            <IconButton icon="chevron-left" label={t("mediaPreview.previous")} tooltip={false} title={t("mediaPreview.previousTip")} onClick={() => s.go(s.index() - 1)} />
            <span class="pos">
                {Math.min(s.index(), s.count() - 1) + 1} / {s.count()}
            </span>
            <IconButton icon="chevron-right" label={t("mediaPreview.next")} tooltip={false} title={t("mediaPreview.nextTip")} onClick={() => s.go(s.index() + 1)} />
            <Button title={t("mediaPreview.openEditorTip")} onClick={s.openEditor}>
                {t("mediaPreview.openEditor")}
            </Button>
            <CloseButton label={t("mediaPreview.close")} tooltip={false} title={t("mediaPreview.closeTip", { key: keyLabel("Escape") })} onClick={props.onClose} />
        </span>
    );
}

/** The keys this preview answers to, for the item shown. */
function hint(s: MessageLightboxState): string {
    const step = s.count() > 1 ? "← → step · " : "";
    return s.isVideo()
        ? `${step}Space play · J L skip 10 s · E editor · Esc close`
        : `${step}1 or click: actual size · E editor · Esc close`;
}

export function MessageImageLightbox(props: MessageImageLightboxProps): JSX.Element {
    const s = createMessageLightbox(props);
    return (
        // A tab modal: it covers the whole tab the message is in, not just its pane (Escape and a click outside
        // close it; the tab bar and other tabs stay live). The arrows are this dialog's own keys.
        <Modal
            open={true}
            scope="tab"
            size="fit"
            panelClass={`${BLOCK}__panel ${BLOCK}__panel--fit`}
            onClose={s.close}
            ariaLabel={s.label()}
            initialFocus={() => s.dialog() ?? null}
        >
            <div ref={s.setDialog} class={`${BLOCK}__dialog ${BLOCK}__dialog--fit`} tabIndex={-1} onKeyDown={s.onKeyDown}>
                <div class={`${BLOCK}__image ${BLOCK}__image--fit`} classList={{ "is-actual": s.actual() }}>
                    <Picture s={s} />
                </div>
                <div class={`${BLOCK}__bar`}>
                    <span class={`${BLOCK}__title`} {...tip(s.item()?.name)}>
                        {s.item()?.name}
                        <Show when={s.item()?.alt && s.item()?.alt !== s.item()?.name}>
                            <span class="num"> {s.item()?.alt}</span>
                        </Show>
                    </span>
                    <Meta s={s} />
                    <Actions s={s} onClose={s.close} />
                </div>
                <div class={`${BLOCK}__hint`}>{hint(s)}</div>
                {/* One polite announcement per step. */}
                <span class={`${BLOCK}__live`} aria-live="polite">
                    {s.label()}
                </span>
            </div>
        </Modal>
    );
}
