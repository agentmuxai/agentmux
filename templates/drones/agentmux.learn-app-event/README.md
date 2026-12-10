# Learn: start a drone when AgentMux does something

- **The trigger** is an AgentMux event: the app started, and `upgraded` is true, so a plain restart starts nothing. `delay` waits 5 seconds first, so the agents have time to come back, and `max_per_hour` keeps a loop of restarts from sending more than 4.
- **Say which version is running** is a Message step. `{{trigger.version}}` is the version that started.

Next: "After an upgrade: health check" does something useful with the same trigger.
