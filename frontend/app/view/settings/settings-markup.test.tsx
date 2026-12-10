// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { hasSettingMarkup, plainSettingText, SettingText, settingRuns } from "./settings-markup";

afterEach(() => cleanup());

describe("a Settings string's marks", () => {
    it("reads a value and a caution out of the words around them", () => {
        expect(settingRuns("range <value>0.1–10</value>, default <value>1</value>. <warn>Restart required.</warn>")).toEqual([
            { kind: "text", text: "range " },
            { kind: "value", text: "0.1–10" },
            { kind: "text", text: ", default " },
            { kind: "value", text: "1" },
            { kind: "text", text: ". " },
            { kind: "warn", text: "Restart required." },
        ]);
    });

    it("leaves a string with no marks as one run, and says so", () => {
        expect(settingRuns("Plain words.")).toEqual([{ kind: "text", text: "Plain words." }]);
        expect(hasSettingMarkup("Plain words.")).toBe(false);
        expect(hasSettingMarkup("a <value>b</value>")).toBe(true);
        expect(settingRuns("")).toEqual([]);
    });

    it("gives the search index and a screen reader the words without the marks", () => {
        expect(plainSettingText("default <value>1</value>. <warn>Restart required.</warn>")).toBe("default 1. Restart required.");
    });

    it("draws a value in italics and a caution with its words, and the rest as text", () => {
        const { container } = render(() => <SettingText text="default <value>1</value>. <warn>Restart required.</warn>" />);
        expect(container.querySelector("em.settings-value")?.textContent).toBe("1");
        expect(container.querySelector("span.settings-warning")?.textContent).toBe("Restart required.");
        expect(container.textContent).toBe("default 1. Restart required.");
    });

    it("is never read as a link or a script: a mark's inside is text", () => {
        const { container } = render(() => <SettingText text="<value><b>x</b></value>" />);
        expect(container.querySelector("b")).toBeNull();
    });
});

describe("the strings that carry marks", () => {
    const en = JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../../i18n/locales/en.json"), "utf8")) as Record<string, string>;
    const marked = Object.entries(en).filter(([, text]) => /<\/?(value|warn)>/.test(text));

    it("are Settings strings, with every mark closed and no place link mixed in", () => {
        expect(marked.length).toBeGreaterThan(0);
        for (const [key, text] of marked) {
            expect(key.startsWith("settings."), key).toBe(true);
            const opens = (text.match(/<(value|warn)>/g) ?? []).length;
            const closes = (text.match(/<\/(value|warn)>/g) ?? []).length;
            expect(opens, key).toBe(closes);
            expect(settingRuns(text).filter((r) => r.kind !== "text").length, key).toBe(opens);
            expect(text.includes("<place"), key).toBe(false);
        }
    });

    it("keep their words when the marks are taken off", () => {
        for (const [key, text] of marked) expect(plainSettingText(text), key).not.toMatch(/[<>]/);
    });
});
