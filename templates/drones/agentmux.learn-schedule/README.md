# Learn: start a drone on a schedule

The same one-step drone as "Start a drone with the Run button", started by the clock instead.

- **The trigger** is a schedule: `0 9 * * *` is every day at 09:00, in the time zone `UTC`. Open the Trigger card to change the time. The five fields are minute, hour, day of the month, month and day of the week.
- **Send the morning message** is a Message step to the agent named in `owner`.

A drone that is switched off does not run on its schedule. Make it, check the step, then switch it on.

Next: "Learn: ask an agent and pass its answer on".
