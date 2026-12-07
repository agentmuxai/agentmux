// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The fields of the six blocks the node bar offers after the first twelve: Run, Wait, Join, Transform, For each and
// Drone. Each row is the compact pattern: a text control's heading is its ghost text, the example is an instant hover.
// A Run block here is a container step only (its host mode is not offered), and a field the person leaves empty is left out
// of the block's data, so the check reads what the person wrote and nothing else.

import { createSignal, For, Show, type JSX } from "solid-js";
import { Field, TextArea, TextInput, useField } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { showTextInputContextMenu } from "@/app/store/contextmenu";
import type { FlowNode } from "./drone-types";

type Update = (patch: Record<string, unknown>) => void;
type Props = { node: FlowNode; update: Update };

const Row = (p: { label: string; description?: string; children: JSX.Element }): JSX.Element => (
    <Field class="drone-node-field nodrag" layout="compact" label={p.label} description={p.description}>
        {p.children}
    </Field>
);

/** A row's native select, named by the row's heading. */
const Choice = (p: { value: string; options: readonly string[]; onChange: (v: string) => void }): JSX.Element => {
    const field = useField();
    return (
        <select class="drone-input nodrag" id={field?.id} aria-describedby={field?.describedBy()} value={p.value} onChange={(e) => p.onChange(e.currentTarget.value)}>
            <For each={p.options}>{(o) => <option value={o}>{o}</option>}</For>
        </select>
    );
};

const textOf = (node: FlowNode, key: string): string => {
    const v = node.data[key];
    return typeof v === "string" ? v : v === undefined || v === null ? "" : String(v);
};

/** A single-line text row; an empty row leaves the key out. */
const Text = (p: Props & { name: string; label: string; example: string }): JSX.Element => (
    <Row label={p.label} description={p.example}>
        <TextInput
            variant="plain"
            class="drone-input nodrag"
            value={textOf(p.node, p.name)}
            onInput={(e) => p.update({ [p.name]: e.currentTarget.value === "" ? undefined : e.currentTarget.value })}
            onContextMenu={showTextInputContextMenu}
        />
    </Row>
);

/** A number row; text that is not a number leaves the key out. */
const Num = (p: Props & { name: string; label: string; example: string }): JSX.Element => (
    <Row label={p.label} description={p.example}>
        <TextInput
            variant="plain"
            class="drone-input nodrag"
            value={textOf(p.node, p.name)}
            onInput={(e) => {
                const n = e.currentTarget.value.trim() === "" ? NaN : Number(e.currentTarget.value);
                p.update({ [p.name]: Number.isFinite(n) ? n : undefined });
            }}
            onContextMenu={showTextInputContextMenu}
        />
    </Row>
);

/** A row of JSON: the text is kept as typed, and the block's data changes only while it parses. */
const Json = (p: Props & { name: string; label: string; example: string; empty: unknown }): JSX.Element => {
    const [text, setText] = createSignal(JSON.stringify(p.node.data[p.name] ?? p.empty, null, 0));
    const [bad, setBad] = createSignal(false);
    return (
        <Row label={p.label} description={p.example}>
            <TextArea
                variant="plain"
                class="drone-input drone-input--grow nodrag nowheel"
                aria-invalid={bad()}
                value={text()}
                onInput={(e) => {
                    setText(e.currentTarget.value);
                    try {
                        p.update({ [p.name]: e.currentTarget.value.trim() === "" ? p.empty : JSON.parse(e.currentTarget.value) });
                        setBad(false);
                    } catch {
                        setBad(true);
                    }
                }}
                onContextMenu={showTextInputContextMenu}
            />
        </Row>
    );
};

/** The command a Run row's text says: one argument per line, every line kept, an empty or spaces-only one included (an argument
 * can be either), except the one empty line after the last newline, which is only the cursor waiting for the next argument. */
export function commandFromText(text: string): string[] {
    if (text === "") return [];
    const lines = text.split("\n").map((l) => l.replace(/\r$/, ""));
    if (lines[lines.length - 1] === "") lines.pop();
    return lines;
}

/** The command as one argument per line: the program, then what it is given. */
const RunCommand = (p: Props): JSX.Element => {
    const [text, setText] = createSignal(((p.node.data["command"] as string[]) ?? []).join("\n"));
    return (
        <Row label={t("drone.more.run.command")} description={t("drone.more.run.commandExample")}>
            <TextArea
                variant="plain"
                class="drone-input drone-input--grow nodrag nowheel"
                value={text()}
                onInput={(e) => {
                    setText(e.currentTarget.value);
                    p.update({ command: commandFromText(e.currentTarget.value) });
                }}
                onContextMenu={showTextInputContextMenu}
            />
        </Row>
    );
};

const JOIN_MODES = ["all", "any", "n_of_m"] as const;
const JOIN_ERRORS = ["fail", "skip"] as const;
const ITEM_ERRORS = ["stop", "continue"] as const;

export const MoreFields = (p: Props): JSX.Element => (
    <>
        <Show when={p.node.data.kind === "run"}>
            <RunCommand {...p} />
            <Num {...p} name="timeout_seconds" label={t("drone.more.run.timeout")} example={t("drone.more.run.timeoutExample")} />
        </Show>
        <Show when={p.node.data.kind === "wait"}>
            <Text {...p} name="for" label={t("drone.more.wait.for")} example={t("drone.more.wait.forExample")} />
            <Text {...p} name="until" label={t("drone.more.wait.until")} example={t("drone.more.wait.untilExample")} />
            <Text {...p} name="on" label={t("drone.more.wait.on")} example={t("drone.more.wait.onExample")} />
        </Show>
        <Show when={p.node.data.kind === "join"}>
            <Row label={t("drone.more.join.mode")}>
                <Choice value={textOf(p.node, "mode") || "all"} options={JOIN_MODES} onChange={(v) => p.update(v === "n_of_m" ? { mode: v } : { mode: v, n: undefined })} />
            </Row>
            <Show when={textOf(p.node, "mode") === "n_of_m"}>
                <Num {...p} name="n" label={t("drone.more.join.n")} example={t("drone.more.join.nExample")} />
            </Show>
            <Row label={t("drone.more.join.onError")}>
                <Choice value={textOf(p.node, "on_branch_error") || "fail"} options={JOIN_ERRORS} onChange={(v) => p.update({ on_branch_error: v })} />
            </Row>
        </Show>
        <Show when={p.node.data.kind === "transform"}>
            <Text {...p} name="input" label={t("drone.more.transform.input")} example={t("drone.more.transform.inputExample")} />
            <Json {...p} name="ops" label={t("drone.more.transform.ops")} example={t("drone.more.transform.opsExample")} empty={[]} />
        </Show>
        <Show when={p.node.data.kind === "foreach"}>
            <Text {...p} name="items" label={t("drone.more.foreach.items")} example={t("drone.more.foreach.itemsExample")} />
            <Text {...p} name="body" label={t("drone.more.foreach.body")} example={t("drone.more.foreach.bodyExample")} />
            <Num {...p} name="max_items" label={t("drone.more.foreach.max")} example={t("drone.more.foreach.maxExample")} />
            <Row label={t("drone.more.foreach.onError")}>
                <Choice value={textOf(p.node, "on_item_error") || "stop"} options={ITEM_ERRORS} onChange={(v) => p.update({ on_item_error: v })} />
            </Row>
        </Show>
        <Show when={p.node.data.kind === "drone"}>
            <Text {...p} name="drone" label={t("drone.more.drone.id")} example={t("drone.more.drone.idExample")} />
            <Num {...p} name="version" label={t("drone.more.drone.version")} example={t("drone.more.drone.versionExample")} />
            <Json {...p} name="inputs" label={t("drone.more.drone.inputs")} example={t("drone.more.drone.inputsExample")} empty={{}} />
        </Show>
    </>
);

const cut = (text: string, n = 60): string => (text.length > n ? `${text.slice(0, n - 1)}…` : text);

/** The one line a collapsed Run, Wait, Join, Transform, For each or Drone block shows. */
export function moreSummary(n: FlowNode): string {
    const d = n.data;
    switch (d.kind) {
        case "run":
            return cut(((d["command"] as string[]) ?? []).join(" ") || "<no command>");
        case "wait":
            return cut(d["on"] ? `on ${String(d["on"])}` : d["until"] ? `until ${String(d["until"])}` : `for ${String(d["for"] ?? "")}`);
        case "join":
            return `${String(d["mode"] ?? "all")}${d["mode"] === "n_of_m" ? ` (${String(d["n"] ?? "?")})` : ""}`;
        case "transform":
            return `${((d["ops"] as unknown[]) ?? []).length} operation(s) on ${cut(String(d["input"] ?? ""), 30)}`;
        case "foreach":
            return cut(`each of ${String(d["items"] ?? "") || "<no list>"}`);
        case "drone":
            return cut(`calls ${String(d["drone"] ?? "") || "<no drone>"}`);
        default:
            return "";
    }
}
