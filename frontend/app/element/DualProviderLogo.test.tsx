// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";
import { DualProviderLogo, dualLogoTitle } from "./DualProviderLogo";

afterEach(() => cleanup());

describe("DualProviderLogo", () => {
    it("omits the vendor badge when vendor matches the harness (single-vendor provider, no override)", () => {
        const { container } = render(() => <DualProviderLogo harness="claude" vendor="claude" />);
        expect(container.querySelector(".dual-provider-logo-badge")).toBeNull();
    });

    it("shows the vendor badge when vendor differs from the harness", () => {
        const { container } = render(() => <DualProviderLogo harness="claude" vendor="anthropic" />);
        expect(container.querySelector(".dual-provider-logo-badge")).not.toBeNull();
    });

    it("shows a \"custom\" badge for an agent with a vendor base URL override", () => {
        const { container } = render(() => <DualProviderLogo harness="claude" vendor="custom" />);
        const badge = container.querySelector(".dual-provider-logo-badge");
        expect(badge).not.toBeNull();
        const el = container.querySelector(".dual-provider-logo") as HTMLElement;
        expect(el.dataset.hoverTip).toContain("custom endpoint");
    });

    it("omits the badge entirely when no vendor is passed", () => {
        const { container } = render(() => <DualProviderLogo harness="claude" />);
        expect(container.querySelector(".dual-provider-logo-badge")).toBeNull();
        const el = container.querySelector(".dual-provider-logo") as HTMLElement;
        expect(el.dataset.hoverTip).toBe("Claude Code harness");
    });

    it("shows Muse Code's script M as the harness, with Meta's own mark as the vendor badge", () => {
        const { container } = render(() => <DualProviderLogo harness="muse" vendor="meta" />);
        const marks = container.querySelectorAll("svg");
        expect(marks).toHaveLength(2);
        expect(marks[0].querySelector("title")?.textContent).toBe("Muse");
        expect(container.querySelector(".dual-provider-logo-badge svg title")?.textContent).not.toBe("Muse");
        expect(container.querySelector("text")).toBeNull();
    });

    it("renders a visually distinct icon for the Anthropic vendor badge than the Claude harness icon", () => {
        // Regression: ProviderLogo used to map both "claude" and "anthropic"
        // to the identical claude-color.svg asset, so a claude-harness agent
        // running on the anthropic vendor showed the same icon twice — the
        // badge existed but was visually redundant, defeating the point of
        // the harness-vs-vendor split this component exists to communicate.
        const { container } = render(() => <DualProviderLogo harness="claude" vendor="anthropic" />);
        const harnessIcon = container.querySelector(".dual-provider-logo > .provider-logo") as HTMLElement;
        const vendorIcon = container.querySelector(".dual-provider-logo-badge .provider-logo") as HTMLElement;
        expect(harnessIcon).not.toBeNull();
        expect(vendorIcon).not.toBeNull();
        expect(vendorIcon.innerHTML).not.toBe(harnessIcon.innerHTML);
    });

    it("draws the Antigravity CLI harness with Gemini's model mark, never a letter", () => {
        // #49876: Ani, an agy agent on gemini-4-hydrogen, showed a letter and the Google G.
        const { container } = render(() => <DualProviderLogo harness="agy" vendor="gemini" size={16} />);
        const harness = container.querySelector(".dual-provider-logo > .provider-logo") as HTMLElement;
        const badge = container.querySelector(".dual-provider-logo-badge .provider-logo") as HTMLElement;
        expect(harness.querySelector("svg title")?.textContent).toBe("Antigravity");
        expect(badge.querySelector("svg title")?.textContent).toBe("Gemini");
        // The letter mark every unknown provider gets is a <text> in the svg.
        expect(container.querySelector("text")).toBeNull();
        expect((container.querySelector(".dual-provider-logo") as HTMLElement).dataset.hoverTip).toBe(
            "Antigravity CLI harness running on Google Gemini"
        );
    });

    it("gives a badge with no mark of its own the badge's size, whatever sizes the logo around it", () => {
        // The tab sizes a badge's svg in em: without its own size the letter was drawn as big as the harness mark.
        for (const vendor of ["custom", "google"]) {
            const { container } = render(() => <DualProviderLogo harness="claude" vendor={vendor} size={14} />);
            const mark = container.querySelector(".dual-provider-logo-badge .provider-logo") as HTMLElement;
            expect(mark.style.fontSize, vendor).toBe("8px");
            cleanup();
        }
    });

    it("names a route model in the tooltip when given a vendor label", () => {
        const { container } = render(() => (
            <DualProviderLogo harness="claude" vendor="deepseek" vendorLabel="DeepSeek V4.1 Flash via OpenRouter" />
        ));
        const el = container.querySelector(".dual-provider-logo") as HTMLElement;
        expect(el.dataset.hoverTip).toBe("Claude Code harness running on DeepSeek V4.1 Flash via OpenRouter");
    });

    it("draws no tooltip or name of its own when bare, so a button around it can name it", () => {
        const { container } = render(() => <DualProviderLogo harness="claude" vendor="deepseek" bare />);
        const el = container.querySelector(".dual-provider-logo") as HTMLElement;
        expect(el.dataset.hoverTip).toBeUndefined();
        expect(el.getAttribute("aria-label")).toBeNull();
        expect(container.querySelector(".dual-provider-logo-badge")).not.toBeNull();
    });

    it("dualLogoTitle gives the words the logo carries", () => {
        expect(dualLogoTitle("claude", "claude")).toBe("Claude Code harness");
        expect(dualLogoTitle("claude", "anthropic")).toBe("Claude Code harness running on Anthropic");
        expect(dualLogoTitle("claude", "deepseek", "DeepSeek V4 Pro via OpenRouter")).toBe(
            "Claude Code harness running on DeepSeek V4 Pro via OpenRouter"
        );
    });

    it("keeps the model in the title when no badge is drawn, a harness on a model of its own maker", () => {
        expect(dualLogoTitle("gemini", "gemini", "Gemini 3 Pro via OpenRouter")).toBe(
            "Gemini CLI harness running on Gemini 3 Pro via OpenRouter"
        );
    });

    it("draws the makers of a route model with marks of their own", () => {
        for (const maker of ["deepseek", "qwen", "zhipu", "moonshot"]) {
            const { container } = render(() => <DualProviderLogo harness="claude" vendor={maker} />);
            const mark = container.querySelector(".dual-provider-logo-badge .provider-logo") as HTMLElement;
            expect(mark.querySelector("svg"), maker).not.toBeNull();
            // The letter mark every unknown provider gets is a <text> in the svg.
            expect(mark.querySelector("text"), maker).toBeNull();
            cleanup();
        }
    });

    it("draws a new badge when the model's vendor changes under a mounted logo", async () => {
        const [vendor, setVendor] = createSignal("deepseek");
        const { container } = render(() => <DualProviderLogo harness="claude" vendor={vendor()} size={14} bare />);
        const title = () => container.querySelector(".dual-provider-logo-badge svg title")?.textContent;
        expect(title()).toBe("DeepSeek");
        setVendor("moonshot");
        await Promise.resolve();
        expect(title()).toBe("MoonshotAI");
        setVendor("claude");
        await Promise.resolve();
        expect(container.querySelector(".dual-provider-logo-badge")).toBeNull();
    });

    it("draws the new harness artwork when the runtime harness changes under a mounted logo", async () => {
        const [harness, setHarness] = createSignal("claude");
        const { container } = render(() => <DualProviderLogo harness={harness()} size={16} bare />);
        const artwork = () => container.querySelector(".dual-provider-logo > .provider-logo")!.innerHTML;
        const before = artwork();
        setHarness("codex");
        await Promise.resolve();
        expect(artwork()).not.toBe(before);
        expect(container.querySelector(".dual-provider-logo > .provider-logo")).not.toBeNull();
    });
});

describe("DualProviderLogo's layout display", () => {
    it("lives in its own stylesheet, not inline, so a caller's class can hide it", () => {
        const { container } = render(() => <DualProviderLogo harness="claude" vendor="claude" />);
        const el = container.querySelector(".dual-provider-logo") as HTMLElement;
        expect(el.style.display).toBe("");
        const css = readFileSync(join(__dirname, "DualProviderLogo.scss"), "utf8");
        expect(css).toMatch(/\.dual-provider-logo\s*\{[^}]*display:\s*inline-flex;/);
    });
});

describe("DualProviderLogo's small badge", () => {
    it("rings a small badge in the app's border color, not the pane's background", () => {
        const { container } = render(() => <DualProviderLogo harness="claude" vendor="zhipu" size={14} />);
        const badge = container.querySelector(".dual-provider-logo-badge") as HTMLElement;
        expect(badge.style.boxShadow).toBe("0 0 0 1px var(--border-color)");
    });

    it("keeps the softer shadow on a list row's larger badge", () => {
        const { container } = render(() => <DualProviderLogo harness="claude" vendor="zhipu" size={40} />);
        const badge = container.querySelector(".dual-provider-logo-badge") as HTMLElement;
        expect(badge.style.boxShadow).not.toContain("--border-color");
    });
});
