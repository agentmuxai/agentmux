// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Connect Google": which service first (docs/specs/SPEC_CONNECTORS_ONE_TILE_PER_VENDOR_2026_12_27.md §3). A service
// starts its own sign-in, for its own access only; Antigravity and the keys are set up elsewhere, and say so.

import { createSignal, For, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { focusOnOpen } from "@/util/focusutil";
import { GoogleKeyHelp } from "./GoogleKeyHelp";
import { GoogleServiceConnect } from "./GoogleServiceConnect";
import { SERVICES, type GoogleService } from "./google-services";

type Way = GoogleService | "antigravity" | "key";

/** The choices in the order shown, each with its words. */
function ways(): { way: Way; title: string; sub: string }[] {
    const service = (id: GoogleService, sub: string) => ({
        way: id,
        title: SERVICES.find((x) => x.service === id)!.label,
        sub,
    });
    return [
        service("gmail", t("connectors.line.gmail")),
        service("calendar", t("connectors.line.calendar")),
        service("drive", t("connectors.line.drive")),
        { way: "antigravity", title: t("connectors.google.antigravity"), sub: t("connectors.google.antigravitySub") },
        { way: "key", title: t("connectors.google.keyOrVertex"), sub: t("connectors.google.keyOrVertexSub") },
    ];
}

export function GoogleConnectChoice(props: {
    onClose: () => void;
    /** A service was picked: the section is that service's from now on. */
    onService: (name: string) => void;
}): JSX.Element {
    const [picked, setPicked] = createSignal<Way | null>(null);
    const service = () => SERVICES.find((x) => x.service === picked());
    const pick = (way: Way) => {
        setPicked(way);
        const info = service();
        if (info) props.onService(info.label);
    };
    return (
        <>
            {/* A service takes the panel over: its sign-in, and Cancel. */}
            <Show when={!service()}>
                <div class="accounts-chooser accounts-chooser--inline">
                    <div class="accounts-chooser-modes">
                        <For each={ways()}>
                            {(w) => (
                                <Button
                                    tone="neutral"
                                    class="accounts-chooser-mode"
                                    aria-pressed={picked() === w.way}
                                    onClick={() => pick(w.way)}
                                >
                                    <span class="accounts-chooser-mode-title">{w.title}</span>
                                    <span class="accounts-chooser-mode-sub">{w.sub}</span>
                                </Button>
                            )}
                        </For>
                    </div>
                </div>
            </Show>
            <Show when={service()} keyed>
                {(info) => (
                    // The picked choice is gone, so the keyboard moves on to what took its place.
                    <div tabIndex={-1} ref={(el) => focusOnOpen(el)}>
                        <GoogleServiceConnect info={info} onClose={() => props.onClose()} />
                    </div>
                )}
            </Show>
            <Show when={picked() === "antigravity"}>
                <div class="accounts-add-status">
                    <p>{t("connectors.google.antigravityHow")}</p>
                </div>
            </Show>
            <Show when={picked() === "key"}>
                <div class="accounts-add-status">
                    <GoogleKeyHelp service="gemini" />
                    <GoogleKeyHelp service="vertex" />
                </div>
            </Show>
        </>
    );
}
