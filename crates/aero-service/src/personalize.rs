//! Local-only, explainable personalization: radio roam, continuous auto-mix,
//! theme playlists and real listening statistics. No network or account is used.

use std::collections::{HashMap, HashSet};

use aero_core::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{map_store, Inner, Params};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all="camelCase", default)]
pub(crate) struct PersonalizationConfig { pub enabled: bool, pub radio_roam: bool, pub auto_mix: bool, pub theme_playlists: bool, pub repeat_window: u32 }
impl Default for PersonalizationConfig { fn default()->Self{Self{enabled:true,radio_roam:true,auto_mix:true,theme_playlists:true,repeat_window:12}} }

fn fnv(s:&str)->u64{let mut h:u64=0xcbf29ce484222325;for b in s.as_bytes(){h^=*b as u64;h=h.wrapping_mul(0x100000001b3);}h}
fn jitter(seed:&str,key:&str)->f64{(fnv(&format!("{seed}|{key}"))%10000) as f64/10000.0}
fn norm(s:&str)->String{s.to_lowercase()}
fn contains_any<'a>(hay:&str,words:&'a [&'a str])->Option<&'a str>{for w in words{if hay.contains(w){return Some(w);}}None}
fn track_text(t:&Track)->String{format!("{} {} {} {}",t.title,t.artists.iter().map(|a|a.name.as_str()).collect::<Vec<_>>().join(" "),t.album.as_ref().map(|a|a.name.as_str()).unwrap_or(""),t.genres.iter().map(|g|g.name.as_str()).collect::<Vec<_>>().join(" ")).to_lowercase()}

struct ThemeDef{id:&'static str,name:&'static str,description:&'static str,reason:&'static str,keywords:&'static [&'static str]}
const THEMES:&[ThemeDef]=&[
    ThemeDef{id:"nightVoyage",name:"夜航",description:"适合夜间独处的舒缓、氛围与城市电子声响",reason:"按本地标签关键词（夜/星/梦/氛围/钢琴/电子等）与收藏匹配",keywords:&["夜","星","月","梦","眠","静","氛围","钢琴","电子","night","nightcore","dream","ambient","chill","lofi","lo-fi","sleep","moon","star","piano","downtempo"]},
    ThemeDef{id:"morningOrbit",name:"晨间轨道",description:"明亮、轻盈、带一点原声质感的早晨开场",reason:"按本地标签关键词（晨/光/醒/民谣/流行/原声等）与收藏匹配",keywords:&["晨","早","阳","光","醒","晴","民谣","原声","轻快","morning","sunrise","dawn","bright","acoustic","folk","pop","fresh","hope"]},
    ThemeDef{id:"focusFlow",name:"专注流",description:"适合阅读、编码与深度工作的稳定背景流",reason:"按本地流派/标题中的纯音乐、古典、钢琴、氛围、器乐等标签匹配",keywords:&["专注","纯音乐","钢琴","古典","环境","器乐","氛围","focus","instrumental","classical","piano","ambient","lofi","lo-fi","study","post-rock"]},
    ThemeDef{id:"retroSignal",name:"复古信号",description:"合成器、迪斯科、老摇滚与怀旧金曲的复古波段",reason:"按本地标签关键词（复古/怀旧/经典/爵士/迪斯科/合成器等）匹配",keywords:&["复古","怀旧","老歌","经典","爵士","迪斯科","放克","合成器","retro","synth","synthwave","disco","funk","80s","90s","oldies","classic","jazz","soul","vinyl"]},
];
fn summary_text(t: &aero_store::ThemeTrackSummary) -> String {
    format!(
        "{} {} {} {}",
        t.title,
        t.artists.join(" "),
        t.album_name,
        t.genres.join(" ")
    )
    .to_lowercase()
}
fn theme_score_text(text: &str, favorite: bool, theme: &ThemeDef) -> Vec<String> {
    let mut reasons = Vec::new();
    for k in theme.keywords {
        if text.contains(k) {
            reasons.push(format!("匹配本地标签关键词「{k}」"));
            if reasons.len() >= 2 {
                break;
            }
        }
    }
    if favorite && !reasons.is_empty() {
        reasons.push("已收藏".into());
    }
    reasons
}
fn base_reasons(t:&Track)->Vec<String>{let mut r=Vec::new();if t.favorite{r.push("已收藏曲目".into());}if t.play_count==0{r.push("尚未播放，值得探索".into());}else{r.push(format!("真实播放 {} 次",t.play_count));}if let Some(g)=t.genres.first(){r.push(format!("本地流派：{}",g.name));}r}
fn slot_reason(hour:u32)->(&'static str,&'static [&'static str]){match hour{22..=23|0..=5=>("夜间沉浸", &["氛围","钢琴","古典","民谣","chill","ambient","piano","acoustic","sleep","dream"]),6..=11=>("晨间唤醒", &["pop","acoustic","folk","classical","bright","jazz","流行","民谣","轻快"]),12..=17=>("午后活力", &["rock","electronic","dance","pop","funk","disco","摇滚","电子","舞曲"]),_=>("傍晚放松", &["jazz","soul","retro","electronic","r&b","funk","night","爵士","放克","复古"] )}}
fn utc_hour(now:i64)->u32{((now.div_euclid(1000).rem_euclid(86400))/3600) as u32}

impl Inner {
    fn persist_personalization(&mut self){self.dirty=true;}
    pub(crate) fn h_personalize_get_config(&mut self)->Result<Value,ApiError>{serde_json::to_value(&self.personalization).map_err(crate::json_err)}
    pub(crate) fn h_personalize_set_config(&mut self,p:&Params<'_>)->Result<Value,ApiError>{
        let patch=p.obj("patch")?; if patch.is_empty(){return Err(ApiError::invalid_params("`patch` must not be empty"));}
        let mut cfg=serde_json::to_value(&self.personalization).map_err(crate::json_err)?; let obj=cfg.as_object_mut().ok_or_else(||ApiError::internal("config serialization"))?;
        let allowed=["enabled","radioRoam","autoMix","themePlaylists","repeatWindow"];
        for (k,v) in patch{if !allowed.contains(&k.as_str()){return Err(ApiError::invalid_params(format!("unknown personalization option `{k}`")));} obj.insert(k,v);}
        let out:PersonalizationConfig=serde_json::from_value(cfg).map_err(|e|ApiError::invalid_params(format!("invalid personalization config: {e}")))?; if out.repeat_window>100{return Err(ApiError::invalid_params("`repeatWindow` must be within 0..=100"));}
        self.personalization=out; self.persist_personalization(); serde_json::to_value(&self.personalization).map_err(crate::json_err)
    }
    pub(crate) fn h_personalize_reset(&mut self)->Result<Value,ApiError>{let cleared=self.personalize_sessions.len() as u32;self.personalize_sessions.clear();Ok(json!({"reset":true,"clearedSessions":cleared,"historyPreserved":true}))}
    pub(crate) fn h_stats_listening(&mut self)->Result<Value,ApiError>{let s=self.store.listening_stats(crate::now_ms()).map_err(|e|map_store(e,"listening stats"))?;serde_json::to_value(s).map_err(crate::json_err)}

    fn recommend_scores(&mut self,seed:&str,now:i64)->Result<(Vec<(f64,Track,Vec<String>)>,HashMap<String,usize>,HashMap<String,usize>,Vec<TrackId>),ApiError>{
        let tracks=self.store.all_tracks().map_err(|e|map_store(e,"all tracks"))?; let history=self.store.list_history(0,500).map_err(|e|map_store(e,"history"))?;
        let mut recent:Vec<TrackId>=Vec::new(); let mut artist_hist:HashMap<String,usize>=HashMap::new(); let mut genre_hist:HashMap<String,usize>=HashMap::new();
        for h in &history.items{ if !recent.contains(&h.track_id){recent.push(h.track_id.clone());} if let Some(t)=&h.track{for a in &t.artists{*artist_hist.entry(a.name.clone()).or_default()+=1;}for g in &t.genres{*genre_hist.entry(g.name.clone()).or_default()+=1;}} }
        let window=self.personalization.repeat_window as usize; let hour=utc_hour(now); let (slot,slot_words)=slot_reason(hour);
        let mut out=Vec::new();
        for t in tracks.into_iter().filter(|t|t.availability==Availability::Available){
            let mut score=0.0; let mut reasons=base_reasons(&t);
            if t.favorite{score+=30.0;}
            score+=(t.play_count.min(20) as f64)*2.0; if t.play_count==0{score+=8.0;}
            let mut aff=Vec::new(); let mut aff_score=0.0; for a in &t.artists{if let Some(n)=artist_hist.get(&a.name){let add=(*n as f64).min(8.0)*3.5;aff_score+=add;if aff.is_empty(){aff.push(format!("常听歌手：{}",a.name));}}} if aff_score>0.0{score+=aff_score.min(20.0);reasons.extend(aff);}
            let mut g_aff=Vec::new(); let mut gscore=0.0; for g in &t.genres{if let Some(n)=genre_hist.get(&g.name){gscore+=(*n as f64).min(8.0)*2.0;if g_aff.is_empty(){g_aff.push(format!("偏好流派：{}",g.name));}}} if gscore>0.0{score+=gscore.min(16.0);reasons.extend(g_aff);}
            let text=track_text(&t); if let Some(w)=contains_any(&text,slot_words){score+=12.0;reasons.push(format!("{slot}时段匹配「{w}」"));} else {score+=3.0;reasons.push(format!("{slot}时段补充"));}
            if let Some(pos)=recent.iter().position(|id|id==&t.id){if pos<window{score-=180.0-(pos as f64)*2.0;}}
            score+=jitter(seed,&t.id.0)*6.0; score=(score*1000.0).round()/1000.0; out.push((score,t,reasons));
        }
        Ok((out,artist_hist,genre_hist,recent))
    }
    fn apply_recommendations(&mut self,ids:Vec<TrackId>,play:bool,now:i64)->Result<Option<Value>,ApiError>{
        if !play{return Ok(None);} if ids.is_empty(){return Err(ApiError::not_found("no available tracks for recommendations"));}
        self.sample_stats(now); self.close_session(now,false); self.engine_stop();
        self.queue.set_mode(PlayMode::Sequential,&mut self.rng); self.queue.replace(ids,Some(0),&mut self.rng); self.playback.mode=PlayMode::Sequential; self.playback.error=None;
        let res=self.play_current_with_autoskip(0,now); self.commit_state(now); res?; Ok(Some(serde_json::to_value(&self.playback).map_err(crate::json_err)?))
    }
    pub(crate) fn h_radio_roam(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        if !self.personalization.enabled||!self.personalization.radio_roam{return Err(ApiError::new(ErrorCode::Conflict,"radio roam is disabled in personalization settings"));}
        let limit=p.u32_or("limit",50)?.clamp(1,500) as usize; let play=p.opt_bool("play")?.unwrap_or(true); let seed=p.opt_str("seed")?.unwrap_or_else(||format!("roam|{}|{}",self.personalize_sessions.len(),now));
        let (mut scored,_,_,_)=self.recommend_scores(&seed,now)?; if scored.is_empty(){return Err(ApiError::not_found("no available tracks for radio roam"));}
        scored.sort_by(|a,b|b.0.total_cmp(&a.0).then_with(||a.1.id.0.cmp(&b.1.id.0))); scored.truncate(limit);
        let ids:Vec<TrackId>=scored.iter().map(|(_,t,_)|t.id.clone()).collect(); self.personalize_sessions.push(ids.clone());
        let items:Vec<Value>=scored.into_iter().map(|(s,t,r)|json!({"trackId":t.id,"track":t,"score":s,"reasons":r})).collect();
        let playback=self.apply_recommendations(ids,play,now)?; let mut out=json!({"strategy":"radioRoam","title":"电台漫游","explanation":"仅根据本地收藏、真实播放历史、标签与当前时段打分；最近播放的曲目被降权以避免短期重复。","items":items}); if let Some(pb)=playback{out["playback"]=pb;} Ok(out)
    }
    pub(crate) fn h_auto_mix(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        if !self.personalization.enabled||!self.personalization.auto_mix{return Err(ApiError::new(ErrorCode::Conflict,"auto mix is disabled in personalization settings"));}
        let limit=p.u32_or("limit",50)?.clamp(1,200) as usize; let play=p.opt_bool("play")?.unwrap_or(true); let seed=p.opt_str("seed")?.unwrap_or_else(||format!("mix|{}|{}",self.personalize_sessions.len(),now));
        let (mut scored,_,_,_)=self.recommend_scores(&seed,now)?; if scored.is_empty(){return Err(ApiError::not_found("no available tracks for auto mix"));}
        scored.sort_by(|a,b|b.0.total_cmp(&a.0).then_with(||a.1.id.0.cmp(&b.1.id.0))); let count=limit.min(scored.len()); let mut picked:Vec<(f64,Track,Vec<String>)>=Vec::new();
        let first=scored.remove(0); picked.push((first.0,first.1,first.2));
        while picked.len()<count {
            let prev=&picked.last().expect("nonempty").1; let mut best:Option<(usize,f64,Vec<String>)>=None;
            for (i,(base,t,reasons)) in scored.iter().enumerate(){
                let mut bonus=0.0; let mut extra=Vec::new();
                for a in &prev.artists{if t.artists.iter().any(|b|b.id==a.id){bonus+=25.0;extra.push(format!("接续上首：共享歌手 {}",a.name));break;}}
                for g in &prev.genres{if t.genres.iter().any(|h|h.id==g.id){bonus+=18.0;if extra.len()<2{extra.push(format!("流派衔接：{}",g.name));}break;}}
                if prev.album.is_some()&&prev.album.as_ref().map(|a|&a.id)==t.album.as_ref().map(|a|&a.id){bonus+=8.0;if extra.is_empty(){extra.push("同专辑自然过渡".into());}}
                if extra.is_empty(){extra.push("探索不同风格，保持新鲜感".into());}
                let total=base*0.30+bonus; if best.as_ref().map(|(_,s,_)|total>*s).unwrap_or(true){best=Some((i,total,extra));}
            }
            let Some((idx,score,extra))=best else{break;}; let (_base,t,reasons)=scored.remove(idx); let mut rr=reasons; rr.extend(extra); picked.push(((score*1000.0).round()/1000.0,t,rr));
        }
        let ids:Vec<TrackId>=picked.iter().map(|(_,t,_)|t.id.clone()).collect(); self.personalize_sessions.push(ids.clone());
        let items:Vec<Value>=picked.into_iter().enumerate().map(|(i,(s,t,r))|json!({"trackId":t.id,"track":t,"score":s,"reasons":r,"position":i})).collect();
        let playback=self.apply_recommendations(ids,play,now)?; let mut out=json!({"strategy":"autoMix","title":"自动混播","explanation":"按本地偏好选出候选后，以共享歌手、共享流派和同专辑连贯度贪心编排；最近播放降权防重复。","items":items}); if let Some(pb)=playback{out["playback"]=pb;} Ok(out)
    }
    pub(crate) fn h_themes(&mut self)->Result<Value,ApiError>{
        if !self.personalization.enabled||!self.personalization.theme_playlists{return Err(ApiError::new(ErrorCode::Conflict,"theme playlists are disabled in personalization settings"));}
        let summaries = self.store.available_theme_summaries().map_err(|e| map_store(e, "theme summaries"))?;
        let mut counts = vec![0u32; THEMES.len()];
        for t in &summaries {
            let text = summary_text(t);
            for (idx, theme) in THEMES.iter().enumerate() {
                if theme.keywords.iter().any(|k| text.contains(k)) {
                    counts[idx] += 1;
                }
            }
        }
        let items: Vec<Value> = THEMES.iter().enumerate().map(|(idx, theme)| {
            json!({
                "id": theme.id,
                "name": theme.name,
                "description": theme.description,
                "reason": theme.reason,
                "trackCount": counts[idx],
            })
        }).collect();
        Ok(json!({"generatedAtMs":crate::now_ms(),"items":items}))
    }
    pub(crate) fn h_theme_tracks(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        if !self.personalization.enabled||!self.personalization.theme_playlists{return Err(ApiError::new(ErrorCode::Conflict,"theme playlists are disabled in personalization settings"));}
        let id=p.str("themeId")?; let theme=THEMES.iter().find(|t|t.id==id).ok_or_else(||ApiError::not_found(format!("theme {id} not found")))?; let limit=p.u32_or("limit",50)?.clamp(1,200) as usize; let play=p.opt_bool("play")?.unwrap_or(false);
        let summaries = self.store.available_theme_summaries().map_err(|e| map_store(e, "theme summaries"))?;
        let mut scored: Vec<(f64, TrackId, Vec<String>)> = Vec::new();
        for t in &summaries {
            let text = summary_text(t);
            let mut reasons = theme_score_text(&text, t.favorite, theme);
            if reasons.is_empty() { continue; }
            let mut score = (reasons.len() as f64) * 10.0 + t.play_count.min(10) as f64 * 0.5;
            if t.favorite { score += 2.0; }
            reasons.truncate(3);
            scored.push(((score * 100.0).round() / 100.0, t.id.clone(), reasons));
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1 .0.cmp(&b.1 .0)));
        let total = scored.len() as u32;
        scored.truncate(limit);
        let ids: Vec<TrackId> = scored.iter().map(|(_, tid, _)| tid.clone()).collect();
        let tracks = self.store.get_tracks(&ids).map_err(|e| map_store(e, "theme tracks"))?;
        let mut items: Vec<Value> = Vec::with_capacity(scored.len());
        let mut valid_ids: Vec<TrackId> = Vec::with_capacity(scored.len());
        for ((s, tid, r), track_opt) in scored.into_iter().zip(tracks.into_iter()) {
            if let Some(t) = track_opt {
                valid_ids.push(tid);
                items.push(json!({"trackId": t.id, "track": t, "score": s, "reasons": r}));
            }
        }
        let playback = if valid_ids.is_empty() && play {
            return Err(ApiError::not_found(format!("theme {} has no matching available tracks", theme.name)));
        } else {
            self.apply_recommendations(valid_ids, play, now)?
        };
        let mut out = json!({"theme":{"id":theme.id,"name":theme.name,"description":theme.description,"reason":theme.reason,"trackCount":total},"items":items});
        if let Some(pb) = playback { out["playback"] = pb; }
        Ok(out)
    }
}
