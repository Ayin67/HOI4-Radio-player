//! audio-evidence — independent evidence tooling for Aero Music (Round 1).
//!
//! Subcommands
//! -----------
//! * `record --seconds <N> --out <wav> [--json <summary.json>]`
//!     Captures the *system mix* of the default audio render endpoint through WASAPI
//!     loopback (`AUDCLNT_STREAMFLAGS_LOOPBACK`, shared mode — the only mode used) for
//!     N wall-clock seconds and writes a PCM16 WAV (converted from the endpoint mix
//!     format) plus a JSON summary of the capture session.
//! * `analyze <wav> [--json <out.json>] [--top N] [--peak-separation-hz X]`
//!     Independent analysis of a PCM16 WAV: whole-file and active-region RMS (dBFS),
//!     sample peak (dBFS), per-channel stats, and the dominant frequency computed from
//!     a Hann-windowed radix-2 FFT with parabolic peak interpolation, plus the
//!     strongest distinct spectral peaks and the peak-to-median-floor ratio.
//!
//! This binary never touches the audio engine under test: it only listens to what
//! Windows actually mixes to the default output endpoint. No data is fabricated: an
//! idle endpoint yields silence (or zero frames), and the analyzer reports that.
//!
//! Build (standalone, not part of the workspace):
//!   pwsh -NoProfile -File scripts/cargo.ps1 "build --release --manifest-path tools/audio-evidence/Cargo.toml"
//! or
//!   cargo run --manifest-path tools/audio-evidence/Cargo.toml -- record --seconds 5 --out out/cap.wav

use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TOOL_NAME: &str = "audio-evidence";
const TOOL_VERSION: &str = env!("CARGO_PKG_VERSION");

// ===========================================================================
// CLI
// ===========================================================================
fn print_help() {
    println!(
        "{TOOL_NAME} {TOOL_VERSION} — Aero Music loopback + tone-analysis evidence tool\n\
\n\
USAGE:\n\
  {TOOL_NAME} record --seconds <N> --out <wav> [--json <summary.json>] [--ready-file <path>]\n\
  {TOOL_NAME} analyze <wav> [--json <out.json>] [--top <N>] [--peak-separation-hz <Hz>]\n\
                    [--min-freq-hz <Hz>] [--max-freq-hz <Hz>] [--threshold-dbfs <dB>]\n\
  {TOOL_NAME} help\n\
\n\
record:\n\
  Opens the default render endpoint (eRender/eConsole) in WASAPI shared mode with\n\
  AUDCLNT_STREAMFLAGS_LOOPBACK, records the system mix for N seconds, converts the\n\
  mix format to signed 16-bit PCM and writes a canonical RIFF/WAVE file of exactly\n\
  round(N * sampleRate) frames (unfilled tail = silence). WASAPI loopback delivers\n\
  frames only while the endpoint is mixing, so the WAV timeline is the captured\n\
  stream, not wall-clock aligned; analysis therefore locates the active region.\n\
\n\
analyze:\n\
  Pure function of the WAV bytes. Reports RMS/peak in dBFS re full scale 32768,\n\
  active span (frames whose any-channel |sample| >= threshold, default -60 dBFS),\n\
  dominant frequency from a Hann-windowed FFT of the active span, top spectral\n\
  peaks, and the ratio of the dominant peak to the median bin magnitude.\n\
\n\
Exit codes: 0 success, 1 runtime error, 2 usage error."
    );
}

fn usage_error(msg: &str) -> ExitCode {
    eprintln!("error: {msg}\nRun `{TOOL_NAME} help` for usage.");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        print_help();
        return ExitCode::from(2);
    };
    match cmd.as_str() {
        "record" => cmd_record(&args[1..]),
        "analyze" => cmd_analyze(&args[1..]),
        "help" | "--help" | "-h" => {
            print_help();
            ExitCode::SUCCESS
        }
        "--version" | "-V" => {
            println!("{TOOL_NAME} {TOOL_VERSION}");
            ExitCode::SUCCESS
        }
        other => usage_error(&format!("unknown subcommand `{other}`")),
    }
}

fn next_value(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("missing value for {flag}"))
}

// ===========================================================================
// Small helpers
// ===========================================================================
fn now_unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn json_num(v: f64) -> String {
    if !v.is_finite() {
        return "null".to_string();
    }
    // Trim to a fixed, readable precision without exponent notation surprises.
    let s = format!("{:.4}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

fn json_opt(v: Option<f64>, digits: usize) -> String {
    match v {
        Some(x) if x.is_finite() => {
            let s = format!("{:.*}", digits, x);
            let s = if s.contains('.') {
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            } else {
                s
            };
            if s.is_empty() || s == "-" {
                "0".to_string()
            } else {
                s
            }
        }
        _ => "null".to_string(),
    }
}

fn dbfs_from_amplitude(amp: f64) -> Option<f64> {
    if amp > 0.0 {
        Some(20.0 * (amp / 32768.0).log10())
    } else {
        None
    }
}

// ===========================================================================
// WAV I/O (canonical PCM16 RIFF/WAVE)
// ===========================================================================
fn write_wav_pcm16(path: &Path, sample_rate: u32, channels: u16, samples: &[i16]) -> Result<(), String> {
    let data_bytes = samples.len() * 2;
    let riff_size = 36u32 + data_bytes as u32;
    let mut out = Vec::with_capacity(44 + data_bytes);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * channels as u32 * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&(channels * 2).to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_bytes as u32).to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
        }
    }
    let mut f = fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    f.write_all(&out).map_err(|e| format!("write {}: {e}", path.display()))?;
    f.flush().map_err(|e| format!("flush {}: {e}", path.display()))?;
    Ok(())
}

struct WavPcm {
    bytes: u64,
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
    frames: u64,
    data: Vec<i16>,
}

fn read_wav_pcm16(path: &Path) -> Result<WavPcm, String> {
    let raw = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if raw.len() < 12 || &raw[0..4] != b"RIFF" || &raw[8..12] != b"WAVE" {
        return Err(format!("{}: not a RIFF/WAVE file", path.display()));
    }
    let mut pos = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16, u16)> = None; // (format, channels, rate, bits, block_align)
    let mut data_slice: Option<&[u8]> = None;
    while pos + 8 <= raw.len() {
        let id = &raw[pos..pos + 4];
        let size = u32::from_le_bytes(raw[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(size).min(raw.len());
        if id == b"fmt " {
            if body_end - body_start < 16 {
                return Err("fmt chunk too small".into());
            }
            let b = &raw[body_start..body_end];
            let format = u16::from_le_bytes([b[0], b[1]]);
            let channels = u16::from_le_bytes([b[2], b[3]]);
            let rate = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
            let block_align = u16::from_le_bytes([b[12], b[13]]);
            let bits = u16::from_le_bytes([b[14], b[15]]);
            fmt = Some((format, channels, rate, bits, block_align));
        } else if id == b"data" {
            data_slice = Some(&raw[body_start..body_end]);
        }
        pos = body_start.saturating_add(size).saturating_add(size & 1);
    }
    let (format, channels, rate, bits, block_align) = fmt.ok_or("missing fmt chunk")?;
    let data = data_slice.ok_or("missing data chunk")?;
    if format != 1 || bits != 16 || block_align != channels * 2 {
        return Err(format!(
            "{}: only canonical PCM16 WAV is supported (format={format}, bits={bits}, channels={channels}, blockAlign={block_align})",
            path.display()
        ));
    }
    if channels == 0 || rate == 0 {
        return Err("invalid fmt chunk (zero channels or sample rate)".into());
    }
    let mut samples = Vec::with_capacity(data.len() / 2);
    for pair in data.chunks_exact(2) {
        samples.push(i16::from_le_bytes([pair[0], pair[1]]));
    }
    let frames = (samples.len() / channels as usize) as u64;
    Ok(WavPcm {
        bytes: raw.len() as u64,
        sample_rate: rate,
        channels,
        bits_per_sample: bits,
        frames,
        data: samples,
    })
}

// ===========================================================================
// analyze: statistics + FFT
// ===========================================================================
#[derive(Clone, Debug)]
struct Peak {
    frequency_hz: f64,
    relative_db: f64,
    magnitude: f64,
}

#[derive(Clone, Debug)]
struct Spectrum {
    analysis_start_frame: u64,
    analysis_frames: u64,
    fft_size: usize,
    bin_resolution_hz: f64,
    window: &'static str,
    dominant_frequency_hz: Option<f64>,
    dominant_bin: Option<usize>,
    dominant_magnitude: Option<f64>,
    peak_to_median_floor_db: Option<f64>,
    peaks: Vec<Peak>,
}

struct Analysis {
    path: String,
    bytes: u64,
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
    frames: u64,
    duration_ms: f64,
    peak_sample_abs: i32,
    peak_dbfs: Option<f64>,
    rms_linear: f64,
    rms_dbfs: Option<f64>,
    channel_rms_dbfs: Vec<Option<f64>>,
    channel_peak_sample_abs: Vec<i32>,
    channel_peak_dbfs: Vec<Option<f64>>,
    dc_offset: Vec<f64>,
    threshold_dbfs: f64,
    active_start_frame: Option<u64>,
    active_end_frame: Option<u64>,
    active_span_frames: u64,
    active_above_threshold_frames: u64,
    active_span_ms: Option<f64>,
    leading_silence_ms: Option<f64>,
    trailing_silence_ms: Option<f64>,
    active_rms_linear: Option<f64>,
    active_rms_dbfs: Option<f64>,
    active_peak_sample_abs: Option<i32>,
    active_peak_dbfs: Option<f64>,
    spectrum: Option<Spectrum>,
}

#[derive(Clone, Copy)]
struct AnalyzeOpts {
    threshold_dbfs: f64,
    min_freq_hz: f64,
    max_freq_hz: f64,
    top: usize,
    peak_separation_hz: f64,
}

impl Default for AnalyzeOpts {
    fn default() -> Self {
        AnalyzeOpts {
            threshold_dbfs: -60.0,
            min_freq_hz: 20.0,
            max_freq_hz: 20_000.0,
            top: 6,
            peak_separation_hz: 15.0,
        }
    }
}

/// In-place iterative radix-2 Cooley–Tukey FFT. `re.len() == im.len() == N`, N a power of two.
fn fft_in_place(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    assert!(n.is_power_of_two(), "FFT size must be a power of two");
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let angle = -2.0 * std::f64::consts::PI / len as f64;
        let (wlen_r, wlen_i) = (angle.cos(), angle.sin());
        let half = len / 2;
        let mut start = 0usize;
        while start < n {
            let (mut wr, mut wi) = (1.0f64, 0.0f64);
            for k in 0..half {
                let a = start + k;
                let b = a + half;
                let (ur, ui) = (re[a], im[a]);
                let vr = re[b] * wr - im[b] * wi;
                let vi = re[b] * wi + im[b] * wr;
                re[a] = ur + vr;
                im[a] = ui + vi;
                re[b] = ur - vr;
                im[b] = ui - vi;
                let nwr = wr * wlen_r - wi * wlen_i;
                let nwi = wr * wlen_i + wi * wlen_r;
                wr = nwr;
                wi = nwi;
            }
            start += len;
        }
        len <<= 1;
    }
}

fn analyze_samples(wav: &WavPcm) -> Analysis {
    analyze_samples_with(wav, AnalyzeOpts::default())
}

fn analyze_samples_with(wav: &WavPcm, opts: AnalyzeOpts) -> Analysis {
    let sr = wav.sample_rate as f64;
    let ch = wav.channels as usize;
    let frames = wav.frames as usize;

    // ---- whole-file stats -------------------------------------------------
    let mut peak_abs: i32 = 0;
    let mut sum_sq = 0.0f64;
    let mut ch_peak = vec![0i32; ch];
    let mut ch_sum_sq = vec![0.0f64; ch];
    let mut ch_sum = vec![0.0f64; ch];
    for f in 0..frames {
        for c in 0..ch {
            let v = wav.data[f * ch + c] as i32;
            let a = v.abs();
            if a > peak_abs {
                peak_abs = a;
            }
            if a > ch_peak[c] {
                ch_peak[c] = a;
            }
            let vf = v as f64;
            sum_sq += vf * vf;
            ch_sum_sq[c] += vf * vf;
            ch_sum[c] += vf;
        }
    }
    let total_samples = (frames * ch).max(1) as f64;
    let rms_linear = (sum_sq / total_samples).sqrt();
    let channel_rms_dbfs: Vec<Option<f64>> = ch_sum_sq
        .iter()
        .map(|ss| dbfs_from_amplitude((*ss / frames.max(1) as f64).sqrt()))
        .collect();
    let channel_peak_dbfs: Vec<Option<f64>> = ch_peak.iter().map(|p| dbfs_from_amplitude(*p as f64)).collect();
    let dc_offset: Vec<f64> = ch_sum.iter().map(|s| s / frames.max(1) as f64).collect();

    // ---- active-region detection -----------------------------------------
    let threshold_sample = 32768.0 * 10f64.powf(opts.threshold_dbfs / 20.0);
    let mut first_active: Option<usize> = None;
    let mut last_active: Option<usize> = None;
    let mut above = 0u64;
    for f in 0..frames {
        let mut is_active = false;
        for c in 0..ch {
            if (wav.data[f * ch + c] as f64).abs() >= threshold_sample {
                is_active = true;
                break;
            }
        }
        if is_active {
            above += 1;
            if first_active.is_none() {
                first_active = Some(f);
            }
            last_active = Some(f);
        }
    }

    let mut active_span_frames = 0u64;
    let mut active_span_ms = None;
    let mut leading_silence_ms = None;
    let mut trailing_silence_ms = None;
    let mut active_rms_linear = None;
    let mut active_rms_dbfs = None;
    let mut active_peak_sample_abs = None;
    let mut active_peak_dbfs = None;

    if let (Some(first), Some(last)) = (first_active, last_active) {
        let span = last - first + 1;
        active_span_frames = span as u64;
        active_span_ms = Some(span as f64 * 1000.0 / sr);
        leading_silence_ms = Some(first as f64 * 1000.0 / sr);
        trailing_silence_ms = Some((frames.saturating_sub(last + 1)) as f64 * 1000.0 / sr);
        let mut a_sum_sq = 0.0f64;
        let mut a_peak = 0i32;
        for f in first..=last {
            for c in 0..ch {
                let v = wav.data[f * ch + c] as i32;
                let a = v.abs();
                if a > a_peak {
                    a_peak = a;
                }
                a_sum_sq += (v as f64) * (v as f64);
            }
        }
        let a_rms = (a_sum_sq / (span * ch) as f64).sqrt();
        active_rms_linear = Some(a_rms);
        active_rms_dbfs = dbfs_from_amplitude(a_rms);
        active_peak_sample_abs = Some(a_peak);
        active_peak_dbfs = dbfs_from_amplitude(a_peak as f64);
    }

    // ---- spectrum of the active span (or the whole file when no threshold crossing)
    let spectrum = if frames > 0 {
        let (start, len) = match (first_active, last_active) {
            (Some(first), Some(last)) => (first, last - first + 1),
            _ => (0usize, frames),
        };
        // Cap the analysis window at 2^20 samples (~21.8 s at 48 kHz); for longer active
        // spans use the centred 2^20 samples so the measurement stays bounded in memory/time.
        const MAX_FFT: usize = 1 << 20;
        let (start, len) = if len > MAX_FFT {
            (start + (len - MAX_FFT) / 2, MAX_FFT)
        } else {
            (start, len)
        };
        let nfft = len.next_power_of_two().max(16);
        let mut re = vec![0.0f64; nfft];
        let mut im = vec![0.0f64; nfft];
        for i in 0..len {
            let mut acc = 0.0f64;
            for c in 0..ch {
                acc += wav.data[(start + i) * ch + c] as f64;
            }
            acc /= ch as f64;
            // Hann window (periodic form, N = len) to keep main-lobe shape predictable.
            let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / len as f64).cos();
            re[i] = acc * w;
        }
        fft_in_place(&mut re, &mut im);
        let half = nfft / 2;
        let mut mags = vec![0.0f64; half + 1];
        for k in 0..=half {
            mags[k] = (re[k] * re[k] + im[k] * im[k]).sqrt();
        }
        let bin_hz = sr / nfft as f64;
        let nyquist = sr / 2.0;
        let fmin = opts.min_freq_hz.max(1.0);
        let fmax = opts.max_freq_hz.min(nyquist - bin_hz);
        let kmin = ((fmin / bin_hz).ceil() as usize).max(1);
        let kmax = ((fmax / bin_hz).floor() as usize).min(half.saturating_sub(1));
        let mut dominant_frequency_hz = None;
        let mut dominant_bin = None;
        let mut dominant_magnitude = None;
        let mut peak_to_median_floor_db = None;
        let mut peaks: Vec<Peak> = Vec::new();
        if kmin < kmax && mags[kmin..=kmax].iter().cloned().fold(0.0f64, f64::max) > 1e-9 {
            // dominant bin
            let mut best_k = kmin;
            let mut best_m = mags[kmin];
            for k in (kmin + 1)..=kmax {
                if mags[k] > best_m {
                    best_m = mags[k];
                    best_k = k;
                }
            }
            // parabolic interpolation on log magnitude
            let mut delta = 0.0f64;
            if best_k > 0 && best_k < half {
                let (a, b, c) = (mags[best_k - 1], mags[best_k], mags[best_k + 1]);
                if a > 0.0 && b > 0.0 && c > 0.0 {
                    let (la, lb, lc) = (a.ln(), b.ln(), c.ln());
                    let denom = la - 2.0 * lb + lc;
                    if denom.abs() > 1e-15 {
                        let d = 0.5 * (la - lc) / denom;
                        if d.is_finite() && d.abs() <= 0.5 {
                            delta = d;
                        }
                    }
                }
            }
            let freq = (best_k as f64 + delta) * bin_hz;
            dominant_frequency_hz = Some(freq);
            dominant_bin = Some(best_k);
            dominant_magnitude = Some(best_m);

            // peak-to-median floor over the searched band
            let mut band: Vec<f64> = mags[kmin..=kmax].to_vec();
            band.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let median = band[band.len() / 2];
            if median > 0.0 && best_m > 0.0 {
                peak_to_median_floor_db = Some(20.0 * (best_m / median).log10());
            }

            // distinct local maxima (non-max suppression by frequency separation)
            let mut candidates: Vec<(usize, f64)> = Vec::new();
            for k in (kmin.max(1))..=kmax.min(half.saturating_sub(1)) {
                let m = mags[k];
                if m > 1e-12 && m > mags[k - 1] && m >= mags[k + 1] {
                    candidates.push((k, m));
                }
            }
            candidates.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            for (k, m) in candidates {
                let f = k as f64 * bin_hz;
                if peaks.iter().any(|p| (p.frequency_hz - f).abs() < opts.peak_separation_hz) {
                    continue;
                }
                if peaks.len() >= opts.top {
                    break;
                }
                peaks.push(Peak {
                    frequency_hz: f,
                    relative_db: 20.0 * (m / best_m).log10(),
                    magnitude: m,
                });
            }
        }
        Some(Spectrum {
            analysis_start_frame: start as u64,
            analysis_frames: len as u64,
            fft_size: nfft,
            bin_resolution_hz: bin_hz,
            window: "hann(periodic)",
            dominant_frequency_hz,
            dominant_bin,
            dominant_magnitude,
            peak_to_median_floor_db,
            peaks,
        })
    } else {
        None
    };

    Analysis {
        path: String::new(),
        bytes: wav.bytes,
        sample_rate: wav.sample_rate,
        channels: wav.channels,
        bits_per_sample: wav.bits_per_sample,
        frames: wav.frames,
        duration_ms: frames as f64 * 1000.0 / sr,
        peak_sample_abs: peak_abs,
        peak_dbfs: dbfs_from_amplitude(peak_abs as f64),
        rms_linear,
        rms_dbfs: dbfs_from_amplitude(rms_linear),
        channel_rms_dbfs,
        channel_peak_sample_abs: ch_peak,
        channel_peak_dbfs,
        dc_offset,
        threshold_dbfs: opts.threshold_dbfs,
        active_start_frame: first_active.map(|v| v as u64),
        active_end_frame: last_active.map(|v| v as u64),
        active_span_frames,
        active_above_threshold_frames: above,
        active_span_ms,
        leading_silence_ms,
        trailing_silence_ms,
        active_rms_linear,
        active_rms_dbfs,
        active_peak_sample_abs,
        active_peak_dbfs,
        spectrum,
    }
}

fn opt_json_dbfs(v: Option<f64>) -> String {
    json_opt(v, 3)
}

impl Analysis {
    fn to_json(&self) -> String {
        let mut s = String::new();
        s.push_str("{\n");
        s.push_str(&format!("  \"tool\": \"{TOOL_NAME}\",\n"));
        s.push_str(&format!("  \"toolVersion\": \"{TOOL_VERSION}\",\n"));
        s.push_str("  \"command\": \"analyze\",\n");
        s.push_str(&format!("  \"file\": \"{}\",\n", json_escape(&self.path)));
        s.push_str(&format!("  \"fileBytes\": {},\n", self.bytes));
        s.push_str(&format!("  \"sampleRateHz\": {},\n", self.sample_rate));
        s.push_str(&format!("  \"channels\": {},\n", self.channels));
        s.push_str(&format!("  \"bitsPerSample\": {},\n", self.bits_per_sample));
        s.push_str(&format!("  \"frames\": {},\n", self.frames));
        s.push_str(&format!("  \"durationMs\": {},\n", json_opt(Some(self.duration_ms), 3)));
        s.push_str("  \"fullScaleReference\": 32768,\n");
        s.push_str("  \"wholeFile\": {\n");
        s.push_str(&format!("    \"peakSampleAbs\": {},\n", self.peak_sample_abs));
        s.push_str(&format!("    \"peakDbfs\": {},\n", opt_json_dbfs(self.peak_dbfs)));
        s.push_str(&format!("    \"rmsDbfs\": {},\n", opt_json_dbfs(self.rms_dbfs)));
        s.push_str(&format!("    \"rmsLinear\": {},\n", json_num(self.rms_linear)));
        s.push_str("    \"perChannel\": [\n");
        for c in 0..self.channels as usize {
            s.push_str(&format!(
                "      {{\"channel\": {}, \"peakSampleAbs\": {}, \"peakDbfs\": {}, \"rmsDbfs\": {}, \"dcOffsetSamples\": {}}}{}\n",
                c,
                self.channel_peak_sample_abs[c],
                opt_json_dbfs(self.channel_peak_dbfs[c]),
                opt_json_dbfs(self.channel_rms_dbfs[c]),
                json_opt(Some(self.dc_offset[c]), 4),
                if c + 1 < self.channels as usize { "," } else { "" }
            ));
        }
        s.push_str("    ]\n  },\n");
        s.push_str(&format!("  \"activeThresholdDbfs\": {},\n", json_num(self.threshold_dbfs)));
        s.push_str("  \"activeRegion\": {\n");
        s.push_str(&format!("    \"startFrame\": {},\n", self.active_start_frame.map(|v| v.to_string()).unwrap_or_else(|| "null".into())));
        s.push_str(&format!("    \"endFrame\": {},\n", self.active_end_frame.map(|v| v.to_string()).unwrap_or_else(|| "null".into())));
        s.push_str(&format!("    \"spanFrames\": {},\n", self.active_span_frames));
        s.push_str(&format!("    \"framesAtOrAboveThreshold\": {},\n", self.active_above_threshold_frames));
        s.push_str(&format!("    \"spanMs\": {},\n", json_opt(self.active_span_ms, 3)));
        s.push_str(&format!("    \"leadingSilenceMs\": {},\n", json_opt(self.leading_silence_ms, 3)));
        s.push_str(&format!("    \"trailingSilenceMs\": {},\n", json_opt(self.trailing_silence_ms, 3)));
        s.push_str(&format!("    \"peakSampleAbs\": {},\n", self.active_peak_sample_abs.map(|v| v.to_string()).unwrap_or_else(|| "null".into())));
        s.push_str(&format!("    \"peakDbfs\": {},\n", opt_json_dbfs(self.active_peak_dbfs)));
        s.push_str(&format!("    \"rmsDbfs\": {},\n", opt_json_dbfs(self.active_rms_dbfs)));
        s.push_str(&format!("    \"rmsLinear\": {}\n", self.active_rms_linear.map(json_num).unwrap_or_else(|| "null".into())));
        s.push_str("  },\n");
        match &self.spectrum {
            None => {
                s.push_str("  \"spectrum\": null\n");
            }
            Some(sp) => {
                s.push_str("  \"spectrum\": {\n");
                s.push_str(&format!("    \"window\": \"{}\",\n", sp.window));
                s.push_str(&format!("    \"analysisStartFrame\": {},\n", sp.analysis_start_frame));
                s.push_str(&format!("    \"analysisFrames\": {},\n", sp.analysis_frames));
                s.push_str(&format!("    \"fftSize\": {},\n", sp.fft_size));
                s.push_str(&format!("    \"binResolutionHz\": {},\n", json_opt(Some(sp.bin_resolution_hz), 6)));
                s.push_str(&format!("    \"dominantFrequencyHz\": {},\n", json_opt(sp.dominant_frequency_hz, 3)));
                s.push_str(&format!("    \"dominantBin\": {},\n", sp.dominant_bin.map(|v| v.to_string()).unwrap_or_else(|| "null".into())));
                s.push_str(&format!("    \"dominantMagnitude\": {},\n", sp.dominant_magnitude.map(json_num).unwrap_or_else(|| "null".into())));
                s.push_str(&format!("    \"peakToMedianFloorDb\": {},\n", opt_json_dbfs(sp.peak_to_median_floor_db)));
                s.push_str("    \"peaks\": [\n");
                for (i, p) in sp.peaks.iter().enumerate() {
                    s.push_str(&format!(
                        "      {{\"frequencyHz\": {}, \"relativeDb\": {}, \"magnitude\": {}}}{}\n",
                        json_opt(Some(p.frequency_hz), 3),
                        json_opt(Some(p.relative_db), 2),
                        json_num(p.magnitude),
                        if i + 1 < sp.peaks.len() { "," } else { "" }
                    ));
                }
                s.push_str("    ]\n  }\n");
            }
        }
        s.push_str("}\n");
        s
    }

    fn print_human(&self) {
        println!("analyze: {}", self.path);
        println!(
            "  format           : {} Hz, {} ch, {}-bit PCM ({} bytes, {} frames, {:.3} ms)",
            self.sample_rate, self.channels, self.bits_per_sample, self.bytes, self.frames, self.duration_ms
        );
        println!(
            "  whole file       : RMS {} dBFS, peak {} dBFS (abs sample {})",
            fmt_opt_db(self.rms_dbfs),
            fmt_opt_db(self.peak_dbfs),
            self.peak_sample_abs
        );
        for c in 0..self.channels as usize {
            println!(
                "    ch{}            : RMS {} dBFS, peak {} dBFS (abs sample {}), DC {:.3} LSB",
                c,
                fmt_opt_db(self.channel_rms_dbfs[c]),
                fmt_opt_db(self.channel_peak_dbfs[c]),
                self.channel_peak_sample_abs[c],
                self.dc_offset[c]
            );
        }
        match self.active_start_frame {
            None => {
                println!("  active region    : NONE (no sample reaches {:.1} dBFS threshold — the capture is silent)", self.threshold_dbfs);
            }
            Some(start) => {
                println!(
                    "  active region    : frames {}..={} ({} frames, {:.1} ms; {} at/above {:.1} dBFS threshold)",
                    start,
                    self.active_end_frame.unwrap_or(start),
                    self.active_span_frames,
                    self.active_span_ms.unwrap_or(0.0),
                    self.active_above_threshold_frames,
                    self.threshold_dbfs
                );
                println!(
                    "    leading/trailing silence: {:.1} ms / {:.1} ms; active RMS {} dBFS, active peak {} dBFS",
                    self.leading_silence_ms.unwrap_or(0.0),
                    self.trailing_silence_ms.unwrap_or(0.0),
                    fmt_opt_db(self.active_rms_dbfs),
                    fmt_opt_db(self.active_peak_dbfs)
                );
            }
        }
        match &self.spectrum {
            None => println!("  spectrum         : n/a"),
            Some(sp) => {
                match sp.dominant_frequency_hz {
                    Some(f) => println!(
                        "  dominant freq    : {:.3} Hz (FFT size {}, bin {:.4} Hz, {} window, peak-to-median floor {} dB)",
                        f,
                        sp.fft_size,
                        sp.bin_resolution_hz,
                        sp.window,
                        fmt_opt_db(sp.peak_to_median_floor_db)
                    ),
                    None => println!("  dominant freq    : none (no spectral energy above floor)"),
                }
                if !sp.peaks.is_empty() {
                    let peaks: Vec<String> = sp
                        .peaks
                        .iter()
                        .map(|p| format!("{:.2} Hz ({:+.1} dB)", p.frequency_hz, p.relative_db))
                        .collect();
                    println!("  strongest peaks  : {}", peaks.join(", "));
                }
            }
        }
    }
}

fn fmt_opt_db(v: Option<f64>) -> String {
    match v {
        Some(x) => format!("{:.2}", x),
        None => "-inf".to_string(),
    }
}

fn cmd_analyze(args: &[String]) -> ExitCode {
    let mut wav_path: Option<PathBuf> = None;
    let mut json_path: Option<PathBuf> = None;
    let mut opts = AnalyzeOpts::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => {
                let v = match next_value(args, &mut i, "--json") {
                    Ok(v) => v,
                    Err(e) => return usage_error(&e),
                };
                json_path = Some(PathBuf::from(v));
            }
            "--top" => {
                let v = match next_value(args, &mut i, "--top") {
                    Ok(v) => v,
                    Err(e) => return usage_error(&e),
                };
                match v.parse::<usize>() {
                    Ok(n) if n >= 1 && n <= 64 => opts.top = n,
                    _ => return usage_error("--top expects an integer 1..=64"),
                }
            }
            "--peak-separation-hz" => {
                let v = match next_value(args, &mut i, "--peak-separation-hz") {
                    Ok(v) => v,
                    Err(e) => return usage_error(&e),
                };
                match v.parse::<f64>() {
                    Ok(n) if n > 0.0 && n.is_finite() => opts.peak_separation_hz = n,
                    _ => return usage_error("--peak-separation-hz expects a positive number"),
                }
            }
            "--min-freq-hz" => {
                let v = match next_value(args, &mut i, "--min-freq-hz") {
                    Ok(v) => v,
                    Err(e) => return usage_error(&e),
                };
                match v.parse::<f64>() {
                    Ok(n) if n > 0.0 && n.is_finite() => opts.min_freq_hz = n,
                    _ => return usage_error("--min-freq-hz expects a positive number"),
                }
            }
            "--max-freq-hz" => {
                let v = match next_value(args, &mut i, "--max-freq-hz") {
                    Ok(v) => v,
                    Err(e) => return usage_error(&e),
                };
                match v.parse::<f64>() {
                    Ok(n) if n > 0.0 && n.is_finite() => opts.max_freq_hz = n,
                    _ => return usage_error("--max-freq-hz expects a positive number"),
                }
            }
            "--threshold-dbfs" => {
                let v = match next_value(args, &mut i, "--threshold-dbfs") {
                    Ok(v) => v,
                    Err(e) => return usage_error(&e),
                };
                match v.parse::<f64>() {
                    Ok(n) if n.is_finite() && n < 0.0 => opts.threshold_dbfs = n,
                    _ => return usage_error("--threshold-dbfs expects a negative number"),
                }
            }
            flag if flag.starts_with("--") => return usage_error(&format!("unknown option `{flag}`")),
            positional => {
                if wav_path.is_some() {
                    return usage_error("analyze accepts exactly one WAV path");
                }
                wav_path = Some(PathBuf::from(positional));
            }
        }
        i += 1;
    }
    let Some(path) = wav_path else {
        return usage_error("analyze requires a WAV path");
    };
    let wav = match read_wav_pcm16(&path) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let mut a = analyze_samples_with(&wav, opts);
    a.path = path.display().to_string();
    a.print_human();
    if let Some(jp) = json_path {
        let js = a.to_json();
        if let Some(parent) = jp.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        if let Err(e) = fs::write(&jp, js.as_bytes()) {
            eprintln!("error: write {}: {e}", jp.display());
            return ExitCode::from(1);
        }
        println!("  json             : {}", jp.display());
    }
    ExitCode::SUCCESS
}

// ===========================================================================
// record: WASAPI loopback capture (Windows)
// ===========================================================================
#[cfg(not(windows))]
fn cmd_record(_args: &[String]) -> ExitCode {
    eprintln!("error: `record` is only implemented on Windows (WASAPI loopback)");
    ExitCode::from(1)
}

#[cfg(windows)]
mod win_capture {
    use super::*;
    use windows::core::IUnknown;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum SampleKind {
        F32,
        I16,
        I24,
        I32,
    }

    impl SampleKind {
        pub fn label(self) -> &'static str {
            match self {
                SampleKind::F32 => "f32",
                SampleKind::I16 => "i16",
                SampleKind::I24 => "i24",
                SampleKind::I32 => "i32",
            }
        }
        pub fn bytes(self) -> usize {
            match self {
                SampleKind::F32 => 4,
                SampleKind::I16 => 2,
                SampleKind::I24 => 3,
                SampleKind::I32 => 4,
            }
        }
    }

    #[derive(Clone, Copy, Debug)]
    pub struct MixFormat {
        pub format_tag: u32,     // effective tag (WAVEFORMATEXTENSIBLE SubFormat resolved)
        pub raw_tag: u16,        // wFormatTag as reported
        pub kind: SampleKind,
        pub bits_per_sample: u16,
        pub sample_rate: u32,
        pub channels: u16,
        pub block_align: u16,
        pub avg_bytes_per_sec: u32,
    }

    #[derive(Default, Debug)]
    pub struct CaptureStats {
        pub packets: u64,
        pub non_silent_packets: u64,
        pub silent_packets: u64,
        pub non_silent_frames: u64,
        pub silent_frames: u64,
        pub frames_received: u64,
        pub discontinuities: u64,
        pub first_device_position: Option<u64>,
        pub last_device_position: Option<u64>,
        pub last_qpc_position: Option<u64>,
        pub errors: Vec<String>,
    }

    struct Endpoint {
        client: IAudioClient,
        capture: IAudioCaptureClient,
        format: MixFormat,
    }

    fn werr(ctx: &str, e: windows::core::Error) -> String {
        format!("{ctx}: {e}")
    }

    unsafe fn open_default_loopback() -> Result<Endpoint, String> {
        // COM is initialised as MTA for this thread. RPC_E_CHANGED_MODE merely means the
        // thread already joined a different apartment; WASAPI still works there.
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        if hr.is_err() {
            let code = hr.0 as u32;
            // RPC_E_CHANGED_MODE = 0x80010106
            if code != 0x8001_0106 {
                return Err(format!("CoInitializeEx failed: HRESULT 0x{code:08X}"));
            }
        }
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None::<&IUnknown>, CLSCTX_ALL)
                .map_err(|e| werr("CoCreateInstance(MMDeviceEnumerator)", e))?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| werr("GetDefaultAudioEndpoint(eRender, eConsole)", e))?;
        let client: IAudioClient = device
            .Activate::<IAudioClient>(CLSCTX_ALL, None)
            .map_err(|e| werr("IMMDevice::Activate(IAudioClient)", e))?;
        let fmt_ptr: *mut WAVEFORMATEX = client.GetMixFormat().map_err(|e| werr("IAudioClient::GetMixFormat", e))?;
        if fmt_ptr.is_null() {
            return Err("IAudioClient::GetMixFormat returned null".into());
        }
        let base = *fmt_ptr;
        let raw_tag = base.wFormatTag;
        let bits_per_sample = base.wBitsPerSample;
        let mut effective_tag = raw_tag as u32;
        if raw_tag == 0xFFFE {
            // WAVEFORMATEXTENSIBLE: SubFormat GUID starts at byte offset 24; its first
            // little-endian u32 equals the wFormatTag of the sub-format (1 = PCM, 3 = IEEE float).
            let mut sub = [0u8; 4];
            std::ptr::copy_nonoverlapping((fmt_ptr as *const u8).add(24), sub.as_mut_ptr(), 4);
            effective_tag = u32::from_le_bytes(sub);
        }
        let kind = match (effective_tag, bits_per_sample) {
            (3, 32) => SampleKind::F32,
            (1, 16) => SampleKind::I16,
            (1, 24) => SampleKind::I24,
            (1, 32) => SampleKind::I32,
            _ => {
                CoTaskMemFree(Some(fmt_ptr as *const std::ffi::c_void));
                return Err(format!(
                    "unsupported endpoint mix format: effective tag {effective_tag}, {bits_per_sample} bits (raw tag {raw_tag})"
                ));
            }
        };
        let format = MixFormat {
            format_tag: effective_tag,
            raw_tag,
            kind,
            bits_per_sample,
            sample_rate: base.nSamplesPerSec,
            channels: base.nChannels,
            block_align: base.nBlockAlign,
            avg_bytes_per_sec: base.nAvgBytesPerSec,
        };
        // Shared mode + loopback only. No exclusive mode, no AUTOCONVERTPCM: we capture the
        // endpoint mix format exactly as Windows mixes to the default output device.
        let init = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            0,
            0,
            fmt_ptr,
            None,
        );
        CoTaskMemFree(Some(fmt_ptr as *const std::ffi::c_void));
        init.map_err(|e| werr("IAudioClient::Initialize(shared, LOOPBACK)", e))?;
        let capture: IAudioCaptureClient = client
            .GetService::<IAudioCaptureClient>()
            .map_err(|e| werr("IAudioClient::GetService(IAudioCaptureClient)", e))?;
        Ok(Endpoint {
            client,
            capture,
            format,
        })
    }

    #[inline]
    fn to_i16(kind: SampleKind, s: &[u8]) -> i16 {
        match kind {
            SampleKind::F32 => {
                let x = f32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                let x = if x.is_finite() { x.clamp(-1.0, 1.0) } else { 0.0 };
                (x * 32767.0).round() as i16
            }
            SampleKind::I16 => i16::from_le_bytes([s[0], s[1]]),
            SampleKind::I24 => {
                let raw = (s[0] as i32) | ((s[1] as i32) << 8) | ((s[2] as i32) << 16);
                let signed = if raw & 0x0080_0000 != 0 { raw | !0x00FF_FFFF } else { raw };
                (signed >> 8) as i16
            }
            SampleKind::I32 => {
                let raw = i32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                (raw >> 16) as i16
            }
        }
    }

    fn convert_packet(packet: &[u8], format: &MixFormat, dst: &mut [i16], cursor_frames: &mut u64) -> u64 {
        let ch = format.channels as usize;
        let bps = format.kind.bytes();
        let stride = format.block_align as usize;
        let total_out_frames = dst.len() / ch;
        let mut frames = packet.len() / stride;
        if *cursor_frames as usize >= total_out_frames {
            return 0;
        }
        let room = total_out_frames - *cursor_frames as usize;
        if frames > room {
            frames = room;
        }
        for f in 0..frames {
            let base = f * stride;
            let out_frame = (*cursor_frames as usize + f) * ch;
            for c in 0..ch {
                let off = base + c * bps;
                dst[out_frame + c] = to_i16(format.kind, &packet[off..off + bps]);
            }
        }
        *cursor_frames += frames as u64;
        frames as u64
    }

    /// Drain every packet currently queued in the loopback capture client.
    unsafe fn drain(capture: &IAudioCaptureClient, format: &MixFormat, dst: &mut [i16], cursor: &mut u64, stats: &mut CaptureStats) {
        loop {
            let next = match capture.GetNextPacketSize() {
                Ok(n) => n,
                Err(e) => {
                    stats.errors.push(format!("GetNextPacketSize: {e}"));
                    break;
                }
            };
            if next == 0 {
                break;
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames: u32 = 0;
            let mut flags: u32 = 0;
            let mut devpos: u64 = 0;
            let mut qpcpos: u64 = 0;
            if let Err(e) = capture.GetBuffer(&mut data, &mut frames, &mut flags, Some(&mut devpos), Some(&mut qpcpos)) {
                stats.errors.push(format!("GetBuffer: {e}"));
                break;
            }
            stats.packets += 1;
            if stats.first_device_position.is_none() {
                stats.first_device_position = Some(devpos);
            }
            stats.last_device_position = Some(devpos.wrapping_add(frames as u64));
            stats.last_qpc_position = Some(qpcpos);
            // AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY = 1, AUDCLNT_BUFFERFLAGS_SILENT = 2
            if flags & 0x1 != 0 {
                stats.discontinuities += 1;
            }
            let silent = flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
            stats.frames_received += frames as u64;
            if silent {
                stats.silent_packets += 1;
                stats.silent_frames += frames as u64;
                // Zero-filled destination already represents silence; keep timeline position.
                let ch_total = dst.len() / format.channels as usize;
                let room = (ch_total as u64).saturating_sub(*cursor);
                *cursor += (frames as u64).min(room);
            } else if frames > 0 && !data.is_null() {
                let bytes = frames as usize * format.block_align as usize;
                let packet = std::slice::from_raw_parts(data, bytes);
                let wrote = convert_packet(packet, format, dst, cursor);
                if wrote > 0 {
                    stats.non_silent_packets += 1;
                    stats.non_silent_frames += wrote;
                }
            }
            let _ = capture.ReleaseBuffer(frames);
        }
    }

    pub fn record_to_wav(seconds: f64, out_path: &Path, ready_file: Option<&Path>) -> Result<(MixFormat, CaptureStats, u64, u64, f64, Vec<i16>), String> {
        if !(seconds.is_finite() && seconds > 0.0 && seconds <= 120.0) {
            return Err("--seconds must be a finite number in (0, 120]".into());
        }
        unsafe {
            let ep = open_default_loopback()?;
            let format = ep.format;
            let sr = format.sample_rate;
            let ch = format.channels as usize;
            let total_frames = (seconds * sr as f64).round() as u64;
            let mut pcm = vec![0i16; total_frames as usize * ch];
            let mut cursor: u64 = 0;
            let mut stats = CaptureStats::default();
            ep.client.Start().map_err(|e| werr("IAudioClient::Start", e))?;
            let started = Instant::now();
            // Optional readiness signal for orchestration scripts: written once the loopback
            // client is started and frames are being captured.
            if let Some(rp) = ready_file {
                if let Some(parent) = rp.parent() {
                    if !parent.as_os_str().is_empty() {
                        let _ = fs::create_dir_all(parent);
                    }
                }
                let _ = fs::write(
                    rp,
                    format!(
                        "capture-started unixMs={} sampleRateHz={} channels={} requestedSeconds={} startedPerf=0\n",
                        now_unix_ms(),
                        sr,
                        format.channels,
                        seconds
                    ),
                );
            }
            let deadline = started + Duration::from_secs_f64(seconds);
            while Instant::now() < deadline {
                drain(&ep.capture, &format, &mut pcm, &mut cursor, &mut stats);
                std::thread::sleep(Duration::from_millis(4));
            }
            // Final drain after the deadline, then stop the capture client.
            drain(&ep.capture, &format, &mut pcm, &mut cursor, &mut stats);
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            let stop_res = ep.client.Stop();
            if let Err(e) = stop_res {
                stats.errors.push(format!("Stop: {e}"));
            }
            // One last drain in case Stop released remaining packets.
            drain(&ep.capture, &format, &mut pcm, &mut cursor, &mut stats);
            write_wav_pcm16(out_path, sr, format.channels, &pcm)?;
            Ok((format, stats, cursor.min(total_frames), total_frames, elapsed_ms, pcm))
        }
    }
}

#[cfg(windows)]
fn cmd_record(args: &[String]) -> ExitCode {
    use win_capture::*;
    let mut seconds: Option<f64> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut json_path: Option<PathBuf> = None;
    let mut ready_path: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--seconds" => {
                let v = match next_value(args, &mut i, "--seconds") {
                    Ok(v) => v,
                    Err(e) => return usage_error(&e),
                };
                match v.parse::<f64>() {
                    Ok(n) if n.is_finite() && n > 0.0 && n <= 120.0 => seconds = Some(n),
                    _ => return usage_error("--seconds expects a number in (0, 120]"),
                }
            }
            "--out" => {
                let v = match next_value(args, &mut i, "--out") {
                    Ok(v) => v,
                    Err(e) => return usage_error(&e),
                };
                out_path = Some(PathBuf::from(v));
            }
            "--json" => {
                let v = match next_value(args, &mut i, "--json") {
                    Ok(v) => v,
                    Err(e) => return usage_error(&e),
                };
                json_path = Some(PathBuf::from(v));
            }
            "--ready-file" => {
                let v = match next_value(args, &mut i, "--ready-file") {
                    Ok(v) => v,
                    Err(e) => return usage_error(&e),
                };
                ready_path = Some(PathBuf::from(v));
            }
            flag if flag.starts_with("--") => return usage_error(&format!("unknown option `{flag}`")),
            other => return usage_error(&format!("unexpected argument `{other}`")),
        }
        i += 1;
    }
    let Some(seconds) = seconds else {
        return usage_error("record requires --seconds <N>");
    };
    let Some(out_path) = out_path else {
        return usage_error("record requires --out <wav>");
    };
    let started_unix_ms = now_unix_ms();
    let (format, stats, frames_written, total_frames, elapsed_ms, pcm) = match record_to_wav(seconds, &out_path, ready_path.as_deref()) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: WASAPI loopback capture failed: {e}");
            return ExitCode::from(1);
        }
    };
    let finished_unix_ms = now_unix_ms();
    let wav_bytes = 44 + pcm.len() * 2;
    let out_display = out_path.display().to_string();
    // Human-readable summary
    println!("{TOOL_NAME} {TOOL_VERSION} record");
    println!("  endpoint         : default render (eRender/eConsole), WASAPI shared-mode loopback (AUDCLNT_STREAMFLAGS_LOOPBACK)");
    println!(
        "  mix format       : {} Hz, {} ch, {} ({}-bit, raw wFormatTag=0x{:04X}, effective tag {}), blockAlign {}, avgBytesPerSec {}",
        format.sample_rate,
        format.channels,
        format.kind.label(),
        format.bits_per_sample,
        format.raw_tag,
        format.format_tag,
        format.block_align,
        format.avg_bytes_per_sec
    );
    println!(
        "  wall clock       : {:.1} ms (requested {:.3} s), started unix ms {}, finished unix ms {}",
        elapsed_ms, seconds, started_unix_ms, finished_unix_ms
    );
    println!(
        "  WASAPI packets   : {} total, {} non-silent, {} flagged silent; frames received {} ({} non-silent), discontinuities {}, device position {}..={:?}",
        stats.packets,
        stats.non_silent_packets,
        stats.silent_packets,
        stats.frames_received,
        stats.non_silent_frames,
        stats.discontinuities,
        stats.first_device_position.map(|v| v.to_string()).unwrap_or_else(|| "n/a".into()),
        stats.last_device_position
    );
    if !stats.errors.is_empty() {
        println!("  capture warnings : {:?}", stats.errors);
    }
    println!(
        "  wrote            : {} ({} bytes; {} captured frames placed in a {}-frame PCM16 WAV, {:.3} ms)",
        out_display,
        wav_bytes,
        frames_written,
        total_frames,
        total_frames as f64 * 1000.0 / format.sample_rate as f64
    );
    let mut json = String::new();
    json.push_str("{\n");
    json.push_str(&format!("  \"tool\": \"{TOOL_NAME}\",\n"));
    json.push_str(&format!("  \"toolVersion\": \"{TOOL_VERSION}\",\n"));
    json.push_str("  \"command\": \"record\",\n");
    json.push_str(&format!("  \"startedAtUnixMs\": {started_unix_ms},\n"));
    json.push_str(&format!("  \"finishedAtUnixMs\": {finished_unix_ms},\n"));
    json.push_str(&format!("  \"requestedSeconds\": {},\n", json_num(seconds)));
    json.push_str(&format!("  \"elapsedMs\": {},\n", json_opt(Some(elapsed_ms), 2)));
    json.push_str(&format!("  \"out\": \"{}\",\n", json_escape(&out_display)));
    json.push_str("  \"endpoint\": \"default render endpoint (eRender/eConsole) via IMMDeviceEnumerator::GetDefaultAudioEndpoint\",\n");
    json.push_str("  \"captureMode\": \"WASAPI shared mode (AUDCLNT_SHAREMODE_SHARED) + AUDCLNT_STREAMFLAGS_LOOPBACK; never exclusive\",\n");
    json.push_str("  \"mixFormat\": {\n");
    json.push_str(&format!("    \"rawFormatTag\": {},\n", format.raw_tag));
    json.push_str(&format!("    \"effectiveFormatTag\": {},\n", format.format_tag));
    json.push_str(&format!("    \"sampleKind\": \"{}\",\n", format.kind.label()));
    json.push_str(&format!("    \"bitsPerSample\": {},\n", format.bits_per_sample));
    json.push_str(&format!("    \"sampleRateHz\": {},\n", format.sample_rate));
    json.push_str(&format!("    \"channels\": {},\n", format.channels));
    json.push_str(&format!("    \"blockAlign\": {},\n", format.block_align));
    json.push_str(&format!("    \"avgBytesPerSec\": {}\n", format.avg_bytes_per_sec));
    json.push_str("  },\n");
    json.push_str("  \"capture\": {\n");
    json.push_str(&format!("    \"packets\": {},\n", stats.packets));
    json.push_str(&format!("    \"nonSilentPackets\": {},\n", stats.non_silent_packets));
    json.push_str(&format!("    \"silentFlagPackets\": {},\n", stats.silent_packets));
    json.push_str(&format!("    \"framesReceived\": {},\n", stats.frames_received));
    json.push_str(&format!("    \"nonSilentFrames\": {},\n", stats.non_silent_frames));
    json.push_str(&format!("    \"silentFlagFrames\": {},\n", stats.silent_frames));
    json.push_str(&format!("    \"discontinuities\": {},\n", stats.discontinuities));
    json.push_str(&format!("    \"firstDevicePosition\": {},\n", stats.first_device_position.map(|v| v.to_string()).unwrap_or_else(|| "null".into())));
    json.push_str(&format!("    \"lastDevicePositionExclusive\": {},\n", stats.last_device_position.map(|v| v.to_string()).unwrap_or_else(|| "null".into())));
    json.push_str(&format!("    \"lastQpcPosition\": {},\n", stats.last_qpc_position.map(|v| v.to_string()).unwrap_or_else(|| "null".into())));
    json.push_str(&format!("    \"warnings\": [{}]\n", stats.errors.iter().map(|e| format!("\"{}\"", json_escape(e))).collect::<Vec<_>>().join(", ")));
    json.push_str("  },\n");
    json.push_str("  \"wav\": {\n");
    json.push_str("    \"encoding\": \"PCM16 little-endian, canonical 44-byte RIFF/WAVE header\",\n");
    json.push_str(&format!("    \"sampleRateHz\": {},\n", format.sample_rate));
    json.push_str(&format!("    \"channels\": {},\n", format.channels));
    json.push_str(&format!("    \"frames\": {},\n", total_frames));
    json.push_str(&format!("    \"capturedFramesPlaced\": {},\n", frames_written));
    json.push_str(&format!("    \"durationMs\": {},\n", json_opt(Some(total_frames as f64 * 1000.0 / format.sample_rate as f64), 3)));
    json.push_str(&format!("    \"bytes\": {}\n", wav_bytes));
    json.push_str("  },\n");
    json.push_str("  \"note\": \"WASAPI loopback delivers frames only while the endpoint is mixing; the WAV timeline is the captured stream (leading idle time may be omitted). Analyze with `audio-evidence analyze <wav>`; the active-region RMS and dominant frequency show whether real audio reached the default output.\"\n");
    json.push_str("}\n");
    if let Some(jp) = json_path {
        if let Some(parent) = jp.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        if let Err(e) = fs::write(&jp, json.as_bytes()) {
            eprintln!("error: write {}: {e}", jp.display());
            return ExitCode::from(1);
        }
        println!("  json summary     : {}", jp.display());
    }
    ExitCode::SUCCESS
}

// Keep the analyzer reusable from tests / future tooling.
#[allow(dead_code)]
fn _analyze_any(wav: &WavPcm) -> Analysis {
    analyze_samples(wav)
}
