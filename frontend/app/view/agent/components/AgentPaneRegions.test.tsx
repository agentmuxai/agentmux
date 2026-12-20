// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("./AgentDocumentView", () => ({ AgentDocumentView: () => <div data-doc="1" /> }));
vi.mock("./HistoryLoadingRow", () => ({ HistoryLoadingRow: () => null }));

import { AgentTranscriptRegion } from "./AgentPaneRegions";

afterEach(cleanup);

const props = (over: Record<string, unknown> = {}) =>
    ({
        documentNodes: () => [],
        documentStateAtom: [{}, () => {}],
        onOpenHistory: () => {},
        readiness: {},
        newActivityVisible: () => false,
        onJumpToNewActivity: () => {},
        showJumpPrevious: () => false,
        onJumpPrevious: () => {},
        ...over,
    }) as any;

describe("AgentTranscriptRegion's bottom actions", () => {
    it("keeps the jump button and the New activity pill in one overlay inside the scroll region", () => {
        const onJumpPrevious = vi.fn();
        const onJumpToNewActivity = vi.fn();
        const [visible, setVisible] = createSignal(true);
        const { container } = render(() => (
            <AgentTranscriptRegion
                {...props({
                    showJumpPrevious: () => true,
                    onJumpPrevious,
                    newActivityVisible: visible,
                    onJumpToNewActivity,
                })}
            />
        ));
        const region = container.querySelector(".agent-document-scroll-region")!;
        const cluster = region.querySelector(".agent-transcript-actions")!;
        expect(cluster).not.toBeNull();
        expect(cluster.parentElement).toBe(region);
        const jump = cluster.querySelector("button.agent-jump-last-message")!;
        const pill = cluster.querySelector(".agent-new-activity-pill")!;
        expect(jump).not.toBeNull();
        expect(pill).not.toBeNull();
        fireEvent.click(jump);
        expect(onJumpPrevious).toHaveBeenCalledOnce();
        fireEvent.click(pill);
        expect(onJumpToNewActivity).toHaveBeenCalledOnce();
        setVisible(false);
        expect(cluster.querySelector(".agent-new-activity-pill")).toBeNull();
    });

    it("hides the jump button when there is no person message, while the pill can still show", () => {
        const { container } = render(() => (
            <AgentTranscriptRegion {...props({ newActivityVisible: () => true })} />
        ));
        const cluster = container.querySelector(".agent-transcript-actions")!;
        expect(cluster.querySelector("button.agent-jump-last-message")).toBeNull();
        expect(cluster.querySelector(".agent-new-activity-pill")).not.toBeNull();
    });
});
