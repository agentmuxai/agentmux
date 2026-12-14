// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * DiskVolumesPopover — click-opened panel anchored under the status-bar Disk
 * readout. Lists every mounted volume with its free space. The backend
 * publishes per-volume capacity in the same `sysinfo`/`local` event the rest
 * of the status bar consumes (`disk:vol:<mount>:free_gb` / `:total_gb`, see
 * sysinfo.rs::get_disk_data), so this is a pure-frontend view — the sibling
 * of CpuCoresPopover's per-core panel, rendered through the same
 * AnchoredPopover but left-aligned
 * to the pill (top-start) rather than CPU's right-aligned (top-end) — per
 * request, the panel's left edge lines up with the pill's left edge.
 */

import { createSignal, Index, onCleanup, onMount, Show, type JSX } from "solid-js";
import { AnchoredPopover, type PopoverAnchor } from "@/app/element/anchored-popover";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { diskFreeColor, formatDiskGb, parseDiskVolumes, type DiskVolume } from "./disk-volumes";
import { t } from "@/app/i18n/i18n";

interface DiskVolumesPopoverProps {
    /** The status bar's Disk readout. */
    anchor: PopoverAnchor;
    onClose: () => void;
    /** Parent's latest parsed snapshot — seeds the list so opening the panel
     *  shows data immediately instead of "Reading drives…" until the next
     *  sysinfo tick (the MPS route suppresses event replay for this second
     *  subscription, so a fresh mount would otherwise start empty). */
    initialVolumes?: DiskVolume[];
}

export const DiskVolumesPopover = (props: DiskVolumesPopoverProps): JSX.Element => {
    const [volumes, setVolumes] = createSignal<DiskVolume[]>(props.initialVolumes ?? []);

    onMount(() => {
        const unsub = onMuxEvent(WpsEvent.SysInfo, (data) => {
                const vals = data.values;
                setVolumes(parseDiskVolumes(vals));
            }, "local");
        onCleanup(() => unsub?.());
    });

    const usedPct = (v: DiskVolume): number => {
        if (v.totalGb <= 0) return 0;
        return Math.min(100, Math.max(0, ((v.totalGb - v.freeGb) / v.totalGb) * 100));
    };

    return (
        <AnchoredPopover
            anchor={props.anchor}
            placement="top-start"
            fitHeight
            onDismiss={props.onClose}
            class="disk-volumes-popover"
            role="dialog"
            aria-label={t("diskVolumes.aria")}
            style={{ width: "300px" }}
        >
            <div class="disk-volumes-header">
                <span class="disk-volumes-title">{t("diskVolumes.title")}</span>
                <span class="disk-volumes-count">
                    {t("diskVolumes.count", { count: volumes().length })}
                </span>
            </div>

            <Show
                when={volumes().length > 0}
                fallback={<div class="disk-volumes-empty">{t("diskVolumes.reading")}</div>}
            >
                <div class="disk-volumes-list">
                    <Index each={volumes()}>
                        {(v) => (
                            <div class="disk-volume">
                                <span class="disk-volume-label">{v().label}</span>
                                <span class="disk-volume-bar" aria-hidden="true">
                                    <span
                                        class="disk-volume-bar-fill"
                                        style={{ width: `${usedPct(v())}%` }}
                                    />
                                </span>
                                <span
                                    class="disk-volume-free"
                                    style={{ color: diskFreeColor(v().freeGb, v().totalGb) }}
                                >
                                    {t("diskVolumes.freeOf", { free: formatDiskGb(v().freeGb), total: formatDiskGb(v().totalGb) })}
                                </span>
                            </div>
                        )}
                    </Index>
                </div>
            </Show>
        </AnchoredPopover>
    );
};

DiskVolumesPopover.displayName = "DiskVolumesPopover";
