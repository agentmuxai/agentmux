# Learn: ask a website a question

- **Read the repository** is a Web request step: a GET to the GitHub API for the repository in `repo`. It needs no sign-in because the repository is public. What comes back is `{{info.status}}` (the number the site answered with), `{{info.body}}` (the answer, read as data when it is JSON) and `{{info.headers}}`.
- **Tell what it found** is a Message step that picks fields out of the body: `{{info.body.full_name}}`, `{{info.body.description}}` and `{{info.body.open_issues_count}}`.

What a site sends back is text from outside. A step that writes somewhere outside AgentMux is held back when it uses outside text without a person's OK; a message to an agent inside AgentMux is not.

Next: "Learn: let a check decide what happens next".
