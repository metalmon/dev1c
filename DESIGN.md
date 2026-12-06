---
name: 1c-connect
description: A neutral Zed-family desktop window for 1C, where 1C yellow is an accent and never a ground.
colors:
  canvas: "#FFFFFF"
  panel: "#F7F7F6"
  ink: "#1A1A1A"
  hairline: "#E4E4E2"
  field-stroke: "#D6D6D3"
  picked: "#F0F0EE"
  row-hover: "#F5F5F3"
  window-edge: "#D6D6D3"
  yellow-1c: "#FACC1F"
  yellow-1c-hover: "#FFD83D"
  yellow-1c-active: "#E8B800"
  state-up: "#1A7F43"
  state-warn: "#8A5A00"
  state-down: "#B3261E"
  link: "#2A5DB0"
  canvas-dark: "#1B1B1B"
  panel-dark: "#222222"
  ink-dark: "#D6D6D4"
  hairline-dark: "#2E2E2E"
  field-stroke-dark: "#3A3A3A"
  picked-dark: "#272727"
  row-hover-dark: "#242424"
  state-up-dark: "#4CAF6E"
  state-warn-dark: "#D9A441"
  state-down-dark: "#E5786F"
  link-dark: "#7FA8E8"
typography:
  title:
    fontFamily: "IBM Plex Sans"
    fontSize: "13px"
    fontWeight: 600
  body:
    fontFamily: "IBM Plex Sans"
    fontSize: "13px"
    fontWeight: 400
  label:
    fontFamily: "IBM Plex Sans"
    fontSize: "12px"
    fontWeight: 400
  mono:
    fontFamily: "Lilex"
    fontSize: "12px"
    fontWeight: 400
rounded:
  sm: "4px"
  lg: "6px"
  window: "8px"
spacing:
  hair: "3.25px"
  step: "6.5px"
  block: "9.75px"
  frame: "13px"
components:
  button-primary:
    backgroundColor: "{colors.yellow-1c}"
    textColor: "{colors.ink}"
    rounded: "{rounded.sm}"
  button-primary-hover:
    backgroundColor: "{colors.yellow-1c-hover}"
  button-primary-active:
    backgroundColor: "{colors.yellow-1c-active}"
  button-wide:
    backgroundColor: "transparent"
    textColor: "{colors.ink}"
    rounded: "{rounded.sm}"
    width: "100%"
  button-icon:
    backgroundColor: "transparent"
    textColor: "{colors.ink}"
    rounded: "{rounded.sm}"
    size: "24px"
  field:
    backgroundColor: "{colors.canvas}"
    textColor: "{colors.ink}"
    rounded: "{rounded.sm}"
    height: "29px"
    padding: "0 9.75px"
  field-label:
    textColor: "{colors.ink}"
    typography: "{typography.label}"
  row:
    backgroundColor: "transparent"
    textColor: "{colors.ink}"
    rounded: "{rounded.lg}"
    padding: "6.5px 9.75px"
  row-picked:
    backgroundColor: "{colors.picked}"
  row-hover:
    backgroundColor: "{colors.row-hover}"
  band:
    backgroundColor: "transparent"
    padding: "6.5px 9.75px"
---

# Design System: 1c-connect

Composition, block purpose, wording and the two legal button forms are **not** settled
here. They are law in
[`docs/superpowers/specs/interface-blocks.md`](docs/superpowers/specs/interface-blocks.md),
which outranks every preference below. This file records only the visual system: the
colours, the type, the density, and the rules that keep them honest.

## Overview

**Creative North Star: "The Workbench, Not the Web Page"**

This is a GPUI desktop window (Rust, gpui-kit 0.7.3, Windows and Linux) built in the
family of Zed and Delta. It is deliberately *not* what this class of program is usually
assembled from: a stack of outlined cards on a grey ground with a coloured hero button at
the bottom. Grouping here is carried by a hairline, by the rhythm of 12px captions, and
by emptiness. An outline appears only around something you type into.

The palette is neutral by construction. 1C yellow was once poured over whole surfaces —
the title bar, the sidebar, the popup list — and the window read as a web page in a
frame. It was replaced on 5.12.2026 and the replacement is guarded by a test
(`yellow_fills_no_surface` in `setup/common/src/gui.rs`), which fails if any of nine
surface tokens is yellow in either theme. Depth is not available: the theme ships
`shadow: false`, and a second test pins that along with 13px type, radius 4/6, and
primary `#FACC1F`.

Both themes are obligatory and neither is the default. The window follows the operating
system unless the person tells it otherwise (`setup/1c-connect/src/gui/theme.rs`, choice
persisted).

**Key Characteristics:**
- Flat, shadowless, hairline-separated; fills read as boxes and boxes are what was removed.
- One accent, four permitted roles, zero surfaces.
- Captions at 12px do the grouping work that rules and headers would otherwise do.
- Density of a tool: rows and fields at 28–30px, a 340px list column.
- Every primitive carries its own rule inside it (`setup/1c-connect/src/gui/parts.rs`).

## Colors

A neutral workbench ground with a single saturated accent and a three-colour state
vocabulary.

### Primary
- **1C Yellow** (`{colors.yellow-1c}`): the one accent, admitted in exactly four places —
  the primary action, the focus ring, selection (text selection and the 2px underline
  under the active tab), and the 3px "current connection" bar at the left of a list row
  (owner's decision, 10.11). Hover lifts it (`{colors.yellow-1c-hover}`), press sinks it
  (`{colors.yellow-1c-active}`). Text on yellow is ink, never white. Of the four roles the
  filled primary button is the loud one: with an action available the window reads to it
  first, and the 2px tab underline and the 3px current bar stay marks. When the footer is
  empty the loudest yellow on screen is the underline, and that is the quiet state, not the
  ordinary one.

### Secondary
- **State Green / Amber / Red** (`{colors.state-up}` / `{colors.state-warn}` /
  `{colors.state-down}`; dark: `{colors.state-up-dark}` / `{colors.state-warn-dark}` /
  `{colors.state-down-dark}`): state is shown as a dot, never as a fill. One dictionary
  (`parts::dot`) serves the header, the list rows and the facts list, so the window never
  holds two opinions about the same state. An idle dot is the half-strength ink; a
  working dot is the accent.
- **Deep Link Blue** (`{colors.link}`; dark `{colors.link-dark}`): links only.

### Neutral
- **Paper / Night** (`{colors.canvas}` / `{colors.canvas-dark}`): the window canvas, and
  the list ground. The card expands onto this same canvas.
- **Panel Grey** (`{colors.panel}` / `{colors.panel-dark}`): the quieter ground for
  secondary surfaces and group boxes.
- **Ink** (`{colors.ink}` / `{colors.ink-dark}`): all real text.
- **Half-Strength Ink** (ink at 75% opacity): field captions, row sub-lines, card
  sub-text. Computed from ink, not taken from `muted.foreground` — the muted token is
  lightened for placeholders and did not hold contrast for text that must be read.
- **Hairline** (`{colors.hairline}` / `{colors.hairline-dark}`): the only separator in the
  window, 1px, solid, full bleed.
- **Field Stroke** (`{colors.field-stroke}` / `{colors.field-stroke-dark}`): the border of
  things you type into, and the window's own outer edge.
- **Selected Row** (`{colors.picked}` / `{colors.picked-dark}`): the neutral fill marking
  the row the footer is acting on.

### Named Rules
**The No-Yellow-Surface Rule.** Yellow is permitted on the primary action, the focus
ring, selection (including the active tab's 2px underline), and the 3px current-connection
bar. It fills no surface — not the title bar, not a sidebar, not a popup, not a list row.
This is executable, not advisory: `yellow_fills_no_surface`.

**The One Dictionary Rule.** A state has one colour, decided in one function. A view that
needs a state asks `parts::dot`; it does not pick a colour.

## Typography

**Body / Display Font:** IBM Plex Sans (bundled as Regular and SemiBold in
`setup/common/fonts/`; the same face Zed wears)
**Mono Font:** Lilex, 12px — reserved, not used in this window's chrome

**Character:** One family, two weights, two sizes. The ramp is deliberately short: when a
window is 380 points wide, hierarchy has to come from weight and from emptiness, not from
size steps.

### Hierarchy
- **Title** (SemiBold, 13px): the connection name and the status headline. Nothing else
  is SemiBold.
- **Body** (Regular, 13px): everything the window says, and the window's base size.
- **Label** (Regular, 12px, half-strength ink): field captions, row sub-lines, card
  sub-text, log timestamps. `parts::field_label` is the only way to draw one.
- **Tabs** (gpui-kit `small`, 14px): three labels fit at this size; a fourth or fifth
  would force `xsmall`.

### Named Rules
**The Two-Weights Rule.** SemiBold is spent only on a connection name and a status
headline. A third SemiBold on screen means a hierarchy problem that weight is being asked
to hide.

**The Subject-Not-State Rule.** A caption names the *subject* ("База"), never the state
("База не указана"). Law 4 of the interface-blocks spec; enforced at the primitive.

Wording itself is not settled here. One caption varies by audience and the law says so: the
folder is "папка документов" for a business user and "папка исходников" for a developer, a
single exception written into the spec's «Папка документов» section and its dictionary table,
chosen by one function (`gui::panel::folder_label`). Read the exception there; do not restate
it, and do not generalize it into a second name for anything else.

## Layout

The window is a single fixed column, minimum 380 points wide, framed by `p_4` (13px) and
an outer 1px edge. Vertically it is four fixed zones plus one scroller: header row (29px),
status band, tab strip, scrolling tab body, footer. Only the body scrolls — the switch and
the primary action are never scrolled off. The footer holds two things and no third: the
single primary action at the right, and the `≡` menu of other actions to its left. **It
carries no subject** — the law states that outright («Предмета в подвале НЕТ», Подвал
section), on two grounds: a third copy of the connection name on one screen collides with
law 2, and the 9.11 measurement showed subject + menu + button would not fit 380 points
without cutting the name to 110. What the footer acts on is read from the highlighted list
row instead.

Two widths are constants, computed rather than eyeballed
(`setup/1c-connect/src/gui/parts.rs`): **LIST_W = 340px** for list rows and their dropdowns,
**FIELD_W = 314px** for card fields and their selectors. They differ by exactly 26px — the
card's 12px padding each side plus its border — and a test holds that relationship. A
dropdown is pinned to both the min and max width of the control that opened it, so it can
never read as a stray object that happened to land nearby.

Spacing is rem-relative in the source (`gap_1`, `gap_2`, `gap_3`, `p_4`) and the window's
rem is the theme font size, 13px. Resolved: hair 3.25px, step 6.5px, block 9.75px, frame
13px. The dependency is now stated in the source twice, each time beside the code that
depends on it: at the window radius, where `rem_size` is set by `Root` from the theme's
`font.size` (13 since 6.12.2026, 15 before it, and the 15 → 13 move shrank every nominal
spacing by a fifth at once — the density the owner asked for, not a separate edit); and at
the card's in-block step, which now spells out that `gap_2` is 6.5px and the `h_1` spacer
3.25px, and says why: naming them "eight" and "four" would repeat the stale-"15" error that
stood above it. Read the nominal numbers in the source against 13, never 16. Rows and fields land at 28–30px (`h_9` = 29px). Inside a card block the step is one
`gap_2`; at a block boundary a `h_1` spacer doubles the gap — the only thing that separates
groups, since the card holds no rules at all (`Group::starts_block` in `panel.rs` decides,
beside the group list, not in the drawing code).

## Elevation & Depth

**There is no elevation.** `shadow: false` ships in both themes and a test pins it. There
is no drop shadow, no glow, no layered surface anywhere in the window. Depth is conveyed
by exactly three devices: a 1px hairline under a band, a neutral fill on a selected list
row, and emptiness. A popup is separated from the canvas by its own hairline and nothing
else.

### Named Rules
**The Flat-Ground Rule.** A fill on the canvas reads as a box, and boxes inside boxes are
what this window removed. A band gets a hairline on the bottom and no fill — `parts::band`
is physically unable to take one.

## Shapes

Corners are small and consistent: 4px (`radius`) on fields, buttons, popups and badges;
6px (`radius.lg`) on a list row; 8px on the window root, and only on Windows — on Linux the
compositor left square patches of backdrop under a rounded frame, so the owner chose square
corners there outright (2026-10-20). Nothing is rounded above 8px, and nothing is a pill
except the 3px current bar, the status dots and the progress thumb, which are fully round
because they are marks rather than containers.

Borders are 1px and solid. Their reach is the whole form language: an outline means *you
type here*. A selector with a single answer still draws its own field border, because it is
the place where a value lives and must look like a field; a selector with two or more
answers becomes an outlined dropdown button.

Icons are drawn, not typographic: 24×24 SVG, stroke 2, round caps and joins,
`currentColor`, in `setup/1c-connect/icons/`. The set is five and closed: menu, folder,
copy, close, plus. There is no chevron — the pair that drew the row's expand arrow was
deleted with the arrow itself (6.12), because an arrow in a list row is an action control
and a row has none.

## Components

### Buttons
Two forms exist in a card, and the constructor can express no third
(`docs/superpowers/specs/interface-blocks.md`, "Buttons in a card: exactly two forms").
- **Shape:** softly squared, 4px.
- **Primary** (`button-primary`): yellow fill, ink label, used once per screen — the single
  action in the footer. It is the only yellow fill on screen.
- **Wide** (`button_wide`): outlined, full width, always. It accepts no other width; a
  short button mid-row is the third form that does not exist.
- **Icon** (`button_icon`): ghost, xsmall, a 24px drawn glyph plus a tooltip. **Always
  visible** — hiding it on hover produced a button that vanished under its own open menu.
- **Hover / Active:** yellow lifts to `{colors.yellow-1c-hover}` then sinks to
  `{colors.yellow-1c-active}`; neutral buttons step through the secondary hover/active
  greys. Focus is a yellow ring.

### Inputs / Fields
- **Style:** 1px stroke in field-stroke, 4px radius, canvas fill, 29px tall, caption above
  at 12px half-strength ink.
- **Focus:** a 2px yellow bar inset along the bottom edge of the field, rounded at the
  bottom corners.
- **Field + icon** (`field_icon`): **one joined control, not two neighbours.** The gap is
  zero and the button's left corners are squared (`rounded_l_none`), so the field and its
  folder button read as a single organ — a browser address bar with its button. The earlier
  8px, then 4px, gap left two separate objects standing side by side (owner, 6.12: "fuse it
  with the field"); the squared left edge removes the stray arc the two abutting 1px borders
  would otherwise show at the seam. This control only reached the screen on 6.12: the
  primitive had carried the rule for a while with no callers, while `panel.rs` drew the row
  from a local copy with `gap_2` and a full-radius button. The copy is deleted and `path_row`
  now calls the primitive; the footer's `more` closure, a second hand-rolled copy of
  `button_icon`, went the same way. **A primitive's rule means nothing while a copy renders
  beside it** — every primitive in `parts.rs` now has at least one caller, and that is the
  condition under which this document can be read as describing the screen.
- **Selector** (`field_select`): with two or more answers, an outlined full-width dropdown
  button with a caret, its menu pinned to FIELD_W. With one answer it is drawn as a plain
  bordered value row — a list with nothing to choose promises a choice that is not there.

### List Rows
- **Shape:** 6px radius, `py_2 px_3`, two lines — SemiBold 13px name over a 12px
  half-strength sub-line.
- **No action controls.** A row holds marks and text only: the current-connection bar, the
  state dot, the name, the sub-line. The `≡` connection menu lives in the footer
  (`link_items` inside `foot_actions`), and the expand arrow is gone outright. A row is
  opened by clicking its **header** (`head_click` in `panel.rs`) — first click selects,
  second expands — so every connection has the same visible entry; the arrow had been drawn
  only on the selected row, leaving its neighbours with no entry at all.
- **Selected:** a neutral fill (`{colors.picked}`), no border and no side stripe. The left
  edge is already occupied by the current-connection bar, and two stripes cannot share it.
- **Expanded:** **no fill at all.** Stretched over a card full of fields, the selection fill
  rebuilt the very box this world removed; an expanded row needs no marking, being the only
  one on screen with fields.

### Navigation
A text tab strip — label only, no segmented box, no chrome. The active tab carries a 2px
yellow underline; inactive labels are half-strength. The strip sits on a full-width hairline.
A tab may carry one count badge and only one: red for failing facts on Tools, neutral for
unread lines on Log.

### Footer
A hairline, then one right-aligned pair: the `≡` icon button (ghost, `parts::button_icon`)
and, beside it, the yellow primary action. Nothing else — no subject, no second button, no
state word (law, «Подвал»). The right slot holds a verb or nothing at all; when it is empty
the `≡` stands alone. Captured in `.impeccable/review/action.png`, where the pair is the
window's loudest element.

### Bands
`parts::band` is the one grouping device in the window: a strip with a 1px bottom hairline
and nothing else. It has no fill and no way to acquire one. The status header and every
fact row are bands.

### The Current-Connection Bar (signature)
A 3px × 16px fully-rounded yellow bar at the left of a list row marks the connection the
footer is acting on. It is the fourth and final role of yellow. It replaced the word
"current" placed beside the name, which ate the length of the name — and the name is the
thing a person actually reads in a row.

### Progress
A 2px track in hairline at 60% opacity; the running thumb is 40% of the width in yellow,
1.4s, eased in and out, looping. At rest the same 2px slot holds a 1px line pushed to its
bottom, so the window's height never moves between the two states.

## Do's and Don'ts

### Do:
- **Do** separate with a hairline, a 12px caption rhythm, or emptiness — in that order.
- **Do** spend yellow only on the primary action, the focus ring, selection (text and the
  2px active-tab underline), and the 3px current-connection bar.
- **Do** show state as a dot coloured by `parts::dot`, and put the word in the tooltip.
- **Do** build from the constructor in `parts.rs`, and put a new rule inside its primitive
  so the wrong thing becomes inexpressible.
- **Do** call the primitive from the view, and delete any local copy of it. A primitive with
  no callers is a rule nobody obeys; two of them shipped that way until 6.12.
- **Do** pin a dropdown to the width of the control that opened it (`Slot::List` 340px,
  `Slot::Field` 314px).
- **Do** ship both themes at equal standing, following the system by default.

### Don't:
- **Don't** fill any surface with yellow; a test fails if you do.
- **Don't** add a shadow, a glow, or a layered surface — the theme ships `shadow: false`.
- **Don't** give the expanded card, or any group inside it, a fill or a border; only the
  input itself is outlined.
- **Don't** put a short button mid-row in a card; the legal forms are full-width and
  icon-beside-field.
- **Don't** hide a control on hover.
- **Don't** put an action control in a list row — no menu, no arrow, no button. Row actions
  belong in the footer; the row itself is opened by clicking its header.
- **Don't** leave a gap between a path field and its folder button; they are one joined
  control, with the button's left corners squared.
- **Don't** round anything above 8px.
- **Don't** word a caption as a state ("База не указана"); name the subject.
- **Don't** let two counts share one badge slot, or two colours decide one state.
- **Don't** name the footer's subject there; the footer is menu plus one action, and the
  highlighted row says what it acts on (law, «Подвал»).
