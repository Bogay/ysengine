# ui: immediate-mode widgets

Immediate-mode widgets: buttons, toggles, sliders, menus and text fields that
work with the mouse, the keyboard and a gamepad. You keep one `ui` map in your
state. Every update you open it with the input, call the widgets you want on
screen this frame, close it, and read back what happened. Nothing reads the
clock, so recordings, `replay` and `shot` see the same ui every time.
`examples/games/widgets` has a title menu and a settings page. For panes, panels, tabs and
scroll views, see [ui-layout](ui-layout.md). For a "press a key" controls menu, see
`ui-rebind-list` in [input](input.md#rebinding-menus).
The code is in [`crates/gay-core/prelude/78-ui.ys`](../../crates/gay-core/prelude/78-ui.ys).

## Using it

```yaml
defn init(env)::
  ui:: ui-new({"focus" "menu"})
  volume: 0.8
  name: Player

defn update(s in):
  ui =: ui-begin(s.ui in)
  ui =: ui-menu(ui "menu" [220 180 200 120] ["Play" "Quit"])
  ui =: ui-slider(ui "volume" [200 90 260 24] s.volume)
  ui =: ui-text-field(ui "name" [200 220 260 34] s.name {"max" 16})
  ui =: ui-end(ui)
  s =: assoc(s "ui" ui "volume" ui-value(ui "volume" s.volume) "name" ui-value(ui "name" s.name))
  cond:
    (ui-chosen(ui "menu") == 1): fx(s {"quit" true})
    else: s

defn view(s):
  concat: world(s) ui-view(s.ui)
```

- `ui-new()` / `ui-new(opts)` makes the ui map. `opts` may set `"theme"` (merged
  over `ui-theme`), `"binds"` (merged over `ui-binds`) and `"focus"`, the id that
  has the keyboard focus at the start (handy for a menu you drive with keys).
- `ui-begin(ui in)` starts a frame with this update's input and moves the focus.
- Each widget takes the ui, an id, a rect `[x y w h]` (test a point against one with
  [`point-in-rect?`](collide.md)) and its value, and returns
  the ui. The id is any string; keep it the same from frame to frame and unique
  within a frame.
- `ui-end(ui)` finishes the frame. Call it before you store the ui.
- `ui-view(ui)` returns the frame's draw commands, in the order the widgets
  were called. Put it after your world so the ui is on top.

Your state stays the source of truth: a widget gets the current value from you
and reports the new one, and you decide what to store. Widgets you don't call
in a frame are not on screen and can't be focused.

## Widgets

| Call | Value | Events |
|---|---|---|
| `ui-button(ui id r label opts?)` | none | `"click"` |
| `ui-toggle(ui id r label value opts?)` | `true` / `false` | `"change"` |
| `ui-slider(ui id r value opts?)` | a number | `"change"` |
| `ui-text-field(ui id r value opts?)` | a string | `"change"`, `"submit"` |
| `ui-menu(ui id r items opts?)` | the highlighted index | `"change"`, `"choose"` |
| `ui-label(ui text x y opts?)` | | |
| `ui-draw(ui cmd ...)` | | |

- **Button.** Clicked when the mouse is pressed and released on it (moving off
  before letting go cancels), or when confirm is pressed while it has the focus.
- **Toggle.** A checkbox with a label to its right; the whole rect is clickable.
  A click, confirm, left or right flips it.
- **Slider.** Drag it, scroll the wheel over it, or press left / right while it
  has the focus (held arrow keys repeat). `opts`: `"min"` (0), `"max"` (1) and
  `"step"` (`(max - min) / 20`). Values snap to `min + k * step`.
- **Text field.** One line. Click it, or move the focus to it, and type. It
  edits like a [text area](ui-fields.md#text-area) on one line: a cursor and a
  selection, left / right (ctrl: a word at a time; shift selects), home / end,
  backspace / delete (both repeat when held), ctrl+a, ctrl+c / ctrl+x (a
  `{"copy" text}` effect) and pasted text (line breaks become spaces). When the
  focus comes to the field (a click, tab, `ui-focus`, a `ui-modal`'s
  `"field"`), its whole text is selected, so a prefilled Rename or Save as field
  is replaced by the first key; a second click places the cursor. Only a fresh
  ui's first frame skips this, so `ui-new({"focus" id})` starts with the cursor
  at the end. Tab and other control characters are dropped. `opts`: `"max"`
  (longest length), `"placeholder"` (dim text while empty and not focused) and
  `"pad"` (8). Enter emits `"submit"` and keeps the focus. The view scrolls to
  keep the cursor in the box. A tap, click or pad-a on the focused field opens
  the system's on-screen keyboard (Steam's, in Steam Deck Game Mode; see the
  `screen-keyboard` effect), and leaving the field closes it; moving the focus
  to it with the pad doesn't, so a pad player can move past it.
- **Menu.** A vertical list of items, one row each. An item is a string or a map
  `{"label" "..." "image" sprite "region" name "note" "dimmer second line"
  "disabled" true "rich" true}`: the picture sits at the left (`opts` `"icon-size"`
  sets its side), the note is a dimmer line under the label, and a disabled item is
  drawn dim, skipped by up / down, never highlighted by the mouse and never chosen.
  With only strings the rect's height is split evenly; with a map (or `opts`
  `"rich"`) each row is as tall as its content, from the top. The highlight follows
  the mouse when it moves, and up / down while the menu has the focus, wrapping at
  the ends. A click on a row or confirm emits `"choose"` with the index. The menu
  keeps its highlight in the ui, so you don't have to. `opts`: `"selected"` (the
  first highlight, 0), `"align"` (`"left"` or `"center"`) and `"rich"`.
- **Rich labels.** `"rich" true` in a button's `opts` (or a menu's, or on one menu
  item) lays the label out with [rich text](rich.md) markup
  (`"Give [color=red]blood[/color]"`) in the theme's font, size and text colour (dim
  when disabled), wrapped to the widget. The draw command is a rich-text group that
  also carries `"label"`, the label without its tags (`rich-plain`), for anything
  that reads labels. `opts` may also pass `"binds"`, `"icons"` and `"tags"` as for
  `rich-text`. Layouts are cached, so a rich label costs the drawing only.
- **Label.** Text at `x`, `y` in the theme's font: `opts` may set `"color"` (a
  colour, or the name of a theme colour such as `"dim"` or `"accent"`, so it follows
  the theme), `"font"`, `"size"`, `"align"` (then `x` is the anchor, as in the text command),
  `"outline"` (`[width color]`) and `"shadow"` (`[dx dy color]`, over the theme's
  `label-shadow`; `nil` turns it off), as in the text command.
- **ui-draw** adds your own draw commands between widgets, for panels or icons.

Every widget's `opts` may also set `"disabled"` (drawn dim, ignores input and is
skipped by the focus), `"font"` and `"size"` (over the theme), `"color"` (the fill),
`"pad"` (the text's inside margin, 8) and `"nav"` (the widget the arrows go to,
per side; see [Focus and keys](#focus-and-keys)).

## Reading what happened

| Function | What it does |
| --- | --- |
| `ui-clicked?(ui id)`, `ui-changed?(ui id)`, `ui-submitted?(ui id)` | True for an event in this frame. |
| `ui-chosen(ui id)` | The index a menu chose this frame, or nil. |
| `ui-value(ui id default)` | The widget's value after this frame (the new value of a toggle, slider or text field, a menu's highlight), or `default` when the widget wasn't called. |
| `ui-events(ui)` | Lists the frame's events as `{"id" "type" "value"}`, in order. `ui-event(ui id type)` finds one. |
| `ui-focused?(ui id)`, `ui-focus(ui id)` | Read and set the focus, for example to put it on the first widget of a page you just opened (`nil` clears it). |

Events and values belong to the frame that made them, so read them in the same
update, after `ui-end`.

## Focus and keys

The focus is the widget that the keyboard and gamepad act on. It shows as an
outline. `ui-binds` names the keys, in the same form as `default-actions`:

| Action | Keys | Does |
|---|---|---|
| `next` / `prev` | down / up, the d-pad, the left stick | move the focus to the nearest widget below / above |
| `left` / `right` | arrows, the d-pad, the left stick | move a slider, flip a toggle; on other widgets, move the focus left / right |
| `confirm` | enter, space, `pad-a` | press a button, flip a toggle, choose in a menu |
| `cancel` | escape, `pad-b` | close a popup menu, dropdown, colour picker or modal, drop a drag, stop typing a number |

The arrows (and the d-pad and left stick) move the focus by position: to the
nearest widget in that direction, by the rects of the previous frame. A widget
that overlaps the focused one across the move wins over a closer one off to
the side. When nothing is that way, down / up go to the next / previous widget
in call order, wrapping, and left / right leave the focus where it is. To pick
a neighbour yourself, give a widget `"nav"` in its `opts`, for example
`{"nav" {"down" "quit" "right" "volume"}}`: that side goes to the named widget
while it is on screen and enabled (the rest still go by position).

Widgets that use left / right themselves keep them while they have the focus:
sliders, toggles, text and number fields, dropdowns, tabs, collapsing panels,
and menus, lists and trees. Reach the widget beside them with tab, or with
up / down first.

Tab moves the focus forward and shift-tab back in call order, wrapping, always. A focused menu keeps
up / down for its rows, so tab leaves it (so do an open dropdown and a text area from [ui
fields](ui-fields.md): any widget registered with the kind `"menu"`). With no focus, the first
`next` focuses the first widget and the first `prev` the last one; left / right do nothing. Clicking
a widget focuses it; clicking outside every widget keeps the focus, except on a text field or text
area, which loses it (so typing stops). The key press that moves the focus is not also given to the
widget that receives it. Both the tab order (the call order) and the arrow moves (the rects) come
from the previous frame, so they follow your layout without any setup.

To change keys, pass `"binds"` to `ui-new`:
`ui-new({"binds" {"confirm" ["enter" "pad-a"]}})` takes space off confirm.

## Theme

`ui-theme` holds the colours (`text dim bg hover press accent focus field`) and the
text settings `font` (nil for the 8px bitmap font) and `size`. `label-shadow`
(`[dx dy color]`, nil by default) puts a drop shadow under every `ui-label`, for
labels drawn over a busy game. Pass changes to
`ui-new`: `ui-new({"theme" {"font" "outfit" "size" 20 "accent" "#7cc4ff" "label-shadow" [2 2 "#000000a0"]}})`.
Labels are centred with `text-width` / `text-height` from the [text](text.md)
module, so TTF fonts line up too.

For accessibility (see [docs/accessibility.md](../accessibility.md)):

- `text-scale` (1) multiplies the size of every text the widgets and labels draw.
  `ui-em(ui px)` is `px` times it, for rects that hold text, and `ui-text-scale(ui)`
  reads it.
- `border` (nil) is a colour drawn around buttons, toggles, slider knobs and menus
  (`dim` while disabled); `focus-line` (2) is the focus ring's width.
- `ui-theme-high-contrast` sets them all: white on black, white borders, a yellow
  accent and a 3 px cyan focus ring, every text at 7:1 or more. Merge your font over it:
  `ui-new({"theme" merge(ui-theme-high-contrast {"font" "outfit" "size" 20})})`.
- `ui-set-theme(ui theme)` changes the theme of a running ui (merged over `ui-theme`,
  as in `ui-new`), for a settings screen. It shows from the next frame.
- `ui-theme-color(ui c)` is the theme's colour named `c` (`"dim"`, `"bg"`, or a key the
  game added), or `c` itself: for your own draw commands next to the widgets.

Panels and buttons can be drawn from art instead of flat colours: set
`"panel-sprite"` (a panel's body, see [ui layout](ui-layout.md)) and
`"button-sprite"` to a sprite command, usually an atlas region with a
[`slice`](../drawing.md#nine-slice-and-repeating-sprites) so its corners stay sharp at any
size. The ui adds `x y w h`. For buttons, `"hover"`, `"press"` and `"off"` name the
region to show in that state (the sprite's `"region"` otherwise). A widget's own
`"color"` option still draws a plain rect.

```yaml
skin =::
  panel-sprite: {sprite: ui, region: panel}
  button-sprite: {sprite: ui, region: btn, hover: btn-hover, press: btn-down}
```

`examples/games/skyline` uses this theme.

## Popups, effects and the cursor

These are for widget modules such as [ui fields](ui-fields.md), and for your own
widgets.

| Function | What it does |
| --- | --- |
| `ui-overlay(ui cmd ...)` | Adds draw commands that `ui-view` puts after every widget of the frame: open dropdowns, pickers, tooltips. |
| `ui-block(ui id rect)` | Marks a popup for the next frame: there the mouse only reaches widget `id` and widgets whose id starts with `id + "/"` (its parts), so a click or the wheel in an open list doesn't reach a widget underneath, and a press inside it doesn't drop the focus. Call it every frame the popup is open. |
| `ui-over?(ui)` | True when the mouse is over a widget, or a `ui-block` rect so far this frame, and `ui-claimed?(ui)` when this frame's press landed on a widget. Ask after the HUD's widgets and before `ui-end`, then keep the click from the game under it: `when(not(ui-over?(ui)) place-tower(s))`. |
| `ui-effect(ui e)` | Asks for an effect, such as `{"copy" text}`, and `ui-effects(ui)` lists the frame's. Return them from `update`: `apply(fx s ui-effects(ui))`. In a turn-based game, a frame with events also asks for `{"update-again" true}`, so the widgets show what the events changed at once instead of on the next key or mouse move. |
| `ui-cursor(ui name)` | Asks for a mouse cursor shape for this frame (the last call wins). When the shape changes, `ui-end` adds a `{"cursor" name}` effect, and `"default"` when nothing asked. |
