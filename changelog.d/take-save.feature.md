**A player's run as a recording.** With `take: true` in `config()`, a desktop run keeps its inputs
since the start, and `{"take" "save" "out" "user://bug.jsonl.gz"}` saves them as a recording that
`gay replay`, `shot`, `movie` and `bench` read ([docs/takes.md](docs/takes.md)). These commands now
read any `.jsonl.gz`, and warn when the game's code or data files changed since it was recorded.
