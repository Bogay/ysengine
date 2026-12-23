**GAYtekeeper** (`examples/server/gaytekeeper`): a merge queue for a GitHub repository, on
gay-server or Workers, run by comments as Rust's bors is. `gaytekeeper r+` on a pull request from
someone with write access tests it on top of the newest `main` and merges it when that is green;
there are `r-`, `retry`, `p=5` and `try` too.
