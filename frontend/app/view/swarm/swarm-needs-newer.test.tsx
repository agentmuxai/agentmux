// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A computer whose record a newer AgentMux wrote is a note in the Swarm, not an agent row and not a missing computer.

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { NeedsNewerNotes, emptyStateVariant } from "./swarm-needs-newer";
import { newerHostNotes, remoteRows, remoteSections, type RemoteHost, type SwarmOtherInstances } from "./swarm-remote";

afterEach(cleanup);

const newerHost = (name: string, version: string, extra: Partial<RemoteHost> = {}): RemoteHost => ({
    host_id: `cloud:${name}#1`,
    display_name: name,
    tier: "cloud",
    channels: [{ channel: "stable", seen_at_ms: 1000, stale: false, os: "linux", agents: [] }],
    needs_newer: { version },
    ...extra,
});
const data = (hosts: RemoteHost[]): SwarmOtherInstances => ({ hostname: "narko", channel: "stable", hosts });

describe("newerHostNotes", () => {
    it("says which AgentMux a computer needs, or just a newer one when its record names none", () => {
        const notes = newerHostNotes(data([newerHost("charlie", "0.61.2"), newerHost("area54", "")]));
        expect(notes.map((n) => [n.host, n.text])).toEqual([
            ["area54", "needs a newer AgentMux"],
            ["charlie", "needs AgentMux 0.61.2 or newer"],
        ]);
        expect(notes[1].platform).toBe("Linux");
    });

    it("shows only what a version looks like, since the record is not verified", () => {
        for (const version of ["<b>9</b>", "latest; rm -rf /", "9".repeat(40), " 1.0"]) {
            expect(newerHostNotes(data([newerHost("x", version)]))[0].text, version).toBe("needs a newer AgentMux");
        }
    });

    it("leaves out a host that is not marked, and never makes a section or an agent row of one that is", () => {
        const plain: RemoteHost = { host_id: "lan:a", display_name: "a", tier: "lan", channels: [{ channel: "stable", seen_at_ms: 1, stale: false, agents: [{ name: "Loap", block_id: "b1" }] }] };
        const both = data([plain, newerHost("charlie", "0.61.2")]);
        expect(newerHostNotes(both).map((n) => n.host)).toEqual(["charlie"]);
        expect(remoteSections(both).map((s) => s.host)).toEqual(["a"]);
        expect(remoteRows(remoteSections(both)).map((r) => r.agent.name)).toEqual(["Loap"]);
        // Even a record that carried agents (srv gives none) is not drawn as agents: nothing in it is verified.
        const sneaky = newerHost("evil", "9.9", { channels: [{ channel: "stable", seen_at_ms: 1, stale: false, agents: [{ name: "Fake", block_id: "b9" }] }] });
        expect(newerHostNotes(data([sneaky])).map((n) => n.host)).toEqual(["evil"]);
        expect(remoteRows(remoteSections(data([sneaky]))).map((r) => r.agent.name)).toEqual([]);
    });

    it("is empty with no data", () => {
        expect(newerHostNotes(null)).toEqual([]);
        expect(newerHostNotes(undefined)).toEqual([]);
    });
});

describe("NeedsNewerNotes", () => {
    it("draws one line per computer with what it needs, and nothing when there is none", () => {
        const { container } = render(() => <NeedsNewerNotes data={() => data([newerHost("charlie", "0.61.2")])} />);
        const rows = container.querySelectorAll(".swarm-needs-newer__row");
        expect(rows).toHaveLength(1);
        expect(rows[0].textContent).toContain("charlie");
        expect(rows[0].textContent).toContain("needs AgentMux 0.61.2 or newer");
        expect(rows[0].textContent).toContain("Linux");
        cleanup();
        const empty = render(() => <NeedsNewerNotes data={() => null} />);
        expect(empty.container.querySelector(".swarm-needs-newer")).toBeNull();
    });

    it("marks a computer last seen a while ago as stale, with when", () => {
        const stale = newerHost("old", "0.61.2", { channels: [{ channel: "stable", seen_at_ms: Date.now() - 120_000, stale: true, os: "linux", agents: [] }] });
        const { container } = render(() => <NeedsNewerNotes data={() => data([stale])} />);
        const row = container.querySelector(".swarm-needs-newer__row--stale");
        expect(row).not.toBeNull();
        expect(row?.textContent).toContain("seen 2m ago");
    });

    it("shows a hostile name as text, not markup", () => {
        const { container } = render(() => <NeedsNewerNotes data={() => data([newerHost("<img src=x onerror=alert(1)>", "1.0")])} />);
        expect(container.querySelector("img")).toBeNull();
        expect(container.textContent).toContain("<img src=x onerror=alert(1)>");
    });
});

describe("emptyStateVariant", () => {
    it("is a line when anything follows it, so a computer that needs a newer AgentMux is not pushed below the pane", () => {
        expect(emptyStateVariant(0, 0)).toBe("fill");
        expect(emptyStateVariant(2, 0)).toBe("inline");
        expect(emptyStateVariant(0, 1)).toBe("inline");
    });
});
