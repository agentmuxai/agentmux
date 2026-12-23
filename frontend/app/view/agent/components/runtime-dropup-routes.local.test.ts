// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A model server of the person's own, as the model panel words it: no key, no charge, never "key missing". */

import type { AgentModelPanelModel } from "@/types/rpc/AgentModelPanelModel";
import type { AgentModelPanel } from "@/types/rpc/AgentModelPanel";
import { describe, expect, it } from "vitest";
import { disclosureRow, routeModelNote, routeRows } from "./runtime-dropup-routes";

const model = (id: string, extra: Partial<AgentModelPanelModel> = {}): AgentModelPanelModel => ({
    id,
    label: id,
    context: 32768,
    price_in: 0,
    price_out: 0,
    tools: true,
    thinking: false,
    images: false,
    free: false,
    default: false,
    current: false,
    unavailable: null,
    compact_first: null,
    reread_cost_usd: null,
    ...extra,
});
const local = { id: "local-studio", label: "studio (local server)", key_present: true, key_label: "", local: true };

describe("a local server in the model panel", () => {
    it("says it runs on the person's own computer or network at no charge, not that a key is missing or billed", () => {
        const row = disclosureRow({ ...local, models: [model("qwen3:14b")] }, false);
        expect(row.description).toBe("runs on your own computer or network, no charge");
        expect(row.description).not.toMatch(/key/);
    });

    it("prices its models at no charge, and not as a free variant with a daily limit", () => {
        const note = routeModelNote(model("qwen3:14b", { tools: true }), null);
        expect(note).toContain("no charge");
        expect(note).not.toContain("limited requests");
    });

    it("lists every model the server has, not the top of a catalogue", () => {
        const many = Array.from({ length: 20 }, (_, i) => model(`m${i}`));
        const panel: AgentModelPanel = { harness: "claude", current: null, previous: null, routes: [{ ...local, models: many }] };
        expect(routeRows(panel, null)[0].rows).toHaveLength(20);
    });
});
