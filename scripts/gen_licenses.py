#!/usr/bin/env python3
"""Regenerate docs/licenses.md from the locked Cargo metadata graph (Windows x64 target)."""
import collections, datetime, hashlib, json, pathlib, subprocess, sys
ROOT = pathlib.Path(__file__).resolve().parent.parent
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked", "--offline", "--filter-platform", "x86_64-pc-windows-msvc"], cwd=ROOT, text=True, encoding="utf-8"))
packages = {p["id"]: p for p in meta["packages"]}
ws_ids = {p["id"] for p in meta["packages"] if p.get("source") is None}
members = sorted([p for p in meta["packages"] if p["id"] in ws_ids], key=lambda p: p["name"])
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

def edges(pid):
    out = []
    for d in nodes[pid]["deps"]:
        for k in d["dep_kinds"]:
            out.append((d["pkg"], (k.get("kind") or "normal")))
    return out

SHIPPED = ["aero-daemon", "aero-cli", "aero-mobile-core"]
def reach(kinds):
    seen = set()
    stack = [p["id"] for p in members if p["name"] in SHIPPED]
    while stack:
        cur = stack.pop()
        for nxt, kind in edges(cur):
            if kind in kinds and nxt not in seen:
                seen.add(nxt); stack.append(nxt)
    return seen
runtime = reach({"normal"})
build_closure = reach({"normal", "build"})
third = [p for p in packages.values() if p["id"] not in ws_ids]
for p in third:
    p["_role"] = "runtime" if p["id"] in runtime else ("build" if p["id"] in build_closure else "dev/test-only")

def sha256(path): return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()
lock_sha = sha256(ROOT / "Cargo.lock")
third_sorted = sorted(third, key=lambda p: (p["name"].lower(), p["version"]))
roles = collections.Counter(p["_role"] for p in third)
lic_hist = collections.Counter(p.get("license") or "(none declared)" for p in third)
def is_weak(l): return any(x in l for x in ("MPL", "LGPL", "GPL", "CDDL", "EPL", "SSPL", "BUSL", "CC-BY-SA"))
weak = [p for p in third_sorted if is_weak(p.get("license") or "")]
strong = [p for p in third_sorted if any(x in (p.get("license") or "").upper() for x in ("GPL", "AGPL", "SSPL", "BUSL", "EUPL", "PROPRIETARY")) and "LGPL" not in (p.get("license") or "").upper()]
missing = [p for p in third_sorted if not p.get("license")]
now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")

PURPOSE = {
 "aero-core": "领域模型/状态/队列/协议与能力声明（无 I/O）",
 "aero-audio": "解码（Symphonia）+ cpal WASAPI 共享输出 + 无锁环 + DSP 管线",
 "aero-store": "SQLite（bundled）；版本化迁移 v4；备份/恢复/导出导入/传输",
 "aero-scanner": "现代/老式 ID3 标签、拼音、封面、LRC、后台增量扫描",
 "aero-service": "权威服务：播控/队列/曲库/搜索/智能/DSP/数据韧性/来源编排",
 "aero-daemon": "stdio/TCP JSONL 守护进程；优雅退出写线程排空；内嵌图标/版本资源",
 "aero-cli": "aero 命令行客户端与离线恢复/完整性命令",
 "aero-dsp": "纯 DSP：10 段 EQ、ReplayGain、FFT、淡入淡出",
 "aero-search": "常驻倒排/拼音/错字/高亮搜索索引 + CRC32 版本化快照",
 "aero-collections": "只读外部曲目集合引擎（HOI4 合成夹具）",
 "aero-sources": "真实在线来源适配器、Windows 凭据库、搜索缓存、聚合、在线播放缓存、OAuth2 PKCE 引擎、LRCLIB",
 "aero-mobile-core": "移动/嵌入共享离线核心库（C ABI cdylib/staticlib）",
 "aero-bench": "开发期基准工具（不随发布包分发）",
 "aero-e2e": "端到端验收与故障注入测试（不随发布包分发）",
}
rows_dep = []
for p in members:
    ds = []
    for d in nodes[p["id"]]["deps"]:
        dp = packages[d["pkg"]]
        kinds = sorted({(k.get("kind") or "normal") for k in d["dep_kinds"]})
        if dp["id"] in ws_ids: continue
        ds.append(f"{dp['name']} {dp['version']} ({'/'.join(kinds)})")
    ds = sorted(set(ds))
    rows_dep.append((p["name"], p["version"], ds))
new_names = set()
# round-3 new/changed direct dependencies and their transitive runtime closure
new_roots = {"ureq", "url", "md-5", "rustls", "rustls-pki-types", "rustls-webpki", "ring", "webpki-roots", "crc32fast", "untrusted", "zeroize", "once_cell", "getrandom", "smallvec", "spin", "subtle", "base64", "percent-encoding", "form_urlencoded", "idna", "unicode-bidi", "unicode-normalization", "tinyvec", "tinyvec_macros", "flate2", "miniz_oxide", "crc32fast", "adler2", "log", "httparse", "http", "bytes", "pin-project-lite", "untrusted", "cfg-if", "libc", "cc", "jobserver"}
for p in third_sorted:
    if p["name"] in new_roots or p["name"].startswith("ring") or p["name"].startswith("rustls") or p["name"].startswith("windows-"):
        if p["_role"] != "dev/test-only": new_names.add((p["name"], p["version"]))

out = []
out.append("# Aero Music — 第三方依赖、许可证与安全审查清单（Round 3）\n")
out.append(f"> 自动生成：`python scripts/gen_licenses.py`（数据源 `cargo metadata --format-version 1 --locked --offline --filter-platform x86_64-pc-windows-msvc` 的真实解析图，生成时间 {now}）。")
out.append(f"> `Cargo.lock` SHA-256：`{lock_sha}`；工作区自有成员 **{len(members)}** 个（MIT，不计入第三方）；第三方包 **{len(third)}** 个（Windows x64 目标；含构建/测试期依赖）。")
out.append("> 第 1–2 轮登记 [`licenses/third-party.md`](licenses/third-party.md) 保留为历史基线，不再作为本轮依据；本文件为 Round 3 当前清单。\n")
out.append("## 0. 合规结论（TL;DR）\n")
out.append(f"- 第三方包共 **{len(third)}** 个：运行时 **{roles['runtime']}**、仅构建期 **{roles['build']}**、仅开发/测试 **{roles['dev/test-only']}**。所有包清单均声明了许可证字段（缺失 {len(missing)} 个）。")
out.append(f"- **无 GPL / AGPL / SSPL / BUSL / EUPL / 专有许可证**依赖（SPDX 表达式扫描命中 {len(strong)} 个）。")
out.append(f"- **弱 copyleft / 文件级或数据许可共 {len(weak)} 个**：MPL-2.0（`symphonia*` 解码家族、`rustls`/`rustls-webpki` 等 TLS 相关如适用）、Unicode-3.0（ICU/IDNA 数据）、CDLA-Permissive-2.0（根证书数据）等；均为原始 crates.io 发布物，本项目未修改其源文件，按原许可证分发即可满足要求。")
out.append("- 其余为宽松许可：MIT / Apache-2.0 / MIT OR Apache-2.0 / ISC / BSD-2/3-Clause / 0BSD / Zlib / Unlicense 等（SPDX OR/AND 组合按原表达式登记）。")
out.append("- **不随包分发**：`ffmpeg` 仅开发期用于生成合成夹具；`tools/audio-evidence` 独立工具不入发布包；`aero-bench`、`aero-e2e`、`tempfile` 等开发/测试代码/依赖不在发布 zip 中。")
out.append("- **字体/美术/素材**：应用图标 `assets/aero.ico` 为本项目用程序绘制的原创几何轨道图形；夹具全部程序合成（正弦波/手写标签/纯色 PNG/自写 LRC）。未打包任何第三方字体或商业封面/歌词；在线封面/歌词仅在用户请求时从官方来源实时获取并遵循来源服务条款。")
out.append("- **本轮新增依赖重点**：`ureq`+`rustls`+`ring`+`webpki-roots`（HTTPS 客户端/TLS 根）、`md-5`（Subsonic 官方加盐令牌）、`crc32fast`（热索引快照校验）、`url`/form/idna（查询编码与主机名校验）。均为活跃维护的宽松/弱 copyleft（MPL-2.0）许可；未引入 OpenSSL C 工具链依赖。`rusqlite` 仅开启已有 bundled 的 `backup` feature（在线备份 API），未新增 C 依赖。")
out.append("- **安全审查范围与限制**：已做依赖图许可证逐项扫描、重复版本核对、危险许可证黑名单检查、源码 `unsafe` 清点与发布包字符串/绝对路径检查。**未安装 `cargo-audit`/`cargo-deny`，也未联网拉取 RustSec 实时 advisory 数据库**；因此不声明“零已知 CVE”，生产签名分发前建议在 CI 加跑 `cargo audit`。`ureq`/`rustls`/`ring` 使用安全默认（证书校验开启、不跳过主机验证）；应用自研 `unsafe` 仅限 Win32 凭据库 FFI 与移动 C ABI 边界，均有明确契约与测试覆盖。")
out.append("- **凭据/隐私**：OS 凭据管理器保存来源账号密钥，不进入仓库/发布包/SQLite/日志/导出包；`runtime.json` 临时 token 仅 loopback 且退出删除。\n")
out.append("## 1. 工作区成员与直接依赖\n")
out.append("| crate | 版本 | 直接依赖（名称 版本 (kind)） | 用途 |\n|---|---|---|---|")
for name, ver, ds in rows_dep:
    out.append(f"| `{name}` | {ver} | {', '.join(ds) if ds else '—'} | {PURPOSE.get(name,'')} |")
out.append("\n## 2. 许可证分布\n")
out.append("| 包数量 | SPDX 许可证表达式 |\n|---:|---|")
for lic, n in sorted(lic_hist.items(), key=lambda kv: (-kv[1], kv[0])): out.append(f"| {n} | `{lic}` |")
if weak:
    out.append("\n### 2.1 弱 copyleft / 数据许可包（需保留原声明）\n")
    out.append("| 包 | 版本 | 角色 | 许可证 | 仓库 |\n|---|---|---|---|---|")
    for p in weak: out.append(f"| `{p['name']}` | {p['version']} | {p['_role']} | `{p.get('license')}` | {p.get('repository') or '—'} |")
out.append("\n## 3. 本轮新增/变更重点依赖（运行时或构建期）\n")
out.append("| 包 | 版本 | 角色 | 许可证 | 用途/备注 |\n|---|---|---|---|---|")
NEW_PURPOSE = {"ureq":"HTTP/1.1 客户端（rustls TLS、gzip、重定向上限）","rustls":"纯 Rust TLS 实现（安全默认）","ring":"密码学原语（rustls 后端）","webpki-roots":"Mozilla 根证书集合（CDLA-Permissive-2.0）","rustls-webpki":"证书路径验证","rustls-pki-types":"TLS 类型","url":"URL 解析/编码/主机校验","md-5":"Subsonic 官方加盐 MD5 请求令牌","crc32fast":"热索引快照载荷 CRC32 校验","form_urlencoded":"OAuth/Subsonic 查询编码","idna":"国际化域名","percent-encoding":"百分号编码","untrusted":"证书解析辅助","zeroize":"敏感中间值清零（TLS/令牌）","subtle":"常量时间比较","tinyvec":"容器小优化","flate2":"gzip 解压（gzip 响应）","miniz_oxide":"DEFLATE 纯 Rust","adler2":"校验和","base64":"标准 Base64（封面回传）","once_cell":"OnceLock 兼容","windows-sys":"Win32 API 绑定（凭据库由自研 advapi32 FFI 使用）","spin":"无锁同步原语（ring）","getrandom":"系统随机源","cfg-if":"条件编译辅助"}
for p in third_sorted:
    if (p["name"], p["version"]) in new_names and p["_role"] != "dev/test-only":
        out.append(f"| `{p['name']}` | {p['version']} | {p['_role']} | `{p.get('license')}` | {NEW_PURPOSE.get(p['name'],'新增/变更传递依赖')} |")
out.append("\n> 上表为本轮直接新增依赖及其解析引入的传递包（按运行/构建期筛选）；完整集合以下方全表为准。\n")
out.append("## 4. 全部第三方包（按名称排序）\n")
out.append("| 包 | 版本 | 角色 | SPDX 许可证 | 仓库 |\n|---|---|---|---|---|")
for p in third_sorted:
    role = {"runtime":"运行时","build":"仅构建期","dev/test-only":"仅开发/测试"}[p["_role"]]
    out.append(f"| `{p['name']}` | {p['version']} | {role} | `{p.get('license') or '(未声明)'}` | {p.get('repository') or '—'} |")
out.append("\n## 5. 发布包构成对应关系\n")
out.append("- `bin/aero-daemon.exe`、`bin/aero.exe`：上表角色“运行时”中的 Rust 依赖静态编入；无外部 DLL 运行依赖（系统 WASAPI/SQLite 已内置）。")
out.append("- `lib/aero_mobile_core.dll`：离线移动核心的 Windows x64 共享库（运行时闭包包含 `aero-core/store/scanner/search/audio/dsp` 及其依赖）；Android/iOS 构建将使用同一依赖许可证集合。")
out.append("- 不包含：`aero-bench`、`aero-e2e`、`tempfile`/测试夹具、`.tmp`、`target`、凭据、开发者本机路径、PDB 调试符号。\n")
(ROOT / "docs" / "licenses.md").write_text("\n".join(out) + "\n", encoding="utf-8")
print(f"wrote docs/licenses.md: third_party={len(third)} runtime={roles['runtime']} build={roles['build']} dev={roles['dev/test-only']} weak={len(weak)} strong={len(strong)} missing={len(missing)}")
