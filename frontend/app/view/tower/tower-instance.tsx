// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Tower pane's instance, loaded with the first one (tower.tsx).

import { t } from "@/app/i18n/i18n";
import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { TowerViewModel } from "./tower-model";
import { TowerView } from "./tower-view";

export function create(ctx: PaneTabHostContext): PaneTabInstance {
    const model = new TowerViewModel(ctx);
    return {
        component: () => <TowerView model={model} />,
        liveTitle: () => ({ text: model.viewName() }),
        settingsMenu: () => [
            {
                label: t("towerInstance.share"),
                type: "checkbox",
                checked: model.sharing(),
                click: () => model.setSharing(!model.sharing()),
            },
        ],
        dispose: () => model.dispose(),
    };
}
