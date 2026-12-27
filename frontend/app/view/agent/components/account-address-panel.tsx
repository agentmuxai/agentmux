// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The panel in the composer strip where an address is typed for an account whose sign-in reports none. Enter saves,
 * Escape closes without saving, and saving an empty field takes a typed address off.
 */

import { createSignal, onMount, Show, type JSX } from "solid-js";

import { Button, CloseButton, Field, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { focusOnOpen } from "@/util/focusutil";

import { isTypedAddress } from "./typed-address";

export interface AddressPanelProps {
    /** The typed address as it stands, "" when none. */
    value: string;
    /** Stores it ("" takes it off). Rejects with what the server said. */
    onSave: (email: string) => Promise<unknown>;
    onClose: () => void;
    /** The chip's account menu, when there is another account to switch to. */
    onSwitchAccount?: (e: MouseEvent) => void;
}

export function AccountAddressPanel(props: AddressPanelProps): JSX.Element {
    const opened = props.value;
    const [email, setEmail] = createSignal(opened);
    const [error, setError] = createSignal<string>();
    const [saving, setSaving] = createSignal(false);
    let input: HTMLInputElement | undefined;
    onMount(() => focusOnOpen(input!));

    const save = async () => {
        const text = email().trim();
        // A save records who added the address, so an untouched one is not sent.
        if (text === opened) {
            props.onClose();
            return;
        }
        if (text && !isTypedAddress(text)) {
            setError(t("composerStrip.addressInvalid"));
            return;
        }
        setSaving(true);
        try {
            await props.onSave(text);
            props.onClose();
        } catch (e) {
            setError(t("composerStrip.addressNotSaved", { why: (e as Error)?.message ?? String(e) }));
        } finally {
            setSaving(false);
        }
    };

    return (
        <form
            class="agent-composer-strip-address"
            onSubmit={(e) => {
                e.preventDefault();
                void save();
            }}
            onKeyDown={(e) => {
                if (e.key !== "Escape") return;
                e.preventDefault();
                e.stopPropagation();
                props.onClose();
            }}
        >
            <Field label={t("composerStrip.addressLabel")} description={t("composerStrip.addressHelp")} error={error()} layout="compact">
                <TextInput
                    ref={(el: HTMLInputElement) => (input = el)}
                    type="text"
                    inputMode="email"
                    autocomplete="off"
                    placeholder={t("composerStrip.addressExample")}
                    maxLength={254}
                    value={email()}
                    onInput={(e) => {
                        setEmail(e.currentTarget.value);
                        setError(undefined);
                    }}
                />
            </Field>
            <Button type="submit" disabled={saving()}>
                {t("composerStrip.addressSave")}
            </Button>
            <Show when={props.onSwitchAccount}>
                <Button variant="link" type="button" onClick={(e: MouseEvent) => props.onSwitchAccount?.(e)}>
                    {t("composerStrip.addressSwitch")}
                </Button>
            </Show>
            <CloseButton tooltip={false} onClick={() => props.onClose()} />
        </form>
    );
}
