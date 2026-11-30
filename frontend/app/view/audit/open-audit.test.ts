// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

const open = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneByView: open }));
vi.mock("@/app/store/global", () => ({ getSettingsKeyAtom: () => () => undefined }));
const resolve = vi.hoisted(() => vi.fn(async (_req: unknown, _opts: unknown) => ({ outcome: "opened", label: "" })));
vi.mock("@/app/deeplinks/open", () => ({ openDestination: resolve }));

import { formatLink, parseLink } from "@/app/deeplinks/parse";
import type { DestinationRequest } from "@/app/deeplinks/open-types";
import { openAuditAtMessage, openAuditAtSound, openAuditSection } from "./open-audit";
import { parseMessageRef } from "./audit-message";
import { parseSoundRef } from "./audit-sound";

describe("openAuditAtSound", () => {
    it("opens or switches the Audit with the sound in its meta, new at every ask", async () => {
        const sound = { blockId: "blk-korp", event: "tool" as const, tool: "Bash", at: 1234 };
        await openAuditAtSound(sound);
        const [view, create, existing] = open.mock.calls[0];
        expect(view).toBe("audit");
        expect(create.meta.view).toBe("audit");
        expect(existing).toEqual({ "audit:section": "events", "audit:sound": create.meta["audit:sound"], "deeplink:claim": expect.any(Number), "deeplink:focus": true });
        expect(parseSoundRef(existing["audit:sound"])).toMatchObject({ blockId: "blk-korp", event: "tool", at: 1234 });
    });
});

describe("openAuditAtMessage", () => {
    it("opens or switches the Audit with the message's id in its meta, new at every ask", async () => {
        open.mockClear();
        await openAuditAtMessage("m-77", 4321);
        const [view, create, existing] = open.mock.calls[0];
        expect(view).toBe("audit");
        expect(create.meta.view).toBe("audit");
        expect(existing).toEqual({ "audit:section": "events", "audit:message": create.meta["audit:message"], "deeplink:claim": expect.any(Number), "deeplink:focus": true });
        expect(parseMessageRef(existing["audit:message"])).toMatchObject({ msgId: "m-77", at: 4321 });
    });
});

describe("openAuditSection", () => {
    it("opens the Audit at a section through the resolver, with a request the parser reads (R15)", async () => {
        await openAuditSection("storage");
        expect(resolve).toHaveBeenCalledWith({ view: "audit", place: "section", values: { section: "storage" } }, { source: { kind: "person", via: "click" } });
        const req = resolve.mock.calls[0][0] as DestinationRequest;
        const read = parseLink(formatLink({ ...req, values: req.values ?? {}, params: req.params ?? {} }));
        expect(read.ok && read.link.canonical).toBe("agentmux://audit/storage");
        expect(open).not.toHaveBeenCalled();
    });
});
