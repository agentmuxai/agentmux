// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Every line the Maintenance section can show, and the buttons under it, in one place: a table of the states
// the update can be in (UPDATE_ROWS), the lines about why it cannot go ahead or what a restart does (NOTICE_ROWS),
// the Store's own lines (STORE_ROWS) and the standing line with Check for update (CHECK_ROWS). Each definition is a
// function of the section's state (maintenance-state.ts) that returns the rows to show: none, or one or more, each a
// message and its buttons. maintenance-rows.tsx draws every row the same way; nothing here knows about layout.

import { appUpdate, releaseNotesUrl, storeProgress, storeProgressLine, storeClosesLine, storeDownloadedLine, storeRestartAsk, storeStayed, storeStayedLine, storeTargetVersion, upgradeUnderWay, viaPackage, viaStore } from "@/store/app-update";
import { openLink } from "@/store/global";
import type { MaintenanceState } from "./maintenance-state";
import { restartingLine, updateWait } from "./update-wait";
import { unlockMuxBusKeyring } from "@/app/view/accounts/muxbus-keyring-unlock";
import { serverCapIs } from "@/app/store/server-caps";
import { t } from "@/app/i18n/i18n";
import { hostLacks } from "@/util/host-caps";

/** What to do with a Store install older than the release's upgrade floor. */
const STORE_MOVE_OFF_URL = "https://docs.agentmux.ai/installation/#moving-off-the-microsoft-store-build";

/** The colour of a message: the plain text colour when none. */
export type RowTone = "dim" | "warn" | "error";

/** The glyph before a message, and what it stands for. */
export type RowIcon = { glyph: string; tone: "update" | "working" | "error" };

/** A button under a message. `primary` is the one the row leads to. What `onClick` returns is handed on to the kit Button: a promise holds it pending while it runs. */
export type RowAction = { label: string; onClick: () => unknown; primary?: boolean; disabled?: boolean };

/** One message with its buttons (zero to three). `tip` is the full text for a hover, when the row shows less. */
export type RowSpec = { icon?: RowIcon; tone?: RowTone; text: string; tip?: string; actions: RowAction[] };

/** A definition: its name, and the rows it gives for the section's state (none when it does not apply). */
export type RowDef = { id: string; rows: (m: MaintenanceState) => RowSpec[] };

const one = (spec: RowSpec): RowSpec[] => [spec];
const none: RowSpec[] = [];

// ── The update row: one definition for each state the update is in ──────────────────────────────

/** The update row shows for any state but up to date and checking. */
const updateShown = (m: MaintenanceState): boolean => m.updaterStatus() !== "up-to-date" && m.updaterStatus() !== "checking";

const available = (m: MaintenanceState): RowSpec[] => {
    if (m.updaterStatus() !== "available") return none;
    const version = m.updaterVersion();
    const first = m.installFirst();
    const actions: RowAction[] = [{ label: t("restartPopover.whatsNew"), onClick: () => void openLink(releaseNotesUrl(version)) }];
    if (!m.storeBelowFloor() && m.storeOffers()) {
        actions.push({
            label: first ? t("maintenanceRows.getVersion", { version: first }) : viaStore() ? t("maintenanceRows.updateInStore") : m.opensDownloadPage() ? t("maintenanceRows.openDownloadPage") : t("maintenanceRows.download"),
            onClick: m.handleInstallUpdate,
            primary: true,
        });
    }
    return one({
        icon: { glyph: "↓", tone: "update" },
        text: version ? (viaStore() ? t("maintenanceRows.inStore", { version }) : t("maintenanceRows.isOut", { version })) : t("jobs.manager.updateAvailable"),
        actions,
    });
};

const downloading = (m: MaintenanceState): RowSpec[] => {
    if (m.updaterStatus() !== "downloading") return none;
    const state = m.download()?.state;
    return one({
        icon: { glyph: "↓", tone: "working" },
        tone: "dim",
        text: state === "unpacking" ? t("maintenanceRows.unpacking", { version: String(m.updaterVersion()) }) : m.download() ? t("maintenanceRows.downloadingVersion", { version: String(m.updaterVersion()), percent: String(m.percent()) }) : t("maintenanceRows.downloading"),
        actions: [],
    });
};

/** Staged by srv: restart into it, once agents finish their turn. */
const staged = (m: MaintenanceState): RowSpec[] => {
    const d = m.download();
    if (!(d?.state === "ready" && (d.folder || d.installer))) return none;
    const actions: RowAction[] = [];
    // AgentMux Web has no file manager to show either in.
    const shows = !hostLacks("nativeDialogs");
    if (shows && d.folder) actions.push({ label: t("settings.widgets.showFolder"), onClick: () => void m.reveal(d.folder!) });
    // An installer (or an AppImage's next version) is shown in its folder, never opened: that would run it.
    if (shows && d.installer) actions.push({ label: appUpdate()?.install === "linux-appimage" ? t("maintenanceRows.showFile") : t("maintenanceRows.showInstaller"), onClick: () => void m.reveal(d.installer!) });
    actions.push({ label: t("maintenanceRows.upgradeRestart"), onClick: () => m.runUpgrade(false), primary: true });
    return one({ icon: { glyph: "↑", tone: "update" }, text: t("maintenanceRows.isReady", { version: String(m.updaterVersion()) }), tip: d.folder ?? d.installer, actions });
};

const waiting = (m: MaintenanceState): RowSpec[] => {
    const d = m.download();
    if (d?.state !== "waiting") return none;
    const wait = updateWait(d.waiting_on, d.waiting_for);
    // Something the person has to decide, not only agents to wait for.
    const asks = wait?.unsaved || wait?.terminal || wait?.keyring;
    return one({
        icon: { glyph: "↑", tone: "working" },
        tone: asks ? "warn" : "dim",
        text: asks && wait ? [...wait.lines, t("restartPopover.thenNote", { interrupts: wait.interrupts })].join(" ") : d.waiting_for > 0 ? t("maintenanceRows.waitingFor", { count: d.waiting_for }) : t("maintenanceRows.restartingSoon"),
        actions: [
            ...(wait?.keyring ? [{ label: t("muxbusDelivery.unlock"), onClick: () => void unlockMuxBusKeyring(), primary: true }] : []),
            { label: asks ? t("restartPopover.restartAnyway") : t("restartPopover.restartNow"), onClick: () => m.runUpgrade(true) },
            { label: t("restartPopover.cancel"), onClick: () => void m.cancelRestart() },
        ],
    });
};

/**
 * A restart that is decided is sent to the launcher as confirmed, and the launcher restarts without asking again, so no
 * dialog of ours opens at this step and nothing here can cancel it. The one thing that can still be asked is on a
 * `.deb` or `.rpm` install: the system's own permission prompt for the install, which refusing (or leaving
 * unanswered) turns into a restart that did not happen.
 */
const restarting = (m: MaintenanceState): RowSpec[] => {
    if (m.download()?.state !== "restarting") return none;
    return one({
        icon: { glyph: "↑", tone: "working" },
        tone: "dim",
        text: restartingLine(m.updaterVersion(), viaPackage()),
        actions: [],
    });
};

/** The host updater's own "ready" state, when srv has no download of it. */
const hostReady = (m: MaintenanceState): RowSpec[] =>
    m.updaterStatus() === "ready" && !m.download()
        ? one({
              icon: { glyph: "↑", tone: "update" },
              text: m.updaterVersion() ? t("maintenanceRows.versionReady", { version: String(m.updaterVersion()) }) : t("maintenanceRows.readyToInstall"),
              actions: [{ label: t("sandboxedWidget.restart"), onClick: m.handleInstallUpdate, primary: true }],
          })
        : none;

const failed = (m: MaintenanceState): RowSpec[] => {
    if (m.updaterStatus() !== "error") return none;
    const d = m.download();
    return one({
        icon: { glyph: "✗", tone: "error" },
        tone: "error",
        text: d?.error ? t("maintenanceRows.downloadFailed", { error: d.error }) : t("maintenanceRows.updateFailed"),
        tip: d?.error,
        actions: d
            ? [
                  { label: t("lazyPane.tryAgain"), onClick: m.handleInstallUpdate },
                  { label: t("maintenanceRows.releasePage"), onClick: () => void openLink(m.release()!.url) },
              ]
            : [],
    });
};

/** The update row's states, in the order they are tried; at most one applies at a time. */
export const UPDATE_ROWS: RowDef[] = [
    { id: "available", rows: available },
    { id: "downloading", rows: downloading },
    { id: "staged", rows: staged },
    { id: "waiting", rows: waiting },
    { id: "restarting", rows: restarting },
    { id: "host-ready", rows: hostReady },
    { id: "failed", rows: failed },
].map((def) => ({
    ...def,
    rows: (m: MaintenanceState) => {
        // No installer and no upgrade buttons. One sentence, on the first row only, so the others do not repeat it.
        if (serverCapIs("update.who", "cloud")) {
            if (def.id !== "available" || !updateShown(m)) return none;
            return one({ tone: "dim", text: t("maintenanceRows.updatedByCloud"), actions: [] });
        }
        return updateShown(m) ? def.rows(m) : none;
    },
}));

// ── The lines under the update row ──────────────────────────────────────────────────────────────

/** What agents left running and what runs in terminals that the restart stops (srv's `update::restart`): a heading, then a line each. */
const stopping = (m: MaintenanceState): RowSpec[] => {
    const d = m.download();
    const lines = d?.stopping ?? [];
    if (!((d?.state === "waiting" || d?.state === "restarting") && lines.length > 0)) return none;
    return [
        { tone: "warn", text: t("maintenanceRows.alsoStops"), actions: [] },
        ...lines.map((line): RowSpec => ({ tone: "dim", text: line, actions: [] })),
    ];
};

const readyError = (m: MaintenanceState): RowSpec[] => {
    const d = m.download();
    return d?.state === "ready" && d.error ? one({ tone: "error", text: d.error, actions: [] }) : none;
};

const installFirst = (m: MaintenanceState): RowSpec[] =>
    m.installFirst() && !viaStore()
        ? one({ tone: "warn", text: t("maintenanceRows.installFirst", { version: String(m.updaterVersion()), first: String(m.installFirst()) }), actions: [] })
        : none;

const storeBelowFloor = (m: MaintenanceState): RowSpec[] =>
    m.storeBelowFloor()
        ? one({
              tone: "warn",
              text: t("maintenanceRows.storeBelowFloor", { version: String(m.updaterVersion()), first: String(m.installFirst()) }),
              actions: [{ label: t("maintenanceRows.moveOffStore"), onClick: () => void openLink(STORE_MOVE_OFF_URL) }],
          })
        : none;

/** Other instances of this install stay on their old version after the restart: which, and the command that moves one (the CLI's `update --check` says the same). */
const behindText = (behind: string[]): string => {
    const channel = behind[0]?.split(" ")[0] ?? "";
    return t("maintenanceRows.behind", { instances: behind.join(", "), channel });
};

const behind = (m: MaintenanceState): RowSpec[] => (m.behind().length > 0 ? one({ tone: "dim", text: behindText(m.behind()), actions: [] }) : none);

const downloadBlocked = (m: MaintenanceState): RowSpec[] => (m.downloadBlocked() ? one({ tone: "dim", text: m.downloadBlocked()!, actions: [] }) : none);

const startError = (m: MaintenanceState): RowSpec[] => (m.startError() ? one({ tone: "error", text: m.startError()!, actions: [] }) : none);

/** An upgrade that did not finish: what happened, with Try again (or the installer's download link) and Dismiss. */
const upgradeNoticeRow = (m: MaintenanceState): RowSpec[] => {
    const view = m.upgradeNotice();
    return view ? one({ tone: "warn", text: view.text, actions: view.actions }) : none;
};

/** Why the update can't go ahead, a failed action, what a restart does. */
export const NOTICE_ROWS: RowDef[] = [
    { id: "upgrade-notice", rows: upgradeNoticeRow },
    { id: "stopping", rows: stopping },
    { id: "ready-error", rows: readyError },
    { id: "install-first", rows: installFirst },
    { id: "store-below-floor", rows: storeBelowFloor },
    { id: "behind", rows: behind },
    { id: "download-blocked", rows: downloadBlocked },
    { id: "start-error", rows: startError },
];

// ── The Store's own lines (what "Update in the Store" and its Restart now say) ───────────────────

/** The version on offer ("" when the Store named none), or null when nothing is offered. */
const closesFor = (m: MaintenanceState): string | null =>
    viaStore() && !m.storeBelowFloor() && m.storeOffers() && m.updaterStatus() === "available" ? (m.updaterVersion() ?? "") : null;

const storeLine = (m: MaintenanceState): RowSpec[] => {
    const rows: RowSpec[] = [];
    const staged = m.storeDownloaded();
    const progressLine = (fallback: string) => storeProgressLine(storeProgress(), storeTargetVersion()) ?? fallback;
    const closes = closesFor(m);
    if (closes !== null && !staged) rows.push({ tone: "dim", text: storeClosesLine(closes), actions: [] });
    if (storeStayed()) rows.push({ tone: "error", text: storeStayedLine(storeStayed()!), actions: [] });
    if (m.storeBusy() && !m.restarting()) rows.push({ tone: "dim", text: progressLine(t("maintenanceRows.storeAsking")), actions: [] });
    if (staged && !m.storeBusy()) {
        const downloaded: RowSpec = { tone: "dim", text: storeDownloadedLine(staged.version), actions: [] };
        if (!m.restarting() && !m.restartAsking()) downloaded.actions.push({ label: t("restartPopover.restartNow"), onClick: m.askRestart });
        rows.push(downloaded);
        if (m.restartAsking() && !m.restarting()) {
            rows.push({
                tone: "warn",
                text: storeRestartAsk(m.restartWho()?.working ?? [], m.restartWho()?.agents ?? 0),
                actions: [
                    { label: t("sandboxedWidget.restart"), onClick: () => void m.restartForStore(), primary: true },
                    { label: t("restartPopover.cancel"), onClick: m.cancelAskRestart },
                ],
            });
        }
        if (m.restarting()) rows.push({ tone: "dim", text: progressLine(t("maintenanceRows.storePreparing")), actions: [] });
    }
    if (m.storeNote()) rows.push({ tone: "dim", text: m.storeNote()!, actions: [] });
    return rows;
};

export const STORE_ROWS: RowDef[] = [{ id: "store", rows: storeLine }];

// ── The standing line and Check for update, always ───────────────────────────────────────────────

/**
 * Check for update, always: srv also checks on its own every few hours, and a check here replaces the release on
 * offer (not while a download or restart into it is under way). A release it finds is downloaded at once when this
 * install can (the Download button is then the way back after a failure, or when `update:autodownload` is off); the
 * restart that installs it stays a click. A `task dev` build, which doesn't upgrade, learns which release is latest.
 *
 * The label never says "Checking…": the kit Button takes its pending state from the promise `handleCheck` returns, so
 * it locks without changing its label and the button keeps the width its label gives it.
 */
const check = (m: MaintenanceState): RowSpec[] => {
    const actions: RowAction[] = [];
    if (m.storeLagging()) actions.push({ label: t("maintenanceRows.openStorePage"), onClick: m.openStorePage });
    const local = appUpdate();
    if (local?.state === "local-build" && local.url) actions.push({ label: t("maintenanceRows.view"), onClick: () => void openLink(local.url!) });
    actions.push({
        label: m.release() ? t("toolchain.prune.checkAgain") : t("maintenanceRows.checkForUpdate"),
        onClick: m.handleCheck,
        disabled: upgradeUnderWay(),
    });
    const rows: RowSpec[] = [{ tone: "dim", text: m.standing(), actions }];
    if (m.checkError()) rows.push({ tone: "error", text: m.checkError()!, actions: [] });
    return rows;
};

export const CHECK_ROWS: RowDef[] = [{ id: "check", rows: check }];

/** Every definition, in the order the section shows them. */
export const ALL_ROWS: RowDef[] = [...UPDATE_ROWS, ...NOTICE_ROWS, ...STORE_ROWS, ...CHECK_ROWS];
