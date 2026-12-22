# fmt: numbers and times as text

Numbers and times as text, for HUDs, menus and score screens. They use plain arithmetic
rather than `format`, so the same number gives the same text on every machine.
The code is in [`crates/gay-core/prelude/16-fmt.ys`](../../crates/gay-core/prelude/16-fmt.ys).

```yaml
defn hud(s)::
- text:: str("TIME " fmt-time(s.t))           # TIME 1:23
  x: 16
  y: 16
- text:: str("SCORE " fmt-int(s.score))       # SCORE 12,345
  x: 16
  y: 40
```

| Function | Example | What it does |
|---|---|---|
| `fmt-time(secs)`, `(secs digits)` | `fmt-time(83.4)` → `"1:23"`, `fmt-time(3725)` → `"1:02:05"`, `fmt-time(83.456 2)` → `"1:23.45"` | A clock: `m:ss`, or `h:mm:ss` from an hour up, with `digits` decimals on the seconds. Seconds are cut, not rounded, so a stopwatch never runs ahead; for a countdown pass `ceil(t)`, so it shows `0:01` until time is really up. |
| `fmt-int(x)`, `(x sep)` | `fmt-int(1234567)` → `"1,234,567"`, `fmt-int(1234567 " ")` → `"1 234 567"` | A whole number (rounded) with a separator every three digits. |
| `fmt-fixed(x digits)` | `fmt-fixed(3.14159 2)` → `"3.14"`, `fmt-fixed(2.5 2)` → `"2.50"` | Exactly `digits` decimals, rounded (halves away from zero). Never an exponent. |
| `fmt-pad(x width)`, `(x width ch)` | `fmt-pad(7 3 "0")` → `"007"` | `x` as text, padded on the left to `width` with `ch` (a space by default). |
| `fmt-percent(x)`, `(x digits)` | `fmt-percent(0.456)` → `"46%"` | `x` as a percentage, where 1 is 100%. |
| `fmt-signed(x)`, `(x digits)` | `fmt-signed(3)` → `"+3"`, `fmt-signed(-1.5 1)` → `"-1.5"` | With a `+` in front of positive numbers (damage numbers, stat changes). Zero has no sign. |
| `fmt-compact(x)` | `fmt-compact(12500)` → `"12.5K"`, `fmt-compact(3400000)` → `"3.4M"` | Big numbers short: K, M, B, T, with one decimal below 100 of a unit. Below 1000 it is a whole number, and a number that would round up to 1000 of a unit takes the next one (`999950` → `"1M"`). |
| `fmt-ordinal(n)` | `fmt-ordinal(22)` → `"22nd"` | English ordinals (1st, 2nd, 3rd, 11th ...). For other languages, use a [lang](lang.md) table. |

For text in other languages, put the formatted number into a string table entry:
`tr("hud.time" "time" fmt-time(s.t))`. `fmt-int` takes the thousands separator, so pass the
one the language uses (`fmt-int(s.score " ")` for French, `"."` for German). The
decimal point is always `.`; for a decimal comma, replace it:
`clojure::string/replace(fmt-fixed(x 2) "." ",")`.

Numbers go through 64-bit integers, so `fmt-fixed` and `fmt-int` work up to about
9×10¹⁸ (for `fmt-fixed`, divided by 10 for each decimal).
