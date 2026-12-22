// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The runtime badge says Native and Container: the stored values stay "host" and "container", and
 * the person never reads "Host" or "Sandbox" for an agent's runtime.
 */
import { cleanup, render, screen } from "@solidjs/testing-library";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { RuntimeBadge } from "./RuntimeBadge";

afterEach(cleanup);

describe("RuntimeBadge", () => {
    it("shows Native for a host runtime and Container for a container one, in the card and pane sizes", () => {
        render(() => (
            <>
                <RuntimeBadge runtime="host" />
                <RuntimeBadge runtime="container" size="md" />
            </>
        ));
        expect(screen.getByText("Native")).toBeTruthy();
        expect(screen.getByText("Container")).toBeTruthy();
        expect(screen.queryByText("Host")).toBeNull();
    });

    it("shows NATIVE and CONTAINER in the compact tag, never HOST or SANDBOX", () => {
        render(() => (
            <>
                <RuntimeBadge runtime="host" size="tag" />
                <RuntimeBadge runtime="container" size="tag" />
            </>
        ));
        expect(screen.getByText("NATIVE")).toBeTruthy();
        expect(screen.getByText("CONTAINER")).toBeTruthy();
        expect(screen.queryByText("HOST")).toBeNull();
        expect(screen.queryByText("SANDBOX")).toBeNull();
    });

    it("explains each in its tooltip, with the two terms side by side", () => {
        const { container } = render(() => (
            <>
                <RuntimeBadge runtime="host" />
                <RuntimeBadge runtime="container" />
            </>
        ));
        const titles = Array.from(container.querySelectorAll(".runtime-badge")).map((e) => e.getAttribute("data-hover-tip"));
        expect(titles).toEqual(["Native (runs on this computer, with full access)", "Container (runs in Docker, isolated)"]);
    });

    it("shows an unknown runtime as it is stored", () => {
        render(() => <RuntimeBadge runtime="standalone" />);
        expect(screen.getByText("standalone")).toBeTruthy();
    });
});

describe("the composer strip's tag is one colour in every pane", () => {
    // A pane's backdrop re-points the warning tokens and the tints, and a translucent wash of them let the pane's
    // own colour show through (a red pane made the amber NATIVE tag read red). The tag's rules hold fixed colours.
    const scss = readFileSync(resolve(process.cwd(), "frontend/app/view/agent/components/RuntimeBadge.scss"), "utf8");
    const rule = (kind: "host" | "container") =>
        scss.match(new RegExp(`&--tag#\\{&\\}--${kind}\\s*\\{([^}]*)\\}`))![1];

    it.each(["host", "container"] as const)("paints the %s tag with fixed, opaque colours", (kind) => {
        const body = rule(kind);
        expect(body).not.toMatch(/var\(/);
        expect(body).toMatch(/color:\s*#[0-9a-f]{6}/i);
        expect(body).toMatch(/background:\s*#[0-9a-f]{6}\b/i);
    });
});
