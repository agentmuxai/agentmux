// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Drone's agent field: the person's agents are suggested as they type, the arrow keys, Enter and Escape work, a click
 * picks, and a name that is not in the list can still be written.
 */
import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const agents = [
    { id: "i1", slug: "korp", name: "Korp", provider: "claude", is_seeded: 0 },
    { id: "i2", slug: "fenn", name: "Fenn", provider: "claude", is_seeded: 0 },
    { id: "i3", slug: "agenty", name: "AgentY", provider: "codex", is_seeded: 0 },
];
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListAgentDefinitionsCommand: () => Promise.resolve(agents) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

import { AgentPicker } from "./drone-agent-picker";

afterEach(() => cleanup());

function mount(initial = "") {
    const seen: string[] = [];
    const view = render(() => {
        const [value, setValue] = createSignal(initial);
        return (
            <AgentPicker
                value={value()}
                writes="slug"
                onChange={(v) => {
                    seen.push(v);
                    setValue(v);
                }}
            />
        );
    });
    const box = view.getByRole("combobox") as HTMLInputElement;
    const options = () => [...view.container.querySelectorAll('[role="option"]')].map((o) => o.querySelector(".drone-agent-option-name")?.textContent);
    return { view, box, seen, options };
}

describe("the agent field", () => {
    it("suggests the agents as the person types, and narrows them", async () => {
        const { box, options } = mount();
        fireEvent.focus(box);
        await waitFor(() => expect(options()).toEqual(["AgentY", "Fenn", "Korp"]));
        fireEvent.input(box, { target: { value: "ko" } });
        await waitFor(() => expect(options()).toEqual(["Korp"]));
        expect(box.getAttribute("aria-expanded")).toBe("true");
    });

    it("takes the highlighted agent on Enter, moving with the arrow keys, and writes its id", async () => {
        const { box, seen, options } = mount();
        fireEvent.focus(box);
        await waitFor(() => expect(options()).toHaveLength(3));
        fireEvent.keyDown(box, { key: "ArrowDown" });
        fireEvent.keyDown(box, { key: "Enter" });
        expect(seen.at(-1)).toBe("fenn");
        expect(options()).toEqual([]);
    });

    it("closes on Escape without losing what is written, and picks on a click", async () => {
        const { box, seen, options, view } = mount();
        fireEvent.input(box, { target: { value: "{{trigger.agent}}" } });
        expect(seen.at(-1)).toBe("{{trigger.agent}}");
        fireEvent.input(box, { target: { value: "ag" } });
        await waitFor(() => expect(options()).toEqual(["AgentY"]));
        fireEvent.keyDown(box, { key: "Escape" });
        expect(options()).toEqual([]);
        expect(box.value).toBe("ag");
        fireEvent.focus(box);
        fireEvent.input(box, { target: { value: "ag" } });
        await waitFor(() => expect(options()).toEqual(["AgentY"]));
        fireEvent.pointerDown(view.container.querySelector('[role="option"]') as HTMLElement);
        expect(seen.at(-1)).toBe("agenty");
    });
});
