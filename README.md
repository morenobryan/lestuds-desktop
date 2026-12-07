# lestuds

lestuds is a local, single-machine tool for capturing the things worth getting
through — articles, papers, videos, books, projects and courses — and putting them in
order. Each item is fetched, its text extracted and stored locally, and it can
be searched, assigned to a section, and triaged into a lane. M1 built the
"spine": the domain, the SQLite store, extraction, and a command-line interface.
The first M2 slice adds a native macOS desktop study loop over the same data.

## M2 desktop scope

M2 covers a complete study loop: capture a URL, extract it in the background,
triage it from the inbox, pick it on the moment-aware bench, read it offline,
save progress and finish it. M6 adds the richer desktop UI on top: lane focus,
reordering, batch triage, the search palette, reader typography and detail
screens for videos, papers, books, projects and courses. M3 adds the local API and the
Chrome extension. M4 adds configured refresh/audit commands, the review queue
and the MCP server.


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

The desktop app is a native SwiftUI app (`apps/macos`, macOS 26 or later, Xcode 26
toolchain) over the Rust core. It shares the CLI's `LESTUDS_HOME` and SQLite database,
so capturing from either surface shows up on the other.

```console
$ just swift        # build lestuds-ffi, then swift build and swift test
$ LESTUDS_HOME="$(mktemp -d)" just app
```

`just app` runs the app from source; `just bundle` builds `Lestuds.app` (see
the bundle section below). `LESTUDS_HOME` points it at an isolated database.

The window opens on the bench. Use:

| Control | Action |
|---|---|
| `1` / `2` / `3` / `4`, or the time buttons | 5, 15, 30 or 60+ minutes |
| `d` / `p` / `b` | Desk, Phone or Bed |
| `j` / `k`, `↓` / `↑` | Move the selection |
| `Enter` | Open the selected item: articles in the offline reader, other media on their detail screen (bench only) |
| `x` | Mark the selected item done and select its successor |
| `f` | Focus the selected item's lane; press again to clear it (bench only) |
| `Shift+J` / `Shift+K` | Move the selected queued item down or up within its lane (bench only) |
| `s` | Snooze the selected item for a day |
| `/` | Cycle the section filter through all lanes and each lane |
| `i` | Show the inbox |
| `u` | Focus the inline **Add URL** field |
| `Cmd+K` | Open or close the search palette |
| `Esc` | Return to the bench, or close the reader |

Press `u` or click the **Add URL** field to type a URL; basic characters, backspace,
`Cmd+V` paste (appended at the end), `Enter` to capture and `Esc` to cancel are
supported. There is no IME composition, text selection, or cursor movement in this
field. Capture runs extraction on a background executor and never blocks the render
loop. **Extract** re-arms failed/dead inbox extraction and runs
pending/retry jobs; **Refresh** re-reads the shared database. CLI captures made
while the window is open need **Refresh** (or a moment change) before they appear.

The search palette (`Cmd+K`) searches local titles and stored text; plain letters
type into the query. `Enter` opens the selected result (articles in the reader,
other media on their detail screen), `Cmd/Ctrl+T` triages the selected inbox row through
the lane picker, `Cmd/Ctrl+X` marks it done, and `Esc` closes the palette and restores
the screen it was opened over. The palette shows whether it is blank, searching, out
of matches or showing results, and repeats notices and errors inside the card.

### Focus, reorder and batch triage

`f` makes the selected item's lane the focus lane, whose items rank first on the
bench; pressing it again clears the focus. Settings has a **Section focus** card
with the same star control per lane. Exactly one lane can be the focus.

`Shift+J` / `Shift+K` move the selected queued item down or up within its lane.
Only the moved item is written: it takes a fractional priority between its new
neighbours, so the other items keep theirs. Items you are already reading are pinned at
the top and cannot be reordered, and a move never crosses the boundary between
items with a known and an unknown estimate. At a lane edge or boundary you get a
notice instead of an error.

In the inbox, `Space` toggles the selected row into a multi-selection and `t`
opens the lane picker (`j` / `k` choose, `Enter` confirms, `Esc` cancels). The
whole batch is triaged into the chosen lane in one transaction, so an invalid
item stops the batch and nothing is written.

### Detail screens and reader typography

Videos, papers, books, projects and courses open on a detail screen rather than the
reader. Its keys are:

| Key | Action |
|---|---|
| `o` | Open the item's URL in the system browser (when it has one) |
| `w` | Mark a video or paper watched/read (video and paper only) |
| `h` | Edit the position hint, for example `12:30` or `§3` (video and paper only) |
| `g` | Edit a book's current page; `Tab` switches between the page and total-pages fields (book only) |
| `n` | Edit notes; a blank note clears them (project and course) |
| `x` | Mark the item done and return to the bench |
| `Esc` | Back to the bench (or cancel the field being edited) |

While a field is being edited it owns the keyboard, so `x` types an `x`. `Enter`
saves; `Esc` discards. In a book's page editor `Tab` moves between the page and
total-pages fields keeping what you typed, and `Enter` saves both together, so a
book with no total yet can be set to, say, 50 of 200 entirely from the keyboard.
Writes run in the background.

Settings → **Reader** sets the text size (S / M / L) and line width (Narrow /
Medium / Wide); both apply immediately and persist across items and restarts. In
the reader, `-` / `+` step the size and `[` / `]` step the line width.

Opening an article uses only stored HTML/text, so it works with no network. While
the reader is open, scroll progress is written 500 ms after the last scroll event;
the newest value is also flushed when the reader closes or the window closes. On
reopen it restores the persisted fraction with a best-effort scroll offset computed
from the laid-out document height; it is not pixel-accurate, and the persisted
fraction is authoritative.

The **Review** screen lists pending refresh proposals and audit verdicts. Rows
show the proposal or audited-item URL, plus a replacement URL for a `replace`
verdict, with an **Open** button that hands the link to the system browser; the
desktop never fetches it on the render thread.

**Settings → Backup** shows the newest verified backup, the retention limit (14)
and **Back up now**. Opening Settings only reloads the backup list, so a
`lestuds backup` taken while the app was elsewhere appears immediately; it never
starts a backup itself. The daily check runs once per local day in the background
on app start and on a cheap once-a-minute timer while the app keeps running, so
an app that never quits still backs up after midnight. The timer is the only
daily path, and its `running` guard means it cannot overlap a manual backup or a
Settings reload. None of this blocks the window; a failed backup is shown in the
card and the rest of the app keeps working. A date-only name shows only its date;
a same-day manual backup shows the real `HH:MM:SS`.

The native app is macOS-only. The controller, service and tests build on other
platforms, but the SwiftUI app does not.


### Calendar awareness (M7)

Off by default. Open **Settings → Calendar** and turn on "Use calendar free/busy to
suggest the moment". The first time, macOS asks whether lestuds may read your
calendars. When allowed, the bench's time ("how many minutes do I have?") starts at
the time until your next busy block, rounded down to the largest bench option that
fits (5, 15, 30 or 60+), and the bench shows e.g. `15 min · from calendar`.

- **What is read:** only whether you are busy, as start and end times for the next two
  hours. All-day events, events marked free, and events you declined are ignored.
  Titles, locations and notes are never read, shown, logged or stored. Attendee status
  is checked in memory only to skip events you declined; nothing from attendees is ever
  output, logged or stored. Nothing leaves your Mac. EventKit already merges any Google or Outlook calendars you
  have added to macOS, so no account access is needed.
- **When it runs:** at startup, when the window becomes active (at most once a
  minute), and on **Refresh**. If you pick a time yourself (`1`-`4` or the time
  buttons) your choice wins for the rest of the session; turning the setting off and
  on again clears that.
- **If you are busy right now, there is less than five minutes free, access is denied,
  or the helper is slow or missing,** the moment is left alone and nothing is shown
  except the status line in Settings.
- **How it works:** EventKit lives in a small Swift helper, `lestuds-calendar-helper`,
  that `cargo build` compiles with `swiftc` into the build output. The Rust side runs
  it with a two-second timeout. Without `swiftc` the build still succeeds and the
  setting reports the helper as unavailable. Set `LESTUDS_CALENDAR_HELPER` to use a
  different helper executable (tests do).
- **Permission prompt:** macOS attributes it to the app that launched lestuds. Under
  `cargo run` that is your terminal, so grant (or later revoke) access to the
  terminal in System Settings › Privacy & Security › Calendars. The packaged apps
  (below) own the permission themselves: macOS asks on behalf of **Lestuds** (or
  **Lestuds Dev**), and the access shows under that name in Privacy & Security.

### Bundled fonts

The desktop app bundles Newsreader (titles and the reader) and Instrument Sans (interface), both under the SIL Open Font License 1.1. The files live in `apps/macos/Sources/LestudsKit/Resources/Fonts/` with each family's licence text (`OFL-Newsreader.txt`, `OFL-InstrumentSans.txt`) and are registered by the app at startup. They were taken from the variable fonts in the official Google Fonts repository (`github.com/google/fonts`, `ofl/newsreader` and `ofl/instrumentsans`) and cut into static instances (Newsreader 400/500/600 plus italic 400/500 at optical size 16; Instrument Sans 400/500/600/700 at width 100) with fontTools `instancer`. Neither licence declares a Reserved Font Name. `cargo deny` covers Cargo crates only; these files are not Cargo dependencies.

### The Reading Room (M8)

The desktop interface is the Reading Room: a calm, reader-first layout set in the
Harbor theme (pale harbor blues with a deep-water ink, amber accents and quiet
status colours). Appearance follows the system: Harbor has a light and a dark
palette and switches live when macOS changes between them, with no setting to
manage. Titles and the reader use Newsreader and the interface uses Instrument Sans
(see Bundled fonts above for the files and their SIL OFL 1.1 licences).

### App icon

The icon is the Three-Quarter Desk: a green banker's lamp over a stack of books on
a pale Harbor tint. The stable app uses that icon; the dev app shares it on a
graphite ground with a striped tape band so the two are easy to tell apart in the
Dock. The dark and tinted appearances come from the `.icon` packages and follow the system automatically when `actool` is present; without it the bundle falls back to the single `.icns` (and macOS 26+ draws its legacy plate behind it). Sources live in
`crates/lestuds-desktop/assets/icon/` as 1024 SVGs (`lestuds-stable.svg`,
`lestuds-dev.svg`, `-dark`, `-tinted`) with committed 1024 PNG renders.
`scripts/render-icons.sh` re-renders the PNGs with macOS Quick Look, and
`scripts/bundle.sh` builds `AppIcon.icns` from the stable or dev PNG and, when `actool` is available, `Assets.car` from `Lestuds.icon` or `LestudsDev.icon` (regenerated by `scripts/make-icon-layers.py`).

### Packaged apps and channels (M8)

Two separate apps, each with its own bundle ID, data and API port, so they run side
by side:

| | Stable | Dev |
|---|---|---|
| App | `Lestuds.app` | `Lestuds Dev.app` |
| Bundle ID | `dev.lestuds.Lestuds` | `dev.lestuds.Lestuds.dev` |
| Data | `~/Library/Application Support/lestuds` | `~/Library/Application Support/lestuds-dev` |
| Default API port | 8765 | 8766 |

The channel is fixed at build time by `LESTUDS_CHANNEL=dev|stable` (default `stable`);
`LESTUDS_HOME` still overrides the data directory. `scripts/bundle.sh` builds
`lestuds-ffi`, then the SwiftUI package in release mode, and assembles the `.app`
(executable `Lestuds`, the `lestuds-calendar-helper`, the font resource bundle, icons),
ad-hoc signed; its validation block checks the plist, the layout and `--check-fonts`.

```sh
just bundle        # build target/bundle/stable/Lestuds.app
just bundle-dev    # build target/bundle/dev/Lestuds Dev.app
just install       # build and install Lestuds.app into ~/Applications
just install-dev   # build and install Lestuds Dev.app into ~/Applications
```

To update, quit the app and run the same `just install` again; it replaces the bundle.
Bundles use only the Rust toolchain and macOS tools (`swift`, `sips`, `iconutil`,
`plutil`, `codesign`, `ditto`) plus, optionally, Xcode's `xcrun actool`, which compiles the
Icon Composer `.icon` package into `Assets.car` and sets `CFBundleIconName`. Without
Xcode, `bundle.sh` warns and ships only the `AppIcon.icns` fallback. They are ad-hoc signed, not notarized, so the first launch of a
copy that was downloaded needs right-click > Open. Each bundle ships the calendar helper in
`Contents/MacOS`, and `bundle.sh` validates `Info.plist` with `plutil -lint`.

## Chrome extension (M3)

The extension saves the page you are looking at into the same local library. It
uses only the loopback API, never syncs over the network, and never extracts or
stores article text; it sends the canonical URL, title, byline/site and a video
duration when the page provides one.

Install it unpacked:

1. Open `chrome://extensions`, enable **Developer mode**, choose **Load
   unpacked**, and select the repository's `extension/` directory.
2. Pin **lestuds** to the toolbar.

Pair and save:

1. Open the desktop app (`Lestuds.app`, or `LESTUDS_HOME=<dir> just app` from a
   checkout) so its local API and approval prompt are running. Pairing is only
   available while the app is open; headless `lestuds serve` serves existing
   clients but cannot approve a new one.
2. Click the lestuds toolbar button, leave the port at `8765` unless you changed
   it in the app's Settings, and choose **Connect**.
3. Approve the exact `chrome-extension://…` origin in the app prompt within two
   minutes. Chrome closes the popup when you switch to the app; that is fine. The
   extension keeps waiting in the background and counts down on its toolbar icon,
   which turns into ✓ once the approval arrives.
4. On a page, use **Save page**, pick a section in the dropdown to file
   directly, or press `Cmd+Shift+L` on macOS (`Ctrl+Shift+L` elsewhere) without
   opening the popup. Right-click a link and choose **Save link to lestuds** to
   save the link target.
5. A duplicate keeps the existing item and shows its id; lestuds has no deep link
   yet, so use that id to find the item in the app. The shortcut reports
   success/failure with the toolbar badge.

The port note: the API always binds `127.0.0.1` (never a LAN interface). The
manifest grants host access to `http://127.0.0.1/*` and `http://localhost/*` so a
non-default port still works; the paired `api_url` stores the actual port. If the
port changes, pair again.

Rotating or revoking access: **Settings → Connection** can rotate the token or
remove a paired origin. While the app is serving the API, rotation takes effect on
the next request, so every client, including the extension, immediately gets
`403` with the old token and must be given the new one (re-pair from the
extension; the CLI reads the token file). Removing the Chrome origin likewise
revokes it for the running app.

When the app is **not** serving, Rotate and Remove origin are process-only edits:
they update `config.json` (and this process's in-memory copy), but a separate
`lestuds serve` keeps its own live token and origin list until it restarts. M3
has no OS lockfile and assumes one process writes `config.json`; see
**Single-process configuration** below. The extension stores the token and
`api_url` only in `chrome.storage.local`; a rejected token clears them and the
popup shows **Re-pair**.

### Headless server

`lestuds serve` runs the same loopback API and extraction worker without the
window:

```console
$ lestuds serve
lestuds serve listening on http://127.0.0.1:8765 (token in the data directory)
pairing is unavailable in serve mode; start the lestuds app to pair an extension
```

It serves clients that already have the token (the CLI and a previously paired
extension) and extracts captures in the background. It cannot approve a new
pairing request, so start the desktop app first if the extension is not paired
yet. A second process on the same port fails with a clear bind error; it never
attaches to the first server. Stop it with `Ctrl-C` (SIGINT) or SIGTERM.

`--port` is a one-shot bind override, but CLI commands choose the API from
`config.json`. `lestuds serve --port N` therefore persists the effective port (and
prints a note), so later `add`/`list`/`search`/`triage` calls reach the listener.

### Section commands (M4)

Each section can name a refresh command and an audit command as direct argv
arrays in `config.json`. They are keyed by the section id; an empty array means
"not configured".

```json
"section_commands": {
  "550e8400-e29b-41d4-a716-446655440000": {
    "refresh": ["/usr/local/bin/research", "--section", "AI fundamentals"],
    "audit": []
  }
}
```

`POST /api/v1/sections/{id}/refresh`, `POST /api/v1/sections/{id}/audit` and
`POST /api/v1/runs` (`{"kind","section_id"}`) start the configured argv and
return `202` with the running run. A missing command returns
`409 no_command`; a second running run for the same section and kind returns
`409 already_running`. Commands never pass through a shell, so metacharacters
are ordinary argument text. A bare executable name is resolved through the API
process's `PATH`; an executable that contains a path separator must be absolute,
so `./script` is rejected with `409 invalid_command`. The child environment is
cleared — the API process's own environment is not inherited — and contains only
these values:

- `LESTUDS_API_URL` — the live loopback API base URL
- `LESTUDS_TOKEN` — the live bearer token
- `LESTUDS_RUN_ID` — the created run's id
- `LESTUDS_SECTION` — the section display name
- `LESTUDS_SECTION_KIND` — `evergreen` or `fast-moving`

`lestuds suggest NAME` and `lestuds audit NAME` are the CLI over that contract.
They require the API to be running (`lestuds` or `lestuds serve`); if it is
unreachable they exit 1 with `start lestuds or lestuds serve` and never execute
the configured command locally. An unknown section lists the available names; a
`409 no_command` or `409 already_running` prints the API message and exits 1.
The trigger is followed by `GET /api/v1/runs/{id}` every 250 ms with a 300 s
deadline. A finished run exits 0 and prints its proposal count; a failed run
prints the same line, writes its `log_excerpt` tail to stderr, and exits 1.

`POST /api/v1/suggestions` without a `run_id` opens and immediately finishes an
ad-hoc refresh run in the same request. A concurrent `POST /runs` or section
trigger for the same section and kind can therefore observe `409
already_running` for the duration of that request.

Review load is bounded in the store. A run records at most 10 suggestions or 50
verdicts, and a section accumulates at most 30 pending suggestions and 50 pending
verdicts across runs. An audit cannot queue the same item and proposed action
twice while the first is pending; a batch that exceeds a cap or repeats a pending
finding is rejected whole before any row is written.

A minimal refresh fixture reads the documented environment and posts a batch:

```python
import json, os, urllib.request

run = os.environ["LESTUDS_RUN_ID"]
request = urllib.request.Request(
    os.environ["LESTUDS_API_URL"] + "/api/v1/suggestions",
    data=json.dumps({"run_id": run, "items": [{
        "url": "https://example.com/new",
        "title": "A new proposal",
        "medium": "article",
        "rationale": "Why this is worth reading.",
    }]}).encode(),
    headers={"Authorization": "Bearer " + os.environ["LESTUDS_TOKEN"],
             "Content-Type": "application/json"},
    method="POST",
)
with urllib.request.urlopen(request) as response:
    assert response.status == 201
```

Configure it with the absolute interpreter path (section commands run with a
cleared environment, so a bare `python3` shim may not work) and run
`lestuds suggest "AI fundamentals"`.

Stdout and stderr are retained as a bounded 8 KiB tail in `log_excerpt`. A
command has 120 seconds, after which the directly spawned process is killed and
the run is marked failed; descendants it started are not guaranteed to be
terminated. On exit the run records `finished` or `failed` and the number of
suggestions or verdicts the command posted for that run. The database assumes
one active host. The canonical host is the process that successfully binds the
configured port: the desktop app, or `lestuds serve` when the bound port equals
the port from `config.json` (including `--port <configured-port>`). A canonical
start is exclusive: it abandons live command runs hosted by a secondary process
by marking their rows `failed` with the log `interrupted`. It does not terminate
the child process, which keeps running. Do not run a secondary host while the
canonical host starts.

A secondary host (`lestuds serve --port <other-port>`) only reconciles runs older
than the command timeout plus a 180 s safety margin, leaving a fresh run that the
canonical host may still be executing. `--port 0` is always a secondary host: the
bound ephemeral port cannot equal the configured port, so it cannot auto-recover
fresh orphaned runs after a crash. The same caveat applies if you hand-edit
`config.port` to `0` for the desktop app: it binds an ephemeral port and is
secondary. Use a concrete configured port when the desktop must be canonical.
A relative executable path such as `./script` is rejected; bare names and
absolute paths are allowed.

### MCP server (M4)

`lestuds-mcp` exposes the same freshness contract to MCP clients over
line-delimited JSON-RPC 2.0 on stdio. It is a thin proxy to the loopback API:
start `lestuds` or `lestuds serve` first. The server reads `config.json` and the
bearer token from the lestuds data directory, so the client only needs
`LESTUDS_HOME` when it is not the platform default. Stdout carries protocol
responses only; diagnostics go to stderr.

```console
$ cargo build --release --locked -p lestuds-mcp
# the binary is at target/release/lestuds-mcp; to put it on PATH instead:
$ cargo install --locked --path crates/lestuds-mcp
```

A Claude Desktop-style client configuration (use the build path shown above, or
`~/.cargo/bin/lestuds-mcp` after `cargo install`):

```json
{
  "mcpServers": {
    "lestuds": {
      "command": "/Users/you/Developer/lestuds/target/release/lestuds-mcp",
      "env": {
        "LESTUDS_HOME": "/Users/you/Library/Application Support/lestuds"
      }
    }
  }
}
```

The default tools are read/propose only:

| Tool | API call |
|---|---|
| `list_sections` | `GET /api/v1/sections` |
| `search_items` | `GET /api/v1/items?q=…` |
| `get_item_content` | `GET /api/v1/items/{id}/content` |
| `add_item` | `POST /api/v1/items` |
| `submit_suggestions` | `POST /api/v1/suggestions` |
| `submit_audit` | `POST /api/v1/audits` |
| `list_review_queue` | `GET /api/v1/reviews` |

Accepting or dismissing review decisions is opt-in. Set
`"allow_review_actions": true` in `config.json` and restart the MCP server to add
`accept_suggestion`, `accept_verdict` (with `confirm` for a delete) and
`dismiss_verdict`. The flag defaults to `false`, so an agent cannot apply a
review decision unless the owner enables it. `confirm` is supplied by the agent
calling the tool, not by a human prompt in the MCP server: only enable
`allow_review_actions` for an agent you trust with deletion. Tool arguments are
validated before the request; API failures come back as MCP tool errors with the
HTTP status and stable API code.

### Single-process configuration

M3 has **one writer** for `config.json` and the token file: no OS lockfile is
taken. Run either the desktop app or `lestuds serve`, not both as independent
config editors. The CLI prefers HTTP and only writes the config directly when no
API answers; when a server is reachable, it uses the server's settings. If the app
is not serving, rotating the token or removing an origin updates the file but a
separate `lestuds serve` keeps its old live token/origins until restarted. The
settings screen states this whenever the app is not serving.

### M3 limits

- The API is loopback-only plain HTTP on one machine. There is no HTTPS, OAuth,
  per-client token, phone reader, sync or remote access in M3.
- Pairing lives only while the desktop app is running: requests are in memory,
  expire after 120 seconds, and are rate-limited per extension origin. `serve`
  answers `503 pairing_unavailable`.
- The extension is Chrome MV3 only, saves metadata rather than article text,
  and stores its token in `chrome.storage.local` (never sync).
- Duplicates keep one row; the extension has no deep link yet, so it shows the
  existing item id instead of opening it. The desktop review rows do open the
  proposal, audited-item and replacement URLs in the system browser.
- Runs, suggestions, verdicts, reviews, MCP and the M4 AI surfaces are covered by
  M4; they are not part of M3.

### M4 limits (accepted)

- A command that exceeds its 120 s timeout has the directly spawned process
  killed, but descendants it started are not guaranteed to be terminated. The
  run is still marked `failed` and the child cannot report new proposals after
  the run leaves `running`.
- Configuration remains single-writer: run either the desktop app or `lestuds
  serve` as the config editor, not both. The API has no OS lockfile, so a second
  process can overwrite `config.json` or keep an older in-memory token/origin
  list until it restarts. Use one canonical host.


### Backups (M5)

Backups are verified SQLite copies, not raw file copies: `VACUUM INTO` runs
through a temporary file in the same directory, the copy is opened and its
`PRAGMA user_version` checked against the live store, then it is published with a
hard link and the directory is synced. A failed backup leaves no partial
destination; a same-day manual backup gets an `-HHMMSS` suffix instead of
overwriting the date-only backup, and further copies in the same second use a
bounded `-HHMMSS-N` suffix so two simultaneous manual backups both succeed.

Publishing relies on hard links. Local APFS/ext4-style filesystems support them;
some exFAT volumes and network shares do not. A genuine `ENOTSUP`/`EOPNOTSUPP`
failure surfaces as `StoreError::HardLinksUnsupported`, whose message includes
the OS error and says `filesystem does not support hard links (<os error>);
choose a local APFS/ext4 data directory`, rather than falling back to an
overwriting rename. A plain `EPERM`/`EACCES` is reported as an ordinary I/O
error. If the directory sync fails after publishing, the just-published file is
unlinked before the error is returned, so a reported success always has a synced
directory entry. If pruning fails after a successful backup, the backup is kept,
the path is still printed, and the prune problem is a warning (exit 0) that also
reports how many old backups were removed before the failure; only the backup
itself can make `lestuds backup` fail. The partial prune count is printed by the
CLI only; the desktop Backup card shows the warning without a count.

`lestuds backup` refuses to run when the data directory has no database: it
exits 1 with `no lestuds database at <path> (set LESTUDS_HOME?)` instead of
creating an empty database and backing that up. `lestuds export` applies the same
check. Both open the file with a no-create flag (`Store::open_existing`), so a
database that disappears between any earlier check and the open is refused
rather than recreated as an empty library.

```console
$ lestuds backup
/Users/you/Library/Application Support/lestuds/backups/lestuds-2026-12-01.db
```

Backups live in `<data directory>/backups/`. Names are
`lestuds-YYYY-MM-DD.db`, `lestuds-YYYY-MM-DD-HHMMSS.db` for a second backup on
the same local day, or `lestuds-YYYY-MM-DD-HHMMSS-N.db` for further copies in the
same second. `N` is bounded to `1..=99`, matching the writer; a larger suffix is
not a recognised backup name. Retention keeps the newest 14 matching files and ignores
unrelated files, symlinks and subdirectories. The date is the local calendar date, so a
backup taken at 23:30 in UTC-05:00 belongs to that day rather than the next UTC
day. `BackupInfo::created_at` is not that instant: it is the UTC-shaped calendar
stamp encoded in the file name, used only for ordering and the local-day check.
Both the desktop daily check and `lestuds backup` use the same store code.
Stale `.lestuds-backup-*.tmp` files older than a day are swept on the next backup.

### Exports (M5)

An export is a read-only snapshot of the library for portability; it never
contains the API token or the configuration. The `lestuds export` command opens
(and migrates) an existing local database directly, so no server needs to be
running; a missing database is refused rather than created. Exactly one of
`--json <file>` or `--markdown <dir>` is required, and `--include-text` is valid
only with `--json`.

Sections, every item page and stored content are read on one reader connection
inside a single deferred SQLite transaction. A concurrent write therefore cannot
make an item appear twice or vanish between pages. Items stream page by page in
`list_items` keyset order (`updated_at` newest first, then descending id), so the
JSON export's memory is bounded by one 500-item page of metadata plus one item's
content; Markdown uses the same page-at-a-time read. The JSON file and the
Markdown directory are fsynced after publication.

```console
$ lestuds export --json ~/Desktop/lestuds.json
exported 42 items, 5 sections, 1 file to /Users/you/Desktop/lestuds.json

$ lestuds export --json ~/Desktop/lestuds.json --include-text

$ lestuds export --markdown ~/Desktop/lestuds-export
exported 42 items, 5 sections, 42 files to /Users/you/Desktop/lestuds-export
```

JSON is one versioned document: `format` is `"lestuds-export"`, `version` is
`1`, and `exported_at` is an RFC 3339 timestamp. `sections` and `items` carry
the same shapes the API returns; each item entry is `{ "item": { … } }`, with a
`content` object (`html`, `text`, `word_count`) added only when
`--include-text` is set. An item with no stored content has no `content` key even
then. Items are in `list_items` keyset order (`updated_at` newest first, then
descending id) and sections by position, so exporting the same snapshot at the
same clock instant is byte-identical (the `exported_at` field otherwise changes).
The destination's parent directory must already exist, and an existing file is
refused rather than overwritten; a failure leaves no temporary or partial file.

Markdown creates the target directory when it does not exist, refuses an
existing directory that is not empty, and reports a regular file at the target
path as "not a directory". Each item becomes `NNNN-slug.md`: `NNNN` is a running
index, so duplicate titles still produce distinct files, and the slug is
lowercase ASCII letters, digits and hyphens. Names are truncated to 80 bytes and
cannot contain a path separator, so an export can never write outside its target
directory. YAML front matter records `id`, `url`, `title`, `medium`, `section`,
`state`, `est_minutes`, `progress` and `added_at`; string values are quoted and
escaped. The body is the stored text when content exists, otherwise the item's
URL (or its title for a manual item). Files are written atomically. If a file
fails mid-export, the files this run already wrote are removed and a directory
it created is removed too; ancestors created implicitly for that directory may
remain.

### M5 limits (accepted)

- There is no import or restore UI. A backup is a complete SQLite database: to
  restore, quit the app, replace `lestuds.db` with the chosen
  `backups/lestuds-*.db`, and delete any stale `lestuds.db-wal` and
  `lestuds.db-shm` files first. Exports are for portability, not a restorable
  database.
- Backups and exports are unencrypted plain files under the user's home. They
  never contain the API token or `config.json`, but they do contain the library's
  text and metadata, so protect them like the database itself. M5 has no
  encryption at rest, cloud sync, incremental backup or point-in-time recovery.
- Retention is filename-based and runs after a successful backup (and when
  called directly). It only deletes names matching the backup pattern beyond the
  newest 14; unrelated files, directories and malformed names are left alone.
- Export is CLI-only in M5. The desktop Settings panel shows backups and can
  take one, but it has no export button. JSON text is opt-in via
  `--include-text`; Markdown always contains the stored body or its fallback.

## Command surface

| Command | What it does |
|---|---|
| `lestuds add <url> [--title T] [--medium M] [--est N] [--section S] [--no-fetch]` | Capture a URL. Direct mode drains up to four due extraction jobs; HTTP mode polls the running worker for up to 15 s. `--no-fetch` queues the capture without waiting for extraction, but the job may still run later in either mode. Prints `added <id>` and the item's outcome: `pending`, `retry scheduled`, `ok`, `manual`, or `failed`. A duplicate prints the existing ID and, unless `--no-fetch`, re-arms and drains/polls its extraction. |
| `lestuds suggest <section>` | Ask the running API to execute the section's configured refresh command. Resolves the section by trimmed, case-insensitive name, polls the run every 250 ms for up to 300 s, and prints `run <id>: finished\|failed (<n> proposals)`. Requires `lestuds` or `lestuds serve`; it never runs commands directly. |
| `lestuds audit <section>` | Like `suggest`, but triggers the section's audit command and counts verdicts. Failed runs print the bounded log tail and exit 1. |
| `lestuds list [--state inbox\|queued\|reading\|done\|archived] [--section NAME] [--limit N]` | Show items newest first, one aligned row per item. |
| `lestuds search <query> [--limit N]` | Full-text search over titles and extracted bodies, with a highlighted snippet. |
| `lestuds triage <id> --section NAME [--est N]` | Move an inbox item to the end of a section queue. Accepts the full UUID or an unambiguous prefix, such as the one printed by `list`. |
| `lestuds backup` | Take a verified backup under `<data directory>/backups/`, prune to the newest 14, and print the backup path. Refuses a missing database with exit 1. A backup error prints its message and exits 1; a prune-only failure prints a warning (including any partial count), keeps the path, and exits 0. |
| `lestuds export --json <file> [--include-text]` / `--markdown <dir>` | Export the library directly from an existing store (no server; a missing database exits 1). Exactly one destination is required; `--include-text` is JSON-only. JSON is a versioned document that never includes the token or config. Markdown writes one `NNNN-slug.md` per item with YAML front matter and the stored body or a URL/title fallback. Neither form overwrites an existing destination, and errors exit 1. |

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

The data directory is `~/Library/Application Support/lestuds/` by default
(`lestuds-dev` for the dev channel) and
holds the SQLite database `lestuds.db` (with WAL sidecar files) and the
`backups/` directory. Set the `LESTUDS_HOME` environment variable to point the
CLI at a different directory.

## Quality gate

The milestone bar is `just gate`, which runs formatting, clippy, the full test
suite, `cargo deny`, the Chrome extension units (`just extension-test`), the
M1 acceptance test, the M3 capture acceptance loop (`just capture-e2e`), the
M4 freshness acceptance loop (`just freshness-e2e`), core coverage (≥ 90%
lines for `lestuds-core`), and `cargo machete`:

```console
$ just gate
```

`just freshness-e2e` starts the real loopback API with Python 3 command
fixtures. It proves that a configured refresh command posts proposals with only
the documented `LESTUDS_*` environment, duplicates are recorded rather than
inserted, an accepted suggestion lands at the lane tail, audit archive/replace
decisions apply (and delete needs `confirm`), a timed-out command fails with a
redacted log tail while allowing a retry, and the suggestion cap holds. It also
spawns the real `lestuds-mcp` binary against that API: `submit_suggestions`
appears in `/reviews`, accept is absent and refused by default, and it works
after `allow_review_actions` is enabled. The M4 suites also run inside the
workspace test phase.

`just capture-e2e` starts the real `lestuds serve` binary against a temporary
home and a loopback fixture page, then proves capture, immediate-pending
response, worker extraction, CLI `list`/`search`/`triage` over HTTP, content
reads, duplicate handling (one row, forced re-arm of a dead job), token rotation
and the direct-SQLite fallback after shutdown. The CLI phase runs from a second
home whose config/token point at the server and which holds a local decoy row;
the decoy never appears, proving the commands used HTTP rather than the local
database. It also drives the desktop-mode API: the test approves pairing through
the same `PairingManager` the app's native prompt calls, polls the delivered
token twice, captures as the extension does (`Origin: chrome-extension://…` plus
the bearer token), asserts non-empty section and `section_id` save shapes, checks
the CORS grant on success and error responses, rejects web-origin GET/POST and
pair requests, preflights the authorization headers, and checks that live
rotation makes the old token `403` and the new token `200`.

The extension half of `capture-e2e` is a server-side copy of the `api.js` and
`capture.js` request shapes, not an execution of those JavaScript modules; the
extension's Node units cover the real module. To exercise the native approval
prompt and toolbar manually: run
`LESTUDS_HOME="$(mktemp -d)" cargo run --locked -p lestuds-desktop`, load the
unpacked extension, click **Connect**, confirm the prompt shows the exact
`chrome-extension://…` origin, and click **Allow**. The automated acceptance
test simulates that Allow call through `PairingManager`; the native toolbar and
popup click remain manual.

`just check` runs the shorter, per-change gate (formatting, clippy, tests,
deny) without coverage or the acceptance tests.
