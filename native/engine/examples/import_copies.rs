//! CROW-284: inventory named .crow projects and optionally import verified copies.
//!
//! Dry run (default): import_copies FILE.crow...
//! Import:            import_copies --copy NEW_FOLDER FILE.crow...
//!
//! Originals are only opened for reading. Copies are staged in a hidden sibling of
//! NEW_FOLDER and appear together through a single folder rename.

use crossdraw_engine::Drawing;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use uuid::Uuid;

const USAGE: &str = "Usage: import_copies [--copy NEW_FOLDER] [--] FILE.crow...";
// Drawing::decode refuses larger files, so buffering more would only cost memory.
const READ_LIMIT: u64 = 16 * 1024 * 1024;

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
    count: usize,
    raster: usize,
}

#[derive(Debug)]
struct Entry {
    path: PathBuf,
    name: OsString,
    len: u64,
    sha256: String,
    verdict: Result<Layers, String>,
}

impl Entry {
    fn describe(&self) -> String {
        let verdict = match &self.verdict {
            Ok(layers) => format!(
                "eligible: {} layers, {} raster bytes",
                layers.count, layers.raster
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
    let name = path.file_name().ok_or("has no file name")?.to_owned();
    let (bytes, len, sha256) = read_regular(path)?;
    let verdict = Drawing::decode(&bytes).and_then(|drawing| {
        let count = drawing.layer_count();
        let raster = (0..count).filter(|&i| drawing.is_raster(i)).count() * drawing.pixels().len();
        // Import publishes the original bytes, but eligibility also requires a safe native save.
        let saved = drawing.encode()?;
        if !Drawing::decode(&saved)?.matches_project(&drawing) {
            return Err("Reopening a native save would change the imported project".into());
        }
        Ok(Layers { count, raster })
    });
    Ok(Entry {
        path: path.to_owned(),
        name,
        len,
        sha256,
        verdict,
    })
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
    let name = dest
        .file_name()
        .ok_or("Choose a new destination folder name")?;
    let parent = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let target = parent.join(name);
    if !fs::metadata(parent)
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
        let original = Drawing::decode(&bytes).map_err(|e| format!("{source}: {e}"))?;
        let copy = staging.join(&entry.name);
        let mut file = File::options()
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
        let reopened = Drawing::decode(&written).map_err(|e| format!("{}: {e}", copy.display()))?;
        if !reopened.matches_project(&original) {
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
        drawing.encode().unwrap()
    }

    #[test]
    fn dry_run_reports_length_hash_and_eligibility() {
        let root = scratch();
        let good = root.join("good.crow");
        let junk = root.join("junk.crow");
        let bytes = project(true);
        write(&good, &bytes);
        write(&junk, b"abc");

        let entry = inventory(&good).unwrap();
        assert_eq!(entry.len, bytes.len() as u64);
        let expected: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(entry.sha256, expected);
        let layers = entry.verdict.as_ref().unwrap();
        assert_eq!((layers.count, layers.raster), (2, 256 * 192 * 4));

        let entry = inventory(&junk).unwrap();
        assert_eq!(entry.len, 3);
        // FIPS 180-2 test vector for "abc".
        assert_eq!(
            entry.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(entry.verdict.is_err());

        assert!(!run(None, &[good.clone(), junk.clone()]));
        assert!(run(None, &[good.clone()]));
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

        assert!(run(Some(&dest), &sources));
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

        let err = import(&[inventory(&a).unwrap()], &taken).unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert!(listing(&taken).is_empty());

        let entries = [inventory(&a).unwrap(), inventory(&b).unwrap()];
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

        assert!(!run(Some(&root.join("out")), &[good, junk]));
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
        let entries = [inventory(&a).unwrap(), inventory(&b).unwrap()];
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

        let leftovers = import(&[inventory(&a).unwrap()], &dest).unwrap();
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
    fn refuses_symlinked_inputs_and_destinations() {
        use std::os::unix::fs::symlink;
        let root = scratch();
        let a = root.join("a.crow");
        write(&a, &project(false));
        let link = root.join("link.crow");
        symlink(&a, &link).unwrap();
        let dest = root.join("out");
        symlink(root.join("missing"), &dest).unwrap();

        assert!(inventory(&link).unwrap_err().contains("Symlinks"));
        let err = import(&[inventory(&a).unwrap()], &dest).unwrap_err();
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
        assert!(args(&["--copy", "a", "--copy", "b", "x.crow"]).is_err());
        assert!(args(&["--force", "x.crow"]).is_err());
        let (dest, files) = args(&["--copy", "out", "--", "-a.CROW"]).unwrap();
        assert_eq!(dest, Some(PathBuf::from("out")));
        assert_eq!(files, [PathBuf::from("-a.CROW")]);

        let root = scratch();
        let folder = root.join("folder.crow");
        fs::create_dir(&folder).unwrap();
        assert!(inventory(&folder)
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
            let entry = inventory(&path).unwrap();
            assert!(entry.verdict.is_ok(), "{:?}", entry.verdict);
            sources.push((path, bytes));
        }
        let paths: Vec<_> = sources.iter().map(|(p, _)| p.clone()).collect();
        let dest = root.join("out");

        assert!(run(Some(&dest), &paths));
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

        let entries = [inventory(&a).unwrap(), inventory(&alias).unwrap()];
        let err = import(&entries, &root.join("out")).unwrap_err();
        assert!(err.contains("named a.crow"), "{err}");
        assert!(!run(Some(&root.join("out")), &[a.clone(), alias]));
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

        let leftovers = import(&[inventory(&a).unwrap()], &root.join("out")).unwrap();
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
        let entries = [inventory(&a).unwrap()];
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

        let entry = inventory(&big).unwrap();
        assert_eq!(entry.len, len as u64);
        let expected: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(entry.sha256, expected);
        assert!(entry.verdict.is_err());
        assert!(!run(Some(&root.join("out")), &[big.clone()]));
        assert_eq!(listing(&root), ["big.crow"]);
        assert_eq!(fs::read(&big).unwrap(), bytes);
        fs::remove_dir_all(&root).unwrap();
    }
}
