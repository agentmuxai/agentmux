# Learn: try a request again before giving up

Sites are sometimes busy. A step can be told to try again.

- **Read the repository, retrying** is a Web request step with a retry: if the site answers 429 (too many requests) or a 5xx (its own failure), the step waits 5 seconds and asks again, the wait doubling each time, up to 2 more times.
- **Did it work?** checks the answer that is left after the last try.
- **Report the result** and **Say it still failed** are the two branches, as in "Let a check decide what happens next".

A drone that never says when something failed is worse than one that fails: always give the failure its own message.
