**The website has a launcher at `/play/`.** The Website workflow packs four example games as an
unsigned shelf at `/shelf/` (the examples' `gatehouse/make-shelf.sh`) and names it in
`/servers.json`; `/play/` shows the examples' Gatehouse, which reads that shelf and asks before it
runs each game in a sandboxed frame. It needs the galleries built on an engine with the browser
launcher (0.7.0, or `engine: source`).
