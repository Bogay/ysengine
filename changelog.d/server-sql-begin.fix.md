**An `sql` that opens a transaction no longer catches other requests' writes.** On gay-server a
`BEGIN` stayed open on a connection that later requests share, and what they wrote was never
committed. It is now rolled back and answers `"ok" false`; use `sql-batch`
([docs/server.md](docs/server.md)).
