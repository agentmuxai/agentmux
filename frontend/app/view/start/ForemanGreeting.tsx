// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The foreman's first words, drawn by AgentMux over its empty conversation: no model turn
 * (SPEC_FIRST_START_PROVIDER_THEN_FOREMAN_2026_12_28.md §3). A button is the person's message, sent by the
 * function the composer sends with.
 */

import { createMemo, createResource, createSignal, For, type JSX, Show } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { firstStartForeman } from "@/app/store/first-start-state";
import { getApi } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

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

/** Nothing said yet: what AgentMux sent on its own (the start-up document) does not count. */
export function nothingSaidYet(nodes: DocumentNode[]): boolean {
    return !nodes.some((n) => (n.type === "user_message" && !n.isStartup && !n.system) || n.type === "markdown");
}

export interface ForemanGreetingProps {
    agentId: string;
    documentNodes: () => DocumentNode[];
    /** The conversation is still being read: it may not be empty. */
    loading: () => boolean;
    providerName: () => string;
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
        if (folder) {
            // No folder window here (AgentMux Web): the words go without a path and the foreman asks.
            const path = await getApi()
                .showOpenFolderDialog(words)
                .catch(() => "");
            if (path === null || off()) return;
            if (path) said = t("firstStart.start.projectIn", { path });
        }
        setSent(true);
        props.send(said);
    };
    return (
        <div class="start-greeting">
            <StartColumn
                testId="foreman-greeting"
                title={t("firstStart.greeting.question")}
                lead={
                    <>
                        <p class="start-lead">{t("firstStart.greeting.hello")}</p>
                        <Show when={!props.signedOut()}>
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
    return (
        <Show when={shown()}>
            <Greeting {...props} />
        </Show>
    );
}
