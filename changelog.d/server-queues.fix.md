**gay-server's queues have limits.** A request that nobody waits for any more no longer runs, and an
isolate with 1,000 requests waiting answers the next with a 503. A socket that sends faster than its
actor runs is read again once the actor has caught up, one told to close has 30 seconds to take what
it was sent, and a replay shares the log's memory. A WebTransport connection has 10 seconds to ask for
a session and at most 32 streams at once, and one that doesn't take its messages is closed. The relay
keeps 32 MB of inputs a room (it was 64) and 1 GB together (512 MB), and takes 16 connections to rooms
from one address (32) ([docs/server.md](docs/server.md), [docs/multiplayer.md](docs/multiplayer.md)).
