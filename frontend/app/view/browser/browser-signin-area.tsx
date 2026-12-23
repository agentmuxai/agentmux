// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The page's part of a browser pane, where the site's own sign-in box (HTTP Basic / Digest) opens. The box is a
// pane modal over the page and nothing else: the bar and the strips above the page hold questions that must stay
// answerable while it is open, the saved-sign-in one among them.

import type { JSX } from "solid-js";
import { useModalLayer } from "@/element/modal-layer";
import { ModalLayer } from "@/element/ModalLayer";
import type { BrowserViewModel } from "./browser-model";
import { useBrowserAuth } from "./use-browser-auth";

type Props = { model: BrowserViewModel; diag: (msg: string) => void };

/** Wires the sign-in prompts to the layer around it. */
function SignInPrompts(props: Props): JSX.Element {
    useBrowserAuth({ model: props.model, modalLayer: useModalLayer(), diag: props.diag });
    return null;
}

export function BrowserSignInArea(props: Props & { children: JSX.Element }): JSX.Element {
    return (
        <ModalLayer scope="pane" fill coversPart>
            <SignInPrompts model={props.model} diag={props.diag} />
            {props.children}
        </ModalLayer>
    );
}
