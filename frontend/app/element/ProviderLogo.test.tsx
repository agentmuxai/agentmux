// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { ProviderLogo } from "./ProviderLogo";

afterEach(() => cleanup());

describe("ProviderLogo for a route's model vendors", () => {
    it("draws the theme-colored GitHub Copilot mark for every Copilot provider alias", () => {
        for (const provider of ["copilot", "githubcopilot", "github-copilot"]) {
            const { container } = render(() => <ProviderLogo provider={provider} />);
            expect(container.querySelector("svg title")?.textContent, provider).toBe("GitHub Copilot");
            expect(container.querySelector("text"), provider).toBeNull();
            expect(container.querySelector("svg")?.getAttribute("fill"), provider).toBe("currentColor");
            expect(container.querySelector("svg")?.getAttribute("width"), provider).toBe("1em");
            expect(container.querySelector("svg")?.getAttribute("height"), provider).toBe("1em");
            cleanup();
        }
    });

    for (const vendor of ["openrouter", "xai", "ollama", "meta"]) {
        it(`draws ${vendor}'s own mark, not a letter`, () => {
            const { container } = render(() => <ProviderLogo provider={vendor} />);
            expect(container.querySelector("svg")).toBeTruthy();
            expect(container.querySelector("text")).toBeNull();
        });
    }

    it("draws Qwen and Zhipu mono at badge size, in the theme's text colour, and in colour in a list row", () => {
        for (const vendor of ["qwen", "zhipu"]) {
            const small = render(() => <ProviderLogo provider={vendor} size={8} />);
            expect(small.container.querySelector("svg")?.getAttribute("fill")).toBe("currentColor");
            cleanup();
            const big = render(() => <ProviderLogo provider={vendor} size={40} />);
            expect(big.container.querySelector("svg")?.getAttribute("fill")).toBeNull();
            cleanup();
        }
    });

    it("draws Muse Code with the Muse model's script M, not the letter M and not Meta's mark", () => {
        for (const size of [8, 16, 24, 40]) {
            const muse = render(() => <ProviderLogo provider="muse" size={size} />);
            expect(muse.container.querySelector("svg title")?.textContent).toBe("Muse");
            expect(muse.container.querySelector("text")).toBeNull();
            const museHtml = muse.container.innerHTML;
            cleanup();
            const meta = render(() => <ProviderLogo provider="meta" size={size} />);
            expect(meta.container.querySelector("svg title")?.textContent).not.toBe("Muse");
            expect(meta.container.innerHTML).not.toBe(museHtml);
            cleanup();
        }
    });

    it("draws Google's Antigravity mark for the Antigravity CLI, at every size, never a letter", () => {
        // #49876: an agy agent showed a letter badge instead of the Antigravity mark.
        for (const size of [8, 14, 16, 24, 40]) {
            const agy = render(() => <ProviderLogo provider="agy" size={size} />);
            expect(agy.container.querySelector("svg title")?.textContent).toBe("Antigravity");
            expect(agy.container.querySelector("text")).toBeNull();
            cleanup();
        }
    });

    it("keeps the Antigravity mark for the kept rows of the retired earlier integration", () => {
        for (const id of ["antigravity", "antigravity_cli"]) {
            const retired = render(() => <ProviderLogo provider={id} />);
            expect(retired.container.querySelector("svg title")?.textContent, id).toBe("Antigravity");
            expect(retired.container.querySelector("text"), id).toBeNull();
            cleanup();
        }
    });

    it("still draws a letter for a vendor with no mark to use", () => {
        const { container } = render(() => <ProviderLogo provider="unmarked-vendor" />);
        expect(container.querySelector("text")?.textContent).toBe("U");
    });
});
