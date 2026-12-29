// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A recording field turns the global keys off only while it has the focus: a recorder left open must not turn off every
 * shortcut in the window.
 */
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ off: false }));
vi.mock("@/app/store/keymodel", () => ({
    disableGlobalKeybindings: () => (h.off = true),
    enableGlobalKeybindings: () => (h.off = false),
}));

import { useKeyCapture } from "./keyboard-capture-field";

function Field(p: { name: string }) {
    let field: HTMLInputElement | undefined;
    useKeyCapture(
        () => field,
        () => {}
    );
    return <input data-name={p.name} ref={field} />;
}
const input = (name: string) => document.querySelector<HTMLInputElement>(`[data-name="${name}"]`)!;

beforeEach(() => (h.off = false));
afterEach(cleanup);

describe("useKeyCapture", () => {
    it("turns the global keys back on when the field loses the focus, and off again when it returns", () => {
        render(() => <Field name="one" />);
        expect(h.off).toBe(true);
        input("one").blur();
        expect(h.off).toBe(false);
        input("one").focus();
        expect(h.off).toBe(true);
    });

    it("keeps them off while the focus moves between two fields, and on once both are gone", () => {
        const view = render(() => (
            <>
                <Field name="one" />
                <Field name="two" />
            </>
        ));
        input("one").focus();
        expect(h.off).toBe(true);
        input("two").focus();
        expect(h.off).toBe(true);
        view.unmount();
        expect(h.off).toBe(false);
    });
});
