# 10. Design tokens in the theme, controls in the kit

## Context

Round 5 was the first to read the UI's design layer. It was already more consistent than the code
around it: no colour is built outside `theme.rs` (checked by `crates/ui/tests/theme_sources.rs`),
no corner radius or font size is a literal, every scroller comes from `kit::scroll` (two more
source-scanning tests in `crates/ui/tests`, written for the scroll and radius work), and 99 call
sites already name `theme::MAX_PAD`. What had grown back was the layer between the tokens and the
views:

- the borderless button face (`hover -> raised fill, row radius`) was written fifteen times, in
  the kit and in views, with two lines of hover matching each; one copy listed `Hovered` only, so
  a pressed row lost its highlight; the share page's segment style was `kit::tabs` line for line;
- the tooltip lived in `kit/button.rs` beside nine unrelated button kinds, and two views rebuilt
  it by hand (one with the refresh icon button that `small_tool` already is);
- the checkbox recipe (`checkbox`, label size, font, style) was written nine times;
- the outlined attention card of the session page was written five times;
- solid background containers, the strong outline and the 1 px rules were written several times
  each; the 8 px unit was a local `const PAD/GAP: f32 = 8.0` in 26 places next to `MAX_PAD`;
- three rules lived as loose tests in `crates/ui/tests` with no ratchet, in a different style
  from `tests/architecture`.

## Decision

The house rule is the one the code already followed. This record states it and checks it.

- Colours are `u32` tokens in `theme.rs` (greys with a Black counterpart, semantic hues, lanes,
  epics, syntax) read through `theme::color`, `alpha` and `mix`. Nothing outside `theme.rs` and
  `theme/` builds a colour: no `Color::from_rgb*`, `Color::new`, `color!`, `Color { .. }` literal
  or hex literal. A new colour is a token in `theme.rs`, added to `CHROME`, `SYNTAX` or a named
  set so the contrast tests in that file cover it, and to `GREYS`/`SEMANTIC`/`SYNTAX` in
  `crates/ui/tests/theme_sources.rs`.
- Sizes, heights and radii are methods of `Look` (`ctrl`, `row_h`, `radius_row`, `icon`, `meta`,
  `ui` ...), which scale with the user's font size. No corner radius or font size is a number in a
  view. Padding and spacing between children are plain numbers in the layout that uses them, as
  before; the one named spacing token is `theme::MAX_PAD` (8 px), and a local constant for that
  value is `const GAP: f32 = theme::MAX_PAD`, not `8.0`. A second value earns a token when it is
  used with one meaning in three places.
- Durations of animation are `theme::motion`. Timeouts and polling intervals are not design and
  stay where they are used.
- Controls come from `kit/`: buttons (`kit::button`), tooltips (`kit::tip`), text inputs and
  checkboxes (`kit::input`), chips and tags, rows and list items, cards and panels, popovers,
  tabs, notices and empty states, rules (`kit::line`), scroll containers. A borderless button
  face is `kit::button::flat(look, fill, ink)` and hover is `kit::button::hot(status)`; a view
  that needs the same face with another fill calls `flat` and overrides the field it changes.
  A view does not write a `button::Style` or `container::Style` for a look the kit has.
- A control the kit lacks is added to the kit as a named function, with the callers moved in the
  same change, not copied into the view. A kit function with no caller is deleted.

Six rules in `tests/architecture/tests/rules.rs` check it (`colours_are_built_only_in_the_theme`,
`radii_and_font_sizes_come_from_the_look`, `every_scroll_comes_from_the_kit`,
`the_eight_pixel_unit_is_one_token`, `hover_is_read_through_the_kit`,
`controls_with_a_kit_component_are_not_rebuilt_from_raw_widgets`). The first five tests have empty
frozen lists. The last freezes, per file, the raw `checkbox`, `text_input` and `tooltip` calls
whose looks differ from the kit's and wait for a design decision (INVENTORY.md, "UI design
system"). The loose scroll and radius tests in `crates/ui/tests` and the colour test in
`theme_sources.rs` are replaced by these; `theme_sources.rs` keeps the exact token set.

Changes made under the rule, all pixel-identical (the scene and screenshot tests are the
baseline): `kit::button::{hot, flat}`; `kit::tip` split out of `kit/button.rs` (`with_tip`,
`tip_box`; 36 callers moved); `kit::input::check`; `kit::card::outlined`;
`kit::line::{fill, outline}`; `kit::tabs::pill_style` for the share segments; a private
`icon_face` under six icon-button kinds; `usage_view` uses `small_tool`; unused `DIFF_HEADER_BG`
(a second name for `SURFACE_HI`), `tree::disclosure` and `VirtualList::show_source` (tests only)
deleted.

## How to add a colour

1. Add `pub const NAME: u32 = 0x......;` to `theme.rs`, with a `_BLACK` twin if it is a chrome
   grey and a `Look` accessor next to `raised()`.
2. Put it in `CHROME`, `SYNTAX` or the `semantic()` list in `theme.rs` and in the matching list in
   `crates/ui/tests/theme_sources.rs`; the contrast tests then check it on both backgrounds.
3. Use it as `color(theme::NAME)`. `colours_are_built_only_in_the_theme` fails if it is typed
   anywhere else.

## How to add a component

1. Look for it first: `kit/` has the button faces, chips and tags, rows, cards, inputs, tooltips,
   tabs, notices, rules and scroll containers. A variant of one of them is a parameter or a named
   sibling in the same file.
2. A new component is a file in `kit/` (register it in `kit/mod.rs`) that takes `Look`, builds
   its style from `Look` and tokens, and has a test that renders it with the `simulator` in the
   default and Black looks.
3. Move every view that builds the look by hand to it in the same change and delete the copy.
4. A raw `checkbox`, `text_input` or `tooltip` in a view fails
   `controls_with_a_kit_component_are_not_rebuilt_from_raw_widgets`; the rule's frozen lists only
   shrink.

## Consequences

The kit has one flat button shell, one tooltip, one checkbox and one outlined card instead of
copies, and a pressed row in the profile menu keeps its highlight like every other row (the one
visible difference of the round, from a copy that matched `Hovered` only). Spacing between
children is not tokenised: 302 `padding` and 118 `spacing` literals remain in layout code and a
scale (2, 4, 6, 8, 12) is a design decision, not a duplicate. The rules match source text, so a
look written through a differently spelled call (a `use ... as`, a macro) is not seen; review
catches that.
