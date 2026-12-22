# Learn: ask an agent and pass its answer on

Two steps, the second using what the first returned.

- **Ask the agent** is an Agent step. It runs an agent with the question in `question` and waits for its reply.
- **Send the answer** is a Message step. Its text holds `{{ask.response}}`: a reference to what the step with the id `ask` returned. That is how a step uses another step's result. The edge between them says the message comes after the answer.

`{{param.question}}` and `{{param.owner}}` are the drone's settings, filled in when you make it from the template.

Next: "Learn: ask a website a question" and "Learn: let a check decide what happens next".
