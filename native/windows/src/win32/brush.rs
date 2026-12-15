use super::lettering::wide;
use super::sizing::{modal, template};
use super::*;
use crossdraw_engine::{Calibration, Dynamics, Texture};
use windows_sys::Win32::UI::{
    Controls::{EM_SETLIMITTEXT, EM_SETSEL},
    Shell::SetWindowSubclass,
};

const TEXTURE: i32 = 80;
const RESPONSE: i32 = 81;
const FIRST: i32 = 82;
const SCALE: i32 = FIRST + 3;
const DEPTH: i32 = FIRST + 4;
const TEXTURES: [(Option<Texture>, &str); 6] = [
    (Some(Texture::Canvas), "Canvas"),
    (Some(Texture::Burlap), "Burlap"),
    (Some(Texture::Noise), "Noise"),
    (Some(Texture::Brick), "Brick"),
    (Some(Texture::Crosshatch), "Crosshatch"),
    (None, "Smooth"),
];
const RESPONSE_CURVES: [(Calibration, &str); 3] = [
    (Calibration::Linear, "Linear"),
    (Calibration::Light, "Light pressure"),
    (Calibration::Heavy, "Heavy pressure"),
];
pub(super) const LABELS: [&str; 7] = [
    "&Texture",
    "&Pressure response",
    "&Spacing × diameter (above 0 to 2)",
    "S&moothing (%) · 0 to 90",
    "Ti&lt boost (%) · 0 to 100",
    "Texture sc&ale (%) · 10 to 1000",
    "Texture &depth (%) · 0 to 100",
];
const UNAVAILABLE: &str = "Brush settings unavailable.";
const INVALID: &str = "Enter a number in the indicated range.";

pub(super) fn name(d: Dynamics) -> &'static str {
    tr(TEXTURES.iter().find(|t| t.0 == d.texture).unwrap().1)
}

fn initial(tool: Tool) -> Dynamics {
    match tool {
        Tool::DynamicPaint(settings) => settings,
        _ => Dynamics {
            spacing: 0.2,
            smoothing: 20.,
            calibration: Calibration::Linear,
            tilt_boost: 50.,
            texture: Some(Texture::Canvas),
            texture_scale: 100.,
            texture_depth: 80.,
        },
    }
}

pub(super) unsafe fn choose(hwnd: HWND, tool: Tool) -> Result<Option<Dynamics>, String> {
    let mut settings = initial(tool);
    let values = [
        settings.spacing,
        settings.smoothing,
        settings.tilt_boost,
        settings.texture_scale,
        settings.texture_depth,
    ]
    .map(|v| v.to_string());
    let mut items = Vec::new();
    for (i, &key) in LABELS.iter().enumerate() {
        let y = 8 + i as u16 * 21;
        items.push(("Static", 0xffff, [8, y + 2, 186, 14], 0, tr(key)));
        let id = TEXTURE as u16 + i as u16;
        if i < 2 {
            items.push((
                "ComboBox",
                id,
                [197, y, 108, 100],
                WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
                "",
            ));
        } else {
            items.push((
                "Edit",
                id,
                [197, y, 108, 15],
                WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
                values[i - 2].as_str(),
            ));
        }
    }
    items.push((
        "Button",
        IDOK as u16,
        [193, 157, 54, 16],
        WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        tr("OK"),
    ));
    items.push((
        "Button",
        IDCANCEL as u16,
        [251, 157, 54, 16],
        WS_TABSTOP,
        tr("Cancel"),
    ));
    let data = template(hwnd, tr("Textured paint"), [313, 181], &items)?;
    let result = modal(
        hwnd,
        &data,
        dialog_proc,
        std::ptr::from_mut(&mut settings) as LPARAM,
    )?;
    Ok((result == IDOK as isize).then_some(settings))
}

unsafe fn init(hwnd: HWND, l: LPARAM) -> Result<(), String> {
    SetLastError(ERROR_SUCCESS);
    if SetWindowLongPtrW(hwnd, GWLP_USERDATA, l) == 0 && GetLastError() != ERROR_SUCCESS {
        return Err(last_error());
    }
    let settings = *(l as *const Dynamics);
    let add = |id, label: &str, selected| {
        let row = SendDlgItemMessageW(
            hwnd,
            id,
            CB_ADDSTRING,
            0,
            wide(tr(label)).as_ptr() as LPARAM,
        );
        if row < 0 || (selected && SendDlgItemMessageW(hwnd, id, CB_SETCURSEL, row as usize, 0) < 0)
        {
            return Err(tr(UNAVAILABLE).to_owned());
        }
        Ok(())
    };
    for (kind, label) in TEXTURES {
        add(TEXTURE, label, settings.texture == kind)?;
    }
    for (curve, label) in RESPONSE_CURVES {
        add(RESPONSE, label, settings.calibration == curve)?;
    }
    for id in FIRST..FIRST + 5 {
        if SetWindowSubclass(GetDlgItem(hwnd, id), Some(dialog::select_all), 1, 0) == 0 {
            return Err(tr(UNAVAILABLE).into());
        }
        // Leave a sentinel character so pasting a long number cannot save its truncated prefix.
        SendDlgItemMessageW(hwnd, id, EM_SETLIMITTEXT, 64, 0);
    }
    update_texture(hwnd)
}

unsafe fn update_texture(hwnd: HWND) -> Result<(), String> {
    let index = SendDlgItemMessageW(hwnd, TEXTURE, CB_GETCURSEL, 0, 0) as usize;
    let texture = TEXTURES.get(index).ok_or(UNAVAILABLE)?.0;
    // Noise is generated per pixel and has no pattern to resize.
    EnableWindow(
        GetDlgItem(hwnd, SCALE),
        matches!(texture,Some(t) if t!=Texture::Noise).into(),
    );
    EnableWindow(GetDlgItem(hwnd, DEPTH), texture.is_some().into());
    Ok(())
}

unsafe fn read(hwnd: HWND) -> Result<Dynamics, String> {
    let selected = |id| SendDlgItemMessageW(hwnd, id, CB_GETCURSEL, 0, 0) as usize;
    let texture = TEXTURES.get(selected(TEXTURE)).ok_or(UNAVAILABLE)?.0;
    let calibration = RESPONSE_CURVES
        .get(selected(RESPONSE))
        .ok_or(UNAVAILABLE)?
        .0;
    let value = |id, low: f32, high: f32| {
        let mut units = [0u16; 65];
        let n = GetDlgItemTextW(hwnd, id, units.as_mut_ptr(), 65) as usize;
        if n < 64 {
            if let Some(number) = String::from_utf16(&units[..n])
                .ok()
                .and_then(|s| s.trim().replace(',', ".").parse::<f32>().ok())
                .filter(|v| (low..=high).contains(v) && (id != FIRST || *v > 0.))
            {
                return Ok(number);
            }
        }
        SendMessageW(hwnd, WM_NEXTDLGCTL, GetDlgItem(hwnd, id) as usize, 1);
        SendDlgItemMessageW(hwnd, id, EM_SETSEL, 0, -1);
        Err(tr(INVALID).to_owned())
    };
    let original = *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dynamics)
        .as_ref()
        .ok_or(tr(UNAVAILABLE))?;
    let settings = Dynamics {
        texture,
        calibration,
        spacing: value(FIRST, 0., 2.)?,
        smoothing: value(FIRST + 1, 0., 90.)?,
        tilt_boost: value(FIRST + 2, 0., 100.)?,
        texture_scale: if IsWindowEnabled(GetDlgItem(hwnd, SCALE)) != 0 {
            value(SCALE, 10., 1000.)?
        } else {
            original.texture_scale
        },
        texture_depth: if IsWindowEnabled(GetDlgItem(hwnd, DEPTH)) != 0 {
            value(DEPTH, 0., 100.)?
        } else {
            original.texture_depth
        },
    };
    settings.validate()?;
    Ok(settings)
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            if let Err(error) = init(hwnd, l) {
                report(hwnd, &error);
                EndDialog(hwnd, IDCANCEL as isize);
            }
        }
        WM_COMMAND if w as u16 as i32 == TEXTURE && (w >> 16) as u32 == CBN_SELCHANGE => {
            if let Err(error) = update_texture(hwnd) {
                report(hwnd, &error);
            }
        }
        WM_COMMAND if w as u16 as i32 == IDOK => match read(hwnd) {
            Ok(settings) => {
                let Some(target) =
                    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Dynamics).as_mut()
                else {
                    report(hwnd, UNAVAILABLE);
                    return 1;
                };
                *target = settings;
                EndDialog(hwnd, IDOK as isize);
            }
            Err(error) => report(hwnd, &error),
        },
        WM_COMMAND if w as u16 as i32 == IDCANCEL => {
            EndDialog(hwnd, IDCANCEL as isize);
        }
        WM_CLOSE => {
            EndDialog(hwnd, IDCANCEL as isize);
        }
        _ => return 0,
    }
    1
}
