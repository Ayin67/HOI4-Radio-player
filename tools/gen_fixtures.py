#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Aero Music synthetic audio fixture generator.

Generates the deterministic, copyright-free audio fixtures described in
``docs/internal/architecture-freeze.md`` section 6 into ``tests/fixtures/audio/``
and writes the canonical expected metadata to ``tests/fixtures/audio/expected.json``
(plus an identical mirror at ``tests/fixtures/expected.json``).

Design notes
------------
* Pure-tone WAVs are synthesised with the Python standard library only
  (``wave`` + ``array``), so sample counts, peak and duration are exact.
* Every compressed audio payload comes from ffmpeg (libmp3lame / flac / aac /
  libvorbis / libopus).  MP3 tags are hand-written in Python (ID3v2.3,
  ID3v2.4, ID3v1) because ffmpeg cannot emit legacy CJK encodings in ID3v2
  text frames, nor GBK bytes in ID3v1.
* Every valid fixture is probed with ffprobe (codec / sample rate / channels
  / duration / tags) and fully decoded by ffmpeg.  ``corrupt.mp3`` is checked
  to *fail* decoding.
* Deterministic / idempotent: the output depends only on the inputs above;
  unchanged files are not rewritten, changed files are replaced atomically.
  No timestamps are recorded anywhere.

Usage
-----
    python tools/gen_fixtures.py [--ffmpeg PATH] [--ffprobe PATH]
                                 [--out-dir DIR] [--quiet]

Exit codes: 0 = fixtures generated and verified; 1 = generation/verification
failure; 2 = ffmpeg/ffprobe not found.
"""
from __future__ import annotations

import argparse
import array
import hashlib
import json
import math
import os
import platform
import random
import shutil
import struct
import subprocess
import sys
import tempfile
import wave
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_AUDIO_DIR = ROOT / "tests" / "fixtures" / "audio"
MIRROR_EXPECTED = ROOT / "tests" / "fixtures" / "expected.json"

DEFAULT_FFMPEG_CANDIDATES = [
    os.environ.get("AERO_FFMPEG", ""),
    r"D:\Program Files\ffmpeg\bin\ffmpeg.exe",
]

FFMPEG = ""
FFPROBE = ""


# --------------------------------------------------------------------------
# small helpers
# --------------------------------------------------------------------------
def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def run_tool(cmd: list[str]) -> subprocess.CompletedProcess:
    return subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL)


def ffmpeg(args: list[str], *, what: str = "") -> None:
    p = run_tool([FFMPEG, "-hide_banner", "-nostdin", "-loglevel", "error", "-y", *args])
    if p.returncode != 0:
        raise RuntimeError(
            "ffmpeg failed%s:\n  cmd: %s\n  stderr:\n%s"
            % ((" while " + what) if what else "", " ".join(cmd_quote(a) for a in args),
               p.stderr.decode("utf-8", "replace")[-4000:])
        )


def cmd_quote(s: str) -> str:
    return '"%s"' % s if (" " in s or not s) else s


def ffmpeg_version() -> str:
    p = run_tool([FFMPEG, "-hide_banner", "-version"])
    if p.returncode != 0:
        raise RuntimeError("unable to run ffmpeg -version")
    return p.stdout.decode("utf-8", "replace").splitlines()[0].strip()


# --------------------------------------------------------------------------
# WAV synthesis (stdlib only, exact sample counts)
# --------------------------------------------------------------------------
def synth_wav(path: Path, sample_rate: int, channels: int, freq_hz: float,
              duration_s: float, amplitude: float = 0.5) -> dict:
    """Write PCM16 little-endian sine WAV.  Returns {"frames", "peak_sample"}."""
    frames = int(round(sample_rate * duration_s))
    full_scale = 32767.0
    amp = amplitude * full_scale
    two_pi_f_over_sr = 2.0 * math.pi * freq_hz / sample_rate
    mono = array.array("h", (int(round(amp * math.sin(two_pi_f_over_sr * n))) for n in range(frames)))
    if sys.byteorder != "little":
        mono.byteswap()
    if channels == 1:
        data = mono.tobytes()
        peak = max(abs(v) for v in mono)
    elif channels == 2:
        inter = array.array("h", [0]) * (frames * 2)
        inter[0::2] = mono
        inter[1::2] = mono
        peak = max(abs(v) for v in mono)
        if sys.byteorder != "little":
            inter.byteswap()
        data = inter.tobytes()
    else:
        raise ValueError("only mono/stereo supported")
    with wave.open(str(path), "wb") as w:
        w.setnchannels(channels)
        w.setsampwidth(2)
        w.setframerate(sample_rate)
        w.writeframes(data)
    return {"frames": frames, "peak_sample": peak}


# --------------------------------------------------------------------------
# ID3 writers (hand-written)
# --------------------------------------------------------------------------
def synchsafe(n: int) -> bytes:
    """Encode a 28-bit integer as 4 synchsafe bytes (ID3v2 sizes)."""
    if not 0 <= n < (1 << 28):
        raise ValueError("value out of synchsafe range")
    return bytes(((n >> 21) & 0x7F, (n >> 14) & 0x7F, (n >> 7) & 0x7F, n & 0x7F))


def id3_text_utf16(text: str) -> bytes:
    """encoding byte 1: UTF-16 with little-endian BOM, NUL(16) terminated."""
    return b"\x01" + b"\xff\xfe" + text.encode("utf-16-le") + b"\x00\x00"


def id3_text_raw_latin1(raw: bytes) -> bytes:
    """encoding byte 0: raw legacy bytes (GBK / Shift-JIS / Big5 / Latin-1)."""
    return b"\x00" + raw


def id3_text_utf8(text: str) -> bytes:
    """encoding byte 3: UTF-8 (a v2.4 encoding; no terminator needed)."""
    return b"\x03" + text.encode("utf-8")


def id3v2_tag(frames: list[tuple[str, bytes]], version: int = 3) -> bytes:
    """Build a complete ID3v2.3 / ID3v2.4 tag (no extended header, no padding)."""
    if version not in (3, 4):
        raise ValueError("only ID3v2.3 and ID3v2.4 are written")
    body = bytearray()
    for fid, data in frames:
        if len(fid) != 4:
            raise ValueError("frame id must be 4 ASCII chars: %r" % fid)
        body += fid.encode("ascii")
        if version == 3:
            body += len(data).to_bytes(4, "big")  # plain 32-bit big-endian in v2.3
        else:
            body += synchsafe(len(data))  # synchsafe in v2.4
        body += b"\x00\x00"  # frame flags
        body += data
    return b"ID3" + bytes((version, 0, 0)) + synchsafe(len(body)) + bytes(body)


def id3v1_tag(*, title: bytes = b"", artist: bytes = b"", album: bytes = b"",
              year: bytes = b"", comment: bytes = b"", genre: int = 255) -> bytes:
    """Build a 128-byte ID3v1.1-style tag (all text fields NUL padded)."""
    def pad(value: bytes, n: int, fill: bytes = b"\x00") -> bytes:
        return value[:n].ljust(n, fill)

    tag = (b"TAG" + pad(title, 30) + pad(artist, 30) + pad(album, 30)
           + pad(year, 4, b" ") + pad(comment, 30) + bytes((genre & 0xFF,)))
    assert len(tag) == 128
    return tag


# --------------------------------------------------------------------------
# PNG writer (stdlib zlib + struct) and APIC frame
# --------------------------------------------------------------------------
def _png_chunk(tag: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)


def make_solid_png(width: int, height: int, rgb: tuple[int, int, int]) -> bytes:
    """Hand-written 8-bit RGB truecolour PNG filled with one pure colour."""
    r, g, b = rgb
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)  # 8-bit RGB, no interlace
    row = b"\x00" + bytes((r, g, b)) * width  # filter type 0 (None) + pixels
    raw = row * height
    return (b"\x89PNG\r\n\x1a\n"
            + _png_chunk(b"IHDR", ihdr)
            + _png_chunk(b"IDAT", zlib.compress(raw, 9))
            + _png_chunk(b"IEND", b""))


def apic_frame(png: bytes, mime: str = "image/png", picture_type: int = 3, description: str = "") -> bytes:
    """ID3v2 APIC payload: enc(0) + mime\\0 + picture type + desc\\0 + image bytes."""
    return (b"\x00" + mime.encode("latin-1") + b"\x00" + bytes((picture_type,))
            + description.encode("latin-1") + b"\x00" + png)


# --------------------------------------------------------------------------
# ffprobe / decode verification helpers
# --------------------------------------------------------------------------
def probe_json(path: Path) -> dict:
    p = run_tool([FFPROBE, "-v", "error", "-show_format", "-show_streams", "-of", "json", str(path)])
    if p.returncode != 0:
        raise RuntimeError("ffprobe failed for %s: %s" % (path.name, p.stderr.decode("utf-8", "replace")))
    return json.loads(p.stdout.decode("utf-8"))


def decode_audio(path: Path) -> tuple[int, str]:
    p = run_tool([FFMPEG, "-hide_banner", "-nostdin", "-v", "error", "-i", str(path),
                  "-map", "0:a:0", "-f", "null", "-"])
    return p.returncode, p.stderr.decode("utf-8", "replace").strip()


def probe_summary(path: Path) -> dict:
    """Extract the ffprobe facts we record in expected.json."""
    info = probe_json(path)
    fmt = info.get("format", {})
    audio_streams = [s for s in info.get("streams", []) if s.get("codec_type") == "audio"]
    if not audio_streams:
        raise RuntimeError("no audio stream found in %s" % path.name)
    st = audio_streams[0]
    dur = fmt.get("duration") or st.get("duration")
    return {
        "info": info,
        "format_name": fmt.get("format_name", ""),
        "codec": st.get("codec_name", ""),
        "profile": st.get("profile"),
        "sample_rate": int(st.get("sample_rate", "0")),
        "channels": int(st.get("channels", 0)),
        "bits_per_sample": int(st.get("bits_per_sample") or st.get("bits_per_raw_sample") or 0) or None,
        "duration_ms": round(float(dur) * 1000.0, 1),
        "stream_bitrate": int(st["bit_rate"]) if st.get("bit_rate") else None,
        "format_tags": {k.lower(): v for k, v in (fmt.get("tags") or {}).items()},
        "stream_tags": {k.lower(): v for k, v in (st.get("tags") or {}).items()},
    }


# --------------------------------------------------------------------------
# expected.json builders
# --------------------------------------------------------------------------
def make_tags(*, title: str, artists: list[str], album: str | None = None,
              album_artist: str | None = None, genres: list[str] | None = None,
              track_no: int | None = None, track_total: int | None = None,
              disc_no: int | None = None, disc_total: int | None = None,
              year: int | None = None, raw: dict | None = None) -> dict:
    tags = {
        "title": title,
        "artists": artists,
        "album": album,
        "albumArtist": album_artist,
        "genres": genres or [],
        "trackNo": track_no,
        "trackTotal": track_total,
        "discNo": disc_no,
        "discTotal": disc_total,
        "year": year,
    }
    if raw:
        tags["raw"] = raw
    return tags


# expected semantic tags per fixture (single source of truth)
SIDECAR_LRC = """[ti:星海拾遗]
[ar:测试歌手]
[al:证据集]
[00:00.00]星海拾遗
[00:00.40]沿着航线出发
[00:00.80]回声穿过夜空
[00:01.20]在星河尽头相遇
[00:01.60][00:01.80]副歌：星海拾遗
"""

LRC_METADATA = {"ti": "星海拾遗", "ar": "测试歌手", "al": "证据集"}
LRC_LINES = [
    {"timeMs": 0, "text": "星海拾遗"},
    {"timeMs": 400, "text": "沿着航线出发"},
    {"timeMs": 800, "text": "回声穿过夜空"},
    {"timeMs": 1200, "text": "在星河尽头相遇"},
    {"timeMs": 1600, "text": "副歌：星海拾遗"},
    {"timeMs": 1800, "text": "副歌：星海拾遗"},
]

COVER_RGB = (46, 111, 181)  # #2E6FB5 "orbital blue"
COVER_SIZE = 64

TAGS_SAMPLE_MP3 = make_tags(
    title="星尘漫游", artists=["林深", "苏晚"], album="轨道之外", album_artist="林深",
    genres=["Electronic"], track_no=3, track_total=12, disc_no=2, disc_total=2, year=2026,
    raw={"artist": "林深; 苏晚", "track": "3/12", "disc": "2/2", "year": "2026"},
)
TAGS_SAMPLE_FLAC = make_tags(
    title="Orbital Drift", artists=["Nova Kin"], album="Signals", album_artist=None,
    genres=["Ambient"], track_no=1, disc_no=1, year=2025,
)
TAGS_SAMPLE_M4A = make_tags(
    title="Aurora", artists=["Echo Line"], album="Night Geometry", album_artist=None,
    genres=[], track_no=2, disc_no=1, year=2024,
)
TAGS_SAMPLE_OGG = make_tags(
    title="低轨回声", artists=["海岸线"], album="巡天", album_artist=None, genres=[],
)
TAGS_SAMPLE_OPUS = make_tags(
    title="Line Art", artists=["Vector"], album="Blueprints", album_artist=None, genres=[],
)
TAGS_LEGACY_GBK = make_tags(
    title="夜航星图", artists=["陈默"], album="旧磁带", album_artist=None, genres=["流行"],
)
TAGS_LEGACY_SHIFTJIS = make_tags(
    title="星の航路", artists=["佐藤遥"], album="夜空", album_artist=None, genres=[],
)
TAGS_LEGACY_BIG5 = make_tags(
    title="夜空中最亮的星", artists=["五月天"], album=None, album_artist=None, genres=[],
)
TAGS_LEGACY_ID3V1_GBK = make_tags(
    title="旧时光", artists=["老歌"], album=None, album_artist=None, genres=[],
)
TAGS_MULTIDISC_UTF16 = make_tags(
    title="双碟终章", artists=["Alpha", "Beta"], album="双碟合集", album_artist="Alpha",
    genres=["Synthwave"], track_no=5, track_total=10, disc_no=2, disc_total=2, year=2024,
    raw={"artist": "Alpha / Beta", "track": "5/10", "disc": "2/2", "year": "2024"},
)
TAGS_WITH_COVER = make_tags(
    title="封面试听", artists=["程序合成"], album="证据集", album_artist=None, genres=["Test"],
    track_no=2, track_total=2, year=2026,
    raw={"track": "2/2", "year": "2026"},
)
TAGS_WITH_LYRICS = make_tags(
    title="星海拾遗", artists=["测试歌手"], album="证据集", album_artist=None, genres=["Ballad"],
    track_no=4, track_total=4, year=2026,
    raw={"track": "4/4", "year": "2026"},
)


# --------------------------------------------------------------------------
# builder
# --------------------------------------------------------------------------
class FixtureBuilder:
    def __init__(self, work: Path):
        self.work = work
        self.files: dict[str, bytes] = {}          # final filename -> bytes
        self.entries: dict[str, dict] = {}         # filename -> expected entry
        self.sidecars: dict[str, bytes] = {}
        self.log: list[str] = []

    # -- recording ---------------------------------------------------------
    def _finish_entry(self, name: str, data: bytes, summary: dict, nominal_ms: int,
                      tolerance_ms: int, fmt: str, tag_source: str, tag_encoding: str | None,
                      tone_hz: float | None, tags: dict | None, cover: dict | None,
                      lyrics: dict | None, extra: dict | None = None) -> None:
        self.files[name] = data
        dur = summary["duration_ms"]
        if abs(dur - nominal_ms) > tolerance_ms:
            raise RuntimeError("%s: ffprobe duration %.1f ms outside nominal %d +/- %d ms"
                               % (name, dur, nominal_ms, tolerance_ms))
        entry = {
            "kind": fmt,
            "bytes": len(data),
            "sha256": sha256_bytes(data),
            "format": fmt,
            "container": summary["format_name"],
            "codec": summary["codec"],
            "sampleRateHz": summary["sample_rate"],
            "channels": summary["channels"],
            "durationMs": dur,
            "nominalDurationMs": nominal_ms,
            "durationToleranceMs": tolerance_ms,
            "tagSource": tag_source,
            "tagEncoding": tag_encoding,
            "toneFrequencyHz": tone_hz,
            "tags": tags,
            "cover": cover,
            "lyrics": lyrics,
        }
        if summary.get("bits_per_sample"):
            entry["bitsPerSample"] = summary["bits_per_sample"]
        if summary.get("profile"):
            entry["profile"] = summary["profile"]
        if summary.get("stream_bitrate"):
            entry["streamBitrateKbps"] = round(summary["stream_bitrate"] / 1000)
        if extra:
            entry.update(extra)
        self.entries[name] = entry

    # -- generic verification ---------------------------------------------
    def _verify_valid(self, path: Path, name: str, summary: dict, *, expect_tags: dict | None = None,
                      allow_ffprobe_mojibake: bool = False) -> None:
        rc, err = decode_audio(path)
        if rc != 0 or err:
            raise RuntimeError("%s: ffmpeg full decode failed (rc=%d): %s" % (name, rc, err[-1500:]))
        if expect_tags:
            view = dict(summary["format_tags"])
            view.update({k: v for k, v in summary["stream_tags"].items() if k not in view})
            for key, expected in expect_tags.items():
                actual = view.get(key)
                if actual != expected:
                    if allow_ffprobe_mojibake:
                        continue
                    raise RuntimeError("%s: ffprobe tag %r = %r, expected %r (all tags: %r)"
                                       % (name, key, actual, expected, view))
        self.log.append("  verified %-24s codec=%-10s %s Hz ch=%d dur=%.1f ms decode=OK"
                        % (name, summary["codec"], summary["sample_rate"], summary["channels"], summary["duration_ms"]))

    # -- WAV ---------------------------------------------------------------
    def add_wav(self, name: str, sample_rate: int, channels: int, freq: float, duration_s: float) -> None:
        path = self.work / name
        synth_info = synth_wav(path, sample_rate, channels, freq, duration_s)
        data = path.read_bytes()
        summary = probe_summary(path)
        nominal_ms = int(round(duration_s * 1000))
        if summary["codec"] != "pcm_s16le" or summary["sample_rate"] != sample_rate or summary["channels"] != channels:
            raise RuntimeError("%s: unexpected ffprobe result %r" % (name, summary))
        expected_bytes = 44 + synth_info["frames"] * channels * 2
        if len(data) != expected_bytes:
            raise RuntimeError("%s: canonical WAV should be %d bytes, got %d" % (name, expected_bytes, len(data)))
        self._verify_valid(path, name, summary)
        if summary["format_tags"]:
            raise RuntimeError("%s: WAV unexpectedly carries tags: %r" % (name, summary["format_tags"]))
        peak = synth_info["peak_sample"]
        rms = (0.5 / math.sqrt(2.0))  # amplitude 0.5 sine
        entry_nominal = nominal_ms
        self._finish_entry(
            name, data, summary, nominal_ms=entry_nominal, tolerance_ms=1, fmt="wav",
            tag_source="none", tag_encoding=None, tone_hz=freq, tags=None, cover=None, lyrics=None,
            extra={
                "titleFallback": Path(name).stem,
                "frames": synth_info["frames"],
                "bitsPerSample": 16,
                "tone": {
                    "frequencyHz": freq,
                    "amplitude": 0.5,
                    "cycles": int(round(freq * duration_s)),
                    "peakSample": peak,
                    "peakDbfs": round(20.0 * math.log10(peak / 32768.0), 2),
                    "rmsDbfs": round(20.0 * math.log10(rms), 2),
                },
                "note": "Untagged PCM16 WAV. Scanner title falls back to the file stem; artists empty.",
            },
        )

    # -- container-native (ffmpeg tagged) ---------------------------------
    def add_flac(self) -> None:
        name = "sample_flac.flac"
        src = self.work / "src_flac_660_48000_stereo.wav"
        synth_wav(src, 48000, 2, 660, 2.0)
        out = self.work / name
        ffmpeg([
            "-i", str(src), "-map_metadata", "-1", "-c:a", "flac", "-compression_level", "8",
            "-ar", "48000", "-ac", "2",
            "-metadata", "TITLE=Orbital Drift", "-metadata", "ARTIST=Nova Kin", "-metadata", "ALBUM=Signals",
            "-metadata", "TRACKNUMBER=1", "-metadata", "DISCNUMBER=1",
            "-metadata", "DATE=2025", "-metadata", "YEAR=2025", "-metadata", "GENRE=Ambient",
            "-fflags", "+bitexact", "-flags:a", "+bitexact", str(out),
        ], what=name)
        data = out.read_bytes()
        summary = probe_summary(out)
        self._verify_valid(out, name, summary, expect_tags={
            "title": "Orbital Drift", "artist": "Nova Kin", "album": "Signals",
            "genre": "Ambient", "track": "1", "disc": "1", "date": "2025", "year": "2025",
        })
        self._finish_entry(
            name, data, summary, nominal_ms=2000, tolerance_ms=50, fmt="flac",
            tag_source="flac-vorbis-comment", tag_encoding="utf-8", tone_hz=660,
            tags=TAGS_SAMPLE_FLAC, cover=None, lyrics=None,
            extra={
                "rawTagKeys": ["TITLE", "ARTIST", "ALBUM", "TRACKNUMBER", "DISCNUMBER", "DATE", "YEAR", "GENRE"],
                "note": ("FLAC/Vorbis comments written as native UTF-8. Both YEAR and DATE carry 2025 so "
                         "either lofty ItemKey::Year or ItemKey::RecordingDate resolves the year; "
                         "TRACKNUMBER/DISCNUMBER are plain numbers without totals."),
            },
        )

    def add_m4a(self) -> None:
        name = "sample_m4a.m4a"
        src = self.work / "src_m4a_523_44100_stereo.wav"
        synth_wav(src, 44100, 2, 523, 2.0)
        out = self.work / name
        ffmpeg([
            "-i", str(src), "-map_metadata", "-1", "-c:a", "aac", "-profile:a", "aac_low", "-b:a", "96k",
            "-ar", "44100", "-ac", "2",
            "-metadata", "title=Aurora", "-metadata", "artist=Echo Line", "-metadata", "album=Night Geometry",
            "-metadata", "track=2", "-metadata", "disc=1", "-metadata", "date=2024",
            "-movflags", "+faststart", "-fflags", "+bitexact", str(out),
        ], what=name)
        data = out.read_bytes()
        summary = probe_summary(out)
        self._verify_valid(out, name, summary, expect_tags={
            "title": "Aurora", "artist": "Echo Line", "album": "Night Geometry",
            "track": "2", "disc": "1", "date": "2024",
        })
        if summary["codec"] != "aac" or (summary.get("profile") or "").upper() != "LC":
            raise RuntimeError("%s: expected AAC-LC, got %r/%r" % (name, summary["codec"], summary.get("profile")))
        self._finish_entry(
            name, data, summary, nominal_ms=2000, tolerance_ms=120, fmt="m4a",
            tag_source="mp4-ilst", tag_encoding="utf-8", tone_hz=523,
            tags=TAGS_SAMPLE_M4A, cover=None, lyrics=None,
            extra={
                "note": ("MP4/M4A iTunes-style atoms (©nam/©ART/©alb/trkn/disk/©day). track and disc hold a "
                         "single number only (no total). No genre atom is written."),
            },
        )

    def add_ogg(self) -> None:
        name = "sample_ogg.ogg"
        src = self.work / "src_ogg_392_44100_stereo.wav"
        synth_wav(src, 44100, 2, 392, 2.0)
        out = self.work / name
        ffmpeg([
            "-i", str(src), "-map_metadata", "-1", "-c:a", "libvorbis", "-q:a", "4",
            "-ar", "44100", "-ac", "2",
            "-metadata", "TITLE=低轨回声", "-metadata", "ARTIST=海岸线", "-metadata", "ALBUM=巡天",
            "-serial_offset", "17", "-fflags", "+bitexact", str(out),
        ], what=name)
        data = out.read_bytes()
        summary = probe_summary(out)
        self._verify_valid(out, name, summary, expect_tags={
            "title": "低轨回声", "artist": "海岸线", "album": "巡天",
        })
        self._finish_entry(
            name, data, summary, nominal_ms=2000, tolerance_ms=50, fmt="ogg",
            tag_source="ogg-vorbis-comment", tag_encoding="utf-8", tone_hz=392,
            tags=TAGS_SAMPLE_OGG, cover=None, lyrics=None,
            extra={
                "rawTagKeys": ["TITLE", "ARTIST", "ALBUM"],
                "note": "Vorbis comments live in the Ogg Vorbis comment header (ffprobe reports them as stream tags). UTF-8.",
            },
        )

    def add_opus(self) -> None:
        name = "sample_opus.opus"
        src = self.work / "src_opus_330_48000_stereo.wav"
        synth_wav(src, 48000, 2, 330, 2.0)
        out = self.work / name
        ffmpeg([
            "-i", str(src), "-map_metadata", "-1", "-c:a", "libopus", "-b:a", "64k",
            "-ar", "48000", "-ac", "2",
            "-metadata", "TITLE=Line Art", "-metadata", "ARTIST=Vector", "-metadata", "ALBUM=Blueprints",
            "-serial_offset", "23", "-fflags", "+bitexact", str(out),
        ], what=name)
        data = out.read_bytes()
        summary = probe_summary(out)
        self._verify_valid(out, name, summary, expect_tags={
            "title": "Line Art", "artist": "Vector", "album": "Blueprints",
        })
        self._finish_entry(
            name, data, summary, nominal_ms=2000, tolerance_ms=50, fmt="opus",
            tag_source="opus-vorbis-comment", tag_encoding="utf-8", tone_hz=330,
            tags=TAGS_SAMPLE_OPUS, cover=None, lyrics=None,
            extra={
                "rawTagKeys": ["TITLE", "ARTIST", "ALBUM"],
                "note": ("Ogg Opus (RFC 7845); ffprobe reports container 'ogg', codec 'opus', 48 kHz. Opus is "
                         "decoded at 48 kHz; duration includes the codec pre-skip/padding (~2.0065 s). Tags are "
                         "Vorbis comments in the OpusTags header (ffprobe reports them as stream tags)."),
            },
        )

    # -- hand-tagged MP3s --------------------------------------------------
    def _base_mp3(self) -> bytes:
        src = self.work / "src_mp3_440_44100_stereo.wav"
        synth_wav(src, 44100, 2, 440, 2.0)
        out = self.work / "base_audio_only.mp3"
        ffmpeg([
            "-i", str(src), "-map_metadata", "-1", "-c:a", "libmp3lame", "-b:a", "192k",
            "-ar", "44100", "-ac", "2",
            "-id3v2_version", "0", "-write_id3v1", "0", "-write_xing", "1",
            "-fflags", "+bitexact", "-flags:a", "+bitexact", str(out),
        ], what="base mp3 audio")
        data = out.read_bytes()
        if data[:3] == b"ID3" or not (data[0] == 0xFF and (data[1] & 0xE0) == 0xE0):
            raise RuntimeError("base mp3 unexpectedly starts with %r (expected a bare MPEG frame sync)" % data[:4])
        return data

    def _add_mp3(self, name: str, data: bytes, *, summary_expected_duration_tol: int,
                 tag_source: str, tag_encoding: str, tags: dict | None,
                 expect_tags: dict | None = None, allow_ffprobe_mojibake: bool = False,
                 cover: dict | None = None, lyrics: dict | None = None,
                 raw_tag_note: str = "", extra: dict | None = None, expect_cover_png: bytes | None = None) -> None:
        path = self.work / name
        path.write_bytes(data)
        summary = probe_summary(path)
        if summary["codec"] != "mp3" or summary["sample_rate"] != 44100 or summary["channels"] != 2:
            raise RuntimeError("%s: unexpected ffprobe audio properties: %r" % (name, summary))
        self._verify_valid(path, name, summary, expect_tags=expect_tags, allow_ffprobe_mojibake=allow_ffprobe_mojibake)
        if expect_cover_png is not None:
            extracted = self.work / (name + ".cover.png")
            ffmpeg(["-i", str(path), "-map", "0:v:0", "-c", "copy", "-frames:v", "1", "-f", "image2", str(extracted)],
                   what=name + " cover extraction")
            got = extracted.read_bytes()
            if got != expect_cover_png:
                raise RuntimeError("%s: embedded APIC PNG not extracted byte-identically (got %d bytes, want %d)"
                                   % (name, len(got), len(expect_cover_png)))
            self.log.append("  verified %-24s embedded APIC PNG extracted byte-identically (%d bytes)" % (name, len(got)))
        e = dict(extra or {})
        if raw_tag_note:
            e["note"] = raw_tag_note
        self._finish_entry(
            name, data, summary, nominal_ms=2000, tolerance_ms=summary_expected_duration_tol, fmt="mp3",
            tag_source=tag_source, tag_encoding=tag_encoding, tone_hz=440, tags=tags, cover=cover, lyrics=lyrics,
            extra=e or None,
        )

    def add_mp3s(self) -> None:
        base = self._base_mp3()
        self.log.append("  base MP3 audio payload: %d bytes, starts with bare MPEG frame sync (no ID3)" % len(base))

        # ---- sample_mp3.mp3 : ID3v2.3, UTF-16LE+BOM (encoding byte 1) --------
        frames = [
            ("TIT2", id3_text_utf16("星尘漫游")),
            ("TPE1", id3_text_utf16("林深; 苏晚")),
            ("TALB", id3_text_utf16("轨道之外")),
            ("TPE2", id3_text_utf16("林深")),
            ("TCON", id3_text_utf16("Electronic")),
            ("TRCK", id3_text_utf16("3/12")),
            ("TPOS", id3_text_utf16("2/2")),
            ("TYER", id3_text_utf16("2026")),
        ]
        self._add_mp3(
            "sample_mp3.mp3", id3v2_tag(frames, 3) + base, summary_expected_duration_tol=120,
            tag_source="id3v2.3", tag_encoding="utf-16", tags=TAGS_SAMPLE_MP3,
            expect_tags={"title": "星尘漫游", "artist": "林深; 苏晚", "album": "轨道之外",
                         "album_artist": "林深", "genre": "Electronic", "track": "3/12", "disc": "2/2",
                         "date": "2026"},
            raw_tag_note=("ID3v2.3, 8 text frames, every frame encoding byte 1 (UTF-16LE with BOM, NUL(16) "
                          "terminated). TYER=2026. TPE1 '林深; 苏晚' splits on ';' into two artists; TPE2 is "
                          "NOT split. TCON is the literal string 'Electronic' (not a numeric genre reference). "
                          "TRCK=3/12, TPOS=2/2. No ID3v1 tag."),
        )

        # ---- legacy_gbk.mp3 : ID3v2.3 encoding byte 0, raw GBK --------------
        gbk = lambda s: s.encode("gbk")  # noqa: E731
        frames = [
            ("TIT2", id3_text_raw_latin1(gbk("夜航星图"))),
            ("TPE1", id3_text_raw_latin1(gbk("陈默"))),
            ("TALB", id3_text_raw_latin1(gbk("旧磁带"))),
            ("TCON", id3_text_raw_latin1(gbk("流行"))),
        ]
        self._add_mp3(
            "legacy_gbk.mp3", id3v2_tag(frames, 3) + base, summary_expected_duration_tol=120,
            tag_source="id3v2.3", tag_encoding="gb18030", tags=TAGS_LEGACY_GBK,
            allow_ffprobe_mojibake=True,
            raw_tag_note=("ID3v2.3 with 4 text frames whose encoding byte is 0 (nominally ISO-8859-1) but whose "
                          "payload is raw GBK/GB18030 bytes: TIT2 夜航星图, TPE1 陈默, TALB 旧磁带, TCON 流行. "
                          "No year/track/album-artist frames, no ID3v1. ffprobe mis-decodes these as Latin-1 "
                          "(mojibake), so only the raw bytes + Python codec round-trip are authoritative."),
        )
        # raw byte assertions for the legacy fixtures (independent of ffprobe)
        assert gbk("夜航星图") == bytes.fromhex("d2b9babd d0c7cdbc".replace(" ", ""))
        assert gbk("陈默") == bytes.fromhex("b3c2c4ac")
        assert gbk("旧磁带") == bytes.fromhex("bec9b4c5b4f8")
        assert gbk("流行") == bytes.fromhex("c1f7d0d0")

        # ---- legacy_shiftjis.mp3 : ID3v2.3 encoding byte 0, raw Shift-JIS ---
        sj = lambda s: s.encode("shift_jis")  # noqa: E731
        frames = [
            ("TIT2", id3_text_raw_latin1(sj("星の航路"))),
            ("TPE1", id3_text_raw_latin1(sj("佐藤遥"))),
            ("TALB", id3_text_raw_latin1(sj("夜空"))),
        ]
        self._add_mp3(
            "legacy_shiftjis.mp3", id3v2_tag(frames, 3) + base, summary_expected_duration_tol=120,
            tag_source="id3v2.3", tag_encoding="shift_jis", tags=TAGS_LEGACY_SHIFTJIS,
            allow_ffprobe_mojibake=True,
            raw_tag_note=("ID3v2.3, 3 text frames with encoding byte 0 but raw Shift-JIS bytes: TIT2 星の航路, "
                          "TPE1 佐藤遥, TALB 夜空. No genre/year/track frames, no ID3v1."),
        )
        assert sj("星の航路") == bytes.fromhex("90af82cc8d719848")
        assert sj("佐藤遥") == bytes.fromhex("8db293a19779")
        assert sj("夜空") == bytes.fromhex("96e98bf3")

        # ---- legacy_big5.mp3 : ID3v2.3 encoding byte 0, raw Big5 ------------
        b5 = lambda s: s.encode("big5")  # noqa: E731
        frames = [
            ("TIT2", id3_text_raw_latin1(b5("夜空中最亮的星"))),
            ("TPE1", id3_text_raw_latin1(b5("五月天"))),
        ]
        assert b5("夜空中最亮的星") == bytes.fromhex("a95daac5a4a4b3ccab47aabaac50")
        assert b5("五月天") == bytes.fromhex("a4ada4eba4d1")
        self._add_mp3(
            "legacy_big5.mp3", id3v2_tag(frames, 3) + base, summary_expected_duration_tol=120,
            tag_source="id3v2.3", tag_encoding="big5", tags=TAGS_LEGACY_BIG5,
            allow_ffprobe_mojibake=True,
            raw_tag_note=("ID3v2.3, 2 text frames with encoding byte 0 but raw Big5 bytes: TIT2 夜空中最亮的星, "
                          "TPE1 五月天. Album/album artist/genre/year/track are absent (album is null), no ID3v1. "
                          "Text only; audio is the same synthetic 440 Hz tone as sample_mp3.mp3."),
        )

        # ---- legacy_id3v1_gbk.mp3 : audio + ID3v1 only ----------------------
        assert gbk("旧时光") == bytes.fromhex("bec9cab1b9e2") and gbk("老歌") == bytes.fromhex("c0cfb8e8")
        v1 = id3v1_tag(title=gbk("旧时光"), artist=gbk("老歌"), album=b"", year=b"", comment=b"", genre=0xFF)
        self._add_mp3(
            "legacy_id3v1_gbk.mp3", base + v1, summary_expected_duration_tol=120,
            tag_source="id3v1", tag_encoding="gb18030", tags=TAGS_LEGACY_ID3V1_GBK,
            allow_ffprobe_mojibake=True,
            expect_tags=None,
            raw_tag_note=("No ID3v2 tag at all. The MPEG audio is followed by a single 128-byte ID3v1 tag: "
                          "'TAG' + title 旧时光 (GBK) + artist 老歌 (GBK) + album empty + year blank + comment "
                          "empty + genre byte 0xFF (unset). Title/artist must be recovered from ID3v1 with "
                          "legacy CJK decoding (gb18030)."),
        )
        # sanity: the ID3v1 tag is the final 128 bytes and ffprobe at least sees the ASCII-ish framing
        e = self.entries["legacy_id3v1_gbk.mp3"]
        assert e["tags"]["album"] is None and e["tags"]["year"] is None and e["tags"]["genres"] == []

        # ---- multidisc_utf16.mp3 : ID3v2.3 UTF-16, disc 2/2, track 5/10, "A / B"
        frames = [
            ("TIT2", id3_text_utf16("双碟终章")),
            ("TPE1", id3_text_utf16("Alpha / Beta")),
            ("TALB", id3_text_utf16("双碟合集")),
            ("TPE2", id3_text_utf16("Alpha")),
            ("TCON", id3_text_utf16("Synthwave")),
            ("TRCK", id3_text_utf16("5/10")),
            ("TPOS", id3_text_utf16("2/2")),
            ("TYER", id3_text_utf16("2024")),
        ]
        self._add_mp3(
            "multidisc_utf16.mp3", id3v2_tag(frames, 3) + base, summary_expected_duration_tol=120,
            tag_source="id3v2.3", tag_encoding="utf-16", tags=TAGS_MULTIDISC_UTF16,
            expect_tags={"title": "双碟终章", "artist": "Alpha / Beta", "album": "双碟合集",
                         "album_artist": "Alpha", "genre": "Synthwave", "track": "5/10", "disc": "2/2",
                         "date": "2024"},
            raw_tag_note=("ID3v2.3, UTF-16LE+BOM text frames. Multi-disc: TPOS='2/2' (disc 2 of 2), "
                          "TRCK='5/10' (track 5 of 10). TPE1='Alpha / Beta' is a v2.3 multi-artist value using "
                          "the '/' separator -> artists ['Alpha','Beta']; TPE2='Alpha' is the album artist and "
                          "is not split. TYER=2024."),
        )

        # ---- with_cover.mp3 : ID3v2.3 UTF-16 + APIC PNG ---------------------
        png = make_solid_png(COVER_SIZE, COVER_SIZE, COVER_RGB)
        png_sha = sha256_bytes(png)
        frames = [
            ("TIT2", id3_text_utf16("封面试听")),
            ("TPE1", id3_text_utf16("程序合成")),
            ("TALB", id3_text_utf16("证据集")),
            ("TCON", id3_text_utf16("Test")),
            ("TRCK", id3_text_utf16("2/2")),
            ("TYER", id3_text_utf16("2026")),
            ("APIC", apic_frame(png, mime="image/png", picture_type=3, description="")),
        ]
        cover_expected = {
            "embedded": True,
            "frame": "APIC",
            "mime": "image/png",
            "pictureType": 3,
            "pictureTypeName": "front cover",
            "description": "",
            "width": COVER_SIZE,
            "height": COVER_SIZE,
            "color": "#%02X%02X%02X" % COVER_RGB,
            "rgb": list(COVER_RGB),
            "pngBytes": len(png),
            "pngSha256": png_sha,
            "note": ("Programmatically generated 64x64 8-bit RGB PNG filled with one pure colour (#%02X%02X%02X). "
                     "Stored in a single ID3v2.3 APIC frame (encoding 0, mime image/png, picture type 3 = front "
                     "cover, empty description). Extracted cover bytes must sha256-match pngSha256 exactly."
                     % COVER_RGB),
        }
        self._add_mp3(
            "with_cover.mp3", id3v2_tag(frames, 3) + base, summary_expected_duration_tol=120,
            tag_source="id3v2.3", tag_encoding="utf-16", tags=TAGS_WITH_COVER,
            expect_tags={"title": "封面试听", "artist": "程序合成", "album": "证据集", "genre": "Test",
                         "track": "2/2", "date": "2026"},
            cover=cover_expected, expect_cover_png=png,
            raw_tag_note=("ID3v2.3 UTF-16 text frames + one APIC frame carrying an embedded PNG front cover "
                          "(64x64 pure colour). No ID3v1."),
        )

        # ---- with_lyrics.mp3 : ID3v2.4 UTF-8 (synchsafe sizes) + sidecar .lrc
        frames = [
            ("TIT2", id3_text_utf8("星海拾遗")),
            ("TPE1", id3_text_utf8("测试歌手")),
            ("TALB", id3_text_utf8("证据集")),
            ("TCON", id3_text_utf8("Ballad")),
            ("TRCK", id3_text_utf8("4/4")),
            ("TDRC", id3_text_utf8("2026")),
        ]
        lrc_bytes = SIDECAR_LRC.encode("utf-8")
        lyrics_expected = {
            "source": "sidecar",
            "synced": True,
            "sidecarFile": "with_lyrics.lrc",
            "sidecarBytes": len(lrc_bytes),
            "sidecarSha256": sha256_bytes(lrc_bytes),
            "encoding": "utf-8",
            "lineEnding": "LF",
            "metadata": LRC_METADATA,
            "lines": LRC_LINES,
            "note": ("Sidecar lyrics: UTF-8 (no BOM), LF line endings. [ti:]/[ar:]/[al:] metadata tags are not "
                     "lyric lines. The last source line carries two timestamps ([00:01.60][00:01.80]) and expands "
                     "to two timed lines; the expected 'lines' list is in ascending time order, which here is "
                     "also the order obtained by expanding timestamps left-to-right."),
        }
        self._add_mp3(
            "with_lyrics.mp3", id3v2_tag(frames, 4) + base, summary_expected_duration_tol=120,
            tag_source="id3v2.4", tag_encoding="utf-8", tags=TAGS_WITH_LYRICS,
            expect_tags={"title": "星海拾遗", "artist": "测试歌手", "album": "证据集", "genre": "Ballad",
                         "track": "4/4", "date": "2026"},
            lyrics=lyrics_expected,
            raw_tag_note=("ID3v2.4 tag: header version 04 00, frame sizes and tag size are synchsafe integers. "
                          "6 text frames with encoding byte 3 (UTF-8): TIT2/TPE1/TALB/TCON/TRCK/TDRC. TDRC='2026' "
                          "is the v2.4 recording-time frame (no TYER). No embedded USLT; lyrics live in the "
                          "sidecar with_lyrics.lrc next to the MP3."),
        )
        self.sidecars["with_lyrics.lrc"] = lrc_bytes

        # ---- corrupt.mp3 : deterministic bytes with no valid frame sync ------
        name = "corrupt.mp3"
        rng = random.Random(0xAE20A3E0)
        noise = b"\x00\x11\x22\x33" + bytes(rng.randrange(0, 0xFF) for _ in range(4092))
        assert noise[:3] != b"ID3" and 0xFF not in noise
        path = self.work / name
        path.write_bytes(noise)
        rc, err = decode_audio(path)
        if rc == 0:
            raise RuntimeError("corrupt.mp3 unexpectedly decodes successfully")
        p = run_tool([FFPROBE, "-v", "error", "-show_format", "-show_streams", "-of", "json", str(path)])
        if p.returncode == 0:
            raise RuntimeError("corrupt.mp3 unexpectedly probes as a valid media file")
        self.files[name] = noise
        self.entries[name] = {
            "kind": "corrupt",
            "bytes": len(noise),
            "sha256": sha256_bytes(noise),
            "format": "mp3",
            "corrupt": True,
            "expectedDecodeError": True,
            "tagSource": "none",
            "tagEncoding": None,
            "tags": None,
            "cover": None,
            "lyrics": None,
            "note": ("4096 deterministic pseudo-random bytes (random.Random(0xAE20A3E0), values 0x00-0xFE only, "
                     "so there is no 0xFF MPEG frame sync and no leading 'ID3'). ffmpeg decoding fails and ffprobe "
                     "reports no valid format. Audio probe must return Err (CorruptStream / UnsupportedFormat), "
                     "never panic; scanner marks it failed."),
        }
        self.log.append("  verified %-24s corrupt bytes: ffmpeg decode rc=%d, ffprobe rc=%d (both failed as expected)"
                        % (name, rc, p.returncode))


# --------------------------------------------------------------------------
# main
# --------------------------------------------------------------------------
def resolve_tools(args) -> tuple[str, str]:
    global FFMPEG, FFPROBE
    ffmpeg_path = args.ffmpeg or next((c for c in DEFAULT_FFMPEG_CANDIDATES if c and Path(c).is_file()), "")
    if not ffmpeg_path:
        found = shutil.which("ffmpeg")
        if found:
            ffmpeg_path = found
    if not ffmpeg_path or not Path(ffmpeg_path).is_file():
        print("ERROR: ffmpeg not found (pass --ffmpeg PATH). Tried: %s" % DEFAULT_FFMPEG_CANDIDATES, file=sys.stderr)
        sys.exit(2)
    ffprobe_path = args.ffprobe or os.environ.get("AERO_FFPROBE", "")
    if not ffprobe_path:
        sibling = Path(ffmpeg_path).with_name("ffprobe.exe" if os.name == "nt" else "ffprobe")
        if sibling.is_file():
            ffprobe_path = str(sibling)
        else:
            ffprobe_path = shutil.which("ffprobe") or ""
    if not ffprobe_path or not Path(ffprobe_path).is_file():
        print("ERROR: ffprobe not found next to ffmpeg (pass --ffprobe PATH).", file=sys.stderr)
        sys.exit(2)
    FFMPEG, FFPROBE = str(Path(ffmpeg_path).resolve()), str(Path(ffprobe_path).resolve())
    return FFMPEG, FFPROBE


def atomic_write(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists() and path.read_bytes() == data:
        return
    fd, tmp_name = tempfile.mkstemp(prefix=path.name + ".", suffix=".tmp", dir=str(path.parent))
    try:
        with os.fdopen(fd, "wb") as fh:
            fh.write(data)
            fh.flush()
            os.fsync(fh.fileno())
        os.replace(tmp_name, path)
    finally:
        if os.path.exists(tmp_name):
            os.unlink(tmp_name)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate deterministic Aero Music audio fixtures.")
    parser.add_argument("--ffmpeg", default=None, help="path to ffmpeg.exe")
    parser.add_argument("--ffprobe", default=None, help="path to ffprobe.exe")
    parser.add_argument("--out-dir", default=str(DEFAULT_AUDIO_DIR), help="output directory (default tests/fixtures/audio)")
    parser.add_argument("--quiet", action="store_true", help="only print the summary table")
    args = parser.parse_args(argv)
    resolve_tools(args)
    out_dir = Path(args.out_dir).resolve()
    ffmpeg_ver = ffmpeg_version()
    print("Aero fixtures: ffmpeg = %s" % FFMPEG)
    print("               %s" % ffmpeg_ver)
    print("               python = %s (%s)" % (platform.python_version(), sys.platform))
    print("               output = %s" % out_dir)

    with tempfile.TemporaryDirectory(prefix="aero-fixtures-") as tmp:
        b = FixtureBuilder(Path(tmp))
        # --- WAV pure tones (stdlib synthesis) ---
        b.add_wav("tone_440_1s.wav", 44100, 2, 440.0, 1.0)
        b.add_wav("tone_660_2s.wav", 48000, 1, 660.0, 2.0)
        b.add_wav("tone_a4_1s.wav", 48000, 2, 440.0, 1.0)
        # --- container-native tagged files (ffmpeg) ---
        b.add_flac()
        b.add_m4a()
        b.add_ogg()
        b.add_opus()
        # --- hand-tagged MP3 family ---
        b.add_mp3s()

        # ---- ordering: spec order first, then the two extra evidence fixtures ----
        order = [
            "tone_440_1s.wav", "tone_660_2s.wav", "tone_a4_1s.wav",
            "sample_mp3.mp3", "sample_flac.flac", "sample_m4a.m4a", "sample_ogg.ogg", "sample_opus.opus",
            "legacy_gbk.mp3", "legacy_shiftjis.mp3", "legacy_big5.mp3", "legacy_id3v1_gbk.mp3",
            "multidisc_utf16.mp3", "corrupt.mp3", "with_cover.mp3", "with_lyrics.mp3",
        ]
        assert set(order) == set(b.files), (set(order) ^ set(b.files))
        files = {name: b.entries[name] for name in order}

        sidecars = {}
        for name, data in b.sidecars.items():
            sidecars[name] = {
                "bytes": len(data),
                "sha256": sha256_bytes(data),
                "encoding": "utf-8",
                "lineEnding": "LF",
                "metadata": LRC_METADATA,
                "lines": LRC_LINES,
            }

        total_audio_bytes = sum(len(b.files[n]) for n in order)
        largest = max(order, key=lambda n: len(b.files[n]))
        expected = {
            "schemaVersion": 1,
            "description": ("Expected metadata for Aero Music synthetic audio fixtures. Everything here is "
                            "programmatically generated (pure sine tones, tags and cover); no real recordings, "
                            "lyrics or artwork are included."),
            "generator": "tools/gen_fixtures.py",
            "generatedWith": {"ffmpeg": ffmpeg_ver, "python": platform.python_version()},
            "audioDir": "tests/fixtures/audio",
            "mirror": "tests/fixtures/expected.json",
            "fieldNotes": {
                "files": "Keyed by file name inside tests/fixtures/audio/. Order follows architecture-freeze.md section 6.",
                "durationMs": "Duration measured by ffprobe on the generated file (format.duration, rounded to 0.1 ms).",
                "nominalDurationMs": "Intended synthetic duration; assertions should allow durationToleranceMs.",
                "tags": "Semantic tag values a correct scanner should expose. artists/genres are already split per the scanner split rules; 'raw' preserves the literal multi-value tag text where it differs from the split form. Absent fields are null / [].",
                "tagEncoding": "Expected tag_encoding label: gb18030 | shift_jis | big5 | utf-16 | utf-8 | null (untagged).",
                "tagSource": "Where the tags live.",
                "toneFrequencyHz": "Dominant frequency of the generated sine (may be verified on decoded PCM).",
                "format": "Scanner-level format (lower-case extension family).",
                "container": "ffprobe format_name.",
            },
            "files": files,
            "sidecars": sidecars,
            "totals": {
                "audioFileCount": len(order),
                "validAudioFileCount": sum(1 for n in order if not b.entries[n].get("corrupt")),
                "corruptFileCount": sum(1 for n in order if b.entries[n].get("corrupt")),
                "audioBytes": total_audio_bytes,
                "largestAudioFile": {"name": largest, "bytes": len(b.files[largest])},
                "sidecarCount": len(sidecars),
                "note": ("The three WAV fixtures are PCM16 and their size is fixed by the mandated sample "
                         "rate/channels/duration (176,444 / 192,044 / 192,044 bytes). That is larger than "
                         "80 KB per file; no valid PCM16 WAV with those parameters can be smaller."),
            },
        }
        expected_text = json.dumps(expected, ensure_ascii=False, indent=2) + "\n"
        expected_bytes = expected_text.encode("utf-8")

        # ---- write outputs (only files whose bytes changed) ----------------
        print("\nVerification log:")
        if not args.quiet:
            for line in b.log:
                print(line)
        print("\nFiles in %s:" % out_dir)
        out_dir.mkdir(parents=True, exist_ok=True)
        changed = 0
        for name in order:
            dest = out_dir / name
            data = b.files[name]
            status = "unchanged"
            if not dest.exists():
                status = "created"
            elif dest.read_bytes() != data:
                status = "updated"
            # remove stale staging/temp files accidentally left from older versions? none expected
            atomic_write(dest, data)
            if status != "unchanged":
                changed += 1
            print("  %-9s %-24s %8d bytes  sha256=%s" % (status, name, len(data), sha256_bytes(data)[:16] + "…"))
        for name, data in b.sidecars.items():
            dest = out_dir / name
            status = "unchanged" if dest.exists() and dest.read_bytes() == data else ("created" if not dest.exists() else "updated")
            atomic_write(dest, data)
            if status != "unchanged":
                changed += 1
            print("  %-9s %-24s %8d bytes  sha256=%s" % (status, name, len(data), sha256_bytes(data)[:16] + "…"))
        ep = out_dir / "expected.json"
        ep_status = "unchanged" if ep.exists() and ep.read_bytes() == expected_bytes else ("created" if not ep.exists() else "updated")
        atomic_write(ep, expected_bytes)
        print("  %-9s %-24s %8d bytes  sha256=%s" % (ep_status, "expected.json", len(expected_bytes), sha256_bytes(expected_bytes)[:16] + "…"))
        if out_dir == DEFAULT_AUDIO_DIR.resolve():
            mp = MIRROR_EXPECTED
            m_status = "unchanged" if mp.exists() and mp.read_bytes() == expected_bytes else ("created" if not mp.exists() else "updated")
            atomic_write(mp, expected_bytes)
            print("  %-9s %-24s %8d bytes (mirror)" % (m_status, str(mp.relative_to(ROOT)).replace("\\", "/"), len(expected_bytes)))
        print("\nTotal: %d audio files (%d valid + 1 corrupt), %d bytes; %d sidecar(s); %d changed."
              % (len(order), len(order) - 1, total_audio_bytes, len(b.sidecars), changed))
        print("Largest audio file: %s (%d bytes)." % (largest, len(b.files[largest])))
        # budget guard rails
        if total_audio_bytes > int(2.5 * 1024 * 1024):
            print("ERROR: total audio size exceeds 2.5 MiB budget", file=sys.stderr)
            return 1
        for name in order:
            if name.endswith(".mp3") and len(b.files[name]) > 80 * 1024:
                print("ERROR: %s exceeds 80 KiB" % name, file=sys.stderr)
                return 1
    print("OK: fixtures generated and verified.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
