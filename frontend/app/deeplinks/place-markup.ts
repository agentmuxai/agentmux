// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The app's strings that name a place (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R24). A string writes
 * `<place to="settings/recording#recording.engine"/>` where the words for the place go, or
 * `<place to="...">its own words</place>`; the self-closing form shows the registry's label ("Settings › Recording").
 * As for `Rich`, the markup is read from the dictionary's template before any `{{name}}` is filled in, and what fills
 * a name is text, so no value can carry a link (G4).
 */

import { appLocale, t } from "@/app/i18n/i18n";
import { interpolate, type Params } from "@/app/i18n/translate";
import { parseLink, SCHEME, type ParsedDeepLink } from "./parse";
import { destinationLabel } from "./registry";

/** One run of a string: text, or a place link with its own words (absent: the registry's label). */
export type PlacePart = { kind: "text"; text: string } | { kind: "place"; link: ParsedDeepLink; words?: string };

const PLACE = /<place\s+to="([^"<>{}]*)"\s*(?:\/>|>([^<]*)<\/place>)/g;

/** The link a `to` names, written without the scheme; null when it is not a place this build can open. */
export function placeLinkOf(to: string): ParsedDeepLink | null {
    const read = parseLink(to.startsWith(SCHEME) ? to : SCHEME + to);
    return read.ok === true ? read.link : null;
}

/** The runs of a template; `fill` fills in each run's text (the `{{name}}` values) after the markup is read. */
export function splitPlaces(template: string, fill: (text: string) => string = (s) => s): PlacePart[] {
    const parts: PlacePart[] = [];
    let at = 0;
    const pushText = (s: string) => {
        if (s) parts.push({ kind: "text", text: fill(s) });
    };
    for (const m of template.matchAll(PLACE)) {
        pushText(template.slice(at, m.index));
        at = (m.index ?? 0) + m[0].length;
        const link = placeLinkOf(m[1]);
        const words = m[2];
        if (link) parts.push({ kind: "place", link, ...(words ? { words: fill(words) } : {}) });
        else pushText(words ?? "");
    }
    pushText(template.slice(at));
    return parts;
}

/** The runs of the string `key`, with `params` filled in as text. Reactive, like `t`. */
export function placeParts(key: string, params?: Params): PlacePart[] {
    // A count picks the key's plural variant, as it does for `t`; it is a number, never markup.
    const count = typeof params?.count === "number" ? { count: params.count } : undefined;
    return splitPlaces(t(key, count), (s) => interpolate(s, params, appLocale()));
}

/** The words of a place link: its own, else the registry's label. */
export function placeWords(part: Extract<PlacePart, { kind: "place" }>): string {
    return part.words ?? destinationLabel(part.link, (k) => t(k));
}

/** The string `key` as plain text, each place as its words: for a tooltip, a copy, a screen reader. */
export function placeText(key: string, params?: Params): string {
    return placeParts(key, params)
        .map((p) => (p.kind === "text" ? p.text : placeWords(p)))
        .join("");
}

/** A toast's message from the string `key`: drawn with its links, copied and announced as plain text. */
export function placeMessage(key: string, params?: Params): Pick<NotificationType, "message" | "messageKey" | "messageParams"> {
    return { message: placeText(key, params), messageKey: key, ...(params ? { messageParams: params } : {}) };
}
