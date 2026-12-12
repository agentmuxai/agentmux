---
type: patch
---

Hermes agents on a model route now send the agent's gateway token to the gateway (the config names OPENAI_API_KEY as the endpoint key), and a turn whose whole reply is the gateway refusing the token shows as a route failure instead of an idle agent
