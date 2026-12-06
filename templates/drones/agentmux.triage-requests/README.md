# Triage requests

A script on this computer POSTs `{"text": "..."}` to the drone's local hook. An agent decides whether it is urgent: urgent ones are told to you, the rest are filed as a task.

Change first: the secret's hash (`secret_sha256`), who to tell (`owner`) and what counts as urgent (`rules`). The request text is outside text: the agent reads it as data and answers one word, and the answer, not the text, picks the branch.

Test: run it by hand with a test payload `{"text": "the site is down"}`.
