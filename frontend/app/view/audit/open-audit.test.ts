// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Audit's rows and sections are opened through the resolver (R15), by links the parser reads and the pane reads back. */

import { beforeEach, describe, expect, it, vi } from "vitest";

const resolve = vi.hoisted(() => vi.fn(async (_req: unknown, _opts: unknown) => ({ outcome: "opened", label: "" }) as Record<string, unknown>));
vi.mock("@/app/deeplinks/open", () => ({ openDestination: resolve }));

import { isPlanProblem, planDestination, type PanePlan } from "@/app/deeplinks/destination-meta";
import type { DestinationRequest } from "@/app/deeplinks/open-types";
import { formatLink, parseLink } from "@/app/deeplinks/parse";
import { parseMessageRef } from "./audit-message";
import { parseSoundRef } from "./audit-sound";
import { openAuditAtMessage, openAuditAtSound, openAuditSection } from "./open-audit";

const PERSON = { source: { kind: "person", via: "click" } };

/** The request the resolver was given, read as its link, and the pane meta that link plans. */
function asked(call = 0): { link: string; plan: PanePlan } {
    const req = resolve.mock.calls[call][0] as DestinationRequest;
    const read = parseLink(formatLink({ ...req, values: req.values ?? {}, params: req.params ?? {} }));
    if (read.ok === false) throw new Error(`not a link: ${read.code}`);
    const plan = planDestination(read.link);
    if (isPlanProblem(plan)) throw new Error(plan.text);
    return { link: read.link.canonical, plan };
}

beforeEach(() => resolve.mockClear());

describe("openAuditAtSound", () => {
    it("opens the row the sound came from, by a link the Audit reads as that sound, new at every ask", async () => {
        await openAuditAtSound({ blockId: "blk-korp", event: "agent.turn.complete", at: 1794686210090 });
        expect(resolve.mock.calls[0][1]).toEqual(PERSON);
        const { link, plan } = asked();
        expect(link).toBe("agentmux://audit/sound/blk-korp?event=agent.turn.complete&at=1794686210090");
        expect(plan.focusMeta).toMatchObject({ "audit:section": "events", "deeplink:claim": expect.any(Number) });
        const ref = parseSoundRef(plan.focusMeta["audit:sound"]);
        expect(ref).toMatchObject({ blockId: "blk-korp", event: "agent.turn.complete", at: 1794686210090 });
        expect(Date.now() - ref!.asked).toBeLessThan(5000);
    });
});

describe("openAuditAtMessage", () => {
    it("opens the jekt's row, by a link the Audit reads as that message and how far back it is", async () => {
        await openAuditAtMessage("1794686210090-123796-20", 53_000);
        expect(resolve.mock.calls[0][1]).toEqual(PERSON);
        const { link, plan } = asked();
        expect(link).toBe("agentmux://audit/message/1794686210090-123796-20?at=53000");
        expect(plan.focusMeta).toMatchObject({ "audit:section": "events", "deeplink:claim": expect.any(Number) });
        expect(parseMessageRef(plan.focusMeta["audit:message"])).toMatchObject({ msgId: "1794686210090-123796-20", at: 53_000 });
    });

    it("opens the Events list when the message's id is not one a link can carry", async () => {
        resolve.mockResolvedValueOnce({ outcome: "refused", label: "", reason: { code: "invalid_link", text: "" } });
        await openAuditAtMessage("Not An Id", 53_000);
        expect(resolve).toHaveBeenCalledTimes(2);
        expect(resolve.mock.calls[1][0]).toEqual({ view: "audit", place: "section", values: { section: "events" } });
    });

    it("a link with no time asks for a row from about now", () => {
        const read = parseLink("agentmux://audit/message/m-91");
        if (read.ok === false) throw new Error(read.code);
        const plan = planDestination(read.link) as PanePlan;
        const ref = parseMessageRef(plan.focusMeta["audit:message"]);
        expect(ref?.msgId).toBe("m-91");
        expect(Date.now() - ref!.at).toBeLessThan(5000);
    });
});

describe("openAuditSection", () => {
    it("opens the Audit at a section through the resolver, with a request the parser reads (R15)", async () => {
        await openAuditSection("storage");
        expect(resolve).toHaveBeenCalledWith({ view: "audit", place: "section", values: { section: "storage" } }, PERSON);
        expect(asked().link).toBe("agentmux://audit/storage");
    });
});
