# Running a server for several people

You need a computer with Docker, 1 GB of free memory and, for HTTPS, a name that leads to it.

## With HTTPS

```bash
export ATLAS_DOMAIN=atlas.example.org ATLAS_PUBLIC_URL=https://atlas.example.org
```

```bash
docker compose -f deploy/compose.yaml -f deploy/compose.https.yaml up --build --detach
```

Caddy obtains and renews the certificate. Ports 80 and 443 have to be reachable.

## Behind your own proxy

```bash
export ATLAS_PUBLIC_URL=https://atlas.example.org
```

```bash
docker compose -f deploy/compose.yaml up --build --detach
```

The server listens on `127.0.0.1:8787`. The proxy has to pass `Host` and to add the visitor's address to
`X-Forwarded-For`; attempts to sign in are counted per address
and per name. The header is believed only if
`ATLAS_PUBLIC_URL` starts with `https://`, because then there has to be a proxy.

## The first administrator

Write the password (at least 12 characters) into a file, then:

```bash
docker compose -f deploy/compose.yaml exec -T atlas /app/atlas users add ada --role admin < password.txt
```

Delete the file afterwards. Further people are added under *Settings → People*.

| Role | May |
|---|---|
| Viewer | see maps, boards and missions |
| Analyst | also change boards, start missions, use models, export |
| Administrator | everything: sources, integrations, people, keys, settings |

If somebody guesses the password of a name from many addresses, that name can sign in only where it did before
since the last start of the server, until the attack ends.

Everybody sees only sources whose policy allows it. Private sources are for administrators.

## Keys of sources and services

They come as environment variables, or better as files:

```yaml
environment:
  ATLAS_SECRET_MYSOURCE_FILE: /run/secrets/mysource
```

## Settings

| Variable | Meaning |
|---|---|
| `ATLAS_PUBLIC_URL` | address people use; switches on accounts |
| `ATLAS_ADDR` | address to listen on, `127.0.0.1:8787` |
| `ATLAS_DATA_DIR` | folder of the installation |
| `ATLAS_OFFLINE` | `true`: never contacts the network |
| `ATLAS_LOG` | `info`, `warn`, `debug` |

## Backup and restore

```bash
docker compose -f deploy/compose.yaml exec atlas /app/atlas backup
```

It prints where the file is. Copy it to another computer. To restore, stop the server and run `atlas restore` on the same volume.
`deploy/check-image.sh` goes through all of this with a fresh image.

## A public website

`atlas publish <folder>` writes the data of sources that may be shown publicly as static files. Together
with `apps/web/dist-public` they are a complete website for any file host that supports byte ranges.
`.github/workflows/pages.yml` does it for GitHub Pages when somebody starts it by hand; nothing is
published by itself.

## Without Docker

`scripts/package-server.sh <folder>` packs the programs and the web interface into one archive.
