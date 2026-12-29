// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Whether this computer's disk is encrypted, and a quiet notice when it is not.
// AgentMux seals its own secrets with the Vault key; provider CLIs keep their
// sign-ins where their own tool keeps them, and the disk's encryption is what
// protects those. Read from `/api/v1/app/disk-encryption`, which never elevates
// and never prompts; `unknown` is shown as such, never guessed.

import { Notice } from "@/app/element/ui";
import { diskEncryptionTool, readDiskEncryption, type DiskEncryption, type DiskEncryptionReading } from "@/app/element/disk-encryption";
import { t } from "@/app/i18n/i18n";
import { serverCapIs } from "@/app/store/server-caps";
import { getPlatform } from "@/util/platformutil";
import { createSignal, onMount, Show, type JSX } from "solid-js";

/** The words for a reading, naming the answering server's own tool when the disk is not encrypted
 *  (the browser's platform when an older server did not say). */
function diskEncryptionWords(answer: DiskEncryption, server: NodeJS.Platform | null = null): string {
    if (answer === "off") return t("security.diskEncryption.off", { tool: diskEncryptionTool(server ?? getPlatform()) });
    if (answer === "on") return t("security.diskEncryption.on");
    return t("security.diskEncryption.unknown");
}

/** Whether the disk is the person's to encrypt. In a cloud workspace it is not, so neither notice says anything there. */
const ownDisk = (): boolean => !serverCapIs("secrets.store", "workspace-files");

/** The notice, not a modal: a warning when the disk is not encrypted, one quiet line when it is,
 *  and it says so when it could not tell. The Settings > Devices row's control. */
export function DiskEncryptionNotice(props: { class?: string }): JSX.Element {
    const [reading, setReading] = createSignal<DiskEncryptionReading | null>(null);
    onMount(() => {
        void readDiskEncryption().then(setReading);
    });
    return (
        <Show when={ownDisk() && reading()}>
            {(r) => (
                <Notice
                    class={props.class}
                    tone={r().state === "off" ? "warning" : r().state === "on" ? "success" : "accent"}
                >
                    {diskEncryptionWords(r().state, r().platform)}
                </Notice>
            )}
        </Show>
    );
}

/** One line for the Vault's note on where its key is kept (an item of its list): the same state,
 *  since that note is where a person looks at how credentials are stored. */
export function DiskEncryptionLine(): JSX.Element {
    const [reading, setReading] = createSignal<DiskEncryptionReading | null>(null);
    onMount(() => {
        void readDiskEncryption().then(setReading);
    });
    return (
        <Show when={ownDisk() && reading()}>
            {(r) => <li>{diskEncryptionWords(r().state, r().platform)}</li>}
        </Show>
    );
}
