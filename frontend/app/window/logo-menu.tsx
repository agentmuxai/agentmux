// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The app/overflow menu, opened from the AgentMux logo. Extracted from TabBar so it can be
// rendered in two places depending on platform:
//   * Windows / Linux — at the LEFT of the tab strip (default position),
//     clear of the right-side caption buttons.
//   * macOS — at the FAR RIGHT of the window header, after the action
//     widgets, so it doesn't crowd the native traffic-light controls on
//     the left. See window-header.tsx.
//
// Every menu action resolves to a module-level store/RPC primitive, so the
// component is fully self-contained (no TabBar state coupling).

import { FlyoutMenu } from "@/app/element/flyoutmenu";
import type { JSX } from "solid-js";
import { closeLogoMenu, createLogoMenu, type LogoMenuProps } from "./logo-menu-state";
import "./logo-menu.scss";
import { t } from "@/app/i18n/i18n";

export { closeLogoMenu };

export function LogoMenu(props: LogoMenuProps): JSX.Element {
    const s = createLogoMenu(props);

    return (
        <FlyoutMenu
            anchorClass={s.atRight() ? "logo-menu-anchor logo-menu-anchor--right" : "logo-menu-anchor"}
            items={s.menuItems()}
            placement={s.atRight() ? "bottom-end" : "bottom-start"}
            mirrored={s.atRight()}
            closeRef={s.registerClose}
        >
            <button
                class="logo-menu-btn"
                title={t("logoMenu.title")}
                data-drag-region="false"
            >
                {/*
                 * The AgentMux mark (frontend/app/asset/logo-mark.svg, the app icon's four blocks) as four boxes,
                 * not an image, an svg or an icon font: the stylesheet (logo-menu.scss) places each on whole device
                 * pixels at any chrome zoom, which a browser lays out again on every zoom step (an svg's geometry
                 * properties are not always). Colour comes from `--accent-color`.
                 */}
                <span class="logo-menu-mark" aria-hidden="true">
                    <span class="logo-menu-mark-bar" />
                    <span class="logo-menu-mark-left" />
                    <span class="logo-menu-mark-upper" />
                    <span class="logo-menu-mark-lower" />
                </span>
            </button>
        </FlyoutMenu>
    );
}
