# credits: a credits screen with every licence

A credits screen, like the "Licenses" or "Open source notices" page in phone
apps: a list of everything the game ships with, and the selected entry's
licence and full text beside it. Many of the licences a game is built on (MIT,
Apache-2.0, the font licences) ask for their notices to travel with it, and this
shows them in one line of UI. The editor's Aa menu has the same view under
**Third-party notices**. The code is in [`plugins/credits/`](../../plugins/credits/).

```yaml
defn config():
  title: My Game
  engine: "0.2"
  requires: [credits]

defn update(s in):
  ui =: ui-begin(s.ui in)
  ui =: credits-view(ui "credits" [20 60 600 300] s.credits)
  ui =: ui-end(ui)
  s =: assoc(s "ui" ui "credits" ui-value(ui "credits" s.credits))
  apply: fx s ui-effects(ui)
```

`examples/games/widgets` has a Credits page built this way.

## What it lists

In this order:

1. **The game's own credits**, from `opts` `"own"`: `[{"name" "license" "version" "text"}]`,
   such as the art and fonts the game uses.
2. **The game's packages that name a licence** in their `plugin.yaml`
   (`license:`), with the text of their `license_file:`, which the view reads
   from `plugins/<name>/` ([docs/plugins.md](../plugins.md#the-manifest)).
3. **GAY Engine** itself: its version, MIT, and its LICENSE.
4. **The native plugins** compiled into the engine, with each one's version,
   licence and notice (including an app's own, [docs/plugins.md](../plugins.md#a-plugin-of-your-own)).
5. **Every Rust crate** in the engine, with the text of each licence file it ships.
6. **Other third-party parts**: the editor's fonts on the desktop, js-yaml in the browser.

Steps 3 to 6 come from `engine://notices.yaml` ([fs](../prelude/fs.md#the-engines-own-files-engine)):
the desktop part on the desktop and the web export's part in the browser
(`env.platform`), so what a player sees is what that build contains.

## The view

`credits-view(ui id r value opts?)` draws the list on the left of `r` and the
selected entry's text on the right, wrapped to the pane, in a scroll view.
It's a widget like the [ui lists](../prelude/ui-lists.md): `value` is what it
gave last time (nil at first), and `ui-value(ui id value)` is the new one, which
holds only the selection and the scroll. The list takes the mouse and the keys
like `ui-list` (its id is `id + "/list"`, for `ui-focus`); the text scrolls
with the wheel, and with page up / page down while the list has the keys.

- The first time it's drawn, it asks for the notices with an `fs` read, so
  return `ui-effects(ui)` from `update`. It shows "Loading..." until the answer
  comes, a frame later. `credits-load()` is that effect, if you'd rather read the
  notices from `init`.
- The notices file is over a megabyte, so the view keeps it outside the game's
  state (saves, replays and rollback don't carry it). Set the value back to nil
  when the player leaves the page.
- `opts`: `"own"` (above), `"split"` (the list's share of the width, 0.4),
  `"row"` (the list's row height) and `"section"` (`"native"` or `"web"`, to show
  the other build's list).

## Building your own

The view is built from pure functions you can use for a screen of your own:

| Function | What it does |
| --- | --- |
| `credits-entries(notices section opts?)` | The entries, each `{"id" "kind" "name" "version" "license" "repository" "texts"}`, where `kind` is `own`, `package`, `engine`, `plugin`, `crate` or `other` and `texts` is a list of `[title text]` pairs. `notices` is `engine://notices.yaml` read as YAML. `opts`: `"own"`, `"packages"` (`{name manifest}`; `credits-packages()` gives the game's) and `"package-texts"` (`{name text}`). |
| `credits-label(entry)` | `"name version  ·  licence"`. |
| `credits-text(entry)` | The label, repository and every licence text. |
| `credits-reflow(text)` | Joins the lines of each paragraph of a text wrapped for 80 columns, so it wraps to any width. A line that starts a list item (`1.`, `(a)`, `-`) keeps its own line, and a paragraph that looks like a table (a gap of three spaces inside a line) stays as it is. |
