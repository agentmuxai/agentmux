// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The only place a kind opens anything (spec §4.2): thin adapters over the app's existing openers, until the
 * deep-links framework's typed wrappers (`openAgent`, `openTask`, `openUrl`) merge and replace each body. A kind's
 * `open` calls one of these and never opens a pane itself; the registry test reads the kinds' source to prove it.
 */

import { t } from "@/app/i18n/i18n";
import { asGesture } from "@/app/store/trail-hooks";
import { siteOf } from "./bare-domain";
import type { Destination, OpenOptions, OpenResult } from "./types";

const OK: OpenResult = { ok: true };

async function attempt(run: () => Promise<void>): Promise<OpenResult> {
    try {
        // A person's click on a link: one step of the window's trail of places.
        await asGesture(run);
        return OK;
    } catch (err) {
        return { ok: false, reason: err instanceof Error ? err.message : String(err) };
    }
}

export function openTaskEntity(dest: Extract<Destination, { kind: "task" }>, options: OpenOptions): Promise<OpenResult> {
    return attempt(async () => {
        // The resolver's typed wrapper (R11a): `board` names the board, else the number is the default board's.
        const { openKanbanTask } = await import("@/app/util/open-kanban-task");
        const refused = await openKanbanTask({ number: dest.number, ...(dest.board ? { board: dest.board } : {}) }, options);
        if (refused) throw new Error(refused);
    });
}

/** An address opens in the person's own browser, by their click; a floating browser pane when asked. */
export function openUrlEntity(url: string, options: OpenOptions): Promise<OpenResult> {
    return attempt(async () => {
        if (options.floating) {
            const { openWebLinkFloating } = await import("@/app/element/link-destinations");
            await openWebLinkFloating(url);
            return;
        }
        const { openLink } = await import("@/app/store/misc-utils");
        await openLink(url);
    });
}

/** A place in the app, opened by the person's click as every place link is. */
export function openPlaceEntity(dest: Extract<Destination, { kind: "place" }>): Promise<OpenResult> {
    return attempt(async () => {
        const { placeLinkOf } = await import("@/app/deeplinks/place-markup");
        const { openDestination } = await import("@/app/deeplinks/open");
        const link = placeLinkOf(dest.href);
        if (!link) throw new Error("That place isn't in this version of AgentMux");
        const out = await openDestination(link, { source: { kind: "person", via: "click" } });
        if (out.outcome === "refused") throw new Error(out.reason.text);
    });
}

type AgentDestination = Extract<Destination, { kind: "agent" }>;

/** The agent a link names, by its uid, its name or its id (the slug messages and tasks use), in the order srv's
 *  `select_openable_agent` reads them. One that isn't settled here (nobody has it, or two agents share the id) stays as
 *  written: srv refuses it and says why. */
async function linkedAgent(dest: AgentDestination): Promise<{ agent_id: string; name: string }> {
    const asWritten = { agent_id: dest.id, name: dest.name };
    const { sharedAgentRuntime } = await import("@/app/store/agent-runtime-live");
    if (sharedAgentRuntime().rowOf(dest.id)) return asWritten;
    const { RpcApi } = await import("@/app/store/rpc-api");
    const { TabRpcClient } = await import("@/app/store/rpc-util");
    const all = (await RpcApi.ListAgentDefinitionsCommand(TabRpcClient).catch(() => null)) ?? [];
    const agents = all.filter((a) => !a.is_seeded);
    // A to Z only, as srv folds: "Éva" and "éva" are two names.
    const folded = (s: string) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());
    const wanted = folded(dest.id.trim());
    const bySlug = agents.filter((a) => folded(a.slug) === wanted);
    const found =
        agents.find((a) => a.id === dest.id.trim()) ??
        agents.find((a) => folded(a.name) === wanted) ??
        (bySlug.length === 1 ? bySlug[0] : undefined);
    return found ? { agent_id: found.id, name: found.name } : asWritten;
}

/** An agent of another computer: nothing opens it from a link yet, so the link says where it runs. Opening its pane
 *  here, once the two computers are paired, goes in this function. (For a link that names no computer, srv's
 *  `AGENT_ELSEWHERE` refusal says the same.) */
function openElsewhere(dest: AgentDestination, computer: string): never {
    throw new Error(t("openFailed.agentElsewhere", { name: dest.name, computer }));
}

/** An agent of this computer: its pane is shown, or opened, as the palette and the Swarm do. */
export function openAgentEntity(dest: AgentDestination): Promise<OpenResult> {
    return attempt(async () => {
        const { getHostName } = await import("@/app/store/misc-utils");
        const here = getHostName().toLowerCase();
        if (dest.computer && here && dest.computer.toLowerCase() !== here) {
            openElsewhere(dest, dest.computer);
        }
        const { goToAgent } = await import("@/app/modals/palette-agents");
        await goToAgent(await linkedAgent(dest));
    });
}

/** A file a message names, opened as the author's own folders allow: srv checks the path first and says why when it
 *  is not there, or not the author's. A container agent's file is opened by srv as a read-only copy; any other
 *  agent's is opened at the place srv resolved it to. */
export function openFileEntity(dest: Extract<Destination, { kind: "file" }>, options: OpenOptions): Promise<OpenResult> {
    return attempt(async () => {
        const { checkFileNow } = await import("../file-check-store");
        const found = await checkFileNow(dest.blockId, dest.path);
        if (found.state !== "found") {
            // A name that is also a web site is the site when srv says no such file is there; a check that could not be
            // made, or a path outside the folders, says its reason instead.
            const site = found.state === "missing" ? siteOf(dest.path) : null;
            if (site) {
                const opened = await openUrlEntity(site, options);
                if ("reason" in opened) throw new Error(opened.reason);
                return;
            }
            throw new Error(found.reason || "That file can't be opened.");
        }
        const { openPathLink } = await import("@/app/element/link-destinations");
        await openPathLink(dest.confined ? dest.path : found.resolved || dest.path, {
            floating: options.floating,
            owner: { blockId: dest.blockId, confined: dest.confined },
        });
    });
}
