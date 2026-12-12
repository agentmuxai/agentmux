// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Cloud presence: whether this computer's presence record reaches the cloud,
// which is how your signed-in devices list it when they aren't on this
// network, in one line, and "Publish now". The publisher and its states are
// crates/srv-core/src/muxbus/wan_presence.rs. The "Publish this computer to my
// devices" switch below it is devices-section.tsx's.

import { t } from "@/app/i18n/i18n";
import { Button } from "@/app/element/ui";
import { createSignal, onCleanup, onMount, Show, type JSX } from "solid-js";

import { RpcApi, type PresenceOffReason, type PresenceStatusResult } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { settingEntry, type SettingsIndexEntry } from "../settings-model";

export const CLOUD_PRESENCE_SETTING = settingEntry({
    id: "devices.cloud_presence",
    labelKey: "settings.devices.cloudPresence.label",
    descriptionKey: "settings.devices.cloudPresence.description",
    section: "devices",
    keywords: ["cloud", "presence", "online", "publish", "relay", "remote", "offline", "mobile"],
});

/** How often the line re-reads the status while it is shown. */
export const POLL_MS = 3000;

/** "12 s", "4 min", "2 h". */
export function span(ms: number): string {
    const s = Math.max(0, Math.round(ms / 1000));
    if (s < 60) return `${s} s`;
    if (s < 3600) return `${Math.round(s / 60)} min`;
    return `${Math.round(s / 3600)} h`;
}

/** "in 40 s", or "now" once it is due. */
function when(atMs: number | undefined, nowMs: number): string {
    return atMs == null || atMs - nowMs < 1000 ? t("settingsPresence.now") : t("settingsPresence.in", { span: span(atMs - nowMs) });
}

/** Why an install doesn't publish, after "Off". */
function offReason(reason: PresenceOffReason): string {
    switch (reason) {
        case "setting":
            return t("settingsPresence.offSetting");
        case "dev_build":
            return t("settingsPresence.offDevBuild");
        case "headless":
            return t("settingsPresence.offHeadless");
        case "isolated_home":
            return t("settingsPresence.offIsolatedHome");
        case "test_harness":
            return t("settingsPresence.offTest");
    }
}

/** States in which "Publish now" has nothing to do. */
const NOTHING_TO_PUBLISH: ReadonlySet<PresenceStatusResult["state"]> = new Set(["signed_out", "signed_off", "off"]);

/** The status in one line of plain words. */
export function presenceLine(status: PresenceStatusResult, nowMs: number): string {
    const why = status.last_error ? ` (${status.last_error})` : "";
    switch (status.state) {
        case "signed_out":
            return t("settingsPresence.signedOut");
        case "signed_off":
            return t("settingsPresence.signedOff");
        case "off":
            return status.off_reason ? offReason(status.off_reason) : t("settingsPresence.off");
        case "publishing":
            return status.last_ok_ms == null ? t("settingsPresence.published") : t("settingsPresence.publishedAgo", { span: span(nowMs - status.last_ok_ms) });
        case "retrying":
            return t("settingsPresence.retrying", { when: when(status.next_try_ms, nowMs), why });
        case "unsupported":
            return t("settingsPresence.unsupported", { when: when(status.next_try_ms, nowMs) });
        case "rejected":
            return t("settingsPresence.rejected", { why, when: when(status.next_try_ms, nowMs) });
    }
}

export function CloudPresence(): JSX.Element {
    const [status, setStatus] = createSignal<PresenceStatusResult | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [now, setNow] = createSignal(Date.now());
    const [publishing, setPublishing] = createSignal(false);

    const load = async () => {
        // The page's RPC client exists only once initWshrpc has run: until then there
        // is nothing to ask, so keep the "Loading" line and try again on the next poll.
        if (TabRpcClient == null) return;
        try {
            setStatus(await RpcApi.PresenceStatusCommand(TabRpcClient));
            setError(null);
        } catch (e) {
            setStatus(null);
            setError(e instanceof Error ? e.message : String(e));
        }
        setNow(Date.now());
    };
    onMount(() => void load());
    const timer = setInterval(() => void load(), POLL_MS);
    onCleanup(() => clearInterval(timer));

    const publishNow = async () => {
        if (TabRpcClient == null) return;
        setPublishing(true);
        try {
            await RpcApi.PresencePublishNowCommand(TabRpcClient);
            await load();
        } catch (e) {
            setError(t("settingsPresence.publishFailed", { message: e instanceof Error ? e.message : String(e) }));
        } finally {
            setPublishing(false);
        }
    };

    const canPublish = () => {
        const s = status();
        return s != null && !NOTHING_TO_PUBLISH.has(s.state);
    };

    const line = () => {
        const s = status();
        return s ? presenceLine(s, now()) : (error() ?? "Loading…");
    };

    return (
        <div id={`setting-${CLOUD_PRESENCE_SETTING.id}`} class="setting-row">
            <div class="setting-devices-description">{CLOUD_PRESENCE_SETTING.description}</div>
            <div class="setting-presence">
                <span class="setting-presence-line" role="status">
                    {line()}
                </span>
                <Button
                    busy={publishing()}
                    disabled={!canPublish()}
                    onClick={() => publishNow()}
                >
                    {t("settingsPresence.publishNow")}
                </Button>
            </div>
            <Show when={status()?.note}>{(note) => <div class="setting-presence-note">{note()}</div>}</Show>
        </div>
    );
}
