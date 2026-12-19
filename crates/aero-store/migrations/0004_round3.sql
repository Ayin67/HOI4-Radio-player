-- Aero Music — migration 0004_round3 (schema version 4, additive only).
--
-- Operational audit trail for database backups.  The authoritative, portable
-- manifest for each backup is the adjacent `<id>.manifest.json` written by
-- `aero_store::vault`; this table is a queryable mirror inside the application
-- database.  It deliberately has no foreign keys to user data and is NOT part
-- of the portable export bundle.
--
-- Runs inside the migration runner's transaction; no BEGIN/COMMIT here.

CREATE TABLE IF NOT EXISTS backup_log (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    file_name TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    schema_version INTEGER NOT NULL,
    byte_size INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    from_version INTEGER,
    to_version INTEGER,
    label TEXT
);

CREATE INDEX IF NOT EXISTS idx_backup_log_created ON backup_log(created_at_ms DESC);
