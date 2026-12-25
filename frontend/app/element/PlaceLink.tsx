// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The one component that draws a link to a place in AgentMux (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md
 * R19 to R22): an underlined anchor in the link colour, reachable by keyboard with a visible focus ring and the hand
 * pointer. Its text is the text it is given; its tooltip and accessible description are the registry's label of where
 * it goes. In an agent's words (`form="agent"`) a text that is not that label shows the label beside it, muted, so the
 * text cannot say one place and open another. It sets no size: it is sized by what holds it.
 *
 * A click opens through the resolver as the person's own act; Ctrl or Cmd opens it floating, the middle button in a
 * new pane; an open that is refused shows why. `PlaceText` draws an i18n string with its `<place>` markup as these links.
 */

import { For, Show, type JSX } from "solid-js";
import { openDestination } from "@/app/deeplinks/open";
import type { OpenSource } from "@/app/deeplinks/open-types";
import type { ParsedDeepLink } from "@/app/deeplinks/parse";
import { showRefusal } from "@/app/deeplinks/refusal-notice";
import { placeLinkOf, placeParts, placeWords } from "@/app/deeplinks/place-markup";
import { destinationLabel } from "@/app/deeplinks/registry";
import { t } from "@/app/i18n/i18n";
import { linkIconClass } from "@/app/links/link-icon";
import type { Params } from "@/app/i18n/translate";
import { tip } from "./tip";
import "./PlaceLink.scss";

type PersonVia = Extract<OpenSource, { kind: "person" }>["via"];

interface PlaceLinkProps {
    /** The place: a parsed link, or a link with or without `agentmux://`. */
    to: ParsedDeepLink | string;
    /** The words shown; absent, the registry's label. */
    text?: string;
    /** `agent`: words an agent wrote, which show the real label beside them when they differ from it. */
    form?: "app" | "agent";
    /** Where the click came from, for the record of the open. */
    via?: PersonVia;
    class?: string;
}

/** The same words for a place, written with `>` or with `›`. */
function sameWords(a: string, b: string): boolean {
    const plain = (s: string) => s.trim().toLowerCase().replace(/\s*[>›]\s*/g, "›");
    return plain(a) === plain(b);
}

// Bidirectional overrides, zero-width and other control characters: never shown in a link's words (G8).
const HIDDEN = /[\u0000-\u001f\u007f-\u009f\u061c\u200b-\u200f\u202a-\u202e\u2060-\u2069\ufeff]/g;

/** The words a link shows: without hidden characters; words that spell another `agentmux:` address show the real one. */
function shownWords(text: string, link: ParsedDeepLink): string {
    const words = text.replace(HIDDEN, "");
    return /^\s*agentmux:/i.test(words) && words.trim() !== link.canonical ? link.canonical : words;
}

export function PlaceLink(props: PlaceLinkProps): JSX.Element {
    const link = () => (typeof props.to === "string" ? placeLinkOf(props.to) : props.to);
    const label = () => {
        const l = link();
        return l ? destinationLabel(l, (k) => t(k)) : "";
    };
    const words = () => {
        const l = link();
        return props.text === undefined ? label() : l ? shownWords(props.text, l) : props.text.replace(HIDDEN, "");
    };
    const open = (how: { floating?: boolean; newPane?: boolean }) => {
        const l = link();
        // A refused open says why (a place on another computer, a view this surface lacks): the click opened nothing.
        if (l) void openDestination(l, { source: { kind: "person", via: props.via ?? "click" }, ...how }).then((out) => showRefusal(out, label()));
    };
    const onClick = (e: MouseEvent) => {
        e.preventDefault();
        // A link inside a toast or a card is its own click, not the card's.
        e.stopPropagation();
        open(e.ctrlKey || e.metaKey ? { floating: true } : {});
    };
    const onAuxClick = (e: MouseEvent) => {
        if (e.button !== 1) return;
        e.preventDefault();
        e.stopPropagation();
        open({ newPane: true });
    };
    return (
        <Show when={link()} fallback={<span class={props.class}>{words()}</span>}>
            {(l) => (
                <>
                    <a
                        href={l().canonical}
                        // An icon in an agent's words only; the app's own sentences keep theirs as written.
                        class={["place-link", props.class, props.form === "agent" && linkIconClass(l().canonical)].filter(Boolean).join(" ")}
                        data-place={l().canonical}
                        {...tip(label())}
                        onClick={onClick}
                        onAuxClick={onAuxClick}
                        // The middle button's autoscroll would start before the click.
                        onMouseDown={(e) => e.button === 1 && e.preventDefault()}
                    >
                        {words()}
                    </a>
                    <Show when={props.form === "agent" && !sameWords(words(), label())}>
                        <span class="place-link-real" data-testid="place-link-real">
                            {" "}({label()})
                        </span>
                    </Show>
                </>
            )}
        </Show>
    );
}

/** The i18n string `k` with each `<place>` in it drawn as a PlaceLink (R24); `params` are filled in as text. */
export function PlaceText(props: { k: string; params?: Params; via?: PersonVia }): JSX.Element {
    return (
        <For each={placeParts(props.k, props.params)}>
            {(part) => (part.kind === "text" ? <>{part.text}</> : <PlaceLink to={part.link} text={placeWords(part)} via={props.via} />)}
        </For>
    );
}
