// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import { heldWhileDormant } from "./hold-while-dormant";

describe("heldWhileDormant", () => {
    it("follows the value while the pane is shown", () => {
        createRoot((dispose) => {
            const [value, setValue] = createSignal("a");
            const held = heldWhileDormant(value, () => false);
            expect(held()).toBe("a");
            setValue("b");
            expect(held()).toBe("b");
            dispose();
        });
    });

    it("keeps what it had while dormant, however often the value changes, and takes the current one in one step when shown", () => {
        createRoot((dispose) => {
            const [value, setValue] = createSignal("a");
            const [dormant, setDormant] = createSignal(false);
            const held = heldWhileDormant(value, dormant);
            const seen = vi.fn();
            // What a page write follows: the held value, not the value.
            const watcher = () => seen(held());
            watcher();
            setDormant(true);
            setValue("b");
            setValue("c");
            expect(held()).toBe("a");
            setDormant(false);
            expect(held()).toBe("c");
            dispose();
        });
    });

    it("starts from the value as it is, dormant or not", () => {
        createRoot((dispose) => {
            const held = heldWhileDormant(() => 7, () => true);
            expect(held()).toBe(7);
            dispose();
        });
    });
});
