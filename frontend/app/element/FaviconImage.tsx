// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A site's favicon, or a generic globe when there is none to show: no URL, or one that fails to
 * load (a 404, a broken site, a blocked image). A broken image would otherwise leave a blank slot.
 * The failure is remembered per URL, so the next favicon that arrives gets its own try.
 */

import { createSignal, Show, type JSX } from "solid-js";
import { hostSurface } from "@/util/host-caps";
import { makeIconClass } from "@/util/util";

/**
 * Can this page show an image from `src`? AgentMux Web's page may load images only from its own origin, data: and blob: (its
 * content-security policy; srv sets it), so a site's own favicon is not asked for there: the request would be blocked and logged as
 * a policy error in the console on every pane that has one. The globe shows instead. The desktop app has no such policy.
 */
export function pageMayShow(src: string | undefined): boolean {
    if (!src) return false;
    if (hostSurface() !== "web") return true;
    try {
        const u = new URL(src, window.location.href);
        return u.protocol === "data:" || u.protocol === "blob:" || u.origin === window.location.origin;
    } catch {
        return false;
    }
}

export function FaviconImage(props: {
    src: string | undefined;
    /** Class for the `<img>`; the globe carries `favicon-globe`. */
    class?: string;
    size?: number;
    onLoad?: (e: Event & { currentTarget: HTMLImageElement }) => void;
}): JSX.Element {
    const [failedSrc, setFailedSrc] = createSignal<string | undefined>();
    const showable = () => pageMayShow(props.src) && failedSrc() !== props.src;
    return (
        <Show when={showable()} fallback={<i class={`${makeIconClass("globe", true)} favicon-globe`} aria-hidden="true" />}>
            <img
                class={props.class}
                src={props.src}
                alt=""
                aria-hidden="true"
                width={props.size}
                height={props.size}
                onLoad={props.onLoad}
                onError={() => setFailedSrc(props.src)}
            />
        </Show>
    );
}
