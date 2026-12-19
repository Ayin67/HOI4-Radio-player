-- Role-aware library classification. Existing rows are backfilled immediately;
-- new/updated rows are classified in Rust during upsert (see classify_media_kind).
ALTER TABLE tracks ADD COLUMN media_kind TEXT NOT NULL DEFAULT 'personal_music';

UPDATE tracks SET media_kind = CASE
  WHEN lower(replace(file_path, '\', '/')) LIKE '%/steamui/%' OR lower(replace(file_path, '\', '/')) LIKE '%/friends/%'
    OR lower(replace(file_path, '\', '/')) LIKE '%/resource/%' OR lower(replace(file_path, '\', '/')) LIKE '%/wallpaper_engine/%' THEN 'vanilla_sfx'
  WHEN lower(replace(file_path, '\', '/')) LIKE '%/hearts of iron iv/%' AND (lower(replace(file_path, '\', '/')) LIKE '%soundtrack%' OR lower(replace(file_path, '\', '/')) LIKE '%/mp3/%')
    AND lower(replace(file_path, '\', '/')) NOT LIKE '%/sound/%' THEN 'radio_music'
  WHEN lower(replace(file_path, '\', '/')) LIKE '%/steamapps/workshop/content/394360/%' THEN
    CASE
      WHEN lower(replace(file_path, '\', '/')) LIKE '%/sound/%' OR lower(replace(file_path, '\', '/')) LIKE '%/sfx/%'
        OR lower(replace(file_path, '\', '/')) LIKE '%/voice/%' OR lower(replace(file_path, '\', '/')) LIKE '%/audiofiles/%'
        OR lower(replace(file_path, '\', '/')) LIKE '%/animations/%' OR lower(replace(file_path, '\', '/')) LIKE '%/super_event%' THEN 'mod_sfx'
      WHEN lower(replace(file_path, '\', '/')) LIKE '%/music/%' THEN 'radio_music'
      ELSE 'mod_sfx'
    END
  WHEN lower(replace(file_path, '\', '/')) LIKE '%/hearts of iron iv/mod/%' OR lower(replace(file_path, '\', '/')) LIKE '%/hoi4/mod/%' THEN
    CASE
      WHEN lower(replace(file_path, '\', '/')) LIKE '%/music/%' AND lower(replace(file_path, '\', '/')) NOT LIKE '%/sound/%' AND lower(replace(file_path, '\', '/')) NOT LIKE '%/sfx/%' THEN 'radio_music'
      ELSE 'mod_sfx'
    END
  WHEN lower(replace(file_path, '\', '/')) LIKE '%/hearts of iron iv/%' THEN
    CASE
      WHEN lower(replace(file_path, '\', '/')) LIKE '%/music/%' AND lower(replace(file_path, '\', '/')) NOT LIKE '%/sound/%' AND lower(replace(file_path, '\', '/')) NOT LIKE '%/sfx/%' THEN 'radio_music'
      ELSE 'vanilla_sfx'
    END
  ELSE 'personal_music'
END;
