// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A connection token, shown once to the person. An agent's query, click and screenshot leave it out. */

import { createSignal, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { readText, writeText } from "@/util/clipboard";

import { copyThenClear, tokenExpiresOn } from "./assistants-token";
import "./assistants-token.scss";

export function AssistantTokenOnce(props: { token: string; expiresAt: number | null; onDismiss: () => void }): JSX.Element {
    const [notice, setNotice] = createSignal("");
    const expires = () => (props.expiresAt != null && props.expiresAt > 0 ? tokenExpiresOn(props.expiresAt) : "");
    const copy = async () => {
        try {
            const secs = await copyThenClear(props.token, writeText, readText, (ms, run) => {
                window.setTimeout(run, ms);
            });
            setNotice(t("connectors.assistants.token.copied", { secs }));
        } catch {
            setNotice(t("connectors.assistants.token.copyFailed"));
        }
    };
    return (
        <section
            class="assistants-token"
            aria-label={t("connectors.assistants.token.aria")}
            data-operator-only={t("connectors.assistants.token.agentHint")}
            data-agent-hidden="assistant-token"
        >
            <p class="assistants-token-note">{t("connectors.assistants.token.once")}</p>
            <code class="assistants-token-value">{props.token}</code>
            <Show when={expires()}>
                <p class="assistants-token-note">{t("connectors.assistants.token.expires", { when: expires() })}</p>
            </Show>
            <div class="assistants-actions">
                <Button density="compact" icon="copy" onClick={copy}>
                    {t("connectors.assistants.token.copy")}
                </Button>
                <Button density="compact" onClick={() => props.onDismiss()}>
                    {t("connectors.assistants.token.done")}
                </Button>
            </div>
            <Show when={notice()}>
                <p class="assistants-token-note" role="status">
                    {notice()}
                </p>
            </Show>
        </section>
    );
}
