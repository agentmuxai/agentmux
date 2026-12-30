// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What opens under the AgentMux tile (docs/specs/SPEC_CONNECTORS_AGENTMUX_TILE_2026_12_28.md): a row per thing an
// AgentMux account gives, each with its state and one button, then the account. No row has a sign-in of its own: there
// is one, and a row that waits on it starts it. The rows state and point; each thing is set up where it already is.

import { createEffect, createMemo, createSignal, createUniqueId, on, Show, type Accessor, type JSX } from "solid-js";

import { tip } from "@/app/element/tip";
import { Button, type StatusTone } from "@/app/element/ui";
import { CopyableErrorMessage } from "@/app/errors/CopyableErrorMessage";
import { t } from "@/app/i18n/i18n";
import { accountSignInOffered } from "@/app/store/server-caps";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { MuxBusSignIn, type MuxBusController } from "@/app/view/accounts/AgentMuxConnectPanel";
import { MuxBusKeyringUnlock } from "@/app/view/accounts/muxbus-keyring-unlock";
import { muxbusSignInEndingSoon } from "@/app/view/accounts/muxbus-session";
import { MuxBusSignOutButton } from "@/app/view/accounts/muxbus-sign-out";
import { isBrokeredGithub } from "@/app/view/accounts/oauth-account-state";
import type { Account } from "@/app/view/identity/identity-model";
import { openSettingsAt } from "@/app/view/settings/open-settings";
import { muxbusDelivery, muxbusOnlyLocked } from "@/store/muxbus-delivery";
import { ProviderLogo } from "@/element/ProviderLogo";
import { accountState, type ConnectorEntry } from "./connector-entries";
import "./agentmux-details.scss";
import { TileAccountWho, tileChevron, TileRow, type OpenRow, type TileRowAction } from "./tile-parts";

interface AgentMuxDetailsProps {
    /** The AgentMux tile, read live. */
    entry: Accessor<ConnectorEntry>;
    muxbus: MuxBusController;
    /** Every stored account: the GitHub row counts those that act through AgentMux's App. */
    accounts: Accessor<Account[]>;
    openGithub: () => void;
    openAssistants: () => void;
    /** The section holding this tile is the one showing: the pane keeps its other sections mounted. */
    onScreen: Accessor<boolean>;
    /** The rows and Details that are open, held by the pane so that a rebuilt panel keeps them. */
    openRows: Accessor<ReadonlySet<OpenRow>>;
    toggleRow: (row: OpenRow) => void;
}

/** What the one sign-in is like now. Every row and the account line read it, so they can't disagree. */
type Phase = "ok" | "lapsed" | "locked" | "workspace";

const PHASE_WORDS = {
    ok: () => t("connectors.state.connected"),
    lapsed: () => t("connectors.state.needsSignIn"),
    locked: () => t("connectors.state.keyringLocked"),
    workspace: () => t("connectors.state.fromWorkspace"),
} satisfies Record<Phase, () => string>;

/** The assistants connected to this AgentMux, read when the rows can say them: `null` before, `false` if unreadable. */
function useAssistantNames(wanted: Accessor<boolean>): Accessor<string[] | false | null> {
    const [names, setNames] = createSignal<string[] | false | null>(null);
    // A memo: each read of the status is a new object, and only a change of the answer asks the Cloud again.
    const asked = createMemo(wanted);
    let latest = 0;
    createEffect(
        on(asked, (yes) => {
            if (!yes) return;
            const mine = ++latest;
            const show = (next: string[] | false) => mine === latest && setNames(next);
            void RpcApi.ListAssistantsCommand(TabRpcClient, null)
                .then((list) => show([...new Set(list.assistants.map((a) => a.name))]))
                .catch(() => show(false));
        })
    );
    return names;
}

/** The GitHub row's state: the accounts that act through AgentMux's App, and whether any of them has lapsed. */
function githubState(accounts: readonly Account[]): string {
    const brokered = accounts.filter(isBrokeredGithub);
    const lapsed = brokered.filter((a) => ["warn", "error"].includes(accountState(a).tone)).length;
    const working = brokered.length - lapsed;
    const parts = [
        working > 0 ? t("connectors.agentmux.onFor", { count: working }) : "",
        lapsed > 0 ? t("connectors.state.alsoSignIn", { count: lapsed }) : "",
    ].filter(Boolean);
    return parts.length > 0 ? parts.join(" · ") : t("connectors.google.off");
}

/** The account: its address and state, what the sign-in is under Details, and Sign out. */
function AccountBlock(props: {
    muxbus: MuxBusController;
    phase: Phase;
    who: string;
    /** Its Details are open. */
    open: boolean;
    onToggle: () => void;
}): JSX.Element {
    const detailsId = createUniqueId();
    const tone = (): StatusTone => (props.phase === "ok" || props.phase === "workspace" ? "ok" : "warn");
    const gateway = () => props.muxbus.status()?.gateway?.label;
    const endsOn = () => {
        const at = props.muxbus.status()?.signInEndsAt;
        return at ? new Date(at * 1000).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" }) : null;
    };
    const field = (label: string, value: string) => (
        <div class="identity-detail-field">
            <span class="identity-detail-label">{label}</span>
            <span class="identity-detail-value">{value}</span>
        </div>
    );
    return (
        <div class="tile-account">
            <div class="tile-account-line">
                <TileAccountWho
                    mark={<ProviderLogo provider="agentmux" size={16} />}
                    who={props.who}
                    tone={tone()}
                    word={PHASE_WORDS[props.phase]()}
                />
                <Show when={props.phase !== "ok"}>
                    <span class="tile-account-state">{PHASE_WORDS[props.phase]()}</span>
                </Show>
                <Button
                    variant="link"
                    class="tile-account-details-toggle"
                    aria-expanded={props.open}
                    aria-controls={detailsId}
                    onClick={props.onToggle}
                >
                    {tileChevron(props.open)}
                    {t("connectors.google.details")}
                </Button>
                {/* A locked keyring can't delete the sign-in: Unlock stands here until it is open. */}
                <Show when={props.phase === "ok" || props.phase === "lapsed"}>
                    <span class="tile-account-actions" {...tip(t("connectors.agentmux.signOutStops"))}>
                        <MuxBusSignOutButton muxbus={props.muxbus} />
                    </span>
                </Show>
            </div>
            <Show when={props.phase === "locked"}>
                <div class="agentmux-block">
                    <MuxBusKeyringUnlock withLine />
                </div>
            </Show>
            <Show when={props.open}>
                <div class="identity-account-panel" id={detailsId}>
                    <Show when={gateway()}>{(g) => field(t("connectors.agentmux.gateway"), g())}</Show>
                    <Show when={endsOn()}>{(d) => field(t("connectors.agentmux.signInEnds"), d())}</Show>
                    <Show when={props.phase !== "workspace"}>
                        <div class="identity-detail-hint">{t("connectors.agentmux.signOutStops")}</div>
                    </Show>
                </div>
            </Show>
        </div>
    );
}

/** A row per thing the account gives. */
function ServiceRows(props: AgentMuxDetailsProps & { phase: Phase }): JSX.Element {
    // The rows that read the sign-in say what is wrong with it, instead of what they hold.
    const broken = () => (props.phase === "lapsed" || props.phase === "locked" ? PHASE_WORDS[props.phase]() : null);
    // Not in a workspace: the list needs a person's sign-in, which it doesn't have. Asked again on coming back to the
    // tile, where an assistant may have been connected or removed meanwhile.
    const assistants = useAssistantNames(() => props.phase === "ok" && props.onScreen());

    const signInAction = (row: string): TileRowAction => ({
        text: t("connectors.agentmux.signIn"),
        name: t("connectors.agentmux.signInName", { service: row }),
        accent: true,
        disabled: props.muxbus.loading(),
        onPress: () => void props.muxbus.connect(),
    });
    /** A lapsed sign-in comes first on every row; else the row's own button. */
    const action = (row: string, text: string, press: () => void): TileRowAction =>
        props.phase === "lapsed"
            ? signInAction(row)
            : { text, name: t("connectors.agentmux.actionName", { action: text, service: row }), onPress: press };

    /** The link is on its way back: srv says so, or the token has expired and renews itself. */
    const reconnecting = () =>
        muxbusDelivery()?.state === "reconnecting" || props.muxbus.status()?.valid === false;
    const messagesState = () => {
        if (props.phase === "workspace") return t("connectors.agentmux.notHere");
        if (broken()) return broken()!;
        return reconnecting() ? t("connectors.agentmux.reconnecting") : t("connectors.agentmux.on");
    };
    const assistantsState = () => {
        if (props.phase === "workspace") return t("connectors.agentmux.notHere");
        if (broken()) return broken()!;
        const names = assistants();
        if (names === null) return t("connectors.state.checking");
        if (names === false) return t("connectors.agentmux.unread");
        return names.length > 0 ? names.join(", ") : t("connectors.agentmux.noneConnected");
    };

    const messages = () => t("connectors.agentmux.messages");
    const github = () => "GitHub";
    const assistantsName = () => t("deeplinks.places.connectors.assistants");

    return (
        <div class="tile-rows">
            <TileRow
                data-agentmux-row="messages"
                icon={<i class="fa-solid fa-envelopes-bulk" aria-hidden="true" />}
                name={messages()}
                state={messagesState()}
                open={props.openRows().has("messages")}
                onToggle={() => props.toggleRow("messages")}
                action={
                    props.phase === "workspace"
                        ? null
                        : action(messages(), t("connectors.google.manage"), () => void openSettingsAt("devices"))
                }
            >
                <div class="identity-detail-hint">{t("connectors.agentmux.messagesAbout")}</div>
            </TileRow>
            <TileRow
                data-agentmux-row="github"
                icon={<i class="fa-solid fa-code-branch" aria-hidden="true" />}
                name={github()}
                state={broken() ?? githubState(props.accounts())}
                open={props.openRows().has("github")}
                onToggle={() => props.toggleRow("github")}
                action={action(github(), t("connectors.agentmux.open"), props.openGithub)}
            >
                <div class="identity-detail-hint">{t("connectors.agentmux.githubAbout")}</div>
            </TileRow>
            <TileRow
                data-agentmux-row="assistants"
                icon={<i class="fa-solid fa-robot" aria-hidden="true" />}
                name={assistantsName()}
                state={assistantsState()}
                open={props.openRows().has("assistants")}
                onToggle={() => props.toggleRow("assistants")}
                action={
                    props.phase === "workspace"
                        ? null
                        : action(assistantsName(), t("connectors.agentmux.open"), props.openAssistants)
                }
            >
                <div class="identity-detail-hint">{t("connectors.agentmux.assistantsAbout")}</div>
            </TileRow>
        </div>
    );
}

export function AgentMuxDetails(props: AgentMuxDetailsProps): JSX.Element {
    const phase = (): Phase => {
        if (!accountSignInOffered()) return "workspace";
        if (props.entry().control === "unlock" || muxbusOnlyLocked(muxbusDelivery())) return "locked";
        return props.entry().control === "reconnect" ? "lapsed" : "ok";
    };
    // The notice that the sign-in is about to end opens this card, so it is offered again while it is still good.
    const offersSignIn = () => phase() === "lapsed" || (phase() === "ok" && muxbusSignInEndingSoon(props.muxbus.status(), Date.now()));
    return (
        <div class="agentmux-details">
            <Show when={props.muxbus.error()}>
                {(why) => <CopyableErrorMessage class="identity-form-error" message={why()} />}
            </Show>
            <div class="identity-detail-section">{t("connectors.google.services")}</div>
            <ServiceRows {...props} phase={phase()} />
            <div class="identity-detail-section">{t("connectors.agentmux.account")}</div>
            <AccountBlock
                muxbus={props.muxbus}
                phase={phase()}
                who={props.muxbus.status()?.email || muxbusDelivery()?.account_email || "AgentMux Cloud"}
                open={props.openRows().has("account")}
                onToggle={() => props.toggleRow("account")}
            />
            {/* The ways in, and the wait with its Cancel: a row's Sign in starts the same one. */}
            <Show when={offersSignIn()}>
                <div class="agentmux-block">
                    <MuxBusSignIn muxbus={props.muxbus} label={t("signin.signInAgain")} />
                </div>
            </Show>
        </div>
    );
}
