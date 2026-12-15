use super::sizing::{modal, template};

use super::*;
use crossdraw_engine::MixerBrush;
use windows_sys::Win32::UI::{
    Controls::{EM_SETLIMITTEXT, EM_SETSEL},
    Shell::SetWindowSubclass,
};

const FIRST: i32 = 90;
pub(super) const LABELS: [&str; 6] = [
    "&Wet (%) · 0 to 100",
    "&Load (%) · 0 to 100",
    "&Mix (%) · 0 to 100",
    "&Flow (%) · 0 to 100",
    "&Hardness · 0 to 1",
    brush::LABELS[2],
];
const UNAVAILABLE: &str = "Brush settings unavailable.";
const INVALID: &str = "Enter a number in the indicated range.";

pub(super) fn status(d: MixerBrush, lock: &str) -> String {
    trf(
        "Wet {0}% · load {1}% · mix {2}% · flow {3}%{4}",
        &[
            &d.wet.to_string(),
            &d.load.to_string(),
            &d.mix.to_string(),
            &d.flow.to_string(),
            lock,
        ],
    )
}

fn decimal(v: f64) -> String {
    // Exponential input can expand past the paste guard on the next edit.
    let text = v.to_string();
    if text.len() >= 64 {
        format!("{v:e}")
    } else {
        text
    }
}

pub(super) unsafe fn choose(hwnd: HWND, tool: Tool) -> Result<Option<MixerBrush>, String> {
    let mut settings = match tool {
        Tool::Mixer(d) => d,
        _ => MixerBrush::default(),
    };
    let values = [
        settings.wet,
        settings.load,
        settings.mix,
        settings.flow,
        settings.hardness,
        settings.spacing,
    ]
    .map(decimal);
    let mut items = Vec::new();
    for (i, &key) in LABELS.iter().enumerate() {
        let y = 8 + i as u16 * 21;
        items.push(("Static", 0xffff, [8, y + 2, 186, 14], 0, tr(key)));
        let id = FIRST as u16 + i as u16;
        items.push((
            "Edit",
            id,
            [197, y, 108, 15],
            WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
            values[i].as_str(),
        ));
    }
    items.push((
        "Button",
        IDOK as u16,
        [193, 136, 54, 16],
        WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        tr("OK"),
    ));
    items.push((
        "Button",
        IDCANCEL as u16,
        [251, 136, 54, 16],
        WS_TABSTOP,
        tr("Cancel"),
    ));
    let data = template(hwnd, tr("Wet mixer brush"), [313, 160], &items)?;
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
    for id in FIRST..FIRST + 6 {
        if SetWindowSubclass(GetDlgItem(hwnd, id), Some(dialog::select_all), 1, 0) == 0 {
            return Err(tr(UNAVAILABLE).into());
        }
        // Leave a sentinel character so pasting a long number cannot save its truncated prefix.
        SendDlgItemMessageW(hwnd, id, EM_SETLIMITTEXT, 64, 0);
    }
    Ok(())
}

unsafe fn read(hwnd: HWND) -> Result<MixerBrush, String> {
    let value = |id, low: f64, high: f64| {
        let mut units = [0u16; 65];
        let n = GetDlgItemTextW(hwnd, id, units.as_mut_ptr(), 65) as usize;
        if n < 64 {
            if let Some(number) = String::from_utf16(&units[..n])
                .ok()
                .and_then(|s| s.trim().replace(',', ".").parse::<f64>().ok())
                .filter(|v| (low..=high).contains(v) && (id != FIRST + 5 || *v > 0.))
            {
                return Ok(number);
            }
        }
        SendMessageW(hwnd, WM_NEXTDLGCTL, GetDlgItem(hwnd, id) as usize, 1);
        SendDlgItemMessageW(hwnd, id, EM_SETSEL, 0, -1);
        Err(tr(INVALID).to_owned())
    };
    let settings = MixerBrush {
        wet: value(FIRST, 0., 100.)?,
        load: value(FIRST + 1, 0., 100.)?,
        mix: value(FIRST + 2, 0., 100.)?,
        flow: value(FIRST + 3, 0., 100.)?,
        hardness: value(FIRST + 4, 0., 1.)?,
        spacing: value(FIRST + 5, 0., 2.)?,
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
        WM_COMMAND if w as u16 as i32 == IDOK => match read(hwnd) {
            Ok(settings) => {
                let Some(target) =
                    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut MixerBrush).as_mut()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn very_small_values_fit_when_reopened() {
        for n in [f64::MIN_POSITIVE, 1e-80, 0.375, 100.] {
            let text = decimal(n);
            assert!(text.len() < 64);
            assert_eq!(text.parse::<f64>(), Ok(n));
        }
    }
}
