**A fuzz crash in CI can be reproduced from the run.** `cargo xtask fuzz` prints why a target
failed (the panic message, or libFuzzer's timeout or memory error) under its `FAIL` line, and the
`check-logs` artifact of a failed CI or release run keeps each target's log and
`fuzz/regressions/`, the crashing inputs.
