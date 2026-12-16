// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A prompt addressed to the person marks itself `data-operator-only`, which agents' UI query
 * and click leave out and refuse (crates/cef/src/browser_api/scripts/query.js).
 */
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/platform/pane-overlay", () => ({ usePaneOverlay: () => {} }));

import { ConfirmModal } from "./confirm-modal";
import { Modal, OperatorOnlyModals } from "./modal";

afterEach(() => cleanup());

const roots = () => [...document.querySelectorAll(".modal-root")];

describe("operator-only prompts", () => {
    it("marks a Modal that asks for it, and no other", () => {
        render(() => (
            <>
                <Modal open={true} operatorOnly onClose={() => {}}>
                    <p>approve?</p>
                </Modal>
                <Modal open={true} onClose={() => {}}>
                    <p>just a dialog</p>
                </Modal>
            </>
        ));
        const [marked, plain] = roots();
        expect(marked.hasAttribute("data-operator-only")).toBe(true);
        expect(plain.hasAttribute("data-operator-only")).toBe(false);
        expect(marked.querySelector(".modal-panel")?.textContent).toContain("approve?");
    });

    it("passes the mark through a ConfirmModal, with its buttons inside the marked root", () => {
        render(() => (
            <ConfirmModal open={true} title="x wants to install y" operatorOnly onConfirm={() => {}} onCancel={() => {}} />
        ));
        const root = roots()[0];
        expect(root.hasAttribute("data-operator-only")).toBe(true);
        const buttons = [...root.querySelectorAll("button")].map((b) => b.closest("[data-operator-only]"));
        expect(buttons.length).toBeGreaterThan(1);
        expect(buttons.every((b) => b === root)).toBe(true);
    });

    it("leaves a plain ConfirmModal unmarked", () => {
        render(() => <ConfirmModal open={true} title="delete it?" onConfirm={() => {}} onCancel={() => {}} />);
        expect(roots()[0].hasAttribute("data-operator-only")).toBe(false);
    });

    it("marks every Modal under OperatorOnlyModals, even one that didn't ask (the pane-request host)", () => {
        render(() => (
            <OperatorOnlyModals.Provider value={true}>
                <Modal open={true} onClose={() => {}}>
                    <p>sign in</p>
                </Modal>
                <ConfirmModal open={true} title="connect?" onConfirm={() => {}} onCancel={() => {}} />
            </OperatorOnlyModals.Provider>
        ));
        expect(roots().map((r) => r.hasAttribute("data-operator-only"))).toEqual([true, true]);
    });
});

describe("a window modal's header takes its prompt class", () => {
    it("gives only the header the class: Confirm when destructive, Allow otherwise, or the class the caller names", () => {
        render(() => (
            <>
                <ConfirmModal open={true} title="Delete it?" destructive onConfirm={() => {}} onCancel={() => {}} />
                <ConfirmModal open={true} title="Go ahead?" onConfirm={() => {}} onCancel={() => {}} />
                <ConfirmModal open={true} title="Upgrade?" attention promptClass="confirm" onConfirm={() => {}} onCancel={() => {}} />
            </>
        ));
        const headers = [...document.querySelectorAll(".modal-panel-header")];
        expect(headers.map((h) => h.getAttribute("data-prompt-class"))).toEqual(["confirm", "allow", "confirm"]);
        expect(headers.map((h) => h.querySelector(".prompt-frame__label")?.textContent)).toEqual(["Confirm", "Allow?", "Confirm"]);
        // The modal's own frame carries no class.
        expect(document.querySelector(".modal-panel")?.hasAttribute("data-prompt-class")).toBe(false);
    });
});
