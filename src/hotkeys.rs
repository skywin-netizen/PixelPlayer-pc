// Global media keys (Prev / Play-Pause / Next) through a message-only Win32 hotkey thread.
//
// On Windows one background thread owns a thread message queue and registers three global
// hotkeys with `RegisterHotKey(NULL, ...)`: VK_MEDIA_PREV_TRACK, VK_MEDIA_PLAY_PAUSE and
// VK_MEDIA_NEXT_TRACK. `WM_HOTKEY` messages are turned into `MediaCmd` values on an mpsc channel
// drained by `PixelPlayer::update_all`; a repaint is requested so the UI thread wakes even when
// the window is minimised. Other platforms get a stub that never produces commands.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCmd {
    /// Fn+F6 / media previous: restart the current track from 0:00.
    RestartTrack,
    /// Fn+F7 / media play-pause.
    TogglePlay,
    /// Fn+F8 / media next.
    NextTrack,
}

#[cfg(windows)]
mod imp {
    use super::MediaCmd;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::thread;

    type Hwnd = *mut c_void;
    type Uint = u32;
    type Int = i32;
    type Bool = i32;
    type Wparam = usize;
    type Lparam = isize;

    const WM_QUIT: Uint = 0x0012;
    const WM_HOTKEY: Uint = 0x0312;
    /// Do not auto-repeat while the key is held.
    const MOD_NOREPEAT: Uint = 0x4000;

    const VK_MEDIA_NEXT_TRACK: Uint = 0xB0;
    const VK_MEDIA_PREV_TRACK: Uint = 0xB1;
    const VK_MEDIA_PLAY_PAUSE: Uint = 0xB3;

    const HOTKEY_NEXT: Int = 1;
    const HOTKEY_PREV: Int = 2;
    const HOTKEY_PLAY_PAUSE: Int = 3;

    const BINDINGS: [(Int, Uint, MediaCmd); 3] = [
        (HOTKEY_PREV, VK_MEDIA_PREV_TRACK, MediaCmd::RestartTrack),
        (HOTKEY_PLAY_PAUSE, VK_MEDIA_PLAY_PAUSE, MediaCmd::TogglePlay),
        (HOTKEY_NEXT, VK_MEDIA_NEXT_TRACK, MediaCmd::NextTrack),
    ];

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: Uint,
        w_param: Wparam,
        l_param: Lparam,
        time: Uint,
        pt_x: Int,
        pt_y: Int,
        l_private: Uint,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterHotKey(hwnd: Hwnd, id: Int, modifiers: Uint, vk: Uint) -> Bool;
        fn UnregisterHotKey(hwnd: Hwnd, id: Int) -> Bool;
        fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: Uint, max: Uint) -> Bool;
        fn PostThreadMessageW(thread_id: Uint, msg: Uint, w: Wparam, l: Lparam) -> Bool;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> Uint;
    }

    static THREAD_ID: AtomicU32 = AtomicU32::new(0);
    static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

    fn worker(tx: Sender<MediaCmd>, ctx: eframe::egui::Context) {
        unsafe {
            let tid = GetCurrentThreadId();
            THREAD_ID.store(tid, Ordering::SeqCst);
            let mut registered: Vec<Int> = Vec::new();
            for (id, vk, _) in BINDINGS {
                // A key already grabbed by another app fails here; skip it, keep the rest.
                if RegisterHotKey(null_mut(), id, MOD_NOREPEAT, vk) != 0 {
                    registered.push(id);
                }
            }
            // `stop()` may have raced with registration.
            if STOP_REQUESTED.load(Ordering::SeqCst) {
                PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
            let mut msg: Msg = std::mem::zeroed();
            loop {
                let ret = GetMessageW(&mut msg, null_mut(), 0, 0);
                if ret <= 0 {
                    break;
                }
                if msg.message == WM_HOTKEY {
                    let id = msg.w_param as Int;
                    if let Some(cmd) = BINDINGS
                        .iter()
                        .find(|(binding_id, _, _)| *binding_id == id)
                        .map(|(_, _, cmd)| *cmd)
                    {
                        let _ = tx.send(cmd);
                        ctx.request_repaint();
                    }
                }
            }
            for id in registered {
                UnregisterHotKey(null_mut(), id);
            }
            THREAD_ID.store(0, Ordering::SeqCst);
        }
    }

    pub fn start(ctx: eframe::egui::Context) -> Receiver<MediaCmd> {
        let (tx, rx) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("pp-hotkeys".to_owned())
            .spawn(move || worker(tx, ctx));
        rx
    }

    /// Ask the hotkey thread to leave its message loop; it unregisters all IDs before exiting.
    pub fn stop() {
        STOP_REQUESTED.store(true, Ordering::SeqCst);
        let tid = THREAD_ID.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::MediaCmd;
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::OnceLock;

    static STUB_TX: OnceLock<Sender<MediaCmd>> = OnceLock::new();

    pub fn start(_ctx: eframe::egui::Context) -> Receiver<MediaCmd> {
        // No global hotkeys outside Windows: park the sender so the channel stays open and quiet.
        let (tx, rx) = mpsc::channel();
        let _ = STUB_TX.set(tx);
        rx
    }

    pub fn stop() {}
}

pub use imp::{start, stop};
