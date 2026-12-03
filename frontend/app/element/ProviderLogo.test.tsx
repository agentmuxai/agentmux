// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { ProviderLogo } from "./ProviderLogo";

afterEach(() => cleanup());

describe("ProviderLogo for a route's model vendors", () => {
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

    it("still draws a letter for a vendor with no mark to use", () => {
        const { container } = render(() => <ProviderLogo provider="unmarked-vendor" />);
        expect(container.querySelector("text")?.textContent).toBe("U");
    });
});
