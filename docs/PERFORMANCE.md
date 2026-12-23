# Performance and costs

Measured on 22 December 2026 on one virtual machine: 4 cores of an x86 server processor, 16 GB memory, no
graphics card, Ubuntu 24.04, Rust 1.97 release build, Chromium 159. Compare the numbers only with runs on the
same machine. Repeat them with

```bash
cargo build --release -p atlas -p atlas-lab && cargo run --release -p atlas-lab --bin atlas-bench
```

## The server

Invented earthquakes, 200 requests for each kind of question, one after another. Times are the slowest of three
runs.

| | 1,000 | 10,000 | 100,000 | 1,000,000 |
|---|---|---|---|---|
| Stored per second | 33,600 | 25,200 | 18,900 | 5,500 |
| Database | 1 MB | 17 MB | 127 MB | 1.1 GB |
| Start until the first answer | 86 ms | 98 ms | 150 ms | 1.8 s |
| Text search, p95 | 0.9 ms | 1.9 ms | **9.7 ms** | 96 ms |
| Area and time, p95 | 0.7 ms | 1.3 ms | 4.7 ms | 7.0 ms |
| Next page of a list, p95 | 2.4 ms | 2.8 ms | 2.7 ms | 2.5 ms |
| Whole world for the map, p95 | 13 ms | 39 ms | 140 ms | 58 ms |
| One region for the map, p95 | 1.0 ms | 3.0 ms | 25 ms | 8.4 ms |
| Memory | 90 MB | 108 MB | 183 MB | 369 MB |

These runs had the machine to themselves. The final program was measured again while other builds kept all
cores busy: it was up to twice as slow, with 18 ms for the text search at 100,000 records, and used up to 320 MB
of memory there.

The goal for text search was 200 ms at 100,000 records. The world is faster with a million records because
the invented ones reach further back than the window of the layer.

What made the difference: the position of a record is stored in its row and part of the index, and the number
of records per source is counted while writing. Before that the world took 415 ms and the next page 65 ms with
100,000 records.

### Many people at once

A copy of a real installation (4,300 records), asked without a pause for the list of sources, the earthquake
layer, a list and a text search. The test program ran on the same four cores, and so did other work.

| People asking without a pause | Answers per second | p50 | p95 | Errors |
|---|---|---|---|---|
| 1 | 333 | 2 ms | 8 ms | 0 |
| 10 | 1,230 | 7 ms | 19 ms | 0 |
| 50 | 1,220 | 37 ms | 80 ms | 0 |
| 200 | 1,170 | 154 ms | 334 ms | 0 |

The server used at most 330 MB of memory.

## The map in the browser

| | Result |
|---|---|
| Page with 100,000 events until the map can be used | 1.3 s (goal: 3 s) |
| JavaScript memory with 100,000 events | 29 MB |
| JavaScript memory after 1, 4 and 8 rounds through all nine pages, real data | 13.4, 15.0, 15.3 MB |
| Time per picture while moving, whole world / one region | 50 ms / 33 ms, **drawn by the processor** |
| With all 22 layers and real data, 23 December: until the map can be used | 2.1 s |
| the same: whole world / country / street, time per picture while moving | 75 ms / 64 ms / 98 ms, **drawn by the processor** |
| 60 pictures per second on a real graphics card | not measured, there was none |

Layers with more than 5,000 entries arrive as totals per cell. Layers with nothing to draw are switched off in the map;
without that a picture took 142 ms instead of 75. A new entry reloads its own layer only.

## What it downloads

With all sources that are on at first, about 50 MB an hour (4.4 MB in five minutes on a fresh installation, extrapolated). Most
of it are fires, air quality, and in the first two hours the shapes of warning zones in the United States. On
a connection that is paid by volume, switch these three off under *Data sources*. Streets add a few MB for each
new place.

## Models

`qwen3:4b-instruct` through Ollama on the 4 cores, without a graphics card: a question with two tool calls took
three to four minutes. With a graphics card it will be much faster; that was not
measured. The interface stays usable meanwhile.

## What it costs

**Nothing has to be paid for.** All sources, all libraries and the models are free, and the desktop app needs no
server. What can cost money, if you want it:

| | Order of magnitude (prices looked up in December 2026) |
|---|---|
| Computer, electricity, internet access | what you have |
| Name on the internet | 15 to 30 USD a year |
| Server for a group | about 6 to 9 EUR a month for 2 to 4 cores and 4 to 8 GB |
| Certificates so that Windows and macOS do not warn | Apple 99 USD a year; Windows differs by provider. The app also works without |
| External language models | by use. Switched off, needs two consents, and missions never use one that costs money |

### A public website

It consists of files. A first visit moves 0.8 MB, a later one 0.1 MB when the data has changed; whoever looks
closely at the whole Earth loads up to 8 MB of map once. Counted generously with 10 MB per person and month:

| People a month | Traffic | GitHub Pages (soft limit 100 GB a month) |
|---|---|---|
| 10 | 0.1 GB | free |
| 100 | 1 GB | free |
| 200 | 2 GB | free |
| 1,000 | 10 GB | free |
| 10,000 | 100 GB | at the limit; use another file host or split the map off |

The number of visitors makes no difference to the providers: one refresh serves everybody. The workflow that
publishes runs only when somebody starts it. Several runs a day stay free for a public repository.

### A shared server

Somebody who has the map open asks the server about ten times a minute; that is an estimate from the intervals
in the program. With the measurement above:

| Accounts | Active at once (assumed: one in ten) | Requests per second | Server |
|---|---|---|---|
| 10 | 1 | under 1 | any computer that stays on |
| 100 | 10 | 2 | 2 cores, 4 GB |
| 200 | 20 | 3 | 2 cores, 4 GB |
| 1,000 | 100 | 17 | 2 to 4 cores, 4 GB |
| 10,000 | 1,000 | 170 | 4 cores, 8 GB; calculated, never tried with real people |

The first limit is the memory for one's own models: one person at a time can ask a model on a computer without a
graphics card. The second one is SQLite: a single program writes. For more than one organisation, run more than
one installation.
