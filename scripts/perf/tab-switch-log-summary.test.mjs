// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { attribute, decode, format, rank, readLog, scriptsOf } from "./tab-switch-log-summary.mjs";

const rec = (iso, message) => JSON.stringify({ timestamp: iso, level: "INFO", fields: { message } });
const swap = (iso, ms, kind = "cold", extra = "") => rec(iso, `[perf] tab-switch-swap to=t1 kind=${kind} swap=${ms}ms longest-task=300ms${extra}`);
const frame = (iso, ms, scripts) => rec(iso, `[perf] long-frame ${ms}ms (blocking ${ms - 50}ms): scripts ${ms - 40}ms, render 20ms; ${scripts}`);

describe("tab-switch-log-summary", () => {
    it("takes the text and the time of a JSON record, and a plain line has no time", () => {
        expect(decode(rec("2026-11-29T20:10:01.250Z", "x [perf] y"))).toEqual({ text: "x [perf] y", at: Date.parse("2026-11-29T20:10:01.250Z") });
        expect(decode("plain line")).toEqual({ text: "plain line", at: null });
    });

    it("lists a long frame's scripts without time or position, with their forced layout", () => {
        const s = scriptsOf(" scripts 400ms, render 20ms; 300ms event-listener #document.onclick W @ web.js:12251 (forced layout 250ms); 90ms user-callback FrameRequestCallback r @ index.js:5");
        expect(s).toEqual([
            { key: "event-listener #document.onclick W @ web.js", ms: 300, forced: 250 },
            { key: "user-callback FrameRequestCallback r @ index.js", ms: 90, forced: 0 },
        ]);
    });

    it("attributes the frames that ended between the click and just after the swap line to that switch", async () => {
        const dir = mkdtempSync(join(tmpdir(), "tsl-"));
        const file = join(dir, "agentmux-host-v0.60.46.log");
        // swap line at :10.000 after 600 ms: the click was at :09.400; window :09.300 to :10.050
        writeFileSync(
            file,
            [
                frame("2026-11-29T20:00:09.100Z", 200, "150ms event-listener a @ x.js:1"), // before the window
                frame("2026-11-29T20:00:09.600Z", 300, "250ms event-listener #document.onclick W @ web.js:1 (forced layout 200ms)"),
                frame("2026-11-29T20:00:09.950Z", 120, "100ms user-callback FrameRequestCallback r @ index.js:2"),
                swap("2026-11-29T20:00:10.000Z", 600),
                frame("2026-11-29T20:00:10.500Z", 90, "70ms event-listener b @ x.js:3"), // after
                swap("2026-11-29T20:00:20.000Z", 150, "warm", " superseded=true"),
            ].join("\n")
        );
        const log = await readLog([file]);
        const a = attribute(log);
        expect(a).toHaveLength(2);
        expect(a[0].frames.map((f) => f.ms)).toEqual([300, 120]);
        expect(a[1].frames).toHaveLength(0);
        const r = rank(a);
        expect(r[0]).toMatchObject({ key: "event-listener #document.onclick W @ web.js", ms: 250, forced: 200, switches: 1 });
        const text = format({ attributed: a, switches: log.switches, dirties: log.dirties });
        expect(text).toContain("switches: 2 (1 counted");
        expect(text).toContain("forced layout 200 ms");
    });

    it("keeps a switch without a time but cannot place frames against it", async () => {
        const dir = mkdtempSync(join(tmpdir(), "tsl-"));
        const file = join(dir, "v0.60.46.log");
        writeFileSync(file, "[perf] tab-switch-swap to=t1 kind=cold swap=500ms longest-task=n/a\n");
        const a = attribute(await readLog([file]));
        expect(a).toHaveLength(1);
        expect(a[0].frames).toEqual([]);
        expect(a[0].longest).toBeNull();
    });
    it("reads the first-frame field of a swap line and splits the swap into it and the frame after", async () => {
        const dir = mkdtempSync(join(tmpdir(), "tsls-"));
        const file = join(dir, "agentmux-host-v0.60.48.log");
        writeFileSync(
            file,
            [
                swap("2026-11-30T10:00:01.000Z", 220, "warm", " first-frame=40ms"),
                swap("2026-11-30T10:00:05.000Z", 230, "warm", " superseded=true first-frame=60ms"),
                swap("2026-11-30T10:00:09.000Z", 210, "warm"),
            ].join("\n")
        );
        const log = await readLog([file]);
        expect(log.swaps.map((s) => s.first)).toEqual([40, 60, null]);
        const text = format({ attributed: attribute(log), switches: [], dirties: [] }, { perSwitch: true });
        expect(text).toContain("click to first frame (ms) median 40, frame after it adds median 180 (1 switches with the field)");
        expect(text).toContain("first-frame=40 ");
        expect(text).toContain("first-frame=n/a");
    });
    it("keeps a last script's forced layout and key when the line ends with a page-state or not-logged note", () => {
        const body = "; 40ms event-listener a B @ x.js:1; 300ms event-listener onclick W @ web.js:12251 (forced layout 250ms)";
        for (const notes of ["", " [window not focused]", " (+3 long frames not logged)", " [page hidden] (+3 long frames not logged)"]) {
            expect(scriptsOf(body + notes)).toEqual([
                { key: "event-listener a B @ x.js", ms: 40, forced: 0 },
                { key: "event-listener onclick W @ web.js", ms: 300, forced: 250 },
            ]);
        }
    });

    it("reads the frame's page state and the number of frames not logged", async () => {
        const dir = mkdtempSync(join(tmpdir(), "tsls-"));
        const file = join(dir, "agentmux-host-v0.60.48.log");
        writeFileSync(
            file,
            rec("2026-11-30T10:00:01.000Z", "[perf] long-frame 400ms: scripts 300ms; 300ms event-listener onclick W @ web.js:12251 (forced layout 250ms) [page hidden] (+2 long frames not logged)")
        );
        const { frames } = await readLog([file]);
        expect(frames).toHaveLength(1);
        expect(frames[0]).toMatchObject({ state: "page hidden", notLogged: 2 });
        expect(frames[0].scripts).toEqual([{ key: "event-listener onclick W @ web.js", ms: 300, forced: 250 }]);
    });
    it("reads the shells field of a cold swap line and says how long the pane shells took", async () => {
        const dir = mkdtempSync(join(tmpdir(), "tsls-"));
        const file = join(dir, "agentmux-host-v0.60.51.log");
        writeFileSync(
            file,
            [
                swap("2026-12-02T10:00:01.000Z", 400, "cold", " first-frame=60ms shells=45ms"),
                swap("2026-12-02T10:00:05.000Z", 500, "cold", " first-frame=70ms shells=95ms"),
            ].join("\n")
        );
        const log = await readLog([file]);
        expect(log.swaps.map((s) => s.shells)).toEqual([45, 95]);
        const text = format({ attributed: attribute(log), switches: [], dirties: [] }, { perSwitch: true });
        expect(text).toContain("click to pane shells handed to the frame (ms), 2 cold switches: median 95, max 95");
        expect(text).toContain("shells=45 ");
    });
});
