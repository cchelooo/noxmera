PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS users (uuid TEXT PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS publishers (uuid TEXT PRIMARY KEY REFERENCES users(uuid));
CREATE TABLE IF NOT EXISTS artwork (
  instance_id TEXT PRIMARY KEY REFERENCES instances(id), reference TEXT,
  sha256 TEXT, size INTEGER, url TEXT
);
CREATE TABLE IF NOT EXISTS challenges (id TEXT PRIMARY KEY, server_id TEXT NOT NULL UNIQUE, uuid TEXT NOT NULL, name TEXT NOT NULL, expires INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS challenges_expiry ON challenges(expires);
CREATE TABLE IF NOT EXISTS sessions (hash TEXT PRIMARY KEY, uuid TEXT NOT NULL REFERENCES users(uuid), expires INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS sessions_expiry ON sessions(expires);
CREATE TABLE IF NOT EXISTS rates (bucket TEXT PRIMARY KEY, count INTEGER NOT NULL, expires INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS instances (
  id TEXT PRIMARY KEY, owner_uuid TEXT NOT NULL REFERENCES users(uuid),
  revision INTEGER NOT NULL DEFAULT 0, access_revision INTEGER NOT NULL DEFAULT 1,
  published INTEGER NOT NULL DEFAULT 1, name TEXT NOT NULL, minecraft TEXT NOT NULL,
  loader TEXT, loader_version TEXT, mod_count INTEGER NOT NULL DEFAULT 0,
  manifest TEXT, github_path TEXT, release_id INTEGER, created INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS instances_catalog ON instances(published, revision, created, id);
CREATE TABLE IF NOT EXISTS members (
  instance_id TEXT NOT NULL REFERENCES instances(id), uuid TEXT NOT NULL REFERENCES users(uuid),
  role TEXT NOT NULL CHECK(role IN ('owner','editor','follower','blocked')),
  installed_revision INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(instance_id,uuid)
);
CREATE TABLE IF NOT EXISTS chunks (
  instance_id TEXT NOT NULL REFERENCES instances(id), sha256 TEXT NOT NULL,
  size INTEGER NOT NULL, asset_id INTEGER NOT NULL, url TEXT NOT NULL,
  published INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(instance_id,sha256)
);
CREATE TABLE IF NOT EXISTS global_writes (
  token TEXT PRIMARY KEY, instance_id TEXT NOT NULL REFERENCES instances(id), expires INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS global_writes_instance ON global_writes(instance_id,expires);
CREATE TABLE IF NOT EXISTS global_cleanup (
  instance_id TEXT PRIMARY KEY REFERENCES instances(id), created INTEGER NOT NULL
);
-- Shared instances: one per player, two hours; files live in R2 under shares/<token>/.
CREATE TABLE IF NOT EXISTS shares (token TEXT PRIMARY KEY, owner_uuid TEXT NOT NULL UNIQUE REFERENCES users(uuid), name TEXT NOT NULL, bytes INTEGER NOT NULL, manifest TEXT NOT NULL, ready INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL, expires INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS shares_expiry ON shares(expires);
CREATE TABLE IF NOT EXISTS share_chunks (token TEXT NOT NULL REFERENCES shares(token), sha256 TEXT NOT NULL, size INTEGER NOT NULL, PRIMARY KEY(token,sha256));
