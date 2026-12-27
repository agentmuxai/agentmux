// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// How Gemini and Vertex AI run on a key kept in the Vault: said in plain words, with the line an agent's Environment
// needs copied without being shown (docs/specs/SPEC_CONNECTORS_ONE_TILE_PER_VENDOR_2026_12_27.md §2, §4).

import { createSignal, onCleanup, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { openVault } from "@/app/view/vault/open-vault";
import { writeText } from "@/util/clipboard";

const GEMINI_LINE = "GEMINI_API_KEY=vault:<entry id>";
const VERTEX_LINE = "AGY_VERTEX_CREDENTIALS_ENTRY=vault:<entry id>";
/** How long the button says Copied. */
const COPIED_MS = 2000;

function CopyLine(props: { line: string }): JSX.Element {
    const [copied, setCopied] = createSignal(false);
    let timer: number | undefined;
    onCleanup(() => window.clearTimeout(timer));
    const copy = async () => {
        await writeText(props.line);
        setCopied(true);
        window.clearTimeout(timer);
        timer = window.setTimeout(() => setCopied(false), COPIED_MS);
    };
    return (
        <Button density="compact" onClick={copy}>
            {copied() ? t("connectors.google.copied") : t("connectors.google.copyLine")}
        </Button>
    );
}

export function GoogleKeyHelp(props: { service: "gemini" | "vertex" }): JSX.Element {
    const vertex = () => props.service === "vertex";
    const openSettings = async () => {
        const { openSettingsAt } = await import("@/app/view/settings/open-settings");
        await openSettingsAt("advanced");
    };
    return (
        <>
            <div class="identity-detail-hint">
                {vertex() ? t("connectors.google.vertexKey") : t("connectors.google.geminiKey")}
            </div>
            <div class="identity-key-actions">
                <Button density="compact" onClick={() => openVault()}>
                    {t("connectors.google.openVault")}
                </Button>
                <CopyLine line={vertex() ? VERTEX_LINE : GEMINI_LINE} />
                <Show when={vertex()}>
                    <Button density="compact" onClick={openSettings}>
                        {t("connectors.google.monthlyCap")}
                    </Button>
                </Show>
            </div>
        </>
    );
}
