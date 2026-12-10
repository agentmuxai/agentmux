# Learn: use a credential without ever seeing it

- **Ask GitHub who the token is** is a Web request step with an `auth` setting that points at a Vault entry. The step sends the token as a bearer token; the drone, the run log and the agents never see its value. A token is never written in a graph: a step that has one in its text is refused.
- The first time a drone uses a Vault entry, AgentMux asks you once, naming the entry and the host it goes to (here `api.github.com` only).
- **Say who it is** reports the account name from the answer.

Set `credential` to the id of a GitHub token in your Vault before you run it.
