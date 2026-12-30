// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * In a narrow pane the rule is docked over the pane's foot (factory.scss), so a step down there would sit under it: scroll
 * until the step is above it. Uses nothing outside itself, so the layout test runs this function in a real browser.
 */
export function clearOfRule(step: HTMLElement | null): void {
    const rule = step?.closest(".factory--narrow")?.querySelector<HTMLElement>(".factory-detail");
    if (!step || !rule) return;
    // The extra pixels are the focus ring's.
    step.style.scrollMarginBottom = `${rule.offsetHeight + 4}px`;
    step.scrollIntoView?.({ block: "nearest" });
}
