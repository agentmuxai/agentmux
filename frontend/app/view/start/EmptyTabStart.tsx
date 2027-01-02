// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What an empty tab offers: a box for the foreman, two or three things to ask it, and ways to start
 * (SPEC_FRIENDLY_START_2026_12_31.md §2, §2.1, §3). The words are the person's own: the foreman's pane sends them.
 */

import { createEffect, createSignal, createUniqueId, For, type JSX, Match, onCleanup, Show, Switch } from "solid-js";

import { Button, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createBlock } from "@/app/store/block-layout-actions";
import { firstStartOffered, firstStartUnspoken } from "@/app/store/first-start-state";
import { pushNotification } from "@/app/store/flash-notifications";
import { atoms, getApi, MOS } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { caretInEditableOutsidePanes, focusWhenRendered } from "@/util/focusutil";
import { hostLacks } from "@/util/host-caps";

import {
    askForeman,
    chooseAi,
    foreman,
    type Foreman,
    goToForeman,
    loadForeman,
    openWidget,
    runtimeOf,
    signInForeman,
} from "./empty-tab";
import { EMPTY_TAB_SETTING, emptyTabStartOn } from "@/app/store/empty-tab-setting";
import { CHOICES } from "./first-start";
import { PickUp } from "./PickUp";
import { StartColumn } from "./StartColumn";
import { catchingTyping, draftOf, endTyping, setDraft } from "@/app/store/tab-draft";

/** With nothing done yet the foreman has nothing to report, so the offers differ. */
const FIRST_ASKS = ["firstStart.start.project", "firstStart.start.new", "firstStart.start.around"] as const;
const LATER_ASKS = ["emptyTab.catchUp", "firstStart.start.new"] as const;

function limitLine(provider: string, resetsAt: number | undefined): string {
    if (!resetsAt) return t("emptyTab.limit", { provider });
    const time = new Date(resetsAt).toLocaleString(undefined, { weekday: "short", hour: "numeric", minute: "2-digit" });
    return t("emptyTab.limitUntil", { provider, time });
}

function sayNotSent(words: string): void {
    pushNotification({
        icon: "fa-triangle-exclamation",
        title: t("emptyTab.notSentGone"),
        message: words,
        timestamp: new Date().toISOString(),
        type: "error",
        expiration: Date.now() + 30_000,
    });
}

/** `off`: the screen was switched off. Else a pane took the tab. */
function sayKept(words: string, off: boolean): void {
    pushNotification({
        icon: "fa-keyboard",
        title: t(off ? "emptyTab.keptOff" : "emptyTab.kept"),
        message: words,
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: Date.now() + 8000,
    });
}

/** The screen can appear under a person typing in the window's own chrome (a tab's name), when the last pane closes by
 *  itself: the caret stays there. Not for a tab they just asked for. */
const typingElsewhere = (): boolean => caretInEditableOutsidePanes() && !catchingTyping();

/** Why the foreman can't answer now, and the ways out. Said to a screen reader as it changes, and with the box (`id`):
 *  Enter does nothing while the limit is used up. */
function AiState(props: {
    id: string;
    who: Foreman;
    provider: string;
    signedOut: boolean;
    limited: boolean;
    resetsAt?: number;
}): JSX.Element {
    return (
        <div class="start-state" id={props.id} role="status">
            <Show when={props.signedOut}>
                <p class="start-muted">{t("emptyTab.signedOut", { provider: props.provider })}</p>
                <div class="start-links">
                    <Button variant="link" onClick={() => signInForeman(props.who)}>
                        {t("emptyTab.signIn")}
                    </Button>
                    <Button variant="link" onClick={() => goToForeman(props.who)}>
                        {t("emptyTab.useAnother")}
                    </Button>
                </div>
            </Show>
            <Show when={props.limited}>
                <p class="start-muted">{limitLine(props.provider, props.resetsAt)}</p>
                <Button variant="link" onClick={() => goToForeman(props.who)}>
                    {t("emptyTab.useAnother")}
                </Button>
            </Show>
        </div>
    );
}

function ForemanBox(props: { tabId: string; who: Foreman }): JSX.Element {
    const words = () => draftOf(props.tabId);
    const [busy, setBusy] = createSignal(false);
    let sending: string | undefined;
    const stateId = createUniqueId();
    const [failed, setFailed] = createSignal(false);
    const row = () => runtimeOf(props.who.agent_id);
    const provider = () => CHOICES.find((c) => c.id === row()?.provider)?.name ?? row()?.provider ?? "";
    const limited = () => row()?.detail === "usage_limit";
    const signedOut = () => row()?.detail === "needs_login";
    const typed = (value: string) => setDraft(props.tabId, value);
    let box: HTMLInputElement | undefined;
    let gone = false;
    // Each time the tab comes on screen, and when the box appears on it.
    createEffect(() => {
        if (atoms.activeTabId() !== props.tabId) return;
        focusWhenRendered(() => (atoms.activeTabId() === props.tabId && !typingElsewhere() ? box : undefined));
    });
    // A pane that takes this tab, or the screen switched off, hides the box: say the words are kept. Not those on their way.
    onCleanup(() => {
        gone = true;
        const tab = MOS.getObjectValue<Tab>(MOS.makeORef("tab", props.tabId));
        const left = draftOf(props.tabId);
        const off = !emptyTabStartOn();
        if (!left.trim() || left.trim() === sending || (!off && !tab?.blockids?.length)) return;
        sayKept(left, off);
    });
    // The tab is no longer empty once the foreman opens in it, so this box may be gone when the answer comes.
    const hand = async (text: string): Promise<boolean> => {
        if (!text || busy() || limited()) return false;
        setBusy(true);
        setFailed(false);
        sending = text;
        const ok = await askForeman(props.who, text, signedOut()).finally(() => setBusy(false));
        sending = undefined;
        setFailed(!ok);
        // The foreman opening here takes the box away, and the line under it with it.
        if (!ok && gone) sayNotSent(text);
        return ok;
    };
    const submit = async (e: Event) => {
        e.preventDefault();
        const sent = words();
        // Words typed while it was on its way stay.
        if ((await hand(sent.trim())) && words() === sent) typed("");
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
                    aria-describedby={stateId}
                    data-testid="empty-tab-box"
                    ref={(el: HTMLInputElement) => (box = el)}
                    onFocus={endTyping}
                />
                <Button type="submit" tone="accent" icon="arrow-right" disabled={busy() || limited()}>
                    {t("emptyTab.ask")}
                </Button>
            </form>
            <AiState
                id={stateId}
                who={props.who}
                provider={provider()}
                signedOut={signedOut()}
                limited={limited()}
                resetsAt={row()?.resets_at}
            />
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
                <Button variant="link" icon="robot" onClick={() => openWidget("agent")}>
                    {t("emptyTab.newAgent")}
                </Button>
                <Button variant="link" icon="folder-open" onClick={openFolder}>
                    {t("emptyTab.openFolder")}
                </Button>
                <Button variant="link" icon="terminal" onClick={() => openWidget("terminal")}>
                    {t("emptyTab.terminal")}
                </Button>
                <Button variant="link" icon="globe" onClick={() => openWidget("browser")}>
                    {t("emptyTab.browser")}
                </Button>
            </div>
            <Button variant="link" class="start-hide" onClick={hide}>
                {t("emptyTab.hide")}
            </Button>
            {props.identity}
        </div>
    );
}

/** `identity`: the `user@host` and version lines an empty tab has always shown. */
export function EmptyTabStart(props: { tabId: string; identity: JSX.Element }): JSX.Element {
    createEffect(() => {
        if (atoms.activeTabId() !== props.tabId) return;
        // The pane left behind may still hold the keyboard.
        const held = document.activeElement as HTMLElement | null;
        if (!held?.closest('[role="dialog"]') && !typingElsewhere()) held?.blur();
        // Read again each time the tab comes on screen: the agents may have changed since.
        void loadForeman();
    });
    // No box to wait for: give the keys back at once.
    createEffect(() => {
        if (atoms.activeTabId() === props.tabId && foreman() === null) endTyping();
    });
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
            <PickUp tabId={props.tabId} />
        </StartColumn>
    );
}
