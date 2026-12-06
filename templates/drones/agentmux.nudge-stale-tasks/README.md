# Nudge what went stale

Each weekday at 09:00 UTC the drone lists the tasks that are claimed and have had no update for the number of days you set, and tells the leader. It tells nothing when none are stale.

Change first: how many days (`days`) and who to tell (`leader`). It uses no agent, so it costs nothing per run.
