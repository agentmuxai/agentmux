// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("./AgentDocumentView", () => ({ AgentDocumentView: () => <div data-doc="1" /> }));
vi.mock("./HistoryLoadingRow", () => ({ historyStillLoading: () => false, HistoryLoadingRow: () => null }));

import type { JumpPhase } from "../hooks/walk-back";
import { AgentTranscriptRegion } from "./AgentPaneRegions";

afterEach(cleanup);

const props = (over: Record<string, unknown> = {}) =>
    ({
        documentNodes: () => [],
        documentStateAtom: [{}, () => {}],
        onOpenHistory: () => {},
        readiness: {},
        newActivityVisible: () => false,
        jumpPhase: () => "idle",
        onJumpToNewActivity: () => {},
        ...over,
    }) as any;

describe("AgentTranscriptRegion's bottom actions", () => {
    it("keeps the New activity pill in one overlay inside the scroll region, and not the jump button", () => {
        const onJumpToNewActivity = vi.fn();
        const [visible, setVisible] = createSignal(true);
        const { container } = render(() => (
            <AgentTranscriptRegion
                {...props({
                    newActivityVisible: visible,
                    onJumpToNewActivity,
                })}
            />
        ));
        const region = container.querySelector(".agent-document-scroll-region")!;
        const cluster = region.querySelector(".agent-transcript-actions")!;
        expect(cluster).not.toBeNull();
        expect(cluster.parentElement).toBe(region);
        expect(cluster.querySelector("button.agent-jump-last-message")).toBeNull();
        const pill = cluster.querySelector(".agent-new-activity-pill")!;
        expect(pill).not.toBeNull();
        fireEvent.click(pill);
        expect(onJumpToNewActivity).toHaveBeenCalledOnce();
        setVisible(false);
        expect(cluster.querySelector(".agent-new-activity-pill")).toBeNull();
    });

    it("keeps the pill when there is activity, with no jump button in the transcript", () => {
        const { container } = render(() => (
            <AgentTranscriptRegion {...props({ newActivityVisible: () => true })} />
        ));
        const cluster = container.querySelector(".agent-transcript-actions")!;
        expect(cluster.querySelector("button.agent-jump-last-message")).toBeNull();
        expect(cluster.querySelector(".agent-new-activity-pill")).not.toBeNull();
    });

    it("says what Up is waiting for at the top, and a failed read right above the strip with the button", () => {
        const [phase, setPhase] = createSignal<JumpPhase>("looking");
        const { container } = render(() => <AgentTranscriptRegion {...props({ jumpPhase: phase })} />);
        const said = () => container.querySelector(".agent-earlier-status");
        expect(said()?.textContent).toBe("Loading earlier messages…");
        expect(said()?.closest(".agent-transcript-actions")).toBeNull();
        setPhase("failed");
        expect(container.querySelectorAll(".agent-earlier-status")).toHaveLength(1);
        expect(said()?.textContent).toContain("Couldn't load earlier messages");
        expect(said()?.closest(".agent-transcript-actions")).not.toBeNull();
        setPhase("end");
        expect(said()?.textContent).toBe("No earlier message");
        setPhase("idle");
        expect(said()).toBeNull();
    });
});
