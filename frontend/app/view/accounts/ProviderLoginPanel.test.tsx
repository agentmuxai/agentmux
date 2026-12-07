// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for ProviderLoginPanel — specifically the staleAliasProvider
 * cleanup (#2414): a successful login here always links
 * the CANONICAL "claude" provider (finalizeAccount's
 * ON CONFLICT(agent_id, provider) key), so opening this panel from a
 * legacy-aliased row ("claude-code") and succeeding must ALSO unlink the
 * old alias — otherwise the orphaned alias row lingers and the resolver's
 * inject.rs aborts every future spawn on it, even though a healthy
 * canonical "claude" link now exists right alongside it.
 *
 * Uses `screen.findByText` (document-wide), not `render()`'s own bound
 * `findByText` — ProviderLoginPanel now renders through the canonical `Modal`
 * (#2423), which `<Portal>`s outside the test's render container;
 * container-scoped queries can't see it.
 */

import { cleanup, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    runProviderLogin: vi.fn(),
    resolveCliCommand: vi.fn(),
    unlinkAgentIdentity: vi.fn(),
    listAgentIdentities: vi.fn(),
    ensureAuthDir: vi.fn(),
    refreshAccountCache: vi.fn(),
    cancelCliLogin: vi.fn(),
    installStart: vi.fn(() => Promise.resolve()),
    watchInstall: vi.fn((_id: string) => () => {}),
    onInstallDone: vi.fn((_id: string, _cb: (ok: boolean) => void) => () => {}),
}));

vi.mock("@/app/store/global", () => ({
    getApi: () => ({
        cancelCliLogin: (...args: unknown[]) => hub.cancelCliLogin(...args),
    }),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ResolveCliCommand: (...args: unknown[]) => hub.resolveCliCommand(...args),
        UnlinkAgentIdentityCommand: (...args: unknown[]) => hub.unlinkAgentIdentity(...args),
        ListAgentIdentitiesCommand: (...args: unknown[]) => hub.listAgentIdentities(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
// The auth dir now comes from srv (provider.ensureauthdir) via this helper.
vi.mock("@/app/view/agent/agent-launch-env", () => ({
    ensureProviderAuthDir: (...args: unknown[]) => hub.ensureAuthDir(...args),
}));
vi.mock("@/app/errors/translate", () => ({
    translateError: (e: any) => ({
        code: typeof e?.code === "string" ? e.code : "",
        title: "Error",
        message: String(e?.message ?? e),
        retry: e?.retry ?? "",
    }),
}));
vi.mock("@/app/view/agent/install-sessions", () => ({
    agentInstallSession: () => ({ start: () => hub.installStart() }),
    watchAgentInstall: (id: string) => hub.watchInstall(id),
    onAgentInstallDone: (id: string, cb: (ok: boolean) => void) => hub.onInstallDone(id, cb),
}));
vi.mock("@/app/view/agent/flows/run-provider-login", () => ({
    runProviderLogin: (...args: unknown[]) => hub.runProviderLogin(...args),
}));
vi.mock("@/app/view/agent/components/InAppLoginPanel", () => ({
    InAppLoginPanel: () => null,
}));
vi.mock("@/app/view/identity/identity-model", () => ({
    refreshAccountCache: (...args: unknown[]) => hub.refreshAccountCache(...args),
}));

import { ProviderLoginPanel } from "./ProviderLoginPanel";
import { PROVIDERS } from "@/app/view/agent/providers/catalog";
import { Modal } from "@/element/modal";
import { createSignal } from "solid-js";

beforeEach(() => {
    hub.runProviderLogin.mockReset();
    hub.resolveCliCommand.mockReset().mockResolvedValue({ cli_path: "/usr/bin/claude" });
    hub.unlinkAgentIdentity.mockReset().mockResolvedValue({ unlinked: true });
    // Confirms the link by default — matches onAccountRegistered("acct-new", …)
    // used throughout these tests. Individual tests override to simulate a
    // missing/failed link.
    hub.listAgentIdentities.mockReset().mockResolvedValue([
        { agent_id: "agent-1", account_id: "acct-new", provider: "claude" },
    ]);
    hub.ensureAuthDir.mockReset().mockResolvedValue("/tmp/claude-auth");
    hub.refreshAccountCache.mockReset();
    hub.cancelCliLogin.mockReset().mockResolvedValue(undefined);
    hub.installStart.mockReset().mockImplementation(() => Promise.resolve());
    hub.watchInstall.mockReset().mockImplementation(() => () => {});
    hub.onInstallDone.mockReset().mockImplementation(() => () => {});
});

afterEach(() => {
    cleanup();
});

describe("ProviderLoginPanel — staleAliasProvider cleanup (#2414)", () => {
    it("unlinks the stale alias provider after a successful login, using linkTarget's agentDefinitionId", async () => {
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.onAccountRegistered?.("acct-new", "/tmp/acct-new");
            return "inapp-success";
        });

        render(() => (
            <ProviderLoginPanel
                onClose={() => {}}
                existingAccountId="acc-claude-1"
                linkTarget={{ agentDefinitionId: "agent-1" }}
                staleAliasProvider="claude-code"
            />
        ));

        await waitFor(() => {
            expect(hub.unlinkAgentIdentity).toHaveBeenCalledWith(
                {},
                // silent: true (#2414) — this is an alias
                // migration, not a real unbind; must not trigger the
                // user-facing "Credentials revoked" broadcast.
                { agent_id: "agent-1", provider: "claude-code", silent: true },
            );
        });
        expect(hub.refreshAccountCache).toHaveBeenCalled();
    });

    it("does NOT call UnlinkAgentIdentityCommand when staleAliasProvider is unset (canonical row, or Connectors' bare Connect)", async () => {
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.onAccountRegistered?.("acct-new", "/tmp/acct-new");
            return "inapp-success";
        });

        render(() => <ProviderLoginPanel onClose={() => {}} />);

        await waitFor(() => {
            expect(hub.refreshAccountCache).toHaveBeenCalled();
        });
        expect(hub.unlinkAgentIdentity).not.toHaveBeenCalled();
    });

    it("hands the new account's id to onSignedIn after a successful sign-in, and not after a failed one", async () => {
        const onSignedIn = vi.fn();
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.onAccountRegistered?.("acct-new", "/tmp/acct-new");
            return "inapp-success";
        });
        render(() => <ProviderLoginPanel onClose={() => {}} onSignedIn={onSignedIn} />);
        await waitFor(() => expect(onSignedIn).toHaveBeenCalledWith("acct-new"));
        expect(onSignedIn).toHaveBeenCalledTimes(1);
        cleanup();

        const failed = vi.fn();
        hub.runProviderLogin.mockImplementation(async () => "inapp-timeout");
        render(() => <ProviderLoginPanel onClose={() => {}} onSignedIn={failed} />);
        await waitFor(() => expect(screen.getByText(/timed out/i)).toBeTruthy());
        expect(failed).not.toHaveBeenCalled();
    });

    it("does NOT unlink on a failed/unregistered login — nothing to clean up if the new link never landed", async () => {
        hub.runProviderLogin.mockResolvedValue("inapp-timeout");

        render(() => (
            <ProviderLoginPanel
                onClose={() => {}}
                linkTarget={{ agentDefinitionId: "agent-1" }}
                staleAliasProvider="claude-code"
            />
        ));

        await waitFor(() => {
            expect(hub.runProviderLogin).toHaveBeenCalled();
        });
        expect(hub.unlinkAgentIdentity).not.toHaveBeenCalled();
    });
});

describe("ProviderLoginPanel — re-login link verification (#2414)", () => {
    it("does NOT show success for a linkTarget flow when the account was persisted but the agent link itself never landed", async () => {
        // finalizeAccount (run-provider-login.ts) catches and only logs a
        // LinkAgentIdentityCommand failure — onAccountRegistered still
        // fires. This is exactly that: the account exists, but no link row
        // for this agent shows up when we check.
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.onAccountRegistered?.("acct-new", "/tmp/acct-new");
            return "inapp-success";
        });
        hub.listAgentIdentities.mockResolvedValue([]); // no link for this agent

        render(() => (
            <ProviderLoginPanel onClose={() => {}} linkTarget={{ agentDefinitionId: "agent-1" }} />
        ));

        await screen.findByText(/couldn't confirm the account was linked/i);
        expect(hub.refreshAccountCache).not.toHaveBeenCalled();
        expect(hub.unlinkAgentIdentity).not.toHaveBeenCalled();
    });

    it("reagent P2 on PR #2414 (round 4): Retry after a link-verification failure reuses the account THIS panel already minted, instead of re-minting a second one", async () => {
        // First attempt: Connectors' bare-Connect shape (no existingAccountId
        // prop) mints a NEW account and persists it, but the agent-link
        // check fails — mirrors the test above, just with a linkTarget added so there's an agent to (fail to) link to.
        hub.runProviderLogin.mockImplementationOnce(async (opts: any) => {
            opts.onAccountRegistered?.("acct-new", "/tmp/acct-new");
            return "inapp-success";
        });
        hub.listAgentIdentities.mockResolvedValueOnce([]); // link never landed

        const onClose = vi.fn();
        render(() => (
            <ProviderLoginPanel onClose={onClose} linkTarget={{ agentDefinitionId: "agent-1" }} />
        ));
        const retryButton = await screen.findByText("Retry");
        expect(onClose).not.toHaveBeenCalled(); // not signed in: the panel stays, with its reason and Retry

        // Second attempt (Retry): this time the link verification succeeds.
        hub.runProviderLogin.mockImplementationOnce(async (opts: any) => {
            opts.onAccountRegistered?.("acct-new", "/tmp/acct-new");
            return "inapp-success";
        });
        hub.listAgentIdentities.mockResolvedValueOnce([
            { agent_id: "agent-1", account_id: "acct-new", provider: "claude" },
        ]);
        retryButton.click();

        await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1)); // signed in: it closes itself
        // The whole point: Retry must refresh the SAME account
        // ("acct-new") the first attempt already minted and persisted, not
        // mint a brand-new one under the still-undefined original prop —
        // that would orphan "acct-new" as a real, credentialed, unlinked
        // Claude account.
        expect(hub.runProviderLogin).toHaveBeenLastCalledWith(
            expect.objectContaining({ existingAccountId: "acct-new" }),
        );
    });

    it("signs in, and closes, when the link IS confirmed present for this agent", async () => {
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.onAccountRegistered?.("acct-new", "/tmp/acct-new");
            return "inapp-success";
        });

        const onClose = vi.fn();
        render(() => (
            <ProviderLoginPanel onClose={onClose} linkTarget={{ agentDefinitionId: "agent-1" }} />
        ));

        await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
        expect(hub.refreshAccountCache).toHaveBeenCalled();
    });

    it("reagent P0 on PR #2414 (round 3): does NOT show success when the only matching row is the STALE ALIAS link, not the canonical 'claude' one — a re-login refreshes the SAME account_id, so an account_id-only check is vacuously satisfied by the pre-existing alias row even when the new canonical link insert silently failed", async () => {
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            // A re-login: onAccountRegistered fires with the SAME account
            // id the alias row already points at (registeredAccountId ===
            // existingAccountId), exactly as run-provider-login.ts does for
            // a refresh rather than a fresh mint.
            opts.onAccountRegistered?.("acct-existing", "/tmp/acct-existing");
            return "inapp-success";
        });
        // Only the OLD alias row is present — the canonical "claude" link
        // insert silently failed (finalizeAccount swallows that error).
        hub.listAgentIdentities.mockResolvedValue([
            { agent_id: "agent-1", account_id: "acct-existing", provider: "claude-code" },
        ]);

        render(() => (
            <ProviderLoginPanel
                onClose={() => {}}
                existingAccountId="acct-existing"
                linkTarget={{ agentDefinitionId: "agent-1" }}
                staleAliasProvider="claude-code"
            />
        ));

        await screen.findByText(/couldn't confirm the account was linked/i);
        // Must NOT proceed to the stale-alias cleanup unlink — that would
        // delete the one link that actually works, leaving zero links.
        expect(hub.unlinkAgentIdentity).not.toHaveBeenCalled();
        expect(hub.refreshAccountCache).not.toHaveBeenCalled();
    });

    it("skips link verification entirely for Connectors' bare Connect (no linkTarget) — nothing to verify", async () => {
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.onAccountRegistered?.("acct-new", "/tmp/acct-new");
            return "inapp-success";
        });

        const onClose = vi.fn();
        render(() => <ProviderLoginPanel onClose={onClose} />);

        await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
        expect(hub.listAgentIdentities).not.toHaveBeenCalled();
    });
});

describe("ProviderLoginPanel — unmount cleanup (#2414)", () => {
    it("closes itself once signed in, with no success step, and does not cancel the host's login as it goes", async () => {
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.onAccountRegistered?.("acct-new", "/tmp/acct-new");
            return "inapp-success";
        });

        let unmount: () => void = () => {};
        const onClose = vi.fn(() => unmount());
        ({ unmount } = render(() => (
            <ProviderLoginPanel onClose={onClose} linkTarget={{ agentDefinitionId: "agent-1" }} />
        )));
        await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));

        // No "Signed in" panel to read and dismiss (it is gone), and the panel closing as the login ends must not
        // kill some OTHER, newer login the host's single global slot might hold by then.
        expect(screen.queryByText(/signed in/i)).toBeNull();
        expect(screen.queryByText("Done")).toBeNull();
        expect(hub.cancelCliLogin).not.toHaveBeenCalled();
    });

    it("DOES cancel the host's login when unmounting while still genuinely in flight", async () => {
        hub.runProviderLogin.mockImplementation(() => new Promise(() => {})); // never resolves

        const { unmount } = render(() => <ProviderLoginPanel onClose={() => {}} />);
        await Promise.resolve();

        unmount();

        expect(hub.cancelCliLogin).toHaveBeenCalled();
    });
});

describe("ProviderLoginPanel — a missing CLI installs from the panel", () => {
    function missingCli() {
        hub.resolveCliCommand.mockReset();
        hub.resolveCliCommand.mockRejectedValueOnce(Object.assign(new Error("Grok Build isn't installed yet."), {
            code: "AMX-CLI-001",
            retry: "Click Install now in the agent picker.",
        }));
        hub.resolveCliCommand.mockResolvedValue({ cli_path: "/usr/bin/grok" });
    }

    it("offers Install, leaves out the agent picker, and signs in again after the install", async () => {
        missingCli();
        let done!: (ok: boolean) => void;
        hub.onInstallDone.mockImplementation((_id: string, cb: (ok: boolean) => void) => {
            done = cb;
            return () => {};
        });
        hub.runProviderLogin.mockImplementation(() => new Promise(() => {}));

        render(() => <ProviderLoginPanel onClose={() => {}} provider={PROVIDERS.grok} brand="xAI" />);

        await screen.findByText(/isn't installed yet/i);
        expect(screen.queryByText(/agent picker/i)).toBeNull();
        screen.getByText("Install").click();

        await waitFor(() => expect(hub.installStart).toHaveBeenCalled());
        expect(hub.watchInstall).toHaveBeenCalledWith("grok");
        const subscribed = hub.onInstallDone.mock.invocationCallOrder[0];
        const started = hub.installStart.mock.invocationCallOrder[0];
        expect(subscribed).toBeLessThan(started);

        done(true);
        await waitFor(() => expect(hub.runProviderLogin).toHaveBeenCalled());
    });

    it("says the install failed and keeps Install", async () => {
        missingCli();
        let done!: (ok: boolean) => void;
        hub.onInstallDone.mockImplementation((_id: string, cb: (ok: boolean) => void) => {
            done = cb;
            return () => {};
        });

        render(() => <ProviderLoginPanel onClose={() => {}} provider={PROVIDERS.grok} brand="xAI" />);
        await screen.findByText("Install");
        screen.getByText("Install").click();
        await waitFor(() => expect(hub.installStart).toHaveBeenCalled());

        done(false);
        await screen.findByText("Grok Build didn't install.");
        expect(screen.getByText("Install")).toBeInTheDocument();
    });
});

describe("ProviderLoginPanel — login-runner rejection (#2414)", () => {
    it("surfaces a retryable error instead of leaving the panel stuck when runProviderLogin rejects outright", async () => {
        hub.runProviderLogin.mockRejectedValue(new Error("PTY spawn failed"));

        render(() => <ProviderLoginPanel onClose={() => {}} />);

        await screen.findByText(/PTY spawn failed/i);
        expect(hub.cancelCliLogin).toHaveBeenCalled();
    });
});

describe("ProviderLoginPanel — nested modal stacking (Fix 3 of ANALYSIS_ARMORY_STASH_CREDENTIAL_VISIBILITY_GAP_2026_08_04.md)", () => {
    // ProviderLoginPanel's own `Modal` is opened from INSIDE another dialog
    // that is itself already a canonical `Modal` (a pane's modal layer,
    // dispatched via modal-dispatch.tsx/ModalLayer.tsx).
    // The real risk this guards against: if ProviderLoginPanel were wired
    // through `useModalLayer().open(...)` instead of a plain `<Modal>`
    // (a mistake that's easy to make — that's the established pattern for
    // most of this app's other dialogs), it would hit ModalLayer's
    // single-`current`-signal "replace" semantics and CLOSE the
    // modal it's nested in, instead of stacking on top of it. Standing up
    // a real modal-layer panel (many unrelated RPC deps) isn't
    // needed to exercise this — the behavior lives entirely in the shared
    // `Modal`/`modal-stack.ts` primitive, so a minimal outer `<Modal>`
    // standing in for that dialog is a faithful, much cheaper test of
    // the same mechanism.
    it("opening ProviderLoginPanel from inside another open Modal does not close that outer Modal", async () => {
        const [outerOpen, setOuterOpen] = createSignal(true);
        const [innerOpen, setInnerOpen] = createSignal(false);

        render(() => (
            <Modal open={outerOpen()} onClose={() => setOuterOpen(false)} ariaLabel="Outer dialog">
                <div>Outer content marker</div>
                <button onClick={() => setInnerOpen(true)}>Connect</button>
                {innerOpen() && <ProviderLoginPanel onClose={() => setInnerOpen(false)} />}
            </Modal>
        ));

        expect(screen.getByRole("dialog", { name: "Outer dialog" })).toBeInTheDocument();

        screen.getByText("Connect").click();

        // Both dialogs must be simultaneously present — the outer one must
        // NOT have been closed/replaced by the inner one opening.
        await waitFor(() => {
            expect(screen.getByRole("dialog", { name: "Connect Anthropic" })).toBeInTheDocument();
        });
        expect(screen.getByRole("dialog", { name: "Outer dialog" })).toBeInTheDocument();
        expect(screen.getByText("Outer content marker")).toBeInTheDocument();
    });
});
