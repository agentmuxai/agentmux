// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Connect an assistant" (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, 2A steps 2 and 3): a card in the section, not a
// window: which assistant, then what to do in that assistant's own settings, with the address to copy. A vendor that
// takes a header also asks for a name and makes a connection token, shown once and kept only in this card. An assistant
// whose sign-in AgentMux does not accept yet says so in place of steps that would fail. The card
// keeps listening: when the assistant's sign-in reaches AgentMux Cloud the connection appears and the card closes by
// itself. There is no "I've done it" button.

import { createEffect, createSignal, onCleanup, Show, type JSX } from "solid-js";

import { Button, Field, Notice, Pill, SegmentedControl, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { openLink } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { plainError } from "./assistants-model";
import { TOKEN_ON_SCREEN_MS, TOKEN_SCOPES, tokenNameOk, type MintedToken } from "./assistants-token";
import { AssistantTokenOnce } from "./assistants-token-panel";
import { noteTokenUnshown } from "./assistants-unshown";
import { ASSISTANT_VENDORS, connectWay, type AssistantVendor } from "./assistants-vendors";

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

/** The name and the button that make a token. The answer is not kept here: it is handed to the card and then dropped. */
function TokenMint(props: {
    vendorId: string;
    onMinted: (minted: MintedToken) => void;
    /** The request has left. The section holds the card open until the answer or a failure. */
    onMintStart: () => void;
    /** The answer was dropped or the request failed. No token was shown. */
    onMintFail: () => void;
}): JSX.Element {
    const [name, setName] = createSignal("");
    const [nameError, setNameError] = createSignal("");
    const [failed, setFailed] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    let flying = false;
    let disposed = false;
    onCleanup(() => {
        disposed = true;
    });
    const mint = async () => {
        if (flying) return;
        const trimmed = name().trim();
        if (!tokenNameOk(trimmed)) {
            setNameError(t("connectors.assistants.token.nameLength"));
            setFailed("");
            return;
        }
        const vendorAtClick = props.vendorId;
        flying = true;
        setBusy(true);
        setNameError("");
        setFailed("");
        props.onMintStart();
        try {
            const made = await RpcApi.AssistantMintCommand(TabRpcClient, { name: trimmed, vendor: vendorAtClick, scopes: [...TOKEN_SCOPES] });
            // A closed card, or a vendor that is no longer the one that was asked, must not receive the token.
            // The connection id is remembered so the list can say it was never shown. The token is not.
            if (disposed || props.vendorId !== vendorAtClick) {
                if (made.id) noteTokenUnshown(made.id);
                props.onMintFail();
                return;
            }
            props.onMinted({ id: made.id, token: made.token, expiresAt: made.expires_at > 0 ? made.expires_at : null });
        } catch (e) {
            if (!disposed) setFailed(plainError(e));
            props.onMintFail();
        } finally {
            flying = false;
            if (!disposed) setBusy(false);
        }
    };
    return (
        <>
            <Field label={t("connectors.assistants.token.name")} description={t("connectors.assistants.token.nameTip")} layout="compact" error={nameError() || undefined}>
                <TextInput value={name()} onInput={(e) => setName(e.currentTarget.value)} />
            </Field>
            <div class="assistants-actions">
                <Button density="compact" disabled={busy()} onClick={() => mint()}>
                    {t("connectors.assistants.token.create")}
                </Button>
            </div>
            <Show when={failed()}>
                <Notice tone="warning">{failed()}</Notice>
            </Show>
        </>
    );
}

export function ConnectCard(props: {
    url: string;
    onClose: () => void;
    alive?: () => boolean;
    /** The new connection's id. Not the token. */
    onMintedId?: (id: string) => void;
    /** False once the token panel is gone and the card is still open. */
    onTokenShown?: (shown: boolean) => void;
}): JSX.Element {
    const [chosen, setChosen] = createSignal(ASSISTANT_VENDORS[0].id);
    const vendor = () => ASSISTANT_VENDORS.find((v) => v.id === chosen()) ?? ASSISTANT_VENDORS[0];
    // The minted answer lives in this signal only. Done, the two-minute timer, and the card or the section closing
    // drop it. Nothing else stores it. The vendor control stays off while a request is out and while the token is up.
    const [minted, setMinted] = createSignal<MintedToken | null>(null);
    const [minting, setMinting] = createSignal(false);
    let closed = false;
    onCleanup(() => {
        closed = true;
        // A mint still out must not leave the section thinking a token is on screen.
        if (!minted()) props.onTokenShown?.(false);
    });
    const beginMint = () => {
        setMinting(true);
        props.onTokenShown?.(true);
    };
    const endMint = () => {
        if (closed || minted()) return;
        setMinting(false);
        props.onTokenShown?.(false);
    };
    const hold = (made: MintedToken) => {
        props.onMintedId?.(made.id);
        setMinted(made);
        setMinting(false);
    };
    const clearToken = () => {
        setMinted(null);
        props.onTokenShown?.(false);
    };
    const finish = () => {
        clearToken();
        props.onClose();
    };
    const pick = (id: string) => {
        if (minted() || minting()) return;
        setChosen(id);
    };
    createEffect(() => {
        if (props.alive && !props.alive()) finish();
    });
    createEffect(() => {
        if (!minted()) return;
        const timer = window.setTimeout(finish, TOKEN_ON_SCREEN_MS);
        onCleanup(() => window.clearTimeout(timer));
    });
    return (
        <section class="assistants-connect" aria-label={t("connectors.assistants.connect.title")}>
            <h3 class="assistants-connect-title">{t("connectors.assistants.connect.title")}</h3>
            <Show when={minted()}>
                {(held) => <AssistantTokenOnce token={held().token} expiresAt={held().expiresAt} onDismiss={finish} />}
            </Show>
            <SegmentedControl
                ariaLabel={t("connectors.assistants.connect.which")}
                options={ASSISTANT_VENDORS.map((v) => ({ value: v.id, label: v.name() }))}
                value={chosen()}
                disabled={minted() !== null || minting()}
                onChange={pick}
            />
            <Show when={!minted() ? vendor().tokenVendor : undefined} keyed>
                {(id) => <TokenMint vendorId={id} onMinted={hold} onMintStart={beginMint} onMintFail={endMint} />}
            </Show>
            <ConnectSteps vendor={vendor()} url={props.url} onClose={props.onClose} />
        </section>
    );
}

/** What to do for this vendor, by the way in it has today. */
function stepsFor(vendor: AssistantVendor, address: string): string {
    const way = connectWay(vendor);
    if (way === "sign-in") return vendor.steps(address);
    if (way === "token") return t("connectors.assistants.connect.tokenOnly", { name: vendor.name() });
    if (vendor.id === "other") return t("connectors.assistants.connect.unsupportedOther");
    return t("connectors.assistants.connect.unsupported", { name: vendor.name() });
}

/** The marks, the steps, the address and Cancel. The token, when there is one, sits above this. */
function ConnectSteps(props: { vendor: AssistantVendor; url: string; onClose: () => void }): JSX.Element {
    const way = () => connectWay(props.vendor);
    return (
        <>
            <div class="assistants-connect-marks">
                <Show when={way() === "none"}>
                    <Pill tone="neutral">{t("connectors.assistants.connect.notSupported")}</Pill>
                </Show>
                <Show when={way() === "token"}>
                    <Pill tone="neutral">{t("connectors.assistants.connect.noSignIn")}</Pill>
                </Show>
                <Show when={way() !== "none" && !props.vendor.verified}>
                    <Pill tone="warn" title={t("connectors.assistants.connect.notYetTip")}>
                        {t("connectors.assistants.connect.notYet")}
                    </Pill>
                </Show>
                <Show when={props.vendor.publicOnly}>
                    <Pill tone="neutral" title={t("connectors.assistants.connect.publicOnlyTip")}>
                        {t("connectors.assistants.connect.publicOnly")}
                    </Pill>
                </Show>
            </div>
            <p class="assistants-connect-steps">{stepsFor(props.vendor, props.url)}</p>
            <Show when={way() !== "none"}>
                <Address url={props.url} />
                <Notice>
                    {t(way() === "sign-in" ? "connectors.assistants.connect.leaves" : "connectors.assistants.connect.leavesToken", {
                        name: props.vendor.name(),
                    })}
                </Notice>
            </Show>
            <div class="assistants-actions">
                <Show when={way() !== "none" && props.vendor.policyUrl}>
                    <Button density="compact" icon="arrow-up-right-from-square" onClick={() => openLink(props.vendor.policyUrl)}>
                        {t("connectors.assistants.connect.policy", { name: props.vendor.name() })}
                    </Button>
                </Show>
                <Button density="compact" onClick={() => props.onClose()}>
                    {t("connectors.assistants.connect.cancel")}
                </Button>
            </div>
            <Show when={way() === "sign-in"}>
                <p class="assistants-note" role="status">
                    {t("connectors.assistants.connect.waiting", { name: props.vendor.name() })}
                </p>
            </Show>
        </>
    );
}
