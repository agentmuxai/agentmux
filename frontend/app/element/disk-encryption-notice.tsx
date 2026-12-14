// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Whether this computer's disk is encrypted, and a quiet notice when it is not.
// AgentMux seals its own secrets with the Vault key; provider CLIs keep their
// sign-ins where their own tool keeps them, and the disk's encryption is what
// protects those. Read from `/api/v1/app/disk-encryption`, which never elevates
// and never prompts; `unknown` is shown as such, never guessed.

import { Notice } from "@/app/element/ui";
import { diskEncryptionTool, readDiskEncryption, type DiskEncryption } from "@/app/element/disk-encryption";
import { t } from "@/app/i18n/i18n";
import { getPlatform } from "@/util/platformutil";
import { createSignal, onMount, Show, type JSX } from "solid-js";

/** The notice: a warning when the disk is not encrypted, one quiet line when it is, and it says
 *  so when it could not tell. Not a modal, and nothing here asks the person to do anything else.
 *  `quietWhenOn` leaves the "on" line out where an all-good line would be clutter (the Vault pane);
 *  the Settings row keeps it, so a person checking asks once and reads the answer. */
export function DiskEncryptionNotice(props: { class?: string; quietWhenOn?: boolean }): JSX.Element {
    const [state, setState] = createSignal<DiskEncryption | null>(null);
    onMount(() => {
        void readDiskEncryption().then(setState);
    });
    return (
        <Show when={state()}>
            {(answer) => (
                <Show when={!(props.quietWhenOn && answer() === "on")}>
                    <Notice
                        class={props.class}
                        tone={answer() === "off" ? "warning" : answer() === "on" ? "success" : "accent"}
                        icon="shield-halved"
                    >
                        <Show when={answer() === "off"} fallback={answer() === "on" ? t("security.diskEncryption.on") : t("security.diskEncryption.unknown")}>
                            {t("security.diskEncryption.off", { tool: diskEncryptionTool(getPlatform()) })}
                        </Show>
                    </Notice>
                </Show>
            )}
        </Show>
    );
}
