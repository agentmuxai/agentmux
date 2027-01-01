// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * First start, screen 1: "Which AI do you use?", and the chosen row opened with what is installed first
 * (SPEC_FIRST_START_PROVIDER_THEN_FOREMAN_2026_12_28.md §2).
 */

import { For, type JSX, Match, Show, Switch } from "solid-js";

import { ProviderLogo } from "@/app/element/ProviderLogo";
import { Button } from "@/app/element/ui";
import { CopyErrorButton } from "@/app/errors/CopyErrorButton";
import { formatErrorReport } from "@/app/errors/error-report";
import { t } from "@/app/i18n/i18n";
import { InstallProgress } from "@/element/install/InstallProgress";

import { agentInstallSession } from "../agent/install-sessions";
import { getProvider } from "../agent/providers";
import { CHOICES, type Choice } from "./first-start";
import { createFirstStartFlow, type FirstStartFlow, type FirstStartProps } from "./first-start-flow";
import { StartColumn } from "./StartColumn";

/** What a system tool is needed for, in the person's words; other tools are listed by name alone. */
const WHY: Record<string, "firstStart.why.git" | "firstStart.why.node" | "firstStart.why.npm"> = {
    git: "firstStart.why.git",
    node: "firstStart.why.node",
    npm: "firstStart.why.npm",
};

function PickProvider(props: { flow: FirstStartFlow }): JSX.Element {
    return (
        <StartColumn
            title={t("firstStart.title")}
            testId="first-start"
            links={
                <Button variant="link" onClick={props.flow.skip} data-testid="first-start-skip">
                    {t("firstStart.skip")}
                </Button>
            }
        >
            <p class="start-muted">{t("firstStart.subtitle")}</p>
            <div class="start-rows">
                <For each={CHOICES}>
                    {(choice) => (
                        <Button variant="row" class="start-row" data-testid={`first-start-${choice.id}`} onClick={() => props.flow.pick(choice)}>
                            <ProviderLogo provider={choice.logo} size={22} />
                            <span class="start-row-name">{choice.name}</span>
                            <span class="start-row-note">{t(choice.note)}</span>
                            <span class="start-row-action">{t("firstStart.signIn")}</span>
                        </Button>
                    )}
                </For>
            </div>
        </StartColumn>
    );
}

/** What this computer lacks, listed before anything runs. */
function Needs(props: { flow: FirstStartFlow; choice: Choice }): JSX.Element {
    const count = () => props.flow.missing().length + (props.flow.cliMissing() ? 1 : 0);
    const cli = () => getProvider(props.choice.id)?.displayName ?? props.choice.name;
    return (
        <div class="start-needs">
            <p>{t("firstStart.needs", { count: count() })}</p>
            <ul>
                <For each={props.flow.missing()}>
                    {(tool) => (
                        <li>
                            <b>{tool.label}</b>
                            <Show when={WHY[tool.tool]}>{(key) => <span>{t(key())}</span>}</Show>
                        </li>
                    )}
                </For>
                <Show when={props.flow.cliMissing()}>
                    <li>
                        <b>{cli()}</b>
                        <span>{t("firstStart.why.cli")}</span>
                    </li>
                </Show>
            </ul>
        </div>
    );
}

function Failure(props: { flow: FirstStartFlow; choice: Choice }): JSX.Element {
    const report = () => formatErrorReport({ title: props.choice.name, message: props.flow.error(), where: "first start" });
    return (
        <>
            <p class="start-failure" role="alert">
                {props.flow.error()}
            </p>
            <div class="start-links">
                <Button tone="accent" onClick={() => props.flow.pick(props.choice)}>
                    {t("firstStart.tryAgain")}
                </Button>
                <CopyErrorButton report={report} label={t("firstStart.copyDetails")} />
            </div>
        </>
    );
}

function Setup(props: { flow: FirstStartFlow; choice: Choice }): JSX.Element {
    const cliSession = () => agentInstallSession(props.choice.id);
    return (
        <StartColumn
            title={props.choice.name}
            testId="first-start-setup"
            links={
                <Button variant="link" onClick={props.flow.back} data-testid="first-start-back">
                    {t("firstStart.back")}
                </Button>
            }
        >
            <Switch>
                <Match when={props.flow.phase() === "checking"}>
                    <p class="start-muted">{t("firstStart.checking")}</p>
                </Match>
                <Match when={props.flow.phase() === "needs"}>
                    <Needs flow={props.flow} choice={props.choice} />
                    <Button tone="accent" onClick={() => props.flow.go()} data-testid="first-start-install">
                        {t("firstStart.installAndSignIn")}
                    </Button>
                </Match>
                <Match when={props.flow.phase() === "working"}>
                    <p class="start-muted">{t("firstStart.working")}</p>
                </Match>
                <Match when={props.flow.phase() === "failed"}>
                    <Failure flow={props.flow} choice={props.choice} />
                </Match>
            </Switch>
            <Show when={props.flow.toolSession.state() !== "idle"}>
                <div class="start-needs">
                    <InstallProgress session={props.flow.toolSession} kind="system-tool" />
                </div>
            </Show>
            <Show when={cliSession().state() !== "idle"}>
                <div class="start-needs">
                    <InstallProgress session={cliSession()} kind="provider-cli" />
                </div>
            </Show>
        </StartColumn>
    );
}

export function FirstStartScreen(props: FirstStartProps): JSX.Element {
    const flow = createFirstStartFlow(props);
    return (
        <Show when={flow.chosen()} keyed fallback={<PickProvider flow={flow} />}>
            {(choice) => <Setup flow={flow} choice={choice} />}
        </Show>
    );
}
