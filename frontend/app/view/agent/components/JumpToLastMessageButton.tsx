// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Jump to the person's last (and earlier) messages: an icon-only button in the composer strip,
 * directly left of the View eye. A click runs the same previous-message action as Alt+Up; mouse-down
 * default is prevented for mouse pointers so focus stays where it was (the composer or a field).
 */

import type { Accessor } from "solid-js";
import { Button } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { shortcutFor } from "@/app/keybindings";

export function JumpToLastMessageButton(props: { onClick: () => void; atOldest?: Accessor<boolean> }) {
    const ended = () => props.atOldest?.() ?? false;
    const label = () => (ended() ? t("agentJump.noEarlier") : t("agentJump.previous"));
    return (
        <Button
            density="compact"
            icon="arrow-up"
            class="agent-jump-last-message"
            data-strip-button
            disabled={ended()}
            aria-label={label()}
            {...tip(
                ended() ? t("agentJump.noEarlier") : t("agentJump.previousTip", { key: shortcutFor("agent:message:previous") }),
                { instant: true }
            )}
            onMouseDown={(e) => {
                // Mouse only: touch and pen clicks may move focus as a tap normally does.
                const pointerType = (e as unknown as { pointerType?: string }).pointerType;
                if (!pointerType || pointerType === "mouse") e.preventDefault();
            }}
            onClick={() => {
                if (!ended()) props.onClick();
            }}
        />
    );
}
