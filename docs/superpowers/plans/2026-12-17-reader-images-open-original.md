# Pictures and tables in the Reader, and Open original

Bryan: "sometimes parts of the full article aren't fetched … the logRocket article is missing
its images … fix this [and] have an option to open the original article in my default browser".

## What was missing, and why

- The Reader drew every picture as `[image: alt]` and never loaded it (an M2 decision, now
  reversed at Bryan's request).
- The sanitizer dropped `<table>`, so LogRocket's tables ran together
  ("LayerArtifactPurposeHow it runs1. Plan…"). `<figure>`, `<figcaption>` and `<dl>` went too.
- Lazy-loaded pictures (`data-src`, `srcset`, `<picture>` sources) lost their address.
- Articles saved before 2026-12-09 used the old readability crate, which dropped Substack's
  pictures. Their stored copies need fetching again.

## Decisions

- D1. Extraction resolves the real picture address before sanitizing, and keeps the declared
  `width`/`height` so the Reader can reserve space.
- D2. A picture inside a paragraph or link becomes its own block; declared icons (32 px or less)
  stay in the line. A table is a table block only when it has two or more columns and its cells
  hold text; layout tables are unwrapped as before.
- D3. Swift loads pictures: https only (plain http is upgraded, so nothing on loopback is
  reachable), no cookies, off the main thread, scaled to 2400 px, 512 MB disk cache. Failure
  falls back to the old `[image: alt]` text. Clicking a picture opens it in the browser.
- D4. Open original is a Reader chip and the `o` key, like the detail screen's, through the
  existing `openLink` gate. Hidden when the item has no link.
- D5. No "fetch again" button: adding a link again already refetches it and keeps the item's
  place and edits.
- D6. `src` paths naming "tracking" are still dropped, unless the picture declares a real size.

## Not covered

Embeds (video players, interactive frames) are still left out; Open original covers them.

## SDD ledger
- 2026-12-17: Plan written, implemented and checked in a throwaway home against the LogRocket
  and Pragmatic Engineer articles.
- 2026-12-17: Seen on `main` too, left alone: an article with no progress opens at its first
  paragraph, with the title scrolled just out of view.
- 2026-12-17: Fixed the above at Bryan's request. The blocks were a `scrollTargetLayout`, so
  SwiftUI settled on the first one at open and lost the place when the column width changed
  after scrolling (37% to 55%). Removed; resuming by block id works without it. Checked by eye
  at 0%, 50% and after a manual scroll: the behaviour is SwiftUI's, so no unit test covers it.
