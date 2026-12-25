---
type: patch
---

Schedules: a run due after the computer slept now starts on time. A run that came due while the computer was asleep counts as missed and follows the job's "If a run was missed" setting: a job set to "Skip it" records the run as skipped, with the reason "the computer was asleep", where it used to run late, and a job set to run the latest one runs it once on waking. A one-time job still runs on waking.
