// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import type { AgentDefinition } from "@/app/store/rpc-api";
import { agentsUsingAccount } from "./account-agents";

const agent = (id: string, parent_id = "", is_seeded = 0) => ({ id, name: id.toUpperCase(), parent_id, is_seeded }) as unknown as AgentDefinition;
const link = (agent_id: string, account_id: string, provider = "claude") => ({ agent_id, account_id, provider });
const names = (agents: AgentDefinition[], links: ReturnType<typeof link>[]) => agentsUsingAccount("acct", agents, links).map((a) => a.name);

describe("agentsUsingAccount", () => {
    it("counts an agent with no link of its own on its template's account, which is what it launches with", () => {
        const agents = [agent("tpl", "", 1), agent("made", "tpl")];
        expect(names(agents, [link("tpl", "acct")])).toEqual(["TPL", "MADE"]);
    });

    it("leaves out an agent with any link of its own: the template's are not used then", () => {
        const agents = [agent("tpl", "", 1), agent("made", "tpl")];
        expect(names(agents, [link("tpl", "acct"), link("made", "other", "github")])).toEqual(["TPL"]);
    });

    it("takes nothing from a parent that is not a template", () => {
        const agents = [agent("source"), agent("fork", "source")];
        expect(names(agents, [link("source", "acct")])).toEqual(["SOURCE"]);
    });
});
