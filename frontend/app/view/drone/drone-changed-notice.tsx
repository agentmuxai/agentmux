// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { Button } from "@/app/element/ui";
import type { DroneViewModel } from "./drone-model";

/**
 * Under the Drone bar when someone else saved the drone that is open. A pane with no unsaved edits already shows their version and
 * says so; one with unsaved edits keeps them and asks, because nothing the person typed is lost without their choosing.
 */
export const DroneChangedNotice = (props: { model: DroneViewModel }): JSX.Element => {
    const m = props.model;
    return (
        <Show when={m.changedAtom()}>
            {(c) => (
                <div class="drone-changed" role="status" data-testid="drone-changed">
                    <span>{t(c().deleted ? "drone.changed.deleted" : c().reloaded ? "drone.changed.reloaded" : "drone.changed.conflict", { by: c().by })}</span>
                    <Show when={c().deleted}>
                        <Button class="drone-btn" onClick={() => void m.saveAsNew()}>
                            {t("drone.changed.saveAsNew")}
                        </Button>
                    </Show>
                    <Show
                        when={!c().reloaded && !c().deleted}
                        fallback={
                            <Button class="drone-btn" onClick={() => m.dismissChanged()}>
                                {t("drone.changed.ok")}
                            </Button>
                        }
                    >
                        <Button class="drone-btn" onClick={() => m.reloadChanged()}>
                            {t("drone.changed.reload")}
                        </Button>
                        <Button class="drone-btn" onClick={() => m.keepMine()}>
                            {t("drone.changed.keepMine")}
                        </Button>
                    </Show>
                </div>
            )}
        </Show>
    );
};
