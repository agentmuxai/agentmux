// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// How a link in the app opens. A web link opens the system browser on a click
// and a new AgentMux browser pane on a middle-click. A link to something in
// AgentMux itself opens there: a local file in the Editor, a folder in Files,
// `agentmux://task/<n>` on the Kanban (link-target.ts). A Ctrl+click (Cmd on
// macOS) opens whichever pane the link calls for as a floating window
// (store/float-modifier.ts). None ever navigates the app's own window.

import { takeFloatRequest } from "@/app/store/float-modifier";
import { getApi, openLink } from "@/app/store/global";
import { parseLink } from "@/app/deeplinks/parse";
import { createBlock } from "@/app/store/block-layout-actions";
import type { MediaOwner } from "./local-media";
import { sayFailed } from "./link-failed";
import { classifyHref } from "./link-target";

/** Why an `agentmux:` link that is no place here did not open; nothing for any other link. */
function sayUnknownPlace(href: string): void {
    const text = href.trim();
    if (!/^agentmux:/i.test(text)) return;
    const read = parseLink(text);
    if (read.ok === false) sayFailed(href, read.reason);
}

/** Open what `href` points at inside AgentMux. False for a link that isn't one of those. */
function openInApp(href: string, floating: boolean, owner?: MediaOwner): boolean {
    const target = classifyHref(href);
    const failed = (err: unknown) => sayFailed(href, err);
    switch (target.kind) {
        case "file":
            void import("./link-destinations").then((d) => d.openPathLink(target.path, { floating, owner })).catch(failed);
            return true;
        case "task":
            void import("./link-destinations")
                .then((d) => d.openTaskLink(target.num, { floating, ...(target.board ? { board: target.board } : {}) }))
                .then((refused) => {
                    if (refused) failed(refused);
                })
                .catch(failed);
            return true;
        case "agent":
            // The agent's pane: shown if open, else opened (the palette's and the Swarm's way).
            void import("@/app/links/entities/openers").then((o) => o.openAgentEntity({ kind: "agent", id: target.id, name: target.id })).then((r) => {
                if ("reason" in r) failed(r.reason);
            });
            return true;
        case "entityfile":
            // Only from the pane the message is in: with no pane to name, srv has no folders to check it against.
            if (owner?.blockId) {
                void import("@/app/links/entities/openers")
                    .then((o) => o.openFileEntity({ kind: "file", path: target.path, blockId: owner.blockId as string, confined: Boolean(owner.confined) }, { floating }))
                    .then((r) => {
                        if ("reason" in r) failed(r.reason);
                    });
            }
            return true;
        case "place":
            // A place opens only through PlaceLink, where its surface allows one (deep links G4): never from here,
            // where a middle-clicked link from a web page also arrives.
            return true;
        case "blocked":
            // An `agentmux:` URL that names no place (or a path on another computer): a link only navigates, so the OS
            // never gets it. A click that does nothing says why.
            sayUnknownPlace(href);
            return true;
        default:
            return false;
    }
}

/** Open `url` in a new browser pane (a floating one when asked). A link that isn't a web page (mailto:,
 *  vscode:) goes to its system handler instead. */
function openLinkInPane(url: string, floating = false, owner?: MediaOwner): void {
    if (openInApp(url, floating, owner)) return;
    if (classifyHref(url).kind !== "web") {
        void openLink(url);
        return;
    }
    if (floating) {
        void import("./link-destinations")
            .then((d) => d.openWebLinkFloating(url))
            .catch(() => openLink(url));
        return;
    }
    void createBlock({ meta: { view: "browser", url } }).catch(() => openLink(url));
}

/** A link's click: the system browser, or AgentMux itself for a file or a task. With the float modifier
 *  held, the pane the link calls for (a browser pane, for a web page) opens floating. */
export function onLinkClick(e: MouseEvent, href: string, owner?: MediaOwner): void {
    e.preventDefault();
    // The click is this link's: no other pane open that follows it is a float.
    const floating = takeFloatRequest();
    if (floating && classifyHref(href).kind === "web") {
        openLinkInPane(href, true);
        return;
    }
    if (openInApp(href, floating, owner)) return;
    void openLink(href);
}

/** A link's middle-click: a new browser pane. The default (a new tab) would
 *  load the page in the app's own window. Other buttons are left alone. */
export function onLinkAuxClick(e: MouseEvent, href: string, owner?: MediaOwner): void {
    if (e.button !== 1) return;
    e.preventDefault();
    openLinkInPane(href, false, owner);
}

/** A middle-clicked link the host caught outside these handlers
 *  (crates/cef `on_open_url_from_tab`). */
export function registerLinkInPaneListener(): void {
    void getApi().listen<{ url: string }>("open-link-in-pane", (payload) => {
        if (payload?.url) openLinkInPane(payload.url);
    });
}
