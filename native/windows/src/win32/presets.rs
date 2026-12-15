use super::dialog::prompt;
use super::*;
use crate::preferences::{Binding, Preferences, Preset, MAX_PRESETS};

pub(super) const SAVE_PRESET: usize = 500;
const SET_UNDO: usize = 501;
const SET_REDO: usize = 502;
const RESET_KEYS: usize = 503;
const FIRST: usize = 600;
const _: () = assert!(FIRST + 4 * MAX_PRESETS <= 696);

thread_local! {
    // A failed load stays read-only until the user repairs the file and relaunches.
    static SETTINGS: OnceCell<(PathBuf,RefCell<Preferences>)> = const {OnceCell::new()};
}

pub(super) fn load(path: PathBuf) -> Result<(), String> {
    let settings = Preferences::load(&path).map_err(|e| {
        trf(
            "Presets and custom shortcuts are disabled. Repair or move {0} and restart. {1}",
            &[&path.display().to_string(), &e.to_string()],
        )
    })?;
    SETTINGS.with(|s| {
        s.set((path, RefCell::new(settings)))
            .map_err(|_| "Settings already loaded".into())
    })
}

pub(super) fn history(key: u16, ctrl: bool, shift: bool, alt: bool) -> Option<usize> {
    SETTINGS.with(|s| {
        s.get()?
            .1
            .borrow()
            .history(key, ctrl, shift, alt)
            .map(|redo| if redo { REDO } else { UNDO })
    })
}

pub(super) unsafe fn edit_labels(edit: HMENU) -> Result<(), String> {
    let keys = SETTINGS.with(|settings| {
        settings
            .get()
            .map(|(_, p)| [p.borrow().undo, p.borrow().redo])
    });
    if let Some([undo, redo]) = keys {
        for (id, standard, key) in [(UNDO, "&Undo\tCtrl+Z", undo), (REDO, "&Redo\tCtrl+Y", redo)] {
            // Must match the text `run` appended, or this rewrite would revert the language.
            let standard = tr(standard);
            let label = match key {
                Some(key) => format!("{standard}, {}", key.label()),
                None => standard.to_owned(),
            };
            let text: Vec<u16> = label.encode_utf16().chain([0]).collect();
            if ModifyMenuW(edit, id as u32, MF_BYCOMMAND | MF_STRING, id, text.as_ptr()) == 0 {
                return Err(last_error());
            }
        }
    }
    Ok(())
}

pub(super) unsafe fn menu(menu: HMENU) -> Result<(), String> {
    let count = GetMenuItemCount(menu);
    if count < 0 {
        return Err(last_error());
    }
    for _ in 0..count {
        if DeleteMenu(menu, 0, MF_BYPOSITION) == 0 {
            return Err(last_error());
        }
    }
    let Some(settings) = SETTINGS.with(|s| s.get().map(|(_, p)| p.borrow().clone())) else {
        return menu_text(menu, MF_GRAYED, 0, tr("Settings unavailable"));
    };
    let save = if settings.presets.len() < MAX_PRESETS {
        MF_STRING
    } else {
        MF_GRAYED
    };
    menu_text(
        menu,
        save,
        SAVE_PRESET,
        tr("&Save current tool as preset…\tCtrl+Shift+B"),
    )?;
    for (i, preset) in settings.presets.iter().enumerate() {
        let name = preset.name.replace('&', "&&");
        let number = if i < 9 {
            format!("&{}  ", i + 1)
        } else {
            format!("{}  ", i + 1)
        };
        let sub = submenu(menu, &format!("{number}{name}"))?;
        let diameter = preset.diameter.to_string();
        let lock = if preset.alpha_lock {
            tr(" · alpha locked")
        } else {
            ""
        };
        if let Tool::Mixer(d) = preset.tool {
            menu_text(
                sub,
                MF_GRAYED,
                0,
                &trf(
                    "Mixer #{0} · {1} px",
                    &[&format!("{:06X}", preset.rgb), &diameter],
                ),
            )?;
            menu_text(sub, MF_GRAYED, 0, &wet::status(d, lock))?;
        } else if matches!(preset.tool, Tool::Fill | Tool::FillVisible) {
            let name = if preset.tool == Tool::FillVisible {
                "Fill visible · #{0}"
            } else {
                "Fill · #{0}"
            };
            menu_text(
                sub,
                MF_GRAYED,
                0,
                &trf(name, &[&format!("{:06X}", preset.rgb)]),
            )?;
            menu_text(
                sub,
                MF_GRAYED,
                0,
                &trf(
                    "Opacity {0}% · tolerance {1} · gap {2} px · expand {3} px{4}",
                    &[
                        &format!("{:.0}", preset.opacity * 100.),
                        &preset.tolerance.to_string(),
                        &preset.gap.to_string(),
                        &preset.expand.to_string(),
                        lock,
                    ],
                ),
            )?;
        } else {
            let (label, amount) = if matches!(preset.tool, Tool::Smudge | Tool::WebSmudge) {
                let name = if preset.tool == Tool::WebSmudge {
                    "Web smudge · {0} px"
                } else {
                    "Smudge · {0} px"
                };
                (trf(name, &[&diameter]), "Strength {0}% · softness {1}%{2}")
            } else {
                // Other tools are named by `Debug`, which doubles as the table key.
                let tool = match preset.tool {
                    Tool::DynamicPaint(d) => brush::name(d).to_owned(),
                    other => tr(&format!("{other:?}")).to_owned(),
                };
                (
                    format!("{tool} · #{:06X} · {diameter} px", preset.rgb),
                    "Opacity {0}% · softness {1}%{2}",
                )
            };
            menu_text(sub, MF_GRAYED, 0, &label)?;
            menu_text(
                sub,
                MF_GRAYED,
                0,
                &trf(
                    amount,
                    &[
                        &format!("{:.0}", preset.opacity * 100.),
                        &format!("{:.0}", preset.softness * 100.),
                        lock,
                    ],
                ),
            )?;
        }
        let first = FIRST + i * 4;
        let flags = if with_editor(|e| preset.available(e)) {
            MF_STRING
        } else {
            MF_GRAYED
        };
        menu_text(sub, flags, first, tr("&Apply"))?;
        menu_text(sub, MF_STRING, first + 1, tr("&Rename…"))?;
        menu_text(sub, MF_STRING, first + 2, tr("&Update from current tool…"))?;
        menu_text(sub, MF_STRING, first + 3, tr("&Delete…"))?;
    }
    menu_text(menu, MF_SEPARATOR, 0, "")?;
    menu_text(
        menu,
        MF_GRAYED,
        0,
        tr("Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z always work"),
    )?;
    for (id, key, label) in [
        (SET_UNDO, settings.undo, "&Undo shortcut…"),
        (SET_REDO, settings.redo, "&Redo shortcut…"),
    ] {
        let label = tr(label);
        let text = match key {
            Some(key) => format!("{label}\t{}", key.label()),
            None => label.into(),
        };
        menu_text(menu, MF_STRING, id, &text)?;
    }
    menu_text(
        menu,
        MF_STRING,
        RESET_KEYS,
        tr("Restore &default shortcuts"),
    )
}

pub(super) unsafe fn command(hwnd: HWND, id: usize) -> Result<(), String> {
    if with_editor(|e| e.in_contact()) {
        return Ok(());
    }
    let (path, mut next) = SETTINGS
        .with(|s| s.get().map(|(path, p)| (path.clone(), p.borrow().clone())))
        .ok_or(tr("Settings unavailable"))?;
    let rename = id >= FIRST && (id - FIRST) % 4 == 1;
    if id == SAVE_PRESET && next.presets.len() >= MAX_PRESETS {
        return Err(trf(
            "Delete a preset before adding more than {0}.",
            &[&MAX_PRESETS.to_string()],
        ));
    }
    match id {
        _ if matches!(id, SAVE_PRESET | SET_UNDO | SET_REDO) || rename => {
            let (title, hint, mut initial) = match id {
                SAVE_PRESET => (
                    "Save brush preset",
                    "Name this tool and its current color, size and paint settings.",
                    String::new(),
                ),
                SET_UNDO | SET_REDO => {
                    let (title, value) = if id == SET_UNDO {
                        ("Undo shortcut", next.undo)
                    } else {
                        ("Redo shortcut", next.redo)
                    };
                    (title,"Type Ctrl+letter or Ctrl+Shift+letter. Leave blank to remove this shortcut.",value.map(Binding::label).unwrap_or_default())
                }
                _ => (
                    "Rename brush preset",
                    "Choose a new preset name.",
                    next.presets
                        .get((id - FIRST) / 4)
                        .ok_or("Unknown preset")?
                        .name
                        .clone(),
                ),
            };
            let (title, hint) = (tr(title), tr(hint));
            loop {
                let Some(text) = prompt(hwnd, title, hint, &initial)? else {
                    return Ok(());
                };
                initial = text.trim().to_owned();
                let mut candidate = next.clone();
                let checked = (|| {
                    if id == SAVE_PRESET {
                        candidate
                            .presets
                            .push(with_editor(|e| Preset::capture(initial.clone(), e)));
                    } else if rename {
                        candidate.presets[(id - FIRST) / 4].name = initial.clone();
                    } else {
                        let key = if initial.is_empty() {
                            None
                        } else {
                            Some(Binding::parse(&initial)?)
                        };
                        if id == SET_UNDO {
                            candidate.undo = key;
                        } else {
                            candidate.redo = key;
                        }
                    }
                    candidate.validate()
                })();
                match checked {
                    Ok(()) => {
                        next = candidate;
                        break;
                    }
                    Err(message) => report(hwnd, &message),
                }
            }
        }
        RESET_KEYS => {
            next.undo = None;
            next.redo = None;
        }
        FIRST.. => {
            let index = (id - FIRST) / 4;
            let preset = next.presets.get_mut(index).ok_or("Unknown preset")?;
            match (id - FIRST) % 4 {
                0 => {
                    hover(hwnd, None);
                    return with_editor(|e| preset.apply(e));
                }
                action => {
                    let question = trf(
                        if action == 2 {
                            "Replace “{0}” with your current tool settings?"
                        } else {
                            "Delete “{0}”?"
                        },
                        &[&preset.name],
                    );
                    match ask(
                        hwnd,
                        &question,
                        tr("Brush preset"),
                        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                    ) {
                        IDYES => {}
                        IDNO => return Ok(()),
                        _ => return Err(last_error()),
                    }
                    if action == 2 {
                        *preset = with_editor(|e| Preset::capture(preset.name.clone(), e));
                    } else {
                        next.presets.remove(index);
                    }
                }
            }
        }
        _ => return Err("Unknown settings command".into()),
    }
    next.save(&path)?;
    SETTINGS.with(|s| s.get().unwrap().1.replace(next));
    Ok(())
}
