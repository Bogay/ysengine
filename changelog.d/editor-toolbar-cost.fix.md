**The editor no longer works out its tool list many times a frame.** Each toolbar button
looked up every hook of every plugin for its tooltip, which took about 30 ms of every update
and made every tool feel slow, the Model tool most of all (#1266). `gay edit` also takes
`--profile`, `--profile-out`, `--flame` and `--trace`, to time the editor itself.
