//! CROW-284: check portable settings exports and optionally import verified copies.
//!
//! Dry run (default): import_settings FILE.json...
//! Import:            import_settings --copy NEW_FOLDER FILE.json...
//!
//! Version 1 follows the portable settings exporter. A file is eligible only when it is
//! byte for byte what the exporter writes: 2-space JSON, LF, trailing newline, closed key
//! sets at every level, exact types and bounds, unique keys and preset ids. Files holding
//! anything that looks like a credential or a file path are refused.
//!
//! Nothing is written without --copy. Originals are only opened for reading. Each copy
//! is named by its SHA-256, staged in a private hidden sibling of NEW_FOLDER, read back
//! cold, and all copies appear together through a single folder rename.

use serde::de::{DeserializeSeed, Deserializer, Error as DeError, MapAccess, SeqAccess, Visitor};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use uuid::Uuid;

const USAGE: &str = "Usage: import_settings [--copy NEW_FOLDER] [--] FILE.json...";
// The exporter refuses larger output (too_large), so buffering more would only cost memory.
const MAX_FILE: usize = 4_194_304;
const READ_LIMIT: u64 = MAX_FILE as u64;
// The deepest valid path is root > brushPresets > preset > dynamics > mapping.
const MAX_DEPTH: usize = 32;
const MAX_OVERRIDES: usize = 256;
const MAX_PRESETS: usize = 500;
const MAX_ISSUES: usize = 200;
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

const FORMAT: &str = "crossdraw.portable-settings";
const TOP_KEYS: [&str; 7] = [
    "format",
    "version",
    "exportedAt",
    "source",
    "shortcuts",
    "brushPresets",
    "report",
];
const PLATFORMS: &[&str] = &["web", "android", "ios", "electron"];
const CATEGORIES: &[&str] = &["basic", "artistic", "texture", "custom"];
const MODIFIERS: &[&str] = &["ctrl", "shift", "alt", "meta"];
const SOURCES: &[&str] = &["shortcuts", "brushPresets", "dynamics"];
const REASONS: &[&str] = &[
    "unreadable",
    "too_large",
    "invalid_json",
    "wrong_type",
    "unknown_action",
    "invalid_value",
    "unknown_field",
    "duplicate_id",
    "limit_exceeded",
];
const ACTIONS: &[&str] = &[
    "tool.select",
    "tool.pen",
    "tool.rectangle",
    "tool.ellipse",
    "tool.polygon",
    "tool.star",
    "tool.cloneStamp",
    "tool.text",
    "tool.frameText",
    "tool.node",
    "tool.eyedropper",
    "tool.hand",
    "tool.measure",
    "tool.brush",
    "tool.crop",
    "tool.comment",
    "tool.line",
    "tool.pencil",
    "tool.eraser",
    "tool.pixelDraw",
    "tool.pixelLine",
    "tool.pixelRect",
    "tool.pixelEllipse",
    "tool.pixelErase",
    "tool.gradient",
    "tool.fill",
    "tool.zoom",
    "tool.lasso",
    "tool.marquee",
    "tool.knife",
    "tool.artboard",
    "tool.slice",
    "view.quickMask",
    "view.zoomIn",
    "view.zoomOut",
    "view.zoomFit",
    "view.zoomToSelection",
    "view.toggleGrid",
    "view.toggleSnap",
    "view.toggleRulers",
    "view.pixelPreview",
    "view.3dLayerView",
    "file.newFromClipboard",
    "file.open",
    "file.save",
    "file.saveAs",
    "file.export",
    "file.quickExport",
    "edit.undo",
    "edit.redo",
    "edit.redoAlternate",
    "edit.selectAll",
    "edit.deselect",
    "edit.delete",
    "edit.copy",
    "edit.paste",
    "edit.cut",
    "edit.copyStyle",
    "edit.pasteStyle",
    "edit.flipH",
    "edit.flipV",
    "edit.nudgeLeft",
    "edit.nudgeRight",
    "edit.nudgeUp",
    "edit.nudgeDown",
    "edit.nudgeLeftBig",
    "edit.nudgeRightBig",
    "edit.nudgeUpBig",
    "edit.nudgeDownBig",
    "edit.findReplace",
    "layer.duplicate",
    "layer.group",
    "layer.ungroup",
    "layer.bringToFront",
    "layer.bringForward",
    "layer.sendBackward",
    "layer.sendToBack",
];

#[derive(Clone, Copy)]
enum Rule {
    /// Finite number in lo..=hi.
    Range(f64, f64),
    /// Finite number above 0 and at most the bound.
    AboveZero(f64),
    Integer(f64, f64),
    Flag,
    Color,
    OneOf(&'static [&'static str]),
}

/// (key, required, rule)
type Table = [(&'static str, bool, Rule)];

const SETTINGS: &Table = &[
    ("size", true, Rule::AboveZero(5000.0)),
    ("hardness", true, Rule::Range(0.0, 1.0)),
    ("opacity", true, Rule::Range(0.0, 1.0)),
    ("flow", true, Rule::Range(0.0, 1.0)),
    ("spacing", true, Rule::AboveZero(2.0)),
    ("color", true, Rule::Color),
    (
        "speedCurve",
        false,
        Rule::OneOf(&["constant", "linear", "ease"]),
    ),
    ("scatterX", false, Rule::Range(0.0, 500.0)),
    ("scatterY", false, Rule::Range(0.0, 500.0)),
    ("count", false, Rule::Integer(1.0, 16.0)),
    ("countJitter", false, Rule::Range(0.0, 100.0)),
    ("sizeJitter", false, Rule::Range(0.0, 100.0)),
    ("angleJitter", false, Rule::Range(0.0, 360.0)),
    ("roundnessJitter", false, Rule::Range(0.0, 100.0)),
    ("textureEnabled", false, Rule::Flag),
    (
        "texturePattern",
        false,
        Rule::OneOf(&["noise", "canvas", "burlap", "brick", "crosshatch"]),
    ),
    ("textureScale", false, Rule::Range(10.0, 1000.0)),
    ("textureDepth", false, Rule::Range(0.0, 100.0)),
    ("dualBrushEnabled", false, Rule::Flag),
    ("dualBrushSize", false, Rule::AboveZero(5000.0)),
    ("dualBrushSpacing", false, Rule::AboveZero(2.0)),
    ("dualBrushScatter", false, Rule::Range(0.0, 500.0)),
];

const MAPPING: &Table = &[
    ("sizeMin", true, Rule::Range(0.0, 100.0)),
    ("sizeMax", true, Rule::Range(0.0, 100.0)),
    ("opacityMin", true, Rule::Range(0.0, 100.0)),
    ("opacityMax", true, Rule::Range(0.0, 100.0)),
    ("flowMin", true, Rule::Range(0.0, 100.0)),
    ("flowMax", true, Rule::Range(0.0, 100.0)),
    ("hardnessMin", true, Rule::Range(0.0, 100.0)),
    ("hardnessMax", true, Rule::Range(0.0, 100.0)),
    ("tiltBoost", true, Rule::Range(0.0, 100.0)),
    ("enabled", true, Rule::Flag),
    (
        "calibration",
        true,
        Rule::OneOf(&["light", "linear", "heavy"]),
    ),
];

const SECRET_WORDS: &[&str] = &[
    "password=",
    "password:",
    "passwd",
    "passphrase",
    "api_key",
    "api-key",
    "apikey",
    "access_token",
    "refresh_token",
    "id_token",
    "auth_token",
    "client_secret",
    "private_key",
    "private key",
    "bearer ",
    "authorization:",
    "-----begin",
];
const SECRET_PREFIXES: &[&str] = &[
    "sk-",
    "sk_live_",
    "sk_test_",
    "rk_live_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "akia",
    "aiza",
    "ya29.",
];
const PATH_PREFIXES: &[&str] = &["/", "~/", "./", "../", "file:", "content:", "blob:"];
const PATH_PARTS: &[&str] = &[
    "\\",
    "://",
    "/../",
    "/users/",
    "/home/",
    "/storage/",
    "/sdcard/",
    "/var/",
    "/tmp/",
    "/private/",
    "/data/",
];

fn main() -> ExitCode {
    let (dest, files) = match parse_args(std::env::args_os().skip(1)) {
        Ok(parsed) => parsed,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if run(dest.as_deref(), &files) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn parse_args(
    args: impl IntoIterator<Item = OsString>,
) -> Result<(Option<PathBuf>, Vec<PathBuf>), String> {
    let mut dest = None;
    let mut files = Vec::new();
    let mut options = true;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if options && arg == "--" {
            options = false;
        } else if options && arg == "--copy" {
            let folder = args.next().ok_or("--copy needs a new destination folder")?;
            if folder.to_string_lossy().starts_with('-') || folder.is_empty() {
                return Err("Give --copy a folder path. Prefix a leading dash with ./".into());
            }
            if dest.replace(PathBuf::from(folder)).is_some() {
                return Err("Give --copy only once".into());
            }
        } else if options && arg.to_string_lossy().starts_with('-') {
            return Err(format!("Unknown option {}", arg.to_string_lossy()));
        } else {
            let path = PathBuf::from(arg);
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                return Err(format!(
                    "Only .json settings exports can be listed: {}",
                    path.display()
                ));
            }
            files.push(path);
        }
    }
    if files.is_empty() {
        return Err("Name at least one .json settings export".into());
    }
    Ok((dest, files))
}

fn run(dest: Option<&Path>, files: &[PathBuf]) -> bool {
    println!("sha256\tbytes\tstatus\tpath");
    let mut entries = Vec::new();
    let mut ready = true;
    for path in files {
        match inventory(path) {
            Ok(entry) => {
                println!("{}", entry.describe());
                ready &= entry.verdict.is_ok();
                entries.push(entry);
            }
            Err(e) => {
                println!("-\t-\tunreadable: {e}\t{}", path.display());
                ready = false;
            }
        }
    }
    let Some(dest) = dest else {
        eprintln!("Dry run. Nothing was copied.");
        return ready;
    };
    if entries.len() != files.len() {
        eprintln!("Nothing was copied because a listed file could not be read.");
        return false;
    }
    match import(&entries, dest) {
        Ok(leftovers) => {
            for path in leftovers {
                eprintln!(
                    "Possible interrupted import left untouched: {}",
                    path.display()
                );
            }
            let copies: HashSet<&str> = entries.iter().map(|e| e.sha256.as_str()).collect();
            println!(
                "Published {} verified copies of {} files in {}, each named SHA256.json",
                copies.len(),
                entries.len(),
                dest.display()
            );
            true
        }
        Err(e) => {
            eprintln!("{e}");
            false
        }
    }
}

#[derive(Debug, PartialEq)]
struct Summary {
    platform: String,
    exported_at: String,
    overrides: usize,
    presets: usize,
    dynamics: usize,
    issues: usize,
    omitted: u64,
}

#[derive(Debug)]
struct Entry {
    path: PathBuf,
    len: u64,
    sha256: String,
    verdict: Result<Summary, String>,
}

impl Entry {
    fn describe(&self) -> String {
        let verdict = match &self.verdict {
            Ok(s) => format!(
                "eligible: {} export of {}, {} shortcut overrides, {} brush presets \
                 ({} with dynamics), {} reported issues ({} more omitted)",
                s.platform, s.exported_at, s.overrides, s.presets, s.dynamics, s.issues, s.omitted
            ),
            Err(e) => format!("ineligible: {e}"),
        };
        format!(
            "{}\t{}\t{verdict}\t{}",
            self.sha256,
            self.len,
            self.path.display()
        )
    }
}

fn inventory(path: &Path) -> Result<Entry, String> {
    let (bytes, len, sha256) = read_regular(path)?;
    Ok(Entry {
        path: path.to_owned(),
        len,
        sha256,
        verdict: validate(&bytes),
    })
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Error messages name fields by path and never repeat stored values, which may be the
/// very credentials the check refuses.
fn validate(bytes: &[u8]) -> Result<Summary, String> {
    if bytes.len() > MAX_FILE {
        return Err(format!("larger than {MAX_FILE} bytes"));
    }
    let text =
        std::str::from_utf8(bytes).map_err(|e| format!("not UTF-8 (byte {})", e.valid_up_to()))?;
    if text.starts_with('\u{feff}') {
        return Err("starts with a byte order mark".into());
    }
    if text.contains('\r') {
        return Err("has CR line endings; the exporter writes LF only".into());
    }
    if !text.ends_with('\n') {
        return Err("does not end with a newline".into());
    }
    let root = parse(text)?;
    let summary = check_export(&root)?;
    let expected = canonical(&root);
    if expected != text {
        let at = expected
            .bytes()
            .zip(text.bytes())
            .position(|(a, b)| a != b)
            .unwrap_or(expected.len().min(text.len()));
        let line = text.as_bytes()[..at]
            .iter()
            .filter(|&&b| b == b'\n')
            .count()
            + 1;
        return Err(format!(
            "not laid out exactly as the exporter writes it (2-space JSON); \
             first difference on line {line}"
        ));
    }
    Ok(summary)
}

fn check_export(root: &Json) -> Result<Summary, String> {
    let fields = obj(root, "the file")?;
    let keys: Vec<&str> = fields.iter().map(|(k, _)| k.as_str()).collect();
    if keys != TOP_KEYS {
        if let Some(key) = keys.iter().find(|k| !TOP_KEYS.contains(*k)) {
            return Err(format!("unknown top-level field {}", shown(key)));
        }
        if let Some(key) = TOP_KEYS.iter().find(|k| !keys.contains(*k)) {
            return Err(format!("{key} is missing"));
        }
        return Err(format!(
            "top-level fields must appear in the order {}",
            TOP_KEYS.join(", ")
        ));
    }
    if string(&fields[0].1, "format")? != FORMAT {
        return Err(format!("format is not {FORMAT}"));
    }
    if integer(&fields[1].1, "version", 0.0, MAX_SAFE_INTEGER)? != 1.0 {
        return Err(
            "version must be 1, the only contract version this importer understands".into(),
        );
    }
    let exported_at = string(&fields[2].1, "exportedAt")?;
    if !is_iso_utc(exported_at) {
        return Err("exportedAt must be a UTC time like 2026-12-14T10:00:00.000Z".into());
    }
    let source = closed(&fields[3].1, "source", &["platform"], &[])?;
    let platform = one_of(
        need(source, "source", "platform")?,
        "source.platform",
        PLATFORMS,
    )?;
    let overrides = check_shortcuts(&fields[4].1)?;

    let presets = array(&fields[5].1, "brushPresets")?;
    if presets.len() > MAX_PRESETS {
        return Err(format!(
            "brushPresets holds more than {MAX_PRESETS} presets"
        ));
    }
    let mut ids = HashSet::new();
    let mut dynamics = 0;
    for (i, preset) in presets.iter().enumerate() {
        if check_preset(preset, &format!("brushPresets[{i}]"), &mut ids)? {
            dynamics += 1;
        }
    }
    let (issues, omitted) = check_report(&fields[6].1)?;
    if overrides == 0 && presets.is_empty() {
        return Err(
            "holds no shortcut overrides and no brush presets; the exporter refuses such files"
                .into(),
        );
    }
    Ok(Summary {
        platform: platform.to_owned(),
        exported_at: exported_at.to_owned(),
        overrides,
        presets: presets.len(),
        dynamics,
        issues,
        omitted,
    })
}

fn check_shortcuts(value: &Json) -> Result<usize, String> {
    let fields = closed(value, "shortcuts", &["overrides"], &[])?;
    let overrides = obj(
        need(fields, "shortcuts", "overrides")?,
        "shortcuts.overrides",
    )?;
    if overrides.len() > MAX_OVERRIDES {
        return Err(format!(
            "shortcuts.overrides holds more than {MAX_OVERRIDES} entries"
        ));
    }
    for (action, combo) in overrides {
        let at = format!("shortcuts.overrides.{}", shown(action));
        if !ACTIONS.contains(&action.as_str()) {
            return Err(format!("{at} is not a known action"));
        }
        let combo = string(combo, &at)?;
        if !is_combo(combo) {
            return Err(format!("{at} is not a valid key combination"));
        }
        // "/" and "\" are ordinary keys, so combos get the credential check only.
        refuse_credential(combo, &at)?;
    }
    Ok(overrides.len())
}

/// Returns whether the preset carries dynamics.
fn check_preset(value: &Json, at: &str, ids: &mut HashSet<String>) -> Result<bool, String> {
    let fields = closed(
        value,
        at,
        &["id", "name", "category", "settings"],
        &["dynamics"],
    )?;
    let id_at = format!("{at}.id");
    let id = string(need(fields, at, "id")?, &id_at)?;
    if !is_preset_id(id) {
        return Err(format!(
            "{id_at} must be 1 to 128 letters, digits, '.', '_', ':' or '-', \
             starting with a letter or digit"
        ));
    }
    refuse_sensitive(id, &id_at)?;
    if !ids.insert(id.to_owned()) {
        return Err(format!("{id_at} repeats an earlier preset id"));
    }
    let name_at = format!("{at}.name");
    let name = string(need(fields, at, "name")?, &name_at)?;
    if !(1..=200).contains(&name.encode_utf16().count())
        || name.chars().any(char::is_control)
        || name.chars().all(|c| c.is_whitespace() || c == '\u{feff}')
    {
        return Err(format!(
            "{name_at} must be 1 to 200 UTF-16 code units without control characters"
        ));
    }
    refuse_sensitive(name, &name_at)?;
    one_of(
        need(fields, at, "category")?,
        &format!("{at}.category"),
        CATEGORIES,
    )?;
    check_table(
        need(fields, at, "settings")?,
        &format!("{at}.settings"),
        SETTINGS,
    )?;
    match get(fields, "dynamics") {
        Some(dynamics) => {
            let at = format!("{at}.dynamics");
            let parts = closed(dynamics, &at, &["smoothing", "mapping"], &[])?;
            check_rule(
                need(parts, &at, "smoothing")?,
                &format!("{at}.smoothing"),
                Rule::Range(0.0, 90.0),
            )?;
            check_table(
                need(parts, &at, "mapping")?,
                &format!("{at}.mapping"),
                MAPPING,
            )?;
            Ok(true)
        }
        None => Ok(false),
    }
}

fn check_report(value: &Json) -> Result<(usize, u64), String> {
    let fields = closed(value, "report", &["issues", "omittedIssues"], &[])?;
    let issues = array(need(fields, "report", "issues")?, "report.issues")?;
    if issues.len() > MAX_ISSUES {
        return Err(format!("report.issues holds more than {MAX_ISSUES} issues"));
    }
    for (i, issue) in issues.iter().enumerate() {
        let at = format!("report.issues[{i}]");
        let parts = closed(issue, &at, &["source", "path", "reason"], &[])?;
        let source = one_of(
            need(parts, &at, "source")?,
            &format!("{at}.source"),
            SOURCES,
        )?;
        let reason = one_of(
            need(parts, &at, "reason")?,
            &format!("{at}.reason"),
            REASONS,
        )?;
        let path = string(need(parts, &at, "path")?, &format!("{at}.path"))?;
        if !issue_path_fits(source, path) {
            return Err(format!("{at}.path is not a {source} issue path"));
        }
        let fits = match reason {
            "unknown_action" => source == "shortcuts",
            "duplicate_id" => source == "brushPresets",
            "limit_exceeded" => source != "dynamics",
            _ => true,
        };
        if !fits {
            return Err(format!("{at}.reason {reason} cannot come from {source}"));
        }
    }
    let omitted = integer(
        need(fields, "report", "omittedIssues")?,
        "report.omittedIssues",
        0.0,
        MAX_SAFE_INTEGER,
    )?;
    if omitted > 0.0 && issues.len() < MAX_ISSUES {
        return Err(format!(
            "report.omittedIssues is above 0 although fewer than {MAX_ISSUES} issues are listed"
        ));
    }
    Ok((issues.len(), omitted as u64))
}

/// Paths start at their source, use S2 indices and show a storage key only when it
/// matches [A-Za-z0-9_.]{1,64}, otherwise "[key]".
fn issue_path_fits(source: &str, path: &str) -> bool {
    let root = if source == "shortcuts" {
        "shortcuts"
    } else {
        "brushPresets"
    };
    let Some(mut rest) = path.strip_prefix(root) else {
        return false;
    };
    if path.len() > 256
        || (source == "dynamics" && !rest.starts_with('['))
        || !(rest.is_empty() || rest.starts_with(['.', '[']))
    {
        return false;
    }
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('[') {
            let Some(end) = after.find(']') else {
                return false;
            };
            let inner = &after[..end];
            let index = (1..=10).contains(&inner.len())
                && inner.bytes().all(|b| b.is_ascii_digit())
                && (inner == "0" || !inner.starts_with('0'));
            if !(index || inner == "key") {
                return false;
            }
            rest = &after[end + 1..];
        } else if let Some(after) = rest.strip_prefix('.') {
            let end = after.find('[').unwrap_or(after.len());
            let name = &after[..end];
            if (name.is_empty() && end == after.len())
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
            {
                return false;
            }
            rest = &after[end..];
        } else {
            return false;
        }
    }
    true
}

/// The exporter checks the original length before folding modifier names.
fn is_combo(combo: &str) -> bool {
    let lower = combo.to_lowercase();
    if !(1..=64).contains(&combo.encode_utf16().count()) {
        return false;
    }
    let mut parts: Vec<&str> = lower.split('+').collect();
    let Some(key) = parts.pop() else {
        return false;
    };
    let mut seen = Vec::new();
    for part in parts {
        if !MODIFIERS.contains(&part) || seen.contains(&part) {
            return false;
        }
        seen.push(part);
    }
    // eventToCombo() writes the space bar as a literal " ".
    key == " "
        || (!MODIFIERS.contains(&key)
            && (1..=24).contains(&key.encode_utf16().count())
            && !key
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '\u{feff}'))
}

fn is_preset_id(id: &str) -> bool {
    let b = id.as_bytes();
    (1..=128).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b':' | b'-'))
}

fn is_color(s: &str) -> bool {
    s.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// Date.prototype.toISOString() output for years 0000..9999.
fn is_iso_utc(s: &str) -> bool {
    let layout = b"0000-00-00T00:00:00.000Z";
    if s.len() != layout.len()
        || !s.bytes().zip(layout).all(|(c, &l)| {
            if l == b'0' {
                c.is_ascii_digit()
            } else {
                c == l
            }
        })
    {
        return false;
    }
    let num = |from: usize, to: usize| s[from..to].parse::<u32>().unwrap_or(u32::MAX);
    let (year, month, day) = (num(0, 4), num(5, 7), num(8, 10));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    (1..=days).contains(&day) && num(11, 13) < 24 && num(14, 16) < 60 && num(17, 19) < 60
}

fn refuse_sensitive(text: &str, at: &str) -> Result<(), String> {
    if looks_like_path(text) {
        return Err(format!(
            "{at} looks like a file path or URL. Settings exports never hold paths, so the file is refused"
        ));
    }
    refuse_credential(text, at)
}

fn refuse_credential(text: &str, at: &str) -> Result<(), String> {
    if looks_like_credential(text) {
        return Err(format!(
            "{at} looks like a credential. Settings exports never hold credentials, so the file is refused"
        ));
    }
    Ok(())
}

fn looks_like_path(text: &str) -> bool {
    let lower = text.to_lowercase();
    let b = lower.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/';
    drive
        || PATH_PREFIXES.iter().any(|p| lower.starts_with(p))
        || PATH_PARTS.iter().any(|p| lower.contains(p))
}

fn looks_like_credential(text: &str) -> bool {
    let lower = text.to_lowercase();
    if SECRET_WORDS.iter().any(|w| lower.contains(w)) {
        return true;
    }
    let token_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    let prefixed = |token: &str| {
        SECRET_PREFIXES.iter().any(|p| {
            token.strip_prefix(p).is_some_and(|rest| {
                rest.len() >= 16
                    && rest
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            })
        })
    };
    let jwt = |token: &str| {
        let parts: Vec<&str> = token.split('.').collect();
        token.starts_with("eyj") && parts.len() == 3 && parts.iter().all(|p| p.len() >= 8)
    };
    // Long mixed letter and digit runs read as keys or digests; UUIDs break every 12.
    let opaque = |run: &str| {
        run.len() >= 40
            && run.bytes().filter(u8::is_ascii_digit).count() >= 4
            && run.bytes().filter(u8::is_ascii_alphabetic).count() >= 4
    };
    lower
        .split(|c: char| !token_char(c))
        .any(|t| prefixed(t) || jwt(t))
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(opaque)
}

// ---------------------------------------------------------------------------
// Typed access to the parsed tree
// ---------------------------------------------------------------------------

type Fields = [(String, Json)];

/// Storage keys appear in messages only when harmless, as in report paths.
fn shown(key: &str) -> String {
    if (1..=64).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
    {
        key.to_owned()
    } else {
        "[key]".to_owned()
    }
}

fn obj<'a>(value: &'a Json, at: &str) -> Result<&'a Fields, String> {
    match value {
        Json::Obj(fields) => Ok(fields),
        _ => Err(format!("{at} must be an object")),
    }
}

fn array<'a>(value: &'a Json, at: &str) -> Result<&'a [Json], String> {
    match value {
        Json::Arr(items) => Ok(items),
        _ => Err(format!("{at} must be an array")),
    }
}

fn string<'a>(value: &'a Json, at: &str) -> Result<&'a str, String> {
    match value {
        Json::Str(s) => Ok(s),
        _ => Err(format!("{at} must be a string")),
    }
}

fn number(value: &Json, at: &str) -> Result<f64, String> {
    match value {
        Json::Num(n) => Ok(*n),
        _ => Err(format!("{at} must be a number")),
    }
}

fn integer(value: &Json, at: &str, lo: f64, hi: f64) -> Result<f64, String> {
    let n = number(value, at)?;
    if n.fract() != 0.0 || !(lo..=hi).contains(&n) {
        return Err(format!("{at} must be a whole number from {lo} to {hi}"));
    }
    Ok(n)
}

fn one_of<'a>(value: &'a Json, at: &str, allowed: &[&str]) -> Result<&'a str, String> {
    let s = string(value, at)?;
    if !allowed.contains(&s) {
        return Err(format!("{at} must be one of {}", allowed.join(", ")));
    }
    Ok(s)
}

fn get<'a>(fields: &'a Fields, key: &str) -> Option<&'a Json> {
    fields.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn need<'a>(fields: &'a Fields, at: &str, key: &str) -> Result<&'a Json, String> {
    get(fields, key).ok_or_else(|| format!("{at}.{key} is missing"))
}

/// An object holding every required key, optional keys, and nothing else.
fn closed<'a>(
    value: &'a Json,
    at: &str,
    required: &[&str],
    optional: &[&str],
) -> Result<&'a Fields, String> {
    let fields = obj(value, at)?;
    if let Some((key, _)) = fields
        .iter()
        .find(|(k, _)| !required.contains(&k.as_str()) && !optional.contains(&k.as_str()))
    {
        return Err(format!("{at} has unknown field {}", shown(key)));
    }
    for key in required {
        need(fields, at, key)?;
    }
    Ok(fields)
}

fn check_table(value: &Json, at: &str, table: &Table) -> Result<(), String> {
    let required: Vec<&str> = table.iter().filter(|r| r.1).map(|r| r.0).collect();
    let optional: Vec<&str> = table.iter().filter(|r| !r.1).map(|r| r.0).collect();
    for (key, item) in closed(value, at, &required, &optional)? {
        if let Some(&(_, _, rule)) = table.iter().find(|r| r.0 == key.as_str()) {
            check_rule(item, &format!("{at}.{key}"), rule)?;
        }
    }
    Ok(())
}

fn check_rule(value: &Json, at: &str, rule: Rule) -> Result<(), String> {
    match rule {
        Rule::Range(lo, hi) => {
            if !(lo..=hi).contains(&number(value, at)?) {
                return Err(format!("{at} must be from {lo} to {hi}"));
            }
        }
        Rule::AboveZero(hi) => {
            let n = number(value, at)?;
            if !(n > 0.0 && n <= hi) {
                return Err(format!("{at} must be above 0 and at most {hi}"));
            }
        }
        Rule::Integer(lo, hi) => {
            integer(value, at, lo, hi)?;
        }
        Rule::Flag => {
            if !matches!(value, Json::Bool(_)) {
                return Err(format!("{at} must be true or false"));
            }
        }
        Rule::Color => {
            if !is_color(string(value, at)?) {
                return Err(format!(
                    "{at} must be a #rgb, #rgba, #rrggbb or #rrggbbaa colour"
                ));
            }
        }
        Rule::OneOf(allowed) => {
            one_of(value, at, allowed)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Strict JSON: keeps key order, refuses duplicate keys, bounded nesting
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

/// serde_json does the RFC 8259 grammar (strict numbers, escapes, paired surrogates,
/// no trailing data); Level keeps key order, refuses duplicates and bounds nesting
/// before serde_json's own recursion limit of 128 is reached.
fn parse(text: &str) -> Result<Json, String> {
    let mut de = serde_json::Deserializer::from_str(text);
    Level(0)
        .deserialize(&mut de)
        .and_then(|root| de.end().map(|()| root))
        .map_err(|e| {
            let full = e.to_string();
            let at = format!(" at line {} column {}", e.line(), e.column());
            let what = full.strip_suffix(&at).unwrap_or(&full);
            // serde_json reports a lone surrogate as either of two codes; keep one wording.
            let what = if what.contains("surrogate") || what.contains("end of hex escape") {
                "unpaired surrogate escape"
            } else {
                what
            };
            format!("not valid JSON{at}: {what}")
        })
}

/// Nesting depth of the value about to be read; the root is 0.
struct Level(usize);

impl<'de> DeserializeSeed<'de> for Level {
    type Value = Json;

    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Json, D::Error> {
        if self.0 > MAX_DEPTH {
            return Err(D::Error::custom("nested too deeply"));
        }
        de.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Level {
    type Value = Json;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Json, E> {
        Ok(Json::Bool(value))
    }

    // Rounds to nearest like parsing the digits as f64 would.
    fn visit_u64<E>(self, value: u64) -> Result<Json, E> {
        Ok(Json::Num(value as f64))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Json, E> {
        Ok(Json::Num(value as f64))
    }

    fn visit_f64<E: DeError>(self, value: f64) -> Result<Json, E> {
        if !value.is_finite() {
            return Err(E::custom("number out of range"));
        }
        Ok(Json::Num(value))
    }

    fn visit_str<E>(self, value: &str) -> Result<Json, E> {
        Ok(Json::Str(value.to_owned()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(Level(self.0 + 1))? {
            items.push(item);
        }
        Ok(Json::Arr(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
        let mut fields = Vec::new();
        let mut keys = HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !keys.insert(key.clone()) {
                return Err(A::Error::custom(format_args!(
                    "duplicate key {}",
                    shown(&key)
                )));
            }
            let value = map.next_value_seed(Level(self.0 + 1))?;
            fields.push((key, value));
        }
        Ok(Json::Obj(fields))
    }
}

/// What JSON.stringify(value, null, 2) + "\n" produces for this tree.
fn canonical(value: &Json) -> String {
    let mut out = String::new();
    write_json(value, 0, &mut out);
    out.push('\n');
    out
}

fn write_json(value: &Json, depth: usize, out: &mut String) {
    let indent = |depth: usize, out: &mut String| out.push_str(&"  ".repeat(depth));
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Num(n) => out.push_str(&js_number(*n)),
        Json::Str(s) => write_string(s, out),
        Json::Arr(items) if items.is_empty() => out.push_str("[]"),
        Json::Obj(fields) if fields.is_empty() => out.push_str("{}"),
        Json::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                out.push_str(if i == 0 { "\n" } else { ",\n" });
                indent(depth + 1, out);
                write_json(item, depth + 1, out);
            }
            out.push('\n');
            indent(depth, out);
            out.push(']');
        }
        Json::Obj(fields) => {
            out.push('{');
            for (i, (key, item)) in fields.iter().enumerate() {
                out.push_str(if i == 0 { "\n" } else { ",\n" });
                indent(depth + 1, out);
                write_string(key, out);
                out.push_str(": ");
                write_json(item, depth + 1, out);
            }
            out.push('\n');
            indent(depth, out);
            out.push('}');
        }
    }
}

/// JSON.stringify string quoting. serde_json escapes the same set: '"', '\', short
/// forms for \b \f \n \r \t, other controls as lowercase \u00xx, and nothing else
/// (a Rust str cannot hold the lone surrogates JSON.stringify would also escape).
fn write_string(s: &str, out: &mut String) {
    out.push_str(&serde_json::to_string(s).expect("a str always serializes"));
}

/// ECMAScript Number::toString for finite values. Rust's {:e} yields the same
/// shortest round-trip digits; only the placement of the point differs.
fn js_number(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if value < 0.0 {
        return format!("-{}", js_number(-value));
    }
    let sci = format!("{value:e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp.parse::<i32>().unwrap_or(0) + 1;
    if k <= n && n <= 21 {
        digits + &"0".repeat((n - k) as usize)
    } else if 0 < n && n <= 21 {
        let (whole, fraction) = digits.split_at(n as usize);
        format!("{whole}.{fraction}")
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let sign = if e < 0 { '-' } else { '+' };
        let (first, rest) = digits.split_at(1);
        let point = if rest.is_empty() { "" } else { "." };
        format!("{first}{point}{rest}e{sign}{}", e.abs())
    }
}

// ---------------------------------------------------------------------------
// Copying
// ---------------------------------------------------------------------------

fn open_regular(path: &Path) -> Result<File, String> {
    let link = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !link.is_file() {
        return Err("not a regular file. Symlinks and folders are refused".into());
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: a link swapped in after the check opens as the
        // link itself and then fails is_file below.
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    let opened = file.metadata().map_err(|e| e.to_string())?;
    if !opened.is_file() {
        return Err("not a regular file. Symlinks and folders are refused".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // std has no O_NOFOLLOW, so a symlink swapped in after the check shows up as a different inode.
        if (opened.dev(), opened.ino()) != (link.dev(), link.ino()) {
            return Err("replaced while it was being opened".into());
        }
    }
    Ok(file)
}

/// Hashes the whole file but keeps at most READ_LIMIT plus one chunk in memory.
fn read_regular(path: &Path) -> Result<(Vec<u8>, u64, String), String> {
    let mut file = open_regular(path)?;
    let mut hasher = Sha256::new();
    let mut kept = Vec::new();
    let mut len = 0u64;
    let mut chunk = vec![0; 64 * 1024];
    loop {
        let n = match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        };
        hasher.update(&chunk[..n]);
        len += n as u64;
        if kept.len() as u64 <= READ_LIMIT {
            kept.extend_from_slice(&chunk[..n]);
        }
    }
    let sha256 = format!("{:x}", hasher.finalize());
    Ok((kept, len, sha256))
}

fn copy_name(sha256: &str) -> String {
    format!("{sha256}.json")
}

fn absent(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(format!(
            "{} already exists. Choose a new destination folder.",
            path.display()
        )),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Copies are named by content, so listing one export twice stores it once and two
/// exports sharing a file name cannot collide.
fn import(entries: &[Entry], dest: &Path) -> Result<Vec<PathBuf>, String> {
    if entries.is_empty() {
        return Err("Nothing was copied. Name at least one settings export.".into());
    }
    for entry in entries {
        if let Err(e) = &entry.verdict {
            return Err(format!(
                "Nothing was copied. {} is not eligible: {e}",
                entry.path.display()
            ));
        }
    }
    let name = dest
        .file_name()
        .ok_or("Choose a new destination folder name")?;
    let parent = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let target = parent.join(name);
    let parent_meta =
        fs::symlink_metadata(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    if parent_meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a symlink. Name the folder it points to so nothing is written through a link.",
            parent.display()
        ));
    }
    if !parent_meta.is_dir() {
        return Err(format!("{} is not a folder", parent.display()));
    }
    absent(&target)?;
    let prefix = format!(".{}.settings-import-", name.to_string_lossy());
    let leftovers = interrupted(parent, &prefix)?;
    // A sibling stays on the destination volume, so the final rename publishes every copy at once.
    let staging = parent.join(format!("{prefix}{}.partial", Uuid::new_v4()));
    let folder = fs::DirBuilder::new();
    // Private from the start: other accounts can neither read the copies nor plant links
    // among them. Windows folders inherit the parent's access list instead.
    #[cfg(unix)]
    let folder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut folder = folder;
        folder.mode(0o700);
        folder
    };
    folder
        .create(&staging)
        .map_err(|e| format!("{}: {e}", staging.display()))?;
    let mut created = Vec::new();
    let staged = stage(entries, &staging, &mut created)
        .and_then(|()| sync_dir(&staging))
        .and_then(|()| absent(&target))
        .and_then(|()| {
            // A concurrent creator may win after the last existence check.
            #[cfg(target_os = "linux")]
            let publish = rustix::fs::renameat_with(
                rustix::fs::CWD,
                &staging,
                rustix::fs::CWD,
                &target,
                rustix::fs::RenameFlags::NOREPLACE,
            );
            #[cfg(not(target_os = "linux"))]
            let publish = fs::rename(&staging, &target);
            publish.map_err(|e| format!("Cannot publish {}: {e}", target.display()))
        });
    if let Err(e) = staged {
        return Err(match rollback(&staging, &created) {
            Ok(()) => format!("{e}. Removed the staged copies. Nothing was published."),
            Err(r) => format!(
                "{e}. Rollback incomplete, inspect {}: {r}",
                staging.display()
            ),
        });
    }
    sync_dir(parent).map_err(|e| {
        format!(
            "Published {} but could not flush its folder entry: {e}",
            target.display()
        )
    })?;
    verify_published(&target, entries).map_err(|e| {
        format!(
            "Published {} but its cold read failed: {e}. Nothing was removed; inspect it before use.",
            target.display()
        )
    })?;
    Ok(leftovers)
}

fn interrupted(parent: &Path, prefix: &str) -> Result<Vec<PathBuf>, String> {
    // Windows and default macOS volumes treat Out and out as one destination, so an
    // earlier run under either spelling left copies for this one.
    let prefix = prefix.to_lowercase();
    let mut found = Vec::new();
    for item in fs::read_dir(parent).map_err(|e| format!("{}: {e}", parent.display()))? {
        let item = item.map_err(|e| format!("{}: {e}", parent.display()))?;
        let name = item.file_name();
        let name = name.to_string_lossy().to_lowercase();
        if name.starts_with(&prefix) && name.ends_with(".partial") {
            found.push(item.path());
        }
    }
    found.sort();
    Ok(found)
}

fn stage(entries: &[Entry], staging: &Path, created: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in entries {
        let source = entry.path.display();
        let (bytes, len, sha256) =
            read_regular(&entry.path).map_err(|e| format!("{source}: {e}"))?;
        if len != entry.len || sha256 != entry.sha256 {
            return Err(format!("{source} changed after it was checked"));
        }
        let copy = staging.join(copy_name(&sha256));
        if created.contains(&copy) {
            // Same hash as an earlier listed file: keep one copy, but only if the bytes agree.
            let (staged, _, _) =
                read_regular(&copy).map_err(|e| format!("{}: {e}", copy.display()))?;
            if staged != bytes {
                return Err(format!(
                    "{source} shares a SHA-256 with an earlier file but differs from it"
                ));
            }
            continue;
        }
        let mut options = File::options();
        // create_new never follows or replaces whatever already holds the name, links included.
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&copy)
            .map_err(|e| format!("{}: {e}", copy.display()))?;
        created.push(copy.clone());
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("{}: {e}", copy.display()))?;
        drop(file);
        // A new handle checks what the filesystem returns, though the OS cache may serve it.
        let (written, written_len, written_sha) =
            read_regular(&copy).map_err(|e| format!("{}: {e}", copy.display()))?;
        if written_len != len || written_sha != sha256 || written != bytes {
            return Err(format!("{} does not match {source}", copy.display()));
        }
        if validate(&written).as_ref().ok() != entry.verdict.as_ref().ok() {
            return Err(format!(
                "{} does not validate like {source}",
                copy.display()
            ));
        }
    }
    Ok(())
}

/// Reads the published folder back through its final name.
fn verify_published(target: &Path, entries: &[Entry]) -> Result<(), String> {
    let mut expected: Vec<String> = entries.iter().map(|e| copy_name(&e.sha256)).collect();
    expected.sort();
    expected.dedup();
    let mut found = Vec::new();
    for item in fs::read_dir(target).map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        found.push(item.file_name().to_string_lossy().into_owned());
    }
    found.sort();
    if found != expected {
        return Err("the folder does not hold exactly the staged copies".into());
    }
    for entry in entries {
        let copy = target.join(copy_name(&entry.sha256));
        let (bytes, len, sha256) =
            read_regular(&copy).map_err(|e| format!("{}: {e}", copy.display()))?;
        if len != entry.len
            || sha256 != entry.sha256
            || validate(&bytes).as_ref().ok() != entry.verdict.as_ref().ok()
        {
            return Err(format!(
                "{} does not match {}",
                copy.display(),
                entry.path.display()
            ));
        }
    }
    Ok(())
}

/// Removes only the files this run created, then the staging folder if nothing else
/// was put there.
fn rollback(staging: &Path, created: &[PathBuf]) -> Result<(), String> {
    let mut problems = Vec::new();
    for path in created.iter().rev() {
        if let Err(e) = fs::remove_file(path) {
            problems.push(format!("{}: {e}", path.display()));
        }
    }
    if let Err(e) = fs::remove_dir(staging) {
        problems.push(format!("{}: {e}", staging.display()));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> Result<(), String> {
    File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|e| format!("{}: {e}", dir.display()))
}

// std cannot open a folder handle on Windows.
#[cfg(not(unix))]
fn sync_dir(_: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A complete export as encodePortableSettings writes it.
    const FIXTURE: &str = r##"{
  "format": "crossdraw.portable-settings",
  "version": 1,
  "exportedAt": "2026-12-14T10:00:00.000Z",
  "source": {
    "platform": "android"
  },
  "shortcuts": {
    "overrides": {
      "tool.brush": "shift+b",
      "edit.undo": "ctrl+z",
      "view.zoomIn": "ctrl+ ",
      "tool.eyedropper": "ñ"
    }
  },
  "brushPresets": [
    {
      "id": "3f0c2a8e-9b1d-4c7a-8e2f-5d6b7a8c9d0e",
      "name": "Soft Ink",
      "category": "custom",
      "settings": {
        "size": 12.5,
        "hardness": 0.8,
        "opacity": 1,
        "flow": 0.35,
        "spacing": 0.1,
        "color": "#1a2B3c",
        "speedCurve": "ease",
        "count": 3,
        "textureEnabled": true,
        "texturePattern": "canvas",
        "textureScale": 100
      },
      "dynamics": {
        "mapping": {
          "sizeMin": 10,
          "sizeMax": 100,
          "opacityMin": 0,
          "opacityMax": 100,
          "flowMin": 20,
          "flowMax": 100,
          "hardnessMin": 50,
          "hardnessMax": 100,
          "tiltBoost": 0,
          "enabled": true,
          "calibration": "linear"
        },
        "smoothing": 30
      }
    },
    {
      "id": "legacy:pencil.2",
      "name": "Bleistift — weich",
      "category": "artistic",
      "settings": {
        "size": 3,
        "hardness": 1,
        "opacity": 0.9,
        "flow": 1,
        "spacing": 0.05,
        "color": "#000"
      }
    }
  ],
  "report": {
    "issues": [
      {
        "source": "brushPresets",
        "path": "brushPresets[2].settings.size",
        "reason": "invalid_value"
      }
    ],
    "omittedIssues": 0
  }
}
"##;

    const EMPTY: &str = r#"{
  "format": "crossdraw.portable-settings",
  "version": 1,
  "exportedAt": "2026-12-14T10:00:00.000Z",
  "source": {
    "platform": "web"
  },
  "shortcuts": {
    "overrides": {}
  },
  "brushPresets": [],
  "report": {
    "issues": [],
    "omittedIssues": 0
  }
}
"#;

    fn fixture_with(from: &str, to: &str) -> String {
        assert!(FIXTURE.contains(from), "fixture lacks {from:?}");
        FIXTURE.replacen(from, to, 1)
    }

    fn refused(text: &str, needle: &str) -> String {
        let err = validate(text.as_bytes()).unwrap_err();
        assert!(err.contains(needle), "expected {needle:?} in {err:?}");
        err
    }

    fn scratch() -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("import-settings-tests")
            .join(Uuid::new_v4().to_string());
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn listing(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[test]
    fn fixture_is_eligible_and_canonical() {
        let summary = validate(FIXTURE.as_bytes()).unwrap();
        assert_eq!(
            summary,
            Summary {
                platform: "android".into(),
                exported_at: "2026-12-14T10:00:00.000Z".into(),
                overrides: 4,
                presets: 2,
                dynamics: 1,
                issues: 1,
                omitted: 0,
            }
        );
        assert_eq!(canonical(&parse(FIXTURE).unwrap()), FIXTURE);

        // Shortcuts alone are enough.
        let shortcuts_only = EMPTY.replacen(
            "\"overrides\": {}",
            "\"overrides\": {\n      \"file.save\": \"meta+s\"\n    }",
            1,
        );
        let summary = validate(shortcuts_only.as_bytes()).unwrap();
        assert_eq!((summary.overrides, summary.presets), (1, 0));
    }

    #[test]
    fn numbers_and_strings_are_written_like_json_stringify() {
        for (value, js) in [
            (1.0, "1"),
            (0.5, "0.5"),
            (12.5, "12.5"),
            (100.0, "100"),
            (0.1 + 0.2, "0.30000000000000004"),
            (123456789.125, "123456789.125"),
            (1e20, "100000000000000000000"),
            (1e21, "1e+21"),
            (1.5e21, "1.5e+21"),
            (1e-6, "0.000001"),
            (1e-7, "1e-7"),
            (1.25e-7, "1.25e-7"),
            (-2.5, "-2.5"),
            (-0.0, "0"),
        ] {
            assert_eq!(js_number(value), js, "{value:e}");
        }
        let mut out = String::new();
        write_string("a\"b\\c\n\u{1}\u{7f}é\u{2028}", &mut out);
        assert_eq!(out, "\"a\\\"b\\\\c\\n\\u0001\u{7f}é\u{2028}\"");
    }

    #[test]
    fn refuses_byte_layout_the_exporter_never_writes() {
        refused(&FIXTURE.replace('\n', "\r\n"), "CR line endings");
        refused(FIXTURE.trim_end(), "newline");
        refused(&format!("\u{feff}{FIXTURE}"), "byte order mark");
        refused(
            &fixture_with("\n  \"version\"", "\n    \"version\""),
            "line 3",
        );
        refused(&fixture_with("\"version\": 1", "\"version\":1"), "laid out");
        refused(&fixture_with("\"size\": 3,", "\"size\": 3.0,"), "laid out");
        refused(
            &fixture_with("\"opacity\": 1,", "\"opacity\": 1e0,"),
            "laid out",
        );
        // Escapes decode correctly but JSON.stringify would not have written them.
        refused(
            &fixture_with("\"Soft Ink\"", r#""Soft\u0020Ink""#),
            "laid out",
        );
        refused(
            &fixture_with("\"Soft Ink\"", r#""Soft \ud83c\udfa8""#),
            "laid out",
        );
        refused(
            &fixture_with("\"omittedIssues\": 0", "\"omittedIssues\": 0,"),
            "not valid JSON",
        );
        refused(
            &fixture_with("\"Soft Ink\"", r#""Soft\ud800Ink""#),
            "unpaired surrogate",
        );
        refused(&format!("{}\n", "[".repeat(100_000)), "nested too deeply");
        assert!(validate(&[b'{', 0xff, b'}', b'\n'])
            .unwrap_err()
            .contains("UTF-8"));
        assert!(validate(&vec![b' '; MAX_FILE + 1])
            .unwrap_err()
            .contains("larger"));
    }

    #[test]
    fn refuses_structure_outside_the_contract() {
        refused(
            &fixture_with("\"version\": 1,", "\"version\": 2,"),
            "version must be 1",
        );
        refused(
            &fixture_with("\"version\": 1,", "\"version\": \"1\","),
            "version must be a number",
        );
        refused(
            &fixture_with("\"crossdraw.portable-settings\"", "\"crossdraw.settings\""),
            "format is not",
        );
        refused(
            &fixture_with("  \"report\": {", "  \"extra\": true,\n  \"report\": {"),
            "unknown top-level field extra",
        );
        refused(
            &fixture_with(
                "\"format\": \"crossdraw.portable-settings\",\n  \"version\": 1,",
                "\"version\": 1,\n  \"format\": \"crossdraw.portable-settings\",",
            ),
            "order",
        );
        refused(
            &fixture_with(
                "\"edit.undo\": \"ctrl+z\",",
                "\"edit.undo\": \"ctrl+z\",\n      \"edit.undo\": \"ctrl+y\",",
            ),
            "duplicate key edit.undo",
        );
        refused(
            &fixture_with("\"tool.brush\"", "\"tool.teleport\""),
            "not a known action",
        );
        refused(
            &fixture_with("\"shift+b\"", "\"shift+shift+b\""),
            "key combination",
        );
        refused(&fixture_with("\"android\"", "\"linux\""), "source.platform");
        refused(
            &fixture_with("2026-12-14T10:00:00.000Z", "2026-02-30T10:00:00.000Z"),
            "exportedAt",
        );
        refused(
            &fixture_with("2026-12-14T10:00:00.000Z", "2026-12-14T10:00:00Z"),
            "exportedAt",
        );
        refused(EMPTY, "no shortcut overrides and no brush presets");
    }

    #[test]
    fn refuses_presets_outside_the_contract() {
        refused(
            &fixture_with("\"size\": 12.5,", "\"size\": 0,"),
            "brushPresets[0].settings.size",
        );
        refused(
            &fixture_with("\"size\": 3,", "\"size\": \"3\","),
            "brushPresets[1].settings.size must be a number",
        );
        refused(
            &fixture_with("\"count\": 3,", "\"count\": 2.5,"),
            "settings.count must be a whole number",
        );
        refused(
            &fixture_with("\"count\": 3,", "\"count\": 17,"),
            "settings.count",
        );
        refused(
            &fixture_with(
                "\"textureScale\": 100",
                "\"textureScale\": 100,\n        \"blur\": 2",
            ),
            "unknown field blur",
        );
        refused(
            &fixture_with(
                "\"spacing\": 0.05,\n        \"color\": \"#000\"",
                "\"spacing\": 0.05",
            ),
            "brushPresets[1].settings.color is missing",
        );
        refused(&fixture_with("\"#1a2B3c\"", "\"#1a2B3\""), "colour");
        refused(
            &fixture_with("\"textureEnabled\": true", "\"textureEnabled\": 1"),
            "true or false",
        );
        refused(
            &fixture_with(
                "\"legacy:pencil.2\"",
                "\"3f0c2a8e-9b1d-4c7a-8e2f-5d6b7a8c9d0e\"",
            ),
            "repeats",
        );
        refused(
            &fixture_with("\"legacy:pencil.2\"", "\"-pencil\""),
            "brushPresets[1].id",
        );
        refused(
            &fixture_with("\"Soft Ink\"", r#""Soft\u0007Ink""#),
            "brushPresets[0].name",
        );
        refused(
            &fixture_with("\"Soft Ink\"", "\"\""),
            "brushPresets[0].name",
        );
        refused(
            &fixture_with("\"artistic\"", "\"Artistic\""),
            "brushPresets[1].category",
        );
        refused(
            &fixture_with("          \"tiltBoost\": 0,\n", ""),
            "brushPresets[0].dynamics.mapping.tiltBoost is missing",
        );
        refused(
            &fixture_with("\"smoothing\": 30", "\"smoothing\": 91"),
            "dynamics.smoothing",
        );
        refused(
            &fixture_with("\"linear\"", "\"medium\""),
            "mapping.calibration",
        );
        refused(
            &fixture_with(
                "\"smoothing\": 30",
                "\"smoothing\": 30,\n        \"curve\": 1",
            ),
            "dynamics has unknown field curve",
        );
    }

    #[test]
    fn refuses_reports_outside_the_contract() {
        refused(
            &fixture_with("\"omittedIssues\": 0", "\"omittedIssues\": 3"),
            "omittedIssues",
        );
        refused(
            &fixture_with("\"omittedIssues\": 0", "\"omittedIssues\": -1"),
            "omittedIssues",
        );
        refused(
            &fixture_with("\"invalid_value\"", "\"broken\""),
            "issues[0].reason",
        );
        refused(
            &fixture_with("\"invalid_value\"", "\"unknown_action\""),
            "cannot come from",
        );
        refused(
            &fixture_with("brushPresets[2].settings.size", "shortcuts.x"),
            "issue path",
        );
        refused(
            &fixture_with("brushPresets[2].settings.size", "brushPresets[2]/size"),
            "issue path",
        );

        for (source, path) in [
            ("shortcuts", "shortcuts"),
            ("shortcuts", "shortcuts.tool.brush"),
            ("shortcuts", "shortcuts[key]"),
            ("brushPresets", "brushPresets[3].settings.size"),
            ("brushPresets", "brushPresets[3].settings[key]"),
            ("dynamics", "brushPresets[3].dynamics.mapping.tiltBoost"),
        ] {
            assert!(issue_path_fits(source, path), "{path}");
        }
        for (source, path) in [
            ("dynamics", "brushPresets"),
            ("shortcuts", "brushPresets[0]"),
            ("shortcuts", "shortcutsX"),
            ("brushPresets", "brushPresets[01]"),
            ("brushPresets", "brushPresets[x]"),
            ("brushPresets", "brushPresets[3"),
            ("brushPresets", "brushPresets[3]x"),
            ("brushPresets", "brushPresets[3]."),
            ("brushPresets", "brushPresets[3].na me"),
        ] {
            assert!(!issue_path_fits(source, path), "{path}");
        }
    }

    #[test]
    fn combos_follow_the_section_4_rule() {
        for combo in [
            "v",
            "shift+s",
            "ctrl+shift+]",
            "ctrl+'",
            "arrowleft",
            "ñ",
            "ctrl+ ",
            "Ctrl+Shift+Z",
            "meta+alt+ctrl+shift+f12",
            "ctrl+/",
        ] {
            assert!(is_combo(combo), "{combo:?}");
        }
        let long_key = "x".repeat(25);
        for combo in [
            "",
            "+",
            "ctrl+",
            "ctrl++",
            "ctrl+shift",
            "meta",
            "ctrl+ctrl+z",
            "Ctrl+ctrl+z",
            "hyper+z",
            "ctrl+a b",
            "a\u{7}",
            "\t",
            "ctrl+  ",
            "ctrl+\u{a0}",
            "\u{feff}",
            long_key.as_str(),
        ] {
            assert!(!is_combo(combo), "{combo:?}");
        }
    }

    #[test]
    fn refuses_credentials_and_paths_without_echoing_them() {
        let name = |json: &str| fixture_with("\"Soft Ink\"", json);
        for json in [
            r#""/home/ada/brushes/ink.png""#,
            r#""C:\\Users\\ada\\ink.abr""#,
            r#""D:/brushes""#,
            r#""file:///sdcard/ink""#,
            r#""content://media/external/1""#,
            r#""~/brushes""#,
        ] {
            refused(&name(json), "file path");
        }
        for (json, secret) in [
            (r#""Ink password=hunter2""#, "hunter2"),
            (r#""Bearer abcdef0123""#, "abcdef0123"),
            (r#""ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8""#, "a1B2c3D4"),
            (
                r#""Ink 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08""#,
                "9f86d081",
            ),
        ] {
            let err = refused(&name(json), "credential");
            assert!(!err.contains(secret), "{err}");
        }
        refused(
            &fixture_with(
                "\"legacy:pencil.2\"",
                "\"eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJhZGEifQ.c2lnbmF0dXJlLXRlc3Q\"",
            ),
            "brushPresets[1].id looks like a credential",
        );
        refused(
            &fixture_with("\"shift+b\"", "\"ctrl+ghp_a1B2c3D4e5F6g7H8i9\""),
            "shortcuts.overrides.tool.brush looks like a credential",
        );
        // Ordinary names with a slash or digits stay eligible.
        for label in ["Wet/Dry 2B", "Asia-Calligraphy-Brush", "Password pencil"] {
            assert!(validate(name(&format!("\"{label}\"")).as_bytes()).is_ok());
        }
        assert!(validate(name("\"   \"").as_bytes()).is_err());
        assert!(validate(
            fixture_with(
                "\"legacy:pencil.2\"",
                "\"a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6\""
            )
            .as_bytes()
        )
        .is_ok());
    }

    #[test]
    fn dry_run_reports_length_hash_and_eligibility() {
        let root = scratch();
        let good = root.join("good.json");
        let junk = root.join("junk.json");
        write(&good, FIXTURE.as_bytes());
        write(&junk, b"abc");

        let entry = inventory(&good).unwrap();
        assert_eq!(entry.len, FIXTURE.len() as u64);
        assert_eq!(entry.sha256, hex(FIXTURE.as_bytes()));
        assert_eq!(entry.verdict.as_ref().unwrap().presets, 2);

        let entry = inventory(&junk).unwrap();
        // FIPS 180-2 test vector for "abc".
        assert_eq!(
            entry.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(entry.verdict.is_err());

        assert!(!run(None, &[good.clone(), junk.clone()]));
        assert!(run(None, &[good.clone()]));
        assert_eq!(listing(&root), ["good.json", "junk.json"]);
        assert_eq!(fs::read(&good).unwrap(), FIXTURE.as_bytes());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn copy_publishes_private_hash_addressed_copies_and_leaves_originals() {
        let root = scratch();
        // Same file name in two folders, plus the first export listed again under another name.
        let a = root.join("in/settings.json");
        let b = root.join("in/other/settings.json");
        let again = root.join("in/settings copy.json");
        let a_bytes = FIXTURE.as_bytes().to_vec();
        let b_bytes = fixture_with("\"android\"", "\"electron\"").into_bytes();
        write(&a, &a_bytes);
        write(&b, &b_bytes);
        write(&again, &a_bytes);
        let sources = [a.clone(), b.clone(), again.clone()];
        let before: Vec<_> = sources
            .iter()
            .map(|p| {
                (
                    fs::read(p).unwrap(),
                    fs::metadata(p).unwrap().modified().unwrap(),
                )
            })
            .collect();
        let dest = root.join("out");

        assert!(run(Some(&dest), &sources));
        let mut expected = vec![copy_name(&hex(&a_bytes)), copy_name(&hex(&b_bytes))];
        expected.sort();
        assert_eq!(listing(&dest), expected);
        assert_eq!(
            fs::read(dest.join(copy_name(&hex(&a_bytes)))).unwrap(),
            a_bytes
        );
        assert_eq!(
            fs::read(dest.join(copy_name(&hex(&b_bytes)))).unwrap(),
            b_bytes
        );
        for (source, (bytes, modified)) in sources.iter().zip(before) {
            assert_eq!(fs::read(source).unwrap(), bytes);
            assert_eq!(fs::metadata(source).unwrap().modified().unwrap(), modified);
        }
        assert_eq!(listing(&root), ["in", "out"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dest), 0o700);
            for name in &expected {
                assert_eq!(mode(&dest.join(name)), 0o600);
            }
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn refuses_ineligible_input_and_existing_destination_without_writing() {
        let root = scratch();
        let good = root.join("good.json");
        let bad = root.join("bad.json");
        write(&good, FIXTURE.as_bytes());
        write(
            &bad,
            fixture_with("\"version\": 1,", "\"version\": 2,").as_bytes(),
        );

        assert!(!run(Some(&root.join("out")), &[good.clone(), bad]));
        assert_eq!(listing(&root), ["bad.json", "good.json"]);

        let taken = root.join("taken");
        fs::create_dir(&taken).unwrap();
        let err = import(&[inventory(&good).unwrap()], &taken).unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert!(listing(&taken).is_empty());
        assert_eq!(listing(&root), ["bad.json", "good.json", "taken"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn changed_source_rolls_back_and_a_retry_publishes_once() {
        let root = scratch();
        let a = root.join("in/a.json");
        let b = root.join("in/b.json");
        write(&a, FIXTURE.as_bytes());
        write(&b, fixture_with("\"android\"", "\"electron\"").as_bytes());
        let entries = [inventory(&a).unwrap(), inventory(&b).unwrap()];
        write(&b, fixture_with("\"android\"", "\"ios\"").as_bytes());

        let err = import(&entries, &root.join("out")).unwrap_err();
        assert!(err.contains("changed after it was checked"), "{err}");
        assert!(err.contains("Nothing was published"), "{err}");
        assert_eq!(listing(&root), ["in"]);

        // Nothing was published, so a retry with fresh checks may use the same destination.
        let entries = [inventory(&a).unwrap(), inventory(&b).unwrap()];
        assert!(import(&entries, &root.join("out")).unwrap().is_empty());
        assert_eq!(listing(&root.join("out")).len(), 2);

        // Running the same import again must not clobber what it published.
        let err = import(&entries, &root.join("out")).unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(listing(&root), ["in", "out"]);
        assert_eq!(fs::read(&a).unwrap(), FIXTURE.as_bytes());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn interrupted_imports_are_reported_and_untouched() {
        let root = scratch();
        let a = root.join("in/a.json");
        write(&a, FIXTURE.as_bytes());
        let earlier = root.join(".out.settings-import-earlier.partial");
        write(&earlier.join("x.json"), b"partial");
        let other_case = root.join(".OUT.settings-import-older.partial");
        write(&other_case.join("x.json"), b"older");
        let unrelated = root.join(".other.settings-import-x.partial");
        write(&unrelated.join("x.json"), b"other");

        let leftovers = import(&[inventory(&a).unwrap()], &root.join("out")).unwrap();
        assert_eq!(leftovers, [other_case.clone(), earlier.clone()]);
        assert_eq!(fs::read(earlier.join("x.json")).unwrap(), b"partial");
        assert_eq!(fs::read(other_case.join("x.json")).unwrap(), b"older");
        assert_eq!(fs::read(unrelated.join("x.json")).unwrap(), b"other");
        assert_eq!(
            listing(&root.join("out")),
            [copy_name(&hex(FIXTURE.as_bytes()))]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn staging_never_clobbers_and_rollback_keeps_foreign_files() {
        let root = scratch();
        let a = root.join("a.json");
        write(&a, FIXTURE.as_bytes());
        let entry = inventory(&a).unwrap();
        let staging = root.join("staging");
        let squatter = staging.join(copy_name(&entry.sha256));
        write(&squatter, b"foreign");

        let mut created = Vec::new();
        assert!(stage(&[entry], &staging, &mut created).is_err());
        assert!(created.is_empty());
        assert_eq!(fs::read(&squatter).unwrap(), b"foreign");
        assert!(rollback(&staging, &created).is_err());
        assert_eq!(listing(&staging), [copy_name(&hex(FIXTURE.as_bytes()))]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_follow_symlinks() {
        use std::os::unix::fs::symlink;
        let root = scratch();
        let a = root.join("a.json");
        write(&a, FIXTURE.as_bytes());

        let link = root.join("link.json");
        symlink(&a, &link).unwrap();
        assert!(inventory(&link).unwrap_err().contains("Symlinks"));

        let dangling = root.join("out");
        symlink(root.join("missing"), &dangling).unwrap();
        let err = import(&[inventory(&a).unwrap()], &dangling).unwrap_err();
        assert!(err.contains("already exists"), "{err}");

        let real = root.join("real");
        fs::create_dir(&real).unwrap();
        let via = root.join("via");
        symlink(&real, &via).unwrap();
        let err = import(&[inventory(&a).unwrap()], &via.join("out")).unwrap_err();
        assert!(err.contains("symlink"), "{err}");
        assert!(listing(&real).is_empty());

        // A link planted under a copy's name is neither followed nor replaced.
        let entry = inventory(&a).unwrap();
        let staging = root.join("staging");
        fs::create_dir(&staging).unwrap();
        let target = root.join("elsewhere.json");
        symlink(&target, staging.join(copy_name(&entry.sha256))).unwrap();
        let mut created = Vec::new();
        assert!(stage(&[entry], &staging, &mut created).is_err());
        assert!(!target.exists());

        assert_eq!(
            listing(&root),
            ["a.json", "link.json", "out", "real", "staging", "via"]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn oversized_file_is_hashed_whole_but_never_eligible() {
        let root = scratch();
        let big = root.join("big.json");
        let bytes = vec![b' '; MAX_FILE + 200_000];
        write(&big, &bytes);

        let (kept, read, sha256) = read_regular(&big).unwrap();
        assert_eq!(read, bytes.len() as u64);
        assert_eq!(sha256, hex(&bytes));
        assert!(kept.len() <= MAX_FILE + 64 * 1024, "{}", kept.len());

        let entry = inventory(&big).unwrap();
        assert!(entry.verdict.unwrap_err().contains("larger"));
        assert!(!run(Some(&root.join("out")), &[big.clone()]));
        assert_eq!(listing(&root), ["big.json"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn accepts_only_named_json_files() {
        let args = |list: &[&str]| parse_args(list.iter().map(|s| OsString::from(*s)));
        assert!(args(&[]).is_err());
        assert!(args(&["notes.txt"]).is_err());
        assert!(args(&["--copy"]).is_err());
        for invalid in ["--copy", "--", ""] {
            assert!(args(&["--copy", invalid, "settings.json"]).is_err());
        }
        assert!(args(&["--copy", "./--copy", "settings.json"]).is_ok());
        assert!(args(&["--copy", "a", "--copy", "b", "x.json"]).is_err());
        assert!(args(&["--yes", "x.json"]).is_err());
        let (dest, files) = args(&["--copy", "out", "--", "-a.JSON"]).unwrap();
        assert_eq!(dest, Some(PathBuf::from("out")));
        assert_eq!(files, [PathBuf::from("-a.JSON")]);
        let (dest, _) = args(&["x.json"]).unwrap();
        assert_eq!(dest, None);

        let root = scratch();
        let folder = root.join("folder.json");
        fs::create_dir(&folder).unwrap();
        assert!(inventory(&folder)
            .unwrap_err()
            .contains("not a regular file"));
        fs::remove_dir_all(&root).unwrap();
    }
}
