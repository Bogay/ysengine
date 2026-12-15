# Yarn Spinner's test scripts

The `.yarn` scripts and `.testplan` files here are Yarn Spinner's own test
cases, copied unchanged from `Tests/TestCases/` of
[YarnSpinnerTool/YarnSpinner](https://github.com/YarnSpinnerTool/YarnSpinner)
at commit `96a0e53835d6224cedeacb29f893fc9f8c293138` (2026-11-29), under the
MIT licence in [LICENSE](LICENSE). Left out: `Duplicates/` and
`VeryLargeFileOfVariables` (6.7 MB of load-test text).

- `crates/gay-yarn/tests/scripts.rs` compiles every script here (each must
  compile) and every one in `ParseFailures/` (each must fail).
- `crates/gay/tests/yarn.rs` plays each `.testplan` through the yarn package's runner,
  as Yarn Spinner's own test harness does.

A `.testplan` lists what the dialogue shows: `line:`, `option:` (with
`[disabled]`), `command:`, then `select: n` (1-based; 0 when every option was
unavailable, so the dialogue moved on), `set: $var = value` before a run,
`node:`/`start:` to start somewhere other than `Start`, `saliency:` for how
line and node groups choose, `stop` at the end, and `---` between runs that
share their variables and visit counts.
