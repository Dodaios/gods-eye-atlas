# Security and privacy

## Reporting a problem

Please use *Security → Report a vulnerability* on GitHub. Do not open a public issue for it. You will
get an answer as soon as somebody has looked at it; this is a volunteer project without a fixed time.
Only the newest version is repaired.

## What the program protects

| Threat | What stands against it |
|---|---|
| Another website talks to your local installation | Only loopback host names are answered, foreign origins are refused, `SameSite=Strict` cookies, strict content security policy |
| Another account on your computer reads your data | The folder and its files belong to you alone (0700/0600). The desktop app needs a random token |
| A stranger reaches a shared server | Accounts with Argon2id, roles, keys with scopes and sources, limits per minute, everything behind the sign-in |
| Somebody with little access learns more in a roundabout way | Every derived card, mission, export, journal entry and answer follows the policy of the sources behind it |
| A source or a file is hostile | Declared hosts only, no redirects elsewhere, no private addresses, size and time limits, parsed as data, shown as text |
| A text tries to give orders to a model | Tools can only read, with the rights of the person asking. Text from outside is marked as such, and no tool can write, open an address or run code |
| Costs arise by themselves | External models need two switches. Missions refuse models that cost money and cannot raise their own limits |
| A backup brings back old access | Restoring ends sessions and unconfirmed keys and pauses missions |

Secrets are kept in the keyring of the system (desktop) or come from the environment
(`ATLAS_SECRET_<NAME>` or `ATLAS_SECRET_<NAME>_FILE`). They are never written to the database, the log or
an answer.

## What it does not protect

- Whoever controls your account on the computer controls the installation. On a local installation
  without the desktop app (`atlas serve`), every program of this computer can use the interface.
- The database is not encrypted. Use disk encryption.
- `atlas serve --public-url` speaks HTTP. Put a proxy with HTTPS in front; `deploy/compose.https.yaml`
  shows one.
- Signing in has no second factor.
- A model can be wrong or misled. It cannot do anything, but it can say something false.

## Privacy

- No telemetry, no advertising, no contact with the authors.
- The program contacts only the hosts of the sources that are switched on. They see your IP address and
  a neutral client name. `--offline` prevents all contact; `tests/offline.sh` proves it.
- The browser contacts only your installation. Fonts, map and pictures come from there.
- A shared server stores names, password hashes, sessions, and for each API key the latest requests
  (time, path, result). The journal is kept for 90 days.

## What it is not for

The program shows events, places and measurements, never people. It does not contain, and will not
accept, recognition of faces or number plates, tracking of single vehicles, aircraft or persons, or
lists of unsecured cameras. Flights are shown per airport.

## Checks

An independent review of the code on 22 December 2026 found 22 problems, and a second look at the repairs
found 16 more. `crates/api/tests/rights.rs`, `crates/core/tests/review.rs` and
`crates/storage/tests/storage.rs` repeat its attacks. The reviewer was another AI agent, not a security
company. CI checks licences and known flaws of all dependencies. What is open is in
[docs/STATUS.md](docs/STATUS.md).
