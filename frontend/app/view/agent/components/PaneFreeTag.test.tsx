// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { PaneFreeTag } from "./PaneFreeTag";

afterEach(cleanup);

const onModel = (model: string) => ({ "agent:route_model": { route: "openrouter", route_label: "OpenRouter", model, label: "M" } });
const text = (providerId: string, meta: Record<string, unknown> = {}, agentMode = "host") =>
    render(() => <PaneFreeTag providerId={providerId} agentMode={agentMode} meta={meta} />).container.querySelector(".agent-composer-strip-free .ui-tag")
        ?.textContent ?? null;

describe("the open pane's Free tag", () => {
    it("reads Free only while the pane is on a free model", () => {
        expect(text("claude", onModel("nvidia/nemotron-3-ultra-550b-a55b:free"))).toBe("Free");
        cleanup();
        expect(text("claude", onModel("z-ai/glm-5.3"))).toBe("Free option");
        cleanup();
        expect(text("claude")).toBe("Free option");
    });

    it("is absent for a type with nothing free, and for Codex in a container", () => {
        expect(text("muse")).toBeNull();
        cleanup();
        expect(text("codex", {}, "container")).toBeNull();
    });
});
