# Tables

`table` is a [native plugin](plugins.md#native-plugins): functions written in Rust and
built into the engine that read CSV text into a table, then filter, sort, summarise,
group and bin it, answering in the same update. It is for data tools made with the
engine (a data explorer, a balance sheet for a game's items, a leaderboard browser) and
for games that keep big tables in `data/`. CSV is read with the [csv](https://crates.io/crates/csv)
crate: quoted fields, quotes inside them, line breaks inside them and any one-character
separator.

```yaml
defn config():
  requires: [table]

defn update(s in):
  t =: table-csv(fs-text(in "f"))                   # or table-of(env.data.items)
  idx =: table-query(t {"where" [["pop" ">" 1000]] "sort" ["pop" "desc"]})
  rows =: table-page(t idx 0 30)                     # 30 rows of display text
  st =: table-stats(t "pop" idx)                     # count, mean, median, top values ...
  bars =: table-group(t idx "region" {"value" "pop" "agg" "sum" "limit" 10})
  ...
```

The [Siftglass](https://github.com/Bogay/gay-engine-examples/tree/main/siftglass) example
is a whole data explorer built on it.

## The table

A table is a plain map, so it goes in the state, prints, saves and can be read by YS:

```yaml
"columns" ["city" "pop" "coast" "founded"]   # names, in order
"types"   ["text" "number" "bool" "date"]    # each column's type
"data"    [["Aster" ...] [1200 ...] ...]     # one vector of values per column
"rows"    4
```

Each column's type is worked out from all its values:

| Type | When |
| --- | --- |
| `number` | every value is a number. In CSV: an optional sign, digits with at most one point and an optional exponent (`-2.5`, `1e3`); not `inf`, `NaN`, `0x10` or `1,000`. Whole numbers stay integers. |
| `bool` | every value is `true` or `false` (any case in CSV) |
| `date` | every value is text that starts `YYYY-MM-DD`, alone or followed by a time (`2025-03-01T10:00`). Kept as text, which sorts by date |
| `text` | anything else, including a column that mixes types: then every value is its text |
| `empty` | no values at all |

A missing value (an empty CSV field, `nil` or a key a record lacks) is `nil` in any column.

Functions that pick rows answer an **index vector**, the row numbers in order (`[3 0 7]`).
The others take one, or `nil` for every row, so a query is worked out once and every view
of it reuses it. A column is named by its name or its position.

## Reading

| Function | Gives |
| --- | --- |
| `table-csv(text opts?)` | the table of CSV (or TSV) text. `opts`: `"sep"` (one character, `"tab"` for a tab; by default the one of `, ; tab \|` the first line has most of), `"header"` (`true`: the first line names the columns; `false`: they are `column 1`, `column 2`, ...), `"limit"` (read at most this many rows). Blank lines are skipped and a leading byte-order mark dropped. A row with fewer fields has `nil` in the rest; one with more adds columns. Blank names become `column N` and repeated ones `name 2`. |
| `table-of(data)` | the table of YS data: **records**, a vector of maps (`env.data.items`, a JSON file): their keys are the columns, in the order they first appear; **rows**, a vector of vectors whose first one holds the names; or **columns**, a map of name to vector. A value that is a map or a vector becomes its printed text. |

Errors name the function and what was wrong, as any YS error does, so a data tool can
`try` them and show the message.

## Picking rows

`table-query(t q)` gives the index vector of the rows that pass `q`'s filters and search,
in its sort order. Every key of `q` is optional:

| Key | |
| --- | --- |
| `"where"` | filters, all of which a row must pass: `[[column op value] ...]` |
| `"search"` | text that some column's value must contain, ignoring case |
| `"sort"` | `["col" "desc"]` (or `"asc"`), a vector of those for ties, or just a column's name. The sort is stable; missing values go last either way |
| `"rows"` | an index vector to start from instead of every row (to query a query) |
| `"limit"` | keep at most this many |

The ops:

| Op | Keeps rows whose value |
| --- | --- |
| `=` `!=` | equals the value: numbers by value (`"10"` equals `10` in a number column), text ignoring case |
| `<` `<=` `>` `>=` | is less or more: numbers against numbers, text against text (dates as text sort by date); a missing value never passes |
| `contains` `!contains` | holds the value's text, ignoring case (`!contains` keeps missing values) |
| `starts` `ends` | starts or ends with it, ignoring case (`["date" "starts" "2025-03"]` is March) |
| `empty` `!empty` | is missing, or isn't (no value needed: `["rating" "empty"]`) |
| `in` | equals any of a vector of values: `["town" "in" ["Ash" "Bay"]]` |

## Showing rows

| Function | Gives |
| --- | --- |
| `table-page(t idx from n cols?)` | `n` rows of `idx` from position `from`, each a vector of display strings (of `cols`, or every column). Only those rows are looked at, so a page of a table of 200,000 rows costs what one of 20 does: ask for the rows on screen. |
| `table-row(t i)` | row `i` as a map of column name to value |
| `table-column(t col idx?)` | one column's values for the rows in `idx` |
| `table-text(v)` | a value as `table-page` shows it: whole numbers as they are, others to at most 4 decimals, `nil` as `""` |
| `table-csv-out(t idx cols?)` | the rows as CSV text with a header line, for an `fs` write. Numbers are written in full, so the file reads back to the same table |

## Summaries and charts

| Function | Gives |
| --- | --- |
| `table-stats(t col idx?)` | `column`, `type`, `rows`, `count` (values), `missing`, `unique`, `min`, `max` and `top` (the 5 most common values, `[[value count] ...]`); for numbers also `sum`, `mean`, `std` (the sample standard deviation), `median`, `q1` and `q3` (quartiles between the two nearest values, as a spreadsheet's QUARTILE.INC) |
| `table-group(t idx by opts?)` | the rows grouped by a column: `{"keys" [...] "counts" [...] "values" [...] "other" ...}`. `opts`: `"agg"` (`count`, the default, `sum`, `mean`, `median`, `min`, `max`) of the column `"value"`; `"prefix"` groups by the first n characters (`7` turns dates into months, `4` into years); `"sort"`: `"key"` (the default for number, date and bool columns, and with a prefix), `"value"` (biggest first, the default for text) or `"count"`; `"limit"` keeps that many groups and sums up the rest in `"other"` (`{"groups" "count" "value"}`, `nil` without a limit). Keys are display text, `nil` for the rows without a value. |
| `table-hist(t col idx opts?)` | a histogram of a number column: `{"edges" [...] "counts" [...] "min" "max" "outside"}`, `"bins"` (20) equal-width bins from `"min"` to `"max"` (the column's, or the ones given; values outside them are counted in `outside`) |
| `table-xy(t idx x y opts?)` | the rows' points of two number columns, for a scatter or a line: `{"xs" "ys" "rows" "total" "min-x" "max-x" "min-y" "max-y"}`. Rows missing either are left out. `"sort" true` sorts them by x; `"max"` (5,000) keeps that many, evenly spaced, the first and last always in |

## Speed

In a release build on a Linux x86_64 cloud container (one core), a CSV of 200,000 rows and
10 columns (12 MB):

| Call | Time |
| --- | --- |
| `table-csv` | 0.3 s |
| `table-query` with one number filter | 12 ms |
| `table-query` sorting by a number / text column | 28 / 40 ms |
| `table-query` with a search | 27 ms |
| `table-stats` of a number / text column | 28 / 53 ms |
| `table-group` by month with a mean | 32 ms |
| `table-hist`, `table-xy` | 3 ms |
| `table-page` of 30 rows | 0.1 ms |
| `table-csv-out` of 125,000 rows | 72 ms |

So keep the index vector, summaries and chart numbers in the state and work them out
again only when the query changes, and draw from the state.

## Rules

- **Pure.** No clocks, files or randomness of their own; sorts are stable, sums run in row
  order, and the maths is the same everywhere, so lockstep peers, replays and the browser
  agree.
- **Unknown option keys are errors**, so a misspelled `"seperator"` doesn't go unnoticed.
- **ysc only**, as for every native plugin: a game on `--runtime libys` that asks for it
  stops with a message that says so.
- CSV text is outside input: the fuzz case `csv` (crates/fuzz-cases) reads it, queries,
  summarises and writes it back.
