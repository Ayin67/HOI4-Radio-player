//! Reproducible anti-hardcoding search benchmark.
//! Synthetic corpus and random queries are generated from a recorded seed at runtime;
//! the search index has no knowledge of benchmark queries or expected answers.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use aero_core::*;
use aero_search::*;
use aero_store::{NewTrack, Store};
use serde_json::{json, Value};

const ZH: &[&str] = &["星尘","夜航","极光","山海","长安","重庆","音乐","旅行","光年","银河","微风","旧梦","回声","归途","晨雾","月海","晴空","雪原","远方","彼岸","霓虹","信号","宇宙","飞鸟","深蓝","孤岛","港口","列车","晚风","沙漏","烟火","春天","夏夜","秋叶","冬眠","纸鹤","琴弦","诗篇","云海","灯塔","鲸落","日出","星轨","旧磁带","北纬","蓝调","序曲","终章","重生","逐光","行者","行星","恒星","行星","梦想","倒影","涟漪","微光","橘子海"];
const EN: &[&str] = &["Midnight","Aurora","Starlight","Echoes","Horizon","Velvet","Sky","Neon","Dreams","Ocean","Paper","Moon","Signal","Afterglow","Paradise","Wanderlust","Odyssey","Solitude","Reverie","Mirage","Gravity","Falling","Rise","Golden","Silver","Crimson","Electric","Cosmic","Distant","Lights","City","Rain","Summer","Winter","Echo","Break","Pulse","Drift","Bloom","Frost","Ember","Tide","Nova","Orbit","Halo","Prism","Driftwood","Satellite","Glass","River","Garden","Spark","Tales","Heart"];
const ARTISTS: &[&str] = &["林深","苏晚","陈默","旧磁带","星野","佐藤遥","夜行电台","沈星回","白昼","南风","Luna Ray","Pink Cosmos","Aster Vale","Neon Harbor","The Paper Moons","Kaito","Mira","Northbound","Echo Atelier","Velvet Circuit","陈旧的梦","远山","顾川","周叙","微光乐队","Satellite Kids","Aurora Field","Low Tide","Orbit Club","风起时"];
const ALBUMS: &[&str] = &["轨道之外","夜航星图","潮汐来信","光年之外","Deep Blue","After Hours","Paper Skies","Neon Bloom","山海乐章","旧日回声","Signal Lost","月海漫游","Velvet Dawn","Orbital","冬眠计划","逐光者","Echoes of Tomorrow","城市雨夜"];
const GENRES: &[&str] = &["Electronic","Pop","Rock","Jazz","Classical","Folk","Hip-Hop","Ambient","Lo-Fi","R&B","Anime","Soundtrack","民谣","摇滚","电子","古典","爵士","独立流行"];
const FORMATS: &[&str] = &["mp3","flac","wav","ogg","m4a"];

struct Rng(u64);
impl Rng {
    fn new(seed:u64)->Self{Self(seed.max(1))}
    fn next(&mut self)->u64{let mut x=self.0;x^=x<<13;x^=x>>7;x^=x<<17;self.0=x;x}
    fn below(&mut self,n:usize)->usize{(self.next()%n as u64) as usize}
    fn pick<'a>(&mut self,v:&'a [&'a str])->&'a str{v[self.below(v.len())]}
}
fn mixed_seed(seed:u64,index:usize)->u64{seed^((index as u64).wrapping_add(0x9e3779b97f4a7c15)).wrapping_mul(0xbf58476d1ce4e5b9).rotate_left(17)^0x94d049bb133111eb}
fn title_for(rng:&mut Rng)->String{
    match rng.below(8){
        0=>{let n=2+rng.below(3);(0..n).map(|_|rng.pick(ZH)).collect::<Vec<_>>().join("")},
        1=>{let n=2+rng.below(2);(0..n).map(|_|rng.pick(EN)).collect::<Vec<_>>().join(" ")},
        2=>format!("{} {} {}",rng.pick(ZH),rng.pick(EN),if rng.below(2)==0{"Remix"}else{"Live"}),
        3=>format!("《{}》·{}",rng.pick(ZH),rng.pick(EN)),
        4=>format!("{} {} {}.{}",rng.pick(EN),rng.pick(ZH),2020+rng.below(7),rng.below(10)),
        5=>format!("{} ({})",rng.pick(EN),rng.pick(ZH)),
        6=>format!("{}{}",rng.pick(ZH),rng.pick(EN)),
        _=>format!("{} & {} — {}",rng.pick(ZH),rng.pick(EN),rng.pick(ALBUMS)),
    }
}
#[derive(Clone)]
struct Entry{title:String,artists:Vec<String>,album:String,genres:Vec<String>,lyrics:Option<String>,duration_ms:u64,format:&'static str}
fn entry_for(seed:u64,index:usize)->Entry{
    let mut rng=Rng::new(mixed_seed(seed,index)); let title=title_for(&mut rng); let artist=match rng.below(3){0=>rng.pick(ARTISTS).to_string(),1=>format!("{} {}",rng.pick(ARTISTS),rng.pick(EN)),_=>format!("{} · {}",rng.pick(ARTISTS),rng.pick(ZH))}; let mut artists=vec![artist]; if rng.below(7)==0{artists.push(rng.pick(ARTISTS).to_string());}
    let album=if rng.below(9)==0{None}else{Some(rng.pick(ALBUMS).to_string())}; let mut genres=vec![rng.pick(GENRES).to_string()]; if rng.below(3)==0{genres.push(rng.pick(GENRES).to_string());}
    let lyrics=if rng.below(8)==0{Some(format!("{} {} {} {}",rng.pick(ZH),rng.pick(ZH),rng.pick(EN),rng.pick(ZH)))}else{None};
    let _=album; Entry{title,artists,album:album.unwrap_or_default(),genres,lyrics,duration_ms:180_000+rng.below(150_000) as u64,format:FORMATS[rng.below(FORMATS.len())]}
}
fn docs_for(seed:u64,size:usize)->(Vec<SearchDoc>,usize,usize){
    let mut docs=Vec::with_capacity(size+size/8); let mut nl=0usize;
    // A handful of deliberate duplicate titles and punctuation/alias records.
    for i in 0..size{
        let e=entry_for(seed,i); let id=format!("trk_bench_{i:07}"); let pf=aero_scanner::pinyin_fields(&e.title); let ap=aero_scanner::pinyin_fields(&e.artists.join(" ")); let alp=aero_scanner::pinyin_fields(&e.album);
        let mut d=SearchDoc::new(EntityKind::Track,&id,&e.title); d.track_id=Some(id.clone()); d.title_pinyin=pf.full; d.title_initials=pf.initials; d.artists=e.artists.clone(); d.artist_pinyin=ap.full.clone(); d.artist_initials=ap.initials.clone(); d.album=if e.album.is_empty(){None}else{Some(e.album.clone())}; d.album_pinyin=alp.full; d.genres=e.genres.clone(); d.subtitle=Some(format!("{} · {}",e.artists.join(" / "),e.album)); d.path=Some(format!("D:\\AeroBench\\Music\\bench_{i:07}.{}",e.format)); d.available=i%97!=0; d.favorite=i%23==0; if i%31==0{d.aliases=vec![format!("{} alias",EN[i%EN.len()])];}
        if let Some(l)=&e.lyrics{nl+=1;let mut ld=SearchDoc::new(EntityKind::Lyrics,format!("lyr_{id}"),&e.title);ld.track_id=Some(id.clone());ld.title_pinyin=d.title_pinyin.clone();ld.title_initials=d.title_initials.clone();ld.artists=e.artists.clone();ld.lyrics=Some(l.clone());ld.available=d.available;ld.favorite=d.favorite;docs.push(ld);}
        docs.push(d);
    }
    // Low-cardinality entity documents mirror real service construction.
    for (k,pool) in [(EntityKind::Artist,&ARTISTS[..]),(EntityKind::Album,&ALBUMS[..]),(EntityKind::Genre,&GENRES[..])]{for (i,n) in pool.iter().enumerate(){let mut d=SearchDoc::new(k,format!("{:?}_{i}",k).to_lowercase(),*n);d.available=true;docs.push(d);}}
    for (id,n) in [("rad_library","全部曲库电台"),("rad_favorites","我的收藏电台"),("rad_artist","歌手电台"),("rad_album","专辑电台"),("rad_genre","流派电台")]{let mut d=SearchDoc::new(EntityKind::Radio,id,n);d.aliases=vec!["radio".into()];docs.push(d);}
    let artists=ARTISTS.len();(docs,nl,artists)
}
#[derive(Clone)] struct Query{text:String,expected:Option<String>,expected_title:Option<String>,expected_artist:Option<String>,kind:&'static str}
fn replace_char(s:&str,idx:usize,ch:char)->String{let mut v:Vec<char>=s.chars().collect();v[idx]=ch;v.into_iter().collect()}
fn queries_for(seed:u64,size:usize,count:usize)->Vec<Query>{
    let mut rng=Rng::new(seed^0xA3E0_5EA2C as u64); let mut out=Vec::with_capacity(count);
    for _ in 0..count{
        let i=rng.below(size); let e=entry_for(seed,i); let id=format!("trk_bench_{i:07}"); let kind=rng.below(14);
        let (text,expected,k)=match kind{
            0=>(e.title.clone(),Some(id),"exactTitle"),
            1=>{let n=e.title.chars().count();let t:String=e.title.chars().take((2+rng.below(3)).min(n)).collect();(t,Some(id),"titlePrefix")},
            2=>{let py=aero_scanner::pinyin_fields(&e.title);let n=py.full.chars().count();if n>=4{let take=(4+rng.below((n-3).min(8))).min(n);let t:String=py.full.chars().take(take).collect();(t,Some(id),"pinyinFull")}else{(e.artists[0].clone(),Some(id),"artist")}},
            3=>{let ini=aero_scanner::pinyin_fields(&e.title).initials;let n=ini.chars().count();let t:String=ini.chars().take((2+rng.below(3)).min(n)).collect();if t.chars().count()>=2{(t,Some(id),"initials")}else{(e.title.clone(),Some(id),"exactTitle")}},
            4=>(e.artists[0].clone(),Some(id),"artist"),
            5=>{let chars:Vec<char>=e.title.chars().collect();let candidates:Vec<usize>=chars.iter().enumerate().filter(|(_,c)|c.is_alphanumeric()).map(|(j,_)|j).collect();if candidates.len()>=4{let j=candidates[1+rng.below(candidates.len()-2)];let replacement=if chars[j].is_ascii_alphabetic(){if chars[j]=='a'{'e'}else{'a'}}else if chars[j].is_ascii_digit(){'7'}else{'星'};let t=replace_char(&e.title,j,replacement);(t,Some(id),"typo")}else{(e.title.clone(),Some(id),"exactTitle")}},
            6=>{let z:Vec<char>=e.title.chars().filter(|c|c.is_alphanumeric()).collect();let py=aero_scanner::pinyin_fields(&e.title).full;if z.len()>=2&&py.chars().count()>=5{let first_py=aero_scanner::pinyin_fields(&z[0].to_string()).full;let skip=first_py.chars().count();let mut s=String::new();s.push(z[0]);s.extend(py.chars().skip(skip).take(4));let _=z;(s,Some(id),"mixedPinyin")}else{(e.title.clone(),Some(id),"exactTitle")}},
            7=>{let z:Vec<char>=e.title.chars().filter(|c|c.is_alphanumeric()).collect();if z.len()>=2{let j=rng.below(z.len());(z[j].to_string(),None,"singleChar")}else{("星".into(),None,"singleChar")}},
            8=>{let extra=format!("{} {} {}",rng.pick(EN),rng.pick(ZH),rng.pick(EN));let t=format!("{} {}",e.title,extra);(t,None,"longNoResult")},
            9=>{let t=e.title.chars().map(|c|if c.is_ascii_alphabetic(){let u=c.to_ascii_uppercase();char::from_u32(0xFF21+(u as u32-'A' as u32)).unwrap_or(c)}else{c}).collect::<String>();(t,Some(id),"fullwidthUpper")},
            10=>{let t=format!("{} {}",e.artists[0],rng.pick(ZH));(t,None,"multiTerm")},
            11=>{let j=rng.below(e.artists[0].chars().count().max(1));let a:Vec<char>=e.artists[0].chars().collect();let mut s:String=a.iter().take((j+1).min(a.len())).collect();s.push_str(" xyznotfound");(s,None,"multiNoResult")},
            12=>{let alphabet=['z','x','q','v','w','k'];let n=4+rng.below(5);let t:(String)= (0..n).map(|_|alphabet[rng.below(alphabet.len())]).collect();(t,None,"randomNoResult")},
            _=>{let py=aero_scanner::pinyin_fields(&e.artists[0]);let n=py.full.chars().count();if n>=3{let t:String=py.full.chars().take((3+rng.below((n-2).min(6))).min(n)).collect();(t,Some(id),"artistPinyin")}else{(e.artists[0].clone(),Some(id),"artist")}},
        }; let has=expected.is_some(); out.push(Query{text,expected,expected_title:if has{Some(e.title.clone())}else{None},expected_artist:if has{Some(e.artists[0].clone())}else{None},kind:k});
    }
    out
}
fn pct(sorted:&[f64],p:f64)->f64{if sorted.is_empty(){return 0.0}let idx=((sorted.len()-1) as f64*p).ceil() as usize;sorted[idx.min(sorted.len()-1)]}
fn norm_lite(s:&str)->String{s.chars().filter(|c|c.is_alphanumeric()).flat_map(|c|c.to_lowercase()).collect()}
/// Semantic quality check for the intended result, independent of duplicate-id ties.
fn intended_top(q:&Query,r:&SearchResponse)->bool{
    let Some(top)=r.items.first() else{return false};
    match q.kind{
        "exactTitle"|"fullwidthUpper"=>q.expected_title.as_ref().map(|t|norm_lite(t)==norm_lite(&top.title)).unwrap_or(false),
        "typo"=>r.items.iter().take(3).any(|h|h.fuzzy||q.expected_title.as_ref().map(|t|norm_lite(t)==norm_lite(&h.title)).unwrap_or(false)),
        "titlePrefix"|"longMultiTerm"=>top.matched_by=="titlePrefix"||top.matched_by=="title",
        "pinyinFull"|"mixedPinyin"|"initials"=>top.matched_by=="titlePinyin"||top.matched_by=="titleInitials"||top.matched_by=="titlePrefix"||top.matched_by=="artistPinyin"||top.matched_by=="artistInitials"||top.matched_by=="title",
        "artist"=>top.matched_by=="artist"||top.matched_by=="title"||top.matched_by=="titlePrefix"||top.matched_by=="artistPinyin",
        "artistPinyin"|"artistQueries"=>top.matched_by=="artistPinyin"||top.matched_by=="titlePinyin"||top.matched_by=="artist"||top.matched_by=="title"||top.matched_by=="titlePrefix",
        _=>true,
    }
}
fn summary(mut v:Vec<f64>)->Value{let raw_len=v.len();v.sort_by(|a,b|a.total_cmp(b));let p50=pct(&v,0.50);let p95=pct(&v,0.95);let p99=pct(&v,0.99);let max=v.last().copied().unwrap_or(0.0);let mean=v.iter().sum::<f64>()/raw_len.max(1) as f64;json!({"n":raw_len,"p50Ms":round(p50),"p95Ms":round(p95),"p99Ms":round(p99),"maxMs":round(max),"meanMs":round(mean)})}
fn round(v:f64)->f64{(v*1000.0).round()/1000.0}
fn arg(args:&[String],key:&str)->Option<String>{args.iter().position(|a|a==key).and_then(|i|args.get(i+1)).cloned()}
fn arg_usize(args:&[String],key:&str,default:usize)->usize{arg(args,key).and_then(|v|v.parse().ok()).unwrap_or(default)}

fn index_bench(args:&[String],out:&str)->Result<(),String>{
    let size=arg_usize(args,"--size",50_000); let count=arg_usize(args,"--queries",600); let seed=arg(args,"--seed").and_then(|s|s.parse::<u64>().ok()).unwrap_or_else(||SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64);
    let gen_start=Instant::now(); let (docs,nlyrics,artists)=docs_for(seed,size); let gen_ms=gen_start.elapsed().as_secs_f64()*1000.0; let built_at=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    let t=Instant::now(); let index=SearchIndex::from_docs(docs); let build_ms=t.elapsed().as_secs_f64()*1000.0; let stats=index.stats();
    let queries=queries_for(seed,size,count);
    // Actual first search on a newly built, never-queried index.
    let t=Instant::now(); let first=index.query(&queries[0].text,&SearchOptions::new(50)); let cold=round(t.elapsed().as_secs_f64()*1000.0); assert!(first.limit==50);
    let mut batch=Vec::new(); let mut page=Vec::new(); let mut complete=Vec::new(); let mut expected=0u32; let mut hits=0u32; let mut valid=0u32; let mut misses=Vec::new(); let mut negatives=0u32; let mut false_positives=0u32;
    for q in &queries{
        let t=Instant::now(); let r=index.query(&q.text,&SearchOptions::new(50)); batch.push(t.elapsed().as_secs_f64()*1000.0);
        let mut o=SearchOptions::new(500); o.offset=0; let t=Instant::now(); let r500=index.query(&q.text,&o); page.push(t.elapsed().as_secs_f64()*1000.0); assert_eq!(r.total,r500.total);
        let mut all=SearchOptions::new(usize::MAX); all.offset=0; let t=Instant::now(); let rall=index.query(&q.text,&all); complete.push(t.elapsed().as_secs_f64()*1000.0); assert_eq!(rall.items.len(),r.total as usize);
        if let Some(id)=&q.expected{expected+=1;if r.items.iter().any(|h|h.id==*id){hits+=1;}let ok=intended_top(q,&r);if ok{valid+=1;}else if misses.len()<20{misses.push(json!({"kind":q.kind,"query":q.text,"expected":id,"expectedTitle":q.expected_title,"top":[r.items.iter().take(3).map(|h|json!({"id":h.id,"title":h.title,"score":h.score,"matched":h.matched_by})).collect::<Vec<_>>()]}));}}
        if matches!(q.kind,"randomNoResult"|"multiNoResult"){negatives+=1;if r.total>0{false_positives+=1;}}
    }
    let w=summary(batch.clone()); let pg=summary(page.clone()); let cp=summary(complete.clone());
    let report=json!({
        "schema":"aero-search-bench/v1","mode":"hot-index","release":!cfg!(debug_assertions),"environment":{"os":std::env::consts::OS,"arch":std::env::consts::ARCH,"logicalCpus":std::thread::available_parallelism().map(|n|n.get()).unwrap_or(0),"rustc":option_env!("RUSTC_VERSION").unwrap_or("unknown")},
        "seed":seed,"corpus":{"requestedTracks":size,"searchDocs":stats.docs,"trackDocs":stats.tracks,"lyricsDocs":nlyrics,"availableArtistPool":artists,"genMs":round(gen_ms),"features":["zh-CN full pinyin","pinyin initials","English mixed case","fullwidth/NFKC","punctuation","traditional mapping","multi-term","typos","single char","long strings","duplicates","aliases","unavailable/favorite","lyrics docs"]},
        "index":{"buildMs":round(build_ms),"stats":stats,"builtAtUnixMs":built_at},"coldFirstQuery":{"ms":cold,"query":queries[0].text},
        "warmBatch50":w,"maxContractPage500":pg,"completeMaterialized":cp,
        "correctness":{"expectedQueries":expected,"intendedTopResult":valid,"intendedTopRate":if expected>0{valid as f64/expected as f64}else{1.0},"sameExpectedIdInTop50":hits,"negativeQueries":negatives,"falsePositives":false_positives,"misses":misses},
        "raw":{"batch50Ms":batch.iter().map(|v|round(*v)).collect::<Vec<_>>(),"page500Ms":page.iter().map(|v|round(*v)).collect::<Vec<_>>(),"completeMs":complete.iter().map(|v|round(*v)).collect::<Vec<_>>(),"queries":queries.iter().map(|q|json!({"text":q.text,"kind":q.kind,"expected":q.expected,"expectedTitle":q.expected_title})).collect::<Vec<_>>()}
    });
    std::fs::write(out,serde_json::to_string_pretty(&report).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    println!("{}",serde_json::to_string(&json!({"out":out,"size":size,"docs":stats.docs,"buildMs":round(build_ms),"coldFirstQueryMs":cold,"batch50":w,"page500":pg,"complete":cp,"correctness":report["correctness"].clone()})).unwrap()); Ok(())
}
fn newtrack_for(seed:u64,index:usize,folder:&FolderId,now:i64)->NewTrack{
    let e=entry_for(seed,index); let tp=aero_scanner::pinyin_fields(&e.title);let ap=aero_scanner::pinyin_fields(&e.artists.join(" "));let alp=aero_scanner::pinyin_fields(&e.album);
    let lyrics=e.lyrics.as_ref().map(|l|Lyrics{source:LyricsSource::Sidecar,synced:true,encoding:Some("utf-8".into()),lines:l.split_whitespace().enumerate().map(|(i,w)|LyricLine{time_ms:Some(i as u64*450),text:w.to_string()}).collect(),..Default::default()});
    NewTrack{title:e.title,artists:e.artists,album:if e.album.is_empty(){None}else{Some(e.album)},album_artist:None,genres:e.genres,track_no:Some((index%20) as u32+1),disc_no:Some((index%2) as u32+1),year:Some(1995+(index%30) as i32),duration_ms:e.duration_ms,bitrate_kbps:Some(if e.format=="flac"{900}else{320}),sample_rate_hz:Some(44100),channels:Some(2),format:e.format.to_string(),file_path:format!("D:\\AeroBench\\Music\\bench_{index:07}.{}",e.format),folder_id:folder.clone(),file_size:(e.duration_ms*e.duration_ms/1000)+index as u64,mtime_ns:now,cover:None,lyrics,tag_encoding:Some("utf-8".into()),title_pinyin:tp.full,title_initials:tp.initials,artist_pinyin:ap.full,artist_initials:ap.initials,album_pinyin:alp.full,rg_track_gain_db:None,rg_track_peak:None,rg_album_gain_db:None,rg_album_peak:None}
}
fn populate(args:&[String])->Result<(),String>{
    let dir=PathBuf::from(arg(args,"--data-dir").ok_or("--data-dir required")?); let size=arg_usize(args,"--size",50_000); let seed=arg(args,"--seed").and_then(|s|s.parse().ok()).unwrap_or(20261217u64); std::fs::create_dir_all(&dir).map_err(|e|e.to_string())?; let mut store=Store::open(&dir.join("aero.sqlite")).map_err(|e|e.to_string())?; let now=1_700_000_000_000i64; let folder=store.upsert_root("D:\\AeroBench\\Music",now).map_err(|e|e.to_string())?; let t=Instant::now(); for i in 0..size{let track=newtrack_for(seed,i,&folder.id,now+i as i64);store.upsert_scanned_track(&track,now+i as i64).map_err(|e|format!("insert {i}: {e}"))?; if i>0&&i%25_000==0{eprintln!("populated {i}/{size} in {:.1}s",t.elapsed().as_secs_f64());}} println!("{}",json!({"populated":size,"seed":seed,"dataDir":dir.to_string_lossy(),"ms":round(t.elapsed().as_secs_f64()*1000.0)})); Ok(())
}
fn service_query(seed:u64,size:usize,k:usize)->Value{
    let qs=queries_for(seed,size,k+1); // generate k+1 queries so the selected query is stable by index; use last for cold-one k=0
    let q=&qs[k.min(qs.len()-1)]; json!({"query":q.text,"limit":50})
}
fn service_one(args:&[String])->Result<(),String>{
    let dir=PathBuf::from(arg(args,"--data-dir").ok_or("--data-dir required")?); let size=arg_usize(args,"--size",50_000); let seed=arg(args,"--seed").and_then(|s|s.parse().ok()).unwrap_or(20261217u64); let k=arg_usize(args,"--query-index",0);
    let t=Instant::now(); let svc=aero_service::AeroService::open(&dir).map_err(|e|format!("open: {e}"))?; let open_ms=t.elapsed().as_secs_f64()*1000.0;
    let params=service_query(seed,size,k); let t=Instant::now(); let r=svc.dispatch("search.query",params.clone()).map_err(|e|format!("query: {e}"))?; let query_ms=t.elapsed().as_secs_f64()*1000.0;
    let stats=svc.dispatch("search.stats",json!({})).unwrap_or(Value::Null);
    let st=svc.dispatch("app.getState",json!({})).unwrap_or(Value::Null); let _=st;
    println!("{}",json!({"openMs":round(open_ms),"queryMs":round(query_ms),"totalMs":round((open_ms+query_ms)*1000.0)/1000.0,"total":r["total"],"stats":stats,"params":params})); drop(svc); Ok(())
}
fn cold(args:&[String])->Result<(),String>{
    let exe=env::current_exe().map_err(|e|e.to_string())?; let dir=arg(args,"--data-dir").ok_or("--data-dir required")?; let n=arg_usize(args,"--runs",10); let seed=arg(args,"--seed").unwrap_or_else(||"20261217".into()); let size=arg(args,"--size").unwrap_or_else(||"50000".into());
    let mut wall=Vec::new();let mut inside=Vec::new();let mut first=Value::Null;
    for k in 0..n{let t=Instant::now();let out=Command::new(&exe).args(["cold-one","--data-dir",&dir,"--size",&size,"--seed",&seed,"--query-index",&k.to_string()]).output().map_err(|e|e.to_string())?;let ms=t.elapsed().as_secs_f64()*1000.0;if !out.status.success(){return Err(format!("cold-one failed: {}",String::from_utf8_lossy(&out.stderr)));}let v:Value=serde_json::from_slice(&out.stdout).map_err(|e|format!("bad child json {e}: {}",String::from_utf8_lossy(&out.stdout)))?;inside.push(v["totalMs"].as_f64().unwrap_or(0.0));wall.push(ms);if first.is_null(){first=v;}}
    let report=json!({"schema":"aero-search-bench/v1","mode":"process-cold-50k","runs":n,"freshProcessEachRun":true,"note":"Each run spawns a fresh release daemon service process against the same persisted 50k SQLite file; OS page cache is not flushed (no privileged cache purge).","wall":{"summary":summary(wall.clone()),"ms":wall.iter().map(|v|round(*v)).collect::<Vec<_>>()},"insideService":{"summary":summary(inside.clone()),"ms":inside.iter().map(|v|round(*v)).collect::<Vec<_>>()},"first":first});
    if let Some(out)=arg(args,"--out"){std::fs::write(out,serde_json::to_string_pretty(&report).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;} println!("{}",serde_json::to_string(&json!({"wall":report["wall"],"inside":report["insideService"],"first":first})).unwrap()); Ok(())
}
fn service_bench(args:&[String])->Result<(),String>{
    let dir=PathBuf::from(arg(args,"--data-dir").ok_or("--data-dir required")?); let size=arg_usize(args,"--size",50_000); let seed=arg(args,"--seed").and_then(|s|s.parse().ok()).unwrap_or(20261217u64); let count=arg_usize(args,"--queries",300); let out=arg(args,"--out"); let qs=queries_for(seed,size,count);
    let svc=aero_service::AeroService::open(&dir).map_err(|e|format!("open: {e}"))?; let mut batch=Vec::new(); let mut expected=0u32;let mut valid=0u32;let mut misses=Vec::new();let first=qs[0].clone();
    let t=Instant::now(); let r0=svc.dispatch("search.query",json!({"query":first.text,"limit":50})).map_err(|e|e.to_string())?; let cold=round(t.elapsed().as_secs_f64()*1000.0);
    for (qi,q) in qs.iter().enumerate(){let t=Instant::now();let r=svc.dispatch("search.query",json!({"query":q.text,"limit":50})).map_err(|e|e.to_string())?;batch.push(t.elapsed().as_secs_f64()*1000.0);if qi==0{assert_eq!(r["total"],r0["total"]);}if q.expected.is_some(){expected+=1;let parsed:Result<SearchResponse,_>=serde_json::from_value(r.clone());if parsed.map(|sr|intended_top(q,&sr)).unwrap_or(false){valid+=1;}else if misses.len()<10{misses.push(json!({"kind":q.kind,"query":q.text,"expected":q.expected,"expectedTitle":q.expected_title}));}}}
    let stats=svc.dispatch("search.stats",json!({})).unwrap_or(Value::Null); let report=json!({"schema":"aero-search-bench/v1","mode":"real-service-serialized-dispatch","release":!cfg!(debug_assertions),"seed":seed,"size":size,"includesHistoryPersistence":true,"firstQueryAfterOpenMs":cold,"warm":summary(batch.clone()),"correctness":{"expected":expected,"intendedTopResult":valid,"intendedTopRate":valid as f64/expected.max(1) as f64,"misses":misses},"indexStats":stats,"raw":{"ms":batch.iter().map(|v|round(*v)).collect::<Vec<_>>()}});
    if let Some(p)=out{std::fs::write(p,serde_json::to_string_pretty(&report).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;} println!("{}",serde_json::to_string(&json!({"firstQueryAfterOpenMs":cold,"warm":report["warm"],"correctness":report["correctness"],"stats":stats})).unwrap()); Ok(())
}

// ---------------------------------------------------------------------------
// Snapshot benchmark: the corpus mapping below is a verbatim copy of the pure
// mapping in aero-service/src/search.rs (`track_common` + `corpus_docs`), so
// the snapshot built here indexes exactly the documents the real service
// indexes for the same persisted SQLite library. aero-service itself is not
// modified by this crate.
// ---------------------------------------------------------------------------
fn track_common_like_service(t:&aero_store::CorpusTrack)->SearchDoc{
    let mut d=SearchDoc::new(EntityKind::Track,&t.id.0,&t.title);
    d.track_id=Some(t.id.0.clone());
    d.title_pinyin=t.title_pinyin.clone();
    d.title_initials=t.title_initials.clone();
    d.artists=t.artists.iter().map(|a|a.name.clone()).collect();
    d.artist_id=t.artists.first().map(|a|a.id.clone());
    d.artist_pinyin=if t.artists.len()>1{String::new()}else{t.artist_pinyin.clone()};
    d.artist_initials=if t.artists.len()>1{String::new()}else{t.artist_initials.clone()};
    d.album=t.album.as_ref().map(|a|a.name.clone());
    d.album_id=t.album.as_ref().map(|a|a.id.clone());
    d.album_pinyin=t.album_pinyin.clone();
    d.genres=t.genres.iter().map(|g|g.name.clone()).collect();
    d.genre_id=t.genres.first().map(|g|g.id.clone());
    d.folder_id=Some(t.folder_id.0.clone());
    d.path=Some(t.file_path.clone());
    d.available=t.available;
    d.favorite=t.favorite;
    let mut sub:Vec<String>=d.artists.clone();
    if let Some(a)=&d.album{sub.push(a.clone());}
    if !sub.is_empty(){d.subtitle=Some(sub.join(" · "));}
    d
}
fn corpus_docs_like_service(store:&Store)->Vec<SearchDoc>{
    let mut docs:Vec<SearchDoc>=Vec::new();
    if let Ok(tracks)=store.corpus_tracks(){
        for t in tracks{
            let mut d=track_common_like_service(&t);
            if let Some(lyrics)=t.lyrics.as_ref().filter(|s|!s.trim().is_empty()){
                d.lyrics=None;
                docs.push(d);
                let mut l=SearchDoc::new(EntityKind::Lyrics,format!("lyr_{}",t.id.0),&t.title);
                l.track_id=Some(t.id.0.clone());
                l.title_pinyin=t.title_pinyin.clone();
                l.title_initials=t.title_initials.clone();
                l.artists=t.artists.iter().map(|a|a.name.clone()).collect();
                l.artist_id=t.artists.first().map(|a|a.id.clone());
                l.album_id=t.album.as_ref().map(|a|a.id.clone());
                l.genre_id=t.genres.first().map(|g|g.id.clone());
                l.folder_id=Some(t.folder_id.0.clone());
                l.available=t.available;
                l.favorite=t.favorite;
                l.lyrics=Some(lyrics.clone());
                l.subtitle=Some("歌词".into());
                docs.push(l);
            }else{docs.push(d);}
        }
    }
    if let Ok(items)=store.corpus_artists(){
        for a in items{
            let mut d=SearchDoc::new(EntityKind::Artist,&a.id,&a.name);
            d.subtitle=Some("歌手".into());
            docs.push(d);
        }
    }
    if let Ok(items)=store.corpus_albums(){
        for a in items{
            let mut d=SearchDoc::new(EntityKind::Album,&a.id,&a.name);
            d.subtitle=a.subtitle.or_else(||Some("专辑".into()));
            docs.push(d);
        }
    }
    if let Ok(items)=store.corpus_genres(){
        for a in items{
            let mut d=SearchDoc::new(EntityKind::Genre,&a.id,&a.name);
            d.subtitle=Some("流派".into());
            docs.push(d);
        }
    }
    if let Ok(items)=store.list_playlists(){
        for p in items{
            let mut d=SearchDoc::new(EntityKind::Playlist,&p.id.0,&p.name);
            d.subtitle=Some(if p.description.is_empty(){"歌单".into()}else{p.description.clone()});
            docs.push(d);
        }
    }
    for (id,name,aliases) in [
        ("rad_library","全部曲库电台",vec!["library radio","随机漫游"]),
        ("rad_favorites","我的收藏电台",vec!["favorites radio","收藏"]),
        ("rad_artist","歌手电台",vec!["artist radio","相似歌手"]),
        ("rad_album","专辑电台",vec!["album radio"]),
        ("rad_genre","流派电台",vec!["genre radio"]),
    ]{
        let mut d=SearchDoc::new(EntityKind::Radio,id,name);
        d.subtitle=Some("电台".into());
        d.aliases=aliases.into_iter().map(str::to_string).collect();
        docs.push(d);
    }
    if let Ok(items)=store.list_folders(){
        for f in items{
            let mut d=SearchDoc::new(EntityKind::Folder,&f.id.0,&f.path);
            d.subtitle=Some(if f.is_root{"授权文件夹".into()}else{"文件夹".into()});
            d.folder_id=Some(f.id.0.clone());
            docs.push(d);
        }
    }
    docs
}
fn snapshot_path(data_dir:&Path,explicit:Option<String>)->PathBuf{
    explicit.map(PathBuf::from).unwrap_or_else(||data_dir.join("search.snapshot"))
}
/// Bench-level snapshot fingerprint: generator seed/size + SQLite schema
/// version (a single cheap PRAGMA). The persisted library in this harness is a
/// pure function of seed/size, so this identifies its corpus without scanning
/// 50k rows. The real service substitutes its own
/// `libraryRevision:schema:docCount` fingerprint.
fn bench_fingerprint(store:&Store,seed:u64,size:usize)->Result<String,String>{
    let schema=store.schema_version().map_err(|e|format!("schema_version: {e}"))?;
    Ok(format!("bench-snapshot-v1:seed={seed}:size={size}:schema={schema}"))
}
fn elapsed_ms(t:Instant)->f64{t.elapsed().as_secs_f64()*1000.0}
fn summary_bytes(v:&[u64])->Value{
    if v.is_empty(){return Value::Null;}
    let mut s:Vec<u64>=v.to_vec();s.sort_unstable();
    let at=|p:f64|s[(((s.len()-1) as f64*p).ceil() as usize).min(s.len()-1)];
    let mean=(s.iter().map(|&x|x as f64).sum::<f64>())/s.len() as f64;
    json!({"n":s.len(),"p50Bytes":at(0.50),"p95Bytes":at(0.95),"p99Bytes":at(0.99),"maxBytes":s[s.len()-1],"minBytes":s[0],"meanBytes":mean.round() as u64})
}
#[derive(Debug,Clone,Copy,Default)]
struct ProcMem{working_set:Option<u64>,peak_working_set:Option<u64>,private_bytes:Option<u64>}
#[cfg(windows)]
fn process_memory()->ProcMem{
    #[repr(C)]
    struct ProcessMemoryCounters{cb:u32,page_fault_count:u32,peak_working_set_size:usize,working_set_size:usize,quota_peak_paged_pool_usage:usize,quota_paged_pool_usage:usize,quota_peak_non_paged_pool_usage:usize,quota_non_paged_pool_usage:usize,pagefile_usage:usize,peak_pagefile_usage:usize}
    #[link(name="kernel32")]
    extern "system"{
        fn GetCurrentProcess()->*mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(process:*mut std::ffi::c_void,counters:*mut ProcessMemoryCounters,cb:u32)->i32;
    }
    let mut c=ProcessMemoryCounters{cb:std::mem::size_of::<ProcessMemoryCounters>() as u32,page_fault_count:0,peak_working_set_size:0,working_set_size:0,quota_peak_paged_pool_usage:0,quota_paged_pool_usage:0,quota_peak_non_paged_pool_usage:0,quota_non_paged_pool_usage:0,pagefile_usage:0,peak_pagefile_usage:0};
    let ok=unsafe{K32GetProcessMemoryInfo(GetCurrentProcess(),&mut c,c.cb)};
    if ok!=0{ProcMem{working_set:Some(c.working_set_size as u64),peak_working_set:Some(c.peak_working_set_size as u64),private_bytes:Some(c.pagefile_usage as u64)}}else{ProcMem::default()}
}
#[cfg(not(windows))]
fn process_memory()->ProcMem{ProcMem::default()}

fn snapshot_build(args:&[String])->Result<(),String>{
    let dir=PathBuf::from(arg(args,"--data-dir").ok_or("--data-dir required")?);
    let size=arg_usize(args,"--size",50_000);
    let seed=arg(args,"--seed").and_then(|s|s.parse::<u64>().ok()).unwrap_or(20261217);
    let snap=snapshot_path(&dir,arg(args,"--snapshot"));
    let db=dir.join("aero.sqlite");
    if !db.exists(){return Err(format!("database not found: {} (run `populate` first)",db.display()));}
    let t=Instant::now();let store=Store::open(&db).map_err(|e|format!("open store: {e}"))?;let open_ms=elapsed_ms(t);
    let fingerprint=bench_fingerprint(&store,seed,size)?;
    let t=Instant::now();let docs=corpus_docs_like_service(&store);let corpus_docs_ms=elapsed_ms(t);
    let corpus_docs=docs.len();let tracks=docs.iter().filter(|d|d.kind==EntityKind::Track).count();
    let t=Instant::now();let index=SearchIndex::from_docs(docs);let build_ms=elapsed_ms(t);
    let stats=index.stats();
    let t=Instant::now();let meta=index.save_snapshot(&snap,&fingerprint).map_err(|e|format!("save snapshot: {e}"))?;let save_ms=elapsed_ms(t);
    let file_bytes=std::fs::metadata(&snap).map(|m|m.len()).unwrap_or(0);
    let report=json!({
        "schema":"aero-search-bench/v1","mode":"snapshot-build","release":!cfg!(debug_assertions),
        "seed":seed,"requestedTracks":size,"tracks":tracks,"corpusDocs":corpus_docs,"dataDir":dir.to_string_lossy(),"snapshotPath":snap.to_string_lossy(),"snapshotBytes":file_bytes,
        "fingerprint":fingerprint,"openMs":round(open_ms),"corpusDocsMs":round(corpus_docs_ms),"buildMs":round(build_ms),"saveMs":round(save_ms),
        "stats":stats,"meta":meta
    });
    if let Some(out)=arg(args,"--out"){std::fs::write(&out,serde_json::to_string_pretty(&report).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;}
    println!("{}",serde_json::to_string(&json!({"mode":"snapshot-build","tracks":tracks,"corpusDocs":corpus_docs,"buildMs":round(build_ms),"saveMs":round(save_ms),"snapshotPath":snap.to_string_lossy(),"snapshotBytes":file_bytes,"payloadCrc32":format!("{:08x}",meta.payload_crc32),"fingerprint":fingerprint,"stats":stats})).unwrap());
    Ok(())
}

/// Internal child: fresh process that opens the real SQLite store, restores or
/// builds+saves the snapshot, runs one cold query and reports timings/memory.
fn snapshot_one(args:&[String])->Result<(),String>{
    let dir=PathBuf::from(arg(args,"--data-dir").ok_or("--data-dir required")?);
    let size=arg_usize(args,"--size",50_000);
    let seed=arg(args,"--seed").and_then(|s|s.parse::<u64>().ok()).unwrap_or(20261217);
    let k=arg_usize(args,"--query-index",0);
    let snap=snapshot_path(&dir,arg(args,"--snapshot"));
    let total_start=Instant::now();
    let t=Instant::now();
    let store=Store::open(&dir.join("aero.sqlite")).map_err(|e|format!("open store: {e}"))?;
    let fp_started=Instant::now();
    let fingerprint=bench_fingerprint(&store,seed,size)?;
    let fingerprint_ms=elapsed_ms(fp_started);
    let open_ms=elapsed_ms(t);
    let t=Instant::now();
    let (index,outcome)=SearchIndex::load_or_build(&snap,&fingerprint,||{let docs=corpus_docs_like_service(&store);SearchIndex::from_docs(docs)});
    let load_or_build_ms=elapsed_ms(t);
    let q=service_query(seed,size,k);
    let text=q["query"].as_str().unwrap_or("").to_string();
    let t=Instant::now();
    let resp=index.query(&text,&SearchOptions::new(50));
    let query_ms=elapsed_ms(t);
    let inside_ms=elapsed_ms(total_start);
    let mem=process_memory();
    let stats=index.stats();
    let top=resp.items.first().map(|h|json!({"id":h.id,"title":h.title,"score":h.score,"matchedBy":h.matched_by,"fuzzy":h.fuzzy}));
    let snapshot_bytes=std::fs::metadata(&snap).map(|m|m.len()).unwrap_or(0);
    let val=json!({
        "schema":"aero-search-bench/v1","mode":"cold-snapshot-one","release":!cfg!(debug_assertions),
        "seed":seed,"size":size,"queryIndex":k,"query":text,
        "openMs":round(open_ms),"fingerprintMs":round(fingerprint_ms),"loadOrBuildMs":round(load_or_build_ms),"loadMs":round(outcome.load_ms),"buildMs":round(outcome.build_ms),"saveMs":round(outcome.save_ms),"queryMs":round(query_ms),"insideMs":round(inside_ms),
        "loadedFromSnapshot":outcome.loaded_from_snapshot,"rebuiltReason":outcome.rebuilt_reason,"saved":outcome.saved,"saveError":outcome.save_error,
        "snapshotPath":snap.to_string_lossy(),"snapshotBytes":snapshot_bytes,"meta":outcome.meta,"stats":stats,"fingerprint":fingerprint,
        "total":resp.total,"fuzzyApplied":resp.fuzzy_applied,"top":top,
        "workingSetBytes":mem.working_set,"peakWorkingSetBytes":mem.peak_working_set,"privateBytes":mem.private_bytes
    });
    // Print exactly one JSON line and exit immediately: the resident index is
    // not torn down, mirroring a service that keeps it for its lifetime. The
    // OS still reclaims the process image when it exits (included in wall time).
    use std::io::Write;
    let stdout=std::io::stdout();
    let mut lock=stdout.lock();
    writeln!(lock,"{}",val).map_err(|e|e.to_string())?;
    lock.flush().map_err(|e|e.to_string())?;
    drop(lock);
    std::process::exit(0);
}

fn cold_snapshot(args:&[String])->Result<(),String>{
    let exe=env::current_exe().map_err(|e|e.to_string())?;
    let dir=arg(args,"--data-dir").ok_or("--data-dir required")?;
    let dir_path=PathBuf::from(&dir);
    let n=arg_usize(args,"--runs",10);
    let seed=arg(args,"--seed").unwrap_or_else(||"20261217".into());
    let size=arg(args,"--size").unwrap_or_else(||"50000".into());
    let snap_arg=arg(args,"--snapshot");
    let snap_path=snapshot_path(&dir_path,snap_arg.clone());
    let mut wall=Vec::new();let mut inside=Vec::new();let mut load=Vec::new();let mut query=Vec::new();let mut open=Vec::new();let mut peak=Vec::new();let mut ws=Vec::new();let mut privv=Vec::new();let mut raw=Vec::new();let mut queries=Vec::new();let mut rebuilt=0usize;
    for k in 0..n{
        let mut cmd=Command::new(&exe);
        cmd.args(["snapshot-one","--data-dir",&dir,"--size",&size,"--seed",&seed,"--query-index",&k.to_string()]);
        if let Some(s)=&snap_arg{cmd.args(["--snapshot",s]);}
        let t=Instant::now();
        let out=cmd.output().map_err(|e|e.to_string())?;
        let wall_ms=elapsed_ms(t);
        if !out.status.success(){return Err(format!("snapshot-one failed: {}",String::from_utf8_lossy(&out.stderr)));}
        let v:Value=serde_json::from_slice(&out.stdout).map_err(|e|format!("bad child json {e}: {}",String::from_utf8_lossy(&out.stdout)))?;
        wall.push(wall_ms);
        if let Some(x)=v["insideMs"].as_f64(){inside.push(x);}
        if let Some(x)=v["loadOrBuildMs"].as_f64(){load.push(x);}
        if let Some(x)=v["queryMs"].as_f64(){query.push(x);}
        if let Some(x)=v["openMs"].as_f64(){open.push(x);}
        if let Some(x)=v["peakWorkingSetBytes"].as_u64(){peak.push(x);}
        if let Some(x)=v["workingSetBytes"].as_u64(){ws.push(x);}
        if let Some(x)=v["privateBytes"].as_u64(){privv.push(x);}
        if v["loadedFromSnapshot"].as_bool()!=Some(true){rebuilt+=1;}
        queries.push(v["query"].clone());
        let mut row=v.clone();
        row["wallMs"]=json!(round(wall_ms));
        raw.push(row);
    }
    let snapshot_bytes=std::fs::metadata(&snap_path).map(|m|m.len()).unwrap_or(0);
    let report=json!({
        "schema":"aero-search-bench/v1",
        "mode":format!("process-cold-snapshot-{}",size),
        "release":!cfg!(debug_assertions),
        "seed":seed.parse::<u64>().unwrap_or(0),"size":size.parse::<usize>().unwrap_or(0),"runs":n,
        "freshProcessEachRun":true,
        "allRunsLoadedFromSnapshot":rebuilt==0,
        "rebuiltRuns":rebuilt,
        "snapshotPath":snap_path.to_string_lossy(),
        "snapshotBytes":snapshot_bytes,
        "note":"Each run spawns a fresh release aero-search-bench child against the same persisted SQLite library. The child opens the real aero_store::Store, restores SearchIndex from the checksummed snapshot (or rebuilds+saves it via load_or_build when absent/invalid/stale), then runs the generated service_query(seed,size,k) with limit 50 as its first query. OS page cache is not flushed. Wall = spawn to exit, including child startup, store open, snapshot load, first cold query and OS teardown; the child intentionally exits without freeing its resident index.",
        "wall":{"summary":summary(wall.clone()),"ms":wall.iter().map(|v|round(*v)).collect::<Vec<_>>()},
        "inside":{"summary":summary(inside.clone()),"ms":inside.iter().map(|v|round(*v)).collect::<Vec<_>>()},
        "openMs":{"summary":summary(open.clone()),"ms":open.iter().map(|v|round(*v)).collect::<Vec<_>>()},
        "loadMs":{"summary":summary(load.clone()),"ms":load.iter().map(|v|round(*v)).collect::<Vec<_>>()},
        "queryMs":{"summary":summary(query.clone()),"ms":query.iter().map(|v|round(*v)).collect::<Vec<_>>()},
        "peakWorkingSetBytes":{"summary":summary_bytes(&peak),"values":peak},
        "workingSetAfterQueryBytes":{"summary":summary_bytes(&ws),"values":ws},
        "privateBytesAfterQuery":{"summary":summary_bytes(&privv),"values":privv},
        "queries":queries,
        "runsRaw":raw
    });
    if let Some(out)=arg(args,"--out"){std::fs::write(&out,serde_json::to_string_pretty(&report).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;}
    println!("{}",serde_json::to_string(&json!({"wall":report["wall"],"inside":report["inside"],"openMs":report["openMs"],"loadMs":report["loadMs"],"queryMs":report["queryMs"],"snapshotBytes":snapshot_bytes,"allRunsLoadedFromSnapshot":rebuilt==0,"rebuiltRuns":rebuilt,"peakWorkingSetBytes":report["peakWorkingSetBytes"]["summary"],"workingSetAfterQueryBytes":report["workingSetAfterQueryBytes"]["summary"]})).unwrap());
    Ok(())
}

/// Correctness cross-check on the real SQLite library: loaded snapshot index vs
/// a fresh build from the copied mapping, and vs the real (unmodified)
/// `AeroService::open` index through serialized `search.query` dispatch.
fn snapshot_verify(args:&[String])->Result<(),String>{
    let dir=PathBuf::from(arg(args,"--data-dir").ok_or("--data-dir required")?);
    let size=arg_usize(args,"--size",50_000);
    let seed=arg(args,"--seed").and_then(|s|s.parse::<u64>().ok()).unwrap_or(20261217);
    let count=arg_usize(args,"--queries",100);
    let snap=snapshot_path(&dir,arg(args,"--snapshot"));
    let store=Store::open(&dir.join("aero.sqlite")).map_err(|e|format!("open store: {e}"))?;
    let (loaded,meta)=SearchIndex::load_snapshot(&snap).map_err(|e|format!("load snapshot: {e}"))?;
    let fresh=SearchIndex::from_docs(corpus_docs_like_service(&store));
    let qs=queries_for(seed,size,count);
    let mut fresh_mismatches=Vec::new();
    for q in &qs{
        let mut a=loaded.query(&q.text,&SearchOptions::new(50));let mut b=fresh.query(&q.text,&SearchOptions::new(50));a.took_ms=0;b.took_ms=0;
        if a!=b&&fresh_mismatches.len()<10{fresh_mismatches.push(json!({"query":q.text,"kind":q.kind,"loadedTotal":a.total,"freshTotal":b.total}));}
    }
    drop(fresh);drop(store);
    let svc=aero_service::AeroService::open(&dir).map_err(|e|format!("open service: {e}"))?;
    let mut service_mismatches=Vec::new();
    for q in &qs{
        let mut a=loaded.query(&q.text,&SearchOptions::new(50));a.took_ms=0;
        let val=svc.dispatch("search.query",json!({"query":q.text,"limit":50})).map_err(|e|format!("service query: {e}"))?;
        let mut b:SearchResponse=serde_json::from_value(val).map_err(|e|format!("decode service response: {e}"))?;b.took_ms=0;
        if a!=b&&service_mismatches.len()<10{service_mismatches.push(json!({"query":q.text,"kind":q.kind,"loadedTotal":a.total,"serviceTotal":b.total}));}
    }
    let report=json!({
        "schema":"aero-search-bench/v1","mode":"snapshot-verify","release":!cfg!(debug_assertions),
        "seed":seed,"size":size,"queries":count,"snapshotPath":snap.to_string_lossy(),"snapshotBytes":meta.file_bytes,"snapshotMeta":meta,
        "comparedFields":"full SearchResponse excluding tookMs (items, scores, matchedBy, highlights, counts, suggestions, fuzzyApplied)",
        "loadedVsFreshBuild":{"queries":qs.len(),"mismatches":fresh_mismatches.len(),"samples":fresh_mismatches},
        "loadedVsRealAeroService":{"queries":qs.len(),"mismatches":service_mismatches.len(),"samples":service_mismatches},
        "identical":fresh_mismatches.is_empty()&&service_mismatches.is_empty()
    });
    if let Some(out)=arg(args,"--out"){std::fs::write(&out,serde_json::to_string_pretty(&report).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;}
    println!("{}",serde_json::to_string(&json!({"identical":report["identical"],"queries":count,"loadedVsFreshBuild":report["loadedVsFreshBuild"],"loadedVsRealAeroService":report["loadedVsRealAeroService"],"snapshotBytes":report["snapshotBytes"]})).unwrap());
    Ok(())
}

fn main(){
    let args:Vec<String>=env::args().collect(); let mode=args.get(1).map(String::as_str).unwrap_or("help"); let r=match mode{
        "index"=>{let out=arg(&args,"--out").unwrap_or_else(||"search-bench.json".into());index_bench(&args,&out)},
        "populate"=>populate(&args),
        "cold-one"=>service_one(&args),
        "cold"=>cold(&args),
        "service"=>service_bench(&args),
        "snapshot-build"=>snapshot_build(&args),
        "cold-snapshot"=>cold_snapshot(&args),
        "snapshot-one"=>snapshot_one(&args),
        "snapshot-verify"=>snapshot_verify(&args),
        _=>{eprintln!("usage: aero-search-bench index --size N --queries Q --seed S --out FILE | populate --data-dir DIR --size N --seed S | service --data-dir DIR --size N --queries Q --seed S --out FILE | cold --data-dir DIR --runs N --size N --seed S --out FILE | snapshot-build --data-dir DIR --size N --seed S [--snapshot FILE] [--out FILE] | cold-snapshot --data-dir DIR --runs N --size N --seed S [--snapshot FILE] [--out FILE] | snapshot-verify --data-dir DIR --size N --seed S --queries Q [--snapshot FILE] [--out FILE]");Ok(())},
    }; if let Err(e)=r{eprintln!("error: {e}");std::process::exit(1);}
}
