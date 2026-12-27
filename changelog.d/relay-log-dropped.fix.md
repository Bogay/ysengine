**The relay says so when it can't bring a player back.** In a long match whose input log went over
the relay's limit, a player who reconnected before the relay noticed the drop waited for ever, and
so did one who joined a room with open seats. Both are told now that the room has played too long,
a match with
fixed seats ends for the others, and one with open seats is listed as full
([docs/multiplayer.md](docs/multiplayer.md#rejoining)).
