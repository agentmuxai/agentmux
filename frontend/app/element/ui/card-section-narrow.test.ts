// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A section header in a narrow pane: its action goes to the right end of the first row, and its title never does. */

import { join } from "node:path";
import * as sass from "sass";
import { expect, it } from "vitest";

const css = sass.compile(join(__dirname, "card.scss")).css;
const narrow = css.slice(css.indexOf("@container (max-width: 340px)"));
const toTheRight = /(\.ui-card-section-header >[^{}]+)\{\s*margin-left: auto;/.exec(narrow)![1].trim();

const pushed = (inner: string): string[] => {
    document.body.innerHTML = `<div class="ui-card-section-header">${inner}</div>`;
    return [...document.querySelectorAll(toTheRight)].map((el) => el.className);
};
const TITLE = '<h2 class="ui-card-section-title">Assistants</h2>';

it("leaves a title that stands alone where it is", () => {
    expect(pushed(TITLE)).toEqual([]);
});

it("sends the action after the title to the right, but not a filter, which has a row of its own", () => {
    expect(pushed(`${TITLE}<button class="add"></button>`)).toEqual(["add"]);
    expect(pushed(`${TITLE}<div class="ui-card-section-filter"></div>`)).toEqual([]);
});
