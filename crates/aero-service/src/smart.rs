//! Smart library: duplicates, file relocation, multi-disc grouping, rule-based
//! playlists, database-only tag edits with undo, and playlist interchange.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use aero_core::*;
use aero_store::{EditableTags, SmartPlaylist};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{abs_string, map_store, Inner, Params};

fn norm_key(s: &str) -> String { s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect() }
fn file_sha256(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?; let mut hasher = Sha256::new(); let mut buf = vec![0u8; 256 * 1024];
    loop { let n = f.read(&mut buf).ok()?; if n == 0 { break; } hasher.update(&buf[..n]); }
    Some(hex::encode(hasher.finalize()))
}
fn quality_score(t: &Track, max_duration: u64) -> (f64, Vec<String>) {
    let mut score = 0.0f64; let mut reasons = Vec::new();
    if t.availability == Availability::Available { score += 100.0; reasons.push("可用文件".into()); }
    let fmt = t.format.to_lowercase();
    if matches!(fmt.as_str(), "flac" | "wav" | "alac") { score += 35.0; reasons.push(format!("无损格式 {}", fmt.to_uppercase())); }
    else if let Some(b)=t.bitrate_kbps { score += (b as f64 / 32.0).min(12.0); reasons.push(format!("码率 {b} kbps")); }
    if let Some(sr) = t.sample_rate_hz { score += (sr as f64 / 48000.0).min(2.0) * 2.5; if sr >= 48000 { reasons.push(format!("采样率 {} Hz", sr)); } }
    if max_duration > 0 { let ratio = t.duration_ms as f64 / max_duration as f64; score += ratio.min(1.0) * 5.0; if t.duration_ms + 250 >= max_duration { reasons.push("时长完整".into()); } }
    score += (t.file_size as f64).ln_1p() / 100.0;
    if t.favorite { score += 3.0; reasons.push("已收藏".into()); }
    (score, reasons)
}
impl Inner {
    pub(crate) fn invalidate_library_caches(&mut self) { self.dup_cache = None; }
    pub(crate) fn h_find_duplicates(&mut self, p: &Params<'_>) -> Result<Value, ApiError> {
        let refresh = p.opt_bool("refresh")?.unwrap_or(false);
        if !refresh { if let Some((rev, val)) = &self.dup_cache { if *rev == self.library_revision { return Ok(val.clone()); } } }
        let started = Instant::now(); let tracks = self.store.all_tracks().map_err(|e| map_store(e, "all tracks"))?;
        let mut groups: Vec<Value> = Vec::new(); let mut handled: HashSet<TrackId> = HashSet::new();
        let mut by_hash: HashMap<String, Vec<&Track>> = HashMap::new();
        for t in &tracks { if t.availability == Availability::Available { if let Some(h) = file_sha256(Path::new(&t.file_path)) { by_hash.entry(h).or_default().push(t); } } }
        let mut hash_groups: Vec<(String, Vec<&Track>)> = by_hash.into_iter().filter(|(_,v)| v.len()>1).collect(); hash_groups.sort_by(|a,b| a.1[0].id.0.cmp(&b.1[0].id.0));
        for (hash, list) in hash_groups {
            let maxd = list.iter().map(|t|t.duration_ms).max().unwrap_or(0);
            let mut items: Vec<(f64, &Track, Vec<String>)> = list.iter().map(|t| { let(s,mut r)=quality_score(t,maxd); r.push(format!("SHA-256 前16位 {}", &hash[..hash.len().min(16)])); (s,*t,r) }).collect();
            items.sort_by(|a,b| b.0.total_cmp(&a.0).then_with(|| a.1.id.0.cmp(&b.1.id.0))); let rec=items[0].1.id.clone(); for (_,t,_) in &items { handled.insert(t.id.clone()); }
            let arr:Vec<Value>=items.iter().map(|(s,t,r)| json!({"track":*t,"score":s,"reasons":r})).collect();
            groups.push(json!({"id":format!("dup_{}",groups.len()),"reason":"exact_content","similarity":1.0,"recommendedTrackId":rec,"items":arr}));
        }
        let mut buckets: HashMap<(String,String),Vec<&Track>> = HashMap::new();
        for t in &tracks { if handled.contains(&t.id) { continue; } let title=norm_key(&t.title); if title.is_empty(){continue;} let artist=t.artists.first().map(|a|norm_key(&a.name)).unwrap_or_default(); buckets.entry((title,artist)).or_default().push(t); }
        let mut keys:Vec<_>=buckets.keys().cloned().collect(); keys.sort();
        for key in keys {
            let list=&buckets[&key]; if list.len()<2 {continue;} let mut sorted=list.clone(); sorted.sort_by_key(|t|t.duration_ms); let mut start=0usize;
            while start<sorted.len() {
                let mut end=start+1; while end<sorted.len() && sorted[end].duration_ms.saturating_sub(sorted[end-1].duration_ms)<=3000 { end+=1; }
                if end-start>=2 {
                    let comp=&sorted[start..end]; let maxd=comp.iter().map(|t|t.duration_ms).max().unwrap_or(1).max(1);
                    let mut items:Vec<(f64,&Track,Vec<String>)>=comp.iter().map(|t| { let(s,mut r)=quality_score(t,maxd); r.push(format!("规范化同名《{}》且主歌手一致",t.title)); r.push(format!("时长差 {} ms",maxd.saturating_sub(t.duration_ms))); (s,*t,r) }).collect();
                    items.sort_by(|a,b| b.0.total_cmp(&a.0).then_with(|| a.1.id.0.cmp(&b.1.id.0))); let rec=items[0].1.id.clone();
                    let sim=1.0-(comp.iter().map(|t|maxd.saturating_sub(t.duration_ms)).sum::<u64>() as f64/(comp.len() as f64*maxd as f64));
                    let arr:Vec<Value>=items.iter().map(|(s,t,r)| json!({"track":*t,"score":s,"reasons":r})).collect();
                    groups.push(json!({"id":format!("dup_{}",groups.len()),"reason":"same_recording","similarity":sim.clamp(0.0,1.0),"recommendedTrackId":rec,"items":arr}));
                }
                start=end;
            }
        }
        let val=json!({"groups":groups,"scannedTracks":tracks.len() as u32,"tookMs":started.elapsed().as_millis() as u64});
        self.dup_cache=Some((self.library_revision,val.clone())); Ok(val)
    }

    // --------------------------------------------------------------- relocation
    pub(crate) fn h_find_moved_files(&mut self, p: &Params<'_>) -> Result<Value, ApiError> {
        let roots = p.opt_str_vec("searchRoots")?; let ids = p.opt_str_vec("trackIds")?; let mut targets: Vec<Track> = Vec::new();
        if let Some(ids) = ids {
            for raw in ids { let id=TrackId::from_raw(raw); if let Some(t)=self.store.get_track(&id).map_err(|e|map_store(e,"get track"))?{targets.push(t);} else {return Err(ApiError::not_found(format!("track {id} not found")));} }
        } else { targets=self.store.all_tracks().map_err(|e|map_store(e,"all tracks"))?.into_iter().filter(|t|t.availability!=Availability::Available).collect(); }
        let mut files:Vec<(String,u64)>=Vec::new(); let mut scanned=0u32;
        if let Some(roots)=roots {
            if roots.is_empty(){return Err(ApiError::invalid_params("`searchRoots` must not be empty"));}
            for raw in roots {
                let abs=abs_string(raw.trim()); let root=Path::new(&abs);
                if !root.is_dir(){return Err(ApiError::invalid_params(format!("search root is not an existing directory: {abs}")));}
                for e in walkdir::WalkDir::new(root).follow_links(false).into_iter().filter_map(|e|e.ok()) {
                    if e.file_type().is_file() { if let Some(ext)=e.path().extension().and_then(|s|s.to_str()) { if ["mp3","flac","m4a","aac","ogg","wav","opus"].contains(&ext.to_ascii_lowercase().as_str()) { scanned+=1; let size=e.metadata().map(|m|m.len()).unwrap_or(0); files.push((aero_store::normalize_path(&e.path().to_string_lossy()),size)); } } }
                }
            }
        }
        let mut candidates=Vec::new(); let mut unmatched=Vec::new();
        for t in targets {
            let old_norm=aero_store::normalize_path(&t.file_path); let original=Path::new(&t.file_path);
            if original.is_file() { candidates.push(json!({"trackId":t.id,"oldPath":t.file_path,"newPath":t.file_path,"confidence":1.0,"reasons":["原路径已可访问"],"fileSize":original.metadata().map(|m|m.len()).unwrap_or(0),"availability":t.availability})); continue; }
            let old_name=old_norm.rsplit(['/','\\']).next().unwrap_or("").to_lowercase(); let title_key=norm_key(&t.title); let mut best:Option<(f64,String,u64,Vec<String>)>=None;
            for (cand,size) in &files {
                let name=cand.rsplit(['/','\\']).next().unwrap_or("").to_lowercase(); let mut score: f64=0.0; let mut reasons=Vec::new();
                if name==old_name { score+=55.0; reasons.push("文件名完全相同".into()); }
                else { let stem=name.rsplit_once('.').map(|x|x.0).unwrap_or(&name); let old_stem=old_name.rsplit_once('.').map(|x|x.0).unwrap_or(&old_name); if stem==old_stem {score+=40.0;reasons.push("文件名相同（扩展名不同）".into());} else if !title_key.is_empty() && norm_key(stem)==title_key {score+=25.0;reasons.push("文件名匹配曲目标题".into());} }
                if t.file_size>0 && *size==t.file_size { score+=25.0; reasons.push("文件大小完全一致".into()); }
                if score>=50.0 { let conf=(score/100.0).clamp(0.0,1.0); if best.as_ref().map(|(b,_,_,_)|conf>*b).unwrap_or(true) { best=Some((conf,cand.clone(),*size,reasons)); } }
            }
            if let Some((conf,new_path,size,reasons))=best { candidates.push(json!({"trackId":t.id,"oldPath":t.file_path,"newPath":new_path,"confidence":conf,"reasons":reasons,"fileSize":size,"availability":t.availability})); } else { unmatched.push(t.id.0); }
        }
        Ok(json!({"candidates":candidates,"unmatched":unmatched,"scannedFiles":scanned}))
    }
    pub(crate) fn h_apply_relocations(&mut self, p:&Params<'_>, now:i64)->Result<Value,ApiError>{
        let raw=p.raw("items").and_then(|v|v.as_array()).ok_or_else(||ApiError::invalid_params("`items` must be an array"))?; if raw.len()>10_000 {return Err(ApiError::invalid_params("too many relocation items"));}
        let mut relocated_ids=Vec::new(); let mut skipped=Vec::new();
        for item in raw {
            let Some(tid_raw)=item.get("trackId").and_then(|v|v.as_str()) else {skipped.push(json!({"trackId":null,"reason":"missing trackId"}));continue;};
            let Some(path_raw)=item.get("toPath").and_then(|v|v.as_str()) else {skipped.push(json!({"trackId":tid_raw,"reason":"missing toPath"}));continue;};
            let tid=TrackId::from_raw(tid_raw); let abs=abs_string(path_raw.trim()); let pb=Path::new(&abs);
            if !pb.is_file(){skipped.push(json!({"trackId":tid_raw,"reason":"target file does not exist"}));continue;}
            let Some(parent)=pb.parent() else {skipped.push(json!({"trackId":tid_raw,"reason":"target has no parent folder"}));continue;};
            let parent_str=parent.to_string_lossy().to_string(); let folder=match self.store.upsert_root(&parent_str,now){Ok(f)=>f,Err(e)=>{skipped.push(json!({"trackId":tid_raw,"reason":e.to_string()}));continue;}};
            let mtime=pb.metadata().ok().and_then(|m|m.modified().ok()).and_then(|t|t.duration_since(UNIX_EPOCH).ok()).map(|d|d.as_nanos() as i64).unwrap_or(0);
            match self.store.relocate_track(&tid,&abs,&folder.id,now,mtime){Ok(())=>relocated_ids.push(tid_raw.to_string()),Err(e)=>skipped.push(json!({"trackId":tid_raw,"reason":e.to_string()}))}
        }
        let n=relocated_ids.len() as u32; if n>0 { self.invalidate_library_caches(); self.rebuild_search_index(); self.commit_library(now); }
        Ok(json!({"relocated":n,"relocatedIds":relocated_ids,"skipped":skipped}))
    }
    pub(crate) fn h_library_get_discs(&mut self,p:&Params<'_>)->Result<Value,ApiError>{
        let id=AlbumId::from_raw(p.str("albumId")?); if self.store.get_album(&id).map_err(|e|map_store(e,"get album"))?.is_none(){return Err(ApiError::not_found(format!("album {id} not found")));}
        let tracks=self.store.list_album_tracks(&id).map_err(|e|map_store(e,"album tracks"))?; let mut discs:BTreeMap<u32,Vec<Track>>=BTreeMap::new(); for t in tracks {discs.entry(t.disc_no.unwrap_or(1)).or_default().push(t);}
        let arr:Vec<Value>=discs.into_iter().map(|(no,tracks)|json!({"discNo":no,"name":format!("第 {no} 碟"),"tracks":tracks})).collect(); Ok(json!({"albumId":id,"discs":arr}))
    }
}

// --------------------------------------------------------------- smart rules
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub(crate) struct SmartRules {
    #[serde(rename="match", default="default_all")] pub mode: String,
    #[serde(default)] pub groups: Vec<SmartRules>, #[serde(default)] pub conditions: Vec<SmartCondition>,
    #[serde(default)] pub sort: Option<SortField>, #[serde(default)] pub order: Option<SortOrder>, #[serde(default)] pub limit: Option<u32>,
}
fn default_all()->String{"all".into()}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub(crate) struct SmartCondition { pub field: String, pub op: String, #[serde(default)] pub value: Option<Value> }

const STR_FIELDS:&[&str]=&["title","artist","album","albumArtist","genre","folder","format","path"];
const NUM_FIELDS:&[&str]=&["playCount","playedMs","durationMs","year","dateAddedMs","lastPlayedAtMs","sampleRateHz","bitrateKbps"];
const BOOL_FIELDS:&[&str]=&["favorite","available","lyrics"];
const OPS:&[&str]=&["contains","notContains","equals","notEquals","startsWith","endsWith","gt","gte","lt","lte","in","notIn","isTrue","isFalse","between"];

pub(crate) fn parse_rules(v:&Value)->Result<SmartRules,ApiError>{ let r:SmartRules=serde_json::from_value(v.clone()).map_err(|e|ApiError::invalid_params(format!("invalid smart rules: {e}")))?; validate_rules(&r)?; Ok(r) }
fn validate_rules(r:&SmartRules)->Result<(),ApiError>{
    if !matches!(r.mode.as_str(),"all"|"any"){return Err(ApiError::invalid_params("rules.match must be all|any"));}
    if let Some(l)=r.limit{if !(1..=1000).contains(&l){return Err(ApiError::invalid_params("rules.limit must be 1..=1000"));}}
    for c in &r.conditions{validate_condition(c)?;} for g in &r.groups{validate_rules(g)?;}
    if r.conditions.len()+r.groups.len()>200{return Err(ApiError::invalid_params("too many rules (max 200)"));} Ok(())
}
fn validate_condition(c:&SmartCondition)->Result<(),ApiError>{
    if !OPS.contains(&c.op.as_str()){return Err(ApiError::invalid_params(format!("unknown smart rule operator `{}`",c.op)));}
    let strf=STR_FIELDS.contains(&c.field.as_str()); let numf=NUM_FIELDS.contains(&c.field.as_str()); let boolf=BOOL_FIELDS.contains(&c.field.as_str());
    if !strf&&!numf&&!boolf{return Err(ApiError::invalid_params(format!("unknown smart rule field `{}`",c.field)));}
    let bad=||ApiError::invalid_params(format!("value has wrong type for {} {}",&c.field,c.op));
    match c.op.as_str(){
        "isTrue"|"isFalse"=>{if !boolf{return Err(bad());}},
        "contains"|"notContains"|"startsWith"|"endsWith"=>{if !strf||!c.value.as_ref().map(|v|v.is_string()).unwrap_or(false){return Err(bad());}},
        "gt"|"gte"|"lt"|"lte"=>{if !numf||!c.value.as_ref().map(|v|v.as_f64().is_some()).unwrap_or(false){return Err(bad());}},
        "between"=>{if !numf||!c.value.as_ref().and_then(|v|v.as_array()).map(|a|a.len()==2&&a.iter().all(|x|x.as_f64().is_some())).unwrap_or(false){return Err(bad());}},
        "in"|"notIn"=>{if !c.value.as_ref().and_then(|v|v.as_array()).map(|a|!a.is_empty()&&a.iter().all(|x|if numf{x.as_f64().is_some()}else if boolf{x.is_boolean()}else{x.is_string()})).unwrap_or(false){return Err(bad());}},
        "equals"|"notEquals"=>{if !c.value.as_ref().map(|v|if numf{v.as_f64().is_some()}else if boolf{v.is_boolean()}else{v.is_string()}).unwrap_or(false){return Err(bad());}},
        _=>{}
    } Ok(())
}
impl SmartRules { fn matches(&self,t:&Track,lyrics:Option<&Lyrics>)->bool{ let vals:Vec<bool>=self.conditions.iter().map(|c|eval_cond(c,t,lyrics)).chain(self.groups.iter().map(|g|g.matches(t,lyrics))).collect(); if vals.is_empty(){return true;} if self.mode=="any"{vals.into_iter().any(|b|b)}else{vals.into_iter().all(|b|b)} } }
fn bool_field(t:&Track,f:&str)->Option<bool>{match f{"favorite"=>Some(t.favorite),"available"=>Some(t.availability==Availability::Available),"lyrics"=>Some(t.lyrics_available),_=>None}}
fn num_field(t:&Track,f:&str)->Option<f64>{match f{"playCount"=>Some(t.play_count as f64),"playedMs"=>Some(t.played_ms as f64),"durationMs"=>Some(t.duration_ms as f64),"year"=>t.year.map(|v|v as f64),"dateAddedMs"=>Some(t.date_added_ms as f64),"lastPlayedAtMs"=>t.last_played_at_ms.map(|v|v as f64),"sampleRateHz"=>t.sample_rate_hz.map(|v|v as f64),"bitrateKbps"=>t.bitrate_kbps.map(|v|v as f64),_=>None}}
fn str_field(t:&Track,f:&str,lyrics:Option<&Lyrics>)->String{match f{"title"=>t.title.clone(),"artist"=>t.artists.iter().map(|a|a.name.as_str()).collect::<Vec<_>>().join(" / "),"album"=>t.album.as_ref().map(|a|a.name.clone()).unwrap_or_default(),"albumArtist"=>t.album_artist.clone().unwrap_or_default(),"genre"=>t.genres.iter().map(|g|g.name.as_str()).collect::<Vec<_>>().join(" / "),"folder"=>Path::new(&t.file_path).parent().map(|p|p.to_string_lossy().to_string()).unwrap_or_default(),"format"=>t.format.clone(),"path"=>t.file_path.clone(),"lyrics"=>lyrics.map(|l|l.lines.iter().map(|x|x.text.as_str()).collect::<Vec<_>>().join("\n")).unwrap_or_default(),_=>String::new()}}
fn eval_cond(c:&SmartCondition,t:&Track,lyrics:Option<&Lyrics>)->bool{
    let v=c.value.as_ref();
    match c.op.as_str(){
        "isTrue"=>bool_field(t,&c.field)==Some(true),"isFalse"=>bool_field(t,&c.field)==Some(false),
        "contains"|"notContains"|"startsWith"|"endsWith"=>{let hay=str_field(t,&c.field,lyrics).to_lowercase();let needle=v.and_then(|x|x.as_str()).unwrap_or("").to_lowercase();match c.op.as_str(){"contains"=>hay.contains(&needle),"notContains"=>!hay.contains(&needle),"startsWith"=>hay.starts_with(&needle),_=>hay.ends_with(&needle)}},
        "equals"|"notEquals"=>{let eq=if BOOL_FIELDS.contains(&c.field.as_str()){bool_field(t,&c.field)==v.and_then(|x|x.as_bool())}else if NUM_FIELDS.contains(&c.field.as_str()){match(num_field(t,&c.field),v.and_then(|x|x.as_f64())){(Some(a),Some(b))=>(a-b).abs()<1e-9,_=>false}}else{str_field(t,&c.field,lyrics).to_lowercase()==v.and_then(|x|x.as_str()).unwrap_or("").to_lowercase()};if c.op=="equals"{eq}else{!eq}},
        "in"|"notIn"=>{let found=if BOOL_FIELDS.contains(&c.field.as_str()){let val=bool_field(t,&c.field);v.and_then(|x|x.as_array()).map(|a|a.iter().filter_map(|x|x.as_bool()).any(|b|Some(b)==val)).unwrap_or(false)}else if NUM_FIELDS.contains(&c.field.as_str()){match num_field(t,&c.field){Some(n)=>v.and_then(|x|x.as_array()).map(|a|a.iter().filter_map(|x|x.as_f64()).any(|b|(b-n).abs()<1e-9)).unwrap_or(false),None=>false}}else{let s=str_field(t,&c.field,lyrics).to_lowercase();v.and_then(|x|x.as_array()).map(|a|a.iter().filter_map(|x|x.as_str()).any(|b|b.to_lowercase()==s)).unwrap_or(false)};if c.op=="in"{found}else{!found}},
        _=>{let Some(n)=num_field(t,&c.field)else{return false};match c.op.as_str(){"gt"=>n>v.and_then(|x|x.as_f64()).unwrap_or(f64::INFINITY),"gte"=>n>=v.and_then(|x|x.as_f64()).unwrap_or(f64::INFINITY),"lt"=>n<v.and_then(|x|x.as_f64()).unwrap_or(f64::NEG_INFINITY),"lte"=>n<=v.and_then(|x|x.as_f64()).unwrap_or(f64::NEG_INFINITY),"between"=>{if let Some(a)=v.and_then(|x|x.as_array()){if a.len()!=2{return false}let lo=a[0].as_f64().unwrap_or(f64::INFINITY);let hi=a[1].as_f64().unwrap_or(f64::NEG_INFINITY);n>=lo&&n<=hi}else{false}},_=>false}},
    }
}
pub(crate) fn sort_tracks(items:&mut [Track],sort:SortField,order:SortOrder){
    items.sort_by(|a,b|{let o=match sort{SortField::Title=>a.title.to_lowercase().cmp(&b.title.to_lowercase()),SortField::Artist=>a.artists.first().map(|x|x.name.to_lowercase()).cmp(&b.artists.first().map(|x|x.name.to_lowercase())),SortField::Album=>a.album.as_ref().map(|x|x.name.to_lowercase()).cmp(&b.album.as_ref().map(|x|x.name.to_lowercase())),SortField::DateAdded=>a.date_added_ms.cmp(&b.date_added_ms),SortField::PlayCount=>a.play_count.cmp(&b.play_count),SortField::LastPlayed=>a.last_played_at_ms.cmp(&b.last_played_at_ms),SortField::Duration=>a.duration_ms.cmp(&b.duration_ms)};let o=if order==SortOrder::Desc{o.reverse()}else{o};o.then_with(||a.id.0.cmp(&b.id.0))});
}
impl Inner {
    pub(crate) fn evaluate_rules(&self, rules:&SmartRules, explicit_limit:Option<u32>)->Result<(Vec<Track>,u32,bool),ApiError>{
        let tracks=self.store.all_tracks().map_err(|e|map_store(e,"all tracks"))?; let need_lyrics=rules_needs_lyrics(rules); let mut matched:Vec<Track>=Vec::new(); let mut total=0u32;
        for t in tracks { let lyr=if need_lyrics{self.store.get_lyrics(&t.id).ok().flatten()}else{None}; if rules.matches(&t,lyr.as_ref()){total+=1;matched.push(t);} }
        let limit=explicit_limit.or(rules.limit); sort_tracks(&mut matched,rules.sort.unwrap_or(SortField::Title),rules.order.unwrap_or(SortOrder::Asc)); let limited=limit.map(|l|total>l).unwrap_or(false); if let Some(l)=limit{matched.truncate(l as usize);} Ok((matched,total,limited))
    }
}
fn rules_needs_lyrics(r:&SmartRules)->bool{r.conditions.iter().any(|c|c.field=="lyrics")||r.groups.iter().any(rules_needs_lyrics)}
fn validate_smart_name(raw:&str)->Result<String,ApiError>{let n=raw.trim();if n.is_empty()||n.chars().count()>120{return Err(ApiError::invalid_params("smart playlist name must be 1..=120 characters"));}Ok(n.to_string())}
fn smart_json(p:&SmartPlaylist)->Value{json!({"id":p.id,"name":p.name,"description":p.description,"rules":p.rules,"createdAtMs":p.created_at_ms,"updatedAtMs":p.updated_at_ms})}
impl Inner {
    pub(crate) fn h_smart_list(&mut self)->Result<Value,ApiError>{let items=self.store.list_smart_playlists().map_err(|e|map_store(e,"smart playlists"))?;Ok(json!({"items":items.iter().map(smart_json).collect::<Vec<_>>()}))}
    pub(crate) fn h_smart_create(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        let name=validate_smart_name(&p.str("name")?)?; let desc=p.opt_str("description")?.unwrap_or_default(); if desc.chars().count()>1000{return Err(ApiError::invalid_params("description too long"));}
        let raw=p.raw("rules").ok_or_else(||ApiError::invalid_params("missing required parameter `rules`"))?; let rules=parse_rules(raw)?; let canonical=serde_json::to_value(&rules).map_err(crate::json_err)?;
        let pl=self.store.create_smart_playlist(&name,&desc,&canonical,now).map_err(|e|map_store(e,"create smart playlist"))?; Ok(smart_json(&pl))
    }
    pub(crate) fn h_smart_update(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        let id=p.str("smartPlaylistId")?; let name=match p.opt_str("name")?{Some(n)=>Some(validate_smart_name(&n)?),None=>None}; let desc=p.opt_str("description")?; if let Some(d)=&desc{if d.chars().count()>1000{return Err(ApiError::invalid_params("description too long"));}}
        let rules=match p.raw("rules"){Some(v)=>Some(serde_json::to_value(parse_rules(v)?).map_err(crate::json_err)?),None=>None};
        let pl=self.store.update_smart_playlist(&id,name.as_deref(),desc.as_deref(),rules.as_ref(),now).map_err(|e|map_store(e,"update smart playlist"))?; Ok(smart_json(&pl))
    }
    pub(crate) fn h_smart_delete(&mut self,p:&Params<'_>)->Result<Value,ApiError>{let id=p.str("smartPlaylistId")?;if !self.store.delete_smart_playlist(&id).map_err(|e|map_store(e,"delete smart playlist"))?{return Err(ApiError::not_found(format!("smart playlist {id} not found")));}Ok(json!({"deleted":true}))}
    pub(crate) fn h_smart_evaluate(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        let id=p.opt_str("smartPlaylistId")?; let has_rules=p.raw("rules").is_some(); if id.is_none()&&!has_rules{return Err(ApiError::invalid_params("provide `smartPlaylistId` or `rules`"));}
        let raw_rules=if has_rules{p.raw("rules").cloned().unwrap()}else{let idv=id.as_deref().unwrap();let list=self.store.list_smart_playlists().map_err(|e|map_store(e,"smart playlists"))?;list.into_iter().find(|s|s.id==idv).ok_or_else(||ApiError::not_found(format!("smart playlist {idv} not found")))?.rules};
        let rules=parse_rules(&raw_rules)?; let limit=match p.opt_u32("limit")?{Some(l)=>{if !(1..=1000).contains(&l){return Err(ApiError::invalid_params("`limit` must be within 1..=1000"));}Some(l)},None=>None};
        let (items,total,limited)=self.evaluate_rules(&rules,limit)?; Ok(json!({"rules":serde_json::to_value(&rules).map_err(crate::json_err)?,"items":items,"total":total,"limited":limited,"evaluatedAtMs":now}))
    }
}

// ---------------------------------------------------------------- tag edits
#[derive(Clone)]
pub(crate) struct PendingTagEdit { pub items:Vec<TagEditItem>, pub expires_at_ms:i64, pub summary:String }
#[derive(Clone)]
pub(crate) struct TagEditItem { pub track_id:TrackId, pub before:EditableTags, pub after:EditableTags, pub changed_fields:Vec<String> }
fn snapshot(t:&Track)->EditableTags{EditableTags{title:t.title.clone(),artists:t.artists.iter().map(|a|a.name.clone()).collect(),album:t.album.as_ref().map(|a|a.name.clone()),album_artist:t.album_artist.clone(),genres:t.genres.iter().map(|g|g.name.clone()).collect(),year:t.year,track_no:t.track_no,disc_no:t.disc_no}}
fn edit_item_json(i:&TagEditItem)->Value{json!({"trackId":i.track_id,"before":i.before,"after":i.after,"changedFields":i.changed_fields})}
fn parse_changes(raw:&Value)->Result<Vec<(String,Value)>,ApiError>{
    let obj=raw.as_object().ok_or_else(||ApiError::invalid_params("`changes` must be an object"))?; if obj.is_empty(){return Err(ApiError::invalid_params("`changes` must contain at least one field"));}
    let allowed=["title","artists","album","albumArtist","genres","year","trackNo","discNo"]; let mut out=Vec::new(); for (k,v) in obj{if !allowed.contains(&k.as_str()){return Err(ApiError::invalid_params(format!("unknown tag change field `{k}`")));} out.push((k.clone(),v.clone()));} Ok(out)
}
fn apply_changes(before:&EditableTags,changes:&[(String,Value)])->Result<EditableTags,ApiError>{
    let mut a=before.clone();
    for (k,v) in changes{match k.as_str(){
        "title"=>{let s=v.as_str().ok_or_else(||ApiError::invalid_params("`title` must be a string"))?.trim();if s.is_empty(){return Err(ApiError::invalid_params("`title` must not be empty"));}if s.chars().count()>500{return Err(ApiError::invalid_params("`title` too long"));}a.title=s.into();},
        "artists"=>{let arr=v.as_array().ok_or_else(||ApiError::invalid_params("`artists` must be an array of strings"))?;let mut names=Vec::new();for x in arr{let s=x.as_str().ok_or_else(||ApiError::invalid_params("`artists` entries must be strings"))?.trim();if s.is_empty(){return Err(ApiError::invalid_params("artist names must not be empty"));}if s.chars().count()>200{return Err(ApiError::invalid_params("artist name too long"));}names.push(s.to_string());}a.artists=names;},
        "album"=>a.album=opt_nullable_string(v,"album")?,"albumArtist"=>a.album_artist=opt_nullable_string(v,"albumArtist")?,
        "genres"=>{let arr=v.as_array().ok_or_else(||ApiError::invalid_params("`genres` must be an array of strings"))?;let mut names=Vec::new();for x in arr{let s=x.as_str().ok_or_else(||ApiError::invalid_params("`genres` entries must be strings"))?.trim();if s.is_empty(){return Err(ApiError::invalid_params("genre names must not be empty"));}if s.chars().count()>120{return Err(ApiError::invalid_params("genre name too long"));}names.push(s.to_string());}a.genres=names;},
        "year"=>a.year=opt_nullable_i32(v,"year",-9999,9999)?,"trackNo"=>a.track_no=opt_nullable_u32(v,"trackNo",1,9999)?,"discNo"=>a.disc_no=opt_nullable_u32(v,"discNo",1,999)?,_=>{}
    }} Ok(a)
}
fn opt_nullable_string(v:&Value,k:&str)->Result<Option<String>,ApiError>{if v.is_null(){return Ok(None);}let s=v.as_str().ok_or_else(||ApiError::invalid_params(format!("`{k}` must be a string or null")))?.trim();if s.is_empty(){Ok(None)}else if s.chars().count()>500{Err(ApiError::invalid_params(format!("`{k}` too long")))}else{Ok(Some(s.into()))}}
fn opt_nullable_i32(v:&Value,k:&str,lo:i64,hi:i64)->Result<Option<i32>,ApiError>{if v.is_null(){return Ok(None);}let n=v.as_i64().ok_or_else(||ApiError::invalid_params(format!("`{k}` must be an integer or null")))?;if n<lo||n>hi{return Err(ApiError::invalid_params(format!("`{k}` out of range")));}Ok(Some(n as i32))}
fn opt_nullable_u32(v:&Value,k:&str,lo:u32,hi:u32)->Result<Option<u32>,ApiError>{if v.is_null(){return Ok(None);}let n=v.as_u64().ok_or_else(||ApiError::invalid_params(format!("`{k}` must be a non-negative integer or null")))?;if n<lo as u64||n>hi as u64{return Err(ApiError::invalid_params(format!("`{k}` out of range")));}Ok(Some(n as u32))}
fn filter_matches(filter:&LibraryFilter,t:&Track)->bool{
    if !filter.include_unavailable&&t.availability!=Availability::Available{return false;} if filter.favorites_only&&!t.favorite{return false;}
    if let Some(a)=&filter.artist_id{if !t.artists.iter().any(|x|&x.id.0==a){return false;}} if let Some(a)=&filter.album_id{if t.album.as_ref().map(|x|&x.id.0)!=Some(a){return false;}} if let Some(g)=&filter.genre_id{if !t.genres.iter().any(|x|&x.id.0==g){return false;}} if let Some(f)=&filter.folder_id{if &t.folder_id.0!=f{return false;}} true
}
fn summary_for(changes:&[(String,Value)])->String{changes.iter().map(|(k,_)|k.as_str()).collect::<Vec<_>>().join(", ")}
fn snapshot_changed(a:&EditableTags,b:&EditableTags)->Vec<String>{let mut v=Vec::new();if a.title!=b.title{v.push("title".into());}if a.artists!=b.artists{v.push("artists".into());}if a.album!=b.album{v.push("album".into());}if a.album_artist!=b.album_artist{v.push("albumArtist".into());}if a.genres!=b.genres{v.push("genres".into());}if a.year!=b.year{v.push("year".into());}if a.track_no!=b.track_no{v.push("trackNo".into());}if a.disc_no!=b.disc_no{v.push("discNo".into());}v}
#[derive(Serialize,Deserialize)] #[serde(rename_all="camelCase")] struct UndoEntry { track_id:TrackId, snapshot:EditableTags }
impl Inner {
    pub(crate) fn h_tags_preview(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        let changes=parse_changes(p.raw("changes").ok_or_else(||ApiError::invalid_params("missing required parameter `changes`"))?)?; let ids=p.opt_str_vec("trackIds")?; let filter=p.parse_opt::<LibraryFilter>("filter")?; let rules=match p.raw("smartRules"){Some(v)=>Some(parse_rules(v)?),None=>None};
        if ids.is_none()&&filter.is_none()&&rules.is_none(){return Err(ApiError::invalid_params("provide a selector: trackIds, filter or smartRules"));} if let Some(ids)=&ids{if ids.is_empty(){return Err(ApiError::invalid_params("`trackIds` must not be empty"));}}
        let all=self.store.all_tracks().map_err(|e|map_store(e,"all tracks"))?; let id_set:Option<HashSet<TrackId>>=ids.as_ref().map(|v|v.iter().cloned().map(TrackId::from_raw).collect()); let need_lyrics=rules.as_ref().map(rules_needs_lyrics).unwrap_or(false); let mut items=Vec::new(); let mut unmodified=0u32;
        for t in all { if let Some(set)=&id_set{if !set.contains(&t.id){continue;}} if let Some(f)=&filter{if !filter_matches(f,&t){continue;}} if let Some(r)=&rules{let lyr=if need_lyrics{self.store.get_lyrics(&t.id).ok().flatten()}else{None};if !r.matches(&t,lyr.as_ref()){continue;}} let before=snapshot(&t); let after=apply_changes(&before,&changes)?; let changed=snapshot_changed(&before,&after); if changed.is_empty(){unmodified+=1;}else{items.push(TagEditItem{track_id:t.id,before,after,changed_fields:changed});} }
        let count=items.len(); let edit_id=format!("ted_{}",uuid::Uuid::new_v4().simple()); let expires=now+600_000; let summary=summary_for(&changes); self.pending_edits.retain(|_,v|v.expires_at_ms>now); self.pending_edits.insert(edit_id.clone(),PendingTagEdit{items:items.clone(),expires_at_ms:expires,summary});
        Ok(json!({"editId":edit_id,"count":count,"items":items.iter().map(edit_item_json).collect::<Vec<_>>(),"unmodified":unmodified,"expiresAtMs":expires}))
    }
    pub(crate) fn h_tags_apply(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        let id=p.str("editId")?; let now_actual=crate::now_ms(); let Some(pending)=self.pending_edits.get(&id).cloned() else{return Err(ApiError::not_found(format!("tag edit preview {id} not found or already applied")));};
        if pending.expires_at_ms<now_actual{self.pending_edits.remove(&id);return Err(ApiError::new(ErrorCode::Conflict,"tag edit preview has expired; create a new preview"));}
        if pending.items.is_empty(){self.pending_edits.remove(&id);return Ok(json!({"undoId":"","updated":0,"items":[]}));}
        let updates:Vec<(TrackId,EditableTags)>=pending.items.iter().map(|i|(i.track_id.clone(),i.after.clone())).collect(); let updated=self.store.apply_tag_snapshots(&updates).map_err(|e|map_store(e,"apply tag edits"))?; let undo_id=format!("tun_{}",uuid::Uuid::new_v4().simple());
        let before:Vec<UndoEntry>=pending.items.iter().map(|i|UndoEntry{track_id:i.track_id.clone(),snapshot:i.before.clone()}).collect(); let after:Vec<UndoEntry>=pending.items.iter().map(|i|UndoEntry{track_id:i.track_id.clone(),snapshot:i.after.clone()}).collect();
        let bj=serde_json::to_string(&before).map_err(crate::json_err)?; let aj=serde_json::to_string(&after).map_err(crate::json_err)?; self.store.record_tag_edit(&undo_id,&id,now_actual,updated,&pending.summary,&bj,&aj).map_err(|e|map_store(e,"record tag edit"))?;
        self.pending_edits.remove(&id); self.invalidate_library_caches(); self.rebuild_search_index(); self.commit_library(now); Ok(json!({"undoId":undo_id,"updated":updated,"items":pending.items.iter().map(edit_item_json).collect::<Vec<_>>()}))
    }
    pub(crate) fn h_tags_undo(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        let id=p.str("undoId")?; let entry=self.store.get_tag_edit(&id).map_err(|e|map_store(e,"tag edit log"))?.ok_or_else(||ApiError::not_found(format!("tag edit undo {id} not found")))?; if entry.undone_at_ms.is_some(){return Err(ApiError::new(ErrorCode::Conflict,"tag edit has already been undone"));}
        let entries:Vec<UndoEntry>=serde_json::from_str(&entry.before_json).map_err(|e|ApiError::internal(format!("undo log corrupt: {e}")))?; let updates:Vec<(TrackId,EditableTags)>=entries.into_iter().map(|e|(e.track_id,e.snapshot)).collect(); let restored=self.store.apply_tag_snapshots(&updates).map_err(|e|map_store(e,"undo tag edits"))?; self.store.mark_tag_edit_undone(&id,now).map_err(|e|map_store(e,"mark undo"))?;
        self.invalidate_library_caches(); self.rebuild_search_index(); self.commit_library(now); Ok(json!({"restored":restored,"undoId":id}))
    }
    pub(crate) fn h_tags_history(&mut self,p:&Params<'_>)->Result<Value,ApiError>{let limit=p.u32_or("limit",30)?.min(30);let list=self.store.list_tag_edits(limit).map_err(|e|map_store(e,"tag edit log"))?;let items:Vec<Value>=list.into_iter().map(|e|json!({"undoId":e.undo_id,"appliedAtMs":e.applied_at_ms,"undoneAtMs":e.undone_at_ms,"updated":e.updated,"summary":e.summary})).collect();Ok(json!({"items":items}))}
}

// ---------------------------------------------------------- playlist exchange
fn sanitize_filename(s:&str)->String{let x:String=s.chars().map(|c|if matches!(c,'\\'|'/'|':'|'*'|'?'|'"'|'<'|'>'|'|')||c.is_control(){'_'}else{c}).collect();let t=x.trim().trim_matches('.').to_string();if t.is_empty(){"playlist".into()}else{t}}
impl Inner {
    pub(crate) fn h_playlist_export(&mut self,p:&Params<'_>)->Result<Value,ApiError>{
        let id=PlaylistId::from_raw(p.str("playlistId")?); let format=p.opt_str("format")?.unwrap_or_else(||"m3u8".into()); if !matches!(format.as_str(),"m3u8"|"json"){return Err(ApiError::invalid_params("`format` must be m3u8|json"));}
        let detail=self.store.get_playlist_detail(&id).map_err(|e|map_store(e,"playlist detail"))?.ok_or_else(||ApiError::not_found(format!("playlist {id} not found")))?;
        let (content,mime,ext)=if format=="json"{let items:Vec<Value>=detail.items.iter().map(|it|{let t=it.track.as_ref();json!({"trackId":it.track_id,"title":t.map(|t|t.title.clone()),"artists":t.map(|t|t.artists.iter().map(|a|a.name.clone()).collect::<Vec<_>>()),"album":t.and_then(|t|t.album.as_ref().map(|a|a.name.clone())),"durationMs":t.map(|t|t.duration_ms),"filePath":t.map(|t|t.file_path.clone())})}).collect();let obj=json!({"format":"aero-playlist","version":1,"name":detail.playlist.name,"description":detail.playlist.description,"exportedAtMs":crate::now_ms(),"items":items});(serde_json::to_string_pretty(&obj).map_err(crate::json_err)?,"application/json","json")}else{let mut s=String::from("#EXTM3U\r\n");s.push_str(&format!("#PLAYLIST:{}\r\n",detail.playlist.name));for it in &detail.items{let (dur,label,path)=match &it.track{Some(t)=>(t.duration_ms/1000,format!("{} - {}",t.artists.iter().map(|a|a.name.as_str()).collect::<Vec<_>>().join(" / "),t.title),t.file_path.clone()),None=>(0,it.track_id.0.clone(),String::new())};s.push_str(&format!("#EXTINF:{},{}\r\n{}\r\n",dur,label,path));}(s,"audio/x-mpegurl","m3u8")};
        let filename=format!("{}.{}",sanitize_filename(&detail.playlist.name),ext); Ok(json!({"playlistId":id,"format":format,"name":detail.playlist.name,"filename":filename,"mime":mime,"content":content,"trackCount":detail.items.len() as u32}))
    }
    pub(crate) fn h_playlist_import(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        let name=p.str("name")?.trim().to_string(); if name.is_empty()||name.chars().count()>120{return Err(ApiError::invalid_params("playlist name must be 1..=120 characters"));}
        let format=p.opt_str("format")?.unwrap_or_else(||"auto".into()); if !matches!(format.as_str(),"auto"|"m3u8"|"m3u"|"json"){return Err(ApiError::invalid_params("`format` must be auto|m3u8|m3u|json"));}
        let content=p.str("content")?; if content.trim().is_empty(){return Err(ApiError::invalid_params("`content` must not be empty"));} let create_missing=p.opt_bool("createMissing")?.unwrap_or(false);
        let actual=if format=="auto"{if content.trim_start_matches('\u{FEFF}').trim_start().starts_with('{'){"json"}else{"m3u8"}}else{format.as_str()}; let mut entries:Vec<(Option<String>,Option<String>)>=Vec::new();
        if actual=="json"{let v:Value=serde_json::from_str(content.trim_start_matches('\u{FEFF}')).map_err(|e|ApiError::invalid_params(format!("invalid playlist JSON: {e}")))?; if v.get("format").and_then(|x|x.as_str())!=Some("aero-playlist")||v.get("version").and_then(|x|x.as_u64())!=Some(1){return Err(ApiError::invalid_params("unsupported playlist JSON format/version"));} let arr=v.get("items").and_then(|x|x.as_array()).ok_or_else(||ApiError::invalid_params("playlist JSON items must be an array"))?; if arr.len()>100_000{return Err(ApiError::invalid_params("playlist too large"));} for it in arr{entries.push((it.get("trackId").and_then(|x|x.as_str()).map(str::to_string),it.get("filePath").and_then(|x|x.as_str()).map(str::to_string)));}}else{for raw in content.trim_start_matches('\u{FEFF}').lines(){let line=raw.trim();if line.is_empty()||line.starts_with('#'){continue;}entries.push((None,Some(line.to_string())));}}
        if entries.len()>100_000{return Err(ApiError::invalid_params("playlist too large"));} let existing=self.store.list_playlists().map_err(|e|map_store(e,"playlists"))?; if existing.iter().any(|x|x.name.to_lowercase()==name.to_lowercase()){return Err(ApiError::new(ErrorCode::Conflict,format!("playlist name already exists: {name}")));}
        let all=self.store.all_tracks().map_err(|e|map_store(e,"all tracks"))?; let mut by_path:HashMap<String,Option<TrackId>>=HashMap::new(); for t in &all{by_path.insert(aero_store::normalize_path(&t.file_path),Some(t.id.clone()));} let mut ids:Vec<TrackId>=Vec::new(); let mut skipped:Vec<Value>=Vec::new();
        for (tid,path) in entries{
            if let Some(tid)=tid{if self.store.get_track(&TrackId::from_raw(tid.clone())).map_err(|e|map_store(e,"get track"))?.is_some(){ids.push(TrackId::from_raw(tid));}else{skipped.push(json!({"entry":tid,"reason":"track_not_found"}));}continue;}
            let raw=path.unwrap_or_default(); if raw.contains("://"){skipped.push(json!({"entry":raw,"reason":"remote_urls_not_allowed"}));continue;} let abs=abs_string(&raw); let norm=aero_store::normalize_path(&abs);
            if let Some(found)=by_path.get(&norm).cloned().flatten(){ids.push(found);continue;}
            if create_missing&&Path::new(&abs).is_file(){let imported=self.import_files(std::slice::from_ref(&abs),now);if let Some(t)=imported.tracks.first(){by_path.insert(norm,Some(t.id.clone()));ids.push(t.id.clone());}else{skipped.push(json!({"entry":raw,"reason":"unreadable_audio_file"}));}}else{skipped.push(json!({"entry":raw,"reason":if abs.is_empty()||Path::new(&abs).is_absolute(){"not_in_library"}else{"relative_path_unsupported"}}));}
        }
        let imported=ids.len() as u32; let pl=self.store.create_playlist(&name,"",now).map_err(|e|map_store(e,"create playlist"))?; if !ids.is_empty(){self.store.add_playlist_tracks(&pl.id,&ids,None,now).map_err(|e|map_store(e,"add imported tracks"))?;} let pl=self.store.get_playlist(&pl.id).map_err(|e|map_store(e,"get playlist"))?.unwrap_or(pl); self.commit_library(now); Ok(json!({"playlist":pl,"imported":imported,"skipped":skipped,"createdPlaylist":true}))
    }
}
