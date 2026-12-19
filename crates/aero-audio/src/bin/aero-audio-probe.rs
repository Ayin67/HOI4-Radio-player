//! Small CLI to exercise the real audio engine (used by evidence capture & debugging).
//!
//!   aero-audio-probe probe <file>
//!   aero-audio-probe play <file> [--ms <max_duration>] [--start <ms>] [--volume <0..1>]

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use aero_audio::{AudioEngine, EngineEvent};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: aero-audio-probe probe <file> | play <file> [--ms N] [--start MS] [--volume V]");
        return ExitCode::from(2);
    }
    match args[0].as_str() {
        "probe" => {
            let Some(file) = args.get(1) else {
                eprintln!("probe requires <file>");
                return ExitCode::from(2);
            };
            match AudioEngine::probe(Path::new(file)) {
                Ok(info) => {
                    println!("{}", serde_json::to_string(&info).unwrap());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("probe error: {e}");
                    ExitCode::from(1)
                }
            }
        }
        "play" => {
            let Some(file) = args.get(1) else {
                eprintln!("play requires <file>");
                return ExitCode::from(2);
            };
            let mut max_ms: Option<u64> = None;
            let mut start_ms: u64 = 0;
            let mut volume: Option<f32> = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--ms" => {
                        max_ms = args.get(i + 1).and_then(|v| v.parse().ok());
                        i += 2;
                    }
                    "--start" => {
                        start_ms = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(0);
                        i += 2;
                    }
                    "--volume" => {
                        volume = args.get(i + 1).and_then(|v| v.parse().ok());
                        i += 2;
                    }
                    other => {
                        eprintln!("unknown argument {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let engine = match AudioEngine::new() {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("engine error: {e}");
                    return ExitCode::from(1);
                }
            };
            let info = engine.output_info();
            println!("{}", serde_json::to_string(&info).unwrap());
            if let Some(v) = volume {
                engine.set_volume(v);
            }
            let started_at = Instant::now();
            match engine.play(Path::new(file), start_ms) {
                Ok(loaded) => println!("{}", serde_json::json!({"loaded": {"generation": loaded.generation, "durationMs": loaded.duration_ms, "codec": loaded.codec, "sampleRateHz": loaded.sample_rate_hz, "channels": loaded.channels, "startPositionMs": loaded.start_position_ms}})),
                Err(e) => {
                    eprintln!("play error: {e}");
                    return ExitCode::from(1);
                }
            }
            let mut ended = false;
            let mut errored = false;
            let mut last_print = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(20));
                while let Some(ev) = engine.poll_event() {
                    match ev {
                        EngineEvent::TrackEnded { generation } => {
                            if generation == engine.generation() {
                                ended = true;
                                println!("{}", serde_json::json!({"event": "ended", "generation": generation, "positionMs": engine.position_ms(), "elapsedMs": started_at.elapsed().as_millis() as u64}));
                            }
                        }
                        EngineEvent::Error { generation, error } => {
                            if generation == engine.generation() {
                                errored = true;
                                println!("{}", serde_json::json!({"event": "error", "generation": generation, "kind": format!("{:?}", error.kind), "message": error.message}));
                            }
                        }
                    }
                }
                if last_print.elapsed() >= Duration::from_millis(100) {
                    last_print = Instant::now();
                    println!(
                        "{}",
                        serde_json::json!({"positionMs": engine.position_ms(), "durationMs": engine.duration_ms(), "playing": engine.is_playing(), "elapsedMs": started_at.elapsed().as_millis() as u64})
                    );
                }
                if ended || errored {
                    break;
                }
                if let Some(m) = max_ms {
                    if started_at.elapsed().as_millis() as u64 >= m {
                        break;
                    }
                }
                if started_at.elapsed() > Duration::from_secs(600) {
                    eprintln!("safety timeout");
                    break;
                }
            }
            engine.stop();
            engine.shutdown();
            if errored {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            }
        }
        other => {
            eprintln!("unknown command {other}");
            ExitCode::from(2)
        }
    }
}
