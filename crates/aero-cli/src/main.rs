//! `aero` — command-line client for the Aero Music daemon.

use std::path::Path;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use aero_cli::{
    abs_path, artists_str, connect_and_ping, ensure_daemon, fmt_mmss, mode_label, normalize_mode,
    parse_seek, read_runtime, status_icon, CliError, Client,
};
use aero_core::APP_VERSION;
use aero_service::{default_data_dir, runtime_file};

fn main() {
    std::process::exit(real_main());
}

fn real_main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut data_dir_arg: Option<std::path::PathBuf> = None;
    let mut json = false;
    let mut rest: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--data-dir" => {
                i += 1;
                if i < args.len() {
                    data_dir_arg = Some(std::path::PathBuf::from(&args[i]));
                }
            }
            "--json" => json = true,
            "-V" | "--version" => {
                println!("aero {APP_VERSION}");
                return 0;
            }
            other => rest.push(other.to_string()),
        }
        i += 1;
    }
    let data_dir = data_dir_arg.unwrap_or_else(default_data_dir);

    match dispatch(&data_dir, json, &rest) {
        Ok(()) => 0,
        Err(e) => {
            e.report();
            e.exit_code()
        }
    }
}

fn dispatch(data_dir: &Path, json: bool, tokens: &[String]) -> Result<(), CliError> {
    if tokens.is_empty() {
        return cmd_status(data_dir, json);
    }
    let cmd = tokens[0].as_str();
    let args = &tokens[1..];
    match cmd {
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        "status" => cmd_status(data_dir, json),
        "play" => cmd_play(data_dir, json, args),
        "pause" => playback_cmd(data_dir, json, "playback.pause", json!({})),
        "resume" => playback_cmd(data_dir, json, "playback.resume", json!({})),
        "toggle" => playback_cmd(data_dir, json, "playback.toggle", json!({})),
        "stop" => playback_cmd(data_dir, json, "playback.stop", json!({})),
        "next" => playback_cmd(data_dir, json, "playback.next", json!({})),
        "prev" => playback_cmd(data_dir, json, "playback.prev", json!({})),
        "seek" => cmd_seek(data_dir, json, args),
        "volume" => cmd_volume(data_dir, json, args),
        "mute" => cmd_mute(data_dir, json, args),
        "mode" => cmd_mode(data_dir, json, args),
        "queue" => cmd_queue(data_dir, json, args),
        "add" => cmd_import_queue(data_dir, json, args, "queue.add"),
        "playnext" => cmd_import_queue(data_dir, json, args, "queue.playNext"),
        "remove" => cmd_remove(data_dir, json, args),
        "move" => cmd_move(data_dir, json, args),
        "clear" => queue_cmd(data_dir, json, "queue.clear", json!({})),
        "undo" => queue_cmd(data_dir, json, "queue.undo", json!({})),
        "jump" => cmd_jump(data_dir, json, args),
        "scan" => cmd_scan(data_dir, json, args),
        "roots" => cmd_roots(data_dir, json),
        "search" => cmd_search(data_dir, json, args),
        "tracks" => cmd_tracks(data_dir, json, args),
        "albums" => cmd_albums(data_dir, json),
        "artists" => cmd_artists(data_dir, json),
        "favorite" => cmd_favorite(data_dir, json, args, true),
        "unfavorite" => cmd_favorite(data_dir, json, args, false),
        "favorites" => cmd_favorites(data_dir, json),
        "history" => cmd_history(data_dir, json, args),
        "radio" => cmd_radio(data_dir, json, args),
        "playlists" => cmd_playlists(data_dir, json),
        "playlist" => cmd_playlist(data_dir, json, args),
        "raw" => cmd_raw(data_dir, json, args),
        "capabilities" => cmd_capabilities(data_dir, json),
        "repl" => cmd_repl(data_dir, json),
        "daemon" => cmd_daemon(data_dir, json, args),
        // Offline recovery / diagnostics: these deliberately do NOT auto-start or contact the daemon.
        "recover" | "restore" | "backups" | "integrity" => cmd_store_offline(data_dir, json, cmd, args),
        other => Err(CliError::Usage(format!("未知命令: {other}"))),
    }
}

/// Check whether a live daemon listed in `runtime.json` is actually alive.
/// A stale `runtime.json` left behind by a killed/crashed process does not block
/// offline recovery (`recover` / `restore`).
fn is_live_daemon_running(data_dir: &Path) -> bool {
    let rt_path = runtime_file(data_dir);
    if !rt_path.exists() {
        return false;
    }
    if let Ok(rt) = read_runtime(data_dir) {
        if let Ok(mut client) = Client::connect(rt.port, &rt.token) {
            if client.authenticate().is_ok() && client.request("app.ping", json!({})).is_ok() {
                return true;
            }
        }
    }
    let _ = std::fs::remove_file(&rt_path);
    false
}

/// Offline data-resilience commands that work even when the daemon cannot open
/// the database (corruption recovery). They never start a daemon process.
fn cmd_store_offline(data_dir: &Path, json: bool, cmd: &str, args: &[String]) -> Result<(), CliError> {
    let db_path = data_dir.join("aero.sqlite");
    let backups_dir = data_dir.join("backups");
    let map_err = |e: aero_store::StoreError| CliError::Protocol { code: "storage_error".into(), message: e.to_string() };
    let value: Value = match cmd {
        "backups" => {
            let items = aero_store::Store::list_backups(&backups_dir).map_err(map_err)?;
            json!({"items": items, "total": items.len(), "backupsDir": backups_dir.to_string_lossy()})
        }
        "integrity" => {
            let store = aero_store::Store::open(&db_path).map_err(map_err)?;
            serde_json::to_value(store.integrity_check().map_err(map_err)?).map_err(|e| CliError::Protocol { code: "internal".into(), message: e.to_string() })?
        }
        "recover" => {
            if is_live_daemon_running(data_dir) { return Err(CliError::Usage("a daemon appears to be running for this data dir; run `aero daemon stop` first".into())); }
            let report = aero_store::Store::recover_from_latest_backup(&db_path, &backups_dir).map_err(map_err)?;
            serde_json::to_value(report).map_err(|e| CliError::Protocol { code: "internal".into(), message: e.to_string() })?
        }
        "restore" => {
            let id = args.first().ok_or_else(|| CliError::Usage("用法: aero [--data-dir DIR] restore <backupId>（先用 backups 列出可用备份）".into()))?;
            if is_live_daemon_running(data_dir) { return Err(CliError::Usage("a daemon appears to be running for this data dir; run `aero daemon stop` first".into())); }
            let report = aero_store::Store::restore_backup(&db_path, &backups_dir, id).map_err(map_err)?;
            serde_json::to_value(report).map_err(|e| CliError::Protocol { code: "internal".into(), message: e.to_string() })?
        }
        _ => return Err(CliError::Usage(format!("unknown offline store command: {cmd}"))),
    };
    if json { println!("{}", serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string())); } else { println!("{}", pretty(&value)); }
    Ok(())
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

fn print_help() {
    println!(
        "aero {APP_VERSION} — Aero Music 命令行客户端\n\n\
         用法: aero [--data-dir <dir>] [--json] <命令> [参数...]\n\n\
         命令:\n\
           status                显示播放状态（默认命令）\n\
           play [paths...]       播放（无路径=继续播放，有路径=导入后播放）\n\
           pause / resume / toggle / stop / next / prev\n\
           seek <ms|mm:ss|hh:mm:ss>\n\
           volume <0-100|+N|-N>\n\
           mute [on|off]\n\
           mode <sequential|repeatAll|repeatOne|shuffle>\n\
           queue                 显示队列\n\
           add <paths...>        追加到队列末尾\n\
           playnext <paths...>   插播到下一首\n\
           remove <index> / move <from> <to> / clear / undo / jump <index>\n\
           scan <dir> [--full] [--no-wait]\n\
           roots                 列出授权目录\n\
           search <query> [--limit N]\n\
           tracks [--limit N] / albums / artists\n\
           favorite <trackId> / unfavorite <trackId> / favorites\n\
           history [--limit N]\n\
           radio <library|favorites> [--limit N]\n\
           playlists\n\
           playlist create <name> | show <id> | add <id> <trackId...> | remove <id> <position> | delete <id>\n\
           raw <method> [json]   直接调用协议方法\n\
           capabilities          显示能力声明\n\
           repl                  交互式命令行\n\
           daemon start|stop|status\n\
           help                  显示帮助\n\
           --version             显示版本"
    );
}

fn cmd_status(data_dir: &Path, json: bool) -> Result<(), CliError> {
    let mut c = ensure_daemon(data_dir)?;
    let state = c.request("app.getState", json!({}))?;
    print_status(&state, json);
    Ok(())
}

fn playback_cmd(data_dir: &Path, json: bool, method: &str, params: Value) -> Result<(), CliError> {
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request(method, params)?;
    print_playback(&r, json);
    Ok(())
}

fn queue_cmd(data_dir: &Path, json: bool, method: &str, params: Value) -> Result<(), CliError> {
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request(method, params)?;
    print_queue(&r, json);
    Ok(())
}

// ------------------------------------------------------------------ commands

fn cmd_play(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let paths: Vec<String> = args
        .iter()
        .filter(|a| !a.starts_with("--"))
        .map(|p| abs_path(p))
        .collect::<Result<_, _>>()?;
    let mut c = ensure_daemon(data_dir)?;
    if paths.is_empty() {
        let r = c.request("playback.play", json!({}))?;
        print_playback(&r, json);
    } else {
        let imported = c.request("library.importFiles", json!({"paths": paths}))?;
        warn_failed(&imported);
        let ids = track_ids(&imported);
        if ids.is_empty() {
            return Err(CliError::Usage("没有可播放的曲目".into()));
        }
        let r = c.request("playback.play", json!({"trackIds": ids}))?;
        print_playback(&r, json);
    }
    Ok(())
}

fn cmd_import_queue(
    data_dir: &Path,
    json: bool,
    args: &[String],
    method: &str,
) -> Result<(), CliError> {
    let paths: Vec<String> = args
        .iter()
        .filter(|a| !a.starts_with("--"))
        .map(|p| abs_path(p))
        .collect::<Result<_, _>>()?;
    if paths.is_empty() {
        return Err(CliError::Usage("需要至少一个路径".into()));
    }
    let mut c = ensure_daemon(data_dir)?;
    let imported = c.request("library.importFiles", json!({"paths": paths}))?;
    warn_failed(&imported);
    let ids = track_ids(&imported);
    if ids.is_empty() {
        return Err(CliError::Usage("没有可导入的曲目".into()));
    }
    let r = c.request(method, json!({"trackIds": ids}))?;
    print_queue(&r, json);
    Ok(())
}

fn cmd_seek(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let s = args
        .first()
        .ok_or_else(|| CliError::Usage("seek 需要时间参数".into()))?;
    let ms = parse_seek(s)?;
    playback_cmd(data_dir, json, "playback.seek", json!({"positionMs": ms}))
}

fn cmd_volume(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let arg = args
        .first()
        .ok_or_else(|| CliError::Usage("volume 需要参数".into()))?;
    let mut c = ensure_daemon(data_dir)?;
    let volume = if arg.starts_with('+') || arg.starts_with('-') {
        let sign = if arg.starts_with('-') { -1.0 } else { 1.0 };
        let delta: f64 = arg[1..]
            .parse()
            .map_err(|_| CliError::Usage(format!("无效音量: {arg}")))?;
        let state = c.request("app.getState", json!({}))?;
        let cur = state
            .get("playback")
            .and_then(|p| p.get("volume"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        (cur + sign * delta / 100.0).clamp(0.0, 1.0)
    } else {
        let n: u32 = arg
            .parse()
            .map_err(|_| CliError::Usage(format!("无效音量: {arg}")))?;
        if n > 100 {
            return Err(CliError::Usage("音量范围 0-100".into()));
        }
        n as f64 / 100.0
    };
    let r = c.request("playback.setVolume", json!({"volume": volume}))?;
    print_playback(&r, json);
    Ok(())
}

fn cmd_mute(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let mut c = ensure_daemon(data_dir)?;
    let muted = match args.first().map(|s| s.as_str()) {
        None => {
            let state = c.request("app.getState", json!({}))?;
            !state
                .get("playback")
                .and_then(|p| p.get("muted"))
                .and_then(|m| m.as_bool())
                .unwrap_or(false)
        }
        Some("on") => true,
        Some("off") => false,
        Some(other) => {
            return Err(CliError::Usage(format!("mute 参数应为 on/off，收到: {other}")));
        }
    };
    let r = c.request("playback.setMuted", json!({"muted": muted}))?;
    print_playback(&r, json);
    Ok(())
}

fn cmd_mode(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let s = args
        .first()
        .ok_or_else(|| CliError::Usage("mode 需要参数".into()))?;
    let m = normalize_mode(s)?;
    playback_cmd(data_dir, json, "playback.setMode", json!({"mode": m}))
}

fn cmd_queue(data_dir: &Path, json: bool, _args: &[String]) -> Result<(), CliError> {
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request("queue.get", json!({}))?;
    print_queue(&r, json);
    Ok(())
}

fn cmd_remove(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let idx = parse_u32_arg(args, "remove")?;
    queue_cmd(data_dir, json, "queue.remove", json!({"index": idx}))
}

fn cmd_jump(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let idx = parse_u32_arg(args, "jump")?;
    queue_cmd(data_dir, json, "queue.jump", json!({"index": idx}))
}

fn cmd_move(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let from: u32 = args
        .get(0)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Usage("move 需要 from 索引".into()))?;
    let to: u32 = args
        .get(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Usage("move 需要 to 索引".into()))?;
    queue_cmd(data_dir, json, "queue.move", json!({"from": from, "to": to}))
}

fn cmd_scan(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let mut dir: Option<&str> = None;
    let mut full = false;
    let mut no_wait = false;
    for a in args {
        match a.as_str() {
            "--full" => full = true,
            "--no-wait" => no_wait = true,
            _ if dir.is_none() => dir = Some(a),
            _ => {}
        }
    }
    let dir = dir.ok_or_else(|| CliError::Usage("scan 需要目录".into()))?;
    let dir_abs = abs_path(dir)?;
    let mut c = ensure_daemon(data_dir)?;
    let _ = c.request("library.addRoot", json!({"path": dir_abs}))?;
    let res = c.request("library.scan", json!({"full": full}))?;
    if no_wait {
        if json {
            println!("{}", pretty(&res));
        } else {
            println!("已开始扫描 jobId={}", res.get("jobId").and_then(|j| j.as_str()).unwrap_or(""));
        }
        return Ok(());
    }
    poll_scan(&mut c, json)
}

fn cmd_roots(data_dir: &Path, json: bool) -> Result<(), CliError> {
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request("library.listRoots", json!({}))?;
    if json {
        println!("{}", pretty(&r));
        return Ok(());
    }
    match r.get("items").and_then(|i| i.as_array()) {
        Some(arr) if !arr.is_empty() => {
            for f in arr {
                let path = f.get("path").and_then(|p| p.as_str()).unwrap_or("");
                let status = f.get("status").and_then(|s| s.as_str()).unwrap_or("");
                let n = f.get("trackCount").and_then(|t| t.as_u64()).unwrap_or(0);
                println!("{}  [{}]  {} 首", path, status, n);
            }
        }
        _ => println!("暂无授权目录"),
    }
    Ok(())
}

fn cmd_search(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let query = args
        .first()
        .ok_or_else(|| CliError::Usage("search 需要关键词".into()))?;
    let mut params = json!({"query": query});
    if let Some(l) = opt_limit(args) {
        params["limit"] = json!(l);
    }
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request("library.search", params)?;
    if json {
        println!("{}", pretty(&r));
        return Ok(());
    }
    print_track_list(r.get("items").and_then(|i| i.as_array()));
    Ok(())
}

fn cmd_tracks(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let mut params = json!({});
    if let Some(l) = opt_limit(args) {
        params["limit"] = json!(l);
    }
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request("library.listTracks", params)?;
    if json {
        println!("{}", pretty(&r));
        return Ok(());
    }
    print_track_list(r.get("items").and_then(|i| i.as_array()));
    Ok(())
}

fn cmd_albums(data_dir: &Path, json: bool) -> Result<(), CliError> {
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request("library.listAlbums", json!({}))?;
    if json {
        println!("{}", pretty(&r));
        return Ok(());
    }
    match r.get("items").and_then(|i| i.as_array()) {
        Some(arr) if !arr.is_empty() => {
            for a in arr {
                let name = a.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let artist = a.get("albumArtist").and_then(|n| n.as_str()).unwrap_or("");
                let n = a.get("trackCount").and_then(|t| t.as_u64()).unwrap_or(0);
                if artist.is_empty() {
                    println!("{}  {} 首", name, n);
                } else {
                    println!("{} — {}  {} 首", name, artist, n);
                }
            }
        }
        _ => println!("（空）"),
    }
    Ok(())
}

fn cmd_artists(data_dir: &Path, json: bool) -> Result<(), CliError> {
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request("library.listArtists", json!({}))?;
    if json {
        println!("{}", pretty(&r));
        return Ok(());
    }
    match r.get("items").and_then(|i| i.as_array()) {
        Some(arr) if !arr.is_empty() => {
            for a in arr {
                let name = a.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let albums = a.get("albumCount").and_then(|t| t.as_u64()).unwrap_or(0);
                let tracks = a.get("trackCount").and_then(|t| t.as_u64()).unwrap_or(0);
                println!("{}  专辑 {} 张  曲目 {} 首", name, albums, tracks);
            }
        }
        _ => println!("（空）"),
    }
    Ok(())
}

fn cmd_favorite(data_dir: &Path, json: bool, args: &[String], fav: bool) -> Result<(), CliError> {
    let id = args
        .first()
        .ok_or_else(|| CliError::Usage("需要 trackId".into()))?;
    let method = if fav { "favorites.add" } else { "favorites.remove" };
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request(method, json!({"trackId": id}))?;
    if json {
        println!("{}", pretty(&r));
    } else if fav {
        println!("已收藏 {}", id);
    } else {
        println!("已取消收藏 {}", id);
    }
    Ok(())
}

fn cmd_favorites(data_dir: &Path, json: bool) -> Result<(), CliError> {
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request("favorites.list", json!({"limit": 200}))?;
    if json {
        println!("{}", pretty(&r));
        return Ok(());
    }
    print_track_list(r.get("items").and_then(|i| i.as_array()));
    Ok(())
}

fn cmd_history(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let mut params = json!({});
    if let Some(l) = opt_limit(args) {
        params["limit"] = json!(l);
    }
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request("history.list", params)?;
    if json {
        println!("{}", pretty(&r));
        return Ok(());
    }
    match r.get("items").and_then(|i| i.as_array()) {
        Some(arr) if !arr.is_empty() => {
            for h in arr {
                let id = h.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
                let track = h.get("track").unwrap_or(&Value::Null);
                let title = track.get("title").and_then(|v| v.as_str()).unwrap_or("（未知）");
                let artists = artists_str(track);
                let listened = h.get("listenedMs").and_then(|v| v.as_u64()).unwrap_or(0);
                let completed = h.get("completed").and_then(|v| v.as_bool()).unwrap_or(false);
                let done = if completed { " ✓" } else { "" };
                if artists.is_empty() {
                    println!("{}  {}  已听 {}{}", id, title, fmt_mmss(listened), done);
                } else {
                    println!("{}  {} — {}  已听 {}{}", id, title, artists, fmt_mmss(listened), done);
                }
            }
        }
        _ => println!("（空）"),
    }
    Ok(())
}

fn cmd_radio(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let kind = args
        .first()
        .ok_or_else(|| CliError::Usage("radio 需要 library|favorites".into()))?;
    if kind != "library" && kind != "favorites" {
        return Err(CliError::Usage("radio 类型应为 library|favorites".into()));
    }
    let mut params = json!({"kind": kind});
    if let Some(l) = opt_limit(args) {
        params["limit"] = json!(l);
    }
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request("radio.start", params)?;
    print_playback(&r, json);
    Ok(())
}

fn cmd_playlists(data_dir: &Path, json: bool) -> Result<(), CliError> {
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request("playlist.list", json!({}))?;
    if json {
        println!("{}", pretty(&r));
        return Ok(());
    }
    match r.get("items").and_then(|i| i.as_array()) {
        Some(arr) if !arr.is_empty() => {
            for p in arr {
                let name = p.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let n = p.get("trackCount").and_then(|t| t.as_u64()).unwrap_or(0);
                let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
                println!("{}  曲目 {} 首  id={}", name, n, id);
            }
        }
        _ => println!("暂无歌单"),
    }
    Ok(())
}

fn cmd_playlist(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let sub = args
        .first()
        .ok_or_else(|| CliError::Usage("playlist 需要子命令".into()))?;
    let mut c = ensure_daemon(data_dir)?;
    match sub.as_str() {
        "create" => {
            let name = args
                .get(1)
                .ok_or_else(|| CliError::Usage("playlist create 需要名称".into()))?;
            let r = c.request("playlist.create", json!({"name": name}))?;
            print_single(&r, json);
        }
        "show" => {
            let id = args
                .get(1)
                .ok_or_else(|| CliError::Usage("playlist show 需要 id".into()))?;
            let r = c.request("playlist.get", json!({"playlistId": id}))?;
            if json {
                println!("{}", pretty(&r));
            } else {
                let pl = r.get("playlist").unwrap_or(&Value::Null);
                let name = pl.get("name").and_then(|n| n.as_str()).unwrap_or("");
                println!("歌单: {}", name);
                if let Some(items) = r.get("items").and_then(|i| i.as_array()) {
                    for (i, it) in items.iter().enumerate() {
                        let track = it.get("track").unwrap_or(&Value::Null);
                        let title = track.get("title").and_then(|v| v.as_str()).unwrap_or("（未知）");
                        let artists = artists_str(track);
                        if artists.is_empty() {
                            println!("{:>3}  {}", i, title);
                        } else {
                            println!("{:>3}  {} — {}", i, title, artists);
                        }
                    }
                }
            }
        }
        "add" => {
            let id = args
                .get(1)
                .ok_or_else(|| CliError::Usage("playlist add 需要 id".into()))?;
            let track_ids: Vec<String> = args[2..].to_vec();
            if track_ids.is_empty() {
                return Err(CliError::Usage("playlist add 需要 trackId".into()));
            }
            let r = c.request(
                "playlist.addTracks",
                json!({"playlistId": id, "trackIds": track_ids}),
            )?;
            print_single(&r, json);
        }
        "remove" => {
            let id = args
                .get(1)
                .ok_or_else(|| CliError::Usage("playlist remove 需要 id".into()))?;
            let pos: u32 = args
                .get(2)
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| CliError::Usage("playlist remove 需要 position".into()))?;
            let r = c.request("playlist.removeItem", json!({"playlistId": id, "position": pos}))?;
            print_single(&r, json);
        }
        "delete" => {
            let id = args
                .get(1)
                .ok_or_else(|| CliError::Usage("playlist delete 需要 id".into()))?;
            let r = c.request("playlist.delete", json!({"playlistId": id}))?;
            print_single(&r, json);
        }
        other => return Err(CliError::Usage(format!("playlist 子命令无效: {other}"))),
    }
    Ok(())
}

fn cmd_raw(data_dir: &Path, json: bool, args: &[String]) -> Result<(), CliError> {
    let method = args
        .first()
        .ok_or_else(|| CliError::Usage("raw 需要方法名".into()))?;
    let params = match args.get(1) {
        Some(s) => serde_json::from_str::<Value>(s)
            .map_err(|e| CliError::Usage(format!("raw 参数 JSON 无效: {e}")))?,
        None => json!({}),
    };
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request(method, params)?;
    println!("{}", pretty(&r));
    let _ = json;
    Ok(())
}

fn cmd_capabilities(data_dir: &Path, json: bool) -> Result<(), CliError> {
    let mut c = ensure_daemon(data_dir)?;
    let r = c.request("app.getCapabilities", json!({}))?;
    if json {
        println!("{}", pretty(&r));
        return Ok(());
    }
    let api = r.get("apiVersion").and_then(|v| v.as_str()).unwrap_or("");
    let app = r.get("appVersion").and_then(|v| v.as_str()).unwrap_or("");
    let backend = r
        .get("audio")
        .and_then(|a| a.get("backend"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let shared = r
        .get("audio")
        .and_then(|a| a.get("sharedMode"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let device = r
        .get("audio")
        .and_then(|a| a.get("deviceName"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    println!("apiVersion {}  appVersion {}", api, app);
    println!("音频: {}  共享模式={}  设备={}", backend, shared, device);
    Ok(())
}

fn cmd_repl(data_dir: &Path, json: bool) -> Result<(), CliError> {
    use std::io::Write;
    let stdin = std::io::stdin();
    let mut line = String::new();
    loop {
        eprint!("aero> ");
        let _ = std::io::stderr().flush();
        line.clear();
        match stdin.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed == "exit" || trimmed == "quit" {
            break;
        }
        let toks = split_args(trimmed);
        if let Err(e) = dispatch(data_dir, json, &toks) {
            e.report();
        }
    }
    Ok(())
}

fn cmd_daemon(data_dir: &Path, _json: bool, args: &[String]) -> Result<(), CliError> {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("status");
    match sub {
        "status" => {
            match connect_and_ping(data_dir) {
                Ok(_) => {
                    let rt = read_runtime(data_dir)?;
                    println!("运行中 pid={} port={}", rt.pid, rt.port);
                }
                Err(_) => println!("未运行"),
            }
            Ok(())
        }
        "start" => {
            let _ = ensure_daemon(data_dir)?;
            let rt = read_runtime(data_dir)?;
            println!("已启动 pid={} port={}", rt.pid, rt.port);
            Ok(())
        }
        "stop" => {
            if let Ok(rt) = read_runtime(data_dir) {
                if let Ok(mut c) = Client::connect(rt.port, &rt.token) {
                    if c.authenticate().is_ok() {
                        let _ = c.request("app.shutdown", json!({}));
                    }
                }
                thread::sleep(Duration::from_millis(300));
            }
            let _ = std::fs::remove_file(runtime_file(data_dir));
            println!("已停止");
            Ok(())
        }
        other => Err(CliError::Usage(format!("daemon 子命令无效: {other}"))),
    }
}

// ------------------------------------------------------------------- polling

fn poll_scan(c: &mut Client, json: bool) -> Result<(), CliError> {
    let mut last_len = 0usize;
    loop {
        let st = c.request("library.scanStatus", json!({}))?;
        let running = st.get("running").and_then(|v| v.as_bool()).unwrap_or(false);
        if !json {
            if let Some(p) = st.get("progress").and_then(|v| v.as_object()) {
                let phase = p.get("phase").and_then(|v| v.as_str()).unwrap_or("");
                let scanned = p.get("scanned").and_then(|v| v.as_u64()).unwrap_or(0);
                let added = p.get("added").and_then(|v| v.as_u64()).unwrap_or(0);
                let msg = match p.get("total").and_then(|v| v.as_u64()) {
                    Some(t) => format!("\r扫描中… {phase} {scanned}/{t} 新增 {added}"),
                    None => format!("\r扫描中… {phase} {scanned} 新增 {added}"),
                };
                let pad = if msg.len() < last_len {
                    " ".repeat(last_len - msg.len())
                } else {
                    String::new()
                };
                eprint!("{msg}{pad}");
                last_len = msg.len();
            }
        }
        if !running && st.get("lastSummary").is_some() {
            if !json && last_len > 0 {
                eprintln!();
            }
            let summary = st.get("lastSummary").unwrap_or(&Value::Null);
            if json {
                println!("{}", pretty(summary));
            } else {
                print_scan_summary(summary);
            }
            break;
        }
        thread::sleep(Duration::from_millis(180));
    }
    Ok(())
}

// ---------------------------------------------------------------- printing

fn print_status(state: &Value, json: bool) {
    if json {
        println!("{}", pretty(state));
        return;
    }
    let playback = state.get("playback").unwrap_or(&Value::Null);
    let queue = state.get("queue").unwrap_or(&Value::Null);
    let status = playback.get("status").and_then(|v| v.as_str()).unwrap_or("stopped");
    let pos = playback.get("positionMs").and_then(|v| v.as_u64()).unwrap_or(0);
    let dur = playback.get("durationMs").and_then(|v| v.as_u64()).unwrap_or(0);
    let vol = playback.get("volume").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let muted = playback.get("muted").and_then(|v| v.as_bool()).unwrap_or(false);
    let mode = playback.get("mode").and_then(|v| v.as_str()).unwrap_or("sequential");
    let items = queue.get("items").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
    let cur_idx = queue.get("currentIndex").and_then(|v| v.as_u64());

    let cur_track = cur_idx
        .and_then(|i| queue.get("items").and_then(|v| v.get(i as usize)))
        .and_then(|it| it.get("track"));

    let head = match cur_track {
        Some(t) => {
            let title = t.get("title").and_then(|v| v.as_str()).unwrap_or("（未知）");
            let artists = artists_str(t);
            let ta = if artists.is_empty() {
                title.to_string()
            } else {
                format!("{title} — {artists}")
            };
            format!("{} {}", status_icon(status), ta)
        }
        None => match status {
            "playing" => "▶ （无曲目）".to_string(),
            "paused" => "⏸ （无曲目）".to_string(),
            "error" => "⚠ 播放错误".to_string(),
            _ => "⏹ 未播放".to_string(),
        },
    };
    let mute = if muted { "（静音）" } else { "" };
    let cur_pos = cur_idx.map(|i| format!("（第 {} 首）", i as usize + 1)).unwrap_or_default();
    println!(
        "{}  [{}/{}]  音量 {}%{}  模式 {}  队列 {} 首{}",
        head,
        fmt_mmss(pos),
        fmt_mmss(dur),
        (vol * 100.0).round() as u32,
        mute,
        mode_label(mode),
        items,
        cur_pos
    );
}

fn print_playback(v: &Value, json: bool) {
    if json {
        println!("{}", pretty(v));
        return;
    }
    let status = v.get("status").and_then(|s| s.as_str()).unwrap_or("stopped");
    let pos = v.get("positionMs").and_then(|s| s.as_u64()).unwrap_or(0);
    let dur = v.get("durationMs").and_then(|s| s.as_u64()).unwrap_or(0);
    let vol = v.get("volume").and_then(|s| s.as_f64()).unwrap_or(0.0);
    let muted = v.get("muted").and_then(|s| s.as_bool()).unwrap_or(false);
    let mode = v.get("mode").and_then(|s| s.as_str()).unwrap_or("sequential");
    let mute = if muted { "（静音）" } else { "" };
    println!(
        "{} {} / {}  音量 {}%{}  模式 {}",
        status_icon(status),
        fmt_mmss(pos),
        fmt_mmss(dur),
        (vol * 100.0).round() as u32,
        mute,
        mode_label(mode)
    );
}

fn print_queue(v: &Value, json: bool) {
    if json {
        println!("{}", pretty(v));
        return;
    }
    let items = v.get("items").and_then(|i| i.as_array());
    let cur = v.get("currentIndex").and_then(|i| i.as_u64());
    let mode = v.get("mode").and_then(|m| m.as_str()).unwrap_or("sequential");
    match items {
        Some(arr) if !arr.is_empty() => {
            for (i, it) in arr.iter().enumerate() {
                let marker = if cur == Some(i as u64) { "▶" } else { " " };
                let track = it.get("track").unwrap_or(&Value::Null);
                let title = track.get("title").and_then(|v| v.as_str()).unwrap_or("（未知）");
                let artists = artists_str(track);
                let dur = track.get("durationMs").and_then(|v| v.as_u64()).unwrap_or(0);
                let id = track.get("id").and_then(|v| v.as_str()).unwrap_or("");
                if artists.is_empty() {
                    println!("{}{:>2}  {}  [{}]  {}", marker, i, title, fmt_mmss(dur), id);
                } else {
                    println!("{}{:>2}  {} — {}  [{}]  {}", marker, i, title, artists, fmt_mmss(dur), id);
                }
            }
            println!("模式 {}  共 {} 首", mode_label(mode), arr.len());
        }
        _ => println!("队列为空"),
    }
}

fn print_track_list(items: Option<&Vec<Value>>) {
    match items {
        Some(arr) if !arr.is_empty() => {
            for (i, t) in arr.iter().enumerate() {
                let title = t.get("title").and_then(|v| v.as_str()).unwrap_or("");
                let artists = artists_str(t);
                let dur = t.get("durationMs").and_then(|v| v.as_u64()).unwrap_or(0);
                let id = t.get("id").and_then(|v| v.as_str()).unwrap_or("");
                if artists.is_empty() {
                    println!("{:>3}  {}  [{}]  {}", i, title, fmt_mmss(dur), id);
                } else {
                    println!("{:>3}  {} — {}  [{}]  {}", i, title, artists, fmt_mmss(dur), id);
                }
            }
        }
        _ => println!("（空）"),
    }
}

fn print_scan_summary(s: &Value) {
    let state = s.get("state").and_then(|v| v.as_str()).unwrap_or("");
    let added = s.get("added").and_then(|v| v.as_u64()).unwrap_or(0);
    let updated = s.get("updated").and_then(|v| v.as_u64()).unwrap_or(0);
    let unchanged = s.get("unchanged").and_then(|v| v.as_u64()).unwrap_or(0);
    let failed = s.get("failed").and_then(|v| v.as_u64()).unwrap_or(0);
    let duration = s.get("durationMs").and_then(|v| v.as_u64()).unwrap_or(0);
    println!(
        "扫描完成（{}）：新增 {} 首，更新 {} 首，未变 {} 首，失败 {} 首，耗时 {:.1}s",
        state,
        added,
        updated,
        unchanged,
        failed,
        duration as f64 / 1000.0
    );
}

fn print_single(v: &Value, json: bool) {
    if json {
        println!("{}", pretty(v));
    } else {
        println!("{}", v);
    }
}

// ------------------------------------------------------------------ helpers

fn track_ids(imported: &Value) -> Vec<String> {
    imported
        .get("tracks")
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t.get("id").and_then(|v| v.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn warn_failed(imported: &Value) {
    if let Some(failed) = imported.get("failed").and_then(|f| f.as_array()) {
        for f in failed {
            let path = f.get("path").and_then(|p| p.as_str()).unwrap_or("");
            let err = f.get("error").and_then(|e| e.as_str()).unwrap_or("");
            eprintln!("警告: 导入失败 {path}: {err}");
        }
    }
}

fn opt_limit(args: &[String]) -> Option<u32> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--limit" && i + 1 < args.len() {
            return args[i + 1].parse().ok();
        }
        i += 1;
    }
    None
}

fn parse_u32_arg(args: &[String], cmd: &str) -> Result<u32, CliError> {
    args.first()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Usage(format!("{cmd} 需要数字索引")))
}

/// Minimal whitespace split that respects double quotes (for `repl`).
fn split_args(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for c in line.chars() {
        if in_quote {
            if c == '"' {
                in_quote = false;
            } else {
                cur.push(c);
            }
        } else {
            match c {
                '"' => in_quote = true,
                ' ' | '\t' | '\r' | '\n' => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                _ => cur.push(c),
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
