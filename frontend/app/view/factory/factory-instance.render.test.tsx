// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Factory pane follows its own width, also when its element appears after the pane mounts. */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, Show } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { useFactoryNarrow } from "./factory-instance";

afterEach(() => cleanup());

describe("the narrow-width observer", () => {
    function NarrowHarness() {
        const [el, setEl] = createSignal<HTMLDivElement>();
        const [show, setShow] = createSignal(false);
        const [narrow, setNarrow] = createSignal(false);
        useFactoryNarrow(el, setNarrow);
        return (
            <>
                <Show when={show()}>
                    <div data-testid="pane" ref={(d) => setEl(d)} />
                </Show>
                <output>{narrow() ? "narrow" : "wide"}</output>
                <button onClick={() => setShow(true)}>show</button>
            </>
        );
    }

    it("attaches when the container element appears after mount, and follows its width", async () => {
        class FakeResizeObserver {
            static instances: FakeResizeObserver[] = [];
            el: HTMLDivElement | undefined;
            disconnected = false;
            constructor(
                private cb: (entries: Array<{ contentRect: { width: number } }>) => void,
            ) {
                FakeResizeObserver.instances.push(this);
            }
            observe(el: HTMLDivElement) {
                this.el = el;
            }
            disconnect() {
                this.disconnected = true;
            }
            fire(width: number) {
                this.cb([{ contentRect: { width } }]);
            }
        }
        vi.stubGlobal("ResizeObserver", FakeResizeObserver);
        try {
            const view = render(() => <NarrowHarness />);
            // No element yet: nothing to observe, and no observer burning a one-shot read.
            expect(FakeResizeObserver.instances).toHaveLength(0);
            // The pane renders late (tab switch, reopen): the observer must attach now.
            fireEvent.click(view.getByText("show"));
            await Promise.resolve();
            expect(FakeResizeObserver.instances).toHaveLength(1);
            const observer = FakeResizeObserver.instances[0];
            expect(observer.el).toBe(view.getByTestId("pane"));
            observer.fire(600);
            expect(view.container.querySelector("output")?.textContent).toBe("narrow");
            observer.fire(900);
            expect(view.container.querySelector("output")?.textContent).toBe("wide");
            cleanup();
            expect(observer.disconnected).toBe(true);
        } finally {
            vi.unstubAllGlobals();
        }
    });
});
