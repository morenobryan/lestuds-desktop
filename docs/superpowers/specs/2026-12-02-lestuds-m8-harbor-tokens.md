# Lestuds M8: Harbor tokens (Interface D, Reading Room)

Source: design canvas https://claude.ai/artifact/15KB5Lf4bB6tD1k7tJDRQT, page "R3 Final".

The board `#artboard-R3-Tokens` is the specification. The reference screens are:

| Screen | Artboard |
|---|---|
| Bench, light | `R3-Bench-Light` |
| Bench, dark | `R3-Bench-Dark` |
| Reader | `R3-Reader` |
| Detail | `R3-Detail` |
| Settings | `R3-Settings` |
| Inbox | `R3-Inbox` |
| ⌘K palette | `R3-Palette` |

The artboard sources are local `.dc.html` files under the session scratchpad. The values below are the contract the implementation follows.

**Depth rule (Bryan, 2026-12-02):** never use hard or coloured borders for separation or elevation. Depth comes from:

- same-hue surface steps
- layered low-alpha shadows
- darker inset fills for tracks and fields
- spacing and type weight

Only two same-hue 1 px hairlines are allowed: the "Other lanes" divider and the line under the palette input. Selection is shown with a tint or a raised pill. Focus is shown with a ring drawn as a box shadow. Key hints are filled chips, never outlined.

## Surfaces (hue 213–218°)

| Token | Light | Dark |
|---|---|---|
| L0 Ground (window and title bar) | #F3F6FA | #0F1722 |
| L1 Card (panels, reader sheet) | #FFFFFF | #182233 |
| L2 Raised (selected tab or segment; the hero card in dark) | #FFFFFF | #1F2B3F |
| L3 Overlay (⌘K, popover) | #FFFFFF | #26344B |
| Inset on L0 (tracks, search) | #E8EDF4 | #0B121C |
| Inset on L1+ (fields, secondary buttons, code) | #EEF2F7 | #121B29 |
| Hairline on L1 | #E3E8EF | #222E42 |
| Hairline on L0 | #E1E7EF | #1A2433 |

## Shadows

Each layer is written as `offset-y blur spread alpha`, in px. Offset-x is always 0. The colour is rgba(20,32,46,a) in light and rgba(0,0,0,a) in dark.

| Elevation | Light | Dark |
|---|---|---|
| e1 (card, list panel) | 1 2 0 .04; 2 8 0 .04 | 1 2 0 .20; 2 8 0 .14 |
| e2 (hero card, reader sheet) | 1 2 0 .04; 4 12 −2 .05; 16 40 −12 .10 | 1 2 0 .22; 8 24 −6 .30; 24 56 −16 .36 |
| e3 (overlay) | 2 6 0 .05; 12 32 −6 .12; 32 72 −20 .18 | 2 8 0 .28; 20 48 −8 .44; 40 96 −24 .50 |
| ep (pill on a track, active tab) | 1 2 0 .08; 2 6 −1 .06 | 1 2 0 .30; 2 6 −1 .20 |
| Inner highlight (dark only) | none | inset 0 1 0 rgba(255,255,255, .04 on L1 / .05 on L2 / .06 on L3) |
| Scrim (stands in for backdrop blur) | rgba(20,32,46,.16) | rgba(0,0,0,.45) |
| Focus ring | 0 0 0 2px parent surface, then 0 0 0 4px accent | same |

GPUI has no inset shadow. Approximate the dark inner highlight with a 1 px top strip in the highlight colour inside the card's rounded clip. If that is not feasible, drop it and record a ruling.

## Radii

xs 5 (key hint) · sm 8 (title-bar tab, field, search) · md 10 (row, menu item) · lg 12 (lane tab, preview inset) · xl 16 (panel, popover, ⌘K) · 2xl 20 (hero card, reader sheet) · pill 999 (segment, button, chip).

## Spacing

2, 4, 8, 12, 16, 20, 24, 32, 40, 56 px.

## Type

Newsreader and Instrument Sans are bundled in the app under the SIL OFL licence. Sizes are given as size/line-height in px.

| Style | Font | Size / line-height | Tracking |
|---|---|---|---|
| Display | Newsreader 600 | 52/56 | −0.02em |
| Heading | Newsreader 500 | 40/44 | −0.01em |
| Section | Newsreader 600 | 26/32 | 0 |
| Title (row titles) | Newsreader 500 | 20/26 | 0 |
| Reader body | Newsreader 400 | 21/34 at size M | 0 |
| Body | Instrument Sans 400 | 15/22 | 0 |
| Label | Instrument Sans 600 | 14/20 | 0 |
| Meta | Instrument Sans 500 | 13/18 | 0 |
| Meta caps | Instrument Sans 700 | 12/16 | +0.08em |
| Key hint | Instrument Sans 600 | 11/18; chip padding 0 6, radius 5, inset fill | 0 |

## Colour roles

| Role | Light | Dark |
|---|---|---|
| Text | #14202E | #E8EEF6 |
| Muted | #566475 | #9AA8BA |
| Accent | #1D5FD1 | #6EA2FF |
| On-accent | #FFFFFF | #0B1220 |
| Star glyph | #B25E00 | #FFB84D |
| Star text | #9A5200 | #FFB84D |
| Success | #1E7B3A | #6FD58A |
| Danger | #B3261E | #FF8A80 |
| Article | #2563B8 | #7FB0FF |
| Video | #B4235A | #FF8FB8 |
| Paper | #6A3FB5 | #B9A0FF |
| Book | #9A5200 | #FFB766 |
| Project | #0F7A5C | #5FD8B0 |
| Selected tint | #EBF1FB | #263654 |
| Focus-lane tint | #F6ECE0 | #312E28 |
| Success tint | #E8F2EB | #243B3F |
| Key hint on accent (fill / text) | #1A51B1 / white | #608EE0 / #0B1220 |
| Disabled text | #8792A0 | #5B6778 |

## States

| State | Light | Dark |
|---|---|---|
| Hover | fill only: on L1 #F6F8FB, on L0 #EBEFF5 | on L1 #1D283A, on L0 #151E2B |
| Pressed | on L1 #EDF1F6, on L0 #E3E9F1; drop ep | on L1 #141D2B, on L0 #0C131D; drop ep |
| Selected | list on L1: selected tint #EBF1FB; on L0: raised L2 fill + ep | selected tint #263654; on L0: L2 fill + ep |
| Focused | focus ring (above), stacks on any state | same |
| Disabled | text #8792A0, no shadow, no hover | text #5B6778 |
| Focused lane | fill #F6ECE0, label in text colour, ★ #B25E00, count #9A5200 | fill #312E28, ★ and count #FFB84D |

## Contrast (WCAG 2.x, computed)

Every text pair is at least 4.5:1.

Rules that follow from the contrast checks:

- In light, the ★ glyph colour #B25E00 is only 4.31:1 on L0. Use it for glyphs only; amber text uses #9A5200.
- In dark, the opaque selected tint #263654 gives muted text 5.00:1 and accent text 4.76:1, both passing. The earlier 4.44 and 4.23 figures were for a translucent tint over L2; the tokens are opaque, so selected rows keep their own fill and stay on L1.

## Appearance

Follow the system light/dark appearance by default.
