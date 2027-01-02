// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What an empty tab offers: a box for the foreman, two or three things to ask it, and ways to start
 * (SPEC_FRIENDLY_START_2026_12_31.md §2, §2.1, §3). The words are the person's own: the foreman's pane sends them.
 */

import { createSignal, For, type JSX, Match, onMount, Show, Switch } from "solid-js";

import { Button, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createBlock } from "@/app/store/block-layout-actions";
import { firstStartOffered, firstStartUnspoken } from "@/app/store/first-start-state";
import { atoms, getApi } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { hostLacks } from "@/util/host-caps";

import {
    askForeman,
    chooseAi,
    EMPTY_TAB_SETTING,
    foreman,
    type Foreman,
    goToForeman,
    loadForeman,
    openWidget,
    runtimeOf,
    signInForeman,
} from "./empty-tab";
import { CHOICES } from "./first-start";
import { PickUp } from "./PickUp";
import { StartColumn } from "./StartColumn";

/** Words not yet delivered, by tab: kept while the tab is open, gone with a restart. */
const drafts = new Map<string, string>();

/** With nothing done yet the foreman has nothing to report, so the offers differ. */
const FIRST_ASKS = ["firstStart.start.project", "firstStart.start.new", "firstStart.start.around"] as const;
const LATER_ASKS = ["emptyTab.catchUp", "firstStart.start.new"] as const;

function limitLine(provider: string, resetsAt: number | undefined): string {
    if (!resetsAt) return t("emptyTab.limit", { provider });
    const time = new Date(resetsAt).toLocaleString(undefined, { weekday: "short", hour: "numeric", minute: "2-digit" });
    return t("emptyTab.limitUntil", { provider, time });
}

function ForemanBox(props: { tabId: string; who: Foreman }): JSX.Element {
    const [words, setWords] = createSignal(drafts.get(props.tabId) ?? "");
    const [busy, setBusy] = createSignal(false);
    const [failed, setFailed] = createSignal(false);
    const row = () => runtimeOf(props.who.agent_id);
    const provider = () => CHOICES.find((c) => c.id === row()?.provider)?.name ?? row()?.provider ?? "";
    const limited = () => row()?.detail === "usage_limit";
    const signedOut = () => row()?.detail === "needs_login";
    const typed = (value: string) => {
        drafts.set(props.tabId, value);
        setWords(value);
    };
    // The tab is no longer empty once the foreman opens in it, so this box may be gone when the answer comes.
    const hand = async (text: string): Promise<boolean> => {
        if (!text || busy() || limited()) return false;
        setBusy(true);
        setFailed(false);
        const ok = await askForeman(props.who, text, signedOut()).finally(() => setBusy(false));
        setFailed(!ok);
        return ok;
    };
    const submit = async (e: Event) => {
        e.preventDefault();
        if (await hand(words().trim())) {
            drafts.delete(props.tabId);
            setWords("");
        }
    };
    const ask = async (key: (typeof FIRST_ASKS)[number] | (typeof LATER_ASKS)[number]) => {
        // With no folder window (AgentMux Web) the words go without a path and the foreman asks.
        if (key !== "firstStart.start.project" || hostLacks("nativeDialogs")) return void (await hand(t(key)));
        const path = await getApi().showOpenFolderDialog(t(key));
        if (path) await hand(t("firstStart.start.projectIn", { path }));
    };
    return (
        <>
            <form class="start-ask" onSubmit={submit}>
                <TextInput
                    value={words()}
                    onInput={(e) => typed(e.currentTarget.value)}
                    placeholder={t("emptyTab.placeholder")}
                    aria-label={t("emptyTab.placeholder")}
                    data-testid="empty-tab-box"
                    ref={(el: HTMLInputElement) => queueMicrotask(() => atoms.activeTabId() === props.tabId && el.focus())}
                />
                <Button type="submit" tone="accent" disabled={busy() || limited()}>
                    {t("emptyTab.ask")}
                </Button>
            </form>
            <Show when={signedOut()}>
                <p class="start-muted">{t("emptyTab.signedOut", { provider: provider() })}</p>
                <div class="start-links">
                    <Button variant="link" onClick={() => signInForeman(props.who)}>
                        {t("emptyTab.signIn")}
                    </Button>
                    <Button variant="link" onClick={() => goToForeman(props.who)}>
                        {t("emptyTab.useAnother")}
                    </Button>
                </div>
            </Show>
            <Show when={limited()}>
                <p class="start-muted">{limitLine(provider(), row()?.resets_at)}</p>
                <Button variant="link" onClick={() => goToForeman(props.who)}>
                    {t("emptyTab.useAnother")}
                </Button>
            </Show>
            <Show when={failed()}>
                <p class="start-failure" role="alert">
                    {t("emptyTab.notSent")}
                </p>
            </Show>
            <div class="start-asks">
                <For each={firstStartUnspoken() === props.who.agent_id ? FIRST_ASKS : LATER_ASKS}>
                    {(key) => (
                        <Button disabled={busy() || limited()} onClick={() => ask(key)}>
                            {t(key)}
                        </Button>
                    )}
                </For>
            </div>
        </>
    );
}

async function openFolder(): Promise<void> {
    if (hostLacks("nativeDialogs")) return void (await createBlock({ meta: { view: "files" } }));
    const path = await getApi().showOpenFolderDialog(t("emptyTab.openFolder"));
    if (path) await createBlock({ meta: { view: "files", "files:path": path } });
}

function Foot(props: { identity: JSX.Element }): JSX.Element {
    const hide = () => RpcApi.SetConfigCommand(TabRpcClient, { [EMPTY_TAB_SETTING]: false } as SettingsType);
    return (
        <div class="start-foot">
            <div class="start-links">
                <Button variant="link" onClick={() => openWidget("agent")}>
                    {t("emptyTab.newAgent")}
                </Button>
                <Button variant="link" onClick={openFolder}>
                    {t("emptyTab.openFolder")}
                </Button>
                <Button variant="link" onClick={() => openWidget("terminal")}>
                    {t("emptyTab.terminal")}
                </Button>
                <Button variant="link" onClick={() => openWidget("browser")}>
                    {t("emptyTab.browser")}
                </Button>
            </div>
            <Button variant="link" onClick={hide}>
                {t("emptyTab.hide")}
            </Button>
            {props.identity}
        </div>
    );
}

/** `identity`: the `user@host` and version lines an empty tab has always shown. */
export function EmptyTabStart(props: { tabId: string; identity: JSX.Element }): JSX.Element {
    // reactive-coverage: one-shot read as the tab is drawn; the next empty tab reads again
    onMount(() => void loadForeman());
    return (
        <StartColumn testId="empty-tab-start" title={t("firstStart.greeting.question")} links={<Foot identity={props.identity} />}>
            <Switch>
                <Match when={foreman()}>{(who) => <ForemanBox tabId={props.tabId} who={who()} />}</Match>
                <Match when={foreman() === null && firstStartOffered()}>
                    <Button tone="accent" onClick={chooseAi}>
                        {t("emptyTab.chooseAi")}
                    </Button>
                </Match>
            </Switch>
            <PickUp />
        </StartColumn>
    );
}
