// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { makeTestHostApi } from "@/app/host/test-host";
import { FreeStartGuide } from "./FreeStartGuide";

afterEach(() => cleanup());

const NOW = () => new Date("2026-10-29T12:00:00Z");

function renderGuide(provider: string, openExternal = vi.fn(), now = NOW) {
    window.api = makeTestHostApi({ openExternal } as never);
    return render(() => <FreeStartGuide provider={provider} name="OpenCode" now={now} />);
}

describe("FreeStartGuide", () => {
    it("shows the lead, the steps and the day the claims were checked", () => {
        const { getByTestId, container } = renderGuide("opencode");
        expect(getByTestId("agent-free-guide").textContent).toContain("Free models through OpenCode");
        expect(container.querySelectorAll(".agent-free-guide-steps li").length).toBeGreaterThanOrEqual(2);
        expect(getByTestId("agent-free-guide-checked").textContent).toBe("checked 2026-10-29");
    });

    it("opens the sign-up page from the data in the system browser, and only that page", () => {
        const openExternal = vi.fn();
        const { getByTestId } = renderGuide("opencode", openExternal);
        fireEvent.click(getByTestId("agent-free-guide-open"));
        expect(openExternal).toHaveBeenCalledTimes(1);
        expect(openExternal).toHaveBeenCalledWith("https://opencode.ai/auth");
    });

    it("marks a stale claim in words", () => {
        const { getByTestId } = renderGuide("opencode", vi.fn(), () => new Date("2027-03-01T12:00:00Z"));
        expect(getByTestId("agent-free-guide-checked").textContent).toBe("Not re-checked since 2026-10-29");
    });

    it("heads Grok with sign-in, names the subscription, and keeps the device-code step", () => {
        window.api = makeTestHostApi({ openExternal: vi.fn() } as never);
        const { getByTestId, container } = render(() => (
            <FreeStartGuide provider="grok" name="Grok Build" now={() => new Date("2026-12-06T12:00:00Z")} />
        ));
        expect(container.querySelector(".agent-free-guide-title")?.textContent).toBe("Sign in to Grok Build");
        expect(container.querySelector(".agent-free-guide-lead")?.textContent).toBe(
            "Sign in with your Grok or X account. A SuperGrok or X Premium subscription on it is used; without one, Grok Build is free to try with limits."
        );
        expect(getByTestId("agent-free-guide").textContent).toMatch(/device-code/);
        expect(getByTestId("agent-free-guide").textContent).not.toMatch(/for free|4\.5|aren't published/);
        expect(getByTestId("agent-free-guide-checked").textContent).toBe("checked 2026-12-06");
    });

    it("renders nothing for a provider without a free sign-in route", () => {
        const { queryByTestId } = renderGuide("codex");
        expect(queryByTestId("agent-free-guide")).toBeNull();
    });
});
