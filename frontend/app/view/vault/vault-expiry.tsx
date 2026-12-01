// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A card's expiry as a month and a year to choose from: the two selects, for the card an agent asks the person to
// type (vault-use-card.tsx) and for the entry form (vault-entry-form.tsx). Each caller keeps its own field around
// them, its own words and its own state.

import type { JSX } from "solid-js";

import { Select } from "@/app/element/ui";
import { expiryYears } from "./vault-card";

const MONTHS = Array.from({ length: 12 }, (_, i) => String(i + 1).padStart(2, "0"));

export function ExpirySelects(props: {
    month: string;
    year: string;
    disabled: boolean;
    /** The two placeholders, and the two names a screen reader says. */
    words: { month: string; year: string; monthName: string; yearName: string };
    /** A year to offer although the list does not reach it: a saved card's, already past. */
    keepYear?: string;
    onMonth: (month: string) => void;
    onYear: (year: string) => void;
}): JSX.Element {
    const years = () => {
        const list = expiryYears().map(String);
        return props.keepYear && !list.includes(props.keepYear) ? [props.keepYear, ...list] : list;
    };
    return (
        <>
            <Select
                ariaLabel={props.words.monthName}
                value={props.month}
                disabled={props.disabled}
                onChange={props.onMonth}
                options={[{ value: "", label: props.words.month }, ...MONTHS.map((m) => ({ value: m, label: m }))]}
            />
            <Select
                ariaLabel={props.words.yearName}
                value={props.year}
                disabled={props.disabled}
                onChange={props.onYear}
                options={[{ value: "", label: props.words.year }, ...years().map((y) => ({ value: y, label: y }))]}
            />
        </>
    );
}
