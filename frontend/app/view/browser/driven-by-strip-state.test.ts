// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

import { createRoot, createSignal } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    pauseAllState: { paused: false, since_ms: null as number | null, by: null as string | null },
    setAgentBrowsingPaused: vi.fn(async (_p: boolean) => {}),
}));

vi.mock("@/app/store/browser-pause-all", () => ({
    browserPauseAll: () => h.pauseAllState,
    setAgentBrowsingPaused: (p: boolean) => h.setAgentBrowsingPaused(p),
}));

import { createDrivenBy } from "./driven-by-strip-state";
import type { BrowserViewModel } from "./browser-model";

class MockResizeObserver {
    static instances: MockResizeObserver[] = [];
    callback: ResizeObserverCallback;
    observed: Element[] = [];
    disconnected = false;

    constructor(cb: ResizeObserverCallback) {
        this.callback = cb;
        MockResizeObserver.instances.push(this);
    }
    observe(target: Element) {
        this.observed.push(target);
    }
    unobserve(target: Element) {
        this.observed = this.observed.filter((el) => el !== target);
    }
    disconnect() {
        this.disconnected = true;
    }
    trigger(entries: Array<{ contentRect: { width: number } }>) {
        this.callback(entries as unknown as ResizeObserverEntry[], this as unknown as ResizeObserver);
    }
}

globalThis.ResizeObserver = MockResizeObserver as unknown as typeof ResizeObserver;

function flush(): Promise<void> {
    return new Promise((r) => setTimeout(r, 0));
}

function makeFakeModel(initial: {
    driverAgent?: string;
    origins?: string[];
    paused?: boolean;
} = {}) {
    const [driverAgent, setDriverAgent] = createSignal(initial.driverAgent ?? "agent-test");
    const [origins, setOrigins] = createSignal<string[]>(initial.origins ?? ["https://example.com"]);
    const [paused, setPaused] = createSignal(initial.paused ?? false);

    const calls = {
        setBypass: vi.fn(async (_on: boolean, _minutes?: number, _grant?: any) => {}),
        setPaused: vi.fn(async (_p: boolean) => {}),
        takeOver: vi.fn(async () => {}),
    };

    const model: BrowserViewModel = {
        driverAgentAtom: driverAgent,
        bypassOriginsPreview: origins,
        pausedAtom: paused,
        setBypass: calls.setBypass,
        setPaused: calls.setPaused,
        takeOver: calls.takeOver,
    } as unknown as BrowserViewModel;

    return {
        model,
        calls,
        setDriverAgent,
        setOrigins,
        setPaused,
    };
}

describe("driven-by-strip-state", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        MockResizeObserver.instances = [];
        h.pauseAllState.paused = false;
        h.pauseAllState.by = null;
    });

    describe("createBypassControl (Auto-approve)", () => {
        it("starts duration at 60 minutes", () => {
            createRoot((dispose) => {
                const fake = makeFakeModel();
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });
                expect(state.minutes()).toBe(60);
                dispose();
            });
        });

        it("captures snapshot on confirming open and grants exact snapshot and chosen minutes", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ driverAgent: "Naki", origins: ["https://site1.com", "https://site2.com"] });
                const state = createDrivenBy({ model: fake.model, agent: "Naki" });

                expect(state.confirming()).toBe(false);
                expect(state.sites()).toEqual(["https://site1.com", "https://site2.com"]);

                state.setConfirming(true);
                expect(state.confirming()).toBe(true);
                expect(state.sites()).toEqual(["https://site1.com", "https://site2.com"]);

                state.setMinutes(45);
                expect(state.minutes()).toBe(45);

                const clickEvent = new MouseEvent("click", { detail: 1 });
                state.turnOn(clickEvent);

                expect(fake.calls.setBypass).toHaveBeenCalledWith(true, 45, {
                    agent: "Naki",
                    origins: ["https://site1.com", "https://site2.com"],
                });

                await flush();
                expect(state.confirming()).toBe(false);
                expect(state.busy()).toBe(false);
                expect(state.error()).toBeUndefined();
                dispose();
            });
        });

        it("ignores turnOn when confirmation is not open (shown is undefined)", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                expect(state.confirming()).toBe(false);
                const clickEvent = new MouseEvent("click", { detail: 1 });
                state.turnOn(clickEvent);

                expect(fake.calls.setBypass).not.toHaveBeenCalled();
                expect(state.busy()).toBe(false);
                dispose();
            });
        });

        it("ignores turnOn when event detail is 0 (keyboard/synthetic press)", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.setConfirming(true);
                const keyEvent = new MouseEvent("click", { detail: 0 });
                state.turnOn(keyEvent);

                expect(fake.calls.setBypass).not.toHaveBeenCalled();
                expect(state.confirming()).toBe(true);
                dispose();
            });
        });

        it("ignores turnOn when busy", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                let resolveSetBypass!: () => void;
                fake.calls.setBypass.mockReturnValue(new Promise<void>((r) => (resolveSetBypass = r)));

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });
                state.setConfirming(true);

                state.turnOn(new MouseEvent("click", { detail: 1 }));
                expect(state.busy()).toBe(true);
                expect(fake.calls.setBypass).toHaveBeenCalledTimes(1);

                state.turnOn(new MouseEvent("click", { detail: 1 }));
                expect(fake.calls.setBypass).toHaveBeenCalledTimes(1);

                resolveSetBypass();
                await flush();
                expect(state.busy()).toBe(false);
                dispose();
            });
        });

        it("leaves confirmation open and displays error on turnOn failure", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                fake.calls.setBypass.mockRejectedValue(new Error("RPC refused"));

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });
                state.setConfirming(true);

                state.turnOn(new MouseEvent("click", { detail: 1 }));
                await flush();

                expect(state.confirming()).toBe(true);
                expect(state.busy()).toBe(false);
                expect(state.error()).toBe("RPC refused");
                dispose();
            });
        });

        it("clears old error at once on second turnOn attempt before second answer arrives", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                fake.calls.setBypass.mockRejectedValueOnce(new Error("first failure"));

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });
                state.setConfirming(true);

                state.turnOn(new MouseEvent("click", { detail: 1 }));
                await flush();
                expect(state.error()).toBe("first failure");

                let resolveSecond!: () => void;
                fake.calls.setBypass.mockReturnValueOnce(new Promise<void>((r) => (resolveSecond = r)));

                // Press again: error must be cleared immediately, before second promise settles
                state.turnOn(new MouseEvent("click", { detail: 1 }));
                expect(state.error()).toBeUndefined();
                expect(state.busy()).toBe(true);

                resolveSecond();
                await flush();
                expect(state.busy()).toBe(false);
                dispose();
            });
        });

        it("closes confirmation if sites array length changes while open", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ origins: ["https://a.com", "https://b.com"] });
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.setConfirming(true);
                expect(state.confirming()).toBe(true);

                fake.setOrigins(["https://a.com", "https://b.com", "https://c.com"]);
                await flush();

                expect(state.confirming()).toBe(false);
                dispose();
            });
        });

        it("closes confirmation if sites array gets shorter while open", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ origins: ["https://a.com", "https://b.com"] });
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.setConfirming(true);
                expect(state.confirming()).toBe(true);

                // Two sites, then only the first (gets shorter)
                fake.setOrigins(["https://a.com"]);
                await flush();

                expect(state.confirming()).toBe(false);
                dispose();
            });
        });

        it("closes confirmation if sites array content or ordering changes while open", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ origins: ["https://a.com", "https://b.com"] });
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.setConfirming(true);
                expect(state.confirming()).toBe(true);

                // Same length, different ordering
                fake.setOrigins(["https://b.com", "https://a.com"]);
                await flush();

                expect(state.confirming()).toBe(false);
                dispose();
            });
        });

        it("closes confirmation if driving agent changes while open", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ driverAgent: "AgentA" });
                const state = createDrivenBy({ model: fake.model, agent: "AgentA" });

                state.setConfirming(true);
                expect(state.confirming()).toBe(true);

                fake.setDriverAgent("AgentB");
                await flush();

                expect(state.confirming()).toBe(false);
                dispose();
            });
        });

        it("keeps confirmation open when sites and agent remain unchanged", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ driverAgent: "AgentA", origins: ["https://a.com"] });
                const state = createDrivenBy({ model: fake.model, agent: "AgentA" });

                state.setConfirming(true);
                expect(state.confirming()).toBe(true);

                // Re-setting to same origins
                fake.setOrigins(["https://a.com"]);
                await flush();

                expect(state.confirming()).toBe(true);
                dispose();
            });
        });

        it("calls setBypass(false) on end() and sets error if it rejects", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                fake.calls.setBypass.mockRejectedValue(new Error("srv down"));

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.end();
                await flush();

                expect(fake.calls.setBypass).toHaveBeenCalledWith(false);
                expect(state.error()).toBe("Couldn't stop auto-approve: srv down");
                dispose();
            });
        });

        it("clears old error at once on second end attempt before second answer arrives", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                fake.calls.setBypass.mockRejectedValueOnce(new Error("first stop failure"));

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.end();
                await flush();
                expect(state.error()).toBe("Couldn't stop auto-approve: first stop failure");

                let resolveSecond!: () => void;
                fake.calls.setBypass.mockReturnValueOnce(new Promise<void>((r) => (resolveSecond = r)));

                // Call end() again: error must be cleared immediately
                state.end();
                expect(state.error()).toBeUndefined();

                resolveSecond();
                await flush();
                expect(state.error()).toBeUndefined();
                dispose();
            });
        });
    });

    describe("createPauseControl (Pause, Resume, Take over)", () => {
        it("allows Pause on any press including detail 0 (keyboard/synthetic)", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ paused: false });
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                const keyPress = new MouseEvent("click", { detail: 0 });
                state.togglePause(keyPress);

                expect(fake.calls.setPaused).toHaveBeenCalledWith(true);
                dispose();
            });
        });

        it("blocks Resume on detail 0 press (keyboard/synthetic)", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ paused: true });
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                const keyPress = new MouseEvent("click", { detail: 0 });
                state.togglePause(keyPress);

                expect(fake.calls.setPaused).not.toHaveBeenCalled();
                expect(h.setAgentBrowsingPaused).not.toHaveBeenCalled();
                dispose();
            });
        });

        it("resumes this pane on pointer click when paused and everyPane is false", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ paused: true });
                h.pauseAllState.paused = false;

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                const click = new MouseEvent("click", { detail: 1 });
                state.togglePause(click);

                expect(fake.calls.setPaused).toHaveBeenCalledWith(false);
                expect(h.setAgentBrowsingPaused).not.toHaveBeenCalled();
                dispose();
            });
        });

        it("resumes everyPane on pointer click when paused and everyPane is true without calling model.setPaused", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ paused: true });
                h.pauseAllState.paused = true;

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });
                expect(state.everyPane()).toBe(true);

                const click = new MouseEvent("click", { detail: 1 });
                state.togglePause(click);

                expect(h.setAgentBrowsingPaused).toHaveBeenCalledWith(false);
                expect(fake.calls.setPaused).not.toHaveBeenCalled();
                dispose();
            });
        });

        it("calls model.setPaused(true) and never setAgentBrowsingPaused when pausing while Pause all is on", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ paused: false });
                h.pauseAllState.paused = true;

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.togglePause(new MouseEvent("click", { detail: 1 }));

                expect(fake.calls.setPaused).toHaveBeenCalledWith(true);
                expect(h.setAgentBrowsingPaused).not.toHaveBeenCalled();
                dispose();
            });
        });

        it("records pauseError on pause failure and clears it on next attempt", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ paused: false });
                fake.calls.setPaused.mockRejectedValue(new Error("pause failed"));

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.togglePause(new MouseEvent("click", { detail: 1 }));
                await flush();

                expect(state.pauseError()).toBe("Couldn't pause: pause failed");

                // Next attempt clears pauseError
                fake.calls.setPaused.mockResolvedValue();
                state.togglePause(new MouseEvent("click", { detail: 1 }));
                expect(state.pauseError()).toBeUndefined();
                dispose();
            });
        });

        it("records pauseError on resume failure and clears it on next attempt", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ paused: true });
                fake.calls.setPaused.mockRejectedValue(new Error("resume failed"));

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.togglePause(new MouseEvent("click", { detail: 1 }));
                await flush();

                expect(state.pauseError()).toBe("Couldn't resume: resume failed");

                // Next attempt clears pauseError
                fake.calls.setPaused.mockResolvedValue();
                state.togglePause(new MouseEvent("click", { detail: 1 }));
                expect(state.pauseError()).toBeUndefined();
                dispose();
            });
        });

        it("names what was pressed (pause) even if pausedAtom changes to true before failure settles", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ paused: false });
                let rejectPause!: (err: unknown) => void;
                fake.calls.setPaused.mockReturnValue(new Promise<void>((_, rej) => (rejectPause = rej)));

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.togglePause(new MouseEvent("click", { detail: 1 }));

                // Paused state flips to true while call is pending
                fake.setPaused(true);

                // Now the call fails
                rejectPause(new Error("network error"));
                await flush();

                expect(state.pauseError()).toBe("Couldn't pause: network error");
                dispose();
            });
        });

        it("names what was pressed (resume) even if pausedAtom changes to false before failure settles", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel({ paused: true });
                let rejectResume!: (err: unknown) => void;
                fake.calls.setPaused.mockReturnValue(new Promise<void>((_, rej) => (rejectResume = rej)));

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.togglePause(new MouseEvent("click", { detail: 1 }));

                // Paused state flips to false while call is pending
                fake.setPaused(false);

                // Now the call fails
                rejectResume(new Error("network error"));
                await flush();

                expect(state.pauseError()).toBe("Couldn't resume: network error");
                dispose();
            });
        });

        it("calls takeOver, records error on failure, and clears on next call", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                fake.calls.takeOver.mockRejectedValue(new Error("takeOver rejected"));

                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                state.takeOver();
                await flush();

                expect(fake.calls.takeOver).toHaveBeenCalled();
                expect(state.pauseError()).toBe("Couldn't take over: takeOver rejected");

                fake.calls.takeOver.mockResolvedValue();
                state.takeOver();
                expect(state.pauseError()).toBeUndefined();
                dispose();
            });
        });
    });

    describe("createStripWidth (ResizeObserver & narrow strip)", () => {
        it("sets narrow true when width < 640 and false when width >= 640", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                const el = document.createElement("div");
                state.watch(el);

                expect(MockResizeObserver.instances.length).toBe(1);
                const observer = MockResizeObserver.instances[0];
                expect(observer.observed).toContain(el);

                // Width 639px -> narrow is true (< 640)
                observer.trigger([{ contentRect: { width: 639 } }]);
                expect(state.narrow()).toBe(true);

                // Width 640px -> narrow is false (>= 640)
                observer.trigger([{ contentRect: { width: 640 } }]);
                expect(state.narrow()).toBe(false);

                // Width 800px -> narrow is false
                observer.trigger([{ contentRect: { width: 800 } }]);
                expect(state.narrow()).toBe(false);
                dispose();
            });
        });

        it("ignores width 0 to preserve previous state (e.g. hidden tab)", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                const el = document.createElement("div");
                state.watch(el);
                const observer = MockResizeObserver.instances[0];

                // Set narrow to true first
                observer.trigger([{ contentRect: { width: 500 } }]);
                expect(state.narrow()).toBe(true);

                // Width 0 should be ignored and keep narrow === true
                observer.trigger([{ contentRect: { width: 0 } }]);
                expect(state.narrow()).toBe(true);

                // Set narrow to false
                observer.trigger([{ contentRect: { width: 700 } }]);
                expect(state.narrow()).toBe(false);

                // Width 0 should be ignored and keep narrow === false
                observer.trigger([{ contentRect: { width: 0 } }]);
                expect(state.narrow()).toBe(false);
                dispose();
            });
        });

        it("uses the last entry in ResizeObserver entries array", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                const el = document.createElement("div");
                state.watch(el);
                const observer = MockResizeObserver.instances[0];

                // First entry < 640, last entry >= 640
                observer.trigger([
                    { contentRect: { width: 300 } },
                    { contentRect: { width: 750 } },
                ]);
                expect(state.narrow()).toBe(false);

                // First entry >= 640, last entry < 640
                observer.trigger([
                    { contentRect: { width: 750 } },
                    { contentRect: { width: 300 } },
                ]);
                expect(state.narrow()).toBe(true);
                dispose();
            });
        });

        it("falls back to el.clientWidth when entries has no contentRect width", async () => {
            await createRoot(async (dispose) => {
                const fake = makeFakeModel();
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                const el = document.createElement("div");
                Object.defineProperty(el, "clientWidth", { value: 500, configurable: true });
                state.watch(el);
                const observer = MockResizeObserver.instances[0];

                // Empty entries array falls back to el.clientWidth (500 < 640 -> narrow is true)
                observer.trigger([]);
                expect(state.narrow()).toBe(true);

                Object.defineProperty(el, "clientWidth", { value: 750, configurable: true });
                observer.trigger([]);
                expect(state.narrow()).toBe(false);
                dispose();
            });
        });

        it("returns safely from watch when ResizeObserver is undefined", async () => {
            const originalRO = globalThis.ResizeObserver;
            try {
                delete (globalThis as any).ResizeObserver;

                await createRoot(async (dispose) => {
                    const fake = makeFakeModel();
                    const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                    const el = document.createElement("div");
                    expect(() => state.watch(el)).not.toThrow();
                    expect(state.narrow()).toBe(false);
                    dispose();
                });
            } finally {
                globalThis.ResizeObserver = originalRO;
            }
        });

        it("disconnects ResizeObserver on cleanup", async () => {
            let observerInstance!: MockResizeObserver;
            const fake = makeFakeModel();

            createRoot((dispose) => {
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });
                const el = document.createElement("div");
                state.watch(el);
                observerInstance = MockResizeObserver.instances[0];
                expect(observerInstance.disconnected).toBe(false);

                dispose();
            });

            expect(observerInstance.disconnected).toBe(true);
        });
    });

    describe("showLog toggle", () => {
        it("toggles showLog signal", () => {
            createRoot((dispose) => {
                const fake = makeFakeModel();
                const state = createDrivenBy({ model: fake.model, agent: "agent-test" });

                expect(state.showLog()).toBe(false);
                state.setShowLog(true);
                expect(state.showLog()).toBe(true);
                dispose();
            });
        });
    });
});
