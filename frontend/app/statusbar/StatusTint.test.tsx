// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { render } from "@solidjs/testing-library";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createSignal } from "solid-js";
import { describe, expect, it } from "vitest";
import { aroundVersion, Tint, tintParts } from "./StatusTint";

const kinds = (text: string) => tintParts(text).map((p) => `${p.kind}:${p.text}`);

describe("a readout cut into name, number and unit", () => {
    it.each([
        ["CPU 12%", ["l:CPU ", "n:12", "u:%"]],
        ["9.6G/63G", ["n:9.6", "u:G", "u:/", "n:63", "u:G"]],
        ["1.2 MB/s", ["n:1.2", "u: MB", "u:/", "l:s"]],
        // The token counts' millions and billions are lowercase (util/format-count.ts).
        ["1.2m", ["n:1.2", "u:m"]],
        ["2.0b", ["n:2.0", "u:b"]],
    ])("%s", (text, parts) => {
        expect(kinds(text)).toEqual(parts);
    });

    it("keeps every character", () => {
        const text = "Free 12% (34 GB) 1,5 Go";
        expect(tintParts(text).map((p) => p.text).join("")).toBe(text);
    });
});

// The rule that colours names, numbers and units (_field-colours.scss) must pass over a readout that warns.
it("keeps the field colours off a warned readout and a waiting count", () => {
    const scss = readFileSync(join(__dirname, "_field-colours.scss"), "utf8");
    const coloured = scss.match(/^(\.status-bar \.sb:not[^{]*)\{/m)![1].trim();
    document.body.innerHTML = `<div class="status-bar">
        <span class="sb"><i class="sb-n">healthy</i></span>
        <span style="color: var(--warning-text-color)"><span class="sb"><i class="sb-n">warned</i></span></span>
        <span style="color: var(--error-text-color)"><span class="sb"><i class="sb-n">failed</i></span></span>
        <button class="status-summary__part--waits"><span class="sb"><i class="sb-n">waiting</i></span></button>
    </div>`;
    expect([...document.querySelectorAll(`${coloured} .sb-n`)].map((el) => el.textContent)).toEqual(["healthy"]);
    document.body.innerHTML = "";
});

it("writes a new reading into the spans it has", () => {
    const [text, setText] = createSignal("CPU 7%");
    const { container, unmount } = render(() => <Tint field="cpu" text={text()} />);
    const before = [...container.querySelectorAll(".sb > span")];
    setText("CPU 27%");
    const after = [...container.querySelectorAll(".sb > span")];
    expect(container.textContent).toBe("CPU 27%");
    expect(after.length).toBe(before.length);
    expect(after.every((span, i) => span === before[i])).toBe(true);
    unmount();
});

it("finds the version wherever a translation puts it", () => {
    expect(aroundVersion("v0.60.104", "0.60.104")).toEqual(["v", ""]);
    expect(aroundVersion("0.60.104 版", "0.60.104")).toEqual(["", " 版"]);
});
