// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The shared screen-watcher pieces that need a real process: reading a helper's output to its last line, and what it reports when it
// ends or cannot start. The watcher's waiting logic is tested through each driver with a stand-in helper (windows.test.mjs, macos.test.mjs).

import { describe, expect, it } from "vitest";
import { createWatcher, startLineHelper } from "./watcher.mjs";

/** Runs `node -e script` as a helper and resolves with every line it reported, the `exit` event last. */
function lines(script) {
    return new Promise((resolve) => {
        const helper = startLineHelper(process.execPath, ["-e", script]);
        const got = [];
        helper.onLine((line) => {
            got.push(JSON.parse(line.startsWith("{") ? line : JSON.stringify({ event: "raw", line })));
            if (got.at(-1).event === "exit") resolve(got);
        });
    });
}

describe("startLineHelper", () => {
    it("reports every line the helper printed before it reports that the helper ended, however fast the helper ends", async () => {
        const script = `for (let i = 1; i <= 50; i++) console.log(JSON.stringify({ event: "e" + i, t: i })); console.log(JSON.stringify({ event: "echo", t: 99 }));`;
        for (let round = 0; round < 5; round++) {
            const got = await lines(script);
            expect(got.map((e) => e.event)).toEqual([...Array.from({ length: 50 }, (_, i) => `e${i + 1}`), "echo", "exit"]);
        }
    });

    it("reads a last line that has no newline", async () => {
        const got = await lines(`process.stdout.write(JSON.stringify({ event: "echo", t: 7 }));`);
        expect(got.map((e) => e.event)).toEqual(["echo", "exit"]);
        expect(got[0].t).toBe(7);
    });

    it("says what the helper wrote on standard error when it ends, once", async () => {
        const got = await lines(`console.error("Add-Type failed"); process.exitCode = 1;`);
        expect(got).toEqual([{ event: "exit", t: null, error: "Add-Type failed" }]);
    });

    it("reports a helper that cannot start as one ended helper", async () => {
        const got = await new Promise((resolve) => {
            const seen = [];
            const helper = startLineHelper("a-program-that-does-not-exist-49537", []);
            helper.onLine((line) => seen.push(JSON.parse(line)));
            setTimeout(() => resolve(seen), 500);
        });
        expect(got).toHaveLength(1);
        expect(got[0].event).toBe("exit");
        expect(got[0].error).toMatch(/ENOENT|not exist|spawn/i);
    });
});

describe("the watcher's seed", () => {
    function armed() {
        const writes = [];
        let listener = null;
        let t = 1000;
        const watcher = createWatcher({
            now: () => t,
            // The clock moves when something sleeps, and each sleep gives the test's own timers a turn.
            sleep: (ms) => new Promise((r) => setTimeout(() => ((t += ms), r()), 0)),
            startHelper: () => ({ onLine: (fn) => ((listener = fn), queueMicrotask(() => fn(JSON.stringify({ event: "ready", t: 1 })))), stop: () => {} }),
            writePids: (file, list) => writes.push(list),
        });
        return { watcher, writes, emit: (e) => listener(JSON.stringify(e)) };
    }

    it("writes the pids it is given to the helper at once, and does nothing when the helper is not armed", async () => {
        const { watcher, writes } = armed();
        watcher.seed([7]);
        expect(writes).toEqual([]);
        await watcher.arm();
        writes.length = 0;
        watcher.seed([4242]);
        expect(writes).toEqual([[4242]]);
        await watcher.disarm();
    });

    it("keeps the seeded pids in every later list, so a list that has not caught up cannot take them away", async () => {
        const { watcher, writes, emit } = armed();
        await watcher.arm();
        watcher.seed([4242]);
        writes.length = 0;
        let calls = 0;
        const done = watcher.firstWindow({ pids: async () => (++calls < 3 ? [] : [4242, 4243]), timeoutMs: 60000 });
        // the list is still empty twice, then catches up
        while (writes.length < 3) await new Promise((r) => setTimeout(r, 1));
        emit({ event: "window", t: 1500 });
        expect(await done).toBe(1500);
        expect(writes.slice(0, 3)).toEqual([[4242], [4242], [4242, 4243]]);
        await watcher.disarm();
    });
});
