//! External collection protocol handlers (read-only scan + explicit queueStation).

use std::path::PathBuf;

use aero_core::*;
use serde_json::{json, Value};

use crate::{map_store, Inner, Params};

impl Inner {
    fn collection_scan_params(&self, p:&Params<'_>)->Result<aero_collections::CollectionScan,ApiError>{
        let adapter=p.opt_str("adapter")?.unwrap_or_else(||"auto".into()); if !matches!(adapter.as_str(),"auto"|"hoi4"){return Err(ApiError::invalid_params(format!("unknown collection adapter `{adapter}`")));}
        let roots=p.str_vec("roots")?; if roots.is_empty(){return Err(ApiError::invalid_params("`roots` must contain at least one explicit directory"));} if roots.len()>32{return Err(ApiError::invalid_params("too many roots"));}
        let language=p.opt_str("language")?.unwrap_or_else(||"english".into()); if language.is_empty()||language.len()>24||!language.chars().all(|c|c.is_ascii_alphanumeric()||c=='_'){return Err(ApiError::invalid_params("invalid `language`"));}
        let paths:Vec<PathBuf>=roots.iter().map(|r|crate::path_absolutize(std::path::Path::new(r.trim()))).collect();
        aero_collections::scan_hoi4(&paths,&language).map_err(|e|match e{aero_collections::CollectionError::InvalidRoot(m)=>ApiError::invalid_params(m),other=>ApiError::internal(other.to_string())})
    }
    pub(crate) fn h_collection_scan(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        let scan=self.collection_scan_params(p)?;
        Ok(json!({"adapter":scan.adapter,"collections":scan.collections,"diagnostics":scan.diagnostics,"scannedAtMs":now}))
    }
    pub(crate) fn h_collection_queue_station(&mut self,p:&Params<'_>,now:i64)->Result<Value,ApiError>{
        let station_id=p.str("stationId")?; let play=p.opt_bool("play")?.unwrap_or(true); let scan=self.collection_scan_params(p)?;
        let station=scan.collections.iter().flat_map(|c|c.stations.iter()).find(|s|s.id==station_id).cloned().ok_or_else(||ApiError::not_found(format!("station {station_id} not found in supplied roots")))?;
        let paths:Vec<String>=station.tracks.iter().filter_map(|t|if t.exists{t.resolved_path.clone()}else{None}).collect();
        if paths.is_empty(){return Err(ApiError::new(ErrorCode::TrackUnavailable,"station has no available audio files"));}
        let station_missing=station.tracks.iter().filter(|t|!t.exists).count() as u32;
        let imported=self.import_files(&paths,now); let missing=station_missing+imported.failed.len() as u32;
        if imported.tracks.is_empty(){return Err(ApiError::new(ErrorCode::TrackUnavailable,"none of the station audio files could be imported"));}
        if let Some(art)=&station.artwork_path { for t in &imported.tracks { let _=self.store.set_kv(&format!("artwork.game.{}",t.id.0),art,now); } }
        let ids:Vec<TrackId>=imported.tracks.iter().map(|t|t.id.clone()).collect(); let imported_n=ids.len() as u32;
        self.sample_stats(now); self.close_session(now,false); self.engine_stop();
        self.queue.set_mode(PlayMode::Sequential,&mut self.rng); self.queue.replace(ids,Some(0),&mut self.rng); self.playback.mode=PlayMode::Sequential; self.playback.error=None;
        let result=if play{self.play_current_with_autoskip(0,now)}else{self.load_current_paused(now);Ok(())};
        match result {
            Ok(())=>{self.commit_state(now);Ok(json!({"station":station,"playback":self.playback,"imported":imported_n,"missing":missing}))},
            Err(e)=>Err(e),
        }
    }
}
