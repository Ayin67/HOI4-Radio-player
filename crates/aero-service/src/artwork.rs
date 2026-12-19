//! Cover priority chain (embedded → folder → game art → authorized online →
//! original SVG fallback) and a bounded in-memory LRU over the disk cover cache.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use aero_core::*;
use aero_store::NewCover;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{map_store, Inner, Params};

const MEMORY_CACHE_MAX: usize = 32 * 1024 * 1024;
const FOLDER_NAMES: &[&str] = &[
    "cover.jpg", "cover.jpeg", "cover.png", "cover.webp", "folder.jpg", "folder.jpeg", "folder.png", "folder.webp",
    "front.jpg", "front.jpeg", "front.png", "front.webp", "albumart.jpg", "albumart.jpeg", "albumart.png", "albumart.webp",
    "albumartsmall.jpg", "albumartsmall.jpeg", "albumartsmall.png", "albumartsmall.webp",
];

fn sniff_mime(b: &[u8]) -> Option<&'static str> {
    if b.len() >= 3 && b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF { Some("image/jpeg") }
    else if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) { Some("image/png") }
    else if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" { Some("image/webp") }
    else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") { Some("image/gif") }
    else if b.starts_with(b"BM") { Some("image/bmp") }
    else { None }
}
fn dims(data: &[u8], mime: &str) -> (Option<u32>, Option<u32>) {
    if mime == "image/png" && data.len() >= 24 { return (Some(u32::from_be_bytes([data[16], data[17], data[18], data[19]])), Some(u32::from_be_bytes([data[20], data[21], data[22], data[23]]))); }
    if mime == "image/gif" && data.len() >= 10 { return (Some(u16::from_le_bytes([data[6], data[7]]) as u32), Some(u16::from_le_bytes([data[8], data[9]]) as u32)); }
    (None, None)
}
fn ext_for(mime: &str) -> &'static str { match mime { "image/png" => "png", "image/webp" => "webp", "image/gif" => "gif", "image/bmp" => "bmp", _ => "jpg" } }
fn xml_escape(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;") }

fn original_svg(track_id: &str, title: &str, subtitle: &str, seed: u64) -> (String, &'static str) {
    let variants = ["orbit", "horizon", "gate", "signal", "constellation"];
    let variant = variants[(seed % 5) as usize];
    let palettes = [("#172A3A", "#F3E7D3", "#E07A5F", "#81B29A"), ("#12263A", "#F4D35E", "#EE964B", "#28AFB0"), ("#1D1E2C", "#F7EDE2", "#F5CAC3", "#84A59D"), ("#0B132B", "#E9E3D5", "#FF7F50", "#5BC0BE"), ("#202B33", "#EDE6DB", "#D4A373", "#8ECAE6")];
    let (bg, ink, accent, secondary) = palettes[((seed >> 8) % palettes.len() as u64) as usize];
    let title_e = xml_escape(title);
    let sub_e = xml_escape(subtitle);
    let mut s = String::with_capacity(4096);
    let _ = write!(s, r##"<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512" role="img" aria-label="Aero original artwork"><title>Aero 原创回退 · {title_e}</title><defs><linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{bg}"/><stop offset="1" stop-color="#080D13"/></linearGradient><radialGradient id="glow"><stop offset="0" stop-color="{accent}" stop-opacity=".42"/><stop offset="1" stop-color="{accent}" stop-opacity="0"/></radialGradient><clipPath id="clip"><rect width="512" height="512" rx="28"/></clipPath></defs><g clip-path="url(#clip)"><rect width="512" height="512" fill="url(#bg)"/>"##);
    let _ = write!(s, r##"<circle cx="{}" cy="{}" r="230" fill="url(#glow)"/>"##, 110 + (seed % 290), 100 + ((seed >> 12) % 180));
    // Technical grid / axes, flat constructivist accents.
    for i in 1..8 { let p = 64 * i; let _ = write!(s, r##"<path d="M{p} 0V512M0 {p}H512" stroke="{ink}" stroke-opacity=".055" stroke-width="1"/>"##); }
    let _ = write!(s, r##"<rect x="38" y="38" width="436" height="436" rx="18" fill="none" stroke="{ink}" stroke-opacity=".28" stroke-width="1.5"/><circle cx="256" cy="226" r="132" fill="none" stroke="{ink}" stroke-opacity=".34" stroke-width="1.5"/><circle cx="256" cy="226" r="92" fill="none" stroke="{accent}" stroke-opacity=".8" stroke-width="2.2" stroke-dasharray="3 9"/>'"##);
    match variant {
        "orbit" => { let rot=(seed>>16)%360; let _=write!(s,r##"<g transform="rotate({rot} 256 226)"><ellipse cx="256" cy="226" rx="168" ry="62" fill="none" stroke="{secondary}" stroke-width="3"/><ellipse cx="256" cy="226" rx="168" ry="62" transform="rotate(58 256 226)" stroke="{ink}" stroke-opacity=".5" stroke-width="1.4" fill="none"/><circle cx="398" cy="207" r="13" fill="{accent}"/><circle cx="119" cy="256" r="7" fill="{ink}"/></g><circle cx="256" cy="226" r="34" fill="{accent}" fill-opacity=".92"/><circle cx="256" cy="226" r="17" fill="{bg}"/>"##); }
        "horizon" => { let _=write!(s,r##"<path d="M70 280 Q170 200 256 252 T442 224" fill="none" stroke="{secondary}" stroke-width="3"/><path d="M70 302 Q180 230 256 276 T442 250" fill="none" stroke="{ink}" stroke-opacity=".45" stroke-width="1.8"/><path d="M134 176 L256 104 L378 176 L332 176 L256 137 L180 176Z" fill="{accent}"/><path d="M256 104V286" stroke="{ink}" stroke-opacity=".5" stroke-width="1.5"/><path d="M78 316H434" stroke="{ink}" stroke-opacity=".6" stroke-width="1.5"/>"##); }
        "gate" => { let _=write!(s,r##"<g transform="rotate(45 256 226)"><rect x="160" y="130" width="192" height="192" rx="22" fill="none" stroke="{accent}" stroke-width="5"/><rect x="193" y="163" width="126" height="126" rx="10" fill="none" stroke="{ink}" stroke-opacity=".7" stroke-width="2"/><rect x="220" y="190" width="72" height="72" rx="4" fill="{secondary}" fill-opacity=".85"/></g><circle cx="256" cy="226" r="9" fill="{ink}"/><path d="M100 226H130M382 226H412M256 86V110M256 342V370" stroke="{ink}" stroke-width="2" stroke-opacity=".65"/>"##); }
        "signal" => { let _=write!(s,r##"<g fill="none" stroke="{accent}" stroke-width="2.5">"##); for i in 0..7 { let w=46+i*27; let _=write!(s,r##"<path d="M{} {y1} A{w} {w} 0 0 1 {} {y1}" transform="translate(256 0)"/>"##, -w/2, w/2, y1=300 - i*16); } let _=write!(s,r##"</g><path d="M256 128V324" stroke="{ink}" stroke-width="1.5" stroke-opacity=".6"/><circle cx="256" cy="308" r="14" fill="{secondary}"/><circle cx="256" cy="308" r="24" fill="none" stroke="{ink}" stroke-opacity=".5"/><path d="M74 330H438" stroke="{ink}" stroke-opacity=".4"/>"##); }
        _ => { let mut x=0; let mut st=seed|1; let _=write!(s,r##"<g stroke="{ink}" stroke-opacity=".45" stroke-width="1" fill="none">"##); for i in 0..17 { st=st.wrapping_mul(6364136223846793005).wrapping_add(1); let px=78+(st>>33)%356; let py=112+((st>>17)%222); let _=write!(s,r##"<path d="M256 226L{px} {py}"/>"##); x=px; } let _=write!(s,r##"</g>"##); let _=x; for i in 0..17 { st=st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); let px=78+(st>>33)%356; let py=112+((st>>17)%222); let r=2+(st>>15)%4; let col=if i%4==0{accent}else if i%3==0{secondary}else{ink}; let _=write!(s,r##"<circle cx="{px}" cy="{py}" r="{r}" fill="{col}" fill-opacity=".9"/>"##); } let _=write!(s,r##"<circle cx="256" cy="226" r="24" fill="{bg}" stroke="{accent}" stroke-width="2.5"/><circle cx="256" cy="226" r="7" fill="{accent}"/>"##); }
    }
    let _ = write!(s, r##"<rect x="38" y="386" width="436" height="88" rx="12" fill="#070C12" fill-opacity=".72"/><path d="M58 402H72M58 410H66M58 418H72" stroke="{accent}" stroke-width="2"/><text x="86" y="422" font-family="'Segoe UI','Microsoft YaHei',sans-serif" font-size="27" font-weight="600" fill="{ink}">{title_e}</text><text x="86" y="450" font-family="'Segoe UI','Microsoft YaHei',sans-serif" font-size="14" fill="{ink}" fill-opacity=".62">{sub_e}</text><text x="448" y="68" text-anchor="end" font-family="Consolas,monospace" font-size="11" letter-spacing="2" fill="{ink}" fill-opacity=".5">AERO / ORIGINAL FALLBACK / {variant}</text></g></svg>"##);
    let _ = title_e.len(); (s, variant)
}

impl Inner {
    fn cover_memory_insert(&mut self, id: &str, bytes: Vec<u8>) {
        let len = bytes.len();
        if len > MEMORY_CACHE_MAX { return; }
        self.artwork_tick += 1; let tick = self.artwork_tick;
        self.artwork_cache.insert(id.to_string(), (bytes, tick));
        loop {
            let used: usize = self.artwork_cache.values().map(|(v,_)| v.len()).sum();
            if used <= MEMORY_CACHE_MAX || self.artwork_cache.len() <= 1 { break; }
            let Some(lru)=self.artwork_cache.iter().min_by_key(|(_, (_,t))|*t).map(|(k,_)|k.clone()) else { break; };
            self.artwork_cache.remove(&lru); self.artwork_evictions += 1;
        }
    }
    pub(crate) fn read_cover_cached(&mut self, id: &str, path: &Path) -> Result<Vec<u8>, std::io::Error> {
        if self.artwork_cache.contains_key(id) {
            self.artwork_tick += 1; let tick = self.artwork_tick;
            if let Some((bytes, t)) = self.artwork_cache.get_mut(id) { *t = tick; self.artwork_hits += 1; return Ok(bytes.clone()); }
        }
        self.artwork_misses += 1;
        let bytes = std::fs::read(path)?;
        self.cover_memory_insert(id, bytes.clone()); Ok(bytes)
    }
    pub(crate) fn clear_artwork_memory(&mut self) { self.artwork_cache.clear(); }
    pub(crate) fn artwork_memory_stats(&self) -> (usize, u64, u64, u64) { (self.artwork_cache.values().map(|(v,_)|v.len()).sum(), self.artwork_hits, self.artwork_misses, self.artwork_evictions) }

    fn cache_image(&mut self, track_id: &TrackId, data: Vec<u8>, mime: &str, detail: Option<String>) -> Result<(CoverRef, String), ApiError> {
        let hex = hex::encode(Sha256::digest(&data));
        let id = CoverId::from_content_hash(&hex); let ext = ext_for(mime); let rel = format!("{hex}.{ext}"); let abs = self.covers_dir.join(&rel);
        std::fs::create_dir_all(&self.covers_dir).map_err(|e|ApiError::internal(format!("cover cache dir: {e}")))?;
        if !abs.exists() {
            let nanos=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d|d.as_nanos()).unwrap_or(0); let tmp=self.covers_dir.join(format!(".{hex}.{}.{}.tmp",std::process::id(),nanos));
            std::fs::write(&tmp,&data).map_err(|e|ApiError::internal(format!("write cover cache: {e}")))?;
            if let Err(e)=std::fs::rename(&tmp,&abs){let _=std::fs::remove_file(&tmp);if !abs.exists(){return Err(ApiError::internal(format!("commit cover cache: {e}")));}}
        }
        let (w,h)=dims(&data,mime);
        let rec=NewCover{id:id.clone(),mime:mime.to_string(),byte_size:data.len() as u64,width:w,height:h,cache_rel_path:rel};
        let r=self.store.upsert_cover_record(&rec,crate::now_ms()).map_err(|e|map_store(e,"store cover record"))?;
        let _=self.store.set_track_cover(track_id,Some(&id));
        self.cover_memory_insert(&id.0,data);
        Ok((r,detail.unwrap_or_else(||"folder_cover".into())))
    }
    pub(crate) fn h_cover_resolve(&mut self,p:&Params<'_>)->Result<Value,ApiError>{
        let tid=TrackId::from_raw(p.str("trackId")?); let allow_online=p.opt_bool("allowOnline")?.unwrap_or(false);
        let Some(track)=self.store.get_track(&tid).map_err(|e|map_store(e,"get track"))? else{return Err(ApiError::not_found(format!("track {tid} not found")));};
        // 1. Embedded cover extracted into the application cache (only if the cache file is actually readable).
        if let Some(c)=&track.cover {
            if let Ok(Some(rec))=self.store.cover_record(&c.id) {
                let rel=&rec.cache_rel_path; let path=if Path::new(rel).is_absolute(){PathBuf::from(rel)}else{self.covers_dir.join(rel)};
                if path.is_file() { let artwork=json!({"type":"image","mime":c.mime,"byteSize":c.byte_size,"width":c.width,"height":c.height}); return Ok(json!({"trackId":tid,"kind":"embedded","cover":c,"coverId":c.id,"sourceDetail":"embedded_cover","artwork":artwork})); }
            }
        }
        // 2. Folder cover files (read-only source, copied into app-owned cache).
        if let Some(parent)=Path::new(&track.file_path).parent() {
            if let Ok(rd)=std::fs::read_dir(parent) {
                let mut files: std::collections::HashMap<String,PathBuf>=std::collections::HashMap::new(); for e in rd.flatten(){if e.file_type().map(|t|t.is_file()).unwrap_or(false){if let Some(name)=e.file_name().to_str(){files.entry(name.to_lowercase()).or_insert_with(||e.path());}}}
                for candidate in FOLDER_NAMES { if let Some(path)=files.get(*candidate) { if let Ok(meta)=std::fs::metadata(path) { if meta.len()>0 && meta.len()<=8*1024*1024 { if let Ok(data)=std::fs::read(path) { if let Some(mime)=sniff_mime(&data) { let (cover,detail)=self.cache_image(&tid,data,mime,Some(format!("folder:{candidate}")))?; let artwork=json!({"type":"image","mime":cover.mime,"byteSize":cover.byte_size,"width":cover.width,"height":cover.height}); return Ok(json!({"trackId":tid,"kind":"folder","cover":cover,"coverId":cover.id,"sourceDetail":detail,"artwork":artwork})); } } } } } }
            }
        }
        // 3. External/game radio artwork explicitly attached when the station was queued.
        let game_key=format!("artwork.game.{}",tid.0);
        if let Ok(Some(art_path))=self.store.get_kv(&game_key) { let pb=PathBuf::from(&art_path); if let Ok(meta)=std::fs::metadata(&pb) { if meta.is_file()&&meta.len()>0&&meta.len()<=8*1024*1024 { if let Ok(data)=std::fs::read(&pb) { if let Some(mime)=sniff_mime(&data) { let (cover,_)=self.cache_image(&tid,data,mime,Some(format!("game:{art_path}")))?; let artwork=json!({"type":"image","mime":cover.mime,"byteSize":cover.byte_size,"width":cover.width,"height":cover.height}); return Ok(json!({"trackId":tid,"kind":"game","cover":cover,"coverId":cover.id,"sourceDetail":"game_artwork","artwork":artwork})); } } } } }
        // 4. Online completion: not implemented / disabled; never makes an external request implicitly.
        let detail=if allow_online{"online_disabled"}else{"no_local_artwork"};
        // 5. Original designed fallback (deterministic, structured, never blank).
        let seed_bytes=Sha256::digest(format!("aero-art|{}|{}",track.id,track.title).as_bytes()); let seed=u64::from_be_bytes(seed_bytes[0..8].try_into().unwrap_or([0;8]));
        let subtitle=if track.artists.is_empty(){track.album.as_ref().map(|a|a.name.clone()).unwrap_or_else(||"AERO MUSIC".into())}else{track.artists.iter().map(|a|a.name.as_str()).collect::<Vec<_>>().join(" / ")};
        let (svg,variant)=original_svg(&track.id.0,&track.title,&subtitle,seed);
        let artwork=json!({"type":"originalFallback","variant":variant,"seed":seed,"title":track.title,"subtitle":subtitle,"mime":"image/svg+xml","svg":svg});
        Ok(json!({"trackId":tid,"kind":"fallback","sourceDetail":detail,"artwork":artwork}))
    }
}
pub(crate) fn _unused(_: HashSet<u8>) {}
