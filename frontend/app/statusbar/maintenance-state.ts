// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Maintenance section's state (MaintenanceSection.tsx): the release srv found and its download, what the
// host updater says when there is none, the Store's part, the update buttons and Check for update. The
// pieces are made in the order the section always made them.

import { unlockMuxBusKeyring } from "@/app/view/accounts/muxbus-keyring-unlock";
import { createSignal, onMount } from "solid-js";

import {
    appUpdate,
    availableRelease,
    cancelUpgrade,
    checkedAt,
    checkForUpdate,
    downloadFollowsCheck,
    downloadPageUrl,
    loadAppUpdate,
    releaseDownload,
    startAppUpdateDownload,
    storeAnswer,
    storePublishedNotListed,
    storeStandingLine,
    upgradeAndRestart,
    useStoreOffer,
    viaStore,
} from "@/store/app-update";
import { serverCapIs } from "@/app/store/server-caps";
import { atoms, getApi, openLink } from "@/store/global";

import { createStoreInstall, MS_STORE_PAGE_URL } from "./maintenance-store";
import { noticeView } from "./upgrade-notice";

/** The release on offer, its download, and what to say of it: from srv's check, else the host updater's own state. */
function createUpdateView() {
    const release = () => availableRelease();
    const download = () => (release() ? releaseDownload() : null);
    const updaterStatus = () => {
        if (!release()) return atoms.updaterStatusAtom();
        const d = download()?.state;
        if (d === "downloading" || d === "unpacking") return "downloading";
        if (d === "ready" || d === "waiting" || d === "restarting") return "ready";
        if (d === "failed") return "error";
        return "available";
    };
    const percent = () => {
        const d = download();
        return d && d.total > 0 ? Math.floor((d.received * 100) / d.total) : 0;
    };
    const updaterVersion = () => release()?.version ?? atoms.updaterVersionAtom();
    // Older than the release upgrades from: its floor version first, from its page.
    const installFirst = () => (release() ? appUpdate()?.install_first : undefined);
    // Other instances of this Headless install that stay on their old version until restarted (`<channel> runs <version>`).
    const behind = (): string[] => (release() ? (appUpdate()?.behind ?? []) : []);
    // A Store install below that floor has no safe route: the Store installs only
    // the latest (which can't migrate this data), and a standalone build from the
    // page would sit beside the Store copy, not upgrade it.
    const storeBelowFloor = () => viaStore() && !!installFirst();
    // A Store install is updated by the Store: the release on offer is the one it lists, so there is no button until it lists one.
    const storeOffers = () => !viaStore() || storeAnswer()?.state === "available";
    // A release on offer that this install can't download itself (not a Store install, which has its own button): the
    // button opens the download page for this system, and says so.
    const opensDownloadPage = () => !viaStore() && !!release() && !installFirst() && !appUpdate()?.can_download;
    // Why not, when srv says (a macOS app that can't be replaced where it is, GitHub limiting the check).
    const downloadBlocked = () => (opensDownloadPage() ? (appUpdate()?.download_blocked ?? null) : null);
    // Where this AgentMux stands, beside Check for update. A Store install says it in the Store's terms.
    const standing = () => {
        const s = appUpdate();
        if (viaStore(s)) {
            const offer = storeAnswer(s);
            const line = storeStandingLine(offer, offer && offer.checkedMs > 0 ? checkedAt(offer.checkedMs) : null, storePublishedNotListed(s));
            return line ?? `Checked ${checkedAt(offer!.checkedMs)}`;
        }
        const checked = s && s.checked_ms > 0 ? checkedAt(s.checked_ms) : null;
        if (s?.state === "local-build" && s.latest) return `Development build. The latest release is v${s.latest}.`;
        if (s?.state === "up-to-date") return `v${s.current} is up to date${checked ? ` (checked ${checked})` : ""}`;
        if (s?.state === "available" && checked) return `Checked ${checked}`;
        return "Not checked for updates yet";
    };
    const badge = (): string | null => {
        // The cloud updates this server. The badge is the "update available" nudge, so it stays off.
        if (serverCapIs("update.who", "cloud")) return null;
        const upd = updaterStatus();
        if (upd === "available") {
            const ver = updaterVersion();
            return ver ? `↓ ${ver}` : "↓ update";
        }
        if (upd === "downloading") return "↓ …";
        if (upd === "ready") return "↑ ready";
        return null;
    };
    // A release GitHub has that the Store has not listed for this PC yet: the panel says so and offers the Store page.
    const storeLagging = () => storePublishedNotListed() !== null;
    const openStorePage = () => void openLink(MS_STORE_PAGE_URL);
    // An upgrade that did not finish (upgrade-notice.ts): what it says, with Try again (or the installer's link) and Dismiss.
    const upgradeNotice = noticeView;
    return { release, download, updaterStatus, percent, updaterVersion, installFirst, behind, upgradeNotice, storeBelowFloor, storeOffers, storeLagging, openStorePage, opensDownloadPage, downloadBlocked, standing, badge };
}

/**
 * Check for update, and what it said when it failed. A check that finds a release this install can download goes on
 * to download it (`downloadFollowsCheck`): the button stays busy until srv has taken the download, so the row goes
 * from the check to Downloading without the Download button showing in between. A download that fails to start is
 * shown as one (`setStartError`), not as a failed check.
 *
 * The promise it returns is what the kit Button waits on: while the check runs the button is locked by the kit's own
 * pending state (it keeps its label and its width, and shows the kit's spinner when the wait is long enough) rather
 * than swapping to a label of its own.
 */
function createCheck(setStartError: (message: string | null) => void) {
    const [checkError, setCheckError] = createSignal<string | null>(null);
    const handleCheck = () => {
        setCheckError(null);
        setStartError(null);
        return checkForUpdate()
            .then(() => (downloadFollowsCheck() ? startAppUpdateDownload().catch((e) => setStartError(String(e?.message ?? e))) : undefined))
            .catch((e) => setCheckError(String(e?.message ?? e)));
    };
    return { checkError, handleCheck };
}

/** The Maintenance section's state: everything its markup reads, and what its buttons do. */
export function createMaintenance() {
    // A newer release srv found (store/app-update.ts) leads; the host
    // updater's own states are kept for a host that has one.
    onMount(() => void loadAppUpdate());
    useStoreOffer(true);
    const view = createUpdateView();
    const { release, installFirst, storeBelowFloor } = view;
    const [startError, setStartError] = createSignal<string | null>(null);
    const check = createCheck(setStartError);
    const store = createStoreInstall(setStartError);

    // Opens a folder, or shows a file in its folder; a failure is shown, like the other actions here.
    const reveal = async (path: string) => {
        setStartError(null);
        try {
            await getApi().revealInFileExplorer(path);
        } catch (e: any) {
            setStartError(`Couldn't open ${path}: ${String(e?.message ?? e)}`);
        }
    };
    const runUpgrade = (now: boolean) => {
        setStartError(null);
        upgradeAndRestart(now).catch((e) => setStartError(String(e?.message ?? e)));
    };
    const cancelRestart = () => cancelUpgrade().catch((e) => setStartError(String(e?.message ?? e)));
    const unlockKeyring = () => unlockMuxBusKeyring().catch((e) => setStartError(String(e?.message ?? e)));

    const handleInstallUpdate = () => {
        const r = release();
        const first = installFirst();
        if (storeBelowFloor()) return;
        if (first) {
            void openLink(`https://github.com/agentmuxai/agentmux/releases/tag/v${first}`);
            return;
        }
        if (r) {
            if (viaStore()) {
                void store.updateInStore();
                return;
            }
            // srv downloads, verifies and unpacks what it can (a Windows
            // portable); for any other install the release page is the way.
            if (!appUpdate()?.can_download) {
                void openLink(downloadPageUrl(appUpdate()?.install) ?? r.url);
                return;
            }
            setStartError(null);
            startAppUpdateDownload().catch((e) => setStartError(String(e?.message ?? e)));
            return;
        }
        getApi().installAppUpdate();
    };

    return {
        ...view, ...check, ...store, startError,
        reveal, runUpgrade, cancelRestart, unlockKeyring, handleInstallUpdate,
    };
}

/** What the Maintenance section's markup reads. */
export type MaintenanceState = ReturnType<typeof createMaintenance>;
