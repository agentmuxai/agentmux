// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { buildStartupPayload, resolveAccounts, type ResolvedAccount, type StartupPayloadOpts } from "./buildStartupPayload";
import type { AgentDefinition } from "@/app/store/rpc-api";

function makeAgent(overrides: Partial<AgentDefinition> = {}): AgentDefinition {
    return {
        id: "test-agent",
        slug: "test-agent",
        name: "TestAgent",
        icon: "robot",
        provider: "claude",
        description: "A test agent for unit tests.",
        working_directory: "/home/user/project",
        shell: "",
        provider_flags: "",
        auto_start: 0,
        restart_on_crash: 0,
        idle_timeout_minutes: 0,
        created_at: 1700000000000,
        agent_type: "host",
        environment: "",
        agent_bus_id: "",
        is_seeded: 0,
        accounts: "",
        parent_id: "",
        branch_label: "",
        updated_at: 1700000000000,
        user_hidden: 0,
        container_image: "",
        container_volumes: "[]",
        container_name: "",
        use_ambient_login: 0,
        model_vendor_base_url: "",
        memory_id: "",
        conversation_visibility: "",
        ...overrides,
    };
}

function makeOpts(overrides: Partial<StartupPayloadOpts> = {}): StartupPayloadOpts {
    return {
        agent: makeAgent(),
        providerDisplayName: "Claude Code",
        workDir: "/home/user/project",
        version: "0.33.200",
        accounts: [],
        peerAgents: [],
        startupContent: null,
        ...overrides,
    };
}

describe("buildStartupPayload", () => {
    it("includes identity section with agent info", () => {
        const result = buildStartupPayload(makeOpts());
        expect(result).toContain("# Session Context");
        expect(result).toContain("**Name:** TestAgent");
        expect(result).toContain("**Provider:** Claude Code");
        expect(result).toContain("**Working Directory:** /home/user/project");
        expect(result).toContain("**AgentMux Version:** 0.33.200");
    });

    it("includes agent description when present", () => {
        const result = buildStartupPayload(makeOpts());
        expect(result).toContain("## Description");
        expect(result).toContain("A test agent for unit tests.");
    });

    it("omits description section when empty", () => {
        const result = buildStartupPayload(makeOpts({
            agent: makeAgent({ description: "" }),
        }));
        expect(result).not.toContain("## Description");
    });

    it("includes assigned accounts", () => {
        const accounts: ResolvedAccount[] = [
            {
                provider: "github",
                name: "My GitHub PAT",
                kind: "pat",
                accessMethod: "env:GITHUB_TOKEN",
                context: { github_username: "testuser" },
            },
        ];
        const result = buildStartupPayload(makeOpts({ accounts }));
        expect(result).toContain("## Assigned Accounts");
        expect(result).toContain("### github — My GitHub PAT");
        expect(result).toContain("**Kind:** pat");
        expect(result).toContain("**Access:** env:GITHUB_TOKEN");
        expect(result).toContain("**Github Username:** testuser");
    });

    it("omits accounts section when none assigned", () => {
        const result = buildStartupPayload(makeOpts({ accounts: [] }));
        expect(result).not.toContain("## Assigned Accounts");
    });

    it("includes peer agents", () => {
        const peers = [
            makeAgent({ id: "other-1", name: "AlphaBot", provider: "claude", description: "Handles deploys" }),
            makeAgent({ id: "other-2", name: "BetaBot", provider: "gemini", description: "" }),
        ];
        const result = buildStartupPayload(makeOpts({ peerAgents: peers }));
        expect(result).toContain("## Peer Agents");
        expect(result).toContain("**AlphaBot** (claude) — Handles deploys");
        expect(result).toContain("**BetaBot** (gemini)");
    });

    it("says what a route agent really runs, not just its harness", () => {
        const peers = [
            makeAgent({ id: "route-1", name: "Deephar", provider: "claude", description: "Anthropic's coding agent" }),
            makeAgent({ id: "plain-1", name: "Plain", provider: "claude", description: "Anthropic's coding agent" }),
        ];
        const result = buildStartupPayload(makeOpts({ peerAgents: peers, peerLabels: { "route-1": "DeepSeek V4.1 Flash via OpenRouter" } }));
        // The harness stays, the model and route are added, and the harness's own blurb (wrong for this model) is dropped.
        expect(result).toContain("- **Deephar** (claude, DeepSeek V4.1 Flash via OpenRouter)\n");
        expect(result).not.toContain("**Deephar** (claude, DeepSeek V4.1 Flash via OpenRouter) —");
        // An agent on the harness's own sign-in is shown as before.
        expect(result).toContain("- **Plain** (claude) — Anthropic's coding agent");
    });

    it("keeps a description someone wrote for a route agent", () => {
        const peers = [makeAgent({ id: "route-1", name: "Deephar", provider: "claude", description: "Cheap bulk refactors" })];
        const result = buildStartupPayload(makeOpts({ peerAgents: peers, peerLabels: { "route-1": "DeepSeek V4.1 Flash via OpenRouter" } }));
        expect(result).toContain("**Deephar** (claude, DeepSeek V4.1 Flash via OpenRouter) — Cheap bulk refactors");
    });

    it("excludes self from peer agents", () => {
        const self = makeAgent({ id: "test-agent", name: "TestAgent" });
        const result = buildStartupPayload(makeOpts({
            agent: self,
            peerAgents: [self, makeAgent({ id: "other", name: "Other" })],
        }));
        expect(result).not.toContain("**TestAgent** (claude)");
        expect(result).toContain("**Other** (claude)");
    });

    it("caps peer agents at 10", () => {
        const peers = Array.from({ length: 15 }, (_, i) =>
            makeAgent({ id: `peer-${i}`, name: `Peer${i}` })
        );
        const result = buildStartupPayload(makeOpts({ peerAgents: peers }));
        expect(result).toContain("**Peer0**");
        expect(result).toContain("**Peer9**");
        expect(result).not.toContain("**Peer10**");
        expect(result).toContain("...and 5 more");
    });

    it("includes startup instructions with template expansion", () => {
        const result = buildStartupPayload(makeOpts({
            startupContent: "Hello {{AGENT}}, you are running on {{PROVIDER}}.",
        }));
        expect(result).toContain("## Startup Instructions");
        expect(result).toContain("Hello TestAgent, you are running on Claude Code.");
    });

    it("returns null when startup content is __SKIP__", () => {
        const result = buildStartupPayload(makeOpts({
            startupContent: "__SKIP__",
        }));
        expect(result).toBeNull();
    });

    it("omits slug line when slug equals name", () => {
        const result = buildStartupPayload(makeOpts({
            agent: makeAgent({ name: "TestAgent", slug: "TestAgent" }),
        }));
        expect(result).not.toContain("**Slug:**");
    });

    it("includes slug line when different from name", () => {
        const result = buildStartupPayload(makeOpts({
            agent: makeAgent({ name: "Test Agent", slug: "test-agent" }),
        }));
        expect(result).toContain("**Slug:** test-agent");
    });
});

describe("resolveAccounts", () => {
    const mockAccounts = [
        {
            id: "acct-github-1",
            name: "Work GitHub",
            provider: "github",
            kind: "pat",
            secret_ref: { backend: "env", env_var: "GITHUB_TOKEN" },
            context: { github_username: "octocat", github_scopes: ["repo", "read:org"] },
        },
        {
            id: "acct-aws-1",
            name: "Prod AWS",
            provider: "aws",
            kind: "role",
            secret_ref: { backend: "secrets_manager", sm_path: "/prod/aws/key" },
            context: { aws_region: "us-east-1", aws_role_arn: "arn:aws:iam::role/deploy" },
        },
    ];

    it("resolves matching accounts", () => {
        const result = resolveAccounts(
            { github: "acct-github-1", aws: "acct-aws-1" },
            mockAccounts,
        );
        expect(result).toHaveLength(2);
        expect(result[0].provider).toBe("github");
        expect(result[0].name).toBe("Work GitHub");
        expect(result[0].accessMethod).toBe("env");
        expect(result[0].context.github_username).toBe("octocat");
    });

    it("skips null assignments", () => {
        const result = resolveAccounts(
            { github: "acct-github-1", aws: null },
            mockAccounts,
        );
        expect(result).toHaveLength(1);
        expect(result[0].provider).toBe("github");
    });

    it("skips unresolvable account IDs", () => {
        const result = resolveAccounts(
            { github: "acct-does-not-exist" },
            mockAccounts,
        );
        expect(result).toHaveLength(0);
    });

    it("describes a secrets_manager account by its kind only, never where the secret is kept", () => {
        const result = resolveAccounts(
            { aws: "acct-aws-1" },
            mockAccounts,
        );
        expect(result[0].accessMethod).toBe("secrets_manager");
        expect(result[0].accessMethod).not.toContain("/prod/aws/key");
    });

    it("keeps the secret's location and variable name out of the message sent to the model", () => {
        const accounts = resolveAccounts({ github: "acct-github-1", aws: "acct-aws-1" }, mockAccounts);
        const payload = buildStartupPayload(makeOpts({ accounts })) ?? "";
        expect(payload).toContain("Work GitHub");
        expect(payload).toContain("Prod AWS");
        expect(payload).not.toContain("/prod/aws/key");
        expect(payload).not.toContain("GITHUB_TOKEN");
    });

    it("names no more than the kind for every backend", () => {
        const kinds = ["env", "secrets_manager", "plaintext_dev", "something_new"].map(
            (backend) => resolveAccounts({ github: "a" }, [{ id: "a", name: "A", provider: "github", kind: "pat", secret_ref: { backend, env_var: "SECRET_VAR", sm_path: "/secret/path" }, context: {} }])[0].accessMethod,
        );
        expect(kinds.join(" ")).not.toMatch(/SECRET_VAR|\/secret\/path/);
        expect(kinds.slice(0, 3)).toEqual(["env", "secrets_manager", "plaintext (dev-only)"]);
    });

    it("flattens array context values", () => {
        const result = resolveAccounts(
            { github: "acct-github-1" },
            mockAccounts,
        );
        expect(result[0].context.github_scopes).toBe("repo, read:org");
    });
});
