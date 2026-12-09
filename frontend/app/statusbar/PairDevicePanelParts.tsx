// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The pairing panel's views, over a state from PairDevicePanelState.ts: the buttons, the notes and the QR.

import { Button } from "@/app/element/ui";
import { Show, type Accessor, type JSX } from "solid-js";
import type { PairDeviceState } from "./PairDevicePanelState";
import { PlaceText } from "@/app/element/PlaceLink";
import { t } from "@/app/i18n/i18n";

export function PairButtons(props: { s: PairDeviceState; lan: Accessor<boolean> }): JSX.Element {
    const { s, lan } = props;
    return (
        <div class="status-bar-popover-row" style={{ "padding-left": "12px" }}>
            <Show
                when={s.pairing()}
                fallback={
                    <Button density="compact" disabled={!lan() || s.busy()} onClick={() => s.start()}>
                        {t("pairDevice.pair")}
                    </Button>
                }
            >
                <Button density="compact" onClick={s.hide}>
                    {t("pairDevice.hide")}
                </Button>
                <Button density="compact" disabled={s.busy()} onClick={() => s.start()}>
                    {t("pairDevice.newCode")}
                </Button>
                <Button density="compact" disabled={!s.live()} onClick={s.copyLink}>
                    {s.copied() ? t("pairDevice.copied") : t("pairDevice.copyLink")}
                </Button>
            </Show>
        </div>
    );
}

export function PairNotes(props: { s: PairDeviceState; lan: Accessor<boolean> }): JSX.Element {
    const { s, lan } = props;
    return (
        <>
            <Show when={!lan()}>
                <div class="status-bar-pair-note">
                    {t("pairDevice.lanOff")}
                </div>
            </Show>
            <Show when={s.error()}>
                <div class="status-bar-pair-note status-bar-pair-note--warn" role="alert">
                    ⚠ {s.error()}
                </div>
            </Show>
            <Show when={s.paired()}>
                <div class="status-bar-pair-note" role="status">
                    <PlaceText k="pairDevice.paired" params={{ name: s.paired() }} />
                </div>
            </Show>
        </>
    );
}

function QrPanel(props: { s: PairDeviceState }): JSX.Element {
    const s = props.s;
    return (
        <div class="status-bar-qr-panel">
            <canvas ref={s.setCanvas} class="status-bar-qr-canvas" aria-label={t("pairDevice.qrAria")} />
            <Show when={s.qrFailed()}>
                <div class="status-bar-pair-note status-bar-pair-note--warn" role="alert">
                    {t("pairDevice.qrFailed")}{" "}
                    <Button density="compact" onClick={s.retryQr}>
                        {t("pairDevice.tryAgain")}
                    </Button>
                </div>
            </Show>
            <div class="status-bar-qr-note" data-testid="pair-countdown">
                {t("pairDevice.scan", { left: s.left() })}
            </div>
            <div class="status-bar-qr-note">
                {t("pairDevice.explain")}
            </div>
        </div>
    );
}

/** The code on screen: the QR with its notes, or the line saying it expired. */
export function PairCode(props: { s: PairDeviceState }): JSX.Element {
    const s = props.s;
    return (
        <Show when={s.pairing()}>
            <Show
                when={s.live()}
                fallback={
                    <div class="status-bar-pair-note" role="status">
                        {t("pairDevice.expired")}
                    </div>
                }
            >
                <QrPanel s={s} />
            </Show>
        </Show>
    );
}
