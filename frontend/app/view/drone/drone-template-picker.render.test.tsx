// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "New from a template" in the Drone pane: only the Drone templates are offered; one that is not approved is reviewed
 * and approved first, exactly as a job template is; a drone made from one opens on the canvas and nothing runs. Real
 * picker and DroneView; only RPC and the pane opener are mocked.
 */

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { describeCron } from "@/app/view/warden-jobs/jobs-format";
import { mkTemplate } from "@/app/view/warden-jobs/jobs-fixtures";
import type { JobTemplateInfo } from "@/types/rpc/JobTemplateInfo";

const rpc = vi.hoisted(() => ({
    list: vi.fn(),
    approve: vi.fn(),
    makeDrone: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => Promise.resolve([]),
        ListDroneRunsCommand: () => Promise.resolve([]),
        ListBundlesCommand: () => Promise.resolve([]),
        JobsTemplatesListCommand: (_c: unknown) => rpc.list(),
        JobsTemplatesApproveCommand: (_c: unknown, d: unknown) => rpc.approve(d),
        JobsTemplatesMakeDroneCommand: (_c: unknown, d: unknown) => rpc.makeDrone(d),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { DroneViewModel } from "./drone-model";
import { DroneTemplatePicker, droneTemplatesIn } from "./drone-template-picker";
import { DroneView } from "./drone-view";

vi.stubGlobal(
    "ResizeObserver",
    class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
);

function droneTemplate(id: string, name: string, over: Partial<JobTemplateInfo> = {}): JobTemplateInfo {
    const base = mkTemplate();
    return {
        ...base,
        id,
        hash: `hash-${id}`,
        manifest: {
            ...base.manifest!,
            id,
            name,
            kind: "drone",
            params: { type: "object", properties: {}, required: [] },
            trigger: { kind: "manual" },
        },
        ...over,
    };
}

const approved = droneTemplate("agentmux.drone.one", "Check and file");
const pending = droneTemplate("agentmux.drone.two", "Triage failures", { state: "needs_approval" });
const aJob = mkTemplate({ id: "agentmux.job.one" });
const scheduled = droneTemplate("agentmux.drone.three", "Morning report");
scheduled.manifest!.trigger = { kind: "cron", cron: "0 6 * * 1", tz: "UTC" };

let model: DroneViewModel | null = null;
const names = (root: HTMLElement) =>
    [...root.querySelectorAll(".drone-templates-item-head strong")].map((e) => e.textContent);
const button = (root: HTMLElement, label: string) =>
    [...root.querySelectorAll("button")].find((b) => b.textContent?.trim() === label) as HTMLButtonElement;

beforeEach(() => {
    rpc.list.mockResolvedValue({ templates: [aJob, approved, pending] });
    rpc.approve.mockResolvedValue({ templates: [aJob, approved, { ...pending, state: "approved" }] });
    rpc.makeDrone.mockResolvedValue({ drone: { id: "d-new", name: "Check and file" } });
    model = new DroneViewModel({ blockId: "drone-test-block", meta: () => ({ "drone:section": "drones" }) } as any);
    model.showCanvas();
});

afterEach(() => {
    cleanup();
    model?.dispose();
    model = null;
    vi.clearAllMocks();
});

describe("droneTemplatesIn", () => {
    it("keeps the Drone templates, in order, and leaves the job templates out", () => {
        expect(droneTemplatesIn([aJob, approved, pending]).map((i) => i.id)).toEqual([approved.id, pending.id]);
    });
});

describe("New from a template", () => {
    it("lists the Drone templates with their state: Use when approved, Review when not", async () => {
        const { container } = render(() => <DroneTemplatePicker model={model!} onClose={() => {}} />);
        await waitFor(() => expect(names(container)).toEqual(["Check and file", "Triage failures"]));
        const items = [...container.querySelectorAll(".drone-templates-item")];
        expect(items[0].textContent).toContain("Approved");
        expect(items[0].textContent).toContain("Use");
        expect(items[1].textContent).toContain("Needs approval");
        expect(items[1].textContent).toContain("Review and approve");
        expect(items[1].textContent).not.toContain("Use");
    });

    it("says so when no Drone template is installed", async () => {
        rpc.list.mockResolvedValue({ templates: [aJob] });
        const { container } = render(() => <DroneTemplatePicker model={model!} onClose={() => {}} />);
        await waitFor(() => expect(container.textContent).toContain("No Drone templates are installed."));
    });

    it("approves what was reviewed, for the hash it showed, and then builds it and opens it on the canvas", async () => {
        const open = vi.spyOn(model!, "openDrone").mockResolvedValue(true);
        vi.spyOn(model!, "refreshList").mockResolvedValue();
        const { container } = render(() => <DroneTemplatePicker model={model!} onClose={() => {}} />);
        await waitFor(() => expect(button(container, "Review and approve")).toBeTruthy());
        fireEvent.click(button(container, "Review and approve"));
        // The approval is the person's own answer: the UI tool's click and key paths refuse what is inside this marker.
        expect(button(container, "Approve").closest("[data-operator-only]")).not.toBeNull();
        fireEvent.click(button(container, "Approve"));
        await waitFor(() =>
            expect(rpc.approve).toHaveBeenCalledWith({ id: pending.id, hash: pending.hash, signer: "" })
        );
        // No second button: what was approved is made and opened now, its settings left empty to fill in there.
        await waitFor(() =>
            expect(rpc.makeDrone).toHaveBeenCalledWith({
                id: pending.id,
                version: pending.manifest!.version,
                params: {},
                fill_on_canvas: true,
            })
        );
        await waitFor(() => expect(open).toHaveBeenCalledWith("d-new"));
    });

    it("makes a drone from an approved template and opens it, without running anything", async () => {
        const open = vi.spyOn(model!, "openDrone").mockResolvedValue(true);
        const refresh = vi.spyOn(model!, "refreshList").mockResolvedValue();
        const onClose = vi.fn();
        const { container } = render(() => <DroneTemplatePicker model={model!} onClose={onClose} />);
        await waitFor(() => expect(button(container, "Use")).toBeTruthy());
        // Use goes straight to the canvas: no settings form and no name field, the drone takes the template's name.
        fireEvent.click(button(container, "Use"));
        await waitFor(() => expect(onClose).toHaveBeenCalled());
        expect(rpc.makeDrone).toHaveBeenCalledWith({
            id: approved.id,
            version: approved.manifest!.version,
            params: {},
            fill_on_canvas: true,
        });
        expect(open).toHaveBeenCalledWith("d-new");
        expect(refresh).toHaveBeenCalled();
    });

    it("says when one that starts by itself will run, before making it, and makes it only from there", async () => {
        rpc.list.mockResolvedValue({ templates: [scheduled] });
        vi.spyOn(model!, "openDrone").mockResolvedValue(true);
        vi.spyOn(model!, "refreshList").mockResolvedValue();
        const { container } = render(() => <DroneTemplatePicker model={model!} onClose={() => {}} />);
        await waitFor(() => expect(button(container, "Use")).toBeTruthy());
        fireEvent.click(button(container, "Use"));
        await waitFor(() => expect(button(container, "Make the drone")).toBeTruthy());
        const when = container.querySelector('[data-testid="drone-templates-when"]')!;
        expect(when.textContent).toContain(describeCron("0 6 * * 1", "UTC"));
        expect(when.textContent).toContain("Making the drone turns this on.");
        expect(rpc.makeDrone).not.toHaveBeenCalled();
        fireEvent.click(button(container, "Make the drone"));
        await waitFor(() => expect(rpc.makeDrone).toHaveBeenCalledWith({ id: scheduled.id, version: scheduled.manifest!.version, params: {} }));
    });

    it("says nothing about a schedule for one that is run by hand", async () => {
        rpc.makeDrone.mockRejectedValue(new Error("template changed"));
        const { container } = render(() => <DroneTemplatePicker model={model!} onClose={() => {}} />);
        await waitFor(() => expect(button(container, "Use")).toBeTruthy());
        fireEvent.click(button(container, "Use"));
        await waitFor(() => expect(button(container, "Make the drone")).toBeTruthy());
        expect(container.querySelector('[data-testid="drone-templates-when"]')).toBeNull();
    });

    it("shows a refusal and stays open", async () => {
        rpc.makeDrone.mockRejectedValue(new Error("template changed"));
        const onClose = vi.fn();
        const { container } = render(() => <DroneTemplatePicker model={model!} onClose={onClose} />);
        await waitFor(() => expect(button(container, "Use")).toBeTruthy());
        fireEvent.click(button(container, "Use"));
        await waitFor(() => expect(container.querySelector("[role=alert]")?.textContent).toContain("template changed"));
        // A template that can't be built at once shows its settings form under the reason.
        expect(button(container, "Make the drone")).toBeTruthy();
        // In the panel's own flow: the bar's absolutely placed banner class would be clipped by the stage.
        expect(container.querySelector("[role=alert]")?.className).toBe("drone-templates-error");
        expect(onClose).not.toHaveBeenCalled();
    });

    it("opens from the Drone bar and closes again, as a panel above the canvas", async () => {
        const { container } = render(() => <DroneView model={model!} />);
        expect(container.querySelector(".drone-templates")).toBeNull();
        fireEvent.click(button(container, "From a template…"));
        await waitFor(() => expect(container.querySelector(".drone-stage > .drone-templates")).toBeTruthy());
        fireEvent.click(button(container, "Close"));
        expect(container.querySelector(".drone-templates")).toBeNull();
    });
});

describe("a refusal", () => {
    it("is brought into view when it arrives, because the button pressed may be at the bottom of a scrolled panel", async () => {
        const scroll = vi.fn();
        Element.prototype.scrollIntoView = scroll;
        rpc.makeDrone.mockRejectedValue(new Error("template changed"));
        const { container } = render(() => <DroneTemplatePicker model={model!} onClose={() => {}} />);
        await waitFor(() => expect(button(container, "Use")).toBeTruthy());
        fireEvent.click(button(container, "Use"));
        await waitFor(() => expect(scroll).toHaveBeenCalledWith({ block: "nearest" }));
        expect(scroll.mock.contexts[0]).toBe(container.querySelector("[role=alert]"));
    });

    it("is gone when the person goes back to the list, so it does not head the list", async () => {
        rpc.approve.mockRejectedValue(new Error("template changed since you reviewed it"));
        const { container } = render(() => <DroneTemplatePicker model={model!} onClose={() => {}} />);
        await waitFor(() => expect(button(container, "Review and approve")).toBeTruthy());
        fireEvent.click(button(container, "Review and approve"));
        fireEvent.click(button(container, "Approve"));
        await waitFor(() => expect(container.querySelector("[role=alert]")).toBeTruthy());
        fireEvent.click(button(container, "Cancel"));
        expect(container.querySelector("[role=alert]")).toBeNull();
        rpc.makeDrone.mockRejectedValue(new Error("refused"));
        fireEvent.click(button(container, "Use"));
        await waitFor(() => expect(container.querySelector("[role=alert]")).toBeTruthy());
        fireEvent.click(button(container, "Back"));
        expect(container.querySelector("[role=alert]")).toBeNull();
    });
});
