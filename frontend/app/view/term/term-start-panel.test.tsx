// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { render } from "solid-js/web";
import { afterEach, describe, expect, it } from "vitest";
import { TermStartPanel } from "./term-start-panel";

describe("the start notice", () => {
    let dispose = () => {};
    afterEach(() => dispose());

    const label = () => document.querySelector(".prompt-frame__label")?.textContent;

    it("calls a failed start \"Not started\", not \"Blocked\"", () => {
        const host = document.body.appendChild(document.createElement("div"));
        dispose = render(
            () => <TermStartPanel problem={{ kind: "failed", message: "no such file" }} onRetry={() => {}} />,
            host
        );

        expect(label()).toBe("Not started");
    });
});
