// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A site an agent proposes, as the person reads it: the whole address, wrapped and never cut, and under it what is wrong with
// it in words (vault-origin-check.ts), so the card in the agent's pane and the row in the Vault strip show it the same way.
// The colour of a warning only backs its words up.

import { For, Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { checkOrigin, type OriginCheck, type OriginContext, type OriginWarning } from "./vault-origin-check";
import "./vault-origin.scss";

const SENTENCES: Record<OriginWarning, (c: OriginCheck) => string> = {
    unreadable: () => t("vault.origin.unreadable"),
    insecure: () => t("vault.origin.insecure"),
    userinfo: (c) => t("vault.origin.userinfo", { host: c.ascii }),
    idn: (c) => t("vault.origin.idn", { ascii: c.ascii }),
    mixedScript: () => t("vault.origin.mixedScript"),
    lookalikeLetters: (c) => t("vault.origin.lookalikeLetters", { letters: c.letters }),
    trailingDot: () => t("vault.origin.trailingDot"),
    lookalikeSite: (c) => t("vault.origin.lookalikeSite", { site: c.site }),
    lookalikeLabel: (c) => t("vault.origin.lookalikeLabel", { name: c.name }),
    local: () => t("vault.origin.local"),
};

/** An address in full: it wraps at any width, and nothing of it is cut. */
export function OriginText(props: { value: string }): JSX.Element {
    return (
        <span class="vault-origin" data-testid="vault-origin">
            {props.value}
        </span>
    );
}

/** What is wrong with the proposed site `value`, one sentence each, each starting with the word "Warning". Nothing when nothing is. */
export function OriginWarnings(props: { value: string; context?: OriginContext }): JSX.Element {
    const check = () => checkOrigin(props.value, props.context);
    return (
        <Show when={check().warnings.length > 0}>
            <ul class="vault-origin-warnings" data-testid="vault-origin-warnings">
                <For each={check().warnings}>
                    {(w) => (
                        <li data-warning={w}>
                            <strong>{t("vault.origin.warning")}:</strong> {SENTENCES[w](check())}
                        </li>
                    )}
                </For>
            </ul>
        </Show>
    );
}
