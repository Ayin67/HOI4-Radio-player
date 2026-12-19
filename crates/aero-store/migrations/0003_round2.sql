-- Aero Music — migration 0003_round2 (schema version 3, additive only).
-- ReplayGain tags in the application database (source audio stays untouched).
ALTER TABLE tracks ADD COLUMN rg_track_gain_db REAL;
ALTER TABLE tracks ADD COLUMN rg_track_peak REAL;
ALTER TABLE tracks ADD COLUMN rg_album_gain_db REAL;
ALTER TABLE tracks ADD COLUMN rg_album_peak REAL;

-- Structured bilingual lyrics and per-track user offset.
ALTER TABLE lyrics ADD COLUMN translations_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE lyrics ADD COLUMN raw_lines_json TEXT;
ALTER TABLE lyrics ADD COLUMN encoding TEXT;
ALTER TABLE lyrics ADD COLUMN offset_ms INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS smart_playlists (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    name_norm TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    rules_json TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS search_history (
    query_norm TEXT PRIMARY KEY,
    query TEXT NOT NULL,
    searched_at_ms INTEGER NOT NULL,
    result_count INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_search_history_time ON search_history(searched_at_ms DESC);

CREATE TABLE IF NOT EXISTS saved_searches (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    name_norm TEXT NOT NULL UNIQUE,
    query TEXT NOT NULL,
    filters_json TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS tag_edit_log (
    undo_id TEXT PRIMARY KEY,
    edit_id TEXT NOT NULL,
    applied_at_ms INTEGER NOT NULL,
    undone_at_ms INTEGER,
    updated INTEGER NOT NULL DEFAULT 0,
    summary TEXT NOT NULL,
    before_json TEXT NOT NULL,
    after_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_tag_edit_log_time ON tag_edit_log(applied_at_ms DESC);
