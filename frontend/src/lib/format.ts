export function fmtTime(ms: number | undefined | null): string {
  if (ms == null || !isFinite(ms) || ms < 0) return '0:00';
  const total = Math.floor(ms / 1000);
  const m = Math.floor(total / 60); const s = total % 60;
  return `${m}:${String(s).padStart(2, '0')}`;
}
export function fmtTimeLong(ms: number | undefined | null): string {
  if (!ms || ms <= 0) return '0 分钟';
  const total = Math.round(ms / 1000); const h = Math.floor(total / 3600); const m = Math.floor((total % 3600) / 60);
  if (h > 0) return `${h} 小时 ${m} 分钟`;
  if (m === 0) return `${Math.max(1, Math.round(total / 60))} 分钟`;
  return `${m} 分钟`;
}
export function fmtTotalClock(ms: number): string {
  const total = Math.floor(ms / 1000); const h = Math.floor(total / 3600); const m = Math.floor((total % 3600) / 60); const s = total % 60;
  return `${String(h).padStart(2, '0')}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
}
export function fmtBytes(n?: number | null): string {
  if (n == null) return '—';
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}
export function fmtDate(ms?: number | null, opts: { withTime?: boolean; year?: boolean } = {}): string {
  if (!ms) return '—';
  const d = new Date(ms);
  const y = d.getFullYear(); const mo = String(d.getMonth() + 1).padStart(2, '0'); const da = String(d.getDate()).padStart(2, '0');
  let out = opts.year === false ? `${mo} 月 ${da} 日` : `${y}.${mo}.${da}`;
  if (opts.withTime) out += ` ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
  return out;
}
export function relTime(ms?: number | null): string {
  if (!ms) return '从未';
  const diff = Date.now() - ms;
  if (diff < 60_000) return '刚刚';
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)} 分钟前`;
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)} 小时前`;
  if (diff < 7 * 86_400_000) return `${Math.floor(diff / 86_400_000)} 天前`;
  return fmtDate(ms);
}
export function artistNames(t: { artists?: { name: string }[] } | null | undefined): string {
  if (!t?.artists?.length) return '未知艺术家';
  return t.artists.map((a) => a.name).join(' / ');
}
export function firstArtist(t: { artists?: { name: string }[] } | null | undefined): string {
  return t?.artists?.[0]?.name || '未知艺术家';
}
export function clamp(n: number, a: number, b: number) { return Math.max(a, Math.min(b, n)); }
export function pct(n: number, d: number) { if (!d) return 0; return clamp((n / d) * 100, 0, 100); }
export function cx(...parts: (string | false | null | undefined)[]): string { return parts.filter(Boolean).join(' '); }
export function uid(prefix = 'u'): string { return `${prefix}_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 8)}`; }
export function hashStr(s: string): number { let h = 2166136261; for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619); } return h >>> 0; }
export function escapeRegExp(s: string) { return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'); }
export function debounce<A extends any[]>(fn: (...args: A) => void, ms: number) {
  let t: ReturnType<typeof setTimeout> | null = null;
  const wrapped = (...args: A) => { if (t) clearTimeout(t); t = setTimeout(() => { t = null; fn(...args); }, ms); };
  wrapped.cancel = () => { if (t) clearTimeout(t); t = null; };
  wrapped.flush = (...args: A) => { if (t) clearTimeout(t); t = null; fn(...args); };
  return wrapped;
}
export function throttle<A extends any[]>(fn: (...args: A) => void, ms: number) {
  let last = 0; let timer: ReturnType<typeof setTimeout> | null = null; let lastArgs: A;
  return (...args: A) => {
    lastArgs = args; const now = performance.now(); const remain = ms - (now - last);
    if (remain <= 0) { last = now; fn(...args); }
    else if (!timer) { timer = setTimeout(() => { timer = null; last = performance.now(); fn(...lastArgs); }, remain); }
  };
}

// Human-readable Chinese mapping for protocol + source error codes.
export function errorCopy(e: any): { title: string; body: string; hint?: string } {
  const code: string = e?.details?.sourceError?.code || e?.code || 'internal';
  const se = e?.details?.sourceError;
  const retryAfter = se?.retryAfterMs ? `约 ${Math.max(1, Math.ceil(se.retryAfterMs / 1000))} 秒后可重试` : '';
  switch (code) {
    case 'backend_disconnected': case 'gateway_error': return { title: '与 Aero 引擎暂时失联', body: '界面会自动重连，你的曲库和播放进度仍在原处。', hint: '若持续出现，请重新启动 Aero Music。' };
    case 'timeout': return { title: '等待超时', body: e?.message || '后端响应超时。', hint: '可以重试一次；下载远程曲目时可能受网络速度影响。' };
    case 'invalid_params': return { title: '输入内容需要调整', body: e?.message || '参数不符合要求。', hint: '检查必填项、路径与取值范围。' };
    case 'not_found': return { title: '没有找到对应内容', body: '它可能已被移动、改名，或已从库中移除。', hint: '刷新曲库后再试一次。' };
    case 'conflict': return { title: '当前状态不允许此操作', body: e?.message || '操作冲突。', hint: code === 'conflict' && se ? '' : '请先完成正在进行的操作或更改选择。' };
    case 'unsupported': return { title: '这个版本还不支持', body: '后端如实标记该能力为未启用，界面不会伪造结果。' };
    case 'forbidden': case 'auth_required': case 'auth_failed': case 'session_expired': return { title: code === 'auth_failed' ? '登录没有通过' : code === 'session_expired' ? '登录会话已过期' : '需要先登录此来源', body: se?.message || '只有已授权的账号才能访问此内容。', hint: '在“来源”中重新登录或验证账号。' };
    case 'rate_limited': return { title: '来源请求太频繁', body: '服务方临时限制了请求。', hint: retryAfter || '稍等片刻再试。' };
    case 'offline_mode': return { title: '当前为纯离线模式', body: '在线功能已关闭，不会向任何服务器发送请求。', hint: '本地曲库与播放仍完全可用；可在“来源”中重新开启在线。' };
    case 'network_error': return { title: '网络没有接通', body: '没有连上该音乐来源。', hint: '检查网络后重试，本地音乐不受影响。' };
    case 'upstream_error': return { title: '音乐来源暂时出错', body: se?.upstreamStatus ? `上游服务返回 ${se.upstreamStatus}。` : '上游服务暂时不可用。', hint: '可稍后重试，或换一个来源。' };
    case 'no_stream': case 'stream_url_expired': case 'track_unavailable': return { title: '这首暂时无法播放', body: '没有可用的音频流，或音频文件已经失效。', hint: '远程曲目可重新搜索再试；本地曲目请用“失效修复”重新定位文件。' };
    case 'decode_failed': return { title: '音频文件无法解码', body: '文件可能已损坏，或使用了当前引擎不支持的编码。', hint: '下一首会自动跳过；原始文件不会被修改。' };
    case 'audio_device_unavailable': return { title: '没有可用的音频输出设备', body: '请检查耳机或扬声器连接，然后重试。', hint: 'Aero 使用系统共享输出，不会独占你的音频设备。' };
    case 'scan_in_progress': return { title: '正在扫描曲库', body: '请等待本轮扫描结束，或先取消扫描。' };
    case 'root_not_authorized': return { title: '这个文件夹还没有授权', body: '请先把它添加为音乐目录，再执行扫描。' };
    case 'storage_error': return { title: '本地数据写入失败', body: e?.message || '应用数据目录不可写或数据库出现问题。', hint: '检查磁盘空间，并在“数据与备份”中运行完整性检查。' };
    case 'cancelled': return { title: '操作已取消', body: '已按你的要求中止。' };
    default: return { title: '操作没有完成', body: e?.message || '发生了意外情况。', hint: '请重试；若问题持续，可在“诊断”中查看版本与存储状态。' };
  }
}
