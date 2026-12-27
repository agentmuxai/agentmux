// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { Button, TextArea } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createSignal, Show, type JSX } from "solid-js";
import type { RemoteDrive } from "./remote-pane-drive";

/**
 * The composer of a pane over another computer's agent, in place of the local one (whose slash commands, history,
 * queue and launch flow are all about an agent on this computer). It opens watching: a row says so, with a "Drive"
 * button, which is the person's own click. Driving shows a text box and Send, and "Stop driving" is one click back.
 * Enter sends, Shift+Enter is a new line. A message the host did not take stays in the box, with the reason under it.
 * Text not sent is never dropped: when driving stops, by either computer, it stays shown to be read and copied, and it
 * is back in the box at the next "Drive". An ended view offers nothing to drive, only that text. While the other
 * computer isn't letting this one in, the same, with why in place of the row.
 *
 * `host` and `agent` are fields in this computer's own words, never text the other computer sent; the refusal text is
 * this computer's own wording of the host's status (`Refusal::send_text`).
 */
export function RemoteComposer(props: {
    drive: RemoteDrive;
    host: () => string;
    agent: () => string;
    /** The feed is live: a send is offered only then. */
    live: () => boolean;
    /** The feed has ended for good: nothing to drive, and nothing to send. */
    ended: () => boolean;
    /** What is said while the other computer isn't letting this one in now: nothing to drive until it does. */
    held?: () => string | undefined;
}): JSX.Element {
    const [text, setText] = createSignal("");
    let box: HTMLTextAreaElement | undefined;
    const submit = async () => {
        // The button is off while the feed is not live; Enter follows it.
        if (!props.live()) return;
        if (await props.drive.send(text())) {
            setText("");
            box?.focus();
        }
    };
    const onKeyDown = (e: KeyboardEvent) => {
        if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
        e.preventDefault();
        void submit();
    };
    const driving = () => props.drive.driving() && !props.ended() && !props.held?.();
    const unsent = () => (
        <Show when={text().trim()}>
            <span class="agent-remote-composer-hint">{t("remoteDrive.unsent")}</span>
            <TextArea class="agent-remote-composer-input" rows={3} readOnly value={text()} aria-label={t("remoteDrive.unsent")} />
        </Show>
    );
    return (
        <div class="agent-remote-composer">
            <Show
                when={driving()}
                fallback={
                    <>
                        <Show when={!props.ended() && props.held?.()}>
                            <span class="agent-remote-composer-hint">{props.held?.()}</span>
                        </Show>
                        <Show when={!props.ended() && !props.held?.()}>
                            <div class="agent-remote-composer-watch">
                                <span class="agent-remote-composer-hint">
                                    {props.drive.grant() === "off"
                                        ? t("remoteDrive.off", { host: props.host() })
                                        : t("remoteDrive.watching", { agent: props.agent(), host: props.host() })}
                                </span>
                                <Button tone="accent" disabled={props.drive.grant() === "off"} onClick={() => props.drive.start()}>
                                    {t("remoteDrive.drive")}
                                </Button>
                            </div>
                        </Show>
                        {unsent()}
                    </>
                }
            >
                <div class="agent-remote-composer-watch">
                    <span class="agent-remote-composer-hint">{t("remoteDrive.driving", { agent: props.agent(), host: props.host() })}</span>
                    <Button onClick={() => props.drive.stop()}>{t("remoteDrive.stop")}</Button>
                </div>
                <div class="agent-remote-composer-entry">
                    <TextArea
                        ref={box}
                        class="agent-remote-composer-input"
                        rows={3}
                        value={text()}
                        placeholder={t("remoteDrive.placeholder", { agent: props.agent() })}
                        aria-label={t("remoteDrive.placeholder", { agent: props.agent() })}
                        disabled={props.drive.sending()}
                        onInput={(e) => setText(e.currentTarget.value)}
                        onKeyDown={onKeyDown}
                    />
                    <Button
                        tone="accent"
                        busy={props.drive.sending()}
                        disabled={!props.live() || !text().trim()}
                        onClick={() => submit()}
                    >
                        {t("remoteDrive.send")}
                    </Button>
                </div>
                <Show when={props.drive.error()}>
                    <p class="agent-remote-composer-error" role="alert">
                        {props.drive.error()}
                    </p>
                </Show>
            </Show>
        </div>
    );
}
