# lang: translations

A game keeps its text in string tables, one file per language, and `tr` looks a key up in the
player's language. `examples/games/polyglot` shows everything on this page. The code is in
[`crates/gay-core/prelude/76-lang.ys`](../../crates/gay-core/prelude/76-lang.ys).

## String tables: `lang/<locale>.yaml`

One YAML map per language in the game's `lang/` folder, named by its code:
`lang/en.yaml`, `lang/ja.yaml`, `lang/pt-BR.yaml`, `lang/zh-TW.yaml`.

```yaml
# lang/en.yaml
lang:
  name: English         # the language's own name, for a language menu
title: Polyglot
menu:
  start: Start          # the key is "menu.start"
  quit: Quit
greeting: Hello, {name}!
coins:                  # plural forms, picked by "n"
  '0': No coins yet
  one: '{n} coin'
  other: '{n} coins'
```

- Nested maps join their keys with dots: `menu: {start: Start}` is the key
  `"menu.start"`. Writing `menu.start: Start` gives the same key.
- `{name}` is a placeholder that `tr`'s arguments fill.
- A map whose keys are only `zero`, `one`, `two`, `few`, `many`, `other` or
  whole numbers, with `other` among them, is a set of plural forms (below).
- Numbers and other plain values become text. Quote text that YAML would read
  as something else (`'{n} coin'`, `'Language:'`).

The files reload while the game runs, like scene files, and the text changes on
the next frame (the state is untouched). They go into bundles and the browser
build the same way.

Set the game's own language, the one every key has, in `config()`:

```yaml
defn config()::
  default-locale: en
```

A key missing from the player's language falls back to this one, and a key that
neither has shows as the key itself, so a missing string is easy to spot. Without
`default-locale`, `en` is used when the game has it, else the first file by name.

## Which language

The engine picks the closest table to what the player wants:

- on the desktop, `--locale CODE` (`--locale es` or a list, `--locale pt-BR,en`),
  else the system's language (`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`:
  `zh_TW.UTF-8` is `zh-TW`). `shot`, `test` and `dump` ignore the system, so their
  output is the same on every machine; give them `--locale` to check a language.
  A recording keeps the languages it was made in, and `replay` and
  `shot --input` play it back in them;
- in the browser, `?locale=es` on the page, else the browser's languages.

For each wanted code it tries the same code (any case, `_` or `-`), then the bare
language (`pt` for `pt-BR`), then any table of that language (`pt-PT` for
`pt-BR`). If none matches, it uses `default-locale`.

## Functions

- `tr(key & args)`: the text for `key`. Arguments, as pairs or one map, fill
  the placeholders; a placeholder without a value stays as it is.

  ```yaml
  tr("menu.start")                 # "Start"
  tr("greeting" "name" s.name)     # "Hello, Ana!"
  tr("greeting" {"name" s.name})   # the same
  tr("coins" "n" s.coins)          # "No coins yet", "1 coin", "5 coins"
  ```

| Function | What it does |
| --- | --- |
| `tr?(key)` | Does the language in use (or the default) have `key`? |
| `locale()` | The code in use, such as `"pt-BR"`, or nil when the game has no `lang/` folder. |
| `locales()` | Every language the game has, sorted. |
| `locale-name(code)` | The language's own name (`lang.name` in its file), else the code. For a language menu: `mapv(locale-name locales())`. |
| `set-locale(code)` | The effect that switches the language (picked as above); `set-locale(nil)` goes back to the system's. |
| `lang-missing()` | The keys each language lacks that the default has, `{"de" ["menu.quit"]}`: a translator's to-do list. The editor's Assets tool shows the same list in its **Text** tab and adds translations from there ([editor](../editor.md)). |

## Plural forms

With an `"n"` argument and an entry of plural forms, `tr` takes, in order: the
form for that exact number (`'0'`, `'12'`), `zero` for 0, `one` for 1, `two` for
2, then `other`. That covers English-like rules and languages without plurals
(write only `other`). For other rules write the numbers that differ, as French
does for 0:

```yaml
# lang/fr.yaml
coins:
  zero: '{n} pièce'
  one: '{n} pièce'
  other: '{n} pièces'
```

## The player's setting

The language is the player's setting, like the volume: it lives in the engine,
not in the state, and survives a hot reload. Save the choice and set it again
from `init`, which may return the effect:

```yaml
SETTINGS =:: {"locale": null}

defn init(env):
  settings =: load-save(env SETTINGS "settings")
  s =: hash-map("settings" settings)
  if settings.locale:
    then: fx(s set-locale(settings.locale))
    else: s

defn update(s in):
  # a language menu
  c =: ui-chosen(ui "langs")
  if c:
    then:
      st =: assoc(s.settings "locale" get(locales() c))
      =>: fx(assoc(s "settings" st) set-locale(st.locale) save-effect(st "settings"))
    else: s
```

## Text that isn't Latin

Draw Chinese, Japanese, Korean or other scripts with a TTF font that has them, in
`assets/` (the built-in bitmap font is ASCII). `text-width` and the ui kit measure
them exactly. A language can use its own font: keep the font name in the table
(`font: notosans-jp`) and read it with `tr("font")`.

## Online games

`tr` reads the engine's language, not the state, so two players can play in
different languages. Keep translated text out of the state: call `tr` in `view`,
and keep keys, not text, in the state. The [ui](ui.md) kit is the exception to
watch: it keeps its draw list, labels included, in the state, so ui widgets with
`tr` labels in a shared online state differ between players and desync checks
report it. `set-locale` from `update` runs on every machine in the game, so
return it only for the local player's own input (`env.net.me`), as with
`set-volume`.

## Rich text in strings

A string may hold [rich text](rich.md) tags, `'Press [key jump] to [color=gold]jump[/color]'`,
which `rich-text` draws after `tr` fills the placeholders. Quote a value that
starts with `[`, and pass a player's name through `rich-escape` before it goes
into a placeholder, so brackets in it show as typed.
