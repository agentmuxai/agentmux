// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { createSignal } from "solid-js";
import type { JSX } from "solid-js";
import { ConfirmModal } from "@/element/confirm-modal";
import { getObjectValue, makeORef } from "../store/mos";

export function TabCloseConfirmModal(props: {
    tabId: string;
    onConfirm: (skipFuture: boolean) => void;
    onCancel: () => void;
}): JSX.Element {
    const [skipFuture, setSkipFuture] = createSignal(false);
    const tabName = () => getObjectValue<Tab>(makeORef("tab", props.tabId))?.name ?? t("tabClose.thisTab");

    return (
        <ConfirmModal
            open={true}
            scope="window"
            title={t("tabClose.title", { name: tabName() })}
            description={t("tabClose.description")}
            confirmLabel={t("tabClose.confirm")}
            destructive={true}
            onConfirm={() => props.onConfirm(skipFuture())}
            onCancel={props.onCancel}
        >
            <label style={{ display: "flex", "align-items": "center", gap: "8px", cursor: "pointer", "font-size": "13px" }}>
                <input
                    type="checkbox"
                    checked={skipFuture()}
                    onChange={(e) => setSkipFuture(e.currentTarget.checked)}
                />
                {t("tabClose.dontAsk")}
            </label>
        </ConfirmModal>
    );
}
