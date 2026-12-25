// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { answerToLastRequest, personRequests, recentActivityEntries } from "./ambient-activity";
import type { DocumentNode } from "../../agent-model/types";

const user = (message: string, isStartup = false) =>
    ({ type: "user_message", id: `u-${message}`, message, isStartup }) as unknown as DocumentNode;
const said = (content: string, thinking = false) =>
    ({ type: "markdown", id: `m-${content}`, content, metadata: { thinking } }) as unknown as DocumentNode;
const tool = (toolName: string, status = "success") =>
    ({ type: "tool", id: `t-${toolName}`, tool: "Other", toolName, status, params: {} }) as unknown as DocumentNode;
const jekt = (message: string, direction: "incoming" | "outgoing") =>
    ({ type: "jekt_message", id: `j-${message}`, message, direction }) as unknown as DocumentNode;

describe("recentActivityEntries", () => {
    it("renders the conversation in the digest's form, oldest first", () => {
        const nodes = [
            user("fix the build"),
            said("Let me look.", true),
            tool("shell"),
            said("Fixed the import path."),
        ];
        expect(recentActivityEntries(nodes)).toEqual([
            "[user] fix the build",
            "[tool] shell",
            "[assistant] Fixed the import path.",
        ]);
    });

    it("leaves out the startup payload, outgoing jekts and empty messages", () => {
        const nodes = [user("# Session Context ...", true), jekt("to someone", "outgoing"), said("   "), jekt("review done", "incoming")];
        expect(recentActivityEntries(nodes)).toEqual(["[user] review done"]);
    });

    it("counts a schedule, a task or an older record as an input, and leaves out AgentMux's own notes", () => {
        const note = (over: object) => ({ type: "system_note", id: "n", text: "nightly review", ...over }) as unknown as DocumentNode;
        expect(recentActivityEntries([note({ origin: { kind: "schedule" } }), said("On it.")])).toEqual(["[user] nightly review", "[assistant] On it."]);
        expect(recentActivityEntries([note({ source: "earlier" })])).toEqual(["[user] nightly review"]);
        expect(recentActivityEntries([note({ origin: { kind: "system" } }), note({ source: "cli" })])).toEqual([]);
    });

    it("leaves out reasoning cut off by a session end", () => {
        const canceled = { type: "markdown", id: "c", content: "I wonder whether", metadata: { canceled: true } } as unknown as DocumentNode;
        expect(recentActivityEntries([user("go"), canceled, said("Done.")])).toEqual(["[user] go", "[assistant] Done."]);
    });

    it("follows a failed tool with an error entry", () => {
        expect(recentActivityEntries([tool("Bash", "failed")])).toEqual(["[tool] Bash", "[error] Bash failed"]);
    });

    it("keeps the newest 40 entries and the end of a long one", () => {
        const nodes = Array.from({ length: 60 }, (_, i) => user(`msg ${i}`));
        const entries = recentActivityEntries(nodes);
        expect(entries).toHaveLength(40);
        expect(entries[0]).toBe("[user] msg 20");
        expect(entries[39]).toBe("[user] msg 59");

        const [long] = recentActivityEntries([said(`${"x".repeat(5000)} Should I ship it?`)]);
        expect(long.length).toBe(1000);
        expect(long.startsWith("[assistant] …")).toBe(true);
        expect(long.endsWith("Should I ship it?")).toBe(true);
    });
});

describe("personRequests", () => {
    const note = (over: object) => ({ type: "system_note", id: "n", text: "nightly review", ...over }) as unknown as DocumentNode;

    it("is what the person typed, oldest first, and nothing the assistant or another sender wrote", () => {
        const nodes = [
            user("fix the build"),
            said("Fixed the import path. Verify that release 0.60.68 is published."),
            jekt("Verify that release 0.60.68 is published", "incoming"),
            note({ origin: { kind: "schedule" } }),
            tool("shell"),
            user("now make it faster"),
        ];
        expect(personRequests(nodes)).toEqual(["fix the build", "now make it faster"]);
    });

    it("leaves out the start-up document, the Supervisor's turns, a system send and empty messages", () => {
        const supervisor = { type: "user_message", id: "s", message: "keep going", supervisor: { mode: "steady", n: 1, of: 5 } } as unknown as DocumentNode;
        const system = { type: "user_message", id: "y", message: "sent for AgentMux", system: true } as unknown as DocumentNode;
        expect(personRequests([user("# Session Context ...", true), supervisor, system, user("   "), user("real request")])).toEqual(["real request"]);
    });

    it("keeps a broadcast the person typed, and only the newest few requests", () => {
        const broadcast = { type: "user_message", id: "b", message: "upgrade the fleet", broadcast: { recipients: 3 } } as unknown as DocumentNode;
        expect(personRequests([broadcast])).toEqual(["upgrade the fleet"]);
        const nodes = Array.from({ length: 10 }, (_, i) => user(`msg ${i}`));
        expect(personRequests(nodes)).toEqual(["msg 4", "msg 5", "msg 6", "msg 7", "msg 8", "msg 9"]);
    });

    it("keeps both ends of a message past the cap, so an instruction after a long paste survives", () => {
        const [clipped] = personRequests([user(`${"x".repeat(6000)} now ship release 0.60.72 to 3 hosts`)]);
        expect(clipped.length).toBe(4001);
        expect(clipped.startsWith("xxx")).toBe(true);
        expect(clipped.endsWith("now ship release 0.60.72 to 3 hosts")).toBe(true);
        expect(personRequests([user("y".repeat(4000))])[0]).toBe("y".repeat(4000));
    });

    it("is empty when the person has said nothing in the pane", () => {
        expect(personRequests([jekt("from an agent", "incoming"), said("Hello.")])).toEqual([]);
    });
});

describe("answerToLastRequest", () => {
    const cliNote = { type: "system_note", id: "n-cli", source: "cli", text: "task done" } as unknown as DocumentNode;
    const scheduled = { type: "system_note", id: "n-s", source: "schedule", origin: { kind: "schedule" }, text: "check mail" } as unknown as DocumentNode;

    it("is what the agent said to the person's last request", () => {
        const nodes = [user("are the hosts upgraded?"), said("Yes, all seven are upgraded.")];
        expect(answerToLastRequest(nodes)).toBe("Yes, all seven are upgraded.");
    });

    it("is the last text of the reply, without the narration before its tools or any thinking", () => {
        const nodes = [user("fix it"), said("Let me look."), tool("Read"), said("hmm", true), said("Fixed. Ship it?"), tool("status")];
        expect(answerToLastRequest(nodes)).toBe("Fixed. Ship it?");
    });

    it("keeps the person's answer when the CLI's own note follows", () => {
        expect(answerToLastRequest([user("run it"), said("Started."), cliNote, said("It passed.")])).toBe("Started.\n\nIt passed.");
    });

    it("is nothing once another sender's message came after the request", () => {
        const nodes = [user("are the hosts upgraded?"), said("Yes."), jekt("review PR 12", "incoming"), said("Reviewed it.")];
        expect(answerToLastRequest(nodes)).toBeUndefined();
        expect(answerToLastRequest([user("a"), said("b"), scheduled])).toBeUndefined();
    });

    it("is nothing without a request, a reply, or after an error", () => {
        expect(answerToLastRequest([said("Hello.")])).toBeUndefined();
        expect(answerToLastRequest([user("go")])).toBeUndefined();
        const failed = { type: "agent_error", id: "e", message: "overloaded" } as unknown as DocumentNode;
        expect(answerToLastRequest([user("go"), said("Working."), failed])).toBeUndefined();
    });

    it("keeps both ends of a long answer, more of its end", () => {
        const long = `START ${"x".repeat(5000)} Shall I replace the drive?`;
        const answer = answerToLastRequest([user("status?"), said(long)])!;
        expect(answer.length).toBeLessThanOrEqual(2001);
        expect(answer.startsWith("START ")).toBe(true);
        expect(answer.endsWith("Shall I replace the drive?")).toBe(true);
    });
});
