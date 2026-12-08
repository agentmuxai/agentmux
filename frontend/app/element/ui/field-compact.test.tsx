// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The compact Field (`layout="compact"`): the heading is a text control's ghost text and its (hidden) accessible name,
 * the explanation is an instant hover and a tap target, errors stay inline, and a control that cannot show ghost text
 * keeps its heading. Rules: .claude/skills/ui-form-fields.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { Field } from "./Field";
import { NumberInput, Switch, TextArea, TextInput } from "./inputs";

afterEach(cleanup);

describe("a compact Field with a text control", () => {
    it("shows the heading as the ghost text, and keeps it as the control's accessible name", () => {
        render(() => (
            <Field label="Scrollback" description="Lines kept per terminal" layout="compact">
                <TextInput value="" />
            </Field>
        ));
        const input = screen.getByLabelText("Scrollback") as HTMLInputElement;
        expect(input.placeholder).toBe("Scrollback");
        const label = document.querySelector("label.ui-field-label")!;
        expect(label.classList.contains("ui-field-label--sr")).toBe(true);
        expect(document.querySelector(".ui-field")!.classList.contains("ui-field--ghosted")).toBe(true);
    });

    it("keeps the explanation for a screen reader (aria-describedby), hidden from the eye, and an info mark for a finger", () => {
        render(() => (
            <Field label="Scrollback" description="Lines kept per terminal" layout="compact">
                <TextInput value="" />
            </Field>
        ));
        const input = screen.getByLabelText("Scrollback");
        const described = document.getElementById(input.getAttribute("aria-describedby")!.split(" ")[0])!;
        expect(described.textContent).toBe("Lines kept per terminal");
        expect(described.classList.contains("ui-field-description--sr")).toBe(true);
        const info = document.querySelector<HTMLButtonElement>("button.ui-field-info")!;
        expect(info.getAttribute("aria-hidden")).toBe("true");
        expect(info.tabIndex).toBe(-1);
        // A ghosted heading has no visible label to follow, so the mark stays at the row's end, after the control.
        expect(document.querySelector(".ui-field-compact-row > button.ui-field-info")).toBe(info);
    });

    it("opens the explanation at once on keyboard focus, and closes it when focus leaves", async () => {
        render(() => (
            <Field label="Scrollback" description="Lines kept per terminal" layout="compact">
                <TextInput value="" />
            </Field>
        ));
        const input = screen.getByLabelText("Scrollback");
        expect(screen.queryByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeNull();
        fireEvent.keyDown(document.body, { key: "Tab" });
        fireEvent.focusIn(input);
        expect(await screen.findByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeTruthy();
        fireEvent.focusOut(input, { relatedTarget: document.body });
        expect(screen.queryByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeNull();
    });

    it("does not hold the explanation open for focus it was given by a click or on its own (a dialog's first box)", () => {
        render(() => (
            <Field label="Scrollback" description="Lines kept per terminal" layout="compact">
                <TextInput value="" />
            </Field>
        ));
        const input = screen.getByLabelText("Scrollback");
        fireEvent.keyDown(document.body, { key: "Enter" });
        fireEvent.focusIn(input);
        expect(screen.queryByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeNull();
        fireEvent.focusOut(input, { relatedTarget: document.body });
        fireEvent.keyDown(document.body, { key: "Tab" });
        fireEvent(input, new Event("pointerdown", { bubbles: true }));
        fireEvent.focusIn(input);
        expect(screen.queryByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeNull();
    });

    it("opens it when the info mark is tapped", async () => {
        render(() => (
            <Field label="Scrollback" description="Lines kept per terminal" layout="compact">
                <TextInput value="" />
            </Field>
        ));
        fireEvent.click(document.querySelector("button.ui-field-info")!);
        expect(await screen.findByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeTruthy();
    });

    it("closes it on the second tap of the info mark, and a press does not move focus onto the mark", async () => {
        render(() => (
            <Field label="Scrollback" description="Lines kept per terminal" layout="compact">
                <TextInput value="" />
            </Field>
        ));
        const info = document.querySelector<HTMLButtonElement>("button.ui-field-info")!;
        // fireEvent returns false when the handler called preventDefault, which is what stops the press focusing the mark.
        expect(fireEvent.mouseDown(info)).toBe(false);
        fireEvent.click(info);
        expect(await screen.findByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeTruthy();
        fireEvent.mouseDown(info);
        fireEvent.click(info);
        expect(screen.queryByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeNull();
    });

    it("closes a pinned explanation on a press outside the row and on Escape, but not on a press inside it", async () => {
        render(() => (
            <Field label="Scrollback" description="Lines kept per terminal" layout="compact">
                <TextInput value="" />
            </Field>
        ));
        const tip = () => screen.queryByText("Lines kept per terminal", { selector: ".ui-field-tip-text" });
        const info = document.querySelector<HTMLButtonElement>("button.ui-field-info")!;
        fireEvent.click(info);
        expect(await screen.findByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeTruthy();
        fireEvent(info, new Event("pointerdown", { bubbles: true }));
        expect(tip()).not.toBeNull();
        // A press on something inside the explanation itself (a link in it) keeps it open.
        fireEvent(
            screen.getByText("Lines kept per terminal", { selector: ".ui-field-tip-text" }),
            new Event("pointerdown", { bubbles: true })
        );
        expect(tip()).not.toBeNull();
        fireEvent(document.body, new Event("pointerdown", { bubbles: true }));
        expect(tip()).toBeNull();
        fireEvent.click(info);
        expect(await screen.findByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeTruthy();
        fireEvent.keyDown(document.body, { key: "Escape" });
        expect(tip()).toBeNull();
        fireEvent.click(info);
        expect(await screen.findByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeTruthy();
        fireEvent.keyDown(document.body, { key: "Tab" });
        expect(tip()).toBeNull();
    });

    it("keeps a pinned explanation open when focus moves to a link inside it", async () => {
        render(() => (
            <Field label="Scrollback" description={<a href="#place">Remotes</a>} layout="compact">
                <TextInput value="" />
            </Field>
        ));
        const input = screen.getByLabelText("Scrollback");
        fireEvent.keyDown(document.body, { key: "Tab" });
        fireEvent.focusIn(input);
        fireEvent.click(document.querySelector("button.ui-field-info")!);
        const link = (await screen.findByText("Remotes", { selector: ".ui-field-tip-text a" })) as HTMLElement;
        fireEvent.focusOut(input, { relatedTarget: link });
        expect(screen.queryByText("Remotes", { selector: ".ui-field-tip-text a" })).not.toBeNull();
        fireEvent.focusOut(input, { relatedTarget: document.body });
        expect(screen.queryByText("Remotes", { selector: ".ui-field-tip-text a" })).toBeNull();
    });

    it("does not count another field's open explanation as its own", async () => {
        render(() => (
            <>
                <Field label="Scrollback" description={<a href="#a">Alpha</a>} layout="compact">
                    <TextInput value="" />
                </Field>
                <Field label="Lines" description={<a href="#b">Beta</a>} layout="compact">
                    <TextInput value="" />
                </Field>
            </>
        ));
        const first = screen.getByLabelText("Scrollback");
        fireEvent.focusIn(first);
        fireEvent.click(document.querySelectorAll<HTMLButtonElement>("button.ui-field-info")[1]);
        const other = (await screen.findByText("Beta", { selector: ".ui-field-tip-text a" })) as HTMLElement;
        expect(await screen.findByText("Alpha", { selector: ".ui-field-tip-text a" })).toBeTruthy();
        // Focus leaving the first field for a link in the second field's panel is leaving it.
        fireEvent.focusOut(first, { relatedTarget: other });
        expect(screen.queryByText("Alpha", { selector: ".ui-field-tip-text a" })).toBeNull();
    });

    it("keeps a link in the screen-reader description out of the tab order", async () => {
        render(() => (
            <Field label="Scrollback" description={<a href="#place">Remotes</a>} layout="compact">
                <TextInput value="" />
            </Field>
        ));
        await Promise.resolve();
        const link = document.querySelector<HTMLAnchorElement>(".ui-field-description--sr a")!;
        expect(link.getAttribute("tabindex")).toBe("-1");
    });

    it("names the field in the hover once it has a value and the ghost text is gone", async () => {
        render(() => (
            <Field label="Scrollback" description="Lines kept per terminal" layout="compact">
                <TextInput value="" />
            </Field>
        ));
        const input = screen.getByLabelText("Scrollback") as HTMLInputElement;
        fireEvent.keyDown(document.body, { key: "Tab" });
        fireEvent.focusIn(input);
        expect(await screen.findByText("Lines kept per terminal", { selector: ".ui-field-tip-text" })).toBeTruthy();
        expect(document.querySelector(".ui-field-tip-title")).toBeNull();
        input.value = "5000";
        fireEvent.input(input);
        expect((await screen.findByText("Scrollback", { selector: ".ui-field-tip-title" })).textContent).toBe(
            "Scrollback"
        );
    });

    it("shows an error inline, not only in a hover", () => {
        render(() => (
            <Field label="Scrollback" description="Lines kept per terminal" error="Too large" layout="compact">
                <TextInput value="" />
            </Field>
        ));
        expect(screen.getByText("Too large").classList.contains("ui-field-error")).toBe(true);
        expect(screen.getByLabelText("Scrollback").getAttribute("aria-invalid")).toBe("true");
    });

    it("gives a text area the same ghost text", () => {
        render(() => (
            <Field label="Notes" layout="compact">
                <TextArea />
            </Field>
        ));
        expect((screen.getByLabelText("Notes") as HTMLTextAreaElement).placeholder).toBe("Notes");
    });

    it("keeps the heading beside a number input: it always holds a value, so ghost text would never show", () => {
        render(() => (
            <Field label="Port" description="The port it listens on" layout="compact">
                <NumberInput value={8080} onChange={() => {}} min={0} step={1} />
            </Field>
        ));
        const input = screen.getByLabelText("Port") as HTMLInputElement;
        expect(input.placeholder).toBe("");
        expect(document.querySelector("label.ui-field-label")!.classList.contains("ui-field-label--sr")).toBe(false);
    });

    it("leaves a control's own placeholder alone, and keeps the heading visible then", () => {
        render(() => (
            <Field label="Server" layout="compact">
                <TextInput value="" placeholder="host:port" />
            </Field>
        ));
        expect((screen.getByLabelText("Server") as HTMLInputElement).placeholder).toBe("host:port");
        expect(document.querySelector("label.ui-field-label")!.classList.contains("ui-field-label--sr")).toBe(false);
    });
});

describe("a compact Field with a control that cannot show ghost text", () => {
    it("keeps the heading beside the control and puts the explanation in the hover", () => {
        render(() => (
            <Field label="Word wrap" description="Wrap long lines" layout="compact">
                <Switch checked={false} onChange={() => {}} />
            </Field>
        ));
        const label = document.querySelector("label.ui-field-label")!;
        expect(label.textContent).toBe("Word wrap");
        expect(label.classList.contains("ui-field-label--sr")).toBe(false);
        expect(document.querySelector(".ui-field")!.classList.contains("ui-field--ghosted")).toBe(false);
        expect(document.querySelector("button.ui-field-info")).not.toBeNull();
    });

    it("does not show the explanation in the row", () => {
        render(() => (
            <Field label="Word wrap" description="Wrap long lines" layout="compact">
                <Switch checked={false} onChange={() => {}} />
            </Field>
        ));
        expect(document.querySelector(".ui-field-description:not(.ui-field-description--sr)")).toBeNull();
    });

    it("puts the (i) right after the heading, before the control, when the Field asks for it", () => {
        render(() => (
            <Field label="Word wrap" description="Wrap long lines" layout="compact" info="heading">
                <Switch checked={false} onChange={() => {}} />
            </Field>
        ));
        const heading = document.querySelector(".ui-field-heading")!;
        expect(heading.querySelector(".ui-field-label")!.textContent).toBe("Word wrap");
        expect(heading.querySelector("button.ui-field-info")).not.toBeNull();
        // Not out at the row's end: the heading carries it, so a long heading wraps its text instead of pushing the mark
        // (and the control) onto lines of their own.
        expect(document.querySelector(".ui-field-compact-row > button.ui-field-info")).toBeNull();
    });

    it("leaves the (i) at the row's end by default, so a compact form outside Settings keeps its row", () => {
        render(() => (
            <Field label="Word wrap" description="Wrap long lines" layout="compact">
                <Switch checked={false} onChange={() => {}} />
            </Field>
        ));
        expect(document.querySelector(".ui-field-compact-row > button.ui-field-info")).not.toBeNull();
        expect(document.querySelector(".ui-field-heading button.ui-field-info")).toBeNull();
    });
});

describe("the other layouts", () => {
    it("give no ghost text and keep the label row", () => {
        render(() => (
            <Field label="Scrollback" description="Lines kept per terminal">
                <TextInput value="" />
            </Field>
        ));
        expect((screen.getByLabelText("Scrollback") as HTMLInputElement).placeholder).toBe("");
        expect(screen.getByText("Lines kept per terminal").classList.contains("ui-field-description--sr")).toBe(false);
    });
});
