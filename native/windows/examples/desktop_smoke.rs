// This test takes the foreground. Use an isolated interactive x64 Windows desktop.
// cargo build --locked --release --bin crossdraw-windows
// cargo run --locked --release --example desktop_smoke
#[cfg(not(windows))]
fn main() -> Result<(), &'static str> {
    Err("The desktop smoke test requires Windows.")
}

#[cfg(windows)]
fn main() {
    windows::run();
}

#[cfg(windows)]
mod windows {
    mod qualification;
    use crossdraw_engine::{Drawing, Recovery};
    use std::{
        env, fs,
        path::{Path, PathBuf},
        process::{self, Child, Command},
        ptr::{null, null_mut},
        thread,
        time::{Duration, Instant},
    };
    use windows_sys::{
        core::w,
        Win32::{
            Foundation::{HWND, RECT},
            Graphics::Gdi::{GetDC, GetPixel, ReleaseDC},
            UI::{
                HiDpi::*,
                Input::KeyboardAndMouse::{
                    IsWindowEnabled, VK_DELETE, VK_ESCAPE, VK_F8, VK_RETURN, VK_SPACE, VK_TAB,
                },
                WindowsAndMessaging::*,
            },
        },
    };

    struct Sandbox(PathBuf);
    impl Drop for Sandbox {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    struct Editor(Child);
    impl Drop for Editor {
        fn drop(&mut self) {
            if self.0.try_wait().unwrap().is_none() {
                self.0.kill().unwrap();
                self.0.wait().unwrap();
            }
        }
    }

    impl Editor {
        fn wait(&mut self, expected: &str, pixel: u32) -> (HWND, i32, i32) {
            self.wait_for(expected, pixel, |title| title.contains(expected))
        }

        fn wait_for(
            &mut self,
            expected: &str,
            pixel: u32,
            matches: impl Fn(&str) -> bool,
        ) -> (HWND, i32, i32) {
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline {
                assert_eq!(self.0.try_wait().unwrap(), None, "editor exited");
                thread::sleep(Duration::from_millis(50));
                unsafe {
                    let mut hwnd = null_mut();
                    loop {
                        hwnd = FindWindowExW(null_mut(), hwnd, w!("CrossdrawInkWindow"), null());
                        if hwnd.is_null() {
                            break;
                        }
                        let mut pid = 0;
                        GetWindowThreadProcessId(hwnd, &mut pid);
                        if pid != self.0.id() || IsWindowVisible(hwnd) == 0 {
                            continue;
                        }
                        let mut title = [0; 512];
                        let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
                        if !matches(&String::from_utf16_lossy(&title[..n as usize])) {
                            break;
                        }
                        let mut rect = RECT::default();
                        assert_ne!(GetClientRect(hwnd, &mut rect), 0);
                        let (x, y) = (rect.right / 2, rect.bottom / 2);
                        let dc = GetDC(hwnd);
                        assert!(!dc.is_null());
                        let color = GetPixel(dc, x, y);
                        assert_ne!(ReleaseDC(hwnd, dc), 0);
                        if color == pixel {
                            return (hwnd, x, y);
                        }
                        break;
                    }
                }
            }
            panic!("Timeout waiting for {expected} and center pixel {pixel:?}");
        }
    }

    unsafe fn keyboard(hwnd: HWND) {
        let thread = GetWindowThreadProcessId(hwnd, null_mut());
        assert_ne!(thread, 0);
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let mut current = hwnd;
        // Activate View → Tool panel → Thumb rail in the isolated workspace.
        assert_ne!(PostMessageW(hwnd, WM_COMMAND, 738, 0), 0);
        for (key, id, label) in [
            (VK_TAB, 3, "Undo"),
            (VK_TAB, 6, "Brush"),
            (VK_ESCAPE, 0, "Canvas"),
            (VK_TAB, 3, "Undo"),
            (VK_RETURN, 4, "Redo"),
            (VK_RETURN, 6, "Brush"),
            (VK_ESCAPE, 0, "Canvas"),
        ] {
            let target = if id == 0 { hwnd } else { GetDlgItem(hwnd, id) };
            assert!(!target.is_null());
            assert_ne!(PostMessageW(current, WM_KEYDOWN, key as usize, 1), 0);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                assert_ne!(GetGUIThreadInfo(thread, &mut gui), 0);
                if gui.hwndFocus == target {
                    break;
                }
                assert!(Instant::now() < deadline, "Expected focus on {label}");
                thread::sleep(Duration::from_millis(25));
            }
            current = target;
            assert_ne!(IsWindowVisible(target), 0);
            assert_ne!(IsWindowEnabled(target), 0);
            if id != 0 {
                // GetWindowText cannot read a control in another process.
                let mut text = [0u16; 64];
                let mut n = 0;
                assert_ne!(
                    SendMessageTimeoutW(
                        target,
                        WM_GETTEXT,
                        text.len(),
                        text.as_mut_ptr() as isize,
                        SMTO_ABORTIFHUNG,
                        2000,
                        &mut n
                    ),
                    0
                );
                assert_eq!(String::from_utf16(&text[..n]).unwrap(), label);
            }
            println!("Focus on {label}");
        }
    }

    unsafe fn playback(editor: &mut Editor, hwnd: HWND, ink: u32) {
        // A docked panel shifts the document relative to the window center.
        assert_ne!(PostMessageW(hwnd, WM_COMMAND, 730, 0), 0);
        editor.wait("Layer 1 of 1", ink);
        assert_ne!(PostMessageW(hwnd, WM_COMMAND, 302, 0), 0);
        editor.wait("Frame 1/1", ink);
        let key = |key: u16| assert_ne!(PostMessageW(hwnd, WM_KEYDOWN, key as usize, 1), 0);
        key(VK_F8);
        editor.wait("Frame 2/2 · Independent cel", ink);
        key(VK_DELETE);
        editor.wait("Frame 2/2 · Independent cel", 0xffffff);
        key(VK_SPACE);
        editor.wait("Playback 1/2", ink);
        editor.wait("Playback 2/2", 0xffffff);
        editor.wait("Playback 1/2", ink);
        key(VK_SPACE);
        editor.wait("Frame 2/2 · Independent cel", 0xffffff);
        key(VK_SPACE);
        // Recovery must use the edit target even after previewing a different cel.
        editor.wait("Playback 1/2", ink);
    }

    pub(super) fn run() {
        unsafe {
            assert_ne!(
                SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2),
                0
            );
        }
        let qualification = qualification::requested();
        let root = env::temp_dir().join(format!("crossdraw-desktop-{}", process::id()));
        fs::create_dir(&root).unwrap();
        let sandbox = Sandbox(root);
        // Exercise the actual command-line launcher beyond the legacy MAX_PATH limit.
        let mut folder = sandbox.0.clone();
        for _ in 0..10 {
            folder.push("A long project directory");
        }
        fs::create_dir_all(&folder).unwrap();
        let project = folder.join("試し dibujo á.crow");
        assert!(project.to_str().unwrap().encode_utf16().count() > 260);
        let blank = Drawing::new(320, 240).unwrap();
        let source = blank.encode().unwrap();
        fs::write(&project, &source).unwrap();
        let recovery = sandbox.0.join(r"Crossdraw\InkPreview\Recovery");
        let exe = env::current_exe().unwrap();
        let app = exe
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("crossdraw-windows.exe");
        let start = |path: Option<&Path>| {
            Editor(
                Command::new(&app)
                    .args(path)
                    .env("LOCALAPPDATA", &sandbox.0)
                    .spawn()
                    .unwrap(),
            )
        };
        let mut editor = start(Some(&project));
        let (hwnd, x, y) = editor.wait("No ink layers", 0xffffff);
        assert!(recovery.join("session.lock").is_file());
        assert!(Recovery::open(&recovery).is_err());
        let [_, r, g, b] = blank.brush().0.to_be_bytes();
        let ink = u32::from_le_bytes([r, g, b, 0]);
        if let Some(pen) = qualification {
            unsafe { qualification::stroke(hwnd, x, y, pen) }
            let copy = sandbox.0.join("筆 copia ó.crow");
            unsafe { qualification::save(&mut editor, hwnd, ink, &copy, pen) }
            drop(editor);
            assert!(Recovery::open(&recovery)
                .unwrap()
                .restore()
                .unwrap()
                .is_none());
            let mut cold = start(None);
            let (hwnd, _, _) = cold.wait("No ink layers", 0xffffff);
            unsafe { qualification::open(&mut cold, hwnd, ink, &copy) }
            drop(cold);
            assert_eq!(fs::read(project).unwrap(), source);
            println!("PASS cold Ctrl+O Open, copy screen pixel {ink:#08x}, original bytes and clean recovery");
            return;
        }
        // Target only the process we spawned. Global input could hit another desktop app.
        let send = |msg, w, x: i32| unsafe {
            let coords = ((y as isize) << 16) | x as isize;
            assert_ne!(PostMessageW(hwnd, msg, w, coords), 0);
        };
        send(WM_LBUTTONDOWN, 1, x - 90);
        send(WM_CANCELMODE, 0, x - 90);
        send(WM_LBUTTONUP, 0, x - 90);
        send(WM_LBUTTONDOWN, 1, x - 45);
        // A stale packet belonging to a different contact can't cancel the active stroke.
        send(WM_POINTERUPDATE, 1234, x);
        send(WM_MOUSEMOVE, 1, x);
        send(WM_LBUTTONUP, 0, x + 45);
        editor.wait("* Crossdraw — Layer 1 of 1", ink);
        // Undo and Redo share command IDs with the native panel buttons.
        let history = |command| unsafe {
            let button = GetDlgItem(hwnd, command);
            assert!(!button.is_null());
            assert_ne!(IsWindowEnabled(button), 0);
            assert_ne!(
                PostMessageW(hwnd, WM_COMMAND, command as usize, button as isize),
                0
            );
        };
        history(3);
        editor.wait("No ink layers", 0xffffff);
        history(4);
        editor.wait("* Crossdraw — Layer 1 of 1", ink);
        drop(editor);
        let mut draft = Recovery::open(&recovery)
            .unwrap()
            .restore()
            .unwrap()
            .unwrap();
        assert_eq!(
            (draft.width(), draft.height(), draft.layer_count()),
            (320, 240, 1)
        );
        assert_eq!(draft.document_id(), blank.document_id());
        let painted = draft.pixels().to_vec();
        let center = (120 * 320 + 160) * 4;
        let rgb = u32::from_le_bytes(painted[center..center + 4].try_into().unwrap()) & 0xffffff;
        assert_eq!(rgb, ink);
        assert!(draft.undo());
        assert_eq!(draft.pixels(), blank.pixels());
        assert!(draft.redo());
        assert_eq!(draft.pixels(), painted);
        let mut recovered = start(None);
        let (hwnd, _, _) = recovered.wait("* Crossdraw (recovered) — Layer 1 of 1", rgb);
        unsafe {
            keyboard(hwnd);
            playback(&mut recovered, hwnd, ink);
        }
        drop(recovered);
        let mut timeline = Recovery::open(&recovery)
            .unwrap()
            .restore()
            .unwrap()
            .unwrap();
        assert_eq!(timeline.animation().unwrap().current(), 1);
        assert_eq!(timeline.frame_pixels(0).unwrap(), painted);
        assert_eq!(timeline.frame_pixels(1).unwrap(), blank.pixels());
        assert!(timeline.undo());
        assert_eq!(timeline.frame_pixels(1).unwrap(), painted);
        assert!(timeline.redo());
        assert_eq!(timeline.frame_pixels(1).unwrap(), blank.pixels());
        let mut restarted = start(None);
        restarted.wait(
            "Crossdraw (recovered) — Frame 2/2 · Independent cel",
            0xffffff,
        );
        drop(restarted);
        println!("PASS independent cel edit, playback loop and stop, recovery during playback and per-cel Undo/Redo");
        assert_eq!(fs::read(project).unwrap(), source);
        println!("PASS long Unicode path launch, exclusive draft, cancellation, stroke, recovery, keyboard focus, history and restored screen pixel {rgb:#08x}");
    }
}
