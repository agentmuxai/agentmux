# Learn: start a drone from a request

- **The trigger** is a local hook on this computer. A script, another program or a tool posts to it with a secret, and a run starts. Only the SHA-256 of the secret is stored, so the drone cannot leak it.
- **Pass the request on** is a Message step. `{{trigger.body.text}}` is the text the caller sent. It is outside text: it is passed on as data and is never run as an instruction.

Next: "Triage requests" asks an agent to decide whether a request is urgent.
