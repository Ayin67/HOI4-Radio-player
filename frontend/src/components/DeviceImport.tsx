import { useRef, useState } from 'react';
import { store } from '../lib/store';
import { Icon, type IconName } from './Icon';

/** Hidden native file picker for the standalone on-device runtime. Real audio files are parsed, indexed and stored locally. */
export function DeviceImportButton({ className = 'btn btn-primary', label = '导入本机音乐', icon = 'upload', compact = false }: { className?: string; label?: string; icon?: IconName; compact?: boolean }) {
  const inputRef = useRef<HTMLInputElement>(null); const [busy, setBusy] = useState(false);
  const onChange = async (e: React.ChangeEvent<HTMLInputElement>) => { const files = Array.from(e.target.files || []); e.target.value = ''; if (!files.length) return; setBusy(true); try { await store.importDeviceFiles(files); } finally { setBusy(false); } };
  return (<>
    <button type="button" className={className} onClick={() => inputRef.current?.click()} disabled={busy}><Icon name={busy ? 'clock' : icon} size={compact ? 14 : 16} />{busy ? '正在导入并解析标签…' : label}</button>
    <input ref={inputRef} type="file" multiple accept="audio/*,.mp3,.flac,.m4a,.mp4,.aac,.ogg,.oga,.opus,.wav,.webm" className="sr-only" tabIndex={-1} aria-hidden="true" data-aero-device-import onChange={(e) => void onChange(e)} />
  </>);
}
