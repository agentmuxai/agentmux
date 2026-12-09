// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { ConfirmModal } from "@/app/element/confirm-modal";
import type { PaneRequestProps } from "@/app/store/pane-requests";
import type { JSX } from "solid-js";

// Ctrl+Shift+K replaces the focused pane with Shortcuts, which discards
// what was in it. It used to happen on the key press alone, and the key is
// also delete-line in editors, so it asks first
// (docs/reports/REPORT_KEYBINDINGS_AUDIT_AND_CONSOLIDATION_2026_10_04.md §3.3).
export function ReplacePaneConfirm(props: { onConfirm: () => void } & PaneRequestProps): JSX.Element {
    return (
        <ConfirmModal
            open={true}
            scope="pane"
            title={t("replacePane.title")}
            description={t("replacePane.description")}
            confirmLabel={t("replacePane.confirm")}
            destructive
            onConfirm={() => {
                props.close();
                props.onConfirm();
            }}
            onCancel={props.close}
        />
    );
}
