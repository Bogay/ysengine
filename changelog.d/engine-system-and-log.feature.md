**The machine and the log, for a bug report.** A game can read `engine://system.yaml` (engine
version, operating system, GPU and driver, window size, language) and `engine://log.txt` (the last
2000 lines of its log and of the engine's messages, from the renderer, the sound and online play
too). Neither names the player or the computer. A sandboxed game reads them only with
`--allow capture` ([docs/prelude/fs.md](docs/prelude/fs.md#the-engines-own-files-engine)).
