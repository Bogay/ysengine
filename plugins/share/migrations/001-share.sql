-- Reports on their way through a relay (plugins/share/server). state: open
-- (files may come), checking, sending (its files can be seen), done. busy:
-- when a finish took it, so two at once don't both send it.
CREATE TABLE share_reports (
  id TEXT PRIMARY KEY,
  created INTEGER NOT NULL,
  state TEXT NOT NULL DEFAULT 'open',
  busy INTEGER NOT NULL DEFAULT 0,
  open_key TEXT NOT NULL,
  hidden_key TEXT NOT NULL,
  data TEXT NOT NULL,
  url TEXT
);
CREATE INDEX share_reports_created ON share_reports (created);
CREATE INDEX share_reports_open ON share_reports (open_key);
CREATE INDEX share_reports_hidden ON share_reports (hidden_key);

-- What a report already sent (share-once), so sending it again after an
-- error goes on where it stopped.
CREATE TABLE share_sent (
  report TEXT NOT NULL,
  step TEXT NOT NULL,
  result TEXT NOT NULL,
  PRIMARY KEY (report, step)
);
