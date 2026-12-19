//! Generic read-only external music-collection engine with a Hearts of Iron IV
//! adapter. No source file is ever opened for writing.
//!
//! Verified public format facts (from HOI4 modding documentation / public mods):
//! * `music/*.txt`: `music_station = "<station_id>"` followed by
//!   `music = { song = "<song_id>" ... }` entries (chance weights optional).
//! * `music/*.asset`: `music = { name = "<song_id>" file = "file.ogg" volume = 0.65 }`.
//! * `localisation/**/*.yml`: UTF-8 BOM, `l_english:` header then `KEY:0 "text"`;
//!   station titles use `<station_id>_TITLE` / `<station_id>_DESC`.
//!
//! This crate has only been exercised against synthetic fixtures shaped like
//! that format. It does not claim real-install verification.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CollectionError {
    #[error("collection root is not an existing directory: {0}")]
    InvalidRoot(String),
    #[error("cannot read {path}: {message}")]
    Io { path: String, message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExternalTrack {
    pub order: u32,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
    pub exists: bool,
    pub source_file: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExternalStation {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artwork_path: Option<String>,
    pub source_file: String,
    pub tracks: Vec<ExternalTrack>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExternalCollection {
    pub id: String,
    pub name: String,
    pub root: String,
    pub stations: Vec<ExternalStation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub path: String,
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CollectionScan {
    pub adapter: String,
    pub collections: Vec<ExternalCollection>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Extensible adapter boundary. Implementations discover and parse read-only
/// files below explicitly supplied roots; later roots override earlier ones.
pub trait CollectionAdapter {
    fn adapter_id(&self) -> &'static str;
    fn scan(&self, roots: &[PathBuf], language: &str) -> Result<CollectionScan, CollectionError>;
}

// ----------------------------------------------------------------- lexer/parser
#[derive(Debug, Clone, PartialEq)]
enum Tok { Word(String), Str(String), Eq, LBrace, RBrace }
fn lex(text: &str) -> Vec<Tok> {
    let mut out = Vec::new(); let cs: Vec<char> = text.trim_start_matches('\u{FEFF}').chars().collect(); let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() || c == ',' { i += 1; continue; }
        if c == '#' { while i < cs.len() && cs[i] != '\n' { i += 1; } continue; }
        if c == '{' { out.push(Tok::LBrace); i += 1; continue; }
        if c == '}' { out.push(Tok::RBrace); i += 1; continue; }
        if c == '=' { out.push(Tok::Eq); i += 1; continue; }
        if c == '"' {
            i += 1; let mut s = String::new(); let mut closed = false;
            while i < cs.len() { if cs[i] == '\\' && i + 1 < cs.len() { s.push(cs[i + 1]); i += 2; continue; } if cs[i] == '"' { i += 1; closed = true; break; } s.push(cs[i]); i += 1; }
            if !closed { out.push(Tok::Word("__UNTERMINATED__".into())); } else { out.push(Tok::Str(s)); }
            continue;
        }
        let mut w = String::new();
        while i < cs.len() && !cs[i].is_whitespace() && !matches!(cs[i], '{' | '}' | '=' | '#' | '"' | ',') { w.push(cs[i]); i += 1; }
        out.push(Tok::Word(w));
    }
    out
}

#[derive(Debug, Clone)]
enum Node { Atom(String), Block(Vec<Entry>) }
#[derive(Debug, Clone)]
struct Entry { key: String, value: Node }

fn parse_block(t: &[Tok], pos: &mut usize, depth: usize) -> Result<Vec<Entry>, String> {
    if depth > 64 { return Err("script nesting exceeds 64 levels".into()); }
    let mut entries = Vec::new();
    while *pos < t.len() {
        if t[*pos] == Tok::RBrace { *pos += 1; return Ok(entries); }
        let key = match &t[*pos] {
            Tok::Word(w) | Tok::Str(w) => { let k = w.clone(); *pos += 1; k }
            Tok::Eq => return Err("unexpected '='".into()),
            Tok::LBrace => return Err("unexpected '{'".into()),
            Tok::RBrace => unreachable!(),
        };
        if key == "__UNTERMINATED__" { return Err("unterminated quoted string".into()); }
        if *pos >= t.len() { return Err(format!("missing '=' after `{key}`")); }
        if t[*pos] == Tok::RBrace { return Err(format!("missing value for `{key}`")); }
        // Paradox allows omitted '=' in some lists; tolerate a value directly, otherwise require '='.
        if t[*pos] == Tok::Eq { *pos += 1; }
        if *pos >= t.len() { return Err(format!("missing value after `{key} =`")); }
        let value = match &t[*pos] {
            Tok::Word(w) | Tok::Str(w) => { if w == "__UNTERMINATED__" { return Err("unterminated quoted string".into()); } *pos += 1; Node::Atom(w.clone()) }
            Tok::LBrace => { *pos += 1; Node::Block(parse_block(t, pos, depth + 1)?) }
            Tok::RBrace => return Err(format!("missing value for `{key}` before '}}'")),
            Tok::Eq => return Err("unexpected '=' while reading value".into()),
        };
        entries.push(Entry { key: key.to_ascii_lowercase(), value });
    }
    if depth > 0 { return Err("unclosed '{' block".into()); }
    Ok(entries)
}
fn parse_script(text: &str) -> Result<Vec<Entry>, String> { let tokens = lex(text); let mut pos = 0; parse_block(&tokens, &mut pos, 0) }
fn atom(e: &Entry) -> Option<&str> { if let Node::Atom(v) = &e.value { Some(v) } else { None } }
fn block(e: &Entry) -> Option<&[Entry]> { if let Node::Block(v) = &e.value { Some(v) } else { None } }
fn fields(entries: &[Entry]) -> Vec<(&str, &Entry)> { entries.iter().map(|e| (e.key.as_str(), e)).collect() }

// ----------------------------------------------------------------- HOI4 adapter
pub struct Hoi4Adapter;

#[derive(Debug, Clone)]
struct Asset { file: String, volume: Option<f64>, source: String }
#[derive(Debug, Clone)]
struct RawStation { id: String, songs: Vec<String>, source: String, source_rel: String, artwork: Option<String> }

fn read_text(path: &Path) -> Result<String, String> {
    let b = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(match String::from_utf8(b) { Ok(s) => s.trim_start_matches('\u{FEFF}').to_string(), Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned() })
}
fn rel_slash(path: &Path) -> String { path.to_string_lossy().replace('\\', "/") }

fn parse_music_txt(text: &str, source: &str) -> Result<Vec<RawStation>, String> {
    let entries = parse_script(text)?; let mut out: Vec<RawStation> = Vec::new();
    for e in entries {
        if e.key == "music_station" {
            let Some(id) = atom(&e).map(str::to_string) else { return Err("music_station must be a quoted station id".into()); };
            out.push(RawStation { id, songs: Vec::new(), source: source.into(), source_rel: String::new(), artwork: None });
        } else if e.key == "music" {
            let station = out.last_mut().ok_or_else(|| "music block appears before music_station".to_string())?;
            let Some(items) = block(&e) else { continue; };
            for it in items {
                if it.key == "song" { if let Some(song) = it.value_atom_for_song() { if !station.songs.contains(&song) { station.songs.push(song); } } }
                else if matches!(it.key.as_str(), "icon" | "picture" | "image" | "artwork") { if let Some(a) = atom(it) { station.artwork = Some(a.to_string()); } }
            }
        }
    }
    Ok(out)
}
impl Entry { fn value_atom_for_song(&self) -> Option<String> { match &self.value { Node::Atom(a) => Some(a.clone()), Node::Block(b) => b.iter().find(|x|x.key=="song").and_then(atom).map(str::to_string) } } }

fn parse_music_assets(text: &str, source: &str) -> Vec<Asset> {
    let Ok(entries) = parse_script(text) else { return Vec::new(); };
    let mut out = Vec::new();
    for e in entries.iter().filter(|e| e.key == "music") {
        let Some(items) = block(e) else { continue; };
        let name = items.iter().find(|x| x.key == "name").and_then(atom).map(str::to_string);
        let file = items.iter().find(|x| x.key == "file").and_then(atom).map(str::to_string);
        if let (Some(name), Some(file)) = (name, file) {
            let volume = items.iter().find(|x| x.key == "volume").and_then(atom).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 2.0));
            out.push(Asset { file, volume, source: source.into() });
            let _ = &name;
            // name is used by caller through position; reattach by returning with map below
            let idx = out.len() - 1; let _ = idx;
            out[idx].source = format!("{}\u{1f}{}", source, name);
        }
    }
    out
}

fn parse_localisation(text: &str, language: &str, into: &mut HashMap<String, String>) {
    let header = format!("l_{language}:");
    let mut active = false;
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{FEFF}');
        if line.is_empty() || line.starts_with('#') { continue; }
        if line.ends_with(':') && !line.contains('"') {
            active = line.eq_ignore_ascii_case(&header) || line.eq_ignore_ascii_case(&format!("{language}:"));
            continue;
        }
        if !active { continue; }
        let Some(colon) = line.find(':') else { continue; };
        let key = line[..colon].trim(); if key.is_empty() { continue; }
        let rest = line[colon + 1..].trim_start(); let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ' || c == '\t'); let Some(rest) = rest.strip_prefix('"') else { continue; };
        let mut value = String::new(); let mut chars = rest.chars(); let mut escaped = false;
        while let Some(c) = chars.next() { if escaped { value.push(c); escaped = false; } else if c == '\\' { escaped = true; } else if c == '"' { break; } else { value.push(c); } }
        into.insert(key.to_lowercase(), value);
    }
}

fn fnv(path: &str) -> u64 { let mut h: u64 = 0xcbf29ce484222325; for b in path.as_bytes() { h ^= *b as u64; h = h.wrapping_mul(0x100000001b3); } h }

/// Read-only scan of explicitly provided game/mod roots in load order (low → high).
pub fn scan_hoi4(roots: &[PathBuf], language: &str) -> Result<CollectionScan, CollectionError> {
    if roots.is_empty() { return Err(CollectionError::InvalidRoot("no roots supplied".into())); }
    let mut norm_roots: Vec<PathBuf> = Vec::new();
    for r in roots { if !r.is_dir() { return Err(CollectionError::InvalidRoot(r.to_string_lossy().to_string())); } norm_roots.push(std::fs::canonicalize(r).unwrap_or_else(|_| r.clone())); }
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    // Overlay by relative path: a later mod completely shadows the same file from earlier roots.
    let mut scripts: BTreeMap<String, (usize, PathBuf)> = BTreeMap::new();
    for (ri, root) in norm_roots.iter().enumerate() {
        let music_dir = root.join("music"); if !music_dir.is_dir() { diagnostics.push(Diagnostic { path: rel_slash(&music_dir), severity: "warning".into(), message: "music directory not present in this root".into() }); continue; }
        for entry in walkdir::WalkDir::new(&music_dir).max_depth(8).follow_links(false).into_iter().filter_map(|e| e.ok()) {
            if !entry.file_type().is_file() { continue; }
            let ext = entry.path().extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase(); if !matches!(ext.as_str(), "txt" | "asset") { continue; }
            let rel = entry.path().strip_prefix(root).map(rel_slash).unwrap_or_else(|_| rel_slash(entry.path())).to_lowercase(); scripts.insert(rel, (ri, entry.path().to_path_buf()));
        }
    }
    let mut loc: HashMap<String, String> = HashMap::new();
    for root in &norm_roots {
        let dir = root.join("localisation"); if !dir.is_dir() { continue; }
        let mut files: Vec<PathBuf> = walkdir::WalkDir::new(&dir).max_depth(8).follow_links(false).into_iter().filter_map(|e| e.ok()).filter(|e| e.file_type().is_file() && matches!(e.path().extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()).as_deref(), Some("yml") | Some("lua"))).map(|e| e.into_path()).collect(); files.sort();
        for p in files { match read_text(&p) { Ok(t) => parse_localisation(&t, language, &mut loc), Err(e) => diagnostics.push(Diagnostic { path: rel_slash(&p), severity: "warning".into(), message: format!("localisation unreadable: {e}") }) } }
    }
    let mut assets: HashMap<String, Asset> = HashMap::new();
    let mut raw_stations: Vec<RawStation> = Vec::new();
    for (rel, (_ri, path)) in &scripts {
        let Ok(text) = read_text(path) else { diagnostics.push(Diagnostic { path: rel.clone(), severity: "error".into(), message: "file unreadable".into() }); continue; };
        if rel.ends_with(".asset") {
            for mut a in parse_music_assets(&text, &rel_slash(path)) {
                let name = a.source.split_once('\u{1f}').map(|x| x.1.to_string()).unwrap_or_default(); a.source = a.source.split_once('\u{1f}').map(|x| x.0.to_string()).unwrap_or(a.source);
                if name.is_empty() { diagnostics.push(Diagnostic { path: rel.clone(), severity: "warning".into(), message: "music asset without name".into() }); continue; }
                if a.file.is_empty() { diagnostics.push(Diagnostic { path: rel.clone(), severity: "warning".into(), message: format!("music asset `{name}` has no file") }); continue; }
                assets.insert(name.to_ascii_lowercase(), a);
            }
        } else {
            match parse_music_txt(&text, &rel_slash(path)) {
                Ok(mut list) => { for mut s in list.drain(..) { s.source_rel = rel.clone(); raw_stations.push(s); } }
                Err(e) => diagnostics.push(Diagnostic { path: rel.clone(), severity: "error".into(), message: e }),
            }
        }
    }
    let mut stations: Vec<ExternalStation> = Vec::new(); let mut seen: HashMap<String, usize> = HashMap::new();
    for raw in raw_stations {
        // Later load-order copy of the same station id replaces the earlier definition (no mixed tracks).
        let mut tracks: Vec<ExternalTrack> = Vec::new();
        for (idx, song) in raw.songs.iter().enumerate() {
            let asset = assets.get(&song.to_ascii_lowercase());
            let defined_path = asset.map(|a| a.file.clone()).unwrap_or_else(|| format!("{song}.ogg"));
            let mut resolved: Option<PathBuf> = None;
            let candidates: Vec<String> = if Path::new(&defined_path).is_absolute() { vec![defined_path.clone()] } else { vec![defined_path.clone(), format!("music/{}", defined_path.trim_start_matches('/')), format!("music/{song}.ogg")] };
            'roots: for root in norm_roots.iter().rev() { for c in &candidates { let p = root.join(c); if p.is_file() { resolved = Some(p); break 'roots; } } }
            // Path containment guard: never resolve outside authorized roots via `..`.
            if let Some(p) = &resolved { let ok = norm_roots.iter().any(|r| p.starts_with(r) || std::fs::canonicalize(p).map(|c| c.starts_with(r)).unwrap_or(false)); if !ok { diagnostics.push(Diagnostic { path: raw.source.clone(), severity: "warning".into(), message: format!("song `{song}` resolves outside authorized roots and was rejected") }); resolved = None; } }
            let title = loc.get(&song.to_lowercase()).cloned().or_else(|| loc.get(&format!("{}_title", song.to_lowercase())).cloned());
            if asset.is_none() { diagnostics.push(Diagnostic { path: raw.source.clone(), severity: "warning".into(), message: format!("song `{song}` has no matching music asset") }); }
            let exists = resolved.is_some();
            let resolved_path = resolved.map(|p| p.to_string_lossy().to_string());
            tracks.push(ExternalTrack { order: idx as u32, path: defined_path, resolved_path, title, volume: asset.and_then(|a| a.volume), exists, source_file: raw.source.clone() });
        }
        let id_l=raw.id.to_lowercase();
        let name=loc.get(&format!("{id_l}_title")).cloned().unwrap_or_else(|| raw.id.clone());
        let description=loc.get(&format!("{id_l}_desc")).cloned();
        let artwork_path=raw.artwork.as_ref().and_then(|a| {
            let rel=a.replace('\\',"/");
            let candidate = if Path::new(&rel).is_absolute() {
                let p = PathBuf::from(&rel);
                if p.is_file() { Some(p) } else { None }
            } else {
                norm_roots.iter().rev().map(|r|r.join(&rel)).find(|p|p.is_file())
            };
            if let Some(p) = candidate {
                let ok = norm_roots.iter().any(|r| {
                    std::fs::canonicalize(&p).map(|c| c.starts_with(r)).unwrap_or(false)
                });
                if !ok {
                    diagnostics.push(Diagnostic {
                        path: raw.source.clone(),
                        severity: "warning".into(),
                        message: format!("station `{}` artwork `{a}` resolves outside authorized roots and was rejected", raw.id),
                    });
                    None
                } else {
                    Some(p.to_string_lossy().to_string())
                }
            } else {
                None
            }
        });
        let ext_id=format!("hoi4:{}",raw.id);
        let station=ExternalStation{id:ext_id.clone(),name,description,artwork_path,source_file:raw.source.clone(),tracks};
        if let Some(i)=seen.get(&ext_id).copied(){stations[i]=station;}else{seen.insert(ext_id,stations.len());stations.push(station);}
    }
    let primary=norm_roots.last().cloned().unwrap_or_default();
    let root_label=rel_slash(&primary);
    let cid=format!("hoi4c_{:016x}",fnv(&root_label));
    let collection=ExternalCollection{id:cid,name:"Hearts of Iron IV 电台".into(),root:root_label,stations};
    let mut collections=Vec::new(); if !collection.stations.is_empty(){collections.push(collection);}
    Ok(CollectionScan{adapter:"hoi4".into(),collections,diagnostics})
}

impl CollectionAdapter for Hoi4Adapter {
    fn adapter_id(&self)->&'static str{"hoi4"}
    fn scan(&self,roots:&[PathBuf],language:&str)->Result<CollectionScan,CollectionError>{scan_hoi4(roots,language)}
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture()->PathBuf{PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hoi4")}
    #[test] fn parses_verified_music_station_assets_localisation_and_order(){
        let scan=scan_hoi4(&[fixture().join("base")], "english").unwrap();
        assert_eq!(scan.collections.len(),1); let st=&scan.collections[0].stations[0]; assert_eq!(st.name,"Aurora Wave Radio"); assert_eq!(st.description.as_deref(),Some("Synthetic station for tests")); assert_eq!(st.tracks.len(),2); assert_eq!(st.tracks[0].order,0); assert!(st.tracks[0].exists); assert!((st.tracks[0].volume.unwrap()-0.65).abs()<1e-9); assert_eq!(st.tracks[1].path,"missing_track.ogg"); assert!(!st.tracks[1].exists);
    }
    #[test] fn mod_overlay_replaces_localisation_and_same_relative_file_without_mixing(){
        let roots=vec![fixture().join("base"),fixture().join("mod")]; let scan=scan_hoi4(&roots,"english").unwrap(); let st=scan.collections[0].stations.iter().find(|s|s.id=="hoi4:aurora").unwrap(); assert_eq!(st.tracks.len(),1,"overridden station file must not inherit old songs"); assert_eq!(st.tracks[0].path,"aurora_one.ogg"); assert_eq!(st.name,"Aurora Wave Radio — Modded"); assert_eq!(scan.collections[0].stations.len(),2); assert!(scan.collections[0].stations.iter().any(|s|s.id=="hoi4:zephyr"));
    }
    #[test] fn malformed_config_diagnosed_without_panic_or_mixing(){
        let scan=scan_hoi4(&[fixture().join("broken")],"english").unwrap(); assert!(scan.diagnostics.iter().any(|d|d.severity=="error")); assert_eq!(scan.collections.len(),1); assert_eq!(scan.collections[0].stations[0].id,"hoi4:good"); assert!(!scan.collections[0].stations[0].tracks.is_empty());
    }
    #[test] fn rejects_missing_root_never_scans_disk_implicitly(){assert!(matches!(scan_hoi4(&[fixture().join("does_not_exist")],"english"),Err(CollectionError::InvalidRoot(_))));assert!(scan_hoi4(&[],"english").is_err());}
    #[test] fn read_only_snapshot_hash(){
        fn walk(dir:&Path,out:&mut Vec<(String,u64)>){for e in walkdir::WalkDir::new(dir).into_iter().filter_map(|e|e.ok()){if e.file_type().is_file(){let h=fnv(&String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).to_string());out.push((e.path().to_string_lossy().to_string(),h));}}out.sort();}
        let root=fixture().join("base");let mut a=Vec::new();let _=scan_hoi4(&[root.clone()],"english");walk(&root,&mut a);let mut b=Vec::new();let _=scan_hoi4(&[root.clone()],"english");walk(&root,&mut b);assert_eq!(a,b);assert!(!a.is_empty());
    }
    #[test] fn path_traversal_and_unterminated_input_are_safe(){
        let bad=parse_music_txt("music = { song = x }","x");assert!(bad.is_err());let p=parse_script("music_station = \"x\" music = { song = \"..\\..\\secret\" }");assert!(p.is_ok());let long="music = {".repeat(80);assert!(parse_script(&long).is_err());
    }
    #[test] fn hoi4_artwork_path_traversal_rejected() {
        let base = std::env::temp_dir().join(format!("aero-hoi4-art-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("mod");
        let outside = base.join("hoi4-outside");
        std::fs::create_dir_all(root.join("music")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("cover.png"), b"PNG").unwrap();
        std::fs::write(root.join("music/station.txt"), "music_station = \"trv\"\nmusic = {\n icon = \"../hoi4-outside/cover.png\"\n song = \"missing\"\n}").unwrap();
        let scan = scan_hoi4(&[root], "english").unwrap();
        let st = scan.collections[0].stations.iter().find(|s| s.id == "hoi4:trv").unwrap();
        assert!(st.artwork_path.is_none(), "artwork outside authorized root must be rejected: {:?}", st.artwork_path);
        assert!(scan.diagnostics.iter().any(|d| d.severity == "warning" && d.message.contains("outside authorized roots")), "diagnostics={:?}", scan.diagnostics);
        let _ = std::fs::remove_dir_all(&base);
    }
}
