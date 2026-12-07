# Product

<!-- impeccable:product-schema 1 -->

## Platform

macos

Native macOS app (SwiftUI shell over a Rust core, macOS 26+). Not one of the schema's
listed values; recorded as-is rather than forced into `web` or `ios`.

## Users

One person: Bryan, on his own Mac. He collects articles, papers, videos, books, projects and courses
he intends to get through, and his free time arrives in uneven slices: ten minutes between
things, an hour at the desk, the last half hour in bed. He opens Lestuds to answer "what
now?" in a couple of seconds, then reads, watches or works.

## Product Purpose

Dispatch, not storage. Lestuds is the single source of truth for everything Bryan intends to
read, watch, study or build, and it ranks that list by the moment: time available, place
(desk, phone, bed), lane and priority, with work in progress ahead of new starts. It holds
the reading itself (extracted text, readable offline, with resume position), and it keeps
the list current through human-approved proposals from user-configured refresh and audit
commands. Success: opening the app and knowing what to pick up next, almost instantly.

## Positioning

It answers "what fits this moment?" rather than "what did I save?". Neighbouring read-later
tools (Pocket, Instapaper, bookmarks) store chronologically; Lestuds replaces them and orders
by fit.

## Operating Context

- Capture: a Chrome extension (one click, with Undo), a CLI, a local HTTP API, and adding a
  URL in the app. Captures land in the Inbox unless auto-file is on.
- Triage: Inbox items are filed into lanes (topic groups); one lane can be the focus.
- The Bench: the home screen, headed by the moment sentence ("15 minutes at the desk"), an
  Up next item and a ranked Then list.
- Reading: an in-app Reader for extracted text; detail screens for videos, papers, books and
  projects (position hints, pages, notes).
- Review: proposals from refresh ("find new items") and audit ("check for outdated")
  commands wait for approval; nothing is added or deleted without it.
- ⌘K search over titles and stored text; ⌘Z undo for done, snooze, file and delete.
- Optional calendar awareness reads free/busy to suggest the moment.

## Capabilities and Constraints

- Local only: one machine, one user, one SQLite database, loopback API. No accounts, sync,
  or embedded AI calls.
- Fast: cold start to a usable Bench under about 300 ms; no network on the render path.
- Terminology: Bench, Inbox, Review, lane, moment, Up next, Mark done, Snooze, File.
- Not a task manager, notes app or RSS reader; no annotations or sharing.
- Dark and light appearances are both supported.

## Brand Commitments

- Name: Lestuds.
- The lamp-and-books app icon and its identity stay (`crates/lestuds-desktop/assets/icon/`).
- Keyboard-first: every action has a key, and key hints stay visible on screen.
- The moment sentence ("15 minutes at the desk") stays as the Bench's headline.

## Evidence on Hand

- Real product screens: the current app, and parity fixtures via `scripts/parity-home.sh`.
- Design history: `docs/superpowers/specs/`, `.impeccable/critique/` (nine critique rounds).
- No users beyond the owner; no testimonials, metrics or customers exist, and none may be
  invented.

## Product Principles

1. Fit over chronology: the moment decides what surfaces.
2. A couple of seconds to "what now?": the answer leads; everything else waits its turn.
3. A calm study: the app is a place to settle into, unhurried and focused.
4. The human decides: proposals are suggestions until approved; deletes are confirmed and undoable.
5. Keys first, pointer welcome: every path works from the keyboard.
