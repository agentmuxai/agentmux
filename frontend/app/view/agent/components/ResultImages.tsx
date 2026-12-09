// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * ResultImages — the images a tool returned, shown inline: a Read of a PNG,
 * an MCP tool's screenshot. The translator keeps them as base64
 * (`mediaResultOf`), so they render from memory with no fetch.
 *
 * Clicking an image with a known file opens it in the editor, the same as
 * an image in the agent's own message; one without (a screenshot) toggles
 * between fitted and full size.
 * docs/analysis/ANALYSIS_READ_TOOL_PREVIEW_2026_10_01.md §6.
 */

import { showMediaCopyMenu, sourceFromUrl } from "@/app/element/media-copy";
import { openMediaInEditor } from "@/app/element/markdown-media";
import { createSignal, For, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import type { ResultImage } from "../providers/claude-translator";
import { tip } from "@/app/element/tip";
import { mediaForRow, useAgentMedia } from "../agent-media";

/** A raster or SVG image type: anything else is not put in a data URL. */
const IMAGE_TYPE_RE = /^image\/[a-z0-9.+-]+$/i;

/** The images worth rendering: a known image type and some data. */
export function resultImagesOf(result: unknown): ResultImage[] {
    const images = (result as { images?: unknown } | null | undefined)?.images;
    if (!Array.isArray(images)) return [];
    return images.filter(
        (i): i is ResultImage =>
            !!i &&
            typeof i.mediaType === "string" &&
            IMAGE_TYPE_RE.test(i.mediaType) &&
            typeof i.data === "string" &&
            i.data !== ""
    );
}

function ResultImageView(props: { image: ResultImage; path?: string; width?: number; height?: number; fromContainer?: boolean }): JSX.Element {
    const [full, setFull] = createSignal(false);
    // In a container agent's pane the file is opened by srv from the agent's own folders, not as a path here.
    const media = mediaForRow(useAgentMedia(), () => props.fromContainer);
    return (
        <img
            class="agent-tool-image"
            classList={{ "agent-tool-image-full": full() }}
            src={`data:${props.image.mediaType};base64,${props.image.data}`}
            alt={props.path ? t("resultImages.altPath", { path: props.path }) : t("resultImages.alt")}
            {...tip(props.path ? t("resultImages.openEditor") : full() ? t("resultImages.fit") : t("resultImages.full"))}
            // The dimensions, when known, reserve the image's height before it
            // decodes, so the row doesn't grow under the reader.
            style={
                props.width && props.height
                    ? { width: `min(100%, ${props.width}px)`, "aspect-ratio": `${props.width} / ${props.height}` }
                    : undefined
            }
            onClick={() => (props.path ? openMediaInEditor(props.path, { blockId: media()?.blockId, confined: media()?.confined }) : setFull((v) => !v))}
            onContextMenu={(e) => showMediaCopyMenu(e, sourceFromUrl(e.currentTarget.src, { mime: props.image.mediaType, path: props.path }))}
        />
    );
}

export function ResultImages(props: {
    images: ResultImage[];
    /** The file the image is, for a Read; opens it in the editor on click. */
    path?: string;
    /** The image's dimensions, when the result says (only for one image). */
    width?: number;
    height?: number;
    /** A container agent may have written the row (`mediaForRow`). */
    fromContainer?: boolean;
}): JSX.Element {
    return (
        <div class="agent-tool-images">
            <For each={props.images}>
                {(image) => (
                    <ResultImageView
                        image={image}
                        path={props.path}
                        fromContainer={props.fromContainer}
                        width={props.images.length === 1 ? props.width : undefined}
                        height={props.images.length === 1 ? props.height : undefined}
                    />
                )}
            </For>
        </div>
    );
}

ResultImages.displayName = "ResultImages";
