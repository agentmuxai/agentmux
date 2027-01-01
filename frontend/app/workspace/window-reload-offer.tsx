// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The offer a window makes when its own display has gone wrong (a tab that stopped following the active one, panes the
 * layout holds that are not mounted, a burst of errors it could not contain): a line saying so and a way to reload it.
 * Never a reload of its own accord, which would lose a composer draft or a drag under way. The first two take
 * themselves back when the window recovers; the burst of errors stays until the person dismisses it.
 */

import { CloseButton } from "@/app/element/ui";
import { Button } from "@/app/element/ui/Button";
import { t } from "@/app/i18n/i18n";
import { getApi } from "@/store/global";
import { focusWhenRendered } from "@/util/focusutil";
import { createEffect, Show, type Accessor, type JSX } from "solid-js";

export type ReloadOfferReason = "tabs" | "panes" | "errors" | "gone" | "gone-floating";
type StandingReloadOffers = Record<Exclude<ReloadOfferReason, "gone" | "gone-floating">, boolean>;

const MESSAGES: Record<ReloadOfferReason, () => string> = {
    tabs: () => t("window.reloadOffer.tabs"),
    panes: () => t("window.reloadOffer.panes"),
    errors: () => t("window.reloadOffer.errors"),
    gone: () => t("window.reloadOffer.gone"),
    "gone-floating": () => t("window.reloadOffer.goneFloating"),
};

/** The offer to show of the ones standing: the tab that is wrong before panes missing before errors. */
export function chosenReloadOffer(standing: StandingReloadOffers): ReloadOfferReason | null {
    return standing.tabs ? "tabs" : standing.panes ? "panes" : standing.errors ? "errors" : null;
}

export function WindowReloadOffer(props: {
    reason: Accessor<ReloadOfferReason | null>;
    onDismiss: () => void;
    onAction?: () => void;
}): JSX.Element {
    let reloadButton: HTMLButtonElement | undefined;
    createEffect(() => {
        if (props.reason() !== "gone" && props.reason() !== "gone-floating") return;
        focusWhenRendered(() => reloadButton);
    });
    return (
        <Show when={props.reason()}>
            {(reason) => {
                const gone = reason() === "gone" || reason() === "gone-floating";
                const floating = reason() === "gone-floating";
                return (
                    <div
                        role="alert"
                        class="flex flex-row items-center gap-3"
                        style={{
                            position: "absolute",
                            bottom: gone ? "auto" : "16px",
                            left: "50%",
                            "white-space": gone ? "normal" : "nowrap",
                            "max-width": gone ? "calc(100% - 24px)" : undefined,
                            width: gone ? "max-content" : undefined,
                            top: gone ? "50%" : "auto",
                            transform: gone ? "translate(-50%, -50%)" : "translateX(-50%)",
                            "z-index": 20,
                            padding: "6px 10px",
                            "border-radius": "var(--radius-sm)",
                            border: "1px solid var(--warning-color)",
                            background: "var(--modal-bg-color)",
                            "box-shadow": "0 4px 16px rgba(0, 0, 0, 0.4)",
                        }}
                    >
                        <span style={{ "min-width": gone ? "0" : undefined }}>{MESSAGES[reason()]()}</span>
                        <Button
                            ref={(element) => (reloadButton = element)}
                            tone="accent"
                            density="compact"
                            icon={floating ? "xmark" : "rotate-right"}
                            style={{ "flex-shrink": "0" }}
                            onClick={() => (floating ? props.onAction?.() : getApi().reloadWindow())}
                        >
                            {t(floating ? "window.reloadOffer.close" : "window.reloadOffer.reload")}
                        </Button>
                        <Show when={reason() === "errors"}>
                            <CloseButton label={t("window.reloadOffer.dismiss")} onClick={props.onDismiss} />
                        </Show>
                    </div>
                );
            }}
        </Show>
    );
}
