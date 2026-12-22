-- One row per player who pressed "quick match" (docs/plugins/quick-match.md).
CREATE TABLE quick_match_tickets (
  id TEXT PRIMARY KEY,
  mode TEXT NOT NULL,
  rating REAL NOT NULL,
  data TEXT NOT NULL,          -- JSON, for the app's own rule
  created INTEGER NOT NULL,    -- ms
  seen INTEGER NOT NULL,       -- ms: the player's last poll, to a few seconds
  room TEXT,                   -- NULL while waiting
  players INTEGER              -- how many share the room
);
CREATE INDEX quick_match_waiting ON quick_match_tickets (mode, seen) WHERE room IS NULL;
CREATE INDEX quick_match_seen ON quick_match_tickets (seen);
