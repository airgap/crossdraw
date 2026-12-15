// SendInput and synthetic pointers use the active desktop. Only an explicit opt-in
// on a disposable, single-user interactive agent may take this path.
use super::*;
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        StationsAndDesktops::{CloseDesktop, OpenInputDesktop, DESKTOP_READOBJECTS},
    },
    UI::{
        Controls::*,
        Input::{KeyboardAndMouse::*, Pointer::*},
    },
};

pub(super) fn requested() -> Option<bool> {
    let mut args = env::args().skip(1);
    let arg = args.next()?;
    assert!(args.next().is_none());
    let ntdll = unsafe { GetModuleHandleW(w!("ntdll.dll")) };
    assert!(!ntdll.is_null());
    let wine = unsafe { GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some() };
    match arg.as_str() {
        "--qualify-windows" => {
            assert!(!wine, "Clean Windows qualification requires Windows");
            Some(true)
        }
        "--exercise-copy" => {
            assert!(wine, "Windows qualification requires pen input");
            println!("Wine-only mouse exercise. No synthetic pen or native Windows acceptance.");
            Some(false)
        }
        _ => panic!("Unexpected argument {arg}"),
    }
}

unsafe fn foreground(hwnd: HWND) {
    // A background agent may launch the editor before Windows grants it focus.
    // Refuse a locked desktop and never send keystrokes to acquire focus.
    let desktop = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
    assert!(
        !desktop.is_null(),
        "An unlocked interactive desktop is required"
    );
    assert_ne!(CloseDesktop(desktop), 0);
    let deadline = Instant::now() + Duration::from_secs(5);
    while GetForegroundWindow() != hwnd {
        assert!(
            Instant::now() < deadline,
            "Could not foreground the spawned editor"
        );
        SetForegroundWindow(hwnd);
        thread::sleep(Duration::from_millis(100));
    }
}

unsafe fn active(hwnd: HWND) {
    assert_eq!(GetForegroundWindow(), hwnd, "Editor lost foreground");
    assert_ne!(IsWindowEnabled(hwnd), 0);
}

struct Pen(HSYNTHETICPOINTERDEVICE);
impl Drop for Pen {
    fn drop(&mut self) {
        unsafe { DestroySyntheticPointerDevice(self.0) };
    }
}

pub(super) unsafe fn stroke(hwnd: HWND, x: i32, y: i32, pen: bool) {
    foreground(hwnd);
    active(hwnd);
    if !pen {
        for (msg, flags, px) in [
            (WM_LBUTTONDOWN, 1, x - 45),
            (WM_MOUSEMOVE, 1, x),
            (WM_LBUTTONUP, 0, x + 45),
        ] {
            assert_ne!(
                PostMessageW(hwnd, msg, flags, ((y as isize) << 16) | px as isize),
                0
            );
        }
        return;
    }
    let device = CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_NONE);
    assert!(
        !device.is_null(),
        "CreateSyntheticPointerDevice failed {:?}",
        std::io::Error::last_os_error()
    );
    let device = Pen(device);
    let contact = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    for (offset, flags, pressure) in [
        (-45, POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE, 0),
        (-45, POINTER_FLAG_DOWN | contact, 256),
        (0, POINTER_FLAG_UPDATE | contact, 768),
        (45, POINTER_FLAG_UPDATE | contact, 1024),
        (45, POINTER_FLAG_UP | POINTER_FLAG_INRANGE, 0),
        (45, POINTER_FLAG_UPDATE, 0),
    ] {
        let mut point = POINT { x: x + offset, y };
        assert_ne!(ClientToScreen(hwnd, &mut point), 0);
        active(hwnd);
        assert_eq!(WindowFromPoint(point), hwnd);
        let packet = POINTER_TYPE_INFO {
            r#type: PT_PEN,
            Anonymous: POINTER_TYPE_INFO_0 {
                penInfo: POINTER_PEN_INFO {
                    pointerInfo: POINTER_INFO {
                        pointerType: PT_PEN,
                        pointerId: 1,
                        pointerFlags: flags,
                        ptPixelLocation: point,
                        ..Default::default()
                    },
                    penMask: PEN_MASK_PRESSURE,
                    pressure,
                    ..Default::default()
                },
            },
        };
        assert_ne!(
            InjectSyntheticPointerInput(device.0, &packet, 1),
            0,
            "InjectSyntheticPointerInput {flags:#x} failed {:?}",
            std::io::Error::last_os_error()
        );
        thread::sleep(Duration::from_millis(60));
    }
}

unsafe fn shortcut(hwnd: HWND, key: u16) {
    active(hwnd);
    for modifier in [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN] {
        assert!(GetAsyncKeyState(modifier.into()) >= 0);
    }
    let keys = [
        (VK_CONTROL, 0),
        (key, 0),
        (key, KEYEVENTF_KEYUP),
        (VK_CONTROL, KEYEVENTF_KEYUP),
    ]
    .map(|(vk, flags)| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    });
    assert_eq!(
        SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32),
        keys.len() as u32
    );
}

unsafe fn choose(hwnd: HWND, key: u16, title: *const u16, path: &Path) {
    shortcut(hwnd, key);
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut gui = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let dialog = loop {
        assert!(
            Instant::now() < deadline,
            "Timed out waiting for filename field"
        );
        thread::sleep(Duration::from_millis(50));
        let dialog = GetForegroundWindow();
        if dialog.is_null()
            || GetWindow(dialog, GW_OWNER) != hwnd
            || FindWindowExW(null_mut(), null_mut(), w!("#32770"), title) != dialog
        {
            continue;
        }
        let mut owner = 0;
        let mut child = 0;
        GetWindowThreadProcessId(hwnd, &mut owner);
        let thread = GetWindowThreadProcessId(dialog, &mut child);
        assert_eq!(owner, child);
        assert_ne!(GetGUIThreadInfo(thread, &mut gui), 0);
        if IsChild(dialog, gui.hwndFocus) != 0 {
            let mut class = [0u16; 64];
            let n = GetClassNameW(gui.hwndFocus, class.as_mut_ptr(), class.len() as i32);
            if String::from_utf16(&class[..n as usize])
                .unwrap()
                .eq_ignore_ascii_case("edit")
            {
                break dialog;
            }
        }
    };
    let text: Vec<_> = path.to_str().unwrap().encode_utf16().chain([0]).collect();
    let mut result = 0;
    // WM_SETTEXT marshals strings across process boundaries. Private dialog
    // messages such as CDM_SETCONTROLTEXT would pass an invalid pointer.
    assert_ne!(
        SendMessageTimeoutW(
            gui.hwndFocus,
            WM_SETTEXT,
            0,
            text.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            3000,
            &mut result
        ),
        0
    );
    assert_ne!(result, 0);
    let button = GetDlgItem(dialog, IDOK);
    assert!(!button.is_null());
    active(dialog);
    assert_ne!(
        PostMessageW(dialog, WM_COMMAND, IDOK as usize, button as isize),
        0
    );
    while IsWindow(dialog) != 0 || GetForegroundWindow() != hwnd {
        assert!(
            Instant::now() < deadline,
            "File dialog did not return focus"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

pub(super) unsafe fn save(editor: &mut Editor, hwnd: HWND, ink: u32, copy: &Path, pen: bool) {
    editor.wait("* Crossdraw — Layer 1 of 1", ink);
    shortcut(hwnd, VK_Z);
    editor.wait("No ink layers", 0xffffff);
    shortcut(hwnd, VK_Y);
    editor.wait("* Crossdraw — Layer 1 of 1", ink);
    println!("PASS Ctrl+Z cleared canvas and Ctrl+Y restored ink pixel {ink:#08x}");
    assert!(!copy.try_exists().unwrap());
    choose(hwnd, VK_S, w!("Save a new copy"), copy);
    // The native picker can close before the editor has finished writing.
    editor.wait_for("clean Save Copy", ink, |title| {
        title.starts_with("Crossdraw — Layer 1 of 1")
    });
    let saved = Drawing::decode(&fs::read(copy).unwrap()).unwrap();
    assert_eq!(
        (saved.width(), saved.height(), saved.layer_count()),
        (320, 240, 1)
    );
    let center = (120 * 320 + 160) * 4;
    let rgb = u32::from_le_bytes(saved.pixels()[center..center + 4].try_into().unwrap()) & 0xffffff;
    assert_eq!(rgb, ink);
    let points: Vec<_> = (0..saved.layer_point_count(0))
        .map(|i| saved.layer_point(0, i).unwrap())
        .collect();
    assert!(points.len() >= 2 && points[0].0 < 160. && points.last().unwrap().0 >= 160.);
    if pen {
        let mut samples = points.iter();
        for expected in [0.25, 0.75, 1.] {
            assert!(
                samples.any(|p| (p.2 - expected).abs() < 0.001),
                "Missing or reordered pressure {expected} in {points:?}"
            );
        }
        println!("PASS Windows synthetic PT_PEN pressure and geometry {points:?}");
    }
    println!(
        "PASS Ctrl+S Unicode Save Copy decoded with {} samples",
        points.len()
    );
}

pub(super) unsafe fn open(editor: &mut Editor, hwnd: HWND, ink: u32, copy: &Path) {
    foreground(hwnd);
    choose(hwnd, VK_O, w!("Open drawing"), copy);
    editor.wait_for("clean Open", ink, |title| {
        title.starts_with("Crossdraw — Layer 1 of 1")
    });
}
