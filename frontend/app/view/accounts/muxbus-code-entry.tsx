// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The code part of an AgentMux Cloud sign-in. When the browser is not on the computer AgentMux runs on, the sign-in page shows
 * a code and the person pastes it here (`muxbus.login.code`). While a sign-in waits for the browser to come back by itself,
 * this offers the code instead. Every surface that starts a sign-in puts it under its choices.
 */

import { CopyButton } from "@/app/element/copybutton";
import { Button, Field, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { getApi } from "@/util/app-api";
import { createEffect, createSignal, Show, type JSX } from "solid-js";

import type { MuxBusController } from "./AgentMuxConnectPanel";
import "./muxbus-code-entry.scss";

export function MuxBusCodeEntry(props: { muxbus: MuxBusController }): JSX.Element {
    const [code, setCode] = createSignal("");
    // A code belongs to one sign-in: it does not come back with the next.
    createEffect(() => {
        if (!props.muxbus.codeWanted()) setCode("");
    });

    const send = async (event: Event) => {
        event.preventDefault();
        const value = code().trim();
        if (value && (await props.muxbus.submitCode(value))) setCode("");
    };

    return (
        <>
            <Show when={props.muxbus.codeWanted()}>
                <form class="muxbus-code-entry" onSubmit={(e) => void send(e)}>
                    <Field label={t("signin.code.label")} layout="compact" class="muxbus-code-field">
                        <TextInput autocomplete="off" spellcheck={false} value={code()} onInput={(e) => setCode(e.currentTarget.value)} />
                    </Field>
                    <Button type="submit" tone="accent" disabled={!code().trim()}>
                        {t("signin.code.submit")}
                    </Button>
                </form>
            </Show>
            <Show when={props.muxbus.canUseCodeInstead()}>
                <Button variant="link" class="muxbus-code-instead" onClick={() => props.muxbus.useCodeInstead()}>
                    {t("signin.code.instead")}
                </Button>
            </Show>
        </>
    );
}

/** While a sign-in waits, its page's address: to open again or on another computer, or to copy when no browser opened. */
export function MuxBusSignInAddress(props: { muxbus: MuxBusController; class: string }): JSX.Element {
    return (
        <Show when={props.muxbus.signInUrl()}>
            {(url) => (
                <div class={props.class}>
                    <a href={url()} target="_blank" rel="noopener noreferrer">
                        {t("signin.openPage")}
                    </a>
                    <CopyButton
                        title={t("signin.copyLink")}
                        onClick={async () => {
                            await getApi().writeClipboardText(url());
                        }}
                    />
                </div>
            )}
        </Show>
    );
}
