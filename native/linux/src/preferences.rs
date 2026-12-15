use super::{Editor, SpokenField, Tool, parse_color, toolbar_style};
use gravitas_ui::{
    element::{Element, IntoElement},
    reactive::{Signal, signal},
    widgets::{button, column, label, row, text_field},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{ErrorKind, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Preset {
    rgb: u32,
    diameter: u8,
    softness: u8,
    opacity: u8,
    alpha_lock: bool,
    paint: bool,
    fill: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    smudge: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    web_smudge: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    visible_fill: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    tolerance: u8,
    #[serde(default, skip_serializing_if = "is_zero")]
    gap: u8,
    #[serde(default, skip_serializing_if = "is_zero")]
    expand: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dynamics: Option<crossdraw_engine::Dynamics>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mixer: Option<crossdraw_engine::MixerBrush>,
    eraser: bool,
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Settings {
    presets: BTreeMap<String, Preset>,
    undo: String,
    redo: String,
}

pub(super) struct Preferences {
    path: PathBuf,
    data: Signal<Result<Settings, String>>,
    name: Signal<String>,
    undo: Signal<String>,
    redo: Signal<String>,
}

fn shortcut(text: &str) -> Result<String, String> {
    let text = text.trim().to_ascii_uppercase();
    if text.is_empty() {
        return Ok(text);
    }
    let mut ctrl = false;
    let mut shift = false;
    let mut parts = text.split('+');
    let letter = parts.next_back().expect("nonempty shortcut");
    for part in parts {
        match part {
            "CTRL" if !ctrl => ctrl = true,
            "SHIFT" if !shift => shift = true,
            _ => return Err(tr!("Use Ctrl with an optional Shift and one letter").into()),
        }
    }
    if letter.len() != 1 || !letter.as_bytes()[0].is_ascii_uppercase() {
        return Err(tr!("Use a letter such as K or Shift+K, or leave blank").into());
    }
    if matches!(
        letter,
        "Z" | "Y" | "C" | "V" | "S" | "O" | "P" | "N" | "Q" | "W" | "A" | "X"
    ) {
        return Err(tr!("That letter is reserved for editing or file shortcuts").into());
    }
    Ok(if shift {
        format!("SHIFT+{letter}")
    } else {
        letter.to_owned()
    })
}

impl Settings {
    fn validate(&self) -> Result<(), String> {
        if self.undo != shortcut(&self.undo)? || self.redo != shortcut(&self.redo)? {
            return Err(
                tr!("History shortcuts must use uppercase letters and optional SHIFT+").into(),
            );
        }
        if !self.undo.is_empty() && self.undo == self.redo {
            return Err(tr!("Use two different history shortcuts").into());
        }
        if self.presets.len() > 12 {
            return Err(tr!("A maximum of 12 presets can be stored").into());
        }
        for (name, p) in &self.presets {
            if name.is_empty()
                || name != name.trim()
                || name.chars().count() > 32
                || name.contains(char::is_control)
            {
                return Err(tr!("Use a preset name of 1 to 32 characters").into());
            }
            if p.rgb > 0xffffff
                || p.opacity > 100
                || p.softness > 100
                || !(1..=64).contains(&p.diameter)
                || (p.fill || p.smudge) && !p.paint
                || p.dynamics.is_some_and(|d| {
                    !p.paint || p.smudge || p.fill || p.eraser || d.validate().is_err()
                })
                || p.mixer.is_some_and(|m| {
                    !p.paint
                        || p.smudge
                        || p.fill
                        || p.eraser
                        || p.dynamics.is_some()
                        || m.validate().is_err()
                })
                || p.fill && p.smudge
                || p.web_smudge && !p.smudge
                || p.visible_fill && !p.fill
                || !matches!(p.tolerance, 0 | 24 | 64)
                || p.tolerance != 0 && !p.fill
                || !matches!(p.gap, 0 | 1 | 2 | 4)
                || !matches!(p.expand, 0 | 1 | 2 | 4)
                || (p.gap != 0 || p.expand != 0) && !p.fill
            {
                return Err(tr!("Invalid brush settings").into());
            }
        }
        Ok(())
    }

    fn load(path: &Path) -> Result<Self, String> {
        let file = match File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
            Ok(f) => f,
        };
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() > 32768 {
            return Err(tr!("Invalid settings file").into());
        }
        let data: Self = serde_json::from_reader(file.take(32769)).map_err(|e| e.to_string())?;
        data.validate()?;
        Ok(data)
    }
}

impl Preferences {
    pub fn new(dir: &Path) -> Self {
        let path = dir.join("brushes.json");
        let data = Settings::load(&path);
        let (undo, redo) = match &data {
            Ok(v) => (v.undo.clone(), v.redo.clone()),
            Err(_) => (String::new(), String::new()),
        };
        Self {
            data: signal(data),
            undo: signal(undo),
            redo: signal(redo),
            path,
            name: signal(String::new()),
        }
    }

    pub fn history(&self, key: char, shift: bool) -> Option<bool> {
        if !key.is_ascii_alphabetic() {
            return None;
        }
        let data = self.data.peek().ok()?;
        let key = format!(
            "{}{}",
            if shift { "SHIFT+" } else { "" },
            key.to_ascii_uppercase()
        );
        if data.undo == key {
            Some(false)
        } else if data.redo == key {
            Some(true)
        } else {
            None
        }
    }

    fn save(&self, settings: Settings) -> Result<(), String> {
        settings.validate()?;
        let parent = self.path.parent().expect("settings directory");
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(&settings).map_err(|e| e.to_string())?;
        file.write_all(&bytes)
            .and_then(|()| file.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        file.persist(&self.path).map_err(|e| e.to_string())?;
        self.data.set(Ok(settings));
        File::open(parent)
            .and_then(|d| d.sync_all())
            .map_err(|e| e.to_string())
    }
}

impl Editor {
    fn preferences_action(&self, apply: impl FnOnce() -> Result<String, String>) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        let status = apply();
        self.notice(match &status {
            Ok(message) => message,
            Err(error) => error,
        });
        self.focus_paper.set(true);
    }

    fn save_preset(&self, replace: bool) -> Result<String, String> {
        let mut settings = self.preferences.data.peek()?;
        let name = self.preferences.name.peek().trim().to_owned();
        if replace != settings.presets.contains_key(&name) {
            return Err(if replace {
                tr!("Enter the name of an existing preset")
            } else {
                tr!("That name already exists. Choose Replace to update it")
            }
            .into());
        }
        let drawing = self.drawing.borrow();
        let tool = self.paint.tool.peek();
        let paint = tool != Tool::Vector
            && self
                .layers
                .index(&drawing)
                .is_some_and(|i| drawing.is_raster(i));
        if !paint
            && (matches!(
                tool,
                Tool::Fill | Tool::FillVisible | Tool::Smudge | Tool::WebSmudge | Tool::Mixer
            ) || (tool == Tool::Brush
                && self.paint.dynamics.peek().is_some()
                && !self.eraser.peek()))
        {
            return Err(tr!("Select a paint layer to save this tool").into());
        }
        let smudge = matches!(tool, Tool::Smudge | Tool::WebSmudge);
        let fill = matches!(tool, Tool::Fill | Tool::FillVisible);
        let preset = Preset {
            rgb: if smudge {
                drawing.brush().0
            } else {
                parse_color(&self.color.peek()).ok_or(tr!("Enter a six-digit ink color"))?
            },
            diameter: self.diameter.peek().round() as u8,
            softness: self.paint.softness.peek().round() as u8,
            opacity: self.paint.opacity.peek().round() as u8,
            alpha_lock: self.paint.alpha_lock.peek(),
            paint,
            fill,
            visible_fill: tool == Tool::FillVisible,
            tolerance: if fill { self.paint.tolerance.peek() } else { 0 },
            gap: if fill { self.paint.gap.peek() } else { 0 },
            expand: if fill { self.paint.expand.peek() } else { 0 },
            smudge,
            web_smudge: tool == Tool::WebSmudge,
            mixer: (paint && tool == Tool::Mixer && !self.eraser.peek())
                .then(|| self.paint.mixer.peek()),
            dynamics: if paint && tool == Tool::Brush && !self.eraser.peek() {
                self.paint.dynamics.peek()
            } else {
                None
            },
            eraser: self.eraser.peek(),
        };
        drop(drawing);
        settings.presets.insert(name, preset);
        self.preferences.save(settings)?;
        Ok(tr!("Preset saved").into())
    }

    fn apply_preset(&self, name: &str) -> Result<String, String> {
        let settings = self.preferences.data.peek()?;
        let p = settings
            .presets
            .get(name)
            .ok_or(tr!("Choose a saved preset"))?;
        if p.paint && !self.layers.select_paint(&self.drawing.borrow()) {
            return Err(tr!("Show a paint layer or create one with + Paint").into());
        }
        self.preferences.name.set(name.to_owned());
        if !p.smudge {
            self.color.set(format!("#{:06x}", p.rgb));
        }
        self.diameter.set(f64::from(p.diameter));
        self.paint.softness.set(f64::from(p.softness));
        self.paint.opacity.set(f64::from(p.opacity));
        self.paint.alpha_lock.set(p.alpha_lock);
        self.paint.dynamics.set(p.dynamics);
        if p.fill {
            self.paint.tolerance.set(p.tolerance);
            self.paint.gap.set(p.gap);
            self.paint.expand.set(p.expand);
        }
        self.paint.tool.set(if let Some(m) = p.mixer {
            self.paint.mixer.set(m);
            Tool::Mixer
        } else if p.web_smudge {
            Tool::WebSmudge
        } else if p.smudge {
            Tool::Smudge
        } else if p.visible_fill {
            Tool::FillVisible
        } else if p.fill {
            Tool::Fill
        } else if p.paint {
            Tool::Brush
        } else {
            Tool::Vector
        });
        self.eraser.set(p.eraser);
        self.tools.set(None);
        Ok(tr!("Preset applied").into())
    }
}

pub(super) fn controls(editor: Rc<Editor>) -> Element {
    let p = &editor.preferences;
    let data = match p.data.get() {
        Ok(data) => data,
        Err(error) => {
            let e = editor.clone();
            return row((
                label(format!("brushes.json · {error}"))
                    .single_line(true)
                    .into_element()
                    .style(|s| s.size.width = taffy::Dimension::length(320.)),
                button(tr!("Back up and reset")).on_click(move || {
                    e.preferences_action(|| {
                        let path = &e.preferences.path;
                        for i in 0..=999 {
                            let name = if i == 0 {
                                "brushes.json.bak".to_owned()
                            } else {
                                format!("brushes.json.bak.{i}")
                            };
                            match std::fs::hard_link(path, path.with_file_name(&name)) {
                                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                                Err(e) => return Err(e.to_string()),
                                Ok(()) => {
                                    e.preferences.save(Settings::default())?;
                                    return Ok(translated!(
                                        "Original settings retained in {name}",
                                        "Ajustes originales conservados en {name}"
                                    ));
                                }
                            }
                        }
                        Err(tr!("Remove old settings backups to continue").into())
                    })
                }),
            ))
            .style(toolbar_style);
        }
    };
    let add = editor.clone();
    let update = editor.clone();
    let remove = editor.clone();
    let undo = p.undo.clone();
    let redo = p.redo.clone();
    let apply = editor.clone();
    let mut presets = Vec::new();
    for name in data.presets.into_keys() {
        let e = editor.clone();
        presets.push(
            button(name.clone())
                .on_click(move || e.preferences_action(|| e.apply_preset(&name)))
                .into_element(),
        );
    }
    let wrap = |s: &mut taffy::Style| {
        toolbar_style(s);
        s.flex_wrap = taffy::FlexWrap::Wrap;
    };
    column((
        row((
            label(tr!("Preset")),
            SpokenField(text_field(p.name.clone()).label(tr!("Preset name")))
                .into_element()
                .style(|s| s.size.width = taffy::Dimension::length(170.)),
            button(tr!("Save new"))
                .on_click(move || add.preferences_action(|| add.save_preset(false))),
            button(tr!("Replace"))
                .on_click(move || update.preferences_action(|| update.save_preset(true))),
            button(tr!("Remove")).on_click(move || {
                remove.preferences_action(|| {
                    let mut data = remove.preferences.data.peek()?;
                    data.presets
                        .remove(remove.preferences.name.peek().trim())
                        .ok_or(tr!("Enter the name of a saved preset"))?;
                    remove.preferences.save(data)?;
                    remove.preferences.name.set(String::new());
                    Ok(tr!("Preset removed").into())
                })
            }),
        ))
        .style(wrap),
        row(presets).style(wrap),
        row((
            label(tr!("Extra undo · Ctrl+")),
            super::transform::field(tr!("Extra undo shortcut"), &undo),
            label(tr!("Redo · Ctrl+")),
            super::transform::field(tr!("Extra redo shortcut"), &redo),
            button(tr!("Apply keys")).on_click(move || {
                apply.preferences_action(|| {
                    let mut settings = apply.preferences.data.peek()?;
                    settings.undo = shortcut(&undo.peek())?;
                    settings.redo = shortcut(&redo.peek())?;
                    apply.preferences.save(settings)?;
                    Ok(tr!("History shortcuts saved").into())
                })
            }),
            label(tr!("Try K and Shift+K · blank removes")),
        ))
        .style(wrap),
    ))
}

#[cfg(test)]
#[test]
fn older_fill_presets_restore_exact_matching_and_invalid_tolerances_are_rejected() {
    let mut json = serde_json::json!({"presets":{"Wash":{
        "rgb":0x1168ca,"diameter":12,"softness":0,"opacity":100,"alpha_lock":false,
        "paint":true,"fill":true,"eraser":false
    }},"undo":"","redo":""});
    let settings: Settings = serde_json::from_value(json.clone()).unwrap();
    settings.validate().unwrap();
    assert_eq!(settings.presets["Wash"].tolerance, 0);
    assert_eq!(serde_json::to_value(settings).unwrap(), json);
    for (fill, tolerance) in [(true, 32), (false, 24)] {
        json["presets"]["Wash"]["fill"] = fill.into();
        json["presets"]["Wash"]["tolerance"] = tolerance.into();
        let bad: Settings = serde_json::from_value(json.clone()).unwrap();
        assert!(bad.validate().is_err());
    }
}

#[cfg(test)]
#[test]
fn fill_presets_round_trip_gap_and_expand_and_reject_other_widths() {
    let json = serde_json::json!({"presets":{"Ink":{
        "rgb":0x1b273d,"diameter":8,"softness":0,"opacity":100,"alpha_lock":false,
        "paint":true,"fill":true,"visible_fill":true,"tolerance":24,"gap":2,"expand":4,
        "eraser":false
    }},"undo":"","redo":""});
    let settings: Settings = serde_json::from_value(json.clone()).unwrap();
    settings.validate().unwrap();
    assert_eq!(
        (settings.presets["Ink"].gap, settings.presets["Ink"].expand),
        (2, 4)
    );
    assert_eq!(serde_json::to_value(settings).unwrap(), json);
    for (fill, key, width) in [
        (true, "gap", 3),
        (true, "expand", 8),
        (false, "gap", 1),
        (false, "expand", 2),
    ] {
        let mut bad = json.clone();
        bad["presets"]["Ink"]["fill"] = fill.into();
        bad["presets"]["Ink"]["visible_fill"] = fill.into();
        bad["presets"]["Ink"]["tolerance"] = (if fill { 24 } else { 0 }).into();
        bad["presets"]["Ink"]["gap"] = 0.into();
        bad["presets"]["Ink"]["expand"] = 0.into();
        let base: Settings = serde_json::from_value(bad.clone()).unwrap();
        base.validate().unwrap();
        bad["presets"]["Ink"][key] = width.into();
        let bad: Settings = serde_json::from_value(bad).unwrap();
        assert!(bad.validate().is_err());
    }
}

#[cfg(test)]
#[test]
fn custom_tip_presets_refuse_invalid_ranges_and_incompatible_tools() {
    let json = serde_json::json!({"presets":{"Grain":{
        "rgb":0x1b273d,"diameter":8,"softness":0,"opacity":100,"alpha_lock":false,
        "paint":true,"fill":false,"eraser":false,
        "dynamics":{"spacing":0.2,"smoothing":20,"calibration":"linear","tiltBoost":50,
            "texture":"canvas","textureScale":100,"textureDepth":80}
    }},"undo":"","redo":""});
    let s: Settings = serde_json::from_value(json.clone()).unwrap();
    s.validate().unwrap();
    for (key, invalid) in [
        ("spacing", 0),
        ("smoothing", 91),
        ("tiltBoost", 101),
        ("textureScale", 9),
        ("textureDepth", -1),
    ] {
        let mut bad = json.clone();
        bad["presets"]["Grain"]["dynamics"][key] = invalid.into();
        assert!(
            serde_json::from_value::<Settings>(bad)
                .unwrap()
                .validate()
                .is_err()
        );
    }
    for option in ["paint", "fill", "eraser", "smudge"] {
        let mut bad = json.clone();
        bad["presets"]["Grain"][option] = (option != "paint").into();
        assert!(
            serde_json::from_value::<Settings>(bad)
                .unwrap()
                .validate()
                .is_err()
        );
    }
}

#[cfg(test)]
#[test]
fn web_smudge_is_an_explicit_variant_and_old_smudge_presets_stay_unchanged() {
    let mut state = serde_json::json!({"presets":{"Finger":{
        "rgb":0x123456,"diameter":22,"softness":42,"opacity":82,"alpha_lock":true,
        "paint":true,"smudge":true,"fill":false,"eraser":false
    }},"undo":"","redo":""});
    let native: Settings = serde_json::from_value(state.clone()).unwrap();
    native.validate().unwrap();
    assert!(!native.presets["Finger"].web_smudge);
    assert_eq!(serde_json::to_value(native).unwrap(), state);
    state["presets"]["Finger"]["web_smudge"] = true.into();
    let web: Settings = serde_json::from_value(state.clone()).unwrap();
    web.validate().unwrap();
    assert_eq!(serde_json::to_value(web).unwrap(), state);
    for (key, flag) in [("smudge", false), ("paint", false), ("fill", true)] {
        let mut invalid = state.clone();
        invalid["presets"]["Finger"][key] = flag.into();
        let bad: Settings = serde_json::from_value(invalid).unwrap();
        assert!(bad.validate().is_err());
    }
}
