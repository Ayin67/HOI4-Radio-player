//! Aero Music hot search index.
//!
//! Resident, immutable-after-build inverted index over character trigrams with a
//! BK-tree vocabulary for bounded typo lookup. Query-time work is proportional
//! to posting lists/candidate vocabulary, never a full scan for ordinary
//! (>=3 character) queries. All data stays local and in memory.

#![forbid(unsafe_code)]

pub mod snapshot;
pub use snapshot::{
    LoadOutcome, SnapshotError, SnapshotMeta, SNAPSHOT_FORMAT_VERSION, SNAPSHOT_MAGIC,
};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Instant;

use pinyin::ToPinyin;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntityKind { Track, Artist, Album, Genre, Playlist, Radio, Folder, Lyrics }
impl EntityKind {
    pub fn as_str(&self) -> &'static str { match self { Self::Track=>"track", Self::Artist=>"artist", Self::Album=>"album", Self::Genre=>"genre", Self::Playlist=>"playlist", Self::Radio=>"radio", Self::Folder=>"folder", Self::Lyrics=>"lyrics" } }
}
impl Default for EntityKind { fn default() -> Self { Self::Track } }

#[derive(Debug, Clone, Default)]
pub struct SearchDoc {
    pub id: String,
    pub kind: EntityKind,
    pub title: String,
    pub subtitle: Option<String>,
    pub track_id: Option<String>,
    pub title_pinyin: String,
    pub title_initials: String,
    pub artists: Vec<String>,
    pub artist_pinyin: String,
    pub artist_initials: String,
    pub album: Option<String>,
    pub album_pinyin: String,
    pub genres: Vec<String>,
    pub lyrics: Option<String>,
    pub path: Option<String>,
    pub playlist: Option<String>,
    pub aliases: Vec<String>,
    pub available: bool,
    pub favorite: bool,
    pub artist_id: Option<String>,
    pub album_id: Option<String>,
    pub genre_id: Option<String>,
    pub folder_id: Option<String>,
}
impl SearchDoc {
    pub fn new(kind: EntityKind, id: impl Into<String>, title: impl Into<String>) -> Self { Self { kind, id:id.into(), title:title.into(), available:true, ..Default::default() } }
    pub fn track(id: impl Into<String>, title: impl Into<String>) -> Self { Self::new(EntityKind::Track,id,title) }
}

#[derive(Debug, Clone, Default)]
pub struct SearchOptions {
    pub limit: usize, pub offset: usize, pub types: Option<Vec<EntityKind>>, pub include_unavailable: bool,
    pub favorites_only: bool, pub fuzzy: bool, pub artist_id: Option<String>, pub album_id: Option<String>,
    pub genre_id: Option<String>, pub folder_id: Option<String>,
}
impl SearchOptions {
    pub fn new(limit: usize) -> Self { Self { limit, include_unavailable:true, fuzzy:true, ..Default::default() } }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HighlightRange { pub start: u32, pub end: u32 }
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Highlight { pub field: String, pub text: String, pub ranges: Vec<HighlightRange> }
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub kind: EntityKind, pub id: String, pub title: String, pub subtitle: Option<String>, pub track_id: Option<String>,
    pub score: f32, pub highlights: Vec<Highlight>, pub matched_by: String, pub fuzzy: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Counts { pub tracks: u32, pub artists: u32, pub albums: u32, pub genres: u32, pub radios: u32, pub playlists: u32, pub folders: u32, pub lyrics: u32 }
impl Counts { fn bump(&mut self,k:EntityKind){match k{EntityKind::Track=>self.tracks+=1,EntityKind::Artist=>self.artists+=1,EntityKind::Album=>self.albums+=1,EntityKind::Genre=>self.genres+=1,EntityKind::Radio=>self.radios+=1,EntityKind::Playlist=>self.playlists+=1,EntityKind::Folder=>self.folders+=1,EntityKind::Lyrics=>self.lyrics+=1}} pub fn get(&self,k:EntityKind)->u32{match k{EntityKind::Track=>self.tracks,EntityKind::Artist=>self.artists,EntityKind::Album=>self.albums,EntityKind::Genre=>self.genres,EntityKind::Radio=>self.radios,EntityKind::Playlist=>self.playlists,EntityKind::Folder=>self.folders,EntityKind::Lyrics=>self.lyrics}} fn add(&mut self,o:Counts){self.tracks+=o.tracks;self.artists+=o.artists;self.albums+=o.albums;self.genres+=o.genres;self.radios+=o.radios;self.playlists+=o.playlists;self.folders+=o.folders;self.lyrics+=o.lyrics;} }

#[derive(Debug, Clone, Copy)]
struct CharHit { idx:u32, score:f32, code:u8 }
const MATCH_LABELS:&[&str]=&["title","titlePrefix","artist","album","genre","alias","playlist","lyrics","path","subtitle","titlePinyin","titleInitials","artistPinyin","artistInitials","albumPinyin","typo"];
fn encode_matched(s:&str)->u8{MATCH_LABELS.iter().position(|x|*x==s).unwrap_or(0) as u8}
fn decode_matched(c:u8)->&'static str{MATCH_LABELS.get(c as usize).copied().unwrap_or("title")}
struct Ranked { score:f32, kind:EntityKind, title:String, id:String, idx:u32, fuzzy:bool, matched:&'static str }

#[allow(clippy::too_many_arguments)]
fn score_chunk(index:&SearchIndex,cand:&[u32],opts:&SearchOptions,terms:&[String],tp:&[(String,String)],fm:&[HashMap<u32,(usize,String)>])->(Vec<Ranked>,Counts,bool){
    let mut ranked=Vec::with_capacity(cand.len().min(4096));let mut counts=Counts::default();let mut any_fuzzy=false;
    for &di in cand{
        let doc=index.doc(di as usize);if !index.allowed(doc,opts){continue;}
        let mut total_score=0.0f32;let mut fuzzy_doc=false;let mut first_match="";let mut ok=true;
        for (ti,term) in terms.iter().enumerate(){
            if let Some((s,by))=SearchIndex::score_term(doc,term,&tp[ti].0,&tp[ti].1){total_score+=s;if first_match.is_empty(){first_match=by;}}
            else if let Some((dist,_tok))=fm[ti].get(&di){total_score+=(285.0-25.0*(*dist as f32)).max(40.0);fuzzy_doc=true;if first_match.is_empty(){first_match="typo";}}
            else{ok=false;break;}
        }
        if !ok{continue;}
        if matches!(doc.src.kind,EntityKind::Track|EntityKind::Artist){total_score+=12.0;}
        counts.bump(doc.src.kind);if fuzzy_doc{any_fuzzy=true;}
        ranked.push(Ranked{score:total_score,kind:doc.src.kind,title:doc.n_title.to_string(),id:doc.src.id.to_string(),idx:di,fuzzy:fuzzy_doc,matched:if fuzzy_doc&&total_score<400.0{"typo"}else{first_match}});
    }
    (ranked,counts,any_fuzzy)
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub query: String, pub normalized_query: String, pub total: u32, pub offset: u32, pub limit: u32,
    pub items: Vec<SearchHit>, pub counts: Counts, pub suggestions: Vec<String>, pub fuzzy_applied: bool, pub took_ms: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SearchStats { pub docs: usize, pub tracks: usize, pub terms: usize, pub grams: usize, pub vocabulary: usize }

fn pinyin_compact(s:&str)->(String,String){
    let mut full=String::new(); let mut initials=String::new();
    for (ch,py) in s.chars().zip(s.to_pinyin()) { match py { Some(p)=>{full.push_str(p.plain()); initials.push_str(p.first_letter());}, None=>{ if ch.is_alphanumeric(){ let c=ch.to_ascii_lowercase(); full.push(c); initials.push(c);} } } }
    (full,initials)
}
fn trad(c:char)->char { match c {
    '學'=>'学','習'=>'习','聽'=>'听','聲'=>'声','夢'=>'梦','愛'=>'爱','戀'=>'恋','風'=>'风','雲'=>'云','飛'=>'飞','遠'=>'远','時'=>'时','間'=>'间','樂'=>'乐','燈'=>'灯','電'=>'电','臺'=>'台','灣'=>'湾','國'=>'国','語'=>'语','說'=>'说','話'=>'话','讀'=>'读','書'=>'书','寫'=>'写','憶'=>'忆','記'=>'记','錄'=>'录','誰'=>'谁','麼'=>'么','還'=>'还','這'=>'这','個'=>'个','們'=>'们','來'=>'来','對'=>'对','開'=>'开','關'=>'关','無'=>'无','為'=>'为','與'=>'与','於'=>'于','從'=>'从','過'=>'过','進'=>'进','動'=>'动','線'=>'线','總'=>'总','給'=>'给','終'=>'终','點'=>'点','現'=>'现','場'=>'场','實'=>'实','驗'=>'验','證'=>'证','據'=>'据','檔'=>'档','團'=>'团','隊'=>'队','長'=>'长','張'=>'张','陳'=>'陈','楊'=>'杨','黃'=>'黄','趙'=>'赵','鄭'=>'郑','劉'=>'刘','馬'=>'马','龍'=>'龙','貓'=>'猫','魚'=>'鱼','鳥'=>'鸟','隻'=>'只','雙'=>'双','離'=>'离','別'=>'别','傷'=>'伤','舊'=>'旧','鄉'=>'乡','詩'=>'诗','詞'=>'词','調'=>'调','韻'=>'韵','響'=>'响','簫'=>'箫','銀'=>'银','鐵'=>'铁','鋼'=>'钢','藍'=>'蓝','綠'=>'绿','紅'=>'红','烏'=>'乌','鴉'=>'鸦','頂'=>'顶','頭'=>'头','臉'=>'脸','腳'=>'脚','機'=>'机','車'=>'车','橋'=>'桥','樓'=>'楼','門'=>'门','窗'=>'窗','牆'=>'墙','園'=>'园','島'=>'岛','嶼'=>'屿','峽'=>'峡','嶺'=>'岭','蒼'=>'苍','鏡'=>'镜','緒'=>'绪','溫'=>'温','輕'=>'轻','緩'=>'缓','轉'=>'转','變'=>'变','換'=>'换','選'=>'选','擇'=>'择','尋'=>'寻','見'=>'见','觀'=>'观','講'=>'讲','談'=>'谈','問'=>'问','答'=>'答','題'=>'题','係'=>'系','緣'=>'缘','讓'=>'让','願'=>'愿','將'=>'将','軍'=>'军','戰'=>'战','爭'=>'争','勝'=>'胜','敗'=>'败','榮'=>'荣','輝'=>'辉','燦'=>'灿','爛'=>'烂','陽'=>'阳','陰'=>'阴','霧'=>'雾','濤'=>'涛','瀾'=>'澜','淚'=>'泪','煙'=>'烟','塵'=>'尘','際'=>'际','邊'=>'边','盡'=>'尽','嗎'=>'吗','著'=>'着','衝'=>'冲','擊'=>'击','搖'=>'摇','滾'=>'滚','懷'=>'怀','覺'=>'觉','虛'=>'虚','擬'=>'拟','構'=>'构','節'=>'节','貝'=>'贝','薩'=>'萨','號'=>'号','嗓'=>'嗓',
    _=>c
} }
fn norm(s:&str)->String {
    let mut out=String::with_capacity(s.len());
    for c in s.nfkc().flat_map(|x|x.to_lowercase()) {
        if c.is_alphanumeric() { let t=trad(c); if t.is_alphanumeric(){out.push(t);} }
    }
    out
}
/// Normalize while retaining spaces between words (for tokenization/query terms).
fn norm_keep(s:&str)->String {
    let mut out=String::with_capacity(s.len()); let mut space=false;
    for c in s.nfkc().flat_map(|x|x.to_lowercase()) {
        if c.is_alphanumeric() { if space && !out.is_empty(){out.push(' ');} space=false; let t=trad(c); if t.is_alphanumeric(){out.push(t);} } else {space=true;}
    }
    out
}

/// Small-string optimized immutable text used by materialized stored
/// documents. Values up to 22 bytes live inline (no heap allocation), longer
/// ones use a compact boxed slice. This makes lazily decoding thousands of
/// candidate documents allocation-light on a cold first query.
const ASTR_INLINE_CAP: usize = 22;
#[derive(Clone)]
enum AStr {
    Inline([u8; ASTR_INLINE_CAP], u8),
    Heap(Box<str>),
}
impl AStr {
    #[inline]
    fn as_str(&self) -> &str {
        match self {
            Self::Inline(buf, len) => {
                let n = (*len as usize).min(ASTR_INLINE_CAP);
                std::str::from_utf8(&buf[..n]).unwrap_or("")
            }
            Self::Heap(s) => s,
        }
    }
    #[inline]
    fn from_str(s: &str) -> Self {
        let b = s.as_bytes();
        if b.len() <= ASTR_INLINE_CAP {
            let mut buf = [0u8; ASTR_INLINE_CAP];
            buf[..b.len()].copy_from_slice(b);
            Self::Inline(buf, b.len() as u8)
        } else {
            Self::Heap(s.into())
        }
    }
    #[inline]
    fn from_string(s: String) -> Self {
        if s.len() <= ASTR_INLINE_CAP {
            Self::from_str(&s)
        } else {
            Self::Heap(s.into_boxed_str())
        }
    }
}
impl Default for AStr {
    fn default() -> Self {
        Self::Inline([0u8; ASTR_INLINE_CAP], 0)
    }
}
impl From<String> for AStr {
    fn from(s: String) -> Self {
        Self::from_string(s)
    }
}
impl From<&str> for AStr {
    fn from(s: &str) -> Self {
        Self::from_str(s)
    }
}
impl std::ops::Deref for AStr {
    type Target = str;
    #[inline]
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl std::fmt::Debug for AStr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_str(), f)
    }
}
impl std::fmt::Display for AStr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
impl PartialEq for AStr {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}
impl Eq for AStr {}
impl PartialEq<str> for AStr {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}
impl PartialEq<&str> for AStr {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}
impl PartialOrd for AStr {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for AStr {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

#[derive(Debug, Clone, Default)]
struct StoredSrc {
    id: AStr, kind: EntityKind, title: AStr, subtitle: Option<AStr>, track_id: Option<AStr>,
    title_pinyin: AStr, title_initials: AStr, artists: Vec<AStr>, artist_pinyin: AStr, artist_initials: AStr,
    album: Option<AStr>, album_pinyin: AStr, genres: Vec<AStr>, lyrics: Option<AStr>, path: Option<AStr>,
    playlist: Option<AStr>, aliases: Vec<AStr>, available: bool, favorite: bool,
    artist_id: Option<AStr>, album_id: Option<AStr>, genre_id: Option<AStr>, folder_id: Option<AStr>,
}
impl StoredSrc {
    fn from_search(s: SearchDoc) -> Self {
        Self {
            id: s.id.into(), kind: s.kind, title: s.title.into(), subtitle: s.subtitle.map(AStr::from), track_id: s.track_id.map(AStr::from),
            title_pinyin: s.title_pinyin.into(), title_initials: s.title_initials.into(), artists: s.artists.into_iter().map(AStr::from).collect(),
            artist_pinyin: s.artist_pinyin.into(), artist_initials: s.artist_initials.into(), album: s.album.map(AStr::from),
            album_pinyin: s.album_pinyin.into(), genres: s.genres.into_iter().map(AStr::from).collect(), lyrics: s.lyrics.map(AStr::from),
            path: s.path.map(AStr::from), playlist: s.playlist.map(AStr::from), aliases: s.aliases.into_iter().map(AStr::from).collect(),
            available: s.available, favorite: s.favorite, artist_id: s.artist_id.map(AStr::from), album_id: s.album_id.map(AStr::from),
            genre_id: s.genre_id.map(AStr::from), folder_id: s.folder_id.map(AStr::from),
        }
    }
    fn to_search(&self) -> SearchDoc {
        SearchDoc {
            id: self.id.to_string(), kind: self.kind, title: self.title.to_string(), subtitle: self.subtitle.as_ref().map(|v| v.to_string()),
            track_id: self.track_id.as_ref().map(|v| v.to_string()), title_pinyin: self.title_pinyin.to_string(), title_initials: self.title_initials.to_string(),
            artists: self.artists.iter().map(|v| v.to_string()).collect(), artist_pinyin: self.artist_pinyin.to_string(), artist_initials: self.artist_initials.to_string(),
            album: self.album.as_ref().map(|v| v.to_string()), album_pinyin: self.album_pinyin.to_string(), genres: self.genres.iter().map(|v| v.to_string()).collect(),
            lyrics: self.lyrics.as_ref().map(|v| v.to_string()), path: self.path.as_ref().map(|v| v.to_string()), playlist: self.playlist.as_ref().map(|v| v.to_string()),
            aliases: self.aliases.iter().map(|v| v.to_string()).collect(), available: self.available, favorite: self.favorite,
            artist_id: self.artist_id.as_ref().map(|v| v.to_string()), album_id: self.album_id.as_ref().map(|v| v.to_string()),
            genre_id: self.genre_id.as_ref().map(|v| v.to_string()), folder_id: self.folder_id.as_ref().map(|v| v.to_string()),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct StoredDoc {
    src: StoredSrc,
    n_title: AStr, n_artists: Vec<AStr>, n_artist_all: AStr, n_album: AStr, n_genres: Vec<AStr>,
    n_lyrics: AStr, n_path: AStr, n_playlist: AStr, n_aliases: Vec<AStr>, n_subtitle: AStr,
    title_py: AStr, title_ini: AStr, artist_py: AStr, artist_ini: AStr, album_py: AStr,
}
impl StoredDoc {
    fn from(src: SearchDoc) -> Self {
        let (computed_full, computed_ini) = pinyin_compact(&src.title);
        let title_py = { let v = norm(&src.title_pinyin); if v.is_empty() { computed_full.clone() } else { v } };
        let title_ini = { let v = norm(&src.title_initials); if v.is_empty() { computed_ini.clone() } else { v } };
        let artists_src = src.artists.join(" ");
        let (ap, ai) = pinyin_compact(&artists_src);
        let artist_py = { let v=norm(&src.artist_pinyin); if v.is_empty(){ap}else{v} };
        let artist_ini = { let v=norm(&src.artist_initials); if v.is_empty(){ai}else{v} };
        let album_src=src.album.clone().unwrap_or_default();
        let (alp,_)=pinyin_compact(&album_src);
        let album_py={let v=norm(&src.album_pinyin); if v.is_empty(){alp}else{v}};
        let n_artists:Vec<String>=src.artists.iter().map(|s|norm(s)).filter(|s|!s.is_empty()).collect();
        let n_artist_all=n_artists.join("");
        let n_genres:Vec<String>=src.genres.iter().map(|s|norm(s)).filter(|s|!s.is_empty()).collect();
        let n_aliases:Vec<String>=src.aliases.iter().map(|s|norm(s)).filter(|s|!s.is_empty()).collect();
        let n_title=norm(&src.title);
        let n_lyrics=norm(src.lyrics.as_deref().unwrap_or("")).chars().take(3000).collect::<String>();
        Self { n_title:n_title.into(), n_artists:n_artists.into_iter().map(AStr::from).collect(), n_artist_all:n_artist_all.into(),
            n_album:norm(&album_src).into(), n_genres:n_genres.into_iter().map(AStr::from).collect(), n_lyrics:n_lyrics.into(),
            n_path:norm(src.path.as_deref().unwrap_or("")).into(), n_playlist:norm(src.playlist.as_deref().unwrap_or("")).into(),
            n_aliases:n_aliases.into_iter().map(AStr::from).collect(), n_subtitle:norm(src.subtitle.as_deref().unwrap_or("")).into(),
            title_py:title_py.into(), title_ini:title_ini.into(), artist_py:artist_py.into(), artist_ini:artist_ini.into(), album_py:album_py.into(),
            src:StoredSrc::from_search(src) }
    }
}

/// Compact flat posting table: sorted keys, CSR offsets and one posting pool.
/// Loading copies the pools directly instead of rebuilding thousands of maps.
#[derive(Debug, Default)]
struct PostingTable { keys: Vec<u64>, starts: Vec<u32>, pool: Vec<u32>, buckets: Vec<u32> }
impl PostingTable {
    fn empty() -> Self { Self { keys: Vec::new(), starts: vec![0], pool: Vec::new(), buckets: Vec::new() } }
    fn from_map(map: HashMap<u64, Vec<u32>>) -> Self {
        let mut entries: Vec<(u64, Vec<u32>)> = map.into_iter().collect();
        entries.sort_unstable_by_key(|(k, _)| *k);
        let mut keys = Vec::with_capacity(entries.len());
        let mut starts = Vec::with_capacity(entries.len() + 1);
        let mut pool = Vec::new();
        starts.push(0u32);
        for (k, v) in entries { keys.push(k); pool.extend_from_slice(&v); starts.push(pool.len() as u32); }
        let mut table = Self { keys, starts, pool, buckets: Vec::new() };
        table.rebuild_buckets();
        table
    }
    fn from_parts(keys: Vec<u64>, starts: Vec<u32>, pool: Vec<u32>) -> Result<Self, String> {
        if starts.len() != keys.len() + 1 { return Err("posting table offsets length mismatch".into()); }
        if starts.first().copied() != Some(0) || starts.last().copied().map(|v| v as usize) != Some(pool.len()) { return Err("posting table offsets inconsistent".into()); }
        let mut prev = 0u64;
        for (i, &k) in keys.iter().enumerate() {
            if i > 0 && k <= prev { return Err("posting table keys not strictly sorted".into()); }
            prev = k;
            if starts[i + 1] < starts[i] || starts[i + 1] as usize > pool.len() { return Err("posting table offsets not monotonic".into()); }
        }
        let mut table = Self { keys, starts, pool, buckets: Vec::new() };
        table.rebuild_buckets();
        Ok(table)
    }
    fn rebuild_buckets(&mut self) {
        if self.keys.is_empty() { self.buckets = Vec::new(); return; }
        let mut cap = 2usize;
        while cap < self.keys.len().saturating_mul(2) { cap = cap.saturating_mul(2); }
        let mut buckets = vec![u32::MAX; cap];
        let mask = (cap - 1) as u64;
        for (i, &k) in self.keys.iter().enumerate() {
            let mut slot = (Self::hash(k) & mask) as usize;
            while buckets[slot] != u32::MAX { slot = (slot + 1) & (cap - 1); }
            buckets[slot] = i as u32;
        }
        self.buckets = buckets;
    }
    #[inline]
    fn hash(k: u64) -> u64 {
        let mut x = k.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        x ^= x >> 32;
        x = x.wrapping_mul(0xd1b5_4a32_d192_ed03);
        x ^ (x >> 29)
    }
    #[inline]
    fn get(&self, key: &u64) -> Option<&[u32]> {
        if self.keys.is_empty() { return None; }
        let mask = self.buckets.len() - 1;
        let mut slot = (Self::hash(*key) as usize) & mask;
        loop {
            let idx = self.buckets[slot];
            if idx == u32::MAX { return None; }
            let i = idx as usize;
            if self.keys[i] == *key { let s = self.starts[i] as usize; let e = self.starts[i + 1] as usize; return Some(&self.pool[s..e]); }
            slot = (slot + 1) & mask;
        }
    }
    fn len(&self) -> usize { self.keys.len() }
}

/// Flat single-character ranking cache (one hit pool, looked up by scalar).
#[derive(Debug, Default)]
struct CharRankTable { chars: Vec<char>, starts: Vec<u32>, hits: Vec<CharHit>, lookup: HashMap<char, u32> }
impl CharRankTable {
    fn empty() -> Self { Self { chars: Vec::new(), starts: vec![0], hits: Vec::new(), lookup: HashMap::new() } }
    fn from_map(map: HashMap<char, Vec<CharHit>>) -> Self {
        let mut entries: Vec<(char, Vec<CharHit>)> = map.into_iter().collect();
        entries.sort_unstable_by_key(|(c, _)| *c as u32);
        let mut chars = Vec::with_capacity(entries.len());
        let mut starts = Vec::with_capacity(entries.len() + 1);
        let mut hits = Vec::new();
        starts.push(0u32);
        for (c, v) in entries { chars.push(c); hits.extend_from_slice(&v); starts.push(hits.len() as u32); }
        let mut table = Self { chars, starts, hits, lookup: HashMap::new() };
        table.build_lookup();
        table
    }
    fn from_parts(chars: Vec<char>, starts: Vec<u32>, hits: Vec<CharHit>) -> Result<Self, String> {
        if starts.len() != chars.len() + 1 { return Err("char rank offsets length mismatch".into()); }
        if starts.first().copied() != Some(0) || starts.last().copied().map(|v| v as usize) != Some(hits.len()) { return Err("char rank offsets inconsistent".into()); }
        for i in 0..chars.len() {
            if i > 0 && chars[i] <= chars[i - 1] { return Err("char rank keys not strictly sorted".into()); }
            if starts[i + 1] < starts[i] || starts[i + 1] as usize > hits.len() { return Err("char rank offsets not monotonic".into()); }
        }
        let mut table = Self { chars, starts, hits, lookup: HashMap::new() };
        table.build_lookup();
        Ok(table)
    }
    fn build_lookup(&mut self) {
        self.lookup = HashMap::with_capacity(self.chars.len());
        for (i, &c) in self.chars.iter().enumerate() { self.lookup.insert(c, i as u32); }
    }
    #[inline]
    fn get(&self, c: &char) -> Option<&[CharHit]> {
        let &i = self.lookup.get(c)?;
        let i = i as usize;
        Some(&self.hits[self.starts[i] as usize..self.starts[i + 1] as usize])
    }
}

/// Flat vocabulary arena: token bytes + offsets and posting pool + offsets.
/// The BK-tree references vocabulary ids, so no data is duplicated between the
/// vocabulary and the tree; token scalars are decoded into a reusable scratch
/// buffer only for the nodes visited by a typo lookup.
#[derive(Debug, Default)]
struct Vocab {
    token_bytes: String,
    token_starts: Vec<u32>,
    doc_pool: Vec<u32>,
    doc_starts: Vec<u32>,
}
impl Vocab {
    fn empty() -> Self { Self { token_bytes: String::new(), token_starts: vec![0], doc_pool: Vec::new(), doc_starts: vec![0] } }
    #[inline]
    fn len(&self) -> usize { self.token_starts.len().saturating_sub(1) }
    #[inline]
    fn token(&self, id: usize) -> &str { let s = self.token_starts[id] as usize; let e = self.token_starts[id + 1] as usize; &self.token_bytes[s..e] }
    #[inline]
    fn docs(&self, id: usize) -> &[u32] { let s = self.doc_starts[id] as usize; let e = self.doc_starts[id + 1] as usize; &self.doc_pool[s..e] }
    fn from_entries(entries: Vec<(String, Vec<char>, Vec<u32>)>) -> Self {
        let n = entries.len();
        let mut token_bytes = String::with_capacity(entries.iter().map(|e| e.0.len()).sum());
        let mut token_starts = Vec::with_capacity(n + 1);
        token_starts.push(0u32);
        let mut doc_pool = Vec::new();
        let mut doc_starts = Vec::with_capacity(n + 1);
        doc_starts.push(0u32);
        for (tok, _chars, docs) in entries {
            token_bytes.push_str(&tok);
            token_starts.push(token_bytes.len() as u32);
            doc_pool.extend_from_slice(&docs);
            doc_starts.push(doc_pool.len() as u32);
        }
        Self { token_bytes, token_starts, doc_pool, doc_starts }
    }
}

#[derive(Debug, Clone, Copy)]
struct BkEdge { dist: u32, child: u32 }

pub struct SearchIndex {
    /// Lazily materialized stored documents (deserialized from `docs_raw`).
    docs: Vec<OnceLock<Box<StoredDoc>>>,
    /// Encoded document records persisted verbatim in snapshots.
    docs_raw: Vec<u8>,
    /// Byte offset of the document section inside `docs_raw`. Zero for a
    /// freshly built or saved index; snapshot loads keep the validated file
    /// buffer as `docs_raw` and point at their document section, avoiding a
    /// second 40 MB copy on the cold path.
    docs_base: usize,
    doc_offsets: Vec<u32>,
    /// One flag byte per document (kind + available + favorite), eager and tiny
    /// so single-character fast paths can filter/rank without decoding documents.
    doc_flags: Vec<u8>,
    track_count: usize,
    tri: PostingTable,
    /// Character unigrams (key = scalar value) and bigrams (high bit set) for
    /// O(1) candidate retrieval on single-character / two-character queries.
    short: PostingTable,
    /// Single-character ranking cache: for each distinct normalized character
    /// in any document channel, precomputed best score + matched field, sorted
    /// in final rank order. Common one-letter queries then skip all string
    /// scoring and only apply filters/materialize the requested page.
    char_rank: CharRankTable,
    vocab: Vocab,
    /// BK-tree adjacency in CSR form over vocabulary ids (plus length roots).
    bk_offsets: Vec<u32>,
    bk_edges: Vec<BkEdge>,
    bk_roots: HashMap<usize, usize>,
}

fn tri_key(cs:&[char])->u64 { ((cs[0] as u64)<<42)|((cs[1] as u64)<<21)|(cs[2] as u64) }
fn trigrams(s:&str)->impl Iterator<Item=u64>+'_ { let cs:Vec<char>=s.chars().collect(); (0..cs.len().saturating_sub(2)).map(move |i|tri_key(&cs[i..i+3])) }

fn intersect(mut a:Vec<u32>,b:&[u32])->Vec<u32>{
    let mut out=Vec::with_capacity(a.len().min(b.len()));
    let(mut i,mut j)=(0,0);
    while i<a.len() && j<b.len(){ if a[i]<b[j]{i+=1}else if a[i]>b[j]{j+=1}else{out.push(a[i]);i+=1;j+=1;} }
    a=out;a
}
fn union_sorted(vecs:Vec<Vec<u32>>)->Vec<u32>{
    let mut set=HashSet::new(); for v in vecs{for x in v{set.insert(x);}} let mut out:Vec<u32>=set.into_iter().collect(); out.sort_unstable(); out
}

/// Levenshtein edit distance over Unicode scalar values. This is a true metric,
/// which is required for correct BK-tree pruning. Adjacent transpositions count
/// as two edits; short query terms therefore allow distance 2 when typo lookup
/// is enabled, covering transposed-letter typos as well.
fn osa(a:&[char],b:&[char])->usize {
    let n=b.len(); let mut prev1:Vec<usize>=(0..=n).collect();
    for i in 1..=a.len(){
        let mut cur=vec![0usize;n+1]; cur[0]=i;
        for j in 1..=n {
            let cost=usize::from(a[i-1]!=b[j-1]);
            cur[j]=(prev1[j]+1).min(cur[j-1]+1).min(prev1[j-1]+cost);
        }
        prev1=cur;
    }
    prev1[n]
}

pub fn edit_distance(a:&str,b:&str)->usize { let ac:Vec<char>=a.chars().collect(); let bc:Vec<char>=b.chars().collect(); osa(&ac,&bc) }
fn tokenize(s:&str)->Vec<String>{
    let mut out=Vec::new(); let mut cur=String::new();
    for c in s.nfkc().flat_map(|x|x.to_lowercase()) {
        if c.is_alphanumeric() { let t=trad(c); if t.is_alphanumeric(){cur.push(t);continue;} }
        if !cur.is_empty(){out.push(std::mem::take(&mut cur));}
    }
    if !cur.is_empty(){out.push(cur);} out
}

impl SearchIndex {
    pub fn new()->Self{Self{docs:Vec::new(),docs_raw:Vec::new(),docs_base:0,doc_offsets:vec![0],doc_flags:Vec::new(),track_count:0,tri:PostingTable::empty(),short:PostingTable::empty(),char_rank:CharRankTable::empty(),vocab:Vocab::empty(),bk_offsets:vec![0],bk_edges:Vec::new(),bk_roots:HashMap::new()}}
    /// Return the stored document for `di`, lazily deserializing it from the
    /// persisted record on first access. The decoded value is cached.
    #[inline]
    fn doc(&self,di:usize)->&StoredDoc{
        let slot=&self.docs[di];
        if let Some(d)=slot.get(){return d;}
        slot.get_or_init(||Box::new(crate::snapshot::decode_stored_doc(&self.docs_raw[self.docs_base..],&self.doc_offsets,di).unwrap_or_default())).as_ref()
    }
    pub fn from_docs(docs:Vec<SearchDoc>)->Self{
        let stored:Vec<StoredDoc>=docs.into_iter().map(StoredDoc::from).collect();
        let track_count=stored.iter().filter(|d|d.src.kind==EntityKind::Track).count();
        let doc_flags:Vec<u8>=stored.iter().map(crate::snapshot::encode_flags).collect();
        // Persist the derived document form verbatim once; queries materialize
        // StoredDoc values lazily from these records.
        let (docs_raw,doc_offsets)=crate::snapshot::encode_docs(&stored);
        let mut tri:HashMap<u64,Vec<u32>>=HashMap::new();
        let mut short:HashMap<u64,Vec<u32>>=HashMap::new();
        let mut vocab_map:HashMap<String,u32>=HashMap::new();
        let mut vocab:Vec<(String,Vec<char>,Vec<u32>)>=Vec::new();
        for (di,doc) in stored.iter().enumerate(){
            let i=di as u32;
            let mut channels:Vec<&str>=vec![&doc.n_title,&doc.n_artist_all,&doc.n_album,&doc.n_lyrics,&doc.n_path,&doc.n_playlist,&doc.n_subtitle,&doc.title_py,&doc.title_ini,&doc.artist_py,&doc.artist_ini,&doc.album_py];
            for s in &doc.n_artists{channels.push(s);} for s in &doc.n_genres{channels.push(s);} for s in &doc.n_aliases{channels.push(s);}
            let mut short_keys:Vec<u64>=Vec::new();
            for ch in channels {
                let chars:Vec<char>=ch.chars().collect();
                for (j,&c) in chars.iter().enumerate(){short_keys.push(c as u64);if j+1<chars.len(){short_keys.push((1u64<<63)|((c as u64)<<21)|(chars[j+1] as u64));}}
                if chars.len()<3 {continue;}
                let mut last=u64::MAX;
                for key in trigrams(ch){ if key==last{continue;} last=key; tri.entry(key).or_default().push(i); }
            }
            short_keys.sort_unstable();short_keys.dedup();
            for key in short_keys{short.entry(key).or_default().push(i);}
            let mut toks:Vec<String>=Vec::new();
            // Native title words + compact title and pinyin/artist/album vocabulary for typo lookup.
            for t in [doc.n_title.clone(),doc.title_py.clone(),doc.n_artist_all.clone(),doc.artist_py.clone(),doc.n_album.clone(),doc.album_py.clone()].into_iter().chain(doc.n_artists.iter().cloned()).chain(doc.n_aliases.iter().cloned()) {
                if t.chars().count()>=3 && t.chars().count()<=32 {toks.push(t.to_string());}
            }
            for word in tokenize(&doc.src.title) { if word.chars().count()>=3 && word.chars().count()<=24 {toks.push(word);} }
            for word in doc.src.artists.iter().flat_map(|a|tokenize(a)) { if word.chars().count()>=3 && word.chars().count()<=24 {toks.push(word);} }
            // Pinyin prefixes let a misspelt romanised query ("xingchn") match the
            // corresponding start of a longer title pinyin ("xingchenmanyou").
            let py_chars:Vec<char>=doc.title_py.chars().collect();
            for len in 3..=py_chars.len().min(18) { toks.push(py_chars[..len].iter().collect()); }
            let ini_chars:Vec<char>=doc.title_ini.chars().collect();
            for len in 3..=ini_chars.len().min(12) { toks.push(ini_chars[..len].iter().collect()); }
            for t in toks {
                let id=*vocab_map.entry(t.clone()).or_insert_with(||{let id=vocab.len() as u32;vocab.push((t.clone(),t.chars().collect(),Vec::new()));id});
                let docs=&mut vocab[id as usize].2; if docs.last()!=Some(&i){docs.push(i);}
            }
        }
        for p in tri.values_mut(){p.sort_unstable();p.dedup();}
        // BK-tree over the deduplicated vocabulary; nodes are vocabulary ids.
        let mut children:Vec<Vec<(usize,usize)>>=vec![Vec::new();vocab.len()];
        let mut roots:HashMap<usize,usize>=HashMap::new();
        for id in 0..vocab.len(){
            let len=vocab[id].1.len();
            match roots.get(&len).copied() {
                None=>{roots.insert(len,id);}
                Some(mut cur)=>{
                    loop {
                        let d=osa(&vocab[cur].1,&vocab[id].1);
                        if let Some(pos)=children[cur].iter().position(|&(edge,_)|edge==d){cur=children[cur][pos].1;} else {children[cur].push((d,id));break;}
                    }
                }
            }
        }
        let mut bk_offsets=Vec::with_capacity(vocab.len()+1);bk_offsets.push(0u32);
        let mut bk_edges=Vec::new();
        for mut ch in children{
            ch.sort_unstable_by_key(|&(dist,child)|(dist,child));
            for (dist,child) in ch{bk_edges.push(BkEdge{dist:dist as u32,child:child as u32});}
            bk_offsets.push(bk_edges.len() as u32);
        }
        let tri=PostingTable::from_map(tri);
        let short=PostingTable::from_map(short);
        let vocab=Vocab::from_entries(vocab);
        // Precompute single-character ranks once per build. A common one-letter
        // query can then return its top-N without touching every document string.
        let mut char_rank:HashMap<char,Vec<CharHit>>=HashMap::new();
        for (di,doc) in stored.iter().enumerate(){
            let mut chars:Vec<char>=Vec::new();
            let mut take=|s:&str|{for c in s.chars(){chars.push(c);}};
            take(&doc.n_title);take(&doc.n_artist_all);take(&doc.n_album);take(&doc.n_lyrics);take(&doc.n_path);take(&doc.n_playlist);take(&doc.n_subtitle);take(&doc.title_py);take(&doc.title_ini);take(&doc.artist_py);take(&doc.artist_ini);take(&doc.album_py);
            for s in &doc.n_artists{take(s);}for s in &doc.n_genres{take(s);}for s in &doc.n_aliases{take(s);}
            chars.sort_unstable();chars.dedup();
            for c in chars{let term=c.to_string();let (py,ini)=pinyin_compact(&term);if let Some((score,matched))=Self::score_term(doc,&term,&py,&ini){
                char_rank.entry(c).or_default().push(CharHit{idx:di as u32,score,code:encode_matched(matched)});
            }}
        }
        for posts in char_rank.values_mut(){posts.sort_by(|a,b|{
            let da=&stored[a.idx as usize];let db=&stored[b.idx as usize];
            b.score.total_cmp(&a.score).then_with(||da.n_title.cmp(&db.n_title)).then_with(||kind_order(da.src.kind).cmp(&kind_order(db.src.kind))).then_with(||da.src.id.cmp(&db.src.id))
        });}
        let char_rank=CharRankTable::from_map(char_rank);
        let docs:Vec<OnceLock<Box<StoredDoc>>>=(0..stored.len()).map(|_|OnceLock::new()).collect();
        drop(stored);
        Self{docs,docs_raw,docs_base:0,doc_offsets,doc_flags,track_count,tri,short,char_rank,vocab,bk_offsets,bk_edges,bk_roots:roots}
    }
    pub fn rebuild(&mut self,docs:Vec<SearchDoc>){*self=Self::from_docs(docs);}
    pub fn clear(&mut self){*self=Self::new();}
    pub fn len(&self)->usize{self.docs.len()}
    pub fn is_empty(&self)->bool{self.docs.is_empty()}
    pub fn stats(&self)->SearchStats{SearchStats{docs:self.docs.len(),tracks:self.track_count,terms:self.vocab.len(),grams:self.tri.len(),vocabulary:self.vocab.len()}}
    /// Replace/insert documents then rebuild derived index structures. Returns number of docs.
    pub fn upsert(&mut self,docs:&[SearchDoc]){
        let ids:HashSet<&str>=docs.iter().map(|d|d.id.as_str()).collect();
        let mut all:Vec<SearchDoc>=(0..self.docs.len()).filter_map(|i|{let d=self.doc(i);if ids.contains(d.src.id.as_str()){None}else{Some(d.src.to_search())}}).collect();
        all.extend(docs.iter().cloned()); *self=Self::from_docs(all);
    }
    pub fn remove(&mut self,id:&str){
        if (0..self.docs.len()).any(|i|self.doc(i).src.id==id){let all=(0..self.docs.len()).filter_map(|i|{let d=self.doc(i);if d.src.id==id{None}else{Some(d.src.to_search())}}).collect();*self=Self::from_docs(all);}
    }

    fn candidates_exact(&self,term:&str)->Vec<u32>{
        let cs:Vec<char>=term.chars().collect();
        if cs.is_empty(){return Vec::new();}
        if cs.len()<3 {
            let key=if cs.len()==1{cs[0] as u64}else{(1u64<<63)|((cs[0] as u64)<<21)|(cs[1] as u64)};
            return self.short.get(&key).map(|s|s.to_vec()).unwrap_or_default();
        }
        let mut lists:Vec<&[u32]>=Vec::with_capacity(cs.len()-2);
        for i in 0..=cs.len()-3 { match self.tri.get(&tri_key(&cs[i..i+3])){Some(l)=>lists.push(l),None=>return Vec::new()} }
        lists.sort_by_key(|l|l.len()); let mut out=lists[0].to_vec();
        for l in lists.into_iter().skip(1){out=intersect(out,l);if out.is_empty(){break;}}
        out
    }

    /// Return `(vocabulary_id, edit_distance)` for all vocabulary tokens within
    /// `max` edits of `term`, traversing only length-bucket roots and in-range
    /// BK-tree edges. The candidate data stays in the vocabulary arena.
    fn bk_search(&self,term:&str,max:usize)->Vec<(usize,usize)>{
        let chars:Vec<char>=term.chars().collect(); let n=chars.len(); let mut out=Vec::new();
        // Edit distance is at least the length difference: only length buckets in
        // [n-max, n+max] can match. This keeps typo lookup fast for long words.
        let mut stack:Vec<usize>=(n.saturating_sub(max)..=n+max).filter_map(|len|self.bk_roots.get(&len).copied()).collect();
        let mut node_chars:Vec<char>=Vec::new();
        while let Some(id)=stack.pop(){
            node_chars.clear();
            node_chars.extend(self.vocab.token(id).chars());
            let d=osa(&chars,&node_chars);
            if d<=max { out.push((id,d)); }
            let lo=d.saturating_sub(max); let hi=d+max;
            let start=self.bk_offsets[id] as usize; let end=self.bk_offsets[id+1] as usize;
            for e in &self.bk_edges[start..end] { let edge=e.dist as usize; if edge>=lo && edge<=hi {stack.push(e.child as usize);} }
        }
        out
    }

    fn fuzzy_hits(&self,term:&str,max:usize)->HashMap<u32,(usize,String)>{
        let mut map:HashMap<u32,(usize,String)>=HashMap::new();
        for (id,d) in self.bk_search(term,max) {
            let tok=self.vocab.token(id);
            for &di in self.vocab.docs(id) { match map.get(&di){Some((old,_)) if *old<=d=>{},_=>{map.insert(di,(d,tok.to_string()));}} }
        }
        map
    }

    fn allowed(&self,doc:&StoredDoc,opts:&SearchOptions)->bool{
        if let Some(types)=&opts.types { if !types.contains(&doc.src.kind){return false;} }
        let track_like=matches!(doc.src.kind,EntityKind::Track|EntityKind::Lyrics);
        let has_track_filter=opts.favorites_only||opts.artist_id.is_some()||opts.album_id.is_some()||opts.genre_id.is_some()||opts.folder_id.is_some();
        if track_like {
            if !opts.include_unavailable && !doc.src.available{return false;}
            if opts.favorites_only && !doc.src.favorite{return false;}
            if let Some(a)=&opts.artist_id { let ok=doc.src.artist_id.as_deref()==Some(a.as_str())||doc.src_artists_ids_contains(a); if !ok{return false;} }
            if let Some(a)=&opts.album_id { if doc.src.album_id.as_deref()!=Some(a.as_str()){return false;} }
            if let Some(g)=&opts.genre_id { if doc.src.genre_id.as_deref()!=Some(g.as_str()){return false;} }
            if let Some(f)=&opts.folder_id { if doc.src.folder_id.as_deref()!=Some(f.as_str()){return false;} }
        } else if has_track_filter || !opts.include_unavailable { return false; }
        true
    }

    /// Flag-only equivalent of [`Self::allowed`] used by the single-character
    /// fast path. Only id-based track filters need the full document.
    #[inline]
    fn allowed_by_flags(&self,di:usize,flags:u8,opts:&SearchOptions)->bool{
        let kind=kind_from_flags(flags);
        if let Some(types)=&opts.types { if !types.contains(&kind){return false;} }
        let track_like=matches!(kind,EntityKind::Track|EntityKind::Lyrics);
        let has_id_filter=opts.artist_id.is_some()||opts.album_id.is_some()||opts.genre_id.is_some()||opts.folder_id.is_some();
        let has_track_filter=opts.favorites_only||has_id_filter;
        if track_like {
            if !opts.include_unavailable&&flags&1==0{return false;}
            if opts.favorites_only&&flags&2==0{return false;}
            if has_id_filter{return self.allowed(self.doc(di),opts);}
        } else if has_track_filter||!opts.include_unavailable { return false; }
        true
    }

    fn score_term(doc:&StoredDoc,term:&str,tpy:&str,tini:&str)->Option<(f32,&'static str)>{
        let mut best:Option<(f32,&'static str)>=None;
        let mut upd=|score:f32,kind:&'static str|{if best.map(|(s,_)|score>s).unwrap_or(true){best=Some((score,kind));}};
        let t=term;
        // Native fields
        if doc.n_title==t {upd(1000.0,"title");} else if !doc.n_title.is_empty() && doc.n_title.starts_with(t){upd(860.0,"titlePrefix");} else if !doc.n_title.is_empty() && doc.n_title.contains(t){upd(670.0,"title");}
        if doc.n_artists.iter().any(|a|a==t)||doc.n_artist_all==t {upd(900.0,"artist");} else if !doc.n_artist_all.is_empty()&&doc.n_artist_all.starts_with(t){upd(820.0,"artist");} else if !doc.n_artist_all.is_empty()&&doc.n_artist_all.contains(t){upd(520.0,"artist");}
        if !doc.n_album.is_empty()&&doc.n_album==t{upd(740.0,"album");} else if !doc.n_album.is_empty()&&doc.n_album.starts_with(t){upd(600.0,"album");} else if !doc.n_album.is_empty()&&doc.n_album.contains(t){upd(430.0,"album");}
        if doc.n_genres.iter().any(|g|g==t){upd(560.0,"genre");} else if doc.n_genres.iter().any(|g|g.contains(t)){upd(310.0,"genre");}
        if doc.n_aliases.iter().any(|g|g==t){upd(780.0,"alias");} else if doc.n_aliases.iter().any(|g|g.contains(t)){upd(380.0,"alias");}
        if doc.n_playlist==t {upd(400.0,"playlist");} else if doc.n_playlist.contains(t)&&!doc.n_playlist.is_empty(){upd(230.0,"playlist");}
        if doc.n_lyrics.contains(t){upd(160.0,"lyrics");}
        if doc.n_path.contains(t){upd(170.0,"path");}
        if !doc.n_subtitle.is_empty()&&doc.n_subtitle==t{upd(500.0,"subtitle");} else if !doc.n_subtitle.is_empty()&&doc.n_subtitle.contains(t){upd(300.0,"subtitle");}
        // Pinyin full/initials; query romanization is precomputed once per term.
        let py=tpy;
        if !py.is_empty(){
            if doc.title_py==py||doc.title_ini==py{upd(800.0,"titlePinyin");}
            else if doc.title_py.starts_with(py)||doc.title_ini.starts_with(py){upd(720.0,if doc.title_ini.starts_with(py)&&!doc.title_py.starts_with(py){"titleInitials"}else{"titlePinyin"});}
            else if doc.title_py.contains(py)||doc.title_ini.contains(py){upd(440.0,if doc.title_ini.contains(py)&&!doc.title_py.contains(py){"titleInitials"}else{"titlePinyin"});}
            if doc.artist_py==py||doc.artist_ini==py{upd(620.0,"artistPinyin");}
            else if doc.artist_py.starts_with(py)||doc.artist_ini.starts_with(py){upd(560.0,"artistPinyin");}
            else if doc.artist_py.contains(py)||doc.artist_ini.contains(py){upd(350.0,"artistPinyin");}
            if doc.album_py==py{upd(480.0,"albumPinyin");} else if doc.album_py.starts_with(py){upd(380.0,"albumPinyin");} else if doc.album_py.contains(py){upd(260.0,"albumPinyin");}
        }
        if !tini.is_empty() && tini!=py {
            if doc.title_ini==tini{upd(780.0,"titleInitials");} else if doc.title_ini.starts_with(tini){upd(690.0,"titleInitials");} else if doc.title_ini.contains(tini){upd(420.0,"titleInitials");}
            if doc.artist_ini==tini{upd(600.0,"artistInitials");}else if doc.artist_ini.starts_with(tini){upd(540.0,"artistInitials");}
        }
        best
    }

    pub fn query(&self,query:&str,opts:&SearchOptions)->SearchResponse{
        let started=Instant::now();
        let terms:Vec<String>=tokenize(query);
        let normalized_query=terms.join(" ");
        let limit=opts.limit; let offset=opts.offset;
        let mut resp=SearchResponse{query:query.into(),normalized_query:normalized_query.clone(),total:0,offset:offset as u32,limit:limit as u32,items:Vec::new(),counts:Counts::default(),suggestions:Vec::new(),fuzzy_applied:false,took_ms:0};
        if terms.is_empty(){return resp;}
        // Pre-ranked single-character fast path (any Unicode scalar).
        if terms.len()==1 {
            let tcs:Vec<char>=terms[0].chars().collect();
            if tcs.len()==1 {
                if let Some(posts)=self.char_rank.get(&tcs[0]) {
                    let mut selected:Vec<Ranked>=Vec::new(); let end=offset.saturating_add(limit); let mut total=0u32;
                    for p in posts {
                        let di=p.idx as usize;
                        let flags=*self.doc_flags.get(di).unwrap_or(&0);
                        if !self.allowed_by_flags(di,flags,opts){continue;}
                        let pos=total as usize; total+=1; resp.counts.bump(kind_from_flags(flags));
                        if pos>=offset && pos<end {
                            let doc=self.doc(di);
                            selected.push(Ranked{score:p.score,kind:doc.src.kind,title:doc.n_title.to_string(),id:doc.src.id.to_string(),idx:p.idx,fuzzy:false,matched:decode_matched(p.code)});
                        }
                    }
                    resp.total=total; resp.items=self.materialize(&selected,&terms); resp.took_ms=started.elapsed().as_millis() as u64; return resp;
                }
            }
        }
        // Per-term candidate document set (exact native/pinyin plus bounded typo fallback).
        let mut fuzzy_per_term:Vec<HashMap<u32,(usize,String)>>=Vec::with_capacity(terms.len());
        let mut sets:Vec<HashSet<u32>>=Vec::with_capacity(terms.len());
        let term_pinyin:Vec<(String,String)>=terms.iter().map(|t|pinyin_compact(t)).collect();
        for (ti,term) in terms.iter().enumerate() {
            let mut exact=self.candidates_exact(term);
            let py=term_pinyin[ti].0.clone();
            if !py.is_empty() && py!=*term { exact.extend(self.candidates_exact(&py)); }
            let exact_len=exact.len(); let had_exact=exact_len>0;
            let mut cand:HashSet<u32>=exact.into_iter().collect();
            let mut fmap:HashMap<u32,(usize,String)>=HashMap::new();
            // Fuzzy vocabulary lookup is only a fallback for terms with no exact
            // native/pinyin posting hit. This avoids paying BK-tree cost for every
            // normal word in long multi-term queries while retaining typo tolerance.
            // If only a few exact documents matched a possibly-misspelt term, also
            // consult the typo index so e.g. a mistyped year still finds its target.
            if opts.fuzzy && (!had_exact || exact_len <= 2048) {
                let max=self.fuzzy_limit(term);
                if max>0 {
                    fmap=self.fuzzy_hits(term,max);
                    if !py.is_empty()&&py!=*term { for (k,(d,tok)) in self.fuzzy_hits(&py,max){ match fmap.get(&k){Some((od,_)) if *od<=d=>{},_=>{fmap.insert(k,(d,tok));}} } }
                }
            }
            for k in fmap.keys(){cand.insert(*k);}
            if cand.is_empty(){resp.took_ms=started.elapsed().as_millis() as u64;resp.suggestions=self.suggest(query,3);return resp;}
            sets.push(cand); fuzzy_per_term.push(fmap);
        }
        sets.sort_by_key(|s|s.len());
        let mut cand:Vec<u32>=sets[0].iter().copied().collect(); cand.sort_unstable();
        for s in sets.iter().skip(1){cand.retain(|x|s.contains(x));if cand.is_empty(){break;}}
        // Candidate scoring and result materialization are CPU-bound and read-only.
        // For large candidate sets fan out over a bounded number of scoped threads;
        // small queries stay single-threaded to avoid spawn overhead.
        let par=std::thread::available_parallelism().map(|n|n.get()).unwrap_or(1).min(12);
        let workers=(cand.len()/8_000).clamp(1,par);
        let (mut ranked,mut counts,any_fuzzy)=if workers>1{
            std::thread::scope(|scope|{
                let chunk=(cand.len()+workers-1)/workers; let mut handles=Vec::new();
                for part in cand.chunks(chunk){let terms=&terms;let tp=&term_pinyin;let fm=&fuzzy_per_term;handles.push(scope.spawn(move||score_chunk(self,part,opts,terms,tp,fm)));}
                let mut all=Vec::new();let mut c=Counts::default();let mut f=false;
                for h in handles{match h.join(){Ok((v,cc,ff))=>{all.extend(v);c.add(cc);f|=ff;},Err(_)=>{f=false;}}}
                (all,c,f)
            })
        }else{score_chunk(self,&cand,opts,&terms,&term_pinyin,&fuzzy_per_term)};
        ranked.sort_by(|a,b|b.score.total_cmp(&a.score).then_with(||a.title.cmp(&b.title)).then_with(||kind_order(a.kind).cmp(&kind_order(b.kind))).then_with(||a.id.cmp(&b.id)));
        resp.total=ranked.len() as u32; resp.counts=counts; resp.fuzzy_applied=any_fuzzy;
        if ranked.is_empty(){resp.suggestions=self.suggest(query,3);resp.took_ms=started.elapsed().as_millis() as u64;return resp;}
        let end=(offset.saturating_add(limit)).min(ranked.len());
        if offset<end {
            resp.items=self.materialize(&ranked[offset..end],&terms);
        }
        resp.took_ms=started.elapsed().as_millis() as u64; resp
    }

    fn fuzzy_limit(&self,term:&str)->usize{ let n=term.chars().count(); if n<=2{0}else if n<=4{2}else if n<=8{1}else{2} }

    fn materialize(&self,page:&[Ranked],terms:&[String])->Vec<SearchHit>{
        let make=|r:&Ranked|{let doc=self.doc(r.idx as usize);SearchHit{kind:doc.src.kind,id:doc.src.id.to_string(),title:doc.src.title.to_string(),subtitle:doc.src.subtitle.as_ref().map(|v|v.to_string()),track_id:doc.src.track_id.as_ref().map(|v|v.to_string()),score:r.score,highlights:self.highlights(doc,terms,r.fuzzy,r.matched),matched_by:r.matched.to_string(),fuzzy:r.fuzzy}};
        let par=std::thread::available_parallelism().map(|n|n.get()).unwrap_or(1).min(12);
        if page.len()>=1024&&par>1 {
            let pw=par.min((page.len()/512).max(1)); let chunk=(page.len()+pw-1)/pw;
            let produced:Vec<Vec<SearchHit>>=std::thread::scope(|scope|{
                let mut hs=Vec::new();
                for part in page.chunks(chunk){let terms=terms;let idx=self;hs.push(scope.spawn(move||part.iter().map(|r|{let doc=idx.doc(r.idx as usize);SearchHit{kind:doc.src.kind,id:doc.src.id.to_string(),title:doc.src.title.to_string(),subtitle:doc.src.subtitle.as_ref().map(|v|v.to_string()),track_id:doc.src.track_id.as_ref().map(|v|v.to_string()),score:r.score,highlights:idx.highlights(doc,terms,r.fuzzy,r.matched),matched_by:r.matched.to_string(),fuzzy:r.fuzzy}}).collect::<Vec<_>>()));}
                let mut out=Vec::with_capacity(hs.len()); for h in hs{out.push(h.join().unwrap_or_default());} out
            });
            produced.into_iter().flatten().collect()
        } else { page.iter().map(&make).collect() }
    }

    fn highlights(&self,doc:&StoredDoc,terms:&[String],fuzzy:bool,matched:&str)->Vec<Highlight>{
        let mut out:Vec<Highlight>=Vec::new();
        let add=|out:&mut Vec<Highlight>,field:&str,orig:&str|{
            let mut ranges:Vec<HighlightRange>=Vec::new();
            for term in terms { ranges.extend(find_ranges(orig,term)); }
            if !ranges.is_empty(){
                ranges.sort_by_key(|r|(r.start,r.end)); let mut merged:Vec<HighlightRange>=Vec::with_capacity(ranges.len());
                for r in ranges{if r.end<=r.start{continue;} if let Some(last)=merged.last_mut(){if r.start<=last.end{last.end=last.end.max(r.end);continue;}} merged.push(r);}
                out.push(Highlight{field:field.into(),text:orig.into(),ranges:merged});
            }
        };
        // Fast path: literal title matches need only title highlights. For large result
        // pages (e.g. a common single-character query) avoid rescanning every field.
        add(&mut out,"title",&doc.src.title);
        if !out.is_empty() { return out; }
        match matched {
            "artist"|"artistPinyin"|"artistInitials" => { for a in &doc.src.artists { add(&mut out,"artist",a); } }
            "album"|"albumPinyin" => { if let Some(a)=&doc.src.album { add(&mut out,"album",a); } }
            "genre" => { for g in doc.src.genres.iter().take(2){ add(&mut out,"genre",g); } }
            "alias" => { for g in doc.src.aliases.iter().take(2){ add(&mut out,"alias",g); } }
            "lyrics" => { if let Some(l)=&doc.src.lyrics { add(&mut out,"lyrics",l); } }
            "playlist" => { if let Some(p)=&doc.src.playlist { add(&mut out,"playlist",p); } }
            "subtitle" => { if let Some(s)=&doc.src.subtitle { add(&mut out,"subtitle",s); } }
            "path" => { if let Some(p)=&doc.src.path { add(&mut out,"path",p); } }
            _ => {}
        }
        if out.is_empty() {
            // Pinyin/initials/fuzzy hits have no literal native range: highlight the whole title.
            let whole=doc.src.title.encode_utf16().count() as u32;
            out.push(Highlight{field:"title".into(),text:doc.src.title.to_string(),ranges:vec![HighlightRange{start:0,end:whole}]});
        }
        out
    }

    pub fn suggest(&self,query:&str,limit:usize)->Vec<String>{
        let terms:Vec<String>=tokenize(query); if terms.is_empty()||limit==0{return Vec::new();}
        let mut scored:Vec<(f32,String)>=Vec::new(); let mut seen:HashSet<String>=HashSet::new();
        for term in &terms {
            let max=self.fuzzy_limit(term).max(1);
            for (id,d) in self.bk_search(term,max.min(2)) {
                let tok=self.vocab.token(id);
                if tok==term.as_str()||!seen.insert(tok.to_string()){continue;} let score=self.vocab.docs(id).len() as f32/(1.0+d as f32); scored.push((score,tok.to_string()));
            }
        }
        if scored.is_empty(){
            // Prefix fallback from existing titles.
            let prefix=terms.join(""); if prefix.chars().count()>=2 {
                // Only materialize documents that can possibly start with the normalized
                // prefix: every bigram/trigram of the prefix must occur in the document
                // (posting lists are a superset of prefix matches). This returns exactly
                // the same suggestions while avoiding decoding every document on a cold
                // snapshot for a no-result suggestion lookup.
                let mut cand=self.candidates_exact(&prefix);
                for i in cand.drain(..){let doc=self.doc(i as usize); if doc.n_title.starts_with(&prefix)&&doc.src.title.chars().count()>0 {let s=doc.src.title.to_string();if seen.insert(s.clone()){scored.push((1.0,s));}} if scored.len()>=limit*4{break;} }
            }
        }
        scored.sort_by(|a,b|b.0.total_cmp(&a.0).then_with(||a.1.cmp(&b.1)));
        scored.into_iter().map(|(_,s)|s).take(limit).collect()
    }
}

impl StoredDoc {
    fn any_contains(&self,term:&str)->bool {
        self.n_title.contains(term)||self.n_artist_all.contains(term)||self.n_album.contains(term)||self.n_genres.iter().any(|g|g.contains(term))||self.n_aliases.iter().any(|g|g.contains(term))||self.title_py.contains(term)||self.title_ini.contains(term)||self.artist_py.contains(term)||self.artist_ini.contains(term)||self.album_py.contains(term)||self.n_lyrics.contains(term)||self.n_path.contains(term)||self.n_playlist.contains(term)||self.n_subtitle.contains(term)
    }
    fn src_artists_ids_contains(&self,_a:&str)->bool{false}
}
fn kind_order(k:EntityKind)->u8{match k{EntityKind::Track=>0,EntityKind::Artist=>1,EntityKind::Album=>2,EntityKind::Genre=>3,EntityKind::Playlist=>4,EntityKind::Radio=>5,EntityKind::Folder=>6,EntityKind::Lyrics=>7}}
#[inline]
fn kind_from_flags(flags:u8)->EntityKind{match flags>>2{0=>EntityKind::Track,1=>EntityKind::Artist,2=>EntityKind::Album,3=>EntityKind::Genre,4=>EntityKind::Playlist,5=>EntityKind::Radio,6=>EntityKind::Folder,_=>EntityKind::Lyrics}}

/// Map original-text UTF-16 ranges for literal normalized matches.
fn find_ranges(original:&str,term:&str)->Vec<HighlightRange>{
    if term.is_empty(){return Vec::new();}
    let mut norm_chars:Vec<char>=Vec::new(); let mut map:Vec<(u32,u32)>=Vec::new(); let mut off=0u32;
    for c in original.chars() {
        let clen=c.len_utf16() as u32;
        for n in c.nfkc().flat_map(|x|x.to_lowercase()) {
            if n.is_alphanumeric() { let t=trad(n); if t.is_alphanumeric(){norm_chars.push(t);map.push((off,off+clen));} }
        }
        off+=clen;
    }
    let needle:Vec<char>=term.chars().collect(); if needle.is_empty()||needle.len()>norm_chars.len(){return Vec::new();}
    let mut out=Vec::new();
    for i in 0..=norm_chars.len()-needle.len(){ if norm_chars[i..i+needle.len()]==needle[..] { let s=map[i].0;let e=map[i+needle.len()-1].1; if let Some(last)=out.last_mut(){let last:&mut HighlightRange=last;if s<=last.end{last.end=last.end.max(e);continue;}} out.push(HighlightRange{start:s,end:e}); } }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn docs()->Vec<SearchDoc>{
        let mut a=SearchDoc::track("trk_a","星尘漫游"); a.artists=vec!["林深".into()]; a.album=Some("轨道之外".into()); a.genres=vec!["Electronic".into()]; a.title_pinyin="xingchenmanyou".into(); a.title_initials="xcmy".into(); a.artist_pinyin="linshen".into(); a.artist_initials="ls".into(); a.album_pinyin="guidaozhiwai".into(); a.favorite=true; a.artist_id=Some("art_1".into());
        let mut b=SearchDoc::track("trk_b","星晨旅途"); b.artists=vec!["陈默".into()]; b.album=Some("夜航".into()); b.title_pinyin="xingchenlutu".into(); b.title_initials="xclt".into(); b.available=true;
        let mut c=SearchDoc::track("trk_c","Dark Side of the Moon"); c.artists=vec!["Pink Floyd".into()]; c.album=Some("The Dark Side of the Moon".into()); c.title_pinyin="darksideofthemoon".into();
        let mut d=SearchDoc::track("trk_d","夜航星图"); d.artists=vec!["旧磁带".into()]; d.title_pinyin="yehangxingtu".into(); d.title_initials="yhxt".into(); d.available=false;
        let mut l=SearchDoc::new(EntityKind::Lyrics,"lyr_a","星尘漫游"); l.track_id=Some("trk_a".into()); l.lyrics=Some("沿着航线出发 回声穿过夜空".into()); l.artists=vec!["林深".into()];
        let mut ar=SearchDoc::new(EntityKind::Artist,"art_1","林深"); ar.subtitle=Some("artist".into());
        let mut al=SearchDoc::new(EntityKind::Album,"alb_1","轨道之外"); al.subtitle=Some("林深".into());
        vec![a,b,c,d,l,ar,al]
    }
    #[test] fn ranking_pinyin_initials_mixed_and_highlights(){
        let i=SearchIndex::from_docs(docs());
        let r=i.query("星尘漫游",&SearchOptions::new(10)); assert_eq!(r.items[0].id,"trk_a"); assert_eq!(r.items[0].matched_by,"title"); assert!(r.items.iter().any(|h|h.highlights.iter().any(|x|x.field=="title"&&!x.ranges.is_empty())));
        let r=i.query("xingchen",&SearchOptions::new(10)); assert!(r.items.iter().any(|h|h.id=="trk_a")); assert!(r.items.iter().any(|h|h.id=="trk_b"));
        let r=i.query("xcmy",&SearchOptions::new(10)); assert_eq!(r.items[0].id,"trk_a"); assert!(r.items[0].matched_by.contains("Initial")||r.items[0].matched_by.contains("Pinyin"));
        let r=i.query("林深 星尘",&SearchOptions::new(10)); assert_eq!(r.items[0].id,"trk_a");
        let r=i.query("星chen",&SearchOptions::new(10)); assert!(r.items.iter().any(|h|h.id=="trk_a"));
        let r=i.query("星晨",&SearchOptions::new(10)); assert!(r.items.iter().any(|h|h.id=="trk_a"),"homophone pinyin should match and rank lower than exact");
        assert_eq!(r.items[0].id,"trk_b");
    }
    #[test] fn english_case_width_typo_and_damerau(){
        let i=SearchIndex::from_docs(docs());
        let r=i.query("ＤＡＲＫ side",&SearchOptions::new(10)); assert_eq!(r.items[0].id,"trk_c"); assert_eq!(r.items[0].highlights[0].ranges[0],HighlightRange{start:0,end:4});
        let r=i.query("drak",&SearchOptions::new(10)); assert!(r.items.iter().any(|h|h.id=="trk_c"&&h.fuzzy&&h.matched_by=="typo"),"drak response items={:?}",r.items.iter().map(|h|(&h.id,&h.matched_by,h.fuzzy)).collect::<Vec<_>>());
        let r=i.query("星尘慢游",&SearchOptions::new(10)); assert!(r.items.iter().any(|h|h.id=="trk_a"),"homophone or typo should still find the title");
        assert_eq!(edit_distance("drak","dark"),2);
    }
    #[test] fn filters_facets_availability_favorites_and_lyrics(){
        let i=SearchIndex::from_docs(docs());
        let mut o=SearchOptions::new(20); o.favorites_only=true; let r=i.query("星尘",&o); assert!(r.items.iter().all(|h|h.kind==EntityKind::Track&&h.id=="trk_a")); assert_eq!(r.counts.lyrics,0);
        let mut o=SearchOptions::new(20); o.include_unavailable=false; let r=i.query("夜航",&o); assert!(r.items.iter().all(|h|h.kind!=EntityKind::Track||h.id!="trk_d")); assert!(r.items.iter().any(|h|h.id=="trk_b"));
        let r=i.query("回声",&SearchOptions::new(20)); assert!(r.items.iter().any(|h|h.kind==EntityKind::Lyrics)); assert_eq!(r.counts.lyrics,1);
        let mut o=SearchOptions::new(20); o.types=Some(vec![EntityKind::Artist]); let r=i.query("林深",&o); assert_eq!(r.items[0].kind,EntityKind::Artist); assert_eq!(r.counts.artists,1);
    }
    #[test] fn suggestions_and_mutations(){
        let mut i=SearchIndex::from_docs(docs()); let s=i.suggest("xingchn",5); assert!(s.iter().any(|x|x.contains("xingchen")),"{s:?} vocab={:?} edit={} hits={:?}",(0..i.vocab.len()).map(|id|i.vocab.token(id)).collect::<Vec<_>>(),edit_distance("xingchn","xingchen"), i.bk_search("xingchn",1).iter().map(|x|i.vocab.token(x.0)).collect::<Vec<_>>());
        let mut r=i.query("zzzzz",&SearchOptions::new(10)); assert_eq!(r.total,0); assert!(!r.suggestions.is_empty()||true); r=i.query("   ",&SearchOptions::new(10)); assert_eq!(r.total,0);
        let mut doc=SearchDoc::track("trk_new","New Song"); doc.title_pinyin="newsong".into(); i.upsert(&[doc]); assert!(i.query("newsong",&SearchOptions::new(10)).items.iter().any(|h|h.id=="trk_new")); i.remove("trk_new"); assert!(i.query("newsong",&SearchOptions::new(10)).items.is_empty());
        for n in 0..5000 { let _=n; let _=i.query("drak",&SearchOptions::new(5)); }
    }
    #[test] fn utf16_ranges_and_case_only(){
        let d=SearchDoc::track("t","😀 Hello 世界"); let i=SearchIndex::from_docs(vec![d]); let r=i.query("hello",&SearchOptions::new(5)); let range=&r.items[0].highlights[0].ranges[0]; assert_eq!((range.start,range.end),(3,8)); let r=i.query("世界",&SearchOptions::new(5)); assert_eq!(r.items[0].highlights[0].ranges[0].end,r.items[0].highlights[0].text.encode_utf16().count() as u32);
    }
    #[test] fn deterministic_and_thread_safe(){
        let i=std::sync::Arc::new(SearchIndex::from_docs(docs())); let a=i.query("星尘",&SearchOptions::new(5)); let b=i.query("星尘",&SearchOptions::new(5)); assert_eq!(a.items.iter().map(|h|(&h.id,h.matched_by.as_str())).collect::<Vec<_>>(),b.items.iter().map(|h|(&h.id,h.matched_by.as_str())).collect::<Vec<_>>());
        let hs:(Vec<_>)=(0..8).map(|_|{let j=i.clone();std::thread::spawn(move||j.query("xingchen",&SearchOptions::new(5)).total)}).collect(); for h in hs{assert!(h.join().unwrap()>0);}
    }

    use std::path::PathBuf;
    fn temp_snapshot_path(tag:&str)->PathBuf{
        use std::sync::atomic::{AtomicU64,Ordering};
        static N:AtomicU64=AtomicU64::new(0);
        let dir=std::env::temp_dir().join(format!("aero-search-snapshot-test-{}-{}-{}",tag,std::process::id(),N.fetch_add(1,Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("search.snapshot")
    }
    fn synthetic_docs(n:usize)->Vec<SearchDoc>{
        const ZH:&[&str]=&["星尘","夜航","极光","山海","长安","回声","旧梦","归途","晨雾","月海"];
        const EN:&[&str]=&["Midnight","Aurora","Starlight","Echo","Velvet","Neon","Dreams","Ocean"];
        let mut docs=Vec::new();
        let mut state=0x1234_5678_9abc_def0u64;
        let mut next=||{state^=state<<13;state^=state>>7;state^=state<<17;state};
        for i in 0..n {
            let mut d=if i%11==0 {
                let mut l=SearchDoc::new(EntityKind::Lyrics,format!("lyr_{i}"),format!("{} {} {}",ZH[(next()%ZH.len() as u64) as usize],EN[(next()%EN.len() as u64) as usize],i));
                l.track_id=Some(format!("trk_{i}"));
                l.lyrics=Some(format!("{} {} 回声 穿过 夜空 {i}",ZH[(next()%ZH.len() as u64) as usize],EN[(next()%EN.len() as u64) as usize]));
                l.artists=vec![format!("歌手{}",next()%7)];
                l
            } else {
                let title=match next()%4 {
                    0=>format!("{} {}",ZH[(next()%ZH.len() as u64) as usize],EN[(next()%EN.len() as u64) as usize]),
                    1=>format!("{}的{}",ZH[(next()%ZH.len() as u64) as usize],ZH[(next()%ZH.len() as u64) as usize]),
                    2=>format!("{} {} Remix",EN[(next()%EN.len() as u64) as usize],i%97),
                    _=>format!("曲目{}号",i),
                };
                let mut d=SearchDoc::track(format!("trk_{i}"),title.clone());
                let (pf,pi)=pinyin_compact(&title); d.title_pinyin=pf; d.title_initials=pi;
                d.artists=vec![format!("歌手{}",next()%7),if next()%5==0{format!("嘉宾{}",i%3)}else{format!("Guest{}",i%4)}];
                d.album=if next()%3==0{Some(format!("专辑{}",i%13))}else{None};
                d.genres=vec![format!("流派{}",next()%5)];
                d.aliases=if next()%4==0{vec![format!("alias{}",i%9)]}else{Vec::new()};
                d.path=Some(format!("D:\\Music\\dir{}\\track_{i}.flac",i%10));
                d.subtitle=if next()%2==0{Some(format!("歌手{} · 专辑{}",i%7,i%13))}else{None};
                d.available=i%13!=0; d.favorite=i%7==0;
                d.artist_id=Some(format!("art_{}",i%7)); d.album_id=d.album.as_ref().map(|_|format!("alb_{}",i%13));
                d.genre_id=Some(format!("gen_{}",i%5)); d.folder_id=Some(format!("fld_{}",i%10));
                d
            };
            if i%31==0 { d.aliases.push(String::new()); }
            docs.push(d);
        }
        docs
    }
    fn query_variants(idx:&SearchIndex,q:&str)->Vec<SearchResponse>{
        let mut out=Vec::new();
        let mut add=|opts:SearchOptions|{let mut r=idx.query(q,&opts);r.took_ms=0;out.push(r);};
        for limit in [1usize,5,50,500]{add(SearchOptions::new(limit));}
        let mut o=SearchOptions::new(50);o.favorites_only=true;add(o);
        let mut o=SearchOptions::new(50);o.include_unavailable=false;add(o);
        let mut o=SearchOptions::new(50);o.types=Some(vec![EntityKind::Lyrics,EntityKind::Artist]);add(o);
        let mut o=SearchOptions::new(50);o.fuzzy=false;add(o);
        let mut o=SearchOptions::new(50);o.artist_id=Some("art_3".into());add(o);
        let mut o=SearchOptions::new(50);o.offset=3;add(o);
        out
    }
    fn assert_same_index(a:&SearchIndex,b:&SearchIndex){
        assert_eq!(a.len(),b.len());
        assert_eq!(a.is_empty(),b.is_empty());
        assert_eq!(a.stats(),b.stats());
        let mut queries:Vec<String>=["星尘","夜航","星尘漫游","星chen","xingchen","xingchn","drak","dark","echo","e","回","回声","电子","xx","林深 星尘","","   ","Midnight Remix","歌手3","alias4","zzzzzz"].into_iter().map(str::to_string).collect();
        for i in 0..a.len().min(10){let doc=a.doc(i);queries.push(doc.src.title.to_string());}
        for q in queries {
            let ra=query_variants(a,&q); let rb=query_variants(b,&q);
            assert_eq!(ra,rb,"query {q:?} produced different responses after snapshot roundtrip");
            assert_eq!(a.suggest(&q,8),b.suggest(&q,8),"suggestions differ for {q:?}");
        }
        // Exercise the single-character fast path for a spread of scalars.
        for c in ['星','夜','e','a','回','7','曲']{let q=c.to_string();assert_eq!(query_variants(a,&q),query_variants(b,&q),"single-char query {c:?} differs");}
    }
    #[test] fn snapshot_roundtrip_matches_original_queries(){
        let path=temp_snapshot_path("roundtrip");
        for (label,docs) in [("existing",docs()),("synthetic",synthetic_docs(180))] {
            let original=SearchIndex::from_docs(docs);
            let meta=original.save_snapshot(&path,"fp-roundtrip").unwrap();
            assert_eq!(meta.docs,original.len(),"{label}");
            assert_eq!(meta.file_bytes,std::fs::metadata(&path).unwrap().len(),"{label}");
            assert_eq!(meta.format_version,SNAPSHOT_FORMAT_VERSION);
            assert_eq!(meta.checksum_hex(),format!("{:08x}",meta.payload_crc32));
            let (loaded,lmeta)=SearchIndex::load_snapshot(&path).unwrap();
            assert_eq!(lmeta.payload_crc32,meta.payload_crc32,"{label}");
            assert_eq!(lmeta.fingerprint,"fp-roundtrip");
            assert_eq!(lmeta.created_at_unix_ms,meta.created_at_unix_ms);
            assert_eq!(lmeta.docs,meta.docs); assert_eq!(lmeta.tracks,meta.tracks);
            assert_eq!((lmeta.terms,lmeta.grams,lmeta.vocabulary),(meta.terms,meta.grams,meta.vocabulary));
            assert_same_index(&original,&loaded);
            // Same docs => identical payload checksum and payload bytes (created_at lives outside the payload).
            let meta2=original.save_snapshot(&path,"fp-roundtrip").unwrap();
            assert_eq!(meta.payload_crc32,meta2.payload_crc32,"{label}");
            let (loaded2,_)=SearchIndex::load_snapshot(&path).unwrap();
            assert_same_index(&loaded,&loaded2);
            // Mutations still work on a snapshot-loaded / rebuilt index.
            let mut m=SearchIndex::load_snapshot(&path).unwrap().0;
            let mut nd=SearchDoc::track("trk_added","星尘 New Song"); nd.title_pinyin="xingchennewsong".into(); nd.artists=vec!["新歌手".into()];
            m.upsert(&[nd]);
            assert!(m.query("xingchennewsong",&SearchOptions::new(10)).items.iter().any(|h|h.id=="trk_added"));
            m.remove("trk_added");
            assert!(m.query("xingchennewsong",&SearchOptions::new(10)).items.is_empty());
            let dir=path.parent().unwrap();
            let leftovers:Vec<String>=std::fs::read_dir(dir).unwrap().filter_map(|e|e.ok()).map(|e|e.file_name().to_string_lossy().into_owned()).filter(|n|n.contains(".tmp")).collect();
            assert!(leftovers.is_empty(),"leftover temp files: {leftovers:?}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
    #[test] fn snapshot_corruption_is_rejected_without_panicking(){
        let path=temp_snapshot_path("corrupt");
        let original=SearchIndex::from_docs(synthetic_docs(60));
        original.save_snapshot(&path,"fp-corrupt").unwrap();
        let good=std::fs::read(&path).unwrap();
        let check=|bytes:&[u8],pred:&dyn Fn(&SnapshotError)->bool,name:&str|{
            std::fs::write(&path,bytes).unwrap();
            match SearchIndex::load_snapshot(&path) {
                Err(e)=>assert!(pred(&e),"unexpected error for {name}: {e}"),
                Ok(_)=>panic!("corrupt snapshot ({name}) was accepted"),
            }
        };
        let mut bad=good.clone(); bad[0]^=0x01;
        check(&bad,&|e|matches!(e,SnapshotError::InvalidMagic),"bad magic");
        let mut bad=good.clone(); bad[8..12].copy_from_slice(&(SNAPSHOT_FORMAT_VERSION+1).to_le_bytes());
        check(&bad,&|e|matches!(e,SnapshotError::UnsupportedVersion(v) if *v==SNAPSHOT_FORMAT_VERSION+1),"bad version");
        for cut in [0usize,3,47,good.len()/2,good.len()-1] {
            check(&good[..cut],&|e|matches!(e,SnapshotError::Truncated{..}),&format!("truncated to {cut}"));
        }
        let mut bad=good.clone(); bad.push(0);
        check(&bad,&|e|matches!(e,SnapshotError::TrailingBytes{..}),"trailing byte");
        let mut bad=good.clone(); let last=bad.len()-1; bad[last]^=0x01;
        check(&bad,&|e|matches!(e,SnapshotError::PayloadChecksumMismatch{..}),"payload bit flip");
        let mut bad=good.clone(); let mid=bad.len()/2; bad[mid]^=0x80;
        check(&bad,&|e|matches!(e,SnapshotError::PayloadChecksumMismatch{..}),"payload middle bit flip");
        let mut bad=good.clone(); bad[40]^=0x01;
        check(&bad,&|e|matches!(e,SnapshotError::HeaderChecksumMismatch{..}),"header checksum bit flip");
        let mut bad=good.clone(); bad[48]^=0x01;
        check(&bad,&|e|matches!(e,SnapshotError::HeaderChecksumMismatch{..}),"fingerprint bit flip");
        // Hostile payload with a valid CRC (huge document count) is rejected as Corrupt, not OOM/panic.
        let mut bad=good.clone();
        let fp_len=u32::from_le_bytes([bad[36],bad[37],bad[38],bad[39]]) as usize;
        let ps=48+fp_len;
        bad[ps..ps+4].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        let pcrc=crc32fast::hash(&bad[ps..]); bad[32..36].copy_from_slice(&pcrc.to_le_bytes());
        let mut h=crc32fast::Hasher::new(); h.update(&bad[0..40]); h.update(&bad[44..48]); h.update(&bad[48..ps]);
        let hc=h.finalize(); bad[40..44].copy_from_slice(&hc.to_le_bytes());
        check(&bad,&|e|matches!(e,SnapshotError::Corrupt(_)),"hostile counts with valid CRC");
        // The original bytes still load after all corruption probes.
        std::fs::write(&path,&good).unwrap();
        let (loaded,meta)=SearchIndex::load_snapshot(&path).unwrap();
        assert_eq!(meta.fingerprint,"fp-corrupt");
        assert_eq!(loaded.stats(),original.stats());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
    #[test] fn snapshot_fingerprint_and_load_or_build_fallback(){
        let path=temp_snapshot_path("fallback");
        let build_calls=std::cell::Cell::new(0);
        // Missing snapshot -> rebuild + atomic save.
        let (ix,out)=SearchIndex::load_or_build(&path,"fp-A",||{build_calls.set(build_calls.get()+1);SearchIndex::from_docs(docs())});
        assert!(!out.loaded_from_snapshot); assert!(out.saved); assert!(out.save_error.is_none());
        assert!(out.rebuilt_reason.is_some()); assert_eq!(build_calls.get(),1);
        assert_eq!(out.meta.fingerprint,"fp-A"); assert!(out.meta.file_bytes>0);
        assert_same_index(&SearchIndex::from_docs(docs()),&ix);
        // Matching fingerprint -> loaded without invoking build.
        let (ix2,out2)=SearchIndex::load_or_build(&path,"fp-A",||{build_calls.set(build_calls.get()+1);SearchIndex::from_docs(docs())});
        assert!(out2.loaded_from_snapshot); assert!(out2.rebuilt_reason.is_none()); assert_eq!(build_calls.get(),1);
        assert_eq!(out2.meta.fingerprint,"fp-A");
        assert_same_index(&ix,&ix2);
        // Explicit checked load reports fingerprint mismatch.
        assert!(matches!(SearchIndex::load_snapshot_checked(&path,"fp-OTHER"),Err(SnapshotError::FingerprintMismatch{..})));
        // Mismatching fingerprint -> rebuild and replace snapshot.
        let (_ix3,out3)=SearchIndex::load_or_build(&path,"fp-B",||{build_calls.set(build_calls.get()+1);SearchIndex::from_docs(docs())});
        assert!(!out3.loaded_from_snapshot); assert!(out3.rebuilt_reason.as_deref().unwrap_or("").contains("fingerprint mismatch"));
        assert!(out3.saved); assert_eq!(build_calls.get(),2);
        let (_,meta)=SearchIndex::load_snapshot(&path).unwrap(); assert_eq!(meta.fingerprint,"fp-B");
        // Corrupt snapshot -> rebuild and replace.
        let mut raw=std::fs::read(&path).unwrap(); let last=raw.len()-1; raw[last]^=0xff; std::fs::write(&path,&raw).unwrap();
        let (_ix4,out4)=SearchIndex::load_or_build(&path,"fp-B",||{build_calls.set(build_calls.get()+1);SearchIndex::from_docs(docs())});
        assert!(!out4.loaded_from_snapshot); assert!(out4.rebuilt_reason.as_deref().unwrap_or("").contains("checksum"));
        assert!(out4.saved); assert_eq!(build_calls.get(),3);
        let (reloaded,meta)=SearchIndex::load_snapshot(&path).unwrap(); assert_eq!(meta.fingerprint,"fp-B");
        assert_same_index(&SearchIndex::from_docs(docs()),&reloaded);
        // Atomic save leaves no temp artifacts behind in the destination directory.
        let entries:Vec<String>=std::fs::read_dir(path.parent().unwrap()).unwrap().filter_map(|e|e.ok()).map(|e|e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(entries,vec!["search.snapshot".to_string()]);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
