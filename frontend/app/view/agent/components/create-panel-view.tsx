// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The create panel's frame: the title and step trail, the container offer, and the current step. */

import { createEffect, For, Match, on, Show, Switch, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { AgentCreateForm } from "./AgentCreateForm";
import { FreeStartGuide } from "./FreeStartGuide";
import { MuseSandboxNotice } from "./MuseSandboxNotice";
import { museSandboxBlocksCreate } from "../defaults/muse-sandbox-store";
import type { InstallStep } from "./create-panel-install";
import type { FreeGuide } from "./create-panel-guide";
import { keepInView, NpmInstall, VendorInstall } from "./create-panel-install-view";
import { STEP_LABEL } from "./create-panel-model";
import type { PanelState } from "./create-panel-state";
import type { StepFlow } from "./create-panel-steps";
import type { ToolsCheck } from "./create-panel-tools";
import { ToolsStep } from "./create-panel-tools-view";
import type { useToolInstallInfo } from "./use-tool-install-info";
import { t } from "@/app/i18n/i18n";

/** Everything the panel's parts read: the state and the hook groups that act on it. */
export interface PanelParts {
    s: PanelState;
    free: FreeGuide;
    tools: ToolsCheck;
    install: InstallStep;
    flow: StepFlow;
    info: ReturnType<typeof useToolInstallInfo>;
}

function PanelHeader(props: { p: PanelParts }): JSX.Element {
    const { s, flow } = props.p;
    return (
        <header class="agent-create-panel-header">
            <h3 class="agent-create-panel-title">{t("createPanelView.title", { name: s.props.template.name })}</h3>
            <Show when={flow.steps().length > 1}>
                <ol class="agent-create-steps" data-testid="agent-create-steps">
                    <For each={flow.steps()}>
                        {(st) => (
                            <li class="agent-create-step" classList={{ "agent-create-step--current": st === flow.step() }} aria-current={st === flow.step() ? "step" : undefined}>
                                {STEP_LABEL[st]}
                            </li>
                        )}
                    </For>
                </ol>
            </Show>
        </header>
    );
}

function CreateStep(props: { p: PanelParts }): JSX.Element {
    const { s, free } = props.p;
    const { props: panelProps } = s;
    return (
        <AgentCreateForm
            template={panelProps.template}
            draft={panelProps.draft}
            runtime={s.runtime}
            cliSource={panelProps.cliSource}
            onCreated={panelProps.onCreated}
            onCancel={() => panelProps.onClose()}
            onBusyChange={panelProps.onBusyChange}
            blocked={() => (s.providerId() ?? panelProps.template.provider) === "muse" && museSandboxBlocksCreate()}
            footer={() => (
                // A provider with a free sign-in route, for someone with no
                // account for it yet: the link to sign up, then the steps. It
                // goes last, directly above Cancel and Create, for every harness.
                <>
                    <Show when={(s.providerId() ?? panelProps.template.provider) === "muse"}>
                        <MuseSandboxNotice />
                    </Show>
                    <Show when={free.showFreeGuide()}>
                        <FreeStartGuide provider={s.providerId() ?? panelProps.template.provider} name={s.name()} />
                    </Show>
                </>
            )}
        />
    );
}

export function PanelView(props: { p: PanelParts }): JSX.Element {
    const { s, install, flow } = props.p;
    let root: HTMLElement | undefined;
    // A step that replaces another (the install ends and Create follows) changes the panel's height; in a small pane
    // that left the list scrolled to other cards. Keep the panel where the person is looking.
    createEffect(on(flow.step, () => keepInView(root), { defer: true }));
    return (
        <section ref={root} class="agent-create-panel" aria-label={t("createPanelView.title", { name: s.props.template.name })} data-testid="agent-create-panel">
            <PanelHeader p={props.p} />

            <Show when={flow.offerContainer()}>
                <p class="agent-create-panel-text" data-testid="agent-create-container-offer">
                    {t("createPanelView.containerOffer")}{" "}
                    <Button tone="quiet" onClick={() => s.runtime.pickRuntime("container")} data-testid="agent-create-use-container">
                        {t("createPanelView.useContainer")}
                    </Button>
                </p>
            </Show>

            <Show when={flow.step() === "install" && (s.providerId() ?? s.props.template.provider) === "muse"}>
                <MuseSandboxNotice textOnly />
            </Show>

            <Switch>
                <Match when={flow.step() === "tools"}>
                    <ToolsStep p={props.p} />
                </Match>
                <Match when={flow.step() === "install" && s.userInstalled()}>
                    <VendorInstall p={props.p} />
                </Match>
                <Match when={flow.step() === "install" && install.session()}>
                    {(sess) => <NpmInstall p={props.p} session={sess} />}
                </Match>
                <Match when={flow.step() === "create"}>
                    <CreateStep p={props.p} />
                </Match>
            </Switch>
        </section>
    );
}
