// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Jump to the person's last (and earlier) messages: an icon-only button in the composer strip,
 * directly left of the View eye. A click runs the same previous-message action as Alt+Up; mouse-down
 * default is prevented for mouse pointers so focus stays where it was (the composer or a field).
 * While Up waits for earlier messages the arrow is a spinner; the button still takes presses, each one message further.
 */

import { Show, type Accessor } from "solid-js";
import { Button } from "@/app/element/ui";
import { UiIcon } from "@/app/element/ui/shared";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { shortcutFor } from "@/app/keybindings";
import type { JumpPhase } from "../hooks/walk-back";

/** Mouse only: touch and pen clicks may move focus as a tap normally does. */
export function keepFocusOnMouseDown(e: MouseEvent): void {
    const pointerType = (e as unknown as { pointerType?: string }).pointerType;
    if (!pointerType || pointerType === "mouse") e.preventDefault();
}

export function JumpToLastMessageButton(props: {
    onClick: () => void;
    atOldest?: Accessor<boolean>;
    phase?: Accessor<JumpPhase>;
    ref?: (el: HTMLElement) => void;
}) {
    const ended = () => props.atOldest?.() ?? false;
    const looking = () => props.phase?.() === "looking";
    const failed = () => props.phase?.() === "failed";
    // The note over the transcript is up (EarlierMessagesStatus): a tip beside it would say the same words again.
    const noted = () => (props.phase?.() ?? "idle") !== "idle";
    const said = () => (ended() ? t("agentJump.noEarlier") : looking() ? t("agentJump.looking") : failed() ? t("agentJump.failed") : null);
    return (
        <Button
            ref={(el: HTMLButtonElement) => props.ref?.(el)}
            density="compact"
            icon={looking() ? undefined : "arrow-up"}
            tone={failed() ? "danger" : undefined}
            class="agent-jump-last-message"
            data-strip-button
            // Not `disabled`: such a button hears no mouse-down, and a click on it moved the focus to the pane.
            aria-disabled={ended() ? "true" : undefined}
            data-jump-phase={props.phase?.()}
            aria-label={said() ?? t("agentJump.previous")}
            {...tip(
                noted() ? null : (said() ?? t("agentJump.previousTip", { key: shortcutFor("agent:message:previous") })),
                { instant: true }
            )}
            onMouseDown={keepFocusOnMouseDown}
            onClick={() => {
                if (!ended()) props.onClick();
            }}
        >
            <Show when={looking()}>
                <UiIcon name="spinner" spin />
            </Show>
        </Button>
    );
}
