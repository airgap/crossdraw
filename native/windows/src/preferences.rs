use crate::editor::{Editor, Tool};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

pub const MAX_PRESETS: usize = 24;
const MAX_SETTINGS: u64 = 32 * 1024;

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    pub name: String,
    pub tool: Tool,
    pub rgb: u32,
    pub diameter: f32,
    pub opacity: f32,
    pub softness: f32,
    pub alpha_lock: bool,
    // Older previews reject unknown fields. Keep exact fills and unrelated presets compatible.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tolerance: u8,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gap: u8,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub expand: u8,
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

impl Preset {
    pub fn capture(name: String, editor: &Editor) -> Self {
        let (rgb, diameter) = editor.drawing.brush();
        let fill = matches!(editor.tool, Tool::Fill | Tool::FillVisible);
        Self {
            name,
            tool: editor.tool,
            rgb,
            diameter,
            opacity: editor.options.opacity,
            softness: editor.options.softness,
            alpha_lock: editor.options.alpha_lock,
            tolerance: if fill { editor.tolerance } else { 0 },
            gap: if fill { editor.gap } else { 0 },
            expand: if fill { editor.expand } else { 0 },
        }
    }

    fn validate(&self) -> Result<(), String> {
        let name = &self.name;
        if name.is_empty() || name.trim()!=name || name.encode_utf16().count()>48 || name.chars().any(|c|c.is_control() || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')) {
            return Err("Enter a visible preset name of at most 48 characters.".into());
        }
        if let Tool::DynamicPaint(dynamics) = self.tool {
            dynamics.validate()?;
        } else if let Tool::Mixer(settings) = self.tool {
            settings.validate()?;
        }
        if (self.tolerance, self.gap, self.expand) != (0, 0, 0)
            && (!matches!(self.tool, Tool::Fill | Tool::FillVisible)
                || !matches!(self.tolerance, 0 | 24 | 64)
                || !matches!(self.gap, 0 | 1 | 3)
                || !matches!(self.expand, 0..=2))
        {
            return Err("Invalid fill tolerance, gap or expansion in saved preset.".into());
        }
        if self.rgb > 0xffffff
            || !(1.0..=64.0).contains(&self.diameter)
            || !(0.1..=1.).contains(&self.opacity)
            || !(0.0..=1.).contains(&self.softness)
        {
            return Err("Invalid saved brush color, size, opacity or softness.".into());
        }
        Ok(())
    }

    pub fn available(&self, editor: &Editor) -> bool {
        !matches!(
            self.tool,
            Tool::Paint
                | Tool::DynamicPaint(_)
                | Tool::Mixer(_)
                | Tool::PixelEraser
                | Tool::Smudge
                | Tool::WebSmudge
                | Tool::Fill
                | Tool::FillVisible
        ) || editor.paint_target().is_some()
    }

    pub fn apply(&self, editor: &mut Editor) -> Result<(), String> {
        if editor.in_contact() {
            return Ok(());
        }
        self.validate()?;
        if !self.available(editor) {
            return Err(
                "Select a visible raster layer or add one with Ctrl+N before applying this preset."
                    .into(),
            );
        }
        // Smudge picks up the layer's pixels. Keep the artist's current ink color.
        let rgb = if matches!(self.tool, Tool::Smudge | Tool::WebSmudge) {
            editor.drawing.brush().0
        } else {
            self.rgb
        };
        editor.brush(rgb, self.diameter)?;
        editor.point = None;
        // Choosing a brush means painting, so later clicks must not keep adding vertices.
        editor.lasso = None;
        editor.tool = self.tool;
        if !matches!(self.tool, Tool::Mixer(_)) {
            editor.options.opacity = self.opacity;
            editor.options.softness = self.softness;
        }
        if matches!(self.tool, Tool::Fill | Tool::FillVisible) {
            editor.set_tolerance(self.tolerance);
            editor.set_gap(self.gap);
            editor.set_expand(self.expand);
        }
        editor.options.alpha_lock = self.alpha_lock;
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    shift: bool,
    key: u8,
}

impl Binding {
    pub fn parse(input: &str) -> Result<Self, String> {
        let upper = input.trim().to_ascii_uppercase();
        let (shift, letter) = if let Some(key) = upper.strip_prefix("CTRL+SHIFT+") {
            (true, key)
        } else if let Some(key) = upper.strip_prefix("CTRL+") {
            (false, key)
        } else {
            return Err("Type Ctrl+letter or Ctrl+Shift+letter.".into());
        };
        if letter.len() != 1 {
            return Err("Choose a single letter after Ctrl+ or Ctrl+Shift+.".into());
        }
        let binding = Self {
            shift,
            key: letter.as_bytes()[0],
        };
        binding.validate()?;
        Ok(binding)
    }

    fn validate(self) -> Result<(), String> {
        // Reserve both shifted and unshifted forms of app commands and clipboard keys.
        if !self.key.is_ascii_uppercase()
            || b"ACHIKNOPSVXYZ".contains(&self.key)
            || (self.shift && self.key == b'B')
        {
            return Err("Shortcut unavailable. Try Ctrl+J or Ctrl+Shift+J.".into());
        }
        Ok(())
    }

    pub fn label(self) -> String {
        format!(
            "Ctrl+{}{}",
            if self.shift { "Shift+" } else { "" },
            self.key as char
        )
    }
}

#[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq, Clone, Copy)]
pub enum Dock {
    #[default]
    Hidden,
    Right,
    Bottom,
    Thumb,
}

#[derive(Serialize, Deserialize, Default, Debug, PartialEq, Clone, Copy)]
pub enum Backdrop {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Serialize, Deserialize, Default, Debug, PartialEq, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    pub dock: Dock,
    pub backdrop: Backdrop,
    pub spanish: bool,
}

// Keeping this file separate lets the preceding preview read its strict preset schema after rollback.
impl Workspace {
    pub fn load(path: &Path) -> Result<Self, String> {
        let file = match File::open(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            result => result.map_err(|e| e.to_string())?,
        };
        let mut bytes = Vec::new();
        file.take(1025)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 1024 {
            return Err("Workspace settings exceed 1 KiB.".into());
        }
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    }

    pub fn save(self, path: &Path) -> Result<(), String> {
        write_local(path, &serde_json::to_vec(&self).map_err(|e| e.to_string())?)
    }
}

#[derive(Serialize, Deserialize, Default, Debug, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub presets: Vec<Preset>,
    pub undo: Option<Binding>,
    pub redo: Option<Binding>,
}

impl Preferences {
    pub fn history(&self, key: u16, ctrl: bool, shift: bool, alt: bool) -> Option<bool> {
        if !ctrl || alt {
            return None;
        }
        let key = Some(Binding {
            key: u8::try_from(key).ok()?,
            shift,
        });
        if self.undo == key {
            Some(false)
        } else if self.redo == key {
            Some(true)
        } else {
            None
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.presets.len() > MAX_PRESETS {
            return Err(format!(
                "Delete a preset before adding more than {MAX_PRESETS}."
            ));
        }
        for (i, p) in self.presets.iter().enumerate() {
            p.validate()?;
            if self.presets[..i]
                .iter()
                .any(|other| other.name.to_lowercase() == p.name.to_lowercase())
            {
                return Err("Choose a unique preset name.".into());
            }
        }
        for key in [self.undo, self.redo].into_iter().flatten() {
            key.validate()?;
        }
        if self.undo.is_some() && self.undo == self.redo {
            return Err("Choose different keys for undo and redo.".into());
        }
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = match File::open(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            result => result.map_err(|e| e.to_string())?,
        };
        let mut bytes = Vec::new();
        file.take(MAX_SETTINGS + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_SETTINGS {
            return Err("Brush and shortcut settings exceed 32 KiB.".into());
        }
        let data: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        data.validate()?;
        Ok(data)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        write_local(path, &bytes)
    }
}

pub fn write_local(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // The session lock protects this single reserved staging path. Only a new
    // save may replace the incomplete copy left by an interrupted write.
    let staging = path.with_extension("json.pending");
    if let Err(e) = std::fs::remove_file(&staging) {
        if e.kind() != io::ErrorKind::NotFound {
            return Err(format!("Cannot replace pending settings. {e}"));
        }
    }
    let mut file =
        File::create_new(&staging).map_err(|e| format!("Cannot stage local settings. {e}"))?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written.and_then(|()| std::fs::rename(&staging, path)) {
        let mut message = format!("Cannot save local settings. {error}");
        if let Err(e) = std::fs::remove_file(&staging) {
            message.push_str(&format!(" Could not remove {}. {e}", staging.display()));
        }
        return Err(message);
    }
    Ok(())
}
