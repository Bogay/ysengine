**Compare two engines' speed.** `gay bench --against ENGINE` measures another `gay` in the same run and
reports what got slower ([docs/performance.md](docs/performance.md#regression-check)). The committed
`perf/baseline-ysc.json` is gone, as one machine's numbers did not fit another; `--update` keeps your
own in `out/perf-baseline.json`.
