// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Shown when this srv started without the shared folder because another AgentMux of a different version holds it
// (registry/shared_guard.rs). The chip opens the one line and the fix; the version panel carries the update controls.

import { AnchoredPopover } from "@/app/element/anchored-popover";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { openVersionPanel } from "@/store/app-update";
import { Show, createSignal, type JSX } from "solid-js";
import { useHostFacts } from "./host-facts";
import { StatusChip } from "./StatusChip";

export const SharedFolderStatus = (): JSX.Element => {
    const facts = useHostFacts();
    const deferred = () => facts()?.shared_folder?.deferred ?? null;
    const [open, setOpen] = createSignal(false);
    let chipRef: HTMLElement | undefined;

    return (
        <Show when={deferred()}>
            {(owner) => (
                <>
                    <StatusChip
                        ref={(el) => {
                            chipRef = el;
                        }}
                        class="shared-folder-status"
                        data-tip={t("sharedFolderStatus.tip")}
                        aria-label={t("sharedFolderStatus.aria")}
                        aria-haspopup="dialog"
                        aria-expanded={open()}
                        onClick={() => setOpen(!open())}
                    >
                        <span class="status-icon" style={{ color: "var(--warning-text-color)" }} aria-hidden="true">
                            ⚠
                        </span>
                        <span style={{ color: "var(--warning-text-color)" }}>{t("sharedFolderStatus.label")}</span>
                    </StatusChip>
                    <Show when={open()}>
                        <AnchoredPopover
                            anchor={chipRef}
                            placement="top-end"
                            fitHeight
                            onDismiss={() => setOpen(false)}
                            operatorOnly
                            class="update-popover"
                            role="dialog"
                            aria-label={t("sharedFolderStatus.aria")}
                            style={{ width: "340px" }}
                        >
                            <div class="update-popover-title" style={{ color: "var(--warning-text-color)" }}>
                                {t("sharedFolderStatus.line", { label: owner().label, pid: owner().pid })}
                            </div>
                            <div class="update-popover-note">{owner().advice}</div>
                            <div class="update-popover-actions">
                                <Button
                                    density="compact"
                                    tone="accent"
                                    onClick={() => {
                                        setOpen(false);
                                        openVersionPanel();
                                    }}
                                >
                                    {t("sharedFolderStatus.openVersionPanel")}
                                </Button>
                            </div>
                        </AnchoredPopover>
                    </Show>
                </>
            )}
        </Show>
    );
};

SharedFolderStatus.displayName = "SharedFolderStatus";
