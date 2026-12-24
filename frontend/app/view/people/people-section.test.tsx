// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";

vi.mock("@/app/store/agent-names", () => ({
    followAgentNames: () => {},
    agentDisplayName: (id: string) => ({ "uid-rafe": "Rafe", "uid-clamk": "Clamk" })[id] ?? id,
}));

import { setPeopleClient } from "./people-client";
import { createFakePeople, person, share, type FakePeople } from "./people-fake-client";
import { PeopleSection } from "./people-section";
import { registerAddPersonPanel, registerPersonShareAction, type PeopleSectionHost } from "./people-sections";
import { resetPeopleStore, UNDO_MS } from "./people-store";
import { PersonPageView } from "./person-page";

const sam = person({ person_id: "acct:sam", name: "Sam Rivera", sources: ["lan"] });
const kit = person({ person_id: "acct:kit", name: "Kit Lee", nickname: "Kitty", sources: ["lan", "cloud"] });

let fake: FakePeople;
let selected: Mock<(id: string) => void>;
let cleared: Mock<() => void>;

function makeHost(): PeopleSectionHost {
    const [person] = createSignal<string | null>(null);
    selected = vi.fn<(id: string) => void>();
    cleared = vi.fn<() => void>();
    return { selectedPerson: person, selectPerson: selected, clearPerson: cleared, selectConversation: vi.fn() };
}

beforeEach(() => {
    fake = createFakePeople(
        [sam, kit],
        { "acct:sam": [share({ kind: "kanban_board", ref: "Release" }), share({ kind: "agent_message", ref: "uid-rafe", mode: "message", granted_ms: 2 })] },
        { "acct:sam": ["uid-rafe", "uid-clamk"] },
    );
    setPeopleClient(fake);
});

afterEach(() => {
    cleanup();
    vi.useRealTimers();
    setPeopleClient(null);
    resetPeopleStore();
});

describe("the People section", () => {
    it("lists the people with their name, how they reach you and how many things you share", async () => {
        render(() => <PeopleSection host={makeHost()} />);
        const row = await screen.findByRole("button", { name: /Sam Rivera/ });
        expect(row.getAttribute("aria-label")).toBe("Sam Rivera, Paired, you share 2");
        const kitRow = screen.getByRole("button", { name: /Kitty/ });
        expect(kitRow.getAttribute("aria-label")).toContain("Paired, Teammate");
    });

    it("opens a person's page on a click and filters by their name or your name for them", async () => {
        render(() => <PeopleSection host={makeHost()} />);
        await screen.findByRole("button", { name: /Sam Rivera/ });
        fireEvent.input(screen.getByLabelText("Filter people"), { target: { value: "kit" } });
        expect(screen.queryByRole("button", { name: /Sam Rivera/ })).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: /Kitty/ }));
        expect(selected).toHaveBeenCalledWith("acct:kit");
        fireEvent.input(screen.getByLabelText("Filter people"), { target: { value: "zzz" } });
        expect(screen.getByText("No one matches.")).toBeTruthy();
    });

    it("says People is not available when there is no client, and shows nothing made up", async () => {
        setPeopleClient(null);
        render(() => <PeopleSection host={makeHost()} />);
        expect(await screen.findByText("People is not available in this build.")).toBeTruthy();
    });

    it("opens the pairing panel inside the section when one is registered, and says so when none is", async () => {
        render(() => <PeopleSection host={makeHost()} />);
        fireEvent.click(await screen.findByRole("button", { name: "Add a person" }));
        expect(screen.getByText("To add a person, pair their computer: open the network panel in the status bar and choose Pair a computer.")).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Close" }));
        expect(screen.queryByText(/pair their computer/)).toBeNull();
        const off = registerAddPersonPanel((close) => <button onClick={close}>Pair now</button>);
        try {
            fireEvent.click(screen.getByRole("button", { name: "Add a person" }));
            fireEvent.click(await screen.findByRole("button", { name: "Pair now" }));
            expect(screen.queryByRole("button", { name: "Pair now" })).toBeNull();
        } finally {
            off();
        }
    });

    it("takes a change from the store into the list", async () => {
        render(() => <PeopleSection host={makeHost()} />);
        await screen.findByRole("button", { name: /Sam Rivera/ });
        await fake.remove("acct:kit");
        await waitFor(() => expect(screen.queryByRole("button", { name: /Kitty/ })).toBeNull());
    });
});

describe("a person's page", () => {
    it("shows what you share with them, the agents they may message by name, and their trust", async () => {
        render(() => <PersonPageView person="acct:sam" host={makeHost()} />);
        expect(await screen.findByRole("heading", { level: 2, name: "Sam Rivera" })).toBeTruthy();
        expect(screen.getByText("Release")).toBeTruthy();
        expect(screen.getByText("Rafe · Clamk")).toBeTruthy();
        expect(screen.getByText("Paired")).toBeTruthy();
    });

    it("revokes with one click, no confirm, and shows an Undo that puts it back", async () => {
        render(() => <PersonPageView person="acct:sam" host={makeHost()} />);
        await screen.findByText("Release");
        fireEvent.click(screen.getAllByRole("button", { name: "Revoke" })[0]);
        expect(await screen.findByText("Stopped sharing Release.")).toBeTruthy();
        expect(fake.sharesOf("acct:sam").map((s) => s.ref)).toEqual(["uid-rafe"]);
        fireEvent.click(screen.getByRole("button", { name: "Undo" }));
        await waitFor(() => expect(screen.queryByText("Stopped sharing Release.")).toBeNull());
        expect(fake.sharesOf("acct:sam")).toHaveLength(2);
        expect(screen.getByText("Release")).toBeTruthy();
    });

    it("drops the Undo after ten seconds", async () => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        render(() => <PersonPageView person="acct:sam" host={makeHost()} />);
        await screen.findByText("Release");
        fireEvent.click(screen.getAllByRole("button", { name: "Revoke" })[0]);
        await screen.findByText("Stopped sharing Release.");
        await vi.advanceTimersByTimeAsync(UNDO_MS + 50);
        await waitFor(() => expect(screen.queryByText("Stopped sharing Release.")).toBeNull());
        expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
    });

    it("renames in place: your name for them, local to you", async () => {
        render(() => <PersonPageView person="acct:sam" host={makeHost()} />);
        await screen.findByText("Release");
        fireEvent.click(screen.getByRole("button", { name: "Rename" }));
        fireEvent.input(screen.getByLabelText("Your name for them"), { target: { value: "Sammy" } });
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        expect(await screen.findByRole("heading", { level: 2, name: "Sammy" })).toBeTruthy();
        expect(screen.getByText("Their machine says: Sam Rivera")).toBeTruthy();
    });

    it("asks in a panel before removing, and leaves the page once they are removed", async () => {
        render(() => <PersonPageView person="acct:sam" host={makeHost()} />);
        await screen.findByText("Release");
        fireEvent.click(screen.getByRole("button", { name: "Remove from your people" }));
        const panel = await screen.findByRole("group", { name: "Remove Sam Rivera from your people?" });
        expect(within(panel).getByText(/their messages stay in Conversations/)).toBeTruthy();
        expect(fake.people()).toHaveLength(2);
        fireEvent.click(within(panel).getByRole("button", { name: "Remove" }));
        await waitFor(() => expect(cleared).toHaveBeenCalled());
        expect(fake.people().map((p) => p.person_id)).toEqual(["acct:kit"]);
    });

    it("keeps everyone when the remove panel is cancelled", async () => {
        render(() => <PersonPageView person="acct:sam" host={makeHost()} />);
        await screen.findByText("Release");
        fireEvent.click(screen.getByRole("button", { name: "Remove from your people" }));
        const panel = await screen.findByRole("group", { name: /Remove Sam Rivera/ });
        fireEvent.click(within(panel).getByRole("button", { name: "Cancel" }));
        expect(screen.queryByRole("group", { name: /Remove Sam Rivera/ })).toBeNull();
        expect(fake.people()).toHaveLength(2);
    });

    it("merges into the entry that is chosen, opens that page, and offers to undo it", async () => {
        const host = makeHost();
        render(() => <PersonPageView person="acct:sam" host={host} />);
        await screen.findByText("Release");
        fireEvent.click(screen.getByRole("button", { name: "Merge with another entry" }));
        fireEvent.change(screen.getByLabelText("Merge into"), { target: { value: "acct:kit" } });
        const panel = await screen.findByRole("group", { name: "Merge Sam Rivera into Kitty?" });
        fireEvent.click(within(panel).getByRole("button", { name: "Merge" }));
        await waitFor(() => expect(selected).toHaveBeenCalledWith("acct:kit"));
        expect(fake.people().map((p) => p.person_id)).toEqual(["acct:kit"]);
        expect(fake.sharesOf("acct:kit")).toHaveLength(2);
    });

    it("undoes a merge from the page of the entry that took it in", async () => {
        const host = makeHost();
        const view = render(() => <PersonPageView person="acct:sam" host={host} />);
        await screen.findByText("Release");
        fireEvent.click(screen.getByRole("button", { name: "Merge with another entry" }));
        fireEvent.change(screen.getByLabelText("Merge into"), { target: { value: "acct:kit" } });
        fireEvent.click(within(await screen.findByRole("group", { name: /Merge Sam Rivera/ })).getByRole("button", { name: "Merge" }));
        await waitFor(() => expect(selected).toHaveBeenCalled());
        view.unmount();
        render(() => <PersonPageView person="acct:kit" host={host} />);
        fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
        await waitFor(() => expect(fake.people().map((p) => p.person_id).sort()).toEqual(["acct:kit", "acct:sam"]));
        expect(fake.sharesOf("acct:sam")).toHaveLength(2);
    });

    it("says why when a call is turned down, and lets it be dismissed", async () => {
        render(() => <PersonPageView person="acct:sam" host={makeHost()} />);
        await screen.findByText("Release");
        fake.failNext("revoke", "you may not change this");
        fireEvent.click(screen.getAllByRole("button", { name: "Revoke" })[0]);
        expect((await screen.findByRole("alert")).textContent).toContain("you may not change this");
        fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
        expect(screen.queryByRole("alert")).toBeNull();
        expect(screen.getByText("Release")).toBeTruthy();
    });

    it("draws the share control another part registers, and none when nothing is", async () => {
        render(() => <PersonPageView person="acct:sam" host={makeHost()} />);
        await screen.findByText("Release");
        expect(screen.queryByRole("button", { name: "Share something" })).toBeNull();
        const off = registerPersonShareAction((id) => <button>Share something with {id}</button>);
        try {
            expect(await screen.findByRole("button", { name: "Share something with acct:sam" })).toBeTruthy();
        } finally {
            off();
        }
    });

    it("says so when the person is not among your people", async () => {
        render(() => <PersonPageView person="acct:nobody" host={makeHost()} />);
        expect(await screen.findByText("This person is no longer in your people.")).toBeTruthy();
    });
});

// An entry can change under an open page: the computer behind it is paired again and comes back as a new entry.
describe("a page whose entry has changed", () => {
    const removed = "Nothing was removed: this entry has changed. Here is the current list.";
    const changed = "Nothing was changed: this entry has changed. Here is the current list.";

    async function open() {
        const host = makeHost();
        render(() => (
            <>
                <PeopleSection host={host} />
                <PersonPageView person="acct:sam" host={host} />
            </>
        ));
        await screen.findByText("Release");
    }

    it("no longer shows the person, or Paired, once the change is announced", async () => {
        render(() => <PersonPageView person="acct:sam" host={makeHost()} />);
        await screen.findByText("Release");
        await fake.remove("acct:sam");
        expect(await screen.findByText("This person is no longer in your people.")).toBeTruthy();
        expect(screen.queryByText("Paired")).toBeNull();
        expect(screen.queryByText("Release")).toBeNull();
    });

    it("reads the person again when they come back under the same id", async () => {
        render(() => <PersonPageView person="acct:sam" host={makeHost()} />);
        await screen.findByText("Release");
        await fake.merge("acct:sam", "acct:kit");
        await screen.findByText("This person is no longer in your people.");
        await fake.split("acct:sam", "acct:kit");
        expect(await screen.findByText("Release")).toBeTruthy();
        expect(screen.getByText("Rafe · Clamk")).toBeTruthy();
    });

    it("says that Remove removed nothing, and goes to the list", async () => {
        await open();
        vi.spyOn(fake, "remove").mockResolvedValueOnce(false);
        fireEvent.click(screen.getByRole("button", { name: "Remove from your people" }));
        fireEvent.click(within(await screen.findByRole("group", { name: /Remove Sam Rivera/ })).getByRole("button", { name: "Remove" }));
        expect((await screen.findByRole("alert")).textContent).toContain(removed);
        await waitFor(() => expect(cleared).toHaveBeenCalled());
        fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
        expect(screen.queryByRole("alert")).toBeNull();
    });

    it("says that Rename changed nothing, and goes to the list", async () => {
        await open();
        vi.spyOn(fake, "rename").mockResolvedValueOnce(false);
        fireEvent.click(screen.getByRole("button", { name: "Rename" }));
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        expect((await screen.findByRole("alert")).textContent).toContain(changed);
        await waitFor(() => expect(cleared).toHaveBeenCalled());
    });

    it("says that Merge changed nothing, and goes to the list", async () => {
        await open();
        vi.spyOn(fake, "merge").mockResolvedValueOnce(false);
        fireEvent.click(screen.getByRole("button", { name: "Merge with another entry" }));
        fireEvent.change(screen.getByLabelText("Merge into"), { target: { value: "acct:kit" } });
        fireEvent.click(within(await screen.findByRole("group", { name: /Merge Sam Rivera/ })).getByRole("button", { name: "Merge" }));
        expect((await screen.findByRole("alert")).textContent).toContain(changed);
        await waitFor(() => expect(cleared).toHaveBeenCalled());
        expect(selected).not.toHaveBeenCalled();
    });

    it("says that stopping a share changed nothing, and goes to the list", async () => {
        await open();
        vi.spyOn(fake, "revoke").mockResolvedValueOnce(false);
        fireEvent.click(screen.getAllByRole("button", { name: "Revoke" })[0]);
        expect((await screen.findByRole("alert")).textContent).toContain(changed);
        await waitFor(() => expect(cleared).toHaveBeenCalled());
    });
});
