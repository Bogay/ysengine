//! Tables, a native plugin: read CSV text into columns, then filter, sort,
//! summarise, group and bin them in Rust, for data tools such as a data
//! explorer, a level-balance sheet or a leaderboard browser.
//!
//! ```yaml
//! t   =: table-csv(fs-text(in "f"))               # or table-of(env.data.items)
//! idx =: table-query(t {"where" [["pop" ">" 1000]] "sort" ["pop" "desc"]})
//! rows =: table-page(t idx 0 30)                    # 30 rows of display text
//! st  =: table-stats(t "pop" idx)                   # count, mean, median, top values...
//! bars =: table-group(t idx "region" {"value" "pop" "agg" "sum"})
//! ```
//!
//! A game asks for it with `requires: [table]`. A table is a plain YS map, so
//! it can go in the state, print, save and be read by YS:
//!
//! ```yaml
//! "columns" ["city" "pop" ...]     the column names, in order
//! "types"   ["text" "number" ...]  each column's type (below)
//! "data"    [[...] [...] ...]      one vector of values per column
//! "rows"    1234                   how many rows
//! ```
//!
//! A column is one of these types, worked out from its values:
//!
//! - `number`: every value is a number (ints stay ints when all are);
//! - `bool`: every value is `true` or `false`;
//! - `date`: every value is text that starts `YYYY-MM-DD` (kept as text,
//!   which sorts by date);
//! - `text`: anything else;
//! - `empty`: no values at all.
//!
//! A missing value (an empty CSV field, nil in a record) is nil in any column.
//!
//! The functions that pick rows answer an **index vector**, `[i ...]`, the row
//! numbers in order; the others take one (nil for every row), so a query is
//! worked out once and every view of it reuses it.
//!
//! Every function is pure: no clocks, files or randomness, sorts are stable,
//! sums run in row order, and the float maths is the same on every machine,
//! so lockstep peers, replays and the browser agree.

use gay_plugin::{NativeFunction, NativePlugin};

mod args;
pub mod lint;
mod query;
mod read;
mod summary;
mod values;

use query::{table_column, table_page, table_query, table_row};
use read::{table_csv, table_csv_out, table_of, table_text};
pub use read::{read_csv, table_of_fields};
use summary::{table_group, table_hist, table_stats, table_xy};
pub use values::{Kind, display, is_date, parse_number};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Table;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "table-csv",
        args: "text opts?",
        min_args: 1,
        doc: "CSV (or TSV) text as a table: columns typed number, bool, date or text. opts: sep, header, limit.",
        f: table_csv,
    },
    NativeFunction {
        name: "table-of",
        args: "data",
        min_args: 1,
        doc: "A table from records (a vector of maps), rows (a vector of vectors, the first one the names) or columns (a map of name to vector).",
        f: table_of,
    },
    NativeFunction {
        name: "table-query",
        args: "t q",
        min_args: 2,
        doc: "The index vector of the rows that pass q's where filters and search, in q's sort order.",
        f: table_query,
    },
    NativeFunction {
        name: "table-page",
        args: "t idx from n cols?",
        min_args: 4,
        doc: "n rows of idx from position from, each a vector of display strings (of cols, or every column).",
        f: table_page,
    },
    NativeFunction {
        name: "table-row",
        args: "t i",
        min_args: 2,
        doc: "Row i as a map of column name to value.",
        f: table_row,
    },
    NativeFunction {
        name: "table-column",
        args: "t col idx?",
        min_args: 2,
        doc: "The values of one column (a name or a position), for the rows in idx.",
        f: table_column,
    },
    NativeFunction {
        name: "table-stats",
        args: "t col idx?",
        min_args: 2,
        doc: "A column's summary over idx: count, missing, unique, min, max, top values; for numbers also sum, mean, std, median, q1, q3.",
        f: table_stats,
    },
    NativeFunction {
        name: "table-group",
        args: "t idx by opts?",
        min_args: 3,
        doc: "The rows grouped by a column: keys, counts and an aggregate (count, sum, mean, min, max, median) of opts value per group.",
        f: table_group,
    },
    NativeFunction {
        name: "table-hist",
        args: "t col idx opts?",
        min_args: 3,
        doc: "A histogram of a number column: bins equal-width bins from min to max, as edges and counts.",
        f: table_hist,
    },
    NativeFunction {
        name: "table-xy",
        args: "t idx x y opts?",
        min_args: 4,
        doc: "The points of two number columns, for a scatter or line chart: xs, ys, rows and their bounds; at most opts max points.",
        f: table_xy,
    },
    NativeFunction {
        name: "table-csv-out",
        args: "t idx cols?",
        min_args: 2,
        doc: "The rows in idx (and cols, or every column) as CSV text with a header line.",
        f: table_csv_out,
    },
    NativeFunction {
        name: "table-text",
        args: "v",
        min_args: 1,
        doc: "A value as table-page shows it: numbers to at most 4 decimals, nil as an empty string.",
        f: table_text,
    },
];

impl NativePlugin for Table {
    fn name(&self) -> &'static str {
        "table"
    }

    fn description(&self) -> &'static str {
        "Tables: CSV parsing, filters, sorting, statistics, grouping and histograms in Rust (table-csv, table-query, table-stats, ...)."
    }

    fn version(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_VERSION"))
    }

    fn license(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_LICENSE"))
    }

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
    }

    fn rules(&self) -> &'static [gay_plugin::NativeRule] {
        lint::RULES
    }
}

/// The functions that take an options map: which argument (from 0) and
/// the keys it may have. Also read by the lint rule `table/unknown-option`.
pub const OPTIONS: &[(&str, usize, &[&str])] = &[
    ("table-csv", 1, &["sep", "header", "limit"]),
    (
        "table-query",
        1,
        &["where", "search", "sort", "rows", "limit"],
    ),
    (
        "table-group",
        3,
        &["value", "agg", "sort", "limit", "prefix"],
    ),
    ("table-hist", 3, &["bins", "min", "max"]),
    ("table-xy", 4, &["max", "sort"]),
];

fn options_of(f: &str) -> &'static [&'static str] {
    OPTIONS
        .iter()
        .find(|(n, ..)| *n == f)
        .map_or(&[], |(_, _, k)| k)
}

#[cfg(test)]
mod tests;
