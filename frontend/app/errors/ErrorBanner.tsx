// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * <ErrorBanner /> — the canonical AgentMux error frame.
 *
 * Renders the translated title + message + recovery hint, plus a small
 * collapsed *Details* disclosure for power users who want the raw
 * backend message and the AMX code (for support requests).
 *
 * Three usage patterns:
 *
 *   1. From a known wire object:
 *        <ErrorBanner error={errPayload} />
 *      where `errPayload` matches `{ code, message?, details? }`.
 *
 *   2. From a caught exception:
 *        try { ... } catch (e) {
 *            return <ErrorBanner error={e} />;
 *        }
 *
 *   3. From a free-text string:
 *        <ErrorBanner error="install timed out" />
 *      — renders as `AMX-LEGACY`.
 *
 * The translator handles all three uniformly.
 */

import { createMemo, createSignal, Show, type JSX } from "solid-js";
import { Button, CloseButton } from "@/app/element/ui";
import { translateError } from "./translate";
import "./ErrorBanner.scss";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";

interface ErrorBannerProps {
    /** Any of: wire-format object, Error instance, or string. */
    error: unknown;
    /** Optional dismiss handler — renders an × close button when set. */
    onDismiss?: () => void;
}

export const ErrorBanner = (props: ErrorBannerProps): JSX.Element => {
    // Memo so the 5+ `err()` reads per render don't re-translate; the
    // memo only re-runs when `props.error` actually changes.
    const err = createMemo(() => translateError(props.error));
    const [detailsOpen, setDetailsOpen] = createSignal(false);

    return (
        <div class="amx-error-banner" role="alert">
            <span class="amx-error-banner-icon" aria-hidden="true">⚠</span>
            <div class="amx-error-banner-body">
                <div class="amx-error-banner-title">{err().title}</div>
                <div class="amx-error-banner-message">{err().message}</div>
                <Show when={err().retry}>
                    <div class="amx-error-banner-retry">{err().retry}</div>
                </Show>
                <Show when={err().rawMessage && err().rawMessage !== err().message}>
                    <Button variant="link" class="amx-error-banner-details-toggle" onClick={() => setDetailsOpen((o) => !o)}>
                        {detailsOpen() ? t("errorBanner.hideDetails") : t("errorBanner.showDetails")}
                    </Button>
                    <Show when={detailsOpen()}>
                        <pre class="amx-error-banner-raw">{err().rawMessage}</pre>
                    </Show>
                </Show>
            </div>
            <code class="amx-error-banner-code" {...tip(t("errorBanner.codeTip"))}>
                {err().code}
            </code>
            <Show when={props.onDismiss}>
                <CloseButton
                    size="sm"
                    label={t("errorBanner.dismiss")}
                    tooltip={false}
                    class="amx-error-banner-dismiss"
                    onClick={() => props.onDismiss?.()}
                />
            </Show>
        </div>
    );
};

ErrorBanner.displayName = "ErrorBanner";
