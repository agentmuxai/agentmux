// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The block registry's per-kind defaults are the registry of kinds in srv, written out as drone-kinds.generated.json by
// a Rust test (SPEC_DRONE_AGENT_FIRST_2026_12_05.md section 6). When they differ, this fails, so a new node starts with what the
// check and the executors expect and not with a stale copy.

import { describe, expect, it } from "vitest";
import kinds from "./drone-kinds.generated.json";
import { BLOCK_KINDS, blockMeta } from "./block-registry";

type Param = { name: string; title: string; description: string; required: boolean; fixed: boolean; choices: string[] };
const generated = kinds.kinds as Array<{ kind: string; defaults: Record<string, unknown>; params: Param[] }>;

describe("the canvas's node kinds and defaults are the registry's", () => {
    it("knows every kind the registry has, and offers only kinds the registry has", () => {
        for (const k of generated) {
            expect(blockMeta(k.kind as never), `${k.kind} has a block meta`).toBeDefined();
        }
        const known = new Set(generated.map((k) => k.kind));
        for (const kind of BLOCK_KINDS) {
            expect(known.has(kind), `${kind} in the node bar is a kind of the registry`).toBe(true);
        }
    });

    it.each(generated.map((k) => [k.kind, k] as const))("%s starts with the registry's defaults", (_name, k) => {
        const { kind: _kind, ...wanted } = k.defaults;
        expect(blockMeta(k.kind as never).defaultData).toEqual(wanted);
    });

    it.each(generated.map((k) => [k.kind, k] as const))("%s names every field the registry names, and only those", (_name, k) => {
        const known = new Set(k.params.map((p) => p.name));
        for (const key of Object.keys(blockMeta(k.kind as never).defaultData)) {
            expect(known.has(key), `${k.kind}.${key} is a field of the registry`).toBe(true);
        }
    });
});
