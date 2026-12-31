// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for NumberControl — see SPEC_SETTINGS_LIVE_COMMIT_AND_TERMINAL_APPLY_GAPS_2026_09_22.md
 * §2 for the bug this exists to fix: every hand-rolled `<input
 * type="number" onBlur={...}>` in the settings UI only committed on blur,
 * so a setting never took effect until the user clicked away from the
 * field — confirmed live, not assumed (that spec's §2 table).
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { KeyValueEditor, NumberControl, SliderControl } from "./settings-controls";

afterEach(() => cleanup());

describe("NumberControl", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("does not commit while still typing, within the debounce window", () => {
        const onChange = vi.fn();
        const { getByRole } = render(() => <NumberControl min={0.1} max={10} step={0.1} value={1} onChange={onChange} />);
        const input = getByRole("spinbutton") as HTMLInputElement;

        fireEvent.input(input, { target: { value: "7" } });
        vi.advanceTimersByTime(200); // less than the 400ms debounce

        expect(onChange).not.toHaveBeenCalled();
    });

    it("commits after the debounce window elapses with no further input", () => {
        const onChange = vi.fn();
        const { getByRole } = render(() => <NumberControl min={0.1} max={10} step={0.1} value={1} onChange={onChange} />);
        const input = getByRole("spinbutton") as HTMLInputElement;

        fireEvent.input(input, { target: { value: "7" } });
        vi.advanceTimersByTime(450); // past the 400ms debounce, comfortable margin

        expect(onChange).toHaveBeenCalledExactlyOnceWith(7);
    });

    it("restarts the debounce on each keystroke, committing only the final value", () => {
        const onChange = vi.fn();
        const { getByRole } = render(() => <NumberControl min={0.1} max={10} step={0.1} value={1} onChange={onChange} />);
        const input = getByRole("spinbutton") as HTMLInputElement;

        fireEvent.input(input, { target: { value: "7" } });
        vi.advanceTimersByTime(200);
        fireEvent.input(input, { target: { value: "7.5" } });
        vi.advanceTimersByTime(200); // 400ms since the first keystroke, but only 200ms since the second
        expect(onChange).not.toHaveBeenCalled();

        vi.advanceTimersByTime(250); // now past 400ms since the SECOND keystroke
        expect(onChange).toHaveBeenCalledExactlyOnceWith(7.5);
    });

    it("flushes immediately on blur instead of waiting out the debounce", () => {
        // The one case SliderControl's own debounce (this component's
        // template) doesn't need an equivalent for — a range input has no
        // "half-typed" state a user can tab away from mid-debounce.
        const onChange = vi.fn();
        const { getByRole } = render(() => <NumberControl min={0.1} max={10} step={0.1} value={1} onChange={onChange} />);
        const input = getByRole("spinbutton") as HTMLInputElement;

        fireEvent.input(input, { target: { value: "3" } });
        fireEvent.blur(input);

        expect(onChange).toHaveBeenCalledExactlyOnceWith(3);
    });

    it("blurring after the debounce already fired does not commit a second time", () => {
        const onChange = vi.fn();
        const { getByRole } = render(() => <NumberControl min={0.1} max={10} step={0.1} value={1} onChange={onChange} />);
        const input = getByRole("spinbutton") as HTMLInputElement;

        fireEvent.input(input, { target: { value: "3" } });
        vi.advanceTimersByTime(450);
        fireEvent.blur(input);

        expect(onChange).toHaveBeenCalledOnce();
    });

    it("silently ignores an out-of-range value, on both input and blur, same as every existing onBlur guard", () => {
        const onChange = vi.fn();
        const { getByRole } = render(() => <NumberControl min={0.1} max={10} step={0.1} value={1} onChange={onChange} />);
        const input = getByRole("spinbutton") as HTMLInputElement;

        fireEvent.input(input, { target: { value: "50" } }); // over max
        vi.advanceTimersByTime(450);
        fireEvent.blur(input);

        expect(onChange).not.toHaveBeenCalled();
    });

    it("silently ignores a non-numeric value", () => {
        const onChange = vi.fn();
        const { getByRole } = render(() => <NumberControl min={0.1} max={10} step={0.1} value={1} onChange={onChange} />);
        const input = getByRole("spinbutton") as HTMLInputElement;

        fireEvent.input(input, { target: { value: "abc" } });
        vi.advanceTimersByTime(450);

        expect(onChange).not.toHaveBeenCalled();
    });

    it("treats an absent max as unbounded above", () => {
        const onChange = vi.fn();
        const { getByRole } = render(() => <NumberControl min={1} step={1} value={5} onChange={onChange} />);
        const input = getByRole("spinbutton") as HTMLInputElement;

        fireEvent.input(input, { target: { value: "999999" } });
        vi.advanceTimersByTime(450);

        expect(onChange).toHaveBeenCalledExactlyOnceWith(999999);
    });

    it('parse="int" truncates a fractional value, matching every existing parseInt site', () => {
        const onChange = vi.fn();
        const { getByRole } = render(() => (
            <NumberControl min={1000} max={100000} step={1000} parse="int" value={10000} onChange={onChange} />
        ));
        const input = getByRole("spinbutton") as HTMLInputElement;

        fireEvent.input(input, { target: { value: "4200.9" } });
        vi.advanceTimersByTime(450);

        expect(onChange).toHaveBeenCalledExactlyOnceWith(4200);
    });

    it("defaults to float parsing when parse is omitted", () => {
        const onChange = vi.fn();
        const { getByRole } = render(() => <NumberControl min={0} step={0.1} value={1} onChange={onChange} />);
        const input = getByRole("spinbutton") as HTMLInputElement;

        fireEvent.input(input, { target: { value: "2.7" } });
        vi.advanceTimersByTime(450);

        expect(onChange).toHaveBeenCalledExactlyOnceWith(2.7);
    });

    it("renders the initial value prop", () => {
        const { getByRole } = render(() => <NumberControl min={0} step={1} value={5} onChange={vi.fn()} />);
        expect((getByRole("spinbutton") as HTMLInputElement).value).toBe("5");
    });

    it("reflects an externally-changed value prop, mirroring SliderControl's own local-signal sync", () => {
        // Wraps NumberControl in a component holding the value in a real
        // Solid signal, so updating it exercises the SAME reactive path a
        // real settings row does (`value={(s()[...] as number) ?? default}`
        // re-rendering when settingsAtom changes) rather than a synthetic
        // prop mutation SolidJS wouldn't otherwise observe.
        const [value, setValue] = createSignal(5);
        const { getByRole } = render(() => <NumberControl min={0} step={1} value={value()} onChange={vi.fn()} />);
        const input = getByRole("spinbutton") as HTMLInputElement;
        expect(input.value).toBe("5");

        setValue(9);
        expect(input.value).toBe("9");
    });
});

describe("KeyValueEditor", () => {
    const deferred = <T,>() => {
        let resolve!: (value: T) => void;
        let reject!: (reason?: unknown) => void;
        const promise = new Promise<T>((res, rej) => {
            resolve = res;
            reject = rej;
        });
        return { promise, resolve, reject };
    };
    const flushPromises = async () => {
        await Promise.resolve();
        await Promise.resolve();
    };

    it("builds a removal from the working copy so an unsaved edit is not undone", () => {
        const onChange = vi.fn();
        const { getByLabelText, getByRole } = render(() => (
            <KeyValueEditor value={{ FOO: "old", BAR: "x" }} onChange={onChange} />
        ));
        const foo = getByLabelText("Value of FOO") as HTMLInputElement;
        fireEvent.input(foo, { target: { value: "new" } });
        fireEvent.blur(foo);
        expect(onChange).toHaveBeenLastCalledWith({ FOO: "new", BAR: "x" });

        fireEvent.click(getByRole("button", { name: "Remove BAR" }));
        expect(onChange).toHaveBeenLastCalledWith({ FOO: "new" });
    });

    it("shows and saves stored values for names that Object.prototype also has", () => {
        const onChange = vi.fn();
        const value = Object.fromEntries([
            ["constructor", "saved-constructor"],
            ["toString", "saved-to-string"],
            ["__proto__", "saved-proto"],
        ]);
        const { getByLabelText } = render(() => <KeyValueEditor value={value} onChange={onChange} />);
        for (const [key, saved] of Object.entries(value)) {
            expect((getByLabelText(`Value of ${key}`) as HTMLInputElement).value, key).toBe(saved);
        }
        fireEvent.blur(getByLabelText("Value of constructor"));
        expect(onChange).toHaveBeenLastCalledWith({
            constructor: "saved-constructor",
            toString: "saved-to-string",
            ["__proto__"]: "saved-proto",
        });
    });

    it("does not let srv's update wipe what the person is typing, and keeps the new server keys", () => {
        const onChange = vi.fn();
        const [value, setValue] = createSignal<Record<string, string>>({ FOO: "old", BAR: "x" });
        const { getByLabelText } = render(() => <KeyValueEditor value={value()} onChange={onChange} />);
        const foo = getByLabelText("Value of FOO") as HTMLInputElement;
        fireEvent.input(foo, { target: { value: "typed" } });

        setValue({ FOO: "server-value", BAR: "x", BAZ: "new" });
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("typed");
        expect((getByLabelText("Value of BAZ") as HTMLInputElement).value).toBe("new");

        fireEvent.blur(foo);
        expect(onChange).toHaveBeenLastCalledWith({ FOO: "typed", BAR: "x", BAZ: "new" });
    });

    it("keeps a new variable being typed through srv's update and adds from the working copy", () => {
        const onChange = vi.fn();
        const [value, setValue] = createSignal<Record<string, string>>({ FOO: "old" });
        const { getByLabelText, getByRole } = render(() => <KeyValueEditor value={value()} onChange={onChange} />);
        const name = getByLabelText("New variable name") as HTMLInputElement;
        const val = getByLabelText("New variable value") as HTMLInputElement;
        fireEvent.input(name, { target: { value: "NEW" } });
        fireEvent.input(val, { target: { value: "1" } });
        fireEvent.input(getByLabelText("Value of FOO"), { target: { value: "typed" } });

        setValue({ FOO: "server", BAR: "x" });
        expect(name.value).toBe("NEW");
        expect(val.value).toBe("1");
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("typed");

        fireEvent.blur(getByLabelText("Value of FOO"));
        fireEvent.click(getByRole("button", { name: "Add environment variable" }));
        expect(onChange).toHaveBeenLastCalledWith({ FOO: "typed", BAR: "x", NEW: "1" });
    });

    it("drops a failed write and shows srv's value on the next update", async () => {
        const write = deferred<boolean>();
        const onChange = vi.fn(() => write.promise);
        const [value, setValue] = createSignal<Record<string, string>>({ FOO: "old", BAR: "x" });
        const { getByLabelText } = render(() => <KeyValueEditor value={value()} onChange={onChange} />);
        const foo = getByLabelText("Value of FOO") as HTMLInputElement;
        fireEvent.input(foo, { target: { value: "new" } });
        fireEvent.blur(foo);
        expect(foo.value).toBe("new");

        write.resolve(false);
        await flushPromises();
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("old");
        setValue({ FOO: "server", BAR: "x" });
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("server");
    });

    it("brings a variable back when its removal fails", async () => {
        const write = deferred<boolean>();
        const onChange = vi.fn(() => write.promise);
        const { getByLabelText, getByRole, queryByLabelText } = render(() => (
            <KeyValueEditor value={{ FOO: "old", BAR: "x" }} onChange={onChange} />
        ));
        fireEvent.click(getByRole("button", { name: "Remove BAR" }));
        expect(queryByLabelText("Value of BAR")).toBeNull();

        write.resolve(false);
        await flushPromises();
        expect((getByLabelText("Value of BAR") as HTMLInputElement).value).toBe("x");
    });

    it("shows another value for the same key after our write succeeded", async () => {
        const write = deferred<boolean>();
        const onChange = vi.fn(() => write.promise);
        const [value, setValue] = createSignal<Record<string, string>>({ FOO: "old" });
        const { getByLabelText } = render(() => <KeyValueEditor value={value()} onChange={onChange} />);
        const foo = getByLabelText("Value of FOO") as HTMLInputElement;
        fireEvent.input(foo, { target: { value: "ours" } });
        fireEvent.blur(foo);

        write.resolve(true);
        await flushPromises();
        setValue({ FOO: "theirs" });
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("theirs");
    });

    it("keeps a field being typed when a write for another variable fails", async () => {
        const write = deferred<boolean>();
        const onChange = vi.fn(() => write.promise);
        const { getByLabelText } = render(() => (
            <KeyValueEditor value={{ FOO: "old", BAR: "x" }} onChange={onChange} />
        ));
        const bar = getByLabelText("Value of BAR") as HTMLInputElement;
        fireEvent.input(bar, { target: { value: "changed" } });
        fireEvent.blur(bar);
        const foo = getByLabelText("Value of FOO") as HTMLInputElement;
        fireEvent.input(foo, { target: { value: "typing" } });

        write.resolve(false);
        await flushPromises();
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("typing");
        expect((getByLabelText("Value of BAR") as HTMLInputElement).value).toBe("x");
    });

    it("keeps a newer edit while an older write settles", async () => {
        const first = deferred<boolean>();
        const second = deferred<boolean>();
        const onChange = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
        const { getByLabelText } = render(() => (
            <KeyValueEditor value={{ FOO: "old" }} onChange={onChange} />
        ));
        const foo = getByLabelText("Value of FOO") as HTMLInputElement;
        fireEvent.input(foo, { target: { value: "one" } });
        fireEvent.blur(foo);
        fireEvent.input(foo, { target: { value: "two" } });
        fireEvent.blur(foo);

        first.resolve(true);
        await flushPromises();
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("two");
        second.resolve(true);
        await flushPromises();
    });

    it("keeps a succeeded edit when Remove is clicked before the broadcast arrives", async () => {
        const write = deferred<boolean>();
        const onChange = vi.fn(() => write.promise);
        const { getByLabelText, getByRole } = render(() => (
            <KeyValueEditor value={{ FOO: "old", BAR: "x" }} onChange={onChange} />
        ));
        const foo = getByLabelText("Value of FOO") as HTMLInputElement;
        fireEvent.input(foo, { target: { value: "new" } });
        fireEvent.blur(foo);

        write.resolve(true);
        await flushPromises();
        fireEvent.click(getByRole("button", { name: "Remove BAR" }));
        expect(onChange).toHaveBeenLastCalledWith({ FOO: "new" });
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("new");
    });

    it("ends as the person left it when a value is changed back while the first write is open", async () => {
        const first = deferred<boolean>();
        const second = deferred<boolean>();
        const onChange = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
        const { getByLabelText } = render(() => (
            <KeyValueEditor value={{ FOO: "old", BAR: "x" }} onChange={onChange} />
        ));
        const foo = getByLabelText("Value of FOO") as HTMLInputElement;
        fireEvent.input(foo, { target: { value: "one" } });
        fireEvent.blur(foo);
        fireEvent.input(foo, { target: { value: "old" } });
        fireEvent.blur(foo);
        expect(onChange).toHaveBeenLastCalledWith({ FOO: "old", BAR: "x" });

        first.resolve(true);
        await flushPromises();
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("old");
        second.resolve(true);
        await flushPromises();
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("old");
    });

    it("keeps a newer edit when an older write's broadcast arrives, and ignores the second echo", () => {
        const first = deferred<boolean>();
        const second = deferred<boolean>();
        const onChange = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
        const [value, setValue] = createSignal<Record<string, string>>({ FOO: "old", BAR: "x" });
        const { getByLabelText, getByRole, queryByLabelText } = render(() => (
            <KeyValueEditor value={value()} onChange={onChange} />
        ));
        const foo = getByLabelText("Value of FOO") as HTMLInputElement;
        fireEvent.input(foo, { target: { value: "one" } });
        fireEvent.blur(foo);
        fireEvent.click(getByRole("button", { name: "Remove BAR" }));
        expect(queryByLabelText("Value of BAR")).toBeNull();

        setValue({ FOO: "one", BAR: "x" });
        expect(queryByLabelText("Value of BAR")).toBeNull();
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("one");

        const fooAgain = getByLabelText("Value of FOO") as HTMLInputElement;
        fireEvent.input(fooAgain, { target: { value: "three" } });
        fireEvent.blur(fooAgain);
        expect(onChange).toHaveBeenLastCalledWith({ FOO: "three" });
        setValue({ FOO: "one" });
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("three");
        expect(queryByLabelText("Value of BAR")).toBeNull();
    });

    it("shows a value from elsewhere that matches neither pending write", () => {
        const first = deferred<boolean>();
        const second = deferred<boolean>();
        const onChange = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
        const [value, setValue] = createSignal<Record<string, string>>({ FOO: "old", BAR: "x" });
        const { getByLabelText, getByRole } = render(() => (
            <KeyValueEditor value={value()} onChange={onChange} />
        ));
        const foo = getByLabelText("Value of FOO") as HTMLInputElement;
        fireEvent.input(foo, { target: { value: "one" } });
        fireEvent.blur(foo);
        fireEvent.click(getByRole("button", { name: "Remove BAR" }));

        setValue({ FOO: "elsewhere", BAR: "y" });
        expect((getByLabelText("Value of FOO") as HTMLInputElement).value).toBe("elsewhere");
        expect((getByLabelText("Value of BAR") as HTMLInputElement).value).toBe("y");
    });
});

describe("SliderControl while it is being moved", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("keeps the thumb when an earlier write comes back late, then follows the saved value again", () => {
        const [value, setValue] = createSignal(0);
        const { container } = render(() => <SliderControl min={0} max={10} step={1} value={value()} onChange={vi.fn()} />);
        const input = container.querySelector("input") as HTMLInputElement;

        fireEvent.input(input, { target: { value: "1" } });
        vi.advanceTimersByTime(200);
        fireEvent.input(input, { target: { value: "2" } });
        setValue(1); // the first write, coming back
        expect(input.value).toBe("2");

        vi.advanceTimersByTime(200);
        setValue(2);
        vi.advanceTimersByTime(1100);
        setValue(7); // changed from somewhere else
        expect(input.value).toBe("7");
    });
});

describe("SliderControl with stops", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("moves over the stops and writes the value there, not the thumb's position", () => {
        const onChange = vi.fn();
        const { container } = render(() => <SliderControl stops={[0.5, 0.9, 0.94, 0.96, 1]} value={0.95} format={(v) => `${Math.round(v * 100)}%`} onChange={onChange} />);
        const input = container.querySelector("input")!;
        // A saved value between two stops keeps its number; halfway, the thumb takes the higher one, as the menu's
        // tick does.
        expect(input.value).toBe("3");
        expect(container.textContent).toBe("95%");
        expect(input.getAttribute("aria-valuetext")).toBe("95%");
        fireEvent.input(input, { target: { value: "1" } });
        vi.advanceTimersByTime(200);
        expect(onChange).toHaveBeenCalledWith(0.9);
    });
});
