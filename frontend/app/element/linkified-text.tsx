// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createMemo, For, type JSX } from "solid-js";
import { linkIconClass } from "@/app/links/link-icon";
import { onLinkAuxClick, onLinkClick } from "./link-open";
import { classifyHref } from "./link-target";
import { PlaceLink } from "./PlaceLink";
import { linkify, normalizeHref, isLikelyFilename, isSafeHref } from "./linkify-config";

type Segment = { text: string; href?: string };

function toSegments(text: string): Segment[] {
    const matches = linkify.match(text);
    if (!matches) return [{ text }];

    const segments: Segment[] = [];
    let lastIndex = 0;

    for (const match of matches) {
        // Drop fuzzy matches that are actually source-code filenames
        // (e.g. README.md, main.rs, setup.py treated as ccTLD URLs)
        if (isLikelyFilename(match.schema, match.url)) {
            if (match.index > lastIndex) {
                segments.push({ text: text.slice(lastIndex, match.index) });
            }
            segments.push({ text: match.raw });
            lastIndex = match.lastIndex;
            continue;
        }

        if (match.index > lastIndex) {
            segments.push({ text: text.slice(lastIndex, match.index) });
        }
        segments.push({ text: match.text, href: normalizeHref(match.schema, match.url) });
        lastIndex = match.lastIndex;
    }

    if (lastIndex < text.length) {
        segments.push({ text: text.slice(lastIndex) });
    }

    return segments;
}

/**
 * Renders plain text with detected URLs converted to clickable links.
 * Safe to use inside <pre> — renders as inline text + <a> elements.
 */
export const LinkifiedText = (props: {
    text: string;
    /** A conversation's own words (a reply, a message, the person's text): a place address is drawn as a place link.
     *  Absent (shell output, a log), it stays text, as everything a command prints does (deep links G4c). */
    places?: boolean;
}): JSX.Element => {
    const segments = createMemo(() => toSegments(props.text));
    return (
        <For each={segments()}>
            {(seg) => {
                if (seg.href && isSafeHref(seg.href)) {
                    const target = classifyHref(seg.href);
                    // A place in an agent's or a person's words: the agent form, which shows where it really goes (R20).
                    if (target.kind === "place") return props.places ? <PlaceLink to={target.link} text={seg.text} form="agent" /> : <>{seg.text}</>;
                    return (
                        <a
                            href={seg.href}
                            // Icons are for a conversation's words; what a command prints stays as it was printed.
                            class={props.places ? `linkified-url ${linkIconClass(seg.href)}` : "linkified-url"}
                            onClick={(e) => onLinkClick(e, seg.href!)}
                            onAuxClick={(e) => onLinkAuxClick(e, seg.href!)}
                        >
                            {seg.text}
                        </a>
                    );
                }
                return <>{seg.text}</>;
            }}
        </For>
    );
};
