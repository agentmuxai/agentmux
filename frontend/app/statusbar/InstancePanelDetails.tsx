// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The rest of the version panel's details (instance-panel-details.ts has the words): how it was installed, what the
 * last update check found, the update settings and the data folder, and one button that copies all of it as text for
 * a bug report.
 */

import { appUpdate, loadAppUpdate, storeAnswer, storePublishedNotListed, storeStandingLine, viaStore } from "@/app/store/app-update";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { getApi, getHostName, isDev, settingsAtom } from "@/store/global";
import { writeText as clipboardWriteText } from "@/util/clipboard";
import { formatUtcTimestamp } from "@/util/format-time";
import { createSignal, For, onCleanup, onMount, type Accessor, type JSX } from "solid-js";
import { useHostFacts } from "./host-facts";
import { detailRows, detailsText, type DetailsInput } from "./instance-panel-details";
import { sameMachine } from "./same-machine";
import type { AboutDetails } from "./instance-panel-state";

/** The rows the About section does not already show itself. */
const MORE_LABELS = new Set(["Build", "Installed as", "Installed on", "Updates", "Last check", "Update checks", "Update download", "Data folder", "Shared folder"]);
/** How long the button says "Copied". */
const COPIED_MS = 1500;

/** The data folder of the host that runs this page, or null (a page served from elsewhere describes another machine). */
async function ownDataDir(): Promise<string | null> {
    try {
        const info = (await getApi().getHostInfo()) as { hostname?: string; dataDir?: string };
        const mine = sameMachine(info?.hostname, getHostName());
        return mine && typeof info.dataDir === "string" && info.dataDir !== "" ? info.dataDir : null;
    } catch {
        return null;
    }
}

/** A row's label in the language of this screen (the copied text keeps the English ones). */
function rowLabel(label: string): string {
    switch (label) {
        case "Build":
            return t("instancePanel.row.build");
        case "Installed as":
            return t("instancePanel.row.installedAs");
        case "Updates":
            return t("instancePanel.row.updates");
        case "Last check":
            return t("instancePanel.row.lastCheck");
        case "Update checks":
            return t("instancePanel.row.updateChecks");
        case "Update download":
            return t("instancePanel.row.updateDownload");
        case "Data folder":
            return t("instancePanel.row.dataFolder");
        case "Installed on":
            return t("instancePanel.row.installedOn");
        case "Shared folder":
            return t("instancePanel.row.sharedFolder");
        default:
            return label;
    }
}

/** For a Microsoft Store install, what the Store said about updates (the Store, not GitHub, offers them); else undefined. */
function storeUpdateLine(): string | null | undefined {
    const s = appUpdate();
    if (!viaStore(s)) return undefined;
    const offer = storeAnswer(s);
    if (offer?.state === "available") return `${offer.version ? `v${offer.version}` : "An update"} is available from the Microsoft Store`;
    return storeStandingLine(offer, offer && offer.checkedMs > 0 ? formatUtcTimestamp(offer.checkedMs) : null, storePublishedNotListed(s));
}

export const AboutMore = (props: { about: Accessor<AboutDetails> }): JSX.Element => {
    const [dataDir, setDataDir] = createSignal<string | null>(null);
    const [copied, setCopied] = createSignal(false);
    const facts = useHostFacts();
    let timer: number | undefined;
    onMount(() => {
        if (appUpdate() == null) void loadAppUpdate();
        void ownDataDir().then(setDataDir);
    });
    onCleanup(() => window.clearTimeout(timer));

    const input = (): DetailsInput => ({
        about: props.about(),
        update: appUpdate(),
        autoUpdate: {
            check: settingsAtom()?.["update:auto"] !== false,
            download: settingsAtom()?.["update:autodownload"] !== false,
        },
        storeLine: storeUpdateLine(),
        facts: facts(),
        dataDir: dataDir(),
        isDev: isDev(),
    });
    const rows = () => detailRows(input()).filter(([label]) => MORE_LABELS.has(label));
    const copy = async () => {
        // The copied text stays English: a supporter reads it, whatever language this screen is in.
        try {
            await clipboardWriteText(detailsText(input()));
        } catch (e) {
            console.error("[InstancePanel] copying the details failed:", e);
            return;
        }
        setCopied(true);
        window.clearTimeout(timer);
        timer = window.setTimeout(() => setCopied(false), COPIED_MS);
    };

    return (
        <>
            <For each={rows()}>
                {([label, value]) => (
                    <div class="instance-panel-row instance-panel-row-meta instance-panel-row-more" data-testid="about-more-row">
                        <span class="instance-panel-label">{rowLabel(label)}</span>
                        <span class="instance-panel-value instance-panel-mono">{value}</span>
                    </div>
                )}
            </For>
            <div class="instance-panel-row instance-panel-row-meta instance-panel-row-more">
                <span class="instance-panel-value">{t("instancePanel.artCredit")}</span>
            </div>
            <div class="instance-panel-row instance-panel-row-meta" style={{ "justify-content": "flex-end" }}>
                <Button density="compact" data-testid="copy-details" onClick={() => copy()}>
                    {copied() ? t("instancePanel.copied") : t("instancePanel.copyDetails")}
                </Button>
            </div>
        </>
    );
};
