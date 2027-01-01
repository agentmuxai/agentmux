// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The full-page cover while a Headless server upgrades itself, from the moment it is restarting until the new version
// answers (store/headless-upgrade.ts says when and what): this tab then reloads by itself. When the new version did not
// start, it says so, with the reason the server has, and the old version is running again. Any other open Headless page, and
// any AgentMux Web page, gets the same cover when its connection is down (after a short grace), when it was signed out,
// or when it cannot rejoin the server that answers.

import { createEffect, createMemo, Match, onCleanup, Switch, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { Button } from "@/app/element/ui";
import { appUpdate, clearStaleRestarting, loadAppUpdate, releaseDownload } from "@/app/store/app-update";
import {
    actOnProbeVersion,
    actOnServer,
    actOnVersion,
    dismissUpgradeNote,
    probeVersion,
    pulseClock,
    RECONNECT_GRACE_MS,
    refreshOnFreshServer,
    serverAnswering,
    startWatching,
    upgradeView,
    type View,
} from "@/app/store/headless-upgrade";
import { serverCapIs } from "@/app/store/server-caps";
import { freshSrvVersion, srvLinkDown } from "@/app/store/srv-info";
import { retryWS } from "@/app/store/ws";
import { getApi } from "@/util/app-api";
import "./UpgradeOverlay.scss";

const reloadAction = () => ({ label: t("headlessUpgrade.reload"), onClick: () => getApi().reloadWindow() });

function permissionHint(platform: string): string | null {
    if (platform === "win32") return t("headlessUpgrade.permission.win32");
    if (platform === "darwin") return t("headlessUpgrade.permission.darwin");
    return null;
}

function OverlayCard(props: {
    role: "alert" | "alertdialog";
    title: string;
    children?: JSX.Element;
    action?: { label: string; onClick: () => void };
}): JSX.Element {
    return (
        <div class="headless-upgrade-overlay" role={props.role} aria-live={props.role === "alert" ? "polite" : "assertive"}>
            <div class="headless-upgrade-card">
                <div class="headless-upgrade-title">{props.title}</div>
                {props.children}
                {props.action ? (
                    <div class="headless-upgrade-actions">
                        <Button onClick={props.action.onClick}>{props.action.label}</Button>
                    </div>
                ) : null}
            </div>
        </div>
    );
}

function UpgradingCard(props: { to: string; step: string; platform: string }): JSX.Element {
    const hint = () => permissionHint(props.platform);
    return (
        <OverlayCard role="alert" title={t("headlessUpgrade.title", { version: props.to })}>
            <div class="headless-upgrade-step">{t(`headlessUpgrade.step.${props.step}`)}</div>
            <div class="headless-upgrade-hint">{t("headlessUpgrade.hint")}</div>
            {hint() ? <div class="headless-upgrade-hint">{hint()}</div> : null}
        </OverlayCard>
    );
}

function SignedOutCard(props: { to: string }): JSX.Element {
    return (
        <OverlayCard
            role="alertdialog"
            title={t("headlessUpgrade.signedOut", { version: props.to })}
            action={{ label: t("headlessUpgrade.signIn"), onClick: () => getApi().reloadWindow() }}
        />
    );
}

function StalledCard(props: { to: string; answering: string | null }): JSX.Element {
    const reason = () =>
        props.answering
            ? t("headlessUpgrade.stalledAnswering", { version: props.answering })
            : t("headlessUpgrade.stalledSilent");
    return (
        <OverlayCard role="alertdialog" title={t("headlessUpgrade.stalled", { version: props.to })} action={reloadAction()}>
            <div class="headless-upgrade-reason">{reason()}</div>
        </OverlayCard>
    );
}

function RolledBackCard(props: { from: string; reason: string | null }): JSX.Element {
    return (
        <OverlayCard
            role="alertdialog"
            title={t("headlessUpgrade.rolledBack", { from: props.from })}
            action={{ label: t("headlessUpgrade.close"), onClick: dismissUpgradeNote }}
        >
            {props.reason ? <div class="headless-upgrade-reason">{props.reason}</div> : null}
        </OverlayCard>
    );
}

/** A workspace can be stopped while its page is open, and this page can't tell that from a lost network: its words say so. */
const mayHaveStopped = () => serverCapIs("lifecycle.stop", "cloud-stops");

function ReconnectingCard(): JSX.Element {
    return (
        <OverlayCard role="alert" title={t(mayHaveStopped() ? "reconnect.workspaceTitle" : "reconnect.title")}>
            <div class="headless-upgrade-hint">{t(mayHaveStopped() ? "reconnect.workspaceHint" : "reconnect.hint")}</div>
        </OverlayCard>
    );
}

function SignedOutRestartCard(props: { answering: string | null }): JSX.Element {
    const reason = () =>
        props.answering
            ? t("reconnect.signedOutAnswering", { version: props.answering })
            : t("reconnect.signedOutUnknown");
    return (
        <OverlayCard role="alertdialog" title={t("reconnect.signedOut")} action={reloadAction()}>
            <div class="headless-upgrade-reason">{reason()}</div>
        </OverlayCard>
    );
}

function UnreachableCard(props: { answering: string | null }): JSX.Element {
    const reason = () => {
        if (props.answering) return t("headlessUpgrade.stalledAnswering", { version: props.answering });
        return t(mayHaveStopped() ? "reconnect.workspaceSilent" : "headlessUpgrade.stalledSilent");
    };
    return (
        <OverlayCard
            role="alertdialog"
            title={t(mayHaveStopped() ? "reconnect.workspaceUnreachable" : "reconnect.unreachable")}
            action={reloadAction()}
        >
            <div class="headless-upgrade-reason">{reason()}</div>
        </OverlayCard>
    );
}

function VersionMismatchCard(props: { server: string }): JSX.Element {
    return (
        <OverlayCard
            role="alertdialog"
            title={t("reconnect.versionMismatch", { version: props.server })}
            action={reloadAction()}
        >
            <div class="headless-upgrade-reason">{t("reconnect.versionMismatchBody")}</div>
        </OverlayCard>
    );
}

const UpgradeOverlay = (): JSX.Element => {
    const view = () => {
        const d = releaseDownload(appUpdate());
        return upgradeView(d?.state, d?.error ?? null);
    };
    // The new version answered: reload this page without asking — the tab that started the upgrade, and any other
    // Headless page left open across the restart.
    createEffect(() => {
        const state = releaseDownload(appUpdate())?.state;
        srvLinkDown();
        const version = freshSrvVersion();
        const reload = () => getApi().reloadWindow();
        const outcome = actOnServer(state, () => actOnVersion(version, reload));
        if (outcome?.kind !== "reload") actOnVersion(version, reload);
    });
    // A new connection's answer comes with the status the server has now, not the one the last connection left behind.
    createEffect(() =>
        refreshOnFreshServer(freshSrvVersion(), () => {
            clearStaleRestarting();
            void loadAppUpdate();
        })
    );
    // A socket that never reconnects can still learn the new version from the public health probe and reload itself once.
    createEffect(() => {
        actOnProbeVersion(probeVersion(), srvLinkDown(), () => getApi().reloadWindow());
    });
    // A dropped socket shows no cover for the first few seconds: wake the view once the grace is over.
    createEffect(() => {
        if (!srvLinkDown()) return;
        const timer = setTimeout(() => pulseClock(), RECONNECT_GRACE_MS + 20);
        onCleanup(() => clearTimeout(timer));
    });
    // While the page is covered, ask the server's public route whether the new version answers, which needs no sign-in, and keep
    // the clock the cover's waiting is judged by (store/headless-upgrade.ts).
    const covered = createMemo(() => {
        const kind = view().kind;
        return (
            kind === "upgrading" ||
            kind === "signed-out" ||
            kind === "stalled" ||
            kind === "reconnecting" ||
            kind === "signed-out-restart" ||
            kind === "unreachable"
        );
    });
    createEffect(() => {
        if (covered()) onCleanup(startWatching());
    });
    // The server answers again: connect now rather than when the next try is due, which can be a minute away.
    createEffect(() => {
        if (serverAnswering()) retryWS();
    });
    const of = <K extends View["kind"]>(kind: K) => {
        const v = view();
        return v.kind === kind ? (v as Extract<View, { kind: K }>) : null;
    };
    return (
        <Switch>
            <Match when={of("reconnecting")}>
                <ReconnectingCard />
            </Match>
            <Match when={of("signed-out-restart")}>{(v) => <SignedOutRestartCard answering={v().answering} />}</Match>
            <Match when={of("unreachable")}>{(v) => <UnreachableCard answering={v().answering} />}</Match>
            <Match when={of("version-mismatch")}>{(v) => <VersionMismatchCard server={v().server} />}</Match>
            <Match when={of("upgrading")}>
                {(v) => <UpgradingCard to={v().to} step={v().step} platform={v().platform} />}
            </Match>
            <Match when={of("signed-out")}>{(v) => <SignedOutCard to={v().to} />}</Match>
            <Match when={of("stalled")}>{(v) => <StalledCard to={v().to} answering={v().answering} />}</Match>
            <Match when={of("rolled-back")}>{(v) => <RolledBackCard from={v().from} reason={v().reason} />}</Match>
        </Switch>
    );
};

UpgradeOverlay.displayName = "UpgradeOverlay";

export { UpgradeOverlay };
