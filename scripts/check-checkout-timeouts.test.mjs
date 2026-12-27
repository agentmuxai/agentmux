// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import {
    findCheckoutTimeoutProblems,
    readTargetWorkflows,
    TARGET_WORKFLOWS,
} from "./check-checkout-timeouts.mjs";

const mockWorkflow = ({ jobTimeout = true, stepTimeout = true, coe = true } = {}) =>
    `name: Test Workflow\njobs:\n  sample-job:\n    runs-on: ubuntu-latest\n${jobTimeout ? "    timeout-minutes: 10\n" : ""}    steps:\n      - name: Checkout\n        uses: actions/checkout@v4\n        id: checkout\n${coe ? "        continue-on-error: true\n" : ""}${stepTimeout ? "        timeout-minutes: 5\n" : ""}      - name: Wait before retrying Checkout\n        if: steps.checkout.outcome == 'failure'\n        shell: bash\n        run: sleep 60\n      - name: Retry Checkout\n        uses: actions/checkout@v4\n        id: retry_checkout\n        if: steps.checkout.outcome == 'failure'\n${coe ? "        continue-on-error: true\n" : ""}${stepTimeout ? "        timeout-minutes: 5\n" : ""}      - name: Wait before the final Checkout attempt\n        if: steps.retry_checkout.outcome == 'failure'\n        shell: bash\n        run: sleep 60\n      - name: Final Checkout attempt\n        uses: actions/checkout@v4\n        if: steps.retry_checkout.outcome == 'failure'\n${stepTimeout ? "        timeout-minutes: 5\n" : ""}      - name: Run tests\n        run: npm test\n`;

describe("check-checkout-timeouts", () => {
    it("passes when job and checkout steps all have timeout-minutes", () => {
        const wf = mockWorkflow({ jobTimeout: true, stepTimeout: true });
        const problems = findCheckoutTimeoutProblems({ "test.yml": wf });
        expect(problems).toEqual([]);
    });

    it("flags jobs lacking timeout-minutes", () => {
        const wf = mockWorkflow({ jobTimeout: false, stepTimeout: true });
        const problems = findCheckoutTimeoutProblems({ "test.yml": wf });
        expect(problems).toEqual(["test.yml:sample-job: job has no timeout-minutes"]);
    });

    it("flags checkout steps lacking timeout-minutes", () => {
        const wf = mockWorkflow({ jobTimeout: true, stepTimeout: false });
        const problems = findCheckoutTimeoutProblems({ "test.yml": wf });
        expect(problems).toEqual([
            "test.yml:sample-job (id: checkout): checkout step has no timeout-minutes",
            "test.yml:sample-job (id: retry_checkout): checkout step has no timeout-minutes",
            'test.yml:sample-job ("Final Checkout attempt"): checkout step has no timeout-minutes',
        ]);
    });

    it("targets the three core CI workflows", () => {
        expect(TARGET_WORKFLOWS).toEqual([
            "ci-pr.yml",
            "input-handler-guardrails.yml",
            "ci-nightly-build.yml",
        ]);
        const map = readTargetWorkflows();
        expect(Object.keys(map)).toEqual(TARGET_WORKFLOWS);
    });

    it("verifies that all checkout steps and jobs in target workflows have timeouts", () => {
        const map = readTargetWorkflows();
        const problems = findCheckoutTimeoutProblems(map);
        expect(problems).toEqual([]);
    });
});
