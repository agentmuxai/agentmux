// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * element/ui/ (SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05.md §5). The
 * look lives in SCSS; what these pin is the contract the SCSS keys off and
 * that assistive tech reads: tone classes, ARIA state, keyboard movement and
 * the label/control wiring.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Button, IconButton } from "./Button";
import { Field } from "./Field";
import { NumberInput, Select, Switch, TextArea, TextInput } from "./inputs";
import { SegmentedControl } from "./SegmentedControl";
import { rovingTarget } from "./shared";
import { labelsWidthOf, TabbedPane, tabbedPaneLayout, tabTip, Tabs } from "./Tabs";

afterEach(() => {
    cleanup();
    vi.useRealTimers();
});

describe("rovingTarget", () => {
    it("moves along its own axis and wraps", () => {
        expect(rovingTarget("ArrowRight", 0, 3, "horizontal")).toBe(1);
        expect(rovingTarget("ArrowRight", 2, 3, "horizontal")).toBe(0);
        expect(rovingTarget("ArrowLeft", 0, 3, "horizontal")).toBe(2);
        expect(rovingTarget("ArrowDown", 0, 3, "horizontal")).toBeNull();
        expect(rovingTarget("ArrowDown", 0, 3, "vertical")).toBe(1);
    });

    it("jumps to the ends and skips disabled options", () => {
        const disabled = (i: number) => i === 0 || i === 2;
        expect(rovingTarget("Home", 3, 4, "horizontal", disabled)).toBe(1);
        expect(rovingTarget("End", 0, 4, "horizontal", disabled)).toBe(3);
        expect(rovingTarget("ArrowRight", 1, 4, "horizontal", disabled)).toBe(3);
    });

    it("ignores other keys", () => {
        expect(rovingTarget("a", 0, 3, "horizontal")).toBeNull();
    });
});

describe("Button variants", () => {
    it("a row or link is quiet unless it names a tone, and marks its variant", () => {
        render(() => (
            <>
                <Button variant="row">Home</Button>
                <Button variant="link" tone="accent">
                    Show details
                </Button>
            </>
        ));
        const row = screen.getByRole("button", { name: "Home" });
        expect(row.classList.contains("ui-button--row")).toBe(true);
        expect(row.classList.contains("ui-tone-quiet")).toBe(true);
        const link = screen.getByRole("button", { name: "Show details" });
        expect(link.classList.contains("ui-button--link")).toBe(true);
        expect(link.classList.contains("ui-tone-accent")).toBe(true);
    });

    it("a row carries the pressed state for the selected item", () => {
        render(() => (
            <Button variant="row" pressed>
                Documents
            </Button>
        ));
        expect(screen.getByRole("button", { name: "Documents" }).getAttribute("aria-pressed")).toBe("true");
    });
});

describe("Button", () => {
    it("is a neutral, non-submitting button by default", () => {
        render(() => <Button>Cancel</Button>);
        const b = screen.getByRole("button", { name: "Cancel" });
        expect(b.getAttribute("type")).toBe("button");
        expect(b.classList.contains("ui-button")).toBe(true);
        expect(b.classList.contains("ui-tone-neutral")).toBe(true);
        expect(b.hasAttribute("aria-pressed")).toBe(false);
    });

    it("fills only for the attention tone, a call to action an agent waits on", () => {
        render(() => <Button tone="attention">Approve</Button>);
        const b = screen.getByRole("button", { name: "Approve" });
        expect(b.classList.contains("ui-tone-attention")).toBe(true);
    });

    it("takes its tone and density as classes", () => {
        render(() => (
            <Button tone="danger" density="compact">
                Close tab
            </Button>
        ));
        const b = screen.getByRole("button", { name: "Close tab" });
        expect(b.classList.contains("ui-tone-danger")).toBe(true);
        expect(b.classList.contains("ui-density-compact")).toBe(true);
    });

    it("is disabled and marked busy while busy", () => {
        const onClick = vi.fn();
        render(() => (
            <Button tone="accent" busy onClick={onClick}>
                Create
            </Button>
        ));
        const b = screen.getByRole("button", { name: "Create" });
        expect(b.getAttribute("aria-busy")).toBe("true");
        expect((b as HTMLButtonElement).disabled).toBe(true);
        expect(b.querySelector(".fa-spin")).not.toBeNull();
    });

    it("exposes a toggle's state as aria-pressed", () => {
        const [on, setOn] = createSignal(false);
        render(() => (
            <Button pressed={on()} onClick={() => setOn(!on())}>
                Shell
            </Button>
        ));
        const b = screen.getByRole("button", { name: "Shell" });
        expect(b.getAttribute("aria-pressed")).toBe("false");
        fireEvent.click(b);
        expect(b.getAttribute("aria-pressed")).toBe("true");
    });
});

describe("IconButton", () => {
    it("is named by its label and defaults to the quiet tone", () => {
        render(() => <IconButton icon="xmark" label="Close" />);
        const b = screen.getByRole("button", { name: "Close" });
        expect(b.classList.contains("ui-icon-button")).toBe(true);
        expect(b.classList.contains("ui-tone-quiet")).toBe(true);
    });
});

describe("SegmentedControl", () => {
    const options = [
        { value: "preview", label: "Preview" },
        { value: "source", label: "Source" },
        { value: "split", label: "Split", disabled: true },
    ] as const;

    it("is a radio group with the selected option checked and the only tab stop", () => {
        render(() => (
            <SegmentedControl ariaLabel="Mode" options={[...options]} value="source" onChange={() => {}} />
        ));
        expect(screen.getByRole("radiogroup", { name: "Mode" })).toBeTruthy();
        const radios = screen.getAllByRole("radio");
        expect(radios.map((r) => r.getAttribute("aria-checked"))).toEqual(["false", "true", "false"]);
        expect(radios.map((r) => r.tabIndex)).toEqual([-1, 0, -1]);
    });

    it("selects with arrow keys, skipping disabled options", () => {
        const [value, setValue] = createSignal<string>("source");
        render(() => <SegmentedControl ariaLabel="Mode" options={[...options]} value={value()} onChange={setValue} />);
        fireEvent.keyDown(screen.getByRole("radio", { name: "Source" }), { key: "ArrowRight" });
        expect(value()).toBe("preview");
        fireEvent.keyDown(screen.getByRole("radio", { name: "Preview" }), { key: "ArrowDown" });
        expect(value()).toBe("source");
    });
});

describe("Tabs", () => {
    const items = [
        { id: "general", label: "General", icon: "gear" },
        { id: "appearance", label: "Appearance", icon: "palette" },
        { id: "terminal", label: "Terminal", icon: "terminal" },
    ];

    it("renders a labelled tablist tied to one panel", () => {
        render(() => <Tabs items={items} value="appearance" onChange={() => {}} idPrefix="s" ariaLabel="Settings" />);
        const list = screen.getByRole("tablist", { name: "Settings" });
        expect(list.getAttribute("aria-orientation")).toBe("horizontal");
        const tabs = screen.getAllByRole("tab");
        expect(tabs.map((t) => t.getAttribute("aria-selected"))).toEqual(["false", "true", "false"]);
        expect(tabs.map((t) => t.tabIndex)).toEqual([-1, 0, -1]);
        expect(tabs[1].id).toBe("s-tab-appearance");
        expect(tabs[1].getAttribute("aria-controls")).toBe("s-panel");
    });

    it("moves with the arrow keys of its orientation, and Home/End", () => {
        const [value, setValue] = createSignal("general");
        render(() => (
            <Tabs items={items} value={value()} onChange={setValue} orientation="vertical" idPrefix="s" ariaLabel="Settings" />
        ));
        const first = screen.getByRole("tab", { name: "General" });
        fireEvent.keyDown(first, { key: "ArrowRight" });
        expect(value()).toBe("general");
        fireEvent.keyDown(first, { key: "ArrowDown" });
        expect(value()).toBe("appearance");
        expect(document.activeElement).toBe(screen.getByRole("tab", { name: "Appearance" }));
        fireEvent.keyDown(document.activeElement!, { key: "End" });
        expect(value()).toBe("terminal");
        fireEvent.keyDown(document.activeElement!, { key: "Home" });
        expect(value()).toBe("general");
    });

    it("shows the tooltip on hover with tooltips=always, even with labels showing", async () => {
        vi.useFakeTimers();
        render(() => (
            <Tabs items={items} value="general" onChange={() => {}} tooltips="always" idPrefix="s" ariaLabel="Settings" />
        ));
        fireEvent.mouseEnter(screen.getByRole("tab", { name: "Terminal" }).parentElement!);
        await vi.advanceTimersByTimeAsync(400);
        expect(screen.getAllByText("Terminal")).toHaveLength(2);
    });

    it("always shows a tab's own tooltip text, even with labels showing", async () => {
        vi.useFakeTimers();
        const described = [items[0], { ...items[1], tooltip: "Colours, fonts and density" }];
        render(() => <Tabs items={described} value="general" onChange={() => {}} idPrefix="s" ariaLabel="Settings" />);
        fireEvent.mouseEnter(screen.getByRole("tab", { name: "Appearance" }).parentElement!);
        await vi.advanceTimersByTimeAsync(400);
        expect(screen.getByText("Colours, fonts and density")).toBeTruthy();
    });

    it("puts the tab's name before its description, the name bold over the description", async () => {
        vi.useFakeTimers();
        const described = [items[0], { ...items[1], tooltip: "Colours, fonts and density" }];
        render(() => <Tabs items={described} value="general" onChange={() => {}} idPrefix="s" ariaLabel="Settings" />);
        fireEvent.mouseEnter(screen.getByRole("tab", { name: "Appearance" }).parentElement!);
        await vi.advanceTimersByTimeAsync(400);
        const description = screen.getByText("Colours, fonts and density");
        expect(description.className).toBe("tip-body");
        expect(description.previousElementSibling?.className).toBe("tip-title");
        expect(description.previousElementSibling?.textContent).toBe("Appearance");
        expect(tabTip({ label: "Appearance", tooltip: "Colours" })).toBe("Appearance\n\nColours");
        expect(tabTip({ label: "Appearance" })).toBe("Appearance");
    });

    it("has no tooltip by default while labels show", async () => {
        vi.useFakeTimers();
        render(() => <Tabs items={items} value="general" onChange={() => {}} idPrefix="s" ariaLabel="Settings" />);
        fireEvent.mouseEnter(screen.getByRole("tab", { name: "Terminal" }).parentElement!);
        await vi.advanceTimersByTimeAsync(400);
        expect(screen.getAllByText("Terminal")).toHaveLength(1);
    });

    it("keeps each tab's name when only icons show", () => {
        render(() => (
            <Tabs items={items} value="general" onChange={() => {}} iconOnly idPrefix="s" ariaLabel="Settings" />
        ));
        expect(screen.getByRole("tablist").classList.contains("ui-tabs--icon-only")).toBe(true);
        expect(screen.getByRole("tab", { name: "Terminal" }).getAttribute("aria-label")).toBe("Terminal");
    });
});

describe("TabbedPane", () => {
    it("keeps the tabs on top, with labels once each tab has room", () => {
        // 112px a tab: four tabs show labels from 448px, seven from 784px.
        expect(tabbedPaneLayout(2000, 4)).toBe("top");
        expect(tabbedPaneLayout(448, 4)).toBe("top");
        expect(tabbedPaneLayout(447, 4)).toBe("top-icons");
        expect(tabbedPaneLayout(783, 7)).toBe("top-icons");
        expect(tabbedPaneLayout(784, 7)).toBe("top");
        expect(tabbedPaneLayout(500, 4, 600)).toBe("top-icons");
    });

    it("keeps long tab labels from being clipped when a pane has room", () => {
        const long = [
            { label: "Skills" },
            { label: "Workspace instructions" },
            { label: "Agent memory" },
            { label: "Dreams" },
            { label: "Pollination" },
            { label: "Conversation history" },
        ];
        expect(labelsWidthOf(long)).toBeGreaterThan(labelsWidthOf([{ label: "Skills" }, { label: "Dreams" }]));
        expect(tabbedPaneLayout(1400, long.length, labelsWidthOf(long))).toBe("top");
        expect(tabbedPaneLayout(900, long.length, labelsWidthOf(long))).toBe("top-icons");
    });

    it("labels its panel with the selected tab", () => {
        render(() => (
            <TabbedPane
                items={[
                    { id: "a", label: "A" },
                    { id: "b", label: "B" },
                ]}
                value="b"
                onChange={() => {}}
                idPrefix="p"
                ariaLabel="Sections"
            >
                <p>content</p>
            </TabbedPane>
        ));
        const panel = screen.getByRole("tabpanel");
        expect(panel.id).toBe("p-panel");
        expect(panel.getAttribute("aria-labelledby")).toBe("p-tab-b");
        // Along the top at every width.
        expect(screen.getByRole("tablist").getAttribute("aria-orientation")).toBe("horizontal");
    });
});

describe("Field", () => {
    it("labels its control and describes it with the description and error", () => {
        render(() => (
            <Field label="Scrollback" description="Lines kept per terminal" error="Too large">
                <TextInput />
            </Field>
        ));
        const input = screen.getByLabelText("Scrollback");
        expect(input.tagName).toBe("INPUT");
        expect(input.getAttribute("aria-invalid")).toBe("true");
        const describedBy = input.getAttribute("aria-describedby")!.split(" ");
        const texts = describedBy.map((id) => document.getElementById(id)!.textContent);
        expect(texts).toEqual(["Lines kept per terminal", "Too large"]);
    });

    it("names a switch and a segmented control inside it", () => {
        render(() => (
            <>
                <Field label="Word wrap">
                    <Switch checked={false} onChange={() => {}} />
                </Field>
                <Field label="Scope">
                    <SegmentedControl
                        options={[
                            { value: "once", label: "Once" },
                            { value: "always", label: "Always" },
                        ]}
                        value="once"
                        onChange={() => {}}
                    />
                </Field>
            </>
        ));
        expect(screen.getByRole("switch", { name: "Word wrap" })).toBeTruthy();
        expect(screen.getByRole("radiogroup", { name: "Scope" })).toBeTruthy();
    });
});

describe("Switch", () => {
    it("toggles and reports its state as aria-checked", () => {
        const [on, setOn] = createSignal(false);
        render(() => <Switch ariaLabel="Enabled" checked={on()} onChange={setOn} />);
        const s = screen.getByRole("switch", { name: "Enabled" });
        expect(s.getAttribute("aria-checked")).toBe("false");
        fireEvent.click(s);
        expect(on()).toBe(true);
        expect(s.getAttribute("aria-checked")).toBe("true");
    });
});

describe("Select", () => {
    it("shows the current value and reports a change", () => {
        const onChange = vi.fn();
        render(() => (
            <Select
                ariaLabel="Theme"
                options={[
                    { value: "dark", label: "Dark" },
                    { value: "light", label: "Light" },
                ]}
                value="light"
                onChange={onChange}
            />
        ));
        const select = screen.getByRole("combobox", { name: "Theme" }) as HTMLSelectElement;
        expect(select.value).toBe("light");
        fireEvent.change(select, { target: { value: "dark" } });
        expect(onChange).toHaveBeenCalledWith("dark");
    });
});

describe("NumberInput", () => {
    it("commits after a pause in typing, only in range", () => {
        vi.useFakeTimers();
        const onChange = vi.fn();
        render(() => <NumberInput value={10} min={1} max={100} step={1} parse="int" onChange={onChange} />);
        const input = screen.getByRole("spinbutton") as HTMLInputElement;
        fireEvent.input(input, { target: { value: "50" } });
        vi.advanceTimersByTime(399);
        expect(onChange).not.toHaveBeenCalled();
        vi.advanceTimersByTime(1);
        expect(onChange).toHaveBeenCalledWith(50);
        fireEvent.input(input, { target: { value: "500" } });
        vi.advanceTimersByTime(400);
        expect(onChange).toHaveBeenCalledTimes(1);
    });

    it("flushes a pending commit on blur, once", () => {
        vi.useFakeTimers();
        const onChange = vi.fn();
        render(() => <NumberInput value={10} min={1} step={1} onChange={onChange} />);
        const input = screen.getByRole("spinbutton") as HTMLInputElement;
        fireEvent.input(input, { target: { value: "20" } });
        fireEvent.blur(input);
        expect(onChange).toHaveBeenCalledWith(20);
        vi.advanceTimersByTime(1000);
        fireEvent.blur(input);
        expect(onChange).toHaveBeenCalledTimes(1);
    });
});

// REPORT_FOCUS_ON_OPEN_AUDIT_2026_10_08.md: the attribute alone only works at
// page load.
describe("TextInput autofocus", () => {
    it("takes the caret when it is rendered, and still hands its ref out", async () => {
        let got: HTMLInputElement | undefined;
        render(() => <TextInput aria-label="Name" autofocus ref={(el) => (got = el)} />);
        await Promise.resolve();
        const input = screen.getByLabelText("Name");
        expect(document.activeElement).toBe(input);
        expect(got).toBe(input);
    });

    it("leaves the caret alone without it", async () => {
        render(() => <TextInput aria-label="Name" />);
        await Promise.resolve();
        expect(document.activeElement).not.toBe(screen.getByLabelText("Name"));
    });
});

describe('variant="plain"', () => {
    it("drops the kit look from a TextInput and keeps the Field wiring, autofocus and ref", async () => {
        let got: HTMLInputElement | undefined;
        render(() => (
            <Field label="Name" description="Shown in the list" error="Taken">
                <TextInput variant="plain" class="my-own" density="compact" autofocus ref={(el) => (got = el)} />
            </Field>
        ));
        await Promise.resolve();
        const input = screen.getByLabelText("Name");
        expect(input.classList.contains("ui-input")).toBe(false);
        expect(input.className).toBe("my-own");
        expect(input.getAttribute("aria-invalid")).toBe("true");
        expect(input.getAttribute("aria-describedby")!.split(" ")).toHaveLength(2);
        expect(document.activeElement).toBe(input);
        expect(got).toBe(input);
    });

    it("drops the kit look from a TextArea and keeps the Field wiring", () => {
        render(() => (
            <Field label="Notes" description="One per line">
                <TextArea variant="plain" mono class="my-area" />
            </Field>
        ));
        const area = screen.getByLabelText("Notes");
        expect(area.className).toBe("my-area");
        expect(area.getAttribute("aria-describedby")).toBeTruthy();
    });

    it("keeps the kit look without it", () => {
        render(() => <TextInput aria-label="Plain not set" density="compact" />);
        const input = screen.getByLabelText("Plain not set");
        expect(input.classList.contains("ui-input")).toBe(true);
        expect(input.classList.contains("ui-density-compact")).toBe(true);
    });
});

describe("a caller's own aria props", () => {
    it("replace the Field's aria-describedby and aria-invalid on a TextInput and a TextArea", () => {
        render(() => (
            <Field label="Why" description="Shown to the agent" error="Required">
                <TextArea aria-describedby="mine" aria-invalid={false} />
            </Field>
        ));
        const area = screen.getByLabelText("Why");
        expect(area.getAttribute("aria-describedby")).toBe("mine");
        expect(area.getAttribute("aria-invalid")).toBe("false");
    });
});

describe("TextArea", () => {
    it("is labelled and described by its Field, in the input's line style", () => {
        render(() => (
            <Field label="Notes" hint="One per line" error="Too long">
                <TextArea mono />
            </Field>
        ));
        const box = screen.getByLabelText("Notes");
        expect(box.tagName).toBe("TEXTAREA");
        expect(box.classList.contains("ui-input")).toBe(true);
        expect(box.classList.contains("ui-textarea--mono")).toBe(true);
        expect(box.getAttribute("aria-invalid")).toBe("true");
        const texts = box
            .getAttribute("aria-describedby")!
            .split(" ")
            .map((id) => document.getElementById(id)!.textContent);
        expect(texts).toEqual(["One per line", "Too long"]);
    });
});
