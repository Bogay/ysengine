-- The registry package's tables (docs/packages/registry.md). Names are
-- unique whatever their case, so nobody can publish Trail beside trail.
CREATE TABLE registry_packages (
  name TEXT PRIMARY KEY COLLATE NOCASE,
  description TEXT,
  created INTEGER NOT NULL
);

-- Who may publish and yank a package's versions: its first publisher, and
-- the accounts its owners add.
CREATE TABLE registry_owners (
  name TEXT NOT NULL COLLATE NOCASE,
  account INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  PRIMARY KEY (name, account)
);

-- Each version once; `blob` is where its .gay is kept (by its sha256, so a
-- publish never overwrites another's file). requires: JSON, as the index
-- gives it.
CREATE TABLE registry_versions (
  name TEXT NOT NULL COLLATE NOCASE,
  version TEXT NOT NULL,
  hash TEXT NOT NULL,
  size INTEGER NOT NULL,
  requires TEXT NOT NULL,
  engine TEXT,
  yanked INTEGER NOT NULL DEFAULT 0,
  account INTEGER,
  published INTEGER NOT NULL,
  blob TEXT NOT NULL,
  PRIMARY KEY (name, version)
);
