// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ShutdownConfirm } from "./shutdown-confirm";

afterEach(cleanup);

function ask(asksAboutPrograms: boolean) {
    const onConfirm = vi.fn();
    render(() => (
        <ShutdownConfirm title="Shut down Korp?" description="" asksAboutPrograms={asksAboutPrograms} onConfirm={onConfirm} close={() => {}} />
    ));
    return onConfirm;
}
const box = () => screen.queryByTestId("shutdown-stop-background") as HTMLInputElement | null;
const confirm = () => fireEvent.click(screen.getByRole("button", { name: "Shut down" }));

describe("ShutdownConfirm", () => {
    it("has the box when something runs in the background, and left off it is a no", () => {
        const onConfirm = ask(true);
        expect(box()?.checked).toBe(false);
        confirm();
        expect(onConfirm).toHaveBeenCalledWith(false);
    });

    it("takes the ticked box as a yes", () => {
        const onConfirm = ask(true);
        fireEvent.click(box()!);
        confirm();
        expect(onConfirm).toHaveBeenCalledWith(true);
    });

    it("has no box when nothing does, and answers nothing", () => {
        const onConfirm = ask(false);
        expect(box()).toBeNull();
        confirm();
        expect(onConfirm).toHaveBeenCalledWith(undefined);
    });
});
