// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The full-page cover while a Headless server upgrades itself, from the moment it is restarting until the new version
// answers (store/headless-upgrade.ts says when and what): this tab then reloads by itself. When the new version did not
// start, it says so, with the reason the server has, and the old version is running again.

import { createEffect, Match, Switch, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { Button } from "@/app/element/ui";
import { appUpdate, loadAppUpdate, releaseDownload } from "@/app/store/app-update";
import { actOnServer, dismissUpgradeNote, refreshOnFreshServer, upgradeView } from "@/app/store/headless-upgrade";
import { freshSrvVersion, srvLinkDown } from "@/app/store/srv-info";
import { getApi } from "@/util/app-api";
import "./UpgradeOverlay.scss";

const UpgradeOverlay = (): JSX.Element => {
    const view = () => {
        const d = releaseDownload(appUpdate());
        return upgradeView(d?.state, d?.error ?? null);
    };
    // The new version answered: reload this tab, which started the upgrade, without asking.
    createEffect(() => {
        const state = releaseDownload(appUpdate())?.state;
        srvLinkDown();
        freshSrvVersion();
        actOnServer(state, () => getApi().reloadWindow());
    });
    // A new connection's answer comes with the status the server has now, not the one the last connection left behind.
    createEffect(() => refreshOnFreshServer(freshSrvVersion(), () => void loadAppUpdate()));
    const upgrading = () => {
        const v = view();
        return v.kind === "upgrading" ? v : null;
    };
    const rolledBack = () => {
        const v = view();
        return v.kind === "rolled-back" ? v : null;
    };
    return (
        <Switch>
            <Match when={upgrading()}>
                {(v) => (
                    <div class="headless-upgrade-overlay" role="alert" aria-live="polite">
                        <div class="headless-upgrade-card">
                            <div class="headless-upgrade-title">{t("headlessUpgrade.title", { version: v().to })}</div>
                            <div class="headless-upgrade-step">{t(`headlessUpgrade.step.${v().step}`)}</div>
                            <div class="headless-upgrade-hint">{t("headlessUpgrade.hint")}</div>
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
