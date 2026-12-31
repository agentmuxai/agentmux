// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a click on a provider of the first start does: check what this computer lacks, install it at one
 * consent, make the foreman and open it in this pane, where its sign-in runs.
 */

import { type Accessor, createSignal, onCleanup } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { dropFirstStartAsk, firstStartState, writeFirstStart } from "@/app/store/first-start-state";
import type { AgentDefinition } from "@/app/store/rpc-api";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { createInstallSession, type InstallSession } from "@/element/install/install-session";
import { SystemStepTracker } from "@/element/install/system-steps";

import type { AgentViewModel } from "../agent/agent-model";
import { createPrereqs } from "../agent/components/agent-picker-prereqs";
import { createdAgentStub } from "../agent/components/created-agent-stub";
import type { MissingPrereq } from "../agent/components/create-panel-model";
import { cancelSignInRequest, requestSignIn } from "../agent/flows/sign-in-request";
import { checkProviderInstalled } from "../agent/install-check-cache";
import { agentInstallSession, isAgentInstalling, onAgentInstallDone, watchAgentInstall } from "../agent/install-sessions";
import { getProvider } from "../agent/providers";
import { type Choice, discardForeman, foremanFor, foremanTemplate, type MadeForeman } from "./first-start";

export type SetupPhase = "checking" | "needs" | "working" | "failed";

export interface FirstStartProps {
    model: AgentViewModel;
    agents: Accessor<AgentDefinition[]>;
}

async function cliFound(providerId: string): Promise<boolean> {
    const provider = getProvider(providerId);
    if (!provider) return false;
    const r = await checkProviderInstalled({
        providerId: provider.id,
        cliCommand: provider.cliCommand,
        npmPackage: provider.npmPackage || undefined,
    });
    return r.installed;
}

/** Installs the harness's CLI through the session every picker shares; false when it failed. */
function installCli(providerId: string): Promise<boolean> {
    return new Promise((resolve) => {
        const release = watchAgentInstall(providerId);
        const off = onAgentInstallDone(providerId, (ok) => {
            off();
            // Still watched while the session decides whether to raise a toast, which it does after its listeners.
            queueMicrotask(release);
            resolve(ok);
        });
        if (!isAgentInstalling(providerId)) void agentInstallSession(providerId).start();
    });
}

/** One install session for the system tools, run one tool at a time. srv asks before each command. */
function createToolInstaller(blockId: string): { session: InstallSession; install: (toolId: string) => Promise<boolean> } {
    let toolId = "";
    let done: (ok: boolean) => void = () => {};
    const session = createInstallSession({
        tracker: () => new SystemStepTracker({ name: toolId, needsElevation: false }),
        begin: () => RpcApi.ToolchainInstallSystemToolCommand(TabRpcClient, { toolId, blockId }),
        cancelOnDispose: false,
        onDone: (ok) => done(ok),
    });
    const install = (id: string) =>
        new Promise<boolean>((resolve) => {
            toolId = id;
            done = resolve;
            void session.start();
        });
    return { session, install };
}

/** Makes the foreman and launches it in this pane. The pane's own sign-in then runs, from the same click. */
async function openForeman(
    model: AgentViewModel,
    choice: Choice,
    template: AgentDefinition,
    made: MadeForeman,
    current: () => boolean,
): Promise<void> {
    const foreman = await foremanFor(choice.id, template, made);
    if (!current()) return;
    await writeFirstStart({ foreman: foreman.definitionId, unspoken: foreman.definitionId });
    requestSignIn(model.blockId);
    const launched = await model.launchAgentDefinition(createdAgentStub(template, foreman), {
        instanceName: foreman.name,
        agentType: "host",
        environment: "local",
        accountId: foreman.identityId,
        bundleId: foreman.memoryId,
    });
    if (!launched) {
        const why = model.launchError ?? model.nodejsError;
        model.launchError = null;
        model.nodejsError = null;
        throw new Error(why ?? t("firstStart.didNotStart", { name: choice.name }));
    }
    dropFirstStartAsk(model.blockId);
    await writeFirstStart({ state: "done" });
}

export function createFirstStartFlow(props: FirstStartProps) {
    const prereqs = createPrereqs();
    const tools = createToolInstaller(props.model.blockId);
    const [chosen, setChosen] = createSignal<Choice | null>(null);
    const [phase, setPhase] = createSignal<SetupPhase>("checking");
    const [missing, setMissing] = createSignal<MissingPrereq[]>([]);
    const [cliMissing, setCliMissing] = createSignal(false);
    const [error, setError] = createSignal("");
    let template: AgentDefinition | undefined;
    // Kept, so that Try again does not make a second one.
    const made: MadeForeman = {};
    // Back, or the pane closing, ends the run that is under way.
    let run = 0;
    onCleanup(() => run++);

    const fail = (e: unknown, mine: number) => {
        cancelSignInRequest(props.model.blockId);
        if (mine !== run) return;
        setError(e instanceof Error ? e.message : String(e));
        setPhase("failed");
    };

    const installTools = async (mine: number) => {
        const tried = new Set<string>();
        for (;;) {
            const next = missing().find((m) => !tried.has(m.tool));
            if (!next || mine !== run) break;
            tried.add(next.tool);
            if (!(await tools.install(next.tool))) throw new Error(t("firstStart.installFailed", { name: next.label }));
            setMissing(await prereqs.prereqsFor(template!, true));
        }
        const left = missing()[0];
        if (left) throw new Error(t("firstStart.installFailed", { name: left.label }));
    };

    const go = async () => {
        const choice = chosen();
        if (!choice) return;
        const mine = run;
        setPhase("working");
        setError("");
        try {
            await installTools(mine);
            if (mine !== run) return;
            if (cliMissing()) {
                if (!(await installCli(choice.id))) throw new Error(t("firstStart.installFailed", { name: getProvider(choice.id)!.displayName }));
                setCliMissing(false);
            }
            if (mine === run) await openForeman(props.model, choice, template!, made, () => mine === run);
        } catch (e) {
            fail(e, mine);
        }
    };

    /** A row was clicked. With everything there it goes straight on to the sign-in. */
    const pick = async (choice: Choice) => {
        const mine = ++run;
        setChosen(choice);
        setPhase("checking");
        setError("");
        try {
            template = foremanTemplate(props.agents(), choice.id);
            if (!template) throw new Error(t("firstStart.didNotStart", { name: choice.name }));
            setMissing(await prereqs.prereqsFor(template, true));
            setCliMissing(!(await cliFound(choice.id)));
            if (mine !== run) return;
            if (missing().length === 0 && !cliMissing()) await go();
            else setPhase("needs");
        } catch (e) {
            fail(e, mine);
        }
    };

    const back = () => {
        run++;
        setChosen(null);
    };
    const skip = async () => {
        run++;
        dropFirstStartAsk(props.model.blockId);
        await discardForeman(made).catch((e) => console.warn("[first-start] the unused foreman stayed", e));
        // Asked for from the palette on an install that never had it, there is no skip to record.
        if (firstStartState() === "pending") await writeFirstStart({ state: "skipped" });
    };

    return { chosen, phase, missing, cliMissing, error, toolSession: tools.session, pick, go, back, skip };
}

export type FirstStartFlow = ReturnType<typeof createFirstStartFlow>;
