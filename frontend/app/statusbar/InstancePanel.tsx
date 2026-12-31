// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * InstancePanel — popover anchored under the version chip in the status
 * bar's bottom-right. Surfaces "About" metadata + a list of open windows
 * in this AgentMux process, with actions to focus a window or open a
 * new one. Replaces the version chip's old "click → openNewWindow"
 * behaviour with a richer affordance.
 *
 * Spec: SPEC_VERSION_INSTANCE_PANEL_2026_04_25.md
 *
 * The window list is the open workspace's (a named set of windows,
 * SPEC_WORKSPACES_2026_10_23.md §5): headed by its name, renamed by
 * double-click or F2; its open windows, then its closed ones greyed. Every
 * line ends in a trash (disabled for the only open window): it removes an
 * open or closed window, or closes a floating pane, and the panel stays open.
 * A closed window's reopen sits left of its trash.
 *
 * V1 scope: about-info + windows + actions. LAN peers stay in
 * HostPopover (they already have a richer hover-rich detail view).
 * Per-window token totals deferred until token-usage is per-window.
 */

import { getApi, openFloatingPaneEntriesAtom, openWindowEntriesAtom, type FloatingPaneEntry, type WindowEntry } from "@/store/global";
import { resolveFloatingName } from "./instance-floating-name";
import { MaintenanceSection } from "./MaintenanceSection";
import { hostHas } from "@/util/host-caps";
import { liveWindowOpacity, setWindowOpacityFor } from "@/app/store/window-opacity-store";
import { nearestStep, OPACITY_STEPS } from "@/app/store/window-opacity/steps";
import { AnchoredPopover, type PopoverAnchor } from "@/app/element/anchored-popover";
import { type ClosedWindow } from "@/store/services";
import { reopenClosedWindow } from "@/app/window/window-close";
import { useInstancePanelDeletes } from "./instance-panel-deletes";
import { RemoveWindowPanel } from "./RemoveWindowPanel";
import { createSignal, onCleanup, Show, type JSX } from "solid-js";
import { DeleteWorkspacePanel } from "./DeleteWorkspacePanel";
import { useWorkspacePanelRequest } from "./workspace-panel-request";
import { isHeldWindow, useSlotKeys } from "./window-slot-keys";
import { useClosedWindows } from "./useClosedWindows";
import { useTrashedWindows } from "./useTrashedWindows";
import {
    reconcileWhenLauncherSilent,
    useAboutDetails,
    useLiveEntries,
    useWindowIdentity,
    useWindowLabel,
    useWindowRename,
    useWorkspaceRename,
} from "./instance-panel-state";
import { WindowSlotList } from "./InstancePanelRows";
import { AboutSection, FloatingPanesSection, PanelFooter, WorkspaceTitle } from "./InstancePanelSections";
import { t } from "@/app/i18n/i18n";

interface InstancePanelProps {
    /** The status bar's version chip. */
    anchor: PopoverAnchor;
    onClose: () => void;
}

const POPOVER_WIDTH = 320;

// Inline opacity control — shares one row with the window/pane name
// (docs/specs/instance-panel-floating-panes.md §3.3). `persistWindowId`
// present → window rows persist to `window:opacity` meta on release;
// null → floating panes, session-only (a floater has no backing window
// object to persist to, and doesn't survive an app restart anyway).
// stopPropagation on all three event kinds so a slider drag/keypress
// never triggers the row's focus or rename handlers.
const OpacityControl = (p: {
    label: string;
    persistWindowId: string | null;
    currentOpacity: () => number;
}): JSX.Element => (
    // Only a host that can make its windows see-through has opacity to set.
    <Show when={hostHas("windowTransparency")}>
        <span
            class="instance-panel-opacity"
            onClick={(e) => e.stopPropagation()}
            onDblClick={(e) => e.stopPropagation()}
            onKeyDown={(e) => e.stopPropagation()}
        >
            {/* The thumb moves over the steps, which are not evenly spaced. */}
            <input
                type="range"
                class="instance-panel-opacity-slider"
                min={0}
                max={OPACITY_STEPS.length - 1}
                step={1}
                value={OPACITY_STEPS.indexOf(nearestStep(p.currentOpacity()))}
                aria-valuetext={`${Math.round(p.currentOpacity() * 100)}%`}
                title={t("instancePanelParts.opacity")}
                aria-label={t("instancePanelParts.opacity")}
                // The AgentMux logo's Opacity sets the same value through
                // the same setter (SPEC_PER_WINDOW_THEME_AND_OPACITY §4.2).
                onInput={(e) =>
                    setWindowOpacityFor(
                        { label: p.label, windowId: p.persistWindowId },
                        OPACITY_STEPS[Number(e.currentTarget.value)],
                        "live",
                    )
                }
                onChange={(e) =>
                    setWindowOpacityFor(
                        { label: p.label, windowId: p.persistWindowId },
                        OPACITY_STEPS[Number(e.currentTarget.value)],
                        "commit",
                    )
                }
            />
            <span class="instance-panel-opacity-value">
                {/* Live store value tracks the drag tick-by-tick; falls back
                    to the row's resolved opacity when the store has no entry
                    yet this session. */}
                {Math.round((liveWindowOpacity(p.label) ?? p.currentOpacity()) * 100)}%
            </span>
        </span>
    </Show>
);

// The rows' right-click menu is drawn outside the popover: a press in it is not a press outside the panel.
const inRightClickMenu = (target: Node) => !!(target instanceof Element ? target : target.parentElement)?.closest(".menu, .sub-menu");

export const InstancePanel = (props: InstancePanelProps): JSX.Element => {
    const about = useAboutDetails();
    const entries = openWindowEntriesAtom;
    const myLabel = useWindowLabel();
    reconcileWhenLauncherSilent();

    const { resolveEntryWindowId, resolveName } = useWindowIdentity(myLabel);
    const live = useLiveEntries(entries, resolveEntryWindowId);
    const { visibleEntries, hide } = useTrashedWindows(live); // a window just removed leaves the list at once
    const floating = useTrashedWindows(openFloatingPaneEntriesAtom);
    const { closed, refreshClosed } = useClosedWindows(() => visibleEntries().length, () => placeSlots());
    const onlyOpenWindow = () => visibleEntries().length <= 1;
    const reopen = (w: ClosedWindow) => {
        if (!isHeldWindow(w)) void reopenClosedWindow(w.workspaceid).then(refreshClosed);
    };
    const windowRename = useWindowRename(entries, resolveEntryWindowId);
    const workspaceRename = useWorkspaceRename();
    // Rename and Delete workspace…, from the logo menu and the palette, are answered here (workspace-panel-request.ts).
    const [deletingWorkspace, setDeletingWorkspace] = createSignal(false);
    useWorkspacePanelRequest({ rename: workspaceRename.enter, delete: () => setDeletingWorkspace(true) });

    const focusWindow = async (label: string) => {
        if (label === myLabel()) return; // already focused
        try {
            await getApi().focusWindow(label);
        } catch (e) {
            console.error("[InstancePanel] focusWindow failed:", e);
        }
    };

    // On unmount, flush any rename still open: StatusBar's outside-click dismiss can unmount the
    // input before its onBlur fires (#569).
    onCleanup(() => {
        workspaceRename.commit();
        windowRename.flush();
    });

    const { openByKey, closedByKey, slotKeys, placeSlots, discard } = useSlotKeys(visibleEntries, closed, resolveEntryWindowId, resolveName);
    const nameOf = (entry: WindowEntry) => resolveName(entry, visibleEntries().findIndex((e) => e.label === entry.label));
    const floatingNameOf = (entry: FloatingPaneEntry) => resolveFloatingName(entry, floating.visibleEntries().indexOf(entry));
    const deletes = useInstancePanelDeletes({ onlyOpenWindow, resolveEntryWindowId, nameOf, floatingNameOf, discard, hide, hideFloating: floating.hide, refreshClosed });
    const rowContext = { OpacityControl, entries: visibleEntries, myLabel, rename: windowRename, resolveName, onlyOpenWindow, focusWindow, remove: deletes.removeOpen };

    return (
        // Portaled through AnchoredPopover like every other status bar panel.
        // It used to render inside `.status-bar`, inheriting its zoom while
        // placing itself with real-pixel bottom/right, so it drifted off the
        // chip at any zoom but 100% (REPORT_CHROME_ZOOM_POPOVERS_2026_10_02 §4).
        <AnchoredPopover
            anchor={props.anchor}
            placement="top-end"
            fitHeight
            onDismiss={props.onClose}
            keepOpenOn={inRightClickMenu}
            class="instance-panel"
            role="dialog"
            aria-label={t("instancePanelParts.aria")}
            style={{ width: `${POPOVER_WIDTH}px` }}
        >
            <AboutSection about={about} />
            <div class="instance-panel-divider" />
            <div class="instance-panel-section">
                <WorkspaceTitle rename={workspaceRename} windowCount={() => visibleEntries().length + closed().length} />
                <WindowSlotList
                    slotKeys={slotKeys}
                    openByKey={openByKey}
                    closedByKey={closedByKey}
                    context={rowContext}
                    reopen={reopen}
                    removeClosed={deletes.removeClosed}
                />
                <RemoveWindowPanel question={deletes.removeQuestion} clear={deletes.clearRemoveQuestion} />
                <Show when={deletingWorkspace()}>
                    <DeleteWorkspacePanel done={() => setDeletingWorkspace(false)} />
                </Show>
            </div>
            <div class="instance-panel-divider" />
            <FloatingPanesSection entries={floating.visibleEntries} OpacityControl={OpacityControl} remove={deletes.removeFloating} />
            <div class="instance-panel-divider" />
            <div class="instance-panel-section">
                <MaintenanceSection />
            </div>
            <div class="instance-panel-divider" />
            <PanelFooter onClose={props.onClose} />
        </AnchoredPopover>
    );
};

InstancePanel.displayName = "InstancePanel";
