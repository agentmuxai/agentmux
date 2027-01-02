// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The CEF host's implementation of `AppApi` groups: each method is one host
// IPC command. Part of the seam (host-boundary.test.ts SEAM); later slices of
// docs/specs/SPEC_HOST_API_SEAM_2026_09_26.md add their groups here.

import { invokeBrowserApi, invokeCommand } from "@/app/platform/ipc";
import { invokeFastCommand } from "@/app/platform/ipc-query";
import { takePersonClose } from "@/app/view/browser/leave-prompt";

/**
 * What a batch of pane rects was laid out against, in their physical pixels:
 * the page's size and the rect of the tile layout holding the panes. While a
 * window is being resized the macOS host stretches the rects by how much the
 * window has changed since, so a pane moves with the window instead of a
 * frame or two after the page (browser_panes/bounds.rs `LayoutBase`).
 */
function paneLayoutBase(blockId: string | undefined) {
    const dpr = window.devicePixelRatio || 1;
    const px = (v: number) => Math.round(v * dpr);
    const tiles = blockId ? document.querySelector(`[data-blockid="${blockId}"]`)?.closest(".tile-layout") : null;
    const r = tiles?.getBoundingClientRect();
    return {
        viewport: { width: px(window.innerWidth), height: px(window.innerHeight) },
        ...(r && r.width > 0 && r.height > 0
            ? { layout: { x: px(r.x), y: px(r.y), width: px(r.width), height: px(r.height) } }
            : {}),
    };
}

/** `AppApi.browserPanes` on CEF: one host command per method. */
export const cefBrowserPanes: BrowserPaneHostApi = {
    create: async (blockId, url, windowLabel, rect, opts) => {
        await invokeCommand("browser_pane_create", {
            block_id: blockId,
            url,
            window_label: windowLabel,
            ...rect,
            ...(opts?.allowedOrigins?.length ? { allowed_origins: opts.allowedOrigins } : {}),
            ...(opts?.identity ? { identity: opts.identity } : {}),
        });
    },
    resize: async (blockId, rect) => {
        await invokeCommand("browser_pane_resize", { block_id: blockId, ...rect });
    },
    setRects: async (windowLabel, rects, order) => {
        // Once per window per frame during a drag: the process-message lane, HTTP when there is none.
        await invokeFastCommand("browser_panes_set_rects", {
            window_label: windowLabel,
            ...(order ? { epoch: order.epoch, seq: order.seq } : {}),
            rects: rects.map(({ blockId, x, y, width, height }) => ({ block_id: blockId, x, y, width, height })),
            ...paneLayoutBase(rects[0]?.blockId),
        });
    },
    close: async (blockId, windowLabel) => {
        await invokeCommand("browser_pane_close", {
            block_id: blockId,
            window_label: windowLabel,
            // The host logs who closed the pane (crates/cef/src/browser_pane/leaving.rs).
            ...(takePersonClose(blockId) ? { closed_by: "person" } : {}),
        });
    },
    navigate: async (blockId, url) => {
        await invokeCommand("browser_pane_navigate", { block_id: blockId, url });
    },
    autocomplete: (blockId, text, searchSuggestions) =>
        invokeCommand<BrowserAutocompleteResult>("browser_pane_autocomplete", {
            block_id: blockId,
            text,
            search_suggestions: searchSuggestions,
        }),
    goBack: async (blockId) => {
        await invokeCommand("browser_pane_go_back", { block_id: blockId });
    },
    goForward: async (blockId) => {
        await invokeCommand("browser_pane_go_forward", { block_id: blockId });
    },
    reload: async (blockId) => {
        await invokeCommand("browser_pane_reload", { block_id: blockId });
    },
    stop: async (blockId) => {
        await invokeCommand("browser_pane_stop", { block_id: blockId });
    },
    find: async (blockId, text, opts) => {
        await invokeCommand("browser_pane_find", {
            block_id: blockId,
            text,
            forward: opts?.forward ?? true,
            match_case: opts?.matchCase ?? false,
            find_next: opts?.findNext ?? false,
        });
    },
    stopFind: async (blockId, clearSelection) => {
        await invokeCommand("browser_pane_stop_find", { block_id: blockId, clear_selection: clearSelection ?? true });
    },
    cancelDownload: async (blockId, downloadId) => {
        await invokeCommand("browser_download_cancel", { block_id: blockId, download_id: downloadId });
    },
    startDownload: async (blockId, url) => {
        await invokeCommand("browser_download_start", { block_id: blockId, url });
    },
    hibernationCheck: (blockId, beforeunload) =>
        invokeCommand<BrowserHibernationCheck>("browser_pane_hibernation_check", { block_id: blockId, beforeunload }),
    discard: (blockId, op) =>
        invokeCommand<{ supported: boolean; ok: boolean }>("browser_pane_discard", { block_id: blockId, op }),
    setFrozen: (blockId, frozen) => invokeCommand<boolean>("browser_pane_set_frozen", { block_id: blockId, frozen }),
    memoryPressure: () => invokeCommand<"normal" | "warn" | "critical">("memory_pressure_level", {}),
    paneMemory: (blockIds) => invokeCommand<Record<string, number>>("browser_pane_memory", { block_ids: blockIds ?? [] }),
    focus: async (blockId) => {
        await selectInput(ownWindowLabel(), blockId);
    },
    async showPopup(popupId) {
        await invokeCommand("browser_popup_show", { id: popupId });
    },
    async closePopup(popupId) {
        await invokeCommand("browser_popup_close", { id: popupId });
    },
    async takeBackPopup(popupId) {
        await invokeCommand("browser_popup_take_back", { id: popupId });
    },
    cut: async (blockId) => {
        await invokeCommand("browser_pane_cut", { block_id: blockId });
    },
    copy: async (blockId) => {
        await invokeCommand("browser_pane_copy", { block_id: blockId });
    },
    paste: async (blockId) => {
        await invokeCommand("browser_pane_paste", { block_id: blockId });
    },
    print: async (blockId) => {
        await invokeCommand("browser_pane_print", { block_id: blockId });
    },
    viewSource: async (blockId) => {
        await invokeCommand("browser_pane_view_source", { block_id: blockId });
    },
    inspectElement: async (blockId, x, y) => {
        await invokeCommand("browser_pane_inspect_element", { block_id: blockId, x, y });
    },
    screenshot: (blockId, opts) => {
        const { signal, ...body } = opts;
        return invokeBrowserApi<{ png_base64: string }>("screenshot", { block_id: blockId, ...body }, { signal });
    },
    authSubmit: async (requestId, username, password) => {
        await invokeCommand("browser_pane_auth_submit", { request_id: requestId, username, password });
    },
    authCancel: async (requestId) => {
        await invokeCommand("browser_pane_auth_cancel", { request_id: requestId });
    },
    authSave: async (c) => {
        await invokeCommand("browser_pane_auth_save", {
            block_id: c.blockId,
            origin: c.origin,
            realm: c.realm,
            is_proxy: c.isProxy,
            username: c.username,
            password: c.password,
        });
    },
    setOverlayClip: async (rects, windowLabel) => {
        // The process-message lane where the window has it: the host applies the clip inline on its UI thread — a
        // Views pane's and a child-window pane's alike — so the tab-switch cover does not leave the old native page
        // over itself for a frame or two (tasks #49761, #50045). The page falls back to HTTP only when the lane
        // cannot apply it on that thread (its clip cache was busy).
        await invokeFastCommand("browser_panes_set_overlay_clip", { rects, window_label: windowLabel });
    },
    setBadge: async (blockId, badge) => {
        await invokeCommand("browser_pane_set_badge", { block_id: blockId, badge });
    },
    respondMediaPermission: async (requestId, allow) => {
        await invokeCommand("pane_media_permission_respond", { requestId, allow });
    },
    mediaQuestions: () => invokeCommand<PaneMediaQuestion[]>("pane_media_questions", { window_label: ownWindowLabel() }),
    mediaCaptures: () => invokeCommand<PaneMediaCapture[]>("pane_media_captures", { window_label: ownWindowLabel() }),
    revokeMedia: (blockId) => invokeCommand<{ live: boolean; capturing: boolean }>("pane_media_revoke", { blockId }),
};

/** `AppApi.reclaimWindowFocus` on CEF. */
export async function cefReclaimWindowFocus(windowLabel: string): Promise<void> {
    await selectInput(windowLabel);
}

/** `AppApi.inputOwnerState` on CEF. */
export function cefInputOwnerState(windowLabel: string): Promise<InputOwnerReport | null> {
    return invokeCommand<InputOwnerReport | null>("input_owner_state", { window_label: windowLabel });
}

// Every request for the keyboard, for the page's own content or one of its
// browser panes, goes out as one numbered `input_select`. The requests are
// separate IPCs and can reach the host out of order; the host drops one that
// arrives after a newer one. `inputEpoch`, when this page loaded (in
// microseconds), orders this page load after the one before a reload, whose
// numbers it would otherwise repeat. SPEC_BROWSER_PANE_INPUT_OWNER_2026_10_15.md §3.6.
const inputEpoch = Math.round(performance.timeOrigin * 1000);
let inputSeq = 0;

function selectInput(windowLabel: string, blockId?: string): Promise<boolean> {
    inputSeq += 1;
    return invokeCommand<boolean>("input_select", {
        window_label: windowLabel,
        block_id: blockId,
        epoch: inputEpoch,
        seq: inputSeq,
    });
}


/** `AppApi.windows` on CEF. */
export const cefWindows: WindowHostApi = {
    startDrag: async (windowLabel) => {
        await invokeCommand("start_window_drag", { label: windowLabel });
    },
    maximize: async (windowLabel) => {
        await invokeCommand("maximize_window", windowLabel === undefined ? undefined : { label: windowLabel });
    },
    getPosition: (windowLabel) => invokeCommand<{ x: number; y: number }>("get_window_position", { label: windowLabel }),
    setPosition: async (windowLabel, x, y) => {
        await invokeCommand("set_window_position", { x, y, label: windowLabel });
    },
    getRect: (windowLabel) => invokeCommand<HostRect & { border?: number }>("get_window_rect", { label: windowLabel }),
    setRect: async (windowLabel, rect) => {
        await invokeCommand("set_window_rect", { label: windowLabel, ...rect });
    },
    getCursorScreenPoint: () => invokeCommand<{ x: number; y: number }>("get_cursor_point"),
    getPaneDebugState: () => invokeCommand<Record<string, unknown>>("get_pane_debug_state", {}),
    captureViewport: (windowLabel, quality) =>
        invokeCommand<{ jpeg_base64: string }>("capture_window_viewport", { label: windowLabel, quality }),
    keepViewport: (windowLabel, quality, native) =>
        invokeCommand<{ pictureId: number; path?: "native" | "page" }>("capture_pane_picture", { label: windowLabel, quality, native }),
    nativePictureProbe: (windowLabel, compare) =>
        invokeCommand<{ ok: boolean }>("debug_native_window_picture", { label: windowLabel, compare }),
    cutKeptViewport: (pictureId, rect, viewportWidth) =>
        invokeCommand<{ jpeg_base64: string | null }>("cut_pane_picture", { pictureId, rect, viewportWidth }),
    recycleBegin: (windowLabel, reason) =>
        invokeCommand<{ before_mb: number | null }>("recycle_begin", { label: windowLabel, reason }),
    recycleDeclined: async (windowLabel, reason) => {
        await invokeCommand("recycle_declined", { label: windowLabel, reason });
    },
    recycleCancel: async (windowLabel) => {
        await invokeCommand("recycle_cancel", { label: windowLabel });
    },
    takeReloadSnapshot: (windowLabel) =>
        invokeCommand<{ jpeg_base64: string | null }>("take_reload_snapshot", { label: windowLabel }),
    wantPaneSpare: async () => {
        await invokeCommand("want_pane_spare", {});
    },
    openFloatingPane: (args) => invokeCommand<{ window_label: string }>("open_floating_pane_window", args),
    isMaximized: async (windowLabel) =>
        (await invokeCommand<{ maximized: boolean | null }>("is_window_maximized", { label: windowLabel })).maximized ??
        null,
    toggleFloatingMaximize: async (windowLabel, blockId) => {
        await invokeCommand("toggle_floating_maximize", { label: windowLabel, block_id: blockId });
    },
    setFloatingAlwaysOnTop: async (windowLabel, blockId, on) => {
        await invokeCommand("set_floating_always_on_top", { label: windowLabel, block_id: blockId, on });
    },
    setModalOpen: async (windowLabel, open) => {
        await invokeCommand("set_modal_open", { label: windowLabel, open });
    },
    setTabAreas: async (windowLabel, areas) => {
        await invokeCommand("set_tab_areas", { label: windowLabel, ...areas });
    },
    getFloatingRedockTarget: (windowLabel) =>
        invokeCommand<{ block_id?: string; dir?: number }>("get_floating_redock_target", { window_label: windowLabel }),
    updateFloatingRedockHover: (args) =>
        invokeCommand<{ target_label?: string | null }>("update_floating_redock_hover", args),
    clearFloatingRedockHover: async () => {
        await invokeCommand("clear_floating_redock_hover", {});
    },
    setFloatingRedockTarget: async (windowLabel, blockId, dir) => {
        await invokeCommand("set_floating_redock_target", { window_label: windowLabel, block_id: blockId, dir });
    },
    setFloaterFade: async (floaterLabel, windowLabel, faded) => {
        await invokeCommand("set_floater_fade", { floater_label: floaterLabel, window_label: windowLabel, faded });
    },
    poolWindowReady: async (windowLabel) => {
        await invokeCommand("pool_window_ready", { label: windowLabel });
    },
    panePoolWindowReady: async (windowLabel) => {
        await invokeCommand("pane_pool_window_ready", { label: windowLabel });
    },
    resolveWindowAtCursor: (args) =>
        invokeCommand<{ label: string | null; window_id: string | null }>("resolve_window_at_cursor", args),
};

/** `AppApi.approvals` on CEF. */
export const cefApprovals: ApprovalHostApi = {
    decideCredential: async (approvalId, approve) => {
        await invokeCommand("credential_approval_decide", { approval_id: approvalId, approve });
    },
    pendingCredential: (blockId) => invokeCommand("credential_approval_pending", { block_id: blockId }),
    pendingSsh: () => invokeCommand("ssh_approval_pending", {}),
    decideSsh: async (approvalId, approve, text, checkbox) => {
        await invokeCommand("ssh_approval_decide", { approval_id: approvalId, approve, text, checkbox });
    },
    decideBrowserAttention: async (blockId, id, decision, handoff) => {
        await invokeCommand("browser_attention_resolve", {
            block_id: blockId,
            id,
            decision,
            ...(handoff ? { handoff_seconds: handoff.seconds, handoff_changed: handoff.changed } : {}),
        });
    },
    setBrowserBypass: async (blockId, args) => {
        await invokeCommand("browser_bypass_set", { block_id: blockId, ...args });
    },
    setBrowserPaused: async (blockId, paused) => {
        await invokeCommand("browser_pause_set", { block_id: blockId, paused });
    },
    decideWidget: async (id, hash, approve, signer, shown) => {
        const decision = approve ? "approve" : "cancel";
        await invokeCommand("widget_approval_decide", { id, hash, decision, signer: signer ?? "", kind: shown?.kind, permissions: shown?.permissions });
    },
    decidePack: async (id, question, hash, approve, signer) => {
        const decision = approve ? "approve" : "cancel";
        await invokeCommand("pack_approval_decide", { id, question, hash, decision, signer: signer ?? "" });
    },
    removePack: async (id, deleteData) => {
        await invokeCommand("pack_approval_decide", { id, decision: "remove", deleteData });
    },
    appUpdate: (action, now) => invokeCommand("app_update_action", { action, now: now ?? false }),
    storeUpdate: () => invokeCommand("store_update_install"),
    storeUpdateCheck: () => invokeCommand("store_update_check", {}),
    storeUpdateCameBack: () => invokeCommand("store_update_came_back", {}),
    storeUpdateRestart: () => invokeCommand("store_update_restart", {}),
    storeUpdateWorking: () => invokeCommand("store_update_working", {}),
    storeUpdateRaise: () => invokeCommand("store_update_raise", {}),
    decideUpgrade: async (id, version, accept) => {
        await invokeCommand("upgrade_request_decide", { id, version, accept });
    },
    decideDesktop: async (id, choice) => {
        await invokeCommand("desktop_request_decide", { id, choice });
    },
    stopDesktop: async (blockId) => {
        await invokeCommand("desktop_stop", { block_id: blockId });
    },
    attestOperator: async (nonce) => {
        await invokeCommand("operator_attest", { nonce });
    },
    forgetWidgetKey: async (publisher) => {
        await invokeCommand("widget_approval_decide", { id: publisher, hash: "", decision: "forget_key" });
    },
    rememberedSignins: (args) => invokeCommand("credential_remembered", args),
    vault: (op, args) => invokeCommand("vault_op", { ...args, op }),
    google: (op, args) => invokeCommand("google_op", { ...args, op }),
    lanPairing: (args) => invokeCommand("lan_pairing_op", args),
    vaultReveal: (args) => invokeCommand("vault_reveal", args),
    vaultCopy: (args) => invokeCommand("vault_copy", args),
    vaultConfirmBegin: (args) => invokeCommand("vault_confirm_begin", args),
    vaultConfirmAnswer: (args) => invokeCommand("vault_confirm_answer", args),
    vaultConfirmStatus: () => invokeCommand("vault_confirm_status", {}),
    vaultConfirmPassphrase: (args) => invokeCommand("vault_confirm_passphrase", args),
    vaultExport: (args) => invokeCommand("vault_export", args),
    vaultKeyBackup: (args) => invokeCommand("vault_key_backup", args),
    vaultKeyRestore: (args) => invokeCommand("vault_key_restore", args),
    vaultImport: (args) => invokeCommand("vault_import", args),
    vaultImportDelete: (args) => invokeCommand("vault_import_delete", args),
};

/** The flat `AppApi` methods added by slice 5 of the host seam, on CEF. */
export const cefHostMisc = {
    openExternalChecked: async (url: string) => {
        await invokeCommand("open_external", { url });
    },
    // The system browser opens whenever asked: nothing to reserve.
    reserveExternalWindow: (): ExternalWindow | null => null,
    readClipboardText: () => invokeCommand<string>("read_clipboard", {}),
    readClipboardAttachments: () =>
        invokeCommand<{ text: string; paths: string[] }>("read_clipboard_attachments", {}),
    writeClipboardText: async (text: string) => {
        await invokeCommand("write_clipboard", { text });
    },
    writeClipboardImage: async (png: string) => {
        await invokeCommand("write_clipboard_image", { png });
    },
    // The host keeps one entry per window; name ours (drag_stash.rs).
    consumeDroppedFilePaths: () =>
        invokeCommand<string[]>("consume_drag_paths", { windowLabel: ownWindowLabel() }),
    registerFileDrag: (paths: string[]) => invokeCommand<string | null>("register_file_drag", { paths }),
    peekDroppedFilePaths: () => invokeCommand<string[]>("peek_drag_paths", { windowLabel: ownWindowLabel() }),
    copyFileToDir: (sourcePath: string, targetDir: string) =>
        invokeCommand<string>("copy_file_to_dir", { sourcePath, targetDir }),
    openDataDirInFileManager: async () => {
        await invokeCommand("open_in_file_manager", { target: "data" });
    },
    getHostInfo: () => invokeCommand<Record<string, unknown>>("get_host_info", {}),
    setTaskbarAttention: async (windowLabel: string, count: number, inputCount: number) => {
        await invokeCommand("set_taskbar_attention", { label: windowLabel, count, input_count: inputCount });
    },
    takeBackgroundAudit: () => invokeCommand<unknown>("background_audit_take", {}),
    listIncidents: () => invokeCommand<unknown>("incidents_list", {}),
    acknowledgeIncident: (id: string) => invokeCommand<unknown>("incident_acknowledge", { id }),
} satisfies Partial<AppApi>;

/** This window's label, as set by the host on its startup URL (`?windowLabel=`). */
function ownWindowLabel(): string {
    try {
        return new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
    } catch {
        return "main";
    }
}
