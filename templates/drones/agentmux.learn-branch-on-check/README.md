# Learn: let a check decide what happens next

- **Look the repository up** is a Web request step. `{{look.status}}` is the number the site answered with: 200 means found, 404 means there is no such repository.
- **Was it found?** is a Condition step: a yes-or-no question about earlier results. It has two exits, **true** and **false**, and the run follows only the one that matches.
- **Say it was found** hangs on the true exit and **Say it was not found** on the false exit. Only one of them runs.

Try it with a repository that exists and with one that does not (such as `nodejs/no-such-repo`) and watch which branch lights up on the canvas.

Next: "Learn: try a request again before giving up".
