// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The foreman's first words, drawn by AgentMux over its empty conversation: no model turn
 * (SPEC_FIRST_START_PROVIDER_THEN_FOREMAN_2026_12_28.md §3). A button is the person's message, sent by the
 * function the composer sends with.
 */

import { createEffect, createMemo, createResource, createSignal, For, type JSX, Show } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { firstStartForeman, firstStartUnspoken, writeFirstStart } from "@/app/store/first-start-state";
import { getApi } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { hostLacks } from "@/util/host-caps";

import type { DocumentNode } from "../../agent-model/node-types";
import { StartColumn } from "./StartColumn";

/** The tools the ready line names, by the name a person knows them by. */
const TOOLS = [
    { id: "git", name: "git" },
    { id: "node", name: "Node.js" },
];

const STARTS = [
    { id: "project", key: "firstStart.start.project", folder: true },
    { id: "new", key: "firstStart.start.new", folder: false },
    { id: "team", key: "firstStart.start.team", folder: false },
    { id: "around", key: "firstStart.start.around", folder: false },
] as const;

/** AgentMux's own lines in the pane (sign-in asked and answered) are written as markdown rows with this id. */
const NOTICE_ID_PREFIX = "system_notification_";

/** What AgentMux sent on its own (the start-up document). */
const sentByAgentMux = (n: DocumentNode) => n.type === "user_message" && !!(n.isStartup || n.system);

/** Nothing said yet, by the person or an agent: notices and errors do not count. */
export function nothingSaidYet(nodes: DocumentNode[]): boolean {
    return !nodes.some((n) => {
        if (n.type === "user_message") return !sentByAgentMux(n);
        if (n.type === "markdown") return !n.id.startsWith(NOTICE_ID_PREFIX);
        return n.type === "agent_message" || n.type === "jekt_message" || n.type === "tool";
    });
}

export interface ForemanGreetingProps {
    agentId: string;
    documentNodes: () => DocumentNode[];
    /** The conversation is still being read: it may not be empty. */
    loading: () => boolean;
    providerName: () => string;
    /** A sign-in that was checked and holds. Neither this nor `signedOut` while nothing is known. */
    signedIn: () => boolean;
    signedOut: () => boolean;
    send: (text: string) => unknown;
}

function Greeting(props: ForemanGreetingProps): JSX.Element {
    const [sent, setSent] = createSignal(false);
    // reactive-coverage: one-shot read when the greeting is drawn; it goes with the first message
    const [found] = createResource(async () => {
        const r = await RpcApi.ResolvePrereqsCommand(TabRpcClient, { tools: TOOLS.map((tool) => tool.id) });
        return TOOLS.filter((tool) => r.results.some((x) => x.tool === tool.id && x.found)).map((tool) => tool.name);
    });
    const ready = createMemo(() => {
        const signIn = t("firstStart.ready.signIn", { provider: props.providerName() });
        return t("firstStart.ready.line", { list: [signIn, ...(found.error ? [] : (found() ?? []))].join(", ") });
    });
    const off = () => sent() || props.signedOut();
    const start = async (words: string, folder: boolean) => {
        if (off()) return;
        let said = words;
        // With no folder window (AgentMux Web) the words go without a path and the foreman asks.
        if (folder && !hostLacks("nativeDialogs")) {
            const path = await getApi().showOpenFolderDialog(words);
            if (!path || off()) return;
            said = t("firstStart.start.projectIn", { path });
        }
        // Off while this send is under way, so two clicks are one message.
        setSent(true);
        try {
            await props.send(said);
        } finally {
            setSent(false);
        }
    };
    return (
        <div class="start-greeting" classList={{ "start-greeting--rows": props.documentNodes().some((n) => !sentByAgentMux(n)) }}>
            <StartColumn
                testId="foreman-greeting"
                title={t("firstStart.greeting.question")}
                lead={
                    <>
                        <p class="start-lead">{t("firstStart.greeting.hello")}</p>
                        <Show when={props.signedIn()}>
                            <p class="start-muted">{ready()}</p>
                        </Show>
                    </>
                }
            >
                <div class="start-two">
                    <For each={STARTS}>
                        {(s) => (
                            <Button disabled={off()} onClick={() => start(t(s.key), s.folder)} data-testid={`foreman-start-${s.id}`}>
                                {t(s.key)}
                            </Button>
                        )}
                    </For>
                </div>
            </StartColumn>
        </div>
    );
}

export function ForemanGreeting(props: ForemanGreetingProps): JSX.Element {
    const shown = () => firstStartForeman() === props.agentId && !props.loading() && nothingSaidYet(props.documentNodes());
    // The person has spoken: a later, fresh session gets its opening turn like any agent's (startupOnReady.ts).
    createEffect(() => {
        if (firstStartUnspoken() === props.agentId && !nothingSaidYet(props.documentNodes())) void writeFirstStart({ unspoken: "" });
    });
    return (
        <Show when={shown()}>
            <Greeting {...props} />
        </Show>
    );
}
