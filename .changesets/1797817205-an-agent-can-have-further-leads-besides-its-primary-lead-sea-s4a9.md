---
type: patch
---

An agent can now have further leads besides its primary lead: set them with `Agents set_seat` (`also_leads`, up to 4) and read them in `Agents list`. Only the primary lead (and the others who may change a seat) can write the list. Spec: docs/specs/SPEC_AGENTS_WITH_MORE_THAN_ONE_LEAD_2026_12_20.md
