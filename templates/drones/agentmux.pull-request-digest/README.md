# Pull-request digest

Each weekday at 09:00 UTC the drone reads a public repository's open pull requests and an agent writes a short digest for you.

Change first: the repository (`repo`) and who to tell (`owner`). A private repository needs a token from the Vault, which this starter does not use: it reads only what anyone can read.
