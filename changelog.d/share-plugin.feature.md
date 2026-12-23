**`share` plugin: clips and bug reports from inside a game.** F9 sends the last seconds as a video and
F8 opens a report window with a screenshot, the system info, the log and the run's input recording,
each of which the player can leave out. They go to Discord webhooks given with `--server`, and a run
that stopped with an error is offered as a report at the next start. `examples/games/ledge` uses it
([docs/plugins/share.md](docs/plugins/share.md)). A server in config `servers` may be `null`, for an
address only `--server` gives, and `gay lint` warns about a webhook's address in the code
(`webhook-address`). Toggles under 24 px high show their mark.
