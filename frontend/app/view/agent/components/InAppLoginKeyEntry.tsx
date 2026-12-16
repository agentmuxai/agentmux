// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An API key in place of the browser sign-in, for a provider whose harness takes one: a masked box with Save beside
 * it, or the key the Vault already holds. Where the provider only signs in through its own page, a line says so and
 * there is no box. The key is saved by `onSave`, which answers with an error to show here or null; the box clears
 * either way, so the value does not outlive the call.
 */

import { Button } from "@/element/button";
import { Field } from "@/app/element/ui/Field";
import { TextInput } from "@/app/element/ui/inputs";
import { t } from "@/app/i18n/i18n";
import { createSignal, Show, type JSX } from "solid-js";
import type { LoginSubject } from "../flows/login-subject";

export interface LoginKeyEntryProps {
    subject: LoginSubject;
    /** The account that already keeps a key for this provider, when there is one. */
    savedKeyName?: string;
    /** Saves the key; resolves with the error to show, or null when it was saved. */
    onSave: (key: string) => Promise<string | null>;
    /** Uses the saved key; resolves with the error to show, or null. */
    onUseSaved: () => Promise<string | null>;
}

/** The service's name as a person says it: "OpenAI", "Anthropic". */
export function keyServiceLabel(service: string): string {
    const known = t(`login.keyService.${service}`);
    return known.startsWith("login.keyService.") ? service : known;
}

export function LoginKeyEntry(props: LoginKeyEntryProps): JSX.Element {
    const [open, setOpen] = createSignal(false);
    const [value, setValue] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const service = () => keyServiceLabel(props.subject.apiKeyService ?? "");

    const run = async (work: () => Promise<string | null>) => {
        setBusy(true);
        setError(null);
        const failed = await work().catch((e: unknown) => (e as Error)?.message ?? String(e));
        // The box clears whatever came back: a key that was refused is typed again, not kept.
        setValue("");
        setError(failed);
        setBusy(false);
    };

    return (
        <Show
            when={props.subject.apiKeyService}
            fallback={
                <Show when={props.subject.signInOnlyVia}>
                    <div class="in-app-login-hint in-app-login-key-note">
                        {t("login.signInOnly", { provider: props.subject.label, via: props.subject.signInOnlyVia ?? "" })}
                    </div>
                </Show>
            }
        >
            <div class="in-app-login-key">
                <Show when={props.savedKeyName}>
                    <Button className="grey solid" disabled={busy()} onClick={() => void run(props.onUseSaved)}>
                        {t("login.keyUseSaved", { service: service() })}
                    </Button>
                </Show>
                <Show
                    when={open()}
                    fallback={
                        <Button className="grey" onClick={() => setOpen(true)}>
                            {t("login.useKey")}
                        </Button>
                    }
                >
                    <div class="in-app-login-key-row">
                        <Field
                            layout="compact"
                            label={t("login.keyField", { service: service() })}
                            description={t("login.keyHelp", { service: service() })}
                            error={error() ?? undefined}
                        >
                            <TextInput
                                variant="plain"
                                type="password"
                                autocomplete="off"
                                spellcheck={false}
                                value={value()}
                                disabled={busy()}
                                onInput={(e) => setValue(e.currentTarget.value)}
                                onKeyDown={(e) => {
                                    if (e.key === "Enter" && value().trim()) void run(() => props.onSave(value()));
                                }}
                            />
                        </Field>
                        <Button
                            className="grey solid"
                            disabled={busy() || !value().trim()}
                            onClick={() => void run(() => props.onSave(value()))}
                        >
                            {busy() ? "…" : t("login.keySave")}
                        </Button>
                    </div>
                    <Button className="grey" onClick={() => setOpen(false)}>
                        {t("login.keyBack")}
                    </Button>
                </Show>
                <Show when={!open() && error()}>
                    <div class="in-app-login-hint">{error()}</div>
                </Show>
            </div>
        </Show>
    );
}
