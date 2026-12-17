// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Connect an assistant" (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, 2A steps 2 and 3): a card in the section, not a
// window: which assistant, then what to do in that assistant's own settings, with the address to copy. The card keeps
// listening: when the assistant's sign-in reaches AgentMux Cloud the connection appears and the card closes by itself.
// There is no "I've done it" button. What the assistant may do is chosen on the consent page the assistant sends the person to.

import { createSignal, Show, type JSX } from "solid-js";

import { Button, Notice, Pill, SegmentedControl } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { openLink } from "@/app/store/global";
import { AssistantTokenOnce } from "./assistants-token-panel";
import type { MintedToken } from "./assistants-token";
import { ASSISTANT_VENDORS } from "./assistants-vendors";

/** The address with its Copy button: shown on the card and, once an assistant is connected, under the list. */
export function Address(props: { url: string }): JSX.Element {
    const [copied, setCopied] = createSignal(false);
    const copy = async () => {
        try {
            await navigator.clipboard.writeText(props.url);
            setCopied(true);
            window.setTimeout(() => setCopied(false), 2000);
        } catch {
            // The address stays on screen to be selected by hand.
        }
    };
    return (
        <div class="assistants-address">
            <span class="assistants-address-label">{t("connectors.assistants.address.label")}</span>
            <code class="assistants-address-url">{props.url}</code>
            <Button density="compact" icon={copied() ? "check" : "copy"} onClick={() => copy()}>
                {copied() ? t("connectors.assistants.address.copied") : t("connectors.assistants.address.copy")}
            </Button>
        </div>
    );
}

export function ConnectCard(props: { url: string; onClose: () => void; minted?: MintedToken | null; onMintedDismiss?: () => void }): JSX.Element {
    const [chosen, setChosen] = createSignal(ASSISTANT_VENDORS[0].id);
    const vendor = () => ASSISTANT_VENDORS.find((v) => v.id === chosen()) ?? ASSISTANT_VENDORS[0];
    return (
        <section class="assistants-connect" aria-label={t("connectors.assistants.connect.title")}>
            <h3 class="assistants-connect-title">{t("connectors.assistants.connect.title")}</h3>
            <Show when={props.minted}>
                {(minted) => <AssistantTokenOnce token={minted().token} expiresAt={minted().expiresAt} onDismiss={() => props.onMintedDismiss?.()} />}
            </Show>
            <SegmentedControl
                ariaLabel={t("connectors.assistants.connect.which")}
                options={ASSISTANT_VENDORS.map((v) => ({ value: v.id, label: v.name() }))}
                value={chosen()}
                onChange={setChosen}
            />
            <div class="assistants-connect-marks">
                <Show when={!vendor().verified}>
                    <Pill tone="warn" title={t("connectors.assistants.connect.notYetTip")}>
                        {t("connectors.assistants.connect.notYet")}
                    </Pill>
                </Show>
                <Show when={vendor().publicOnly}>
                    <Pill tone="neutral" title={t("connectors.assistants.connect.publicOnlyTip")}>
                        {t("connectors.assistants.connect.publicOnly")}
                    </Pill>
                </Show>
            </div>
            <p class="assistants-connect-steps">{vendor().steps()}</p>
            <Address url={props.url} />
            <Notice>{t("connectors.assistants.connect.leaves", { name: vendor().name() })}</Notice>
            <div class="assistants-actions">
                <Show when={vendor().policyUrl}>
                    <Button density="compact" icon="arrow-up-right-from-square" onClick={() => openLink(vendor().policyUrl)}>
                        {t("connectors.assistants.connect.policy", { name: vendor().name() })}
                    </Button>
                </Show>
                <Button density="compact" onClick={() => props.onClose()}>
                    {t("connectors.assistants.connect.cancel")}
                </Button>
            </div>
            <p class="assistants-note" role="status">
                {t("connectors.assistants.connect.waiting", { name: vendor().name() })}
            </p>
        </section>
    );
}
