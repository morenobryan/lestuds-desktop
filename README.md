# lestuds

lestuds is a local, single-machine tool for capturing the things worth getting
through — articles, papers, videos, books and projects — and putting them in
order. Each item is fetched, its text extracted and stored locally, and it can
be searched, assigned to a section, and triaged into a lane. This is the M1
"spine": the domain, the SQLite store, extraction, and a command-line interface.
There is no GUI or HTTP API yet; those arrive in later milestones.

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

## Command surface

| Command | What it does |
|---|---|
| `lestuds add <url> [--title T] [--medium M] [--est N] [--section S] [--no-fetch]` | Capture a URL and drain up to four due extraction jobs unless `--no-fetch` is set. Prints `added <id>` and that item's outcome: `pending`, `retry scheduled`, `ok`, `manual`, or `failed`. A duplicate prints the existing ID and still drains due work unless `--no-fetch` is set. |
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
