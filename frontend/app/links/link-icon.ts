// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The icon a link shows before its words, decided by its address alone: nothing is fetched to find it out. The
 * answer is a class; link-icon.scss draws the glyph from the fonts the app ships, so no link gets another element.
 */

import { classifyHref } from "@/app/element/link-target";
import "./link-icon.scss";

type LinkIcon = "agent" | "github" | "task" | "file" | "place" | "web" | "mail" | "outside";

/** Only GitHub's own hosts: the mark says where a link goes, so a look-alike name gets the globe. */
function isGitHub(url: string): boolean {
    try {
        const host = new URL(url, "https://relative.invalid").hostname.replace(/\.$/, "");
        return host === "github.com" || host.endsWith(".github.com");
    } catch {
        return false;
    }
}

function webIcon(url: string): LinkIcon {
    return isGitHub(url) ? "github" : "web";
}

/** An address `classifyHref` has no kind for: mail, another program's scheme, or a path written relative. */
function otherIcon(href: string): LinkIcon | undefined {
    const text = href.trim();
    // Nowhere to go, or a place in the same text (a heading, a footnote).
    if (!text || text.startsWith("#") || text.startsWith("?")) return undefined;
    if (text.startsWith("//")) return webIcon(text);
    if (/^mailto:/i.test(text)) return "mail";
    return /^[a-z][a-z0-9+.-]+:/i.test(text) ? "outside" : "file";
}

export function linkIconOf(href: string | null | undefined): LinkIcon | undefined {
    const target = classifyHref(href);
    switch (target.kind) {
        case "web":
            return webIcon(target.url);
        case "file":
        case "entityfile":
            return "file";
        case "task":
        case "agent":
        case "place":
            return target.kind;
        case "blocked":
            return undefined;
        case "other":
            return otherIcon(href ?? "");
    }
}

/** The classes a link carries for its icon; empty for a link that has none. */
export function linkIconClass(href: string | null | undefined): string {
    const icon = linkIconOf(href);
    return icon ? `link-icon link-icon--${icon}` : "";
}
