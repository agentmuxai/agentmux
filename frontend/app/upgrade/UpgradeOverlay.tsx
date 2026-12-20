// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The full-page cover while a Headless server upgrades itself, from the moment it is restarting until the new version
// answers (store/headless-upgrade.ts says when and what): this tab then reloads by itself. When the new version did not
// start, it says so, with the reason the server has, and the old version is running again.

import { createEffect, createMemo, Match, onCleanup, Switch, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { Button } from "@/app/element/ui";
import { appUpdate, clearStaleRestarting, loadAppUpdate, releaseDownload } from "@/app/store/app-update";
import { actOnServer, actOnVersion, dismissUpgradeNote, refreshOnFreshServer, startWatching, upgradeView } from "@/app/store/headless-upgrade";
import { freshSrvVersion, srvLinkDown } from "@/app/store/srv-info";
import { getApi } from "@/util/app-api";
import "./UpgradeOverlay.scss";

/** The line that says the system may ask for permission while the new server starts, worded for the OS the server runs on. */
function permissionHint(platform: string): string | null {
    if (platform === "win32") return t("headlessUpgrade.permission.win32");
    if (platform === "darwin") return t("headlessUpgrade.permission.darwin");
    return null;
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
    const signedOut = () => {
        const v = view();
        return v.kind === "signed-out" ? v : null;
    };
    const stalled = () => {
        const v = view();
        return v.kind === "stalled" ? v : null;
    };
    const upgrading = () => {
        const v = view();
        return v.kind === "upgrading" ? v : null;
    };
    const rolledBack = () => {
        const v = view();
        return v.kind === "rolled-back" ? v : null;
    };
    const reconnecting = () => (view().kind === "reconnecting" ? true : null);
    const signedOutRestart = () => {
        const v = view();
        return v.kind === "signed-out-restart" ? v : null;
    };
    const unreachable = () => {
        const v = view();
        return v.kind === "unreachable" ? v : null;
    };
    const versionMismatch = () => {
        const v = view();
        return v.kind === "version-mismatch" ? v : null;
    };
    return (
        <Switch>
            <Match when={reconnecting()}>
                <div class="headless-upgrade-overlay" role="alert" aria-live="polite">
                    <div class="headless-upgrade-card">
                        <div class="headless-upgrade-title">{t("reconnect.title")}</div>
                        <div class="headless-upgrade-hint">{t("reconnect.hint")}</div>
                    </div>
                </div>
            </Match>
            <Match when={signedOutRestart()}>
                {(v) => (
                    <div class="headless-upgrade-overlay" role="alertdialog" aria-live="assertive">
                        <div class="headless-upgrade-card">
                            <div class="headless-upgrade-title">{t("reconnect.signedOut")}</div>
                            <div class="headless-upgrade-reason">
                                {v().answering
                                    ? t("reconnect.signedOutAnswering", { version: v().answering as string })
                                    : t("reconnect.signedOutUnknown")}
                            </div>
                            <div class="headless-upgrade-actions">
                                <Button onClick={() => getApi().reloadWindow()}>{t("headlessUpgrade.reload")}</Button>
                            </div>
                        </div>
                    </div>
                )}
            </Match>
            <Match when={unreachable()}>
                {(v) => (
                    <div class="headless-upgrade-overlay" role="alertdialog" aria-live="assertive">
                        <div class="headless-upgrade-card">
                            <div class="headless-upgrade-title">{t("reconnect.unreachable")}</div>
                            <div class="headless-upgrade-reason">
                                {v().answering
                                    ? t("headlessUpgrade.stalledAnswering", { version: v().answering as string })
                                    : t("headlessUpgrade.stalledSilent")}
                            </div>
                            <div class="headless-upgrade-actions">
                                <Button onClick={() => getApi().reloadWindow()}>{t("headlessUpgrade.reload")}</Button>
                            </div>
                        </div>
                    </div>
                )}
            </Match>
            <Match when={versionMismatch()}>
                {(v) => (
                    <div class="headless-upgrade-overlay" role="alertdialog" aria-live="assertive">
                        <div class="headless-upgrade-card">
                            <div class="headless-upgrade-title">{t("reconnect.versionMismatch", { version: v().server })}</div>
                            <div class="headless-upgrade-reason">{t("reconnect.versionMismatchBody")}</div>
                            <div class="headless-upgrade-actions">
                                <Button onClick={() => getApi().reloadWindow()}>{t("headlessUpgrade.reload")}</Button>
                            </div>
                        </div>
                    </div>
                )}
            </Match>
            <Match when={upgrading()}>
                {(v) => (
                    <div class="headless-upgrade-overlay" role="alert" aria-live="polite">
                        <div class="headless-upgrade-card">
                            <div class="headless-upgrade-title">{t("headlessUpgrade.title", { version: v().to })}</div>
                            <div class="headless-upgrade-step">{t(`headlessUpgrade.step.${v().step}`)}</div>
                            <div class="headless-upgrade-hint">{t("headlessUpgrade.hint")}</div>
                            {permissionHint(v().platform) ? <div class="headless-upgrade-hint">{permissionHint(v().platform)}</div> : null}
                        </div>
                    </div>
                )}
            </Match>
            <Match when={signedOut()}>
                {(v) => (
                    <div class="headless-upgrade-overlay" role="alertdialog" aria-live="assertive">
                        <div class="headless-upgrade-card">
                            <div class="headless-upgrade-title">{t("headlessUpgrade.signedOut", { version: v().to })}</div>
                            <div class="headless-upgrade-actions">
                                <Button onClick={() => getApi().reloadWindow()}>{t("headlessUpgrade.signIn")}</Button>
                            </div>
                        </div>
                    </div>
                )}
            </Match>
            <Match when={stalled()}>
                {(v) => (
                    <div class="headless-upgrade-overlay" role="alertdialog" aria-live="assertive">
                        <div class="headless-upgrade-card">
                            <div class="headless-upgrade-title">{t("headlessUpgrade.stalled", { version: v().to })}</div>
                            <div class="headless-upgrade-reason">
                                {v().answering ? t("headlessUpgrade.stalledAnswering", { version: v().answering as string }) : t("headlessUpgrade.stalledSilent")}
                            </div>
                            <div class="headless-upgrade-actions">
                                <Button onClick={() => getApi().reloadWindow()}>{t("headlessUpgrade.reload")}</Button>
                            </div>
                        </div>
                    </div>
                )}
            </Match>
            <Match when={rolledBack()}>
                {(v) => (
                    <div class="headless-upgrade-overlay" role="alertdialog" aria-live="assertive">
                        <div class="headless-upgrade-card">
                            <div class="headless-upgrade-title">{t("headlessUpgrade.rolledBack", { from: v().from })}</div>
                            {v().reason ? <div class="headless-upgrade-reason">{v().reason}</div> : null}
                            <div class="headless-upgrade-actions">
                                <Button onClick={() => dismissUpgradeNote()}>{t("headlessUpgrade.close")}</Button>
                            </div>
                        </div>
                    </div>
                )}
            </Match>
        </Switch>
    );
};

UpgradeOverlay.displayName = "UpgradeOverlay";

export { UpgradeOverlay };
