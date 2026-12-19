//! Windows System Media Transport Controls (SMTC) integration.
//!
//! Runs on a dedicated STA thread with a hidden message-only/top-level HWND
//! bound via `ISystemMediaTransportControlsInterop::GetForWindow` and
//! `SetCurrentProcessExplicitAppUserModelID("com.aeromusic.player")`.
//!
//! Button presses (`Play`, `Pause`, `Stop`, `Next`, `Previous`) are delivered
//! through a lock-free channel and applied inside [`Inner::pump`]. If SMTC
//! initialization fails in a restricted/headless environment, the backend
//! cleanly falls back to disabled and reports `systemMediaControls: false`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtcCommand {
    Play,
    Pause,
    Stop,
    Next,
    Previous,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SmtcSnapshot {
    pub status: SmtcStatus,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub can_next: bool,
    pub can_prev: bool,
    pub cover_path: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SmtcStatus {
    #[default]
    Closed,
    Stopped,
    Playing,
    Paused,
}

#[cfg(windows)]
mod win_impl {
    use super::{SmtcCommand, SmtcSnapshot, SmtcStatus};
    use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};
    use std::time::Duration;
    use windows::core::{w, HSTRING};
    use windows::Foundation::TypedEventHandler;
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
        SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
    };
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::RandomAccessStreamReference;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::WinRT::{
        RoGetActivationFactory, RoInitialize, RoUninitialize, RO_INIT_SINGLETHREADED,
        ISystemMediaTransportControlsInterop,
    };
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
        PostMessageW, PostQuitMessage, RegisterClassW, TranslateMessage, CW_USEDEFAULT, MSG,
        PM_REMOVE, WM_APP, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_OVERLAPPEDWINDOW,
    };

    const WM_SMTC_SYNC: u32 = WM_APP + 1;

    enum Msg {
        Update(SmtcSnapshot),
        Shutdown,
    }

    pub struct SmtcController {
        active: bool,
        tx: Option<Sender<Msg>>,
        cmd_rx: Receiver<SmtcCommand>,
        hwnd: Arc<std::sync::atomic::AtomicIsize>,
        closed: Arc<AtomicBool>,
        join: Option<JoinHandle<()>>,
        last: Option<SmtcSnapshot>,
    }

    impl SmtcController {
        pub fn new() -> Self {
            let (cmd_tx, cmd_rx) = unbounded::<SmtcCommand>();
            let (msg_tx, msg_rx) = unbounded::<Msg>();
            let (ready_tx, ready_rx) = bounded::<Result<isize, String>>(1);
            let hwnd_holder = Arc::new(std::sync::atomic::AtomicIsize::new(0));
            let closed = Arc::new(AtomicBool::new(false));
            let hwnd_thread = Arc::clone(&hwnd_holder);
            let closed_thread = Arc::clone(&closed);

            let join = thread::Builder::new()
                .name("aero-smtc".into())
                .spawn(move || {
                    run_sta(ready_tx, msg_rx, cmd_tx, hwnd_thread, closed_thread);
                })
                .ok();

            let active = match (join.is_some(), ready_rx.recv_timeout(Duration::from_millis(2500))) {
                (true, Ok(Ok(h))) if h != 0 => true,
                (true, Ok(Err(e))) => {
                    eprintln!("[aero-service] SMTC unavailable: {e}");
                    false
                }
                _ => false,
            };

            Self {
                active,
                tx: if active { Some(msg_tx) } else { None },
                cmd_rx,
                hwnd: hwnd_holder,
                closed,
                join,
                last: None,
            }
        }

        pub fn is_active(&self) -> bool {
            self.active && !self.closed.load(Ordering::Acquire)
        }

        pub fn poll_command(&self) -> Option<SmtcCommand> {
            self.cmd_rx.try_recv().ok()
        }

        pub fn update(&mut self, snap: SmtcSnapshot) {
            if !self.is_active() {
                return;
            }
            if self.last.as_ref() == Some(&snap) {
                return;
            }
            self.last = Some(snap.clone());
            if let Some(tx) = &self.tx {
                let _ = tx.send(Msg::Update(snap));
                let raw = self.hwnd.load(Ordering::Acquire);
                if raw != 0 {
                    unsafe {
                        let _ = PostMessageW(HWND(raw), WM_SMTC_SYNC, WPARAM(0), LPARAM(0));
                    }
                }
            }
        }

        pub fn shutdown(&mut self) {
            if self.closed.swap(true, Ordering::AcqRel) {
                return;
            }
            if let Some(tx) = self.tx.take() {
                let _ = tx.send(Msg::Shutdown);
            }
            let raw = self.hwnd.load(Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(HWND(raw), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    impl Drop for SmtcController {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn apply_snapshot(smtc: &SystemMediaTransportControls, snap: &SmtcSnapshot, last_cover: &mut Option<PathBuf>) {
        let _ = smtc.SetIsEnabled(snap.status != SmtcStatus::Closed);
        let _ = smtc.SetIsPlayEnabled(true);
        let _ = smtc.SetIsPauseEnabled(true);
        let _ = smtc.SetIsStopEnabled(true);
        let _ = smtc.SetIsNextEnabled(snap.can_next);
        let _ = smtc.SetIsPreviousEnabled(snap.can_prev);

        let status = match snap.status {
            SmtcStatus::Closed => MediaPlaybackStatus::Closed,
            SmtcStatus::Stopped => MediaPlaybackStatus::Stopped,
            SmtcStatus::Playing => MediaPlaybackStatus::Playing,
            SmtcStatus::Paused => MediaPlaybackStatus::Paused,
        };
        let _ = smtc.SetPlaybackStatus(status);

        if let Ok(updater) = smtc.DisplayUpdater() {
            let _ = updater.SetType(MediaPlaybackType::Music);
            if let Ok(music) = updater.MusicProperties() {
                let _ = music.SetTitle(&HSTRING::from(snap.title.as_str()));
                let _ = music.SetArtist(&HSTRING::from(snap.artist.as_str()));
                let _ = music.SetAlbumTitle(&HSTRING::from(snap.album.as_str()));
            }
            if *last_cover != snap.cover_path {
                *last_cover = snap.cover_path.clone();
                if let Some(path) = &snap.cover_path {
                    if let Some(s) = path.to_str() {
                        if let Ok(op) = StorageFile::GetFileFromPathAsync(&HSTRING::from(s)) {
                            if let Ok(file) = op.get() {
                                if let Ok(stream_ref) = RandomAccessStreamReference::CreateFromFile(&file) {
                                    let _ = updater.SetThumbnail(&stream_ref);
                                }
                            }
                        }
                    }
                } else {
                    let _ = updater.SetThumbnail(None);
                }
            }
            let _ = updater.Update();
        }
    }

    fn run_sta(
        ready_tx: Sender<Result<isize, String>>,
        msg_rx: Receiver<Msg>,
        cmd_tx: Sender<SmtcCommand>,
        hwnd_holder: Arc<std::sync::atomic::AtomicIsize>,
        closed: Arc<AtomicBool>,
    ) {
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(w!("com.aeromusic.player"));
            let ro_ok = RoInitialize(RO_INIT_SINGLETHREADED).is_ok();
            let co_ok = if !ro_ok { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() } else { false };

            let hinst = match GetModuleHandleW(None) {
                Ok(h) => h,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("GetModuleHandleW: {e}")));
                    if ro_ok { RoUninitialize(); }
                    if co_ok { CoUninitialize(); }
                    return;
                }
            };

            let class_name = w!("AeroMusicSmtcWindow");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                Default::default(),
                class_name,
                w!("Aero Music Media Controls"),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                0,
                0,
                None,
                None,
                hinst,
                None,
            );
            if hwnd.0 == 0 {
                let _ = ready_tx.send(Err("CreateWindowExW returned null HWND".into()));
                if ro_ok { RoUninitialize(); }
                if co_ok { CoUninitialize(); }
                return;
            }

            {
                let interop: ISystemMediaTransportControlsInterop = match RoGetActivationFactory(&HSTRING::from("Windows.Media.SystemMediaTransportControls")) {
                    Ok(i) => i,
                    Err(e) => {
                        let _ = DestroyWindow(hwnd);
                        let _ = ready_tx.send(Err(format!("RoGetActivationFactory SMTC interop: {e}")));
                        if ro_ok { RoUninitialize(); }
                        if co_ok { CoUninitialize(); }
                        return;
                    }
                };

                let smtc: SystemMediaTransportControls = match interop.GetForWindow(hwnd) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = DestroyWindow(hwnd);
                        let _ = ready_tx.send(Err(format!("GetForWindow: {e}")));
                        if ro_ok { RoUninitialize(); }
                        if co_ok { CoUninitialize(); }
                        return;
                    }
                };

                let token = smtc.ButtonPressed(&TypedEventHandler::<
                    SystemMediaTransportControls,
                    SystemMediaTransportControlsButtonPressedEventArgs,
                >::new(move |_, args| {
                    if let Some(args) = args {
                        if let Ok(btn) = args.Button() {
                            let cmd = match btn {
                                SystemMediaTransportControlsButton::Play => Some(SmtcCommand::Play),
                                SystemMediaTransportControlsButton::Pause => Some(SmtcCommand::Pause),
                                SystemMediaTransportControlsButton::Stop => Some(SmtcCommand::Stop),
                                SystemMediaTransportControlsButton::Next => Some(SmtcCommand::Next),
                                SystemMediaTransportControlsButton::Previous => Some(SmtcCommand::Previous),
                                _ => None,
                            };
                            if let Some(c) = cmd {
                                let _ = cmd_tx.send(c);
                            }
                        }
                    }
                    Ok(())
                }));

                let _ = smtc.SetIsEnabled(false);
                let _ = smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed);

                let raw_hwnd = hwnd.0;
                hwnd_holder.store(raw_hwnd, Ordering::Release);
                let _ = ready_tx.send(Ok(raw_hwnd));

                let mut last_cover: Option<PathBuf> = None;
                let mut msg = MSG::default();
                'msg_loop: loop {
                    if closed.load(Ordering::Acquire) {
                        break;
                    }
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        if msg.message == WM_CLOSE {
                            break 'msg_loop;
                        }
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    let mut want_quit = false;
                    while let Ok(m) = msg_rx.try_recv() {
                        match m {
                            Msg::Update(snap) => apply_snapshot(&smtc, &snap, &mut last_cover),
                            Msg::Shutdown => {
                                want_quit = true;
                                break;
                            }
                        }
                    }
                    if want_quit {
                        break;
                    }
                    // Wait for either a Win32 message (e.g. WM_SMTC_SYNC / WM_CLOSE) or 100ms timeout
                    // so we keep 0% idle CPU while staying instantly responsive to updates/shutdown.
                    let _ = windows::Win32::UI::WindowsAndMessaging::MsgWaitForMultipleObjectsEx(
                        Some(&[]),
                        100,
                        windows::Win32::UI::WindowsAndMessaging::QS_ALLINPUT,
                        windows::Win32::UI::WindowsAndMessaging::MWMO_INPUTAVAILABLE,
                    );
                }

                if let Ok(tok) = token {
                    let _ = smtc.RemoveButtonPressed(tok);
                }
                let _ = smtc.SetIsEnabled(false);
                drop(smtc);
                drop(interop);
            }
            hwnd_holder.store(0, Ordering::Release);
            let _ = DestroyWindow(hwnd);
            while PeekMessageW(&mut MSG::default(), None, 0, 0, PM_REMOVE).as_bool() {}
            if ro_ok {
                RoUninitialize();
            }
            if co_ok {
                CoUninitialize();
            }
        }
    }
}

#[cfg(not(windows))]
mod win_impl {
    use super::{SmtcCommand, SmtcSnapshot};

    pub struct SmtcController;

    impl SmtcController {
        pub fn new() -> Self {
            Self
        }
        pub fn is_active(&self) -> bool {
            false
        }
        pub fn poll_command(&self) -> Option<SmtcCommand> {
            None
        }
        pub fn update(&mut self, _snap: SmtcSnapshot) {}
        pub fn shutdown(&mut self) {}
    }
}

pub use win_impl::SmtcController;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smtc_controller_lifecycle_and_update() {
        let mut ctrl = SmtcController::new();
        println!("smtc.is_active() = {}", ctrl.is_active());
        ctrl.update(SmtcSnapshot {
            status: SmtcStatus::Playing,
            title: "Aero Test Track".into(),
            artist: "Aero Artist".into(),
            album: "Aero Album".into(),
            can_next: true,
            can_prev: false,
            cover_path: None,
        });
        assert!(ctrl.poll_command().is_none());
        ctrl.shutdown();
        assert!(!ctrl.is_active());
    }
}
