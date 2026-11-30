# lestuds

lestuds is a local, single-machine tool for capturing the things worth getting
through — articles, papers, videos, books and projects — and putting them in
order. Each item is fetched, its text extracted and stored locally, and it can
be searched, assigned to a section, and triaged into a lane. M1 built the
"spine": the domain, the SQLite store, extraction, and a command-line interface.
The first M2 slice adds a native macOS desktop study loop over the same data.

## M2 desktop scope

This slice covers one complete article session: capture a URL, extract it in the
background, triage it from the inbox, pick it on the moment-aware bench, read it
offline, save progress and finish it. Section focus controls, full lane
management and reordering, batch triage, the search palette, richer reader
settings, and the book/video/paper/project desktop interfaces belong to M2's
second slice. The API, extension and AI commands remain out of scope.


## Build and install

Install Rust with [rustup](https://rustup.rs/), then run these commands from
the repository root:

```console
$ cargo build --release --locked -p lestuds-cli
$ ./target/release/lestuds --help
$ cargo install --locked --path crates/lestuds-cli
```

`cargo install` puts `lestuds` in Cargo's bin directory (typically
`~/.cargo/bin`). Add it to your `PATH` if the shell cannot find `lestuds`.

## Desktop app (macOS)

The desktop app is a separate binary in the same workspace. It shares the CLI's
`LESTUDS_HOME` and SQLite database, so capturing from either surface shows up on
the other.

```console
$ cargo run --locked -p lestuds-desktop
```

To try it against an isolated database, point it at a temporary directory:

```console
$ LESTUDS_HOME="$(mktemp -d)" cargo run --locked -p lestuds-desktop
```

The window opens on the bench. Use:

| Control | Action |
|---|---|
| `1` / `2` / `3` / `4`, or the time buttons | 5, 15, 30 or 60+ minutes |
| `d` / `p` / `b` | Desk, Phone or Bed |
| `j` / `k`, `↓` / `↑` | Move the selection |
| `Enter` | Open the selected article in the offline reader (bench only) |
| `x` | Mark the selected item done and select its successor |
| `s` | Snooze the selected item for a day |
| `/` | Cycle the section filter through all lanes and each lane |
| `i` | Show the inbox |
| `u` | Focus the inline **Add URL** field |
| `Esc` | Return to the bench, or close the reader |

Press `u` or click the **Add URL** field to type a URL; basic characters, backspace,
`Cmd+V` paste (appended at the end), `Enter` to capture and `Esc` to cancel are
supported. There is no IME composition, text selection, or cursor movement in this
field. Capture runs extraction on a background executor and never blocks the render
loop. **Extract** re-arms failed/dead inbox extraction and runs
pending/retry jobs; **Refresh** re-reads the shared database. CLI captures made
while the window is open need **Refresh** (or a moment change) before they appear.

Opening an article uses only stored HTML/text, so it works with no network. While
the reader is open, scroll progress is written 500 ms after the last scroll event;
the newest value is also flushed when the reader closes or the window closes. On
reopen it restores the persisted fraction with a best-effort scroll offset computed
from the laid-out document height; it is not pixel-accurate, and the persisted
fraction is authoritative.

The native app is macOS-only. The controller, service and tests build on other
platforms, but the GPUI window does not.


## Command surface

| Command | What it does |
|---|---|
| `lestuds add <url> [--title T] [--medium M] [--est N] [--section S] [--no-fetch]` | Capture a URL. Direct mode drains up to four due extraction jobs; HTTP mode polls the running worker for up to 15 s. `--no-fetch` queues the capture without waiting for extraction, but the job may still run later in either mode. Prints `added <id>` and the item's outcome: `pending`, `retry scheduled`, `ok`, `manual`, or `failed`. A duplicate prints the existing ID and, unless `--no-fetch`, re-arms and drains/polls its extraction. |
| `lestuds list [--state inbox\|queued\|reading\|done\|archived] [--section NAME] [--limit N]` | Show items newest first, one aligned row per item. |
| `lestuds search <query> [--limit N]` | Full-text search over titles and extracted bodies, with a highlighted snippet. |
| `lestuds triage <id> --section NAME [--est N]` | Move an inbox item to the end of a section queue. Accepts the full UUID or an unambiguous prefix, such as the one printed by `list`. |

```console
$ lestuds add https://example.com/post
added 550e8400-e29b-41d4-a716-446655440000 ok

$ lestuds search "shape of the moment"
550e8400  The Bench Ranks
  The bench ranks by the [shape] of the [moment], not by the size …

$ lestuds list --state inbox
550e8400  inbox     —                 1m  The Bench Ranks

$ lestuds triage 550e8400 --section "AI fundamentals" --est 9
triaged 550e8400-e29b-41d4-a716-446655440000 -> AI fundamentals (est 9m)
```

Items are captured into the inbox unless a `--section` is named; `triage` moves
an inbox item into a lane.

## Data location

The data directory is `~/Library/Application Support/lestuds/` by default and
holds the SQLite database `lestuds.db` (with WAL sidecar files). Set the
`LESTUDS_HOME` environment variable to point the CLI at a different directory.

## Quality gate

The milestone bar is `just gate`, which runs formatting, clippy, the full test
suite, `cargo deny`, the end-to-end acceptance test, core coverage (≥ 90% lines
for `lestuds-core`), and `cargo machete`:

```console
$ just gate
```

`just check` runs the shorter, per-change gate (formatting, clippy, tests,
deny) without coverage or the acceptance test.
