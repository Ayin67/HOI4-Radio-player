-- Aero Music — migration 0002_pinyin_search: pinyin / initials search columns
-- and indexes (schema version 2).
--
-- Columns added (all NOT NULL DEFAULT '' so pre-existing rows upgrade in place
-- without a table rebuild and keep their data):
--   tracks : title_pinyin, title_initials, artist_pinyin, artist_initials, album_pinyin
--   artists: pinyin, initials
--   albums : pinyin
-- Existing v1 rows get '' and are treated as "no pinyin known" by the store
-- (search still matches the raw title / artist / album text).
--
-- Runs inside the migration runner's transaction; no BEGIN/COMMIT here.

ALTER TABLE tracks ADD COLUMN title_pinyin TEXT NOT NULL DEFAULT '';
ALTER TABLE tracks ADD COLUMN title_initials TEXT NOT NULL DEFAULT '';
ALTER TABLE tracks ADD COLUMN artist_pinyin TEXT NOT NULL DEFAULT '';
ALTER TABLE tracks ADD COLUMN artist_initials TEXT NOT NULL DEFAULT '';
ALTER TABLE tracks ADD COLUMN album_pinyin TEXT NOT NULL DEFAULT '';

ALTER TABLE artists ADD COLUMN pinyin TEXT NOT NULL DEFAULT '';
ALTER TABLE artists ADD COLUMN initials TEXT NOT NULL DEFAULT '';

ALTER TABLE albums ADD COLUMN pinyin TEXT NOT NULL DEFAULT '';

-- Pinyin / initials indexes (required by the architecture freeze).
CREATE INDEX idx_tracks_title_pinyin ON tracks(title_pinyin);
CREATE INDEX idx_tracks_title_initials ON tracks(title_initials);
CREATE INDEX idx_tracks_artist_pinyin ON tracks(artist_pinyin);
CREATE INDEX idx_tracks_artist_initials ON tracks(artist_initials);
CREATE INDEX idx_tracks_album_pinyin ON tracks(album_pinyin);
CREATE INDEX idx_artists_pinyin ON artists(pinyin);
CREATE INDEX idx_artists_initials ON artists(initials);
CREATE INDEX idx_albums_pinyin ON albums(pinyin);

-- Extra indexes for the default library listing / history ordering.
CREATE INDEX idx_tracks_title ON tracks(title COLLATE NOCASE);
CREATE INDEX idx_tracks_date_added ON tracks(date_added_ms);
CREATE INDEX idx_tracks_play_count ON tracks(play_count);
CREATE INDEX idx_play_history_started ON play_history(started_at_ms DESC, id DESC);
CREATE INDEX idx_play_history_ended ON play_history(ended_at_ms);
