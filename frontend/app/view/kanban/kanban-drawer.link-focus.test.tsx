// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/**
 * A link's task in the Kanban (SPEC_DEEP_LINK_FOCUS_2026_11_30.md step 3, F9): its card is scrolled to and marked,
 * and the drawer's heading holds the pane's default focus, so the pane's Find box does not take the caret; a person's
 * own open focuses the heading, an agent's leaves focus where it was until the person selects the pane.
 */
import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListAgentDefinitionsCommand: () => Promise.resolve([]) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/misc-utils", () => ({ openLink: vi.fn() }));

import { focusClaimedAway, focusHeldPlace } from "@/util/link-focus";
import { KanbanDrawer } from "./kanban-drawer";
import type { KanbanModel } from "./kanban-model";
import type { KanbanAgent, KanbanTask } from "./kanban-types";

const naki: KanbanAgent = { name: "Naki-2", uid: "uid-n", block_id: "b-n", state: "limited" };
const loap: KanbanAgent = { name: "Loap-3", uid: "uid-l", block_id: "b-l", state: "idle" };

function claimed(over: Partial<KanbanTask> = {}, card: Partial<KanbanTask["card"]> = {}): KanbanTask {
    return {
        id: "w1",
        title: "Fix the thing",
        payload: "do it",
        kind: "",
        target_agent: "",
        target_agent_uid: "",
        priority: 0,
        state: "claimed",
        claimed_by: "Naki-2",
        claimed_by_uid: "uid-n",
        attempts: 1,
        max_attempts: 3,
        created_by: "operator",
        created_at: 1,
        updated_at: 1,
        result: "",
        holder: naki,
        holder_unavailable: { state: "limited", title: "Usage limit reached", resets_at_ms: null, since_ms: 1 },
        card: {
            num: 12,
            repo: "",
            branch: "",
            pr_url: "",
            review_required: false,
            checklist: [],
            question: "",
            note: "",
            requested_by: "",
            requested_by_kind: "operator",
            request_text: "",
            filed_by: "",
            updated_at: 1,
            ...card,
        },
        ...over,
    };
}

/** A Kanban pane with its Find box, the task's card on the board, and the drawer a link opened. */
function mountLinked(focus: boolean) {
    const task = claimed();
    const model = { act: vi.fn(), detail: () => Promise.resolve({ task, events: [] }), board: () => null } as unknown as KanbanModel;
    const [place, setPlace] = createSignal<{ focus: boolean } | null>({ focus });
    const onPlaced = vi.fn(() => setPlace(null));
    const view = render(() => (
        <div data-blockid="kb">
            <input id="kb-dummy-focus" />
            <input class="find" data-pane-focus placeholder="Find a task" />
            <div class="kanban-card" data-task="w1" tabindex={0}>
                #12 Fix the thing
            </div>
            <KanbanDrawer
                model={model}
                task={task}
                agents={[naki, loap]}
                now={1000}
                onClose={() => {}}
                onOpenAgent={() => {}}
                onOpenTask={() => {}}
                place={place()}
                onPlaced={onPlaced}
            />
        </div>
    ));
    const q = <T extends HTMLElement>(sel: string) => view.container.querySelector<T>(sel)!;
    return { onPlaced, card: q(".kanban-card"), find: q<HTMLInputElement>(".find"), heading: () => q(".ui-side-panel__title") };
}

afterEach(() => {
    document.dispatchEvent(new KeyboardEvent("keydown"));
    cleanup();
});

describe("a link's Kanban task holds the pane's focus (step 3)", () => {
    it("on a person's own open: the card is marked, the drawer's heading takes the focus, and the Find box waits", async () => {
        const { onPlaced, card, find, heading } = mountLinked(true);
        await waitFor(() => expect(card.classList.contains("deeplink-place-mark")).toBe(true));
        expect(onPlaced).toHaveBeenCalledTimes(1);
        expect(document.activeElement).toBe(heading());
        // The pane's own focus on open (the Find box's autofocus, the focus manager) leaves it there.
        expect(focusClaimedAway(find)).toBe(true);
        expect(focusHeldPlace("kb")).toBe(true);
        expect(document.activeElement).toBe(heading());
        expect(document.activeElement).not.toBe(find);
    });

    it("on an agent's open: nothing is focused until the person selects the pane, then the heading is; a key ends it", async () => {
        const { card, find, heading } = mountLinked(false);
        const before = document.activeElement;
        await waitFor(() => expect(card.classList.contains("deeplink-place-mark")).toBe(true));
        expect(document.activeElement).toBe(before);
        expect(focusHeldPlace("kb")).toBe(true);
        expect(document.activeElement).toBe(heading());
        fireEvent.keyDown(document.body, { key: "a" });
        expect(focusHeldPlace("kb")).toBe(false);
        expect(focusClaimedAway(find)).toBe(false);
    });
});
