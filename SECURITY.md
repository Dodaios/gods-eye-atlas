# Security and privacy

## Reporting a problem

Please use *Security → Report a vulnerability* on GitHub. Do not open a public issue for it. You will
get an answer as soon as somebody has looked at it; this is a volunteer project without a fixed time.
Only the newest version is repaired.

## What the program protects

| Threat | What stands against it |
|---|---|
| Another website talks to your local installation | Only loopback host names are answered, foreign origins are refused, `SameSite=Strict` cookies, strict content security policy |
| Another account on your computer reads your data | The files, and the folder if the program creates it, belong to you alone (0600/0700). The desktop app needs a random token |
| A stranger reaches a shared server | Accounts with Argon2id, roles, keys with scopes and sources, limits per minute. Without a sign-in only the version and the description of the interface can be read |
| Somebody with little access learns more in a roundabout way | Every derived card, mission, export, journal entry and answer follows the policy of the sources behind it |
| A source or a file is hostile | Declared hosts only, no redirects elsewhere, never the addresses that hand out cloud credentials, size and time limits, parsed as data, shown as text. A data catalogue cannot point into your own network. An administrator may connect a source in your own network on purpose |
| A text tries to give orders to a model | Tools can only read, with the rights of the person asking. Text from outside is marked as such, and no tool can write, open an address or run code |
| Costs arise by themselves | External models are off. One that costs money needs a second switch. Missions refuse models that cost money and cannot raise their own limits |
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
- By itself the program contacts only the hosts of the sources that are switched on, and for the places you look at
  `tiles.openfreemap.org` (streets) and, if you choose the satellite picture, `gibs.earthdata.nasa.gov`; both can be
  switched off under *Settings*. The provider of a street map can tell from the pieces asked for which place you look at. When you ask for it, also
  the address in a preview, a data catalogue, the reference search and external models. They all see your IP
  address and a neutral client name. `--offline` prevents all contact with other computers;
  `tests/offline.sh` proves it.
- The browser contacts only your installation. Fonts, map and pictures come from there.
- A shared server stores names, password hashes, sessions, and for each API key the latest requests
  (time, path, result). The journal is kept for 90 days.

## What it is not for

The program shows events, places and measurements, never people. It does not contain, and will not
accept, recognition of faces or number plates, tracking of single vehicles, aircraft or persons, or
lists of unsecured cameras.

**Aircraft** are on the map as what flies, not who:

- Airliners carry their flight number. All others are called "Aircraft". Registration, radio address and
  transponder code never leave the connector.
- Military aircraft, and those whose owners asked an authority not to be shown, are left out where the provider
  marks them. The worldwide source marks none, so nothing has a name there.
- The latest position is held in memory only. There is no trail, no history, no search, no card on a board and no
  export. No tool, no model and no program with a key can read it; it is there for people who look at the map. The
  number behind a mark changes every hour and is another one in each source.

**Cameras** are those that road authorities publish themselves:

- A picture is fetched when somebody opens a camera, passed on, and forgotten after 15 seconds. It is written to
  no disk, and nothing but people looks at it.
- Their addresses go to no model, no export and not onto the public website.

## Checks

An independent review of the code on 22 December 2026 found 22 problems. Further rounds looked at the
repairs and at new code and found 16, 9 and 1 more; the fifth found none of high or medium severity. `crates/api/tests/rights.rs`, `crates/core/tests/review.rs` and
`crates/storage/tests/storage.rs` repeat its attacks. When aircraft, cameras and streets were added, another review on 23 December 2026 found 10
problems, one of them of high severity (data of large networks could have been lost after a day). All are repaired, and
`crates/core/tests/near.rs` repeats them; this repair was not reviewed again. The reviewer was another AI agent, not a security
company. CI checks licences and known flaws of all dependencies. What is open is in
[docs/STATUS.md](docs/STATUS.md).
