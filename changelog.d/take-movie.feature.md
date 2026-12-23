**Clips of the last seconds.** With `take: true`, `{"take" "movie" "out" "user://clip.mp4" "last" 20}`
renders the last seconds a player played as a video, in the background while the game goes on. When
such a game stops with an error, the engine leaves the error, the log and the run's recording in
`user://reports/pending/` for the game to offer to send ([docs/takes.md](docs/takes.md)).
