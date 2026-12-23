// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgentViewModel } from "../agent-model";
import { useComposerVoiceHandle } from "./useComposerHandles";

afterEach(cleanup);

describe("the composer's voice handle", () => {
    it("says it waits for words beside the box, never in it", () => {
        const vm = { voiceTargetRef: { current: null } } as unknown as AgentViewModel;
        const textarea = document.createElement("textarea");
        textarea.value = "typed so far";
        const onWaiting = vi.fn();
        render(() => {
            useComposerVoiceHandle(vm, () => textarea, undefined, onWaiting);
            return null;
        });
        vm.voiceTargetRef.current!.setWaiting!(true);
        expect(onWaiting).toHaveBeenLastCalledWith(true);
        expect(textarea.value).toBe("typed so far");
    });
});
