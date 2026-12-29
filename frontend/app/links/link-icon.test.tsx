// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

/** Which icon each kind of address gets, and that every surface that draws links asks for it. */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { LinkifiedText } from "@/app/element/linkified-text";
import { Markdown } from "@/app/element/markdown";
import { linkIconOf } from "./link-icon";
import { Linkified } from "./linkified";

afterEach(cleanup);

/** The icon kind each anchor under `el` carries, by its words. */
function icons(el: Element): Record<string, string | null> {
    const out: Record<string, string | null> = {};
    for (const a of el.querySelectorAll("a")) {
        out[a.textContent ?? ""] = [...a.classList].find((c) => c.startsWith("link-icon--"))?.slice("link-icon--".length) ?? null;
    }
    return out;
}

describe("linkIconOf", () => {
    it.each([
        ["https://github.com/o/r/pull/1", "github"],
        ["https://github.com/o/r/actions/runs/2", "github"],
        ["http://www.github.com", "github"],
        ["https://GitHub.com/o", "github"],
        ["https://gist.github.com/x", "github"],
        ["//github.com/o", "github"],
        ["https://example.com/github.com/", "web"],
        ["https://github.com.example.net/o", "web"],
        ["https://github.com@example.net/o", "web"],
        ["https://notgithub.com/o", "web"],
        ["https://user.github.io/page", "web"],
        ["agentmux://agent/a1", "agent"],
        ["agentmux://task/3", "task"],
        ["agentmux://kanban/board/work/task/3", "task"],
        ["agentmux://file?path=%2Fhome%2Fu%2Fa.ts", "file"],
        ["/home/u/a.ts", "file"],
        ["C:/work/a.ts", "file"],
        ["~/a.ts", "file"],
        ["file:///home/u/a.ts", "file"],
        ["docs/a.md", "file"],
        ["mailto:someone@example.com", "mail"],
        ["vscode://open", "outside"],
    ])("%s is %s", (href, icon) => {
        expect(linkIconOf(href)).toBe(icon);
    });

    it.each(["", "#heading", "?q=1", "agentmux://nothing-such", "//server/share/x\\y", undefined])("%s has none", (href) => {
        const icon = linkIconOf(href);
        // A protocol-relative address is a web page; everything else here goes nowhere.
        expect(icon).toBe(href?.startsWith("//") ? "web" : undefined);
    });
});

describe("the surfaces that draw links", () => {
    const TEXT = [
        "[an agent](agentmux://agent/a1) [a task](agentmux://task/3) [a pull](https://github.com/o/r/pull/1)",
        "[a page](https://example.com) [a file](/home/u/a.ts) [below](#more)",
    ].join("\n\n");

    it("Markdown gives each link its kind, and an in-page link none", () => {
        const { container } = render(() => <Markdown text={TEXT} scrollable={false} entities={{}} />);
        expect(icons(container)).toEqual({ "an agent": "agent", "a task": "task", "a pull": "github", "a page": "web", "a file": "file", below: null });
    });

    it("a file's preview or a skill's text looks like the file; Chat asks for them", () => {
        const file = render(() => <Markdown text={TEXT} scrollable={false} />);
        expect(Object.values(icons(file.container)).filter(Boolean)).toEqual([]);
        const chat = render(() => <Markdown text="[a page](https://example.com)" scrollable={false} linkIcons />);
        expect(icons(chat.container)).toEqual({ "a page": "web" });
    });

    it("adds no element to a link and no character to its words", () => {
        const { container } = render(() => <Markdown text="see [the pull](https://github.com/o/r/pull/1) now" scrollable={false} entities={{}} />);
        const a = container.querySelector("a")!;
        expect(a.childElementCount).toBe(0);
        expect(a.textContent).toBe("the pull");
        expect(container.querySelector(".paragraph")!.textContent).toBe("see the pull now");
    });

    it("plain text made links (the Kanban) gives them too", () => {
        const { container } = render(() => <Linkified text="see https://github.com/o/r and https://example.com" />);
        expect(icons(container)).toEqual({ "https://github.com/o/r": "github", "https://example.com": "web" });
    });

    it("a conversation's plain words have them, a command's output does not", () => {
        const said = render(() => <LinkifiedText text="at https://github.com/o/r" places />);
        expect(icons(said.container)).toEqual({ "https://github.com/o/r": "github" });
        const printed = render(() => <LinkifiedText text="at https://github.com/o/r" />);
        expect(icons(printed.container)).toEqual({ "https://github.com/o/r": null });
    });
});
