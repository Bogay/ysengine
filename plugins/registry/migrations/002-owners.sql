-- Packages go by their full id, <owner's domain>/<name> (docs/plugins.md,
-- "Owners and signatures"): the owner signs each version, and the registry
-- checks the signature against the owner's DID document. Nothing was
-- published under the old flat names, so their tables go.
DROP TABLE registry_versions;
DROP TABLE registry_owners;
DROP TABLE registry_packages;

-- `fold` is the id without case, `-`, `_` and `.`: one package per fold, so
-- nobody publishes a look-alike of another's (npm's rule).
CREATE TABLE registry_packages (
  id TEXT PRIMARY KEY COLLATE NOCASE,
  owner TEXT NOT NULL,
  name TEXT NOT NULL,
  fold TEXT NOT NULL UNIQUE,
  description TEXT,
  created INTEGER NOT NULL
);

-- The accounts that published a version signed by the owner: they may
-- yank the owner's versions.
CREATE TABLE registry_owners (
  owner TEXT NOT NULL,
  account INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  PRIMARY KEY (owner, account)
);

-- Each version once; `blob` is where its .gay is kept (by its sha256);
-- `key` is the owner's key that signed it (multibase).
CREATE TABLE registry_versions (
  id TEXT NOT NULL COLLATE NOCASE,
  version TEXT NOT NULL,
  hash TEXT NOT NULL,
  size INTEGER NOT NULL,
  requires TEXT NOT NULL,
  engine TEXT,
  yanked INTEGER NOT NULL DEFAULT 0,
  account INTEGER,
  published INTEGER NOT NULL,
  blob TEXT NOT NULL,
  key TEXT NOT NULL,
  PRIMARY KEY (id, version)
);
