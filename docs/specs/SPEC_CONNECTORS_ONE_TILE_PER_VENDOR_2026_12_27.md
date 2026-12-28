# Connectors: one tile per vendor

**Status:** active — approved 2026-12-27. A click anywhere on an available tile shipped in #11645; one tile per vendor (§2, §3, §5, §6) is built by the change that adds this document. Left: connecting Gemini and Vertex from Connectors (§4).
**Area:** connectors
Replaces decision D5 and the three Google cards of section 4.10 in `SPEC_CONNECTORS_ONE_LIST_2026_11_19.md`.

## 1. The rule

The top level of Connectors is one tile per vendor. What a vendor offers sits inside its tile. Google is one tile holding Gmail, Calendar, Drive, Gemini and Vertex AI.

## 2. The Google tile

**Closed.** Name "Google". Not connected: "Gmail, Calendar, Drive, Gemini and Vertex". Connected: the state, who, and the services on, for example "Connected · me@example.com · Gmail, Drive"; with several accounts, "2 accounts · Gmail, Calendar, Drive". An account that needs attention wins the tone, as today. The service names stay in sight however long the address is: the address is shortened first (the whole of it in its tooltip), and in a narrow card the names take a line of their own. The control is "+" (another account), or Reconnect when exactly one account needs it.

**Open**, two groups, in this order:

1. **Services.** One short row each for Gmail, Calendar, Drive, Gemini and Vertex AI, with its state and one button. The row opens for the rest: what it does, what each agent may do, its other actions and its activity. Long explanations are only there.
2. **Accounts.** One line per Google account: address, state, **Details**, Edit and Delete. Provider, Kind, Secret, Backend, Key, Client, what Google allowed, Used by and Created are under Details, closed by default. Edit and Delete stay outside it. Edit changes the account's name and display name; a sign-in made inside an agent or by a CLI has nothing else to change. A sign-in Google refused offers Reconnect, as a lapsed one does. In the open tile, an address longer than a row or a heading is shortened, with the whole of it in the tooltip; the account line shows all of it.

| Row | State on the row | Button | Inside the opened row |
|---|---|---|---|
| Gmail | Off, or the accounts that have it on | Turn on / Manage | Each agent's access; drafts, labels and sending |
| Calendar | Same | Turn on / Manage | Each agent's access |
| Drive | Same | Turn on / Manage | Each agent's access; choosing files for agents |
| Gemini | Who is signed in, and that a Vault API key also works | Manage | Antigravity sign-ins (and Gemini CLI accounts kept for agents already on it): state, delete. One that has run out or failed says so on the closed row, and is signed in again from inside its agent. Using an API key you keep in the Vault |
| Vertex AI | "Billed to your Google Cloud project" | Set up | A service account key in the Vault or this computer's Google Cloud sign-in; Monthly cap |

- **Several accounts:** a row names the accounts that have the service on ("On for me@example.com, work@example.com"). Turn on then opens the row to pick the account. With one account it goes straight to Google.
- **Gmail as a connection of its own** (early access): the row offers Connect while some address's sign-ins don't have Gmail, and the other sign-in of an address that has it says so.
- **Antigravity is in the Gemini row,** since Gemini is what it signs in for.
- **Plain words.** No variable names or internal ids on screen. A Gemini key and a Vertex key are set up today by a line in an agent's Environment, so the opened row has Open Vault and "Copy the line for My Agents", which copies that line without showing it.

## 3. The first click

**Where there is a choice, the panel stays.** An unconnected Google tile opens "Connect Google" with a button per way: Gmail, Calendar, Drive, Antigravity, and a key or Vertex. Each Google service still asks Google only for its own access. The same holds for Anthropic, OpenAI and GitHub (a sign-in or a key).

**Where there is one way in and nothing to type, the first click starts the sign-in.** The panel opens already waiting, with Cancel. That covers each Google service picked from the list (today: pick the card, then press Connect Google) and xAI.

It does not cover: Slack (needs your app's client ID first), AWS and Custom (a form), Gmail while it runs as early access (the notice is read first, then one button), and a service this build does not offer (the row says so, as today).

While a sign-in runs, the first Cancel ends the attempt and leaves the panel, and the second closes it. Opening another tile ends the sign-in and closes the panel.

## 4. Gemini and Vertex today

| Way in | Today | In Connectors after this |
|---|---|---|
| Antigravity sign-in | From inside an Antigravity agent (a code is pasted in its terminal). The account is saved, but **Connectors lists it nowhere** | Listed in the Gemini row |
| Gemini CLI sign-in | Not offered for new agents. Its account shows under the Gmail card as "Gmail is off" | Listed in the Gemini row |
| This computer's Google Cloud sign-in | Used by an Antigravity agent that has no sign-in of its own | Said in the opened Vertex AI row |
| Gemini API key | `GEMINI_API_KEY` in the agent's Environment, which may be `vault:<entry id>`. Written by the person in My Agents | Said in the opened Gemini row, with Open Vault and the line to copy |
| Vertex service account | A key in the Vault, named in the agent's Environment as `AGY_VERTEX_CREDENTIALS_ENTRY`. Monthly cap and confirmation in Settings › Advanced | Said in the opened Vertex AI row, with Monthly cap, Open Vault and the line to copy |

**Missing, and not part of this build:** starting an Antigravity sign-in from Connectors; adding a Gemini or Vertex key in Connectors and choosing which agents use it; projects and spend per project on a Google account (designed separately; they belong in the opened Vertex AI row and use the same words).

## 5. Every other vendor

| Tile | Inside | What moves |
|---|---|---|
| Google | Gmail, Calendar, Drive, Gemini (Antigravity, Gemini CLI, API key), Vertex AI | Three cards become one; Antigravity accounts appear |
| GitHub | The GitHub App, a token; Copilot sign-ins | Copilot accounts get their own group |
| OpenAI | ChatGPT (Codex) sign-in, API key | Nothing |
| Anthropic | Claude sign-in, API key | Nothing |
| AWS | IAM role | Nothing |
| xAI | Grok Build sign-in | Starts on the first click |
| Slack | Sign-in | Nothing |

AgentMux Cloud and Custom stay as they are. Muse, DeepSeek Harness, Pi and OpenCode stay under "Other agents": Connectors has nothing to connect for them.

## 6. Nothing is lost

- Accounts keep their records and tokens. No new sign-in, no migration: only how the list groups them changes.
- A link to `connectors:card` `gmail`, `calendar`, `drive`, `gemini` or `vertex` opens the Google tile with that row open; `google` is new and opens the tile. With nothing Google connected there are no rows: the link opens Connect Google at that service (Gemini: Antigravity; Vertex: the keys) and starts nothing.
- The filter finds the Google tile by any service name ("Gmail", "Vertex") and by any account on it.
- Several accounts of one vendor stay several rows in its tile.
- Right-click menus, Reconnect from an agent pane, and delete with its confirm are unchanged.

## 7. Build

Frontend only, one pull request:

- `connectors/connector-entries.ts`: one entry per catalog tile; the Google state line names the services on.
- `accounts/provider-brand.ts`: `agy` belongs to Google (today it has no line, which is why those accounts are not listed).
- `connectors/google-tile.ts`, `google-details.tsx`: the service rows and account lines of section 2, with one row per service across all Google accounts.
- `identity/identity-accounts-tab.tsx`: the technical account fields, shared with the Details fold.
- `accounts/AddAccountSection.tsx`, `GoogleConnectChoice.tsx`: the Google choice.
- `accounts/GoogleServiceConnect.tsx`, `GoogleServicesSection.tsx`: starting at once where there is one way. xAI already does.
- `accounts/GoogleKeyHelp.tsx`: the words and buttons for a Gemini or Vertex key.
- `connectors/connectors-list.tsx`, `connectors-state.ts`: the old link names.
- `i18n/locales/en.json`: the new words.

Tests: one tile per vendor; an account with each service on, off, and an `agy` account, lands where section 2 says; each old link name opens Google; the filter cases; one click starts a sign-in once, and never for Slack, AWS, Custom or early Gmail; no account is listed twice or lost; with two accounts a row names the ones that have the service on; no variable name is shown. Looked at on Windows, macOS and Linux.

No agent's name appears in fixtures or pictures: use "Agent A".

## 8. Decisions

| # | Question | Decision |
|---|---|---|
| D1 | Gemini and Vertex in this build: rows that explain, or connect from here? | Explain now. Adding a key from Connectors is the next step, its own spec. |
| D2 | Start the sign-in on the first click where there is one way? | Yes, with the exceptions in section 3. |
| D3 | Copilot's accounts inside GitHub as their own group? | Yes. |
| D4 | Vendor tiles for Muse, DeepSeek, Pi and OpenCode? | Not now. |
