// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * One attachment tile: a 64 px thumbnail (images, SVG, text) or a colored
 * type icon (everything else) with its number badge, a remove button
 * (composer only), a progress ring while processing, and an error state.
 * Spec §5.1, §5.4, §5.7; SPEC_AGENT_PANE_FILE_ATTACHMENTS_2026_09_26.md §5.
 */

import clsx from "clsx";
import { Button, CloseButton, Tag } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { Show, type JSX } from "solid-js";
import { formatBytes } from "@/util/format-bytes";
import type { TileReorder } from "./attachment-tile-reorder";
import { useAttachmentText, useAttachmentUrl } from "./attachment-url";
import { extLabel, hasThumbnail, kindIcon, type FileKind } from "./file-kind";
import { wantsFrame } from "./first-frame";
import { tip } from "@/app/element/tip";

export interface TileModel {
    key: string;
    /** 1-based; matches the number the agent sees. */
    number: number;
    name: string;
    bytes?: number;
    /** Set once processed. */
    id?: string;
    width?: number;
    height?: number;
    status: "processing" | "ready" | "error";
    /** 0..1 for copies and uploads; undefined while decoding. */
    progress?: number;
    error?: string;
    firstFrameOnly?: boolean;
    kind: FileKind;
    pageCount?: number;
    macros?: boolean;
    /** Why a document has no text version. */
    textNote?: string;
}

interface Props {
    tile: TileModel;
    /** Absent in the transcript, where tiles are read-only. */
    onRemove?: () => void;
    onOpen: () => void;
    onKeyDown?: JSX.EventHandler<HTMLLIElement, KeyboardEvent>;
    flash?: boolean;
    caption?: boolean;
    ref?: (el: HTMLLIElement) => void;
    /** Present in the composer's tray, where tiles can be dragged into a new order. */
    reorder?: TileReorder;
}

export function tileTooltip(tile: TileModel): string {
    const parts = [tile.name];
    if (tile.width && tile.height) parts.push(`${tile.width}×${tile.height}`);
    if (tile.bytes != null) parts.push(formatBytes(tile.bytes));
    if (tile.pageCount) parts.push(t("attachments.lightbox.pages", { count: tile.pageCount }));
    if (tile.firstFrameOnly) parts.push(t("attachmentTile.gifFirstFrame"));
    if (tile.macros) parts.push(t("attachmentTile.macros"));
    if (tile.textNote) parts.push(tile.textNote);
    if (tile.status === "error" && tile.error) parts.push(tile.error);
    return parts.join(" · ");
}

const RING_R = 14;
const RING_C = 2 * Math.PI * RING_R;

/** The type icon with the extension under it. */
function FileIcon(props: { tile: TileModel }) {
    return (
        <span
            class={clsx(`agent-attachment-tile__icon is-${props.tile.kind}`, { "has-pages": !!props.tile.pageCount })}
            aria-hidden="true"
        >
            <i class={`fa-solid ${kindIcon(props.tile.kind, props.tile.name)}`} />
            <Show when={extLabel(props.tile.name)}>
                <span class="ext">{extLabel(props.tile.name)}</span>
            </Show>
        </span>
    );
}

/** A mini page with a text file's first lines. Rendered as text, never HTML. */
function TextThumb(props: { id: string; fallback: JSX.Element }) {
    const text = useAttachmentText(() => props.id, "thumb");
    return (
        <Show when={text()} fallback={props.fallback}>
            <span class="agent-attachment-tile__text" aria-hidden="true">
                {text()}
            </span>
        </Show>
    );
}

/** The ring over a tile that is still being processed; it spins while its progress is unknown. */
function ProgressRing(props: { progress?: number }) {
    return (
        <span class="agent-attachment-tile__progress" aria-hidden="true">
            <svg viewBox="0 0 32 32" class={clsx({ "is-indeterminate": props.progress == null })}>
                <circle class="track" cx="16" cy="16" r={RING_R} />
                <circle
                    class="bar"
                    cx="16"
                    cy="16"
                    r={RING_R}
                    stroke-dasharray={`${RING_C}`}
                    stroke-dashoffset={`${RING_C * (1 - (props.progress ?? 0.25))}`}
                />
            </svg>
        </span>
    );
}

/** The picture a tile shows, when it has one: a thumbnail, or a PDF's first page or a video's first frame. */
function useTilePicture(tile: () => TileModel, thumbnail: () => boolean) {
    // `tile` is read inside each accessor: the tray hands a new model on every progress tick, to a tile that stays mounted.
    const ready = () => tile().status === "ready" && !!tile().id;
    const thumb = useAttachmentUrl(() => (thumbnail() ? tile().id : undefined), "thumb");
    // A PDF's first page or a video's first frame, when the file is small enough to read for it.
    const framed = () => ready() && wantsFrame(tile().kind, tile().bytes);
    const frame = useAttachmentUrl(() => (framed() && tile().kind === "pdf" ? tile().id : undefined), "pdf-frame");
    const clip = useAttachmentUrl(() => (framed() && tile().kind === "video" ? tile().id : undefined), "video-frame");
    return { url: () => thumb() ?? frame() ?? clip(), clip };
}

/** What a screen reader says for a tile: its kind and number, name, size and state. */
function tileLabel(tile: TileModel): string {
    const state =
        tile.status === "processing"
            ? t("attachmentTile.processing")
            : tile.status === "error"
              ? t("attachmentTile.failed", { error: tile.error ?? t("attachmentTile.errorFallback") })
              : "";
    const details = [tile.bytes != null ? formatBytes(tile.bytes) : "", state].filter(Boolean).join(", ");
    const params = { number: tile.number, name: tile.name, details };
    if (tile.kind === "image") return t(details ? "attachmentTile.imageLabelWith" : "attachmentTile.imageLabel", params);
    return t(details ? "attachmentTile.fileLabelWith" : "attachmentTile.fileLabel", params);
}

export function AttachmentTile(props: Props) {
    const ready = () => props.tile.status === "ready" && !!props.tile.id;
    const picture = () => ready() && (props.tile.kind === "image" || props.tile.kind === "svg");
    const { url, clip } = useTilePicture(() => props.tile, picture);
    const icon = () => (
        <Show
            when={props.tile.status !== "error"}
            fallback={
                <span class="agent-attachment-tile__placeholder" aria-hidden="true">
                    <i class="fa-solid fa-triangle-exclamation" />
                </span>
            }
        >
            <FileIcon tile={props.tile} />
        </Show>
    );

    return (
        <li
            ref={props.ref}
            class={clsx("agent-attachment-tile", {
                "is-processing": props.tile.status === "processing",
                "is-error": props.tile.status === "error",
                "is-flash": props.flash,
                "is-dragging": props.reorder?.dragging,
                "is-drop-before": props.reorder?.drop === "before",
                "is-drop-after": props.reorder?.drop === "after",
            })}
            draggable={props.reorder ? true : undefined}
            onDragStart={props.reorder?.onDragStart}
            onDragOver={props.reorder?.onDragOver}
            onDrop={props.reorder?.onDrop}
            onDragEnd={props.reorder?.onDragEnd}
            onKeyDown={props.onKeyDown}
        >
            <Button
                class="agent-attachment-tile__main"
                title={tileTooltip(props.tile)}
                aria-label={t("attachmentTile.openPreview", { label: tileLabel(props.tile) })}
                onClick={() => props.onOpen()}
            >
                <Show
                    when={ready() && props.tile.kind === "text"}
                    fallback={
                        <Show when={url()} fallback={icon()}>
                            <img src={url()!} alt="" draggable={false} />
                        </Show>
                    }
                >
                    <TextThumb id={props.tile.id!} fallback={icon()} />
                </Show>
                <Show when={props.tile.status === "processing"}>
                    <ProgressRing progress={props.tile.progress} />
                </Show>
                <span class="agent-attachment-tile__badge-wrap" aria-hidden="true"><Tag kind="count" corner="top-left" class="agent-attachment-tile__badge">{props.tile.number}</Tag></span>
                <Show when={props.tile.pageCount && !hasThumbnail(props.tile.kind)}>
                    <span class="agent-attachment-tile__pages" aria-hidden="true">
                        {t("attachmentTile.pages", { pages: props.tile.pageCount! })}
                    </span>
                </Show>
                <Show when={props.tile.kind === "video" && !!clip()}>
                    <span class="agent-attachment-tile__play" aria-hidden="true">
                        <i class="fa-solid fa-play" />
                    </span>
                </Show>
                <Show when={props.tile.macros}>
                    <span class="agent-attachment-tile__warn" aria-hidden="true">
                        <i class="fa-solid fa-triangle-exclamation" />
                    </span>
                </Show>
            </Button>
            <Show when={props.onRemove}>
                <CloseButton
                    size="sm"
                    class="agent-attachment-tile__remove"
                    label={t("attachmentTile.remove", { name: props.tile.name })}
                    tooltip={false}
                    onClick={(e) => {
                        e.stopPropagation();
                        props.onRemove!();
                    }}
                />
            </Show>
            <Show when={props.caption}>
                <span class="agent-attachment-tile__caption" {...tip(props.tile.name)}>
                    <span class="name">{props.tile.name}</span>
                    <Show when={props.tile.bytes != null}>
                        <span class="size">{formatBytes(props.tile.bytes!)}</span>
                    </Show>
                </span>
            </Show>
        </li>
    );
}
