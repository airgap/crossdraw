//! CROW-284: inventory named .crow projects and optionally import verified copies.
//!
//! Dry run (default): import_copies FILE.crow...
//! Import:            import_copies --copy NEW_FOLDER FILE.crow...
//!
//! Originals are only opened for reading. Copies are staged in a hidden sibling of
//! NEW_FOLDER and appear together through a single folder rename.
//!
//! Default imports must open as drawings or page sets. --layer-copy qualifies
//! static layer edits only. It makes no claim about rendering a whole project.

use crossdraw_engine::{linked_assets, Drawing, LayerVisibility, Pages};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use uuid::Uuid;

const USAGE: &str =
    "Usage: import_copies [--layer-copy] [--asset FILE]... [--copy NEW_FOLDER] [--] FILE.crow...";
// Drawing::decode refuses larger files, so buffering more would only cost memory.
const READ_LIMIT: u64 = 16 * 1024 * 1024;

fn main() -> ExitCode {
    let Plan {
        mode,
        dest,
        files,
        assets,
    } = match parse_args(std::env::args_os().skip(1)) {
        Ok(parsed) => parsed,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if run(&assets, mode, dest.as_deref(), &files) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Drawing,
    LayerCopy,
    Asset,
}

struct Plan {
    mode: Mode,
    dest: Option<PathBuf>,
    files: Vec<PathBuf>,
    assets: Vec<PathBuf>,
}

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Plan, String> {
    let mut mode = Mode::Drawing;
    let mut dest = None;
    let mut files = Vec::new();
    let mut assets = Vec::new();
    let mut options = true;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if options && arg == "--" {
            options = false;
        } else if options && arg == "--layer-copy" {
            if mode == Mode::LayerCopy {
                return Err("Give --layer-copy only once".into());
            }
            mode = Mode::LayerCopy;
        } else if options && arg == "--asset" {
            let file = args.next().ok_or("--asset needs a file path")?;
            if file.is_empty() || file.to_string_lossy().starts_with('-') {
                return Err("Give --asset a path. Prefix a leading dash with ./".into());
            }
            assets.push(PathBuf::from(file));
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
                .is_some_and(|e| e.eq_ignore_ascii_case("crow"))
            {
                return Err(format!(
                    "Only .crow files can be listed: {}",
                    path.display()
                ));
            }
            files.push(path);
        }
    }
    if files.is_empty() {
        return Err("Name at least one .crow file".into());
    }
    if !assets.is_empty() && mode != Mode::LayerCopy {
        return Err("Use --layer-copy with --asset".into());
    }
    Ok(Plan {
        mode,
        dest,
        files,
        assets,
    })
}

fn run(assets: &[PathBuf], mode: Mode, dest: Option<&Path>, files: &[PathBuf]) -> bool {
    println!("sha256\tbytes\tstatus\tpath");
    let mut entries = Vec::new();
    let mut ready = true;
    for (kind, path) in files
        .iter()
        .map(|p| (mode, p))
        .chain(assets.iter().map(|p| (Mode::Asset, p)))
    {
        match inventory(kind, path) {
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
        if let Err(e) = check_batch(&entries) {
            eprintln!("{e}");
            ready = false;
        }
        eprintln!("Dry run. Nothing was copied.");
        return ready;
    };
    if entries.len() != files.len() + assets.len() {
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
            println!(
                "Published {} verified copies in {}",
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

#[derive(Debug)]
struct Layers {
    /// None for a single-board project.
    pages: Option<usize>,
    count: usize,
    raster: Option<usize>,
}

enum Opened {
    Single(Box<Drawing>),
    Pages(Pages),
    LayerCopy(LayerVisibility),
}

impl Opened {
    fn open(mode: Mode, bytes: &[u8]) -> Result<Self, String> {
        if mode == Mode::LayerCopy {
            let mut doc = LayerVisibility::open(bytes)?;
            let layers = doc.layers();
            let target = layers.first().ok_or("No editable static layers")?;
            doc.set_visible(&target.board_id, &target.path, !target.visible)?;
            let changed = LayerVisibility::open(&doc.save()?)?;
            if changed.visible(&target.board_id, &target.path)? == target.visible
                || !doc.undo()
                || doc.save()? != bytes
            {
                return Err("Layer edit failed save, reopen or exact undo".into());
            }
            return Ok(Self::LayerCopy(doc));
        }
        match Drawing::decode(bytes) {
            Ok(drawing) => Ok(Self::Single(Box::new(drawing))),
            Err(single) => Pages::open(bytes).map(Self::Pages).map_err(|pages| {
                if pages == single {
                    single
                } else {
                    format!("{single}. As a page set: {pages}")
                }
            }),
        }
    }

    /// Writes a native save and reopens it with the same reader.
    fn resave(&self) -> Result<Self, String> {
        match self {
            Self::Single(d) => Drawing::decode(&d.encode()?)
                .map(Box::new)
                .map(Self::Single),
            Self::LayerCopy(doc) => Self::open(Mode::LayerCopy, &doc.save()?),
            Self::Pages(p) => Pages::open(&p.encode()?).map(Self::Pages),
        }
    }

    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Single(a), Self::Single(b)) => a.matches_project(b),
            (Self::LayerCopy(a), Self::LayerCopy(b)) => a.layers() == b.layers(),
            (Self::Pages(a), Self::Pages(b)) => a.matches_project(b),
            _ => false,
        }
    }

    fn layers(&self) -> Layers {
        let drawings: Vec<&Drawing> = match self {
            Self::Single(d) => vec![d],
            Self::LayerCopy(doc) => {
                return Layers {
                    pages: None,
                    count: doc.layers().len(),
                    raster: None,
                }
            }
            Self::Pages(p) => (0..p.names().len())
                .map(|i| p.page(i).expect("Every board name has a page"))
                .collect(),
        };
        let raster = |d: &Drawing| {
            (0..d.layer_count()).filter(|&i| d.is_raster(i)).count() * d.pixels().len()
        };
        Layers {
            pages: matches!(self, Self::Pages(_)).then_some(drawings.len()),
            count: drawings.iter().map(|d| d.layer_count()).sum(),
            raster: Some(drawings.iter().map(|&d| raster(d)).sum()),
        }
    }
}

/// Import publishes the original bytes, but eligibility also requires a safe native save.
fn verify(mode: Mode, bytes: &[u8]) -> Result<(Opened, Layers), String> {
    let opened = Opened::open(mode, bytes)?;
    if !opened.resave()?.matches(&opened) {
        return Err("Reopening a native save would change the imported project".into());
    }
    let layers = opened.layers();
    Ok((opened, layers))
}

#[derive(Debug)]
struct Entry {
    mode: Mode,
    path: PathBuf,
    name: OsString,
    len: u64,
    sha256: String,
    verdict: Result<Option<Layers>, String>,
    links: BTreeSet<(String, String)>,
}

impl Entry {
    fn describe(&self) -> String {
        let verdict = match &self.verdict {
            Ok(Some(Layers {
                count,
                raster: None,
                ..
            })) => format!(
                "eligible for layer copy only: {count} editable static layers, rendering unverified"
            ),
            Ok(Some(Layers {
                pages,
                count,
                raster: Some(raster),
            })) => format!(
                "eligible: {}{} layers, {} raster bytes",
                pages.map_or(String::new(), |n| format!("{n} pages, ")),
                count,
                raster
            ),
            Ok(None) => "external source, no access grant transferred".to_owned(),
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

fn inventory(mode: Mode, path: &Path) -> Result<Entry, String> {
    let name = path.file_name().ok_or("has no file name")?.to_owned();
    let (bytes, len, sha256) = read_regular(path)?;
    let mut links = BTreeSet::new();
    let verdict = if mode == Mode::Asset {
        if len == 0 || len > READ_LIMIT {
            Err("Expected a nonempty source file up to 16 MiB".to_owned())
        } else {
            Ok(None)
        }
    } else {
        verify(mode, &bytes).and_then(|(_, layers)| {
            if mode == Mode::LayerCopy {
                links = linked_assets(&bytes)?;
            }
            Ok(Some(layers))
        })
    };
    Ok(Entry {
        mode,
        path: path.to_owned(),
        name,
        len,
        sha256,
        verdict,
        links,
    })
}

fn check_batch(entries: &[Entry]) -> Result<(), String> {
    let mut names = HashSet::new();
    for entry in entries {
        if let Err(e) = &entry.verdict {
            return Err(format!(
                "Nothing was copied. {} is not eligible: {e}",
                entry.path.display()
            ));
        }
        // Windows and default macOS volumes compare names without case.
        if !names.insert(entry.name.to_string_lossy().to_lowercase()) {
            return Err(format!(
                "Nothing was copied. More than one listed file is named {}",
                entry.name.to_string_lossy()
            ));
        }
    }
    let expected: BTreeSet<_> = entries
        .iter()
        .flat_map(|e| e.links.iter().cloned())
        .collect();
    let mut supplied = BTreeSet::new();
    for entry in entries.iter().filter(|e| e.mode == Mode::Asset) {
        let name = entry
            .name
            .to_str()
            .ok_or("Linked assets need a UTF-8 file name")?;
        supplied.insert((name.to_owned(), entry.sha256.clone()));
    }
    if let Some((name, _)) = supplied.difference(&expected).next() {
        return Err(format!("No matching linked name and SHA-256 for {name:?}"));
    }
    if !expected.is_subset(&supplied) {
        let missing = expected
            .difference(&supplied)
            .map(|(n, d)| format!("{n:?} ({d})"))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!("Supply each linked file with --asset and reauthorize access in the new app. Missing {missing}"));
    }
    Ok(())
}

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

/// Volumes may fold case, so names can match more than one candidate
/// destination. Report each candidate and leave it untouched.
fn import(entries: &[Entry], dest: &Path) -> Result<Vec<PathBuf>, String> {
    check_batch(entries)?;
    let name = dest
        .file_name()
        .ok_or("Choose a new destination folder name")?;
    let parent = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let target = parent.join(name);
    if !fs::symlink_metadata(parent)
        .map_err(|e| format!("{}: {e}", parent.display()))?
        .is_dir()
    {
        return Err(format!("{} is not a folder", parent.display()));
    }
    absent(&target)?;
    let prefix = format!(".{}.crow-import-", name.to_string_lossy());
    let leftovers = interrupted(parent, &prefix)?;
    // A sibling stays on the destination volume, so the final rename publishes every copy at once.
    let staging = parent.join(format!("{prefix}{}.partial", Uuid::new_v4()));
    let folder = fs::DirBuilder::new();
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
    for entry in entries {
        let path = target.join(&entry.name);
        let copy = inventory(entry.mode, &path)
            .map_err(|e| format!("Published {} but readback failed: {e}", path.display()))?;
        if copy.sha256 != entry.sha256 || copy.len != entry.len || copy.verdict.is_err() {
            return Err(format!(
                "Published {} failed verification. Keep the original.",
                path.display()
            ));
        }
    }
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
            return Err(format!("{source} changed after it was inventoried"));
        }
        let original = if entry.mode == Mode::Asset {
            None
        } else {
            Some(
                verify(entry.mode, &bytes)
                    .map_err(|e| format!("{source}: {e}"))?
                    .0,
            )
        };
        let copy = staging.join(&entry.name);
        let mut options = File::options();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .write(true)
            .create_new(true)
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
        let Some(original) = original else { continue };
        let reopened =
            Opened::open(entry.mode, &written).map_err(|e| format!("{}: {e}", copy.display()))?;
        if !reopened.matches(&original) {
            return Err(format!(
                "{} reopens differently from {source}",
                copy.display()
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
    use crossdraw_engine::Blend;
    use serde::{Deserialize, Serialize};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;

    fn scratch() -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("import-copies-tests")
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

    // The raster layer makes the file span several read chunks.
    fn project(paint: bool) -> Vec<u8> {
        drawing(paint).encode().unwrap()
    }

    fn drawing(paint: bool) -> Drawing {
        let mut drawing = Drawing::new(256, 192).unwrap();
        drawing.begin(4., 4., 0.5);
        drawing.push(120., 90., 1.);
        assert!(drawing.end());
        if paint {
            let rgba = (0..256 * 192 * 4).map(|i| (i % 251) as u8).collect();
            let index = drawing.add_raster("Paint".into(), rgba).unwrap();
            drawing
                .set_layer_style(index, 0.5, Blend::Multiply)
                .unwrap();
        }
        drawing
    }

    // The payload as the web editor writes it, so tests can assemble page sets.
    #[derive(Serialize, Deserialize)]
    struct Raw {
        #[serde(
            rename = "rasterChunks",
            default,
            skip_serializing_if = "BTreeMap::is_empty"
        )]
        chunks: BTreeMap<String, Pixels>,
        #[serde(flatten)]
        doc: BTreeMap<String, Value>,
    }

    #[derive(Clone, Serialize, Deserialize)]
    struct Pixels {
        width: u32,
        height: u32,
        #[serde(with = "serde_bytes")]
        data: Vec<u8>,
    }

    fn file(raw: &Raw) -> Vec<u8> {
        let mut bytes = b"DESIGN\x03\0\0\0\0\0".to_vec();
        let payload = rmp_serde::to_vec_named(raw).unwrap();
        bytes.extend((payload.len() as u32).to_le_bytes());
        bytes.extend(payload);
        bytes
    }

    /// `doc`'s document holding each drawing's board, in order, under a name and offset.
    fn page_set(doc: &Drawing, boards: &[(&str, i32, &Drawing)]) -> Raw {
        let parse =
            |d: &Drawing| -> Raw { rmp_serde::from_slice(&d.encode().unwrap()[16..]).unwrap() };
        let mut out = parse(doc);
        out.chunks.clear();
        let mut list = Vec::new();
        for &(name, x, d) in boards {
            let mut f = parse(d);
            out.chunks.append(&mut f.chunks);
            let mut board = f.doc.remove("artboards").unwrap()[0].take();
            board["name"] = json!(name);
            board["x"] = json!(x);
            list.push(board);
        }
        out.doc.insert("artboards".into(), Value::Array(list));
        out
    }

    fn board(raw: &mut Raw, index: usize) -> &mut Value {
        &mut raw.doc.get_mut("artboards").unwrap()[index]
    }

    fn modified(path: &Path) -> std::time::SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    #[test]
    fn dry_run_reports_length_hash_and_eligibility() {
        let root = scratch();
        let good = root.join("good.crow");
        let junk = root.join("junk.crow");
        let bytes = project(true);
        write(&good, &bytes);
        write(&junk, b"abc");

        let entry = inventory(Mode::Drawing, &good).unwrap();
        assert_eq!(entry.len, bytes.len() as u64);
        let expected: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(entry.sha256, expected);
        let layers = entry.verdict.as_ref().unwrap().as_ref().unwrap();
        assert_eq!((layers.count, layers.raster.unwrap()), (2, 256 * 192 * 4));

        let entry = inventory(Mode::Drawing, &junk).unwrap();
        assert_eq!(entry.len, 3);
        // FIPS 180-2 test vector for "abc".
        assert_eq!(
            entry.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(entry.verdict.is_err());

        assert!(!run(
            &[],
            Mode::Drawing,
            None,
            &[good.clone(), junk.clone()]
        ));
        assert!(run(&[], Mode::Drawing, None, &[good.clone()]));
        assert_eq!(listing(&root), ["good.crow", "junk.crow"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn copy_publishes_verified_copies_and_leaves_originals() {
        let root = scratch();
        let sources = [root.join("in/a.crow"), root.join("in/b.crow")];
        write(&sources[0], &project(false));
        write(&sources[1], &project(true));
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

        assert!(run(&[], Mode::Drawing, Some(&dest), &sources));
        assert_eq!(listing(&dest), ["a.crow", "b.crow"]);
        for (source, (bytes, modified)) in sources.iter().zip(before) {
            assert_eq!(fs::read(source).unwrap(), bytes);
            assert_eq!(fs::metadata(source).unwrap().modified().unwrap(), modified);
            assert_eq!(
                fs::read(dest.join(source.file_name().unwrap())).unwrap(),
                bytes
            );
        }
        assert_eq!(listing(&root), ["in", "out"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn refuses_existing_destination_and_name_collisions() {
        let root = scratch();
        let a = root.join("x/One.crow");
        let b = root.join("y/one.crow");
        write(&a, &project(false));
        write(&b, &project(false));
        let taken = root.join("out");
        fs::create_dir(&taken).unwrap();

        let err = import(&[inventory(Mode::Drawing, &a).unwrap()], &taken).unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert!(listing(&taken).is_empty());

        let entries = [
            inventory(Mode::Drawing, &a).unwrap(),
            inventory(Mode::Drawing, &b).unwrap(),
        ];
        let err = import(&entries, &root.join("new")).unwrap_err();
        assert!(err.contains("named"), "{err}");
        assert_eq!(listing(&root), ["out", "x", "y"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn refuses_ineligible_file_without_creating_anything() {
        let root = scratch();
        let good = root.join("good.crow");
        let junk = root.join("junk.crow");
        write(&good, &project(false));
        write(&junk, b"DESIGN not really");

        assert!(!run(
            &[],
            Mode::Drawing,
            Some(&root.join("out")),
            &[good, junk]
        ));
        assert_eq!(listing(&root), ["good.crow", "junk.crow"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn changed_source_rolls_back_staged_copies() {
        let root = scratch();
        let a = root.join("in/a.crow");
        let b = root.join("in/b.crow");
        let a_bytes = project(false);
        write(&a, &a_bytes);
        write(&b, &project(false));
        let entries = [
            inventory(Mode::Drawing, &a).unwrap(),
            inventory(Mode::Drawing, &b).unwrap(),
        ];
        write(&b, &project(true));

        let err = import(&entries, &root.join("out")).unwrap_err();
        assert!(err.contains("changed after it was inventoried"), "{err}");
        assert!(err.contains("Nothing was published"), "{err}");
        assert_eq!(listing(&root), ["in"]);
        assert_eq!(fs::read(&a).unwrap(), a_bytes);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rollback_keeps_files_it_did_not_create() {
        let root = scratch();
        let staging = root.join("staging");
        let own = staging.join("own.crow");
        write(&own, b"own");
        write(&staging.join("foreign.crow"), b"foreign");

        assert!(rollback(&staging, &[own]).is_err());
        assert_eq!(listing(&staging), ["foreign.crow"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn interrupted_import_is_reported_and_untouched() {
        let root = scratch();
        let a = root.join("in/a.crow");
        write(&a, &project(false));
        let earlier = root.join(".out.crow-import-earlier.partial");
        write(&earlier.join("a.crow"), b"partial");
        let dest = root.join("out");

        let leftovers = import(&[inventory(Mode::Drawing, &a).unwrap()], &dest).unwrap();
        assert_eq!(leftovers, [earlier.clone()]);
        assert_eq!(fs::read(earlier.join("a.crow")).unwrap(), b"partial");
        assert_eq!(
            fs::read(dest.join("a.crow")).unwrap(),
            fs::read(&a).unwrap()
        );
        assert_eq!(
            listing(&root),
            [".out.crow-import-earlier.partial", "in", "out"]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn checks_private_modes_and_refuses_linked_parent() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let root = scratch();
        let input = root.join("source.crow");
        write(&input, &project(false));
        let link = root.join("parent");
        symlink(&root, &link).unwrap();
        let entry = inventory(Mode::Drawing, &input).unwrap();
        let entries = [entry];
        assert!(import(&entries, &link.join("out")).is_err());
        let out = root.join("out");
        assert!(!out.exists());
        import(&entries, &out).unwrap();
        assert_eq!(fs::metadata(&out).unwrap().permissions().mode() & 0o077, 0);
        assert_eq!(
            fs::metadata(out.join("source.crow"))
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinked_inputs_and_destinations() {
        use std::os::unix::fs::symlink;
        let root = scratch();
        let a = root.join("a.crow");
        write(&a, &project(false));
        let link = root.join("link.crow");
        symlink(&a, &link).unwrap();
        let dest = root.join("out");
        symlink(root.join("missing"), &dest).unwrap();

        assert!(inventory(Mode::Drawing, &link)
            .unwrap_err()
            .contains("Symlinks"));
        let err = import(&[inventory(Mode::Drawing, &a).unwrap()], &dest).unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(listing(&root), ["a.crow", "link.crow", "out"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn accepts_only_named_crow_files() {
        let args = |list: &[&str]| parse_args(list.iter().map(|s| OsString::from(*s)));
        assert!(args(&[]).is_err());
        assert!(args(&["notes.txt"]).is_err());
        assert!(args(&["--copy"]).is_err());
        for invalid in ["--layer-copy", "--copy", "--", ""] {
            assert!(args(&["--copy", invalid, "book.crow"]).is_err());
        }
        assert!(args(&["--copy", "./--layer-copy", "book.crow"]).is_ok());
        assert!(args(&["--copy", "a", "--copy", "b", "x.crow"]).is_err());
        assert!(args(&["--force", "x.crow"]).is_err());
        let Plan {
            mode, dest, files, ..
        } = args(&["--copy", "out", "--", "-a.CROW"]).unwrap();
        assert_eq!(mode, Mode::Drawing);
        assert_eq!(dest, Some(PathBuf::from("out")));
        assert_eq!(files, [PathBuf::from("-a.CROW")]);

        let root = scratch();
        let folder = root.join("folder.crow");
        fs::create_dir(&folder).unwrap();
        assert!(inventory(Mode::Drawing, &folder)
            .unwrap_err()
            .contains("not a regular file"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn legacy_drafts_are_published_byte_for_byte() {
        let root = scratch();
        let mut sources = Vec::new();
        for (version, paint) in [(1u8, false), (2, true)] {
            let mut bytes = project(paint);
            bytes[6] = version;
            let path = root.join(format!("drafts/v{version}.crow"));
            write(&path, &bytes);
            let entry = inventory(Mode::Drawing, &path).unwrap();
            assert!(entry.verdict.is_ok(), "{:?}", entry.verdict);
            sources.push((path, bytes));
        }
        let paths: Vec<_> = sources.iter().map(|(p, _)| p.clone()).collect();
        let dest = root.join("out");

        assert!(run(&[], Mode::Drawing, Some(&dest), &paths));
        assert_eq!(listing(&dest), ["v1.crow", "v2.crow"]);
        for (path, bytes) in &sources {
            // A re-encoded copy would silently upgrade the draft's header to v3.
            assert_eq!(
                fs::read(dest.join(path.file_name().unwrap())).unwrap(),
                *bytes
            );
            assert_eq!(fs::read(path).unwrap(), *bytes);
        }
        assert_eq!(listing(&root), ["drafts", "out"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn refuses_one_file_listed_under_two_spellings() {
        let root = scratch();
        let a = root.join("in/a.crow");
        let bytes = project(false);
        write(&a, &bytes);
        let alias = root.join("in/../in/./a.crow");

        let entries = [
            inventory(Mode::Drawing, &a).unwrap(),
            inventory(Mode::Drawing, &alias).unwrap(),
        ];
        let err = import(&entries, &root.join("out")).unwrap_err();
        assert!(err.contains("named a.crow"), "{err}");
        assert!(!run(
            &[],
            Mode::Drawing,
            Some(&root.join("out")),
            &[a.clone(), alias]
        ));
        assert_eq!(listing(&root), ["in"]);
        assert_eq!(listing(&root.join("in")), ["a.crow"]);
        assert_eq!(fs::read(&a).unwrap(), bytes);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn interrupted_import_under_other_case_is_reported() {
        let root = scratch();
        let a = root.join("in/a.crow");
        write(&a, &project(false));
        let earlier = root.join(".Out.crow-import-earlier.partial");
        write(&earlier.join("a.crow"), b"partial");
        let unrelated = root.join(".other.crow-import-earlier.partial");
        write(&unrelated.join("a.crow"), b"other");

        let leftovers =
            import(&[inventory(Mode::Drawing, &a).unwrap()], &root.join("out")).unwrap();
        assert_eq!(leftovers, [earlier.clone()]);
        assert_eq!(fs::read(earlier.join("a.crow")).unwrap(), b"partial");
        assert_eq!(fs::read(unrelated.join("a.crow")).unwrap(), b"other");
        assert_eq!(
            listing(&root),
            [
                ".Out.crow-import-earlier.partial",
                ".other.crow-import-earlier.partial",
                "in",
                "out"
            ]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn failed_import_leaves_earlier_interrupted_copies() {
        let root = scratch();
        let a = root.join("in/a.crow");
        write(&a, &project(false));
        let entries = [inventory(Mode::Drawing, &a).unwrap()];
        let changed = project(true);
        write(&a, &changed);
        let earlier = root.join(".out.crow-import-earlier.partial");
        write(&earlier.join("a.crow"), b"partial");

        let err = import(&entries, &root.join("out")).unwrap_err();
        assert!(err.contains("changed after it was inventoried"), "{err}");
        assert!(err.contains("Nothing was published"), "{err}");
        assert_eq!(fs::read(earlier.join("a.crow")).unwrap(), b"partial");
        assert_eq!(listing(&earlier), ["a.crow"]);
        assert_eq!(listing(&root), [".out.crow-import-earlier.partial", "in"]);
        assert_eq!(fs::read(&a).unwrap(), changed);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn oversized_file_is_hashed_whole_but_never_eligible() {
        let root = scratch();
        let big = root.join("big.crow");
        // Past READ_LIMIT plus a read chunk, so only a truncated prefix is kept in memory.
        let len = READ_LIMIT as usize + 200_000;
        let mut bytes = b"DESIGN\x03\0\0\0\0\0".to_vec();
        bytes.extend(((len - 16) as u32).to_le_bytes());
        bytes.resize(len, 7);
        write(&big, &bytes);

        let (kept, read, _) = read_regular(&big).unwrap();
        assert_eq!(read, len as u64);
        assert!(
            kept.len() as u64 <= READ_LIMIT + 64 * 1024,
            "{}",
            kept.len()
        );

        let entry = inventory(Mode::Drawing, &big).unwrap();
        assert_eq!(entry.len, len as u64);
        let expected: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(entry.sha256, expected);
        assert!(entry.verdict.is_err());
        assert!(!run(
            &[],
            Mode::Drawing,
            Some(&root.join("out")),
            &[big.clone()]
        ));
        assert_eq!(listing(&root), ["big.crow"]);
        assert_eq!(fs::read(&big).unwrap(), bytes);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn page_set_with_raster_boards_is_verified_and_published_byte_for_byte() {
        let root = scratch();
        let cover = drawing(true);
        let mut inside = drawing(true);
        inside.toggle_layer(0).unwrap();
        let bytes = file(&page_set(
            &cover,
            &[("Cover", 0, &cover), ("Inside", 300, &inside)],
        ));
        // Only the page-set reader accepts it.
        assert!(Drawing::decode(&bytes).is_err());
        let source = root.join("in/book.crow");
        write(&source, &bytes);
        let before = modified(&source);

        let entry = inventory(Mode::Drawing, &source).unwrap();
        let layers = entry.verdict.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(
            (layers.pages, layers.count, layers.raster.unwrap()),
            (Some(2), 4, 2 * 256 * 192 * 4)
        );
        assert!(
            entry.describe().contains("\teligible: 2 pages, 4 layers, "),
            "{}",
            entry.describe()
        );

        let dest = root.join("out");
        assert!(run(&[], Mode::Drawing, Some(&dest), &[source.clone()]));
        assert_eq!(listing(&dest), ["book.crow"]);
        let copy = fs::read(dest.join("book.crow")).unwrap();
        assert_eq!(copy, bytes);
        assert_eq!(fs::read(&source).unwrap(), bytes);
        assert_eq!(modified(&source), before);
        let Opened::Pages(pages) = Opened::open(Mode::Drawing, &copy).unwrap() else {
            panic!("copy is not a page set");
        };
        assert_eq!(pages.names(), ["Cover", "Inside"]);
        assert!(pages.page(0).unwrap().matches_project(&cover));
        assert_eq!(pages.page(1).unwrap().layer_visible(0), Some(false));
        assert_eq!(listing(&root), ["in", "out"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn mixed_single_legacy_and_page_set_files_import_together() {
        let root = scratch();
        let (a, b) = (drawing(false), drawing(true));
        let mut legacy = project(true);
        legacy[6] = 2;
        let sources = [
            (root.join("in/single.crow"), project(false)),
            (root.join("in/legacy.crow"), legacy),
            (
                root.join("in/pages.crow"),
                file(&page_set(&a, &[("One", 0, &a), ("Two", -50, &b)])),
            ),
        ];
        let mut before = Vec::new();
        for (path, bytes) in &sources {
            write(path, bytes);
            before.push(modified(path));
        }
        let paths: Vec<_> = sources.iter().map(|(p, _)| p.clone()).collect();
        let kinds: Vec<_> = paths
            .iter()
            .map(|p| {
                inventory(Mode::Drawing, p)
                    .unwrap()
                    .verdict
                    .unwrap()
                    .unwrap()
                    .pages
            })
            .collect();
        assert_eq!(kinds, [None, None, Some(2)]);

        let dest = root.join("out");
        assert!(run(&[], Mode::Drawing, Some(&dest), &paths));
        assert_eq!(listing(&dest), ["legacy.crow", "pages.crow", "single.crow"]);
        for ((path, bytes), time) in sources.iter().zip(before) {
            assert_eq!(
                fs::read(dest.join(path.file_name().unwrap())).unwrap(),
                *bytes
            );
            assert_eq!(fs::read(path).unwrap(), *bytes);
            assert_eq!(modified(path), time);
        }
        assert_eq!(listing(&root), ["in", "out"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn corrupt_or_unsupported_page_sets_are_refused_and_left_unchanged() {
        let root = scratch();
        let (a, b) = (drawing(true), drawing(true));
        let base = || page_set(&a, &[("One", 0, &a), ("Two", 300, &b)]);
        let good = file(&base());
        let edit = |change: fn(&mut Raw)| {
            let mut raw = base();
            change(&mut raw);
            file(&raw)
        };
        let mut v2 = good.clone();
        v2[6] = 2;
        let mut trailing = good.clone();
        trailing.push(0);
        let len = (trailing.len() - 16) as u32;
        trailing[12..16].copy_from_slice(&len.to_le_bytes());
        let cases: Vec<(&str, Vec<u8>, &str)> = vec![
            ("truncated", good[..good.len() - 1].to_vec(), ".crow v3"),
            ("legacy-header", v2, ".crow v3"),
            ("trailing-data", trailing, "Extra data after project"),
            (
                "same-name",
                edit(|f| board(f, 1)["name"] = json!("One")),
                "Page sets need",
            ),
            (
                "same-position",
                edit(|f| board(f, 1)["x"] = json!(0)),
                "Page sets need",
            ),
            (
                "other-size",
                edit(|f| board(f, 1)["width"] = json!(255)),
                "Page sets need",
            ),
            (
                "shared-chunk",
                edit(|f| {
                    board(f, 1)["layers"][1]["imageChunkId"] =
                        board(f, 0)["layers"][1]["imageChunkId"].clone()
                }),
                "shared between pages",
            ),
            (
                "orphan-chunk",
                edit(|f| {
                    let pixels = f.chunks.values().next().unwrap().clone();
                    f.chunks.insert("orphan".into(), pixels);
                }),
                "shared between pages or unused",
            ),
            (
                "missing-chunk",
                edit(|f| {
                    let id = board(f, 1)["layers"][1]["imageChunkId"].clone();
                    f.chunks.remove(id.as_str().unwrap());
                }),
                "Missing raster data",
            ),
            (
                "repeated-layer-id",
                edit(|f| board(f, 1)["layers"][0]["id"] = board(f, 0)["layers"][0]["id"].clone()),
                "repeat across pages",
            ),
            (
                "animated",
                edit(|f| {
                    board(f, 1)["animation"] =
                        json!({"frames":[],"fps":12,"loop":true,"currentFrame":0})
                }),
                "Animated",
            ),
            (
                "group-layer",
                edit(|f| {
                    let group = json!({"id":"panel","type":"group","name":"Panel","visible":true,
                        "locked":false,"opacity":1,"blendMode":"normal","children":[]});
                    board(f, 1)["layers"].as_array_mut().unwrap().push(group);
                }),
                "ink and full-canvas raster layers only",
            ),
        ];
        let single = root.join("in/single.crow");
        write(&single, &project(false));
        for (label, bytes, reason) in &cases {
            let path = root.join(format!("in/{label}.crow"));
            write(&path, bytes);
            let before = modified(&path);
            let entry = inventory(Mode::Drawing, &path).unwrap();
            let error = entry.verdict.as_ref().unwrap_err();
            assert!(error.contains(reason), "{label}: {error}");
            assert!(entry.describe().contains("\tineligible: "), "{label}");
            assert!(
                !run(&[], Mode::Drawing, None, &[single.clone(), path.clone()]),
                "{label}"
            );
            assert!(
                !run(
                    &[],
                    Mode::Drawing,
                    Some(&root.join("out")),
                    &[single.clone(), path.clone()]
                ),
                "{label}"
            );
            assert_eq!(listing(&root), ["in"], "{label}");
            assert_eq!(fs::read(&path).unwrap(), *bytes, "{label}");
            assert_eq!(modified(&path), before, "{label}");
        }
        // The intact set beside them stays eligible.
        let intact = root.join("in/intact.crow");
        write(&intact, &good);
        assert!(run(&[], Mode::Drawing, None, &[single, intact]));
        assert_eq!(listing(&root), ["in"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reordered_page_set_after_inventory_is_not_published() {
        let root = scratch();
        let (a, b) = (drawing(true), drawing(false));
        let single = root.join("in/a.crow");
        let single_bytes = project(false);
        write(&single, &single_bytes);
        let book = root.join("in/book.crow");
        write(
            &book,
            &file(&page_set(&a, &[("One", 0, &a), ("Two", 300, &b)])),
        );
        let entries = [
            inventory(Mode::Drawing, &single).unwrap(),
            inventory(Mode::Drawing, &book).unwrap(),
        ];
        assert!(entries.iter().all(|e| e.verdict.is_ok()));
        // Still a valid set, with the same boards in another order.
        let swapped = file(&page_set(&a, &[("Two", 300, &b), ("One", 0, &a)]));
        assert!(verify(Mode::Drawing, &swapped).is_ok());
        write(&book, &swapped);

        let err = import(&entries, &root.join("out")).unwrap_err();
        assert!(err.contains("changed after it was inventoried"), "{err}");
        assert!(err.contains("Nothing was published"), "{err}");
        assert_eq!(listing(&root), ["in"]);
        assert_eq!(listing(&root.join("in")), ["a.crow", "book.crow"]);
        assert_eq!(fs::read(&single).unwrap(), single_bytes);
        assert_eq!(fs::read(&book).unwrap(), swapped);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn page_set_match_requires_same_boards_names_order_positions_and_layers() {
        let (a, mut b, other) = (drawing(true), drawing(true), drawing(true));
        let open = |raw: Raw| Opened::open(Mode::Drawing, &file(&raw)).unwrap();
        let base = open(page_set(&a, &[("One", 0, &a), ("Two", 300, &b)]));
        assert!(base.matches(&open(page_set(&a, &[("One", 0, &a), ("Two", 300, &b)]))));
        assert!(base.resave().unwrap().matches(&base));

        let mut lowered = page_set(&a, &[("One", 0, &a), ("Two", 300, &b)]);
        board(&mut lowered, 1)["y"] = json!(-8);
        let variants = [
            ("order", page_set(&a, &[("Two", 300, &b), ("One", 0, &a)])),
            ("name", page_set(&a, &[("One", 0, &a), ("Three", 300, &b)])),
            ("x", page_set(&a, &[("One", 0, &a), ("Two", 301, &b)])),
            ("y", lowered),
            (
                "document",
                page_set(&b, &[("One", 0, &a), ("Two", 300, &b)]),
            ),
            (
                "board",
                page_set(&a, &[("One", 0, &a), ("Two", 300, &other)]),
            ),
        ];
        for (label, raw) in variants {
            assert!(!base.matches(&open(raw)), "{label}");
        }
        b.toggle_layer(1).unwrap();
        let hidden = open(page_set(&a, &[("One", 0, &a), ("Two", 300, &b)]));
        assert!(!base.matches(&hidden) && !hidden.matches(&base));

        // A single board never matches a page set, even its own first page.
        let single = Opened::open(Mode::Drawing, &a.encode().unwrap()).unwrap();
        assert!(!single.matches(&base) && !base.matches(&single));
        assert!(single.resave().unwrap().matches(&single));
    }

    #[test]
    fn layer_copy_is_explicit_and_preserves_nested_file_and_original() {
        let root = scratch();
        let path = root.join("masks.crow");
        let bytes = include_bytes!("../../fixtures/masks.crow");
        write(&path, bytes);
        let Plan { mode, files, .. } =
            parse_args(["--layer-copy".into(), path.clone().into()]).unwrap();
        assert_eq!(mode, Mode::LayerCopy);
        assert!(parse_args([
            "--layer-copy".into(),
            "--layer-copy".into(),
            path.clone().into()
        ])
        .is_err());
        assert!(!run(&[], Mode::Drawing, None, &files));
        let target = root.join("copies");
        let broken = root.join("truncated.crow");
        write(&broken, &bytes[..bytes.len() - 1]);
        assert!(!run(&[], mode, Some(&target), &[path.clone(), broken]));
        assert!(!target.exists());
        assert!(run(&[], mode, Some(&target), &files));
        assert!(!run(&[], mode, Some(&target), &files));
        let copy = fs::read(target.join("masks.crow")).unwrap();
        assert_eq!(copy, bytes);
        let mut doc = LayerVisibility::open(&copy).unwrap();
        let layers = doc.layers();
        let child = layers.iter().find(|l| l.path.len() > 1).unwrap();
        doc.set_opacity(&child.board_id, &child.path, 0.375)
            .unwrap();
        let cold = LayerVisibility::open(&doc.save().unwrap()).unwrap();
        assert_eq!(
            cold.opacity(&child.board_id, &child.path).unwrap(),
            Some(0.375)
        );
        assert!(doc.undo());
        assert_eq!(doc.save().unwrap(), bytes);
        assert_eq!(fs::read(path).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn linked_sources_need_consent_matching_names_and_hashes_and_atomic_retry() {
        let root = scratch();
        let project = root.join("ink.crow");
        let asset = root.join("夜.png");
        let alternate = root.join("alias.png");
        let out = root.join("out");
        let pixels = Drawing::new(12, 12).unwrap().transparent_png().unwrap();
        let hash = format!("{:x}", Sha256::digest(&pixels));
        let mut raw: Raw =
            rmp_serde::from_slice(&include_bytes!("../../fixtures/masks.crow")[16..]).unwrap();
        let layer = json!({"id":"smart","type":"smart-object","sourceType":"linked","linkedPath":"夜.png","linkedHash":hash,"visible":true,"locked":true,"name":"夜"});
        board(&mut raw, 0)["layers"][0]["children"]
            .as_array_mut()
            .unwrap()
            .push(layer.clone());
        raw.doc
            .insert("symbols".into(), json!([{"id":"symbol","layers":[layer]}]));
        let original = file(&raw);
        write(&project, &original);
        write(&asset, &pixels);
        write(&alternate, &pixels);
        let collision = root.join("other/INK.CROW");
        write(&collision, &original);
        assert!(!run(
            std::slice::from_ref(&asset),
            Mode::LayerCopy,
            None,
            &[project.clone(), collision]
        ));
        let jobs = std::slice::from_ref(&project);
        let assets = std::slice::from_ref(&asset);
        assert!(!run(&[], Mode::LayerCopy, Some(&out), jobs));
        assert!(!run(&[alternate], Mode::LayerCopy, Some(&out), jobs));
        assert!(!run(
            &[asset.clone(), asset.clone()],
            Mode::LayerCopy,
            Some(&out),
            jobs
        ));
        assert!(run(assets, Mode::LayerCopy, None, jobs));
        assert!(!out.exists());
        let input = inventory(Mode::LayerCopy, &project).unwrap();
        assert_eq!(input.links.len(), 1);
        assert!(input.links.contains(&("夜.png".into(), hash)));
        let batch = [input, inventory(Mode::Asset, &asset).unwrap()];
        write(&asset, b"replaced");
        assert!(!run(assets, Mode::LayerCopy, Some(&out), jobs));
        let before = listing(&root);
        assert!(import(&batch, &out).unwrap_err().contains("changed after"));
        assert_eq!(listing(&root), before);
        write(&asset, &pixels);
        assert!(run(assets, Mode::LayerCopy, Some(&out), jobs));
        assert_eq!(fs::read(out.join("ink.crow")).unwrap(), original);
        assert_eq!(fs::read(out.join("夜.png")).unwrap(), pixels);
        assert!(run(
            &[out.join("夜.png")],
            Mode::LayerCopy,
            None,
            &[out.join("ink.crow")]
        ));
        assert!(!run(assets, Mode::LayerCopy, Some(&out), jobs));
        assert_eq!(fs::read(&project).unwrap(), original);
        assert_eq!(fs::read(&asset).unwrap(), pixels);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn linked_inventory_covers_masks_slots_and_cels_without_following_paths() {
        let mut raw: Raw =
            rmp_serde::from_slice(&include_bytes!("../../fixtures/masks.crow")[16..]).unwrap();
        let layer = |name: &str| json!({"type":"smart-object","sourceType":"linked","linkedPath":name,"linkedHash":"a".repeat(64)});
        let page = board(&mut raw, 0);
        page["layers"][0]["mask"] = layer("mask.png");
        page["layers"][0]["slotDefaultContent"] = json!([layer("default.png")]);
        page["layers"][0]["slotContent"] = json!({"left":[layer("override.png")]});
        page["animation"] = json!({"cels":{"frame":[layer("frame.png")]}});
        raw.doc.insert("metadata".into(), layer("unrelated.png"));
        for (field, bad) in [
            ("slotContent", json!([])),
            ("children", json!("invalid")),
            ("mask", json!(42)),
        ] {
            let mut corrupt: Raw = rmp_serde::from_slice(&file(&raw)[16..]).unwrap();
            board(&mut corrupt, 0)["layers"][0][field] = bad;
            assert!(linked_assets(&file(&corrupt)).is_err());
        }
        let names: Vec<_> = linked_assets(&file(&raw))
            .unwrap()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            names,
            ["default.png", "frame.png", "mask.png", "override.png"]
        );
        for name in ["..", "../private", "a/b", "a\\b", "C:secret", "bad\nfile"] {
            board(&mut raw, 0)["layers"][0]["mask"] = layer(name);
            assert!(linked_assets(&file(&raw)).is_err());
        }
        board(&mut raw, 0)["layers"][0]["mask"] = layer("mask.png");
        board(&mut raw, 0)["layers"][0]["mask"]["linkedHash"] = json!("zz".repeat(32));
        assert!(linked_assets(&file(&raw)).is_err());
        for bad in ["", "--copy", "--asset", "--layer-copy"] {
            assert!(
                parse_args(["--layer-copy", "--asset", bad, "ink.crow"].map(OsString::from))
                    .is_err()
            );
        }
        assert!(parse_args(["--asset", "file.png", "ink.crow"].map(OsString::from)).is_err());
        let plan =
            parse_args(["--asset", "file.png", "--layer-copy", "ink.crow"].map(OsString::from))
                .unwrap();
        assert_eq!(plan.assets, [PathBuf::from("file.png")]);
    }
}
