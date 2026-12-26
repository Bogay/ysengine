# Accessibility

What the engine gives a game for players who need bigger text, stronger contrast or other
keys, and what the editor offers its own users. Screen readers and text to speech are not
covered yet.

## Text size

The [ui](prelude/ui.md) kit's theme has a `text-scale` (1 by default). Every text a widget
draws, and every `ui-label`, is drawn at its size times this, and measured the same way, so
centring, wrapping (`text-wrap` with `ui-impl-text-opts(ui {})`) and the text fields'
scrolling stay right.

The widgets sit in rects the game chooses, so make the rects grow with the text:
`ui-em(ui px)` is `px` times the text scale.

```yaml
defn row-y(ui i): 70 + (i * ui-em(ui 38))

defn settings-ui(s ui):
  ui =: ui-label(ui "Text size" 40 row-y(ui 0))
  ui =: ui-slider(ui "text" vector(200 row-y(ui 0) 260 ui-em(ui 30)) s.text {"min" 1 "max" 1.5 "step" 0.25})
  ui-button: ui "back" vector(40 row-y(ui 2) 140 ui-em(ui 30)) "Back"
```

Change it while the game runs with `ui-set-theme(ui theme)`, which merges `theme` over
`ui-theme` as `ui-new` does. The new size shows from the next frame. A fixed-size canvas
has only so much room: check the pages at the biggest scale you offer (1.5 is a good top
for a 640x400 game).

## High contrast

`ui-theme-high-contrast` is a theme: white text on black, a white `border` around every
button, toggle, slider knob and menu, a yellow accent and a 3 px cyan focus ring. Every
text colour is at least 7:1 against every fill it sits on (WCAG AAA). Merge your font over
it:

```yaml
defn theme(s):
  merge: if(s.contrast ui-theme-high-contrast {}) {"font" "outfit" "size" 20 "text-scale" s.text}

# in update, after the settings changed
ui =: ui-set-theme(ui theme(s))
```

Three theme keys do the work, and any theme can set them: `border` (a colour, or nil for
none; disabled widgets get the `dim` colour), `focus-line` (the focus ring's width, 2 by
default) and the colours themselves.

Your own text should follow the theme too: a `ui-label`'s `"color"` may name a theme
colour, `{"color" "dim"}` or `"accent"`, and `ui-theme-color(ui "dim")` gives it for your
own draw commands. A theme can carry colours of the game's own (the editor adds `faint`).
The theme can't change the window's `background`, so draw a full-screen rect in the
theme's `bg` first while high contrast is on.

Beyond the theme, don't let colour alone carry meaning: a selected row is also marked
(`> `), an error also says so in words.

## Zoom (resizable games)

A game with `window: {resizable: true}` draws to whatever the window holds, one logical pixel per
display point. The `{"content-scale" 1.5}` effect zooms it: the canvas becomes the window
divided by 1.5, and everything, text, widgets and the mouse, scales together, as a
browser's zoom does. Values go from 0.5 to 4; 1 is the normal size. It is honoured from
`init` too, so a saved zoom comes back at the start. Fixed-size games (`resizable: false`)
and `scale: integer` ignore it: they already fill the window. Use the text scale there.

## Rebinding keys

Every key a game reads through actions can be moved by the player. The pieces are in
[input](prelude/input.md):

1. Keep the bindings in the state: `input-binds(env)` reads `input.yaml` and the player's
   saved rebinds (see [the input actions file](prelude/input.md#the-input-actions-file)).
2. Read keys through actions: `input-actions(in s.binds s.act)`, not `in.pressed.space`.
3. Offer a rebinding menu: `ui-rebind-list(ui id rect binds)` (see
   [Rebinding menus](prelude/input.md#rebinding-menus)) shows each action and its keys;
   click one and press the new key. Keys, mouse buttons and pad buttons all bind.
4. Save on `"change"`: `fx(s input-save-binds(binds env))`. The next start reads them back.

`examples/games/inputs` does all four (R opens its rebinding screen). A one-handed player, or one
with a different keyboard layout, can then put every action where they can reach it. Pads
and touch controls are bound the same way.

## Saving the settings

Keep the player's choices in a save slot, the same as the volume:

```yaml
defn init(env):
  prefs =: get-in(env ["saves" "prefs"]) || {"text" 1 "contrast" false}
  hash-map: "prefs" prefs "ui" ui-new({"theme" theme(prefs)})

# when a setting changes
fx(s {"save" prefs "slot" "prefs"})
```

## In the editor

The **Aa** button at the right end of the editor's toolbar opens a menu: **Zoom in**,
**Zoom out** and **Actual size** (100% to 200%, with `content-scale`), **High
contrast** and **CJK font**. The editor's own fonts have no CJK characters, so names such
as `主人公` are drawn with a CJK font the system has (the `font-fallback` effect; in the
browser, the browser's fonts). **CJK font** steps through the style of that font: Auto
(the `--locale` language, else the system's on Linux and the browser's in the browser, else
simplified Chinese), 简体中文, 繁體中文, 日本語 and 한국어, since Han characters look
different in each. A desktop with no CJK font installed (some Linux installs) prints
`font-fallback: no CJK font is installed` and still shows boxes; installing Noto Sans CJK
fixes it. The choice is the user's, not the folder's: it is kept in the editor's own
save slot, in the user's data folder (`GAY Engine editor/saves` under `~/.local/share` on
Linux, `~/Library/Application Support` on macOS, `%APPDATA%` on Windows), or in the page's
storage in the browser, and comes back the next time the editor starts.

## Example

`examples/games/widgets` has an Accessibility page (from its title menu) with a text size slider
and a high-contrast toggle; its title, settings and play pages size their rows with
`ui-em`.
