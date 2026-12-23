// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { parseLink, type ParsedDeepLink } from "@/app/deeplinks/parse";
import { isNetworkPath } from "./network-path";

/**
 * What a link's `href` points at, decided by its text alone, so the click
 * handler (link-open.ts) and the Markdown pipeline agree on it:
 *
 *  - `web`: an http(s) page (the system browser; a browser pane on middle-click).
 *  - `file`: a local path, written as `C:/…`, `C:\…`, `/…`, `~/…` or a `file:` URL
 *    (opened in the Editor, or in Files when it is a folder).
 *  - `task`: `agentmux://task/<n>`, the Kanban card for task #n on the default board;
 *    `agentmux://kanban/board/<slug>/task/<n>`, task #n of that board.
 *  - `agent`: `agentmux://agent/<id>`, an agent's pane.
 *  - `entityfile`: `agentmux://file?path=<path>`, a file a message names. It is opened only from the pane the
 *    message is in, whose own folders srv checks the path against (links/entities/kinds/file.ts).
 *  - `place`: any other `agentmux:` URL that is a place in AgentMux (deeplinks/parse.ts). Only `PlaceLink` opens
 *    one, on the surfaces that may draw one (deep links G4); the generic handlers never do.
 *  - `blocked`: any other `agentmux:` URL (a link may only navigate, so it is never handed to the OS), and a
 *    link of any form that names a path on another computer (network-path.ts).
 *  - `other`: everything else (mailto:, ssh:, a relative link), left to the system handler as before.
 */
type LinkTarget =
    | { kind: "web"; url: string }
    | { kind: "file"; path: string }
    | { kind: "task"; num: number; board?: string }
    | { kind: "agent"; id: string }
    | { kind: "entityfile"; path: string }
    | { kind: "place"; link: ParsedDeepLink }
    | { kind: "blocked" }
    | { kind: "other" };

const TASK_LINK = /^agentmux:\/\/(?:task|kanban\/board\/([a-z0-9][a-z0-9-]{0,23})\/task)\/(\d{1,9})\/?$/i;
const FILE_ENTITY_LINK = /^agentmux:\/\/file\?path=([^&#\s]{1,2000})$/i;
const AGENT_LINK = /^agentmux:\/\/agent\/([^/?#\s]{1,200})\/?$/i;
const DRIVE_PATH = /^[A-Za-z]:(?:[\\/]|%5C)/i;

function decode(text: string): string {
    try {
        return decodeURIComponent(text);
    } catch {
        return text;
    }
}

/** The path a `file:` URL names: `file:///C:/a%20b` is `C:/a b`, `file:///home/u` is `/home/u`,
 *  `file://server/share/x` is the UNC path `//server/share/x`. */
function pathOfFileUrl(href: string): string | null {
    const rest = href.replace(/^file:/i, "");
    const m = /^\/\/([^/]*)(\/.*)?$/.exec(rest);
    if (!m) return null;
    const host = m[1];
    const body = decode((m[2] ?? "").replace(/[?#].*$/, ""));
    if (!body) return null;
    if (host && host.toLowerCase() !== "localhost") return `//${host}${body}`;
    // `/C:/x` is a drive path whose leading slash is only the URL's.
    return /^\/[A-Za-z]:[\\/]/.test(body) ? body.slice(1) : body;
}

/** A link that names a path: one on another computer is never opened. */
function pathTarget(kind: "file" | "entityfile", path: string): LinkTarget {
    return isNetworkPath(path.trim()) ? { kind: "blocked" } : { kind, path };
}

export function classifyHref(href: string | null | undefined): LinkTarget {
    const text = (href ?? "").trim();
    if (!text) return { kind: "other" };
    if (/^https?:\/\//i.test(text)) return { kind: "web", url: text };
    if (/^agentmux:/i.test(text)) {
        const task = TASK_LINK.exec(text);
        if (task) return { kind: "task", num: Number(task[2]), ...(task[1] ? { board: task[1].toLowerCase() } : {}) };
        const entityFile = FILE_ENTITY_LINK.exec(text);
        if (entityFile) return pathTarget("entityfile", decode(entityFile[1]));
        const agent = AGENT_LINK.exec(text);
        if (agent) return { kind: "agent", id: decode(agent[1]) };
        const place = parseLink(text);
        return place.ok === true ? { kind: "place", link: place.link } : { kind: "blocked" };
    }
    if (/^file:/i.test(text)) {
        const path = pathOfFileUrl(text);
        return path ? pathTarget("file", path) : { kind: "blocked" };
    }
    if (DRIVE_PATH.test(text)) return { kind: "file", path: decode(text) };
    // A path written with backslashes, as they are or percent-encoded by the markdown pipeline.
    const plain = decode(text);
    if (plain.startsWith("\\") && isNetworkPath(plain)) return { kind: "blocked" };
    // `//host/x` is a protocol-relative URL, not a path.
    if (/^\/(?!\/)/.test(text)) return pathTarget("file", decode(text));
    if (/^~(?:[\\/]|$)/.test(text)) return { kind: "file", path: decode(text) };
    return { kind: "other" };
}
