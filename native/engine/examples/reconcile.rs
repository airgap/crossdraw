//! Compare copies offline without altering the original files (CROW-282).
//!
//! Compare:   reconcile BASE.crow LOCAL.crow REMOTE.crow
//! Keep both: reconcile --keep-both NEW_FOLDER BASE.crow LOCAL.crow REMOTE.crow
//!
//! Inputs are only opened for reading. --keep-both acts only on a conflict. It creates
//! NEW_FOLDER, which must not exist yet, and keeps the compared bytes of LOCAL and REMOTE
//! there as local-NAME.crow and remote-NAME.crow. Each copy is published only after it
//! reads back byte for byte and reopens as the same drawing. Publishing uses a hard link,
//! which never replaces an existing name. If any step fails, every file this run created
//! is removed and nothing is kept.
use crossdraw_engine::{reconcile, Drawing, Reconciliation};
use sha2::{Digest, Sha256};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str =
    "usage: reconcile [--keep-both NEW_FOLDER] [--] BASE.crow LOCAL.crow REMOTE.crow";

fn read_copy(path: &Path) -> Result<Vec<u8>, String> {
    const MAX: u64 = 16 << 20;
    let error = |e: std::io::Error| format!("{path:?}: {e}");
    if !fs::metadata(path).map_err(error)?.is_file() {
        return Err(format!("{path:?} is not a regular file"));
    }
    let file = File::open(path).map_err(error)?;
    let meta = file.metadata().map_err(error)?;
    if !meta.is_file() || meta.len() > MAX {
        return Err(format!("Expected a regular file up to 16 MiB at {path:?}"));
    }
    // A writer may still be extending the file after the metadata check.
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() as u64 > MAX {
        return Err(format!("{path:?} grew beyond 16 MiB"));
    }
    Ok(bytes)
}

/// The decision and the exact bytes it was made on, so kept copies match what was compared.
struct Compared {
    decision: &'static str,
    local: Vec<u8>,
    remote: Vec<u8>,
}

fn compare(base: &Path, local: &Path, remote: &Path) -> Result<Compared, String> {
    let base = read_copy(base)?;
    let local = read_copy(local)?;
    let remote = read_copy(remote)?;
    let decision = match reconcile(&base, &Drawing::decode(&local)?, &remote)? {
        Reconciliation::Same => "same",
        Reconciliation::KeepLocal => "keep-local",
        Reconciliation::TakeRemote(_) => "take-remote",
        Reconciliation::Conflict => "conflict",
    };
    Ok(Compared {
        decision,
        local,
        remote,
    })
}

type Args = (Option<PathBuf>, [PathBuf; 3]);

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Args, String> {
    let mut dest = None;
    let mut files = Vec::new();
    let mut options = true;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if options && arg == "--" {
            options = false;
        } else if options && arg == "--keep-both" {
            let folder = args.next().ok_or("--keep-both needs a new folder")?;
            if folder.is_empty() || folder.to_string_lossy().starts_with('-') {
                return Err("Give --keep-both a folder path. Prefix a leading dash with ./".into());
            }
            if dest.replace(PathBuf::from(folder)).is_some() {
                return Err("Give --keep-both only once".into());
            }
        } else if options && arg.to_string_lossy().starts_with('-') {
            return Err(format!("Unknown option {}", arg.to_string_lossy()));
        } else {
            files.push(PathBuf::from(arg));
        }
    }
    let files: [PathBuf; 3] = files
        .try_into()
        .map_err(|_| "Name exactly BASE, LOCAL and REMOTE files")?;
    Ok((dest, files))
}

/// Returns the lines to print. Errors already say what failed and what was written.
fn run(
    dest: Option<&Path>,
    base: &Path,
    local: &Path,
    remote: &Path,
) -> Result<Vec<String>, String> {
    let compared =
        compare(base, local, remote).map_err(|e| format!("Cannot compare copies: {e}"))?;
    let mut lines = vec![compared.decision.to_owned()];
    let Some(dest) = dest else {
        return Ok(lines);
    };
    if compared.decision != "conflict" {
        return Err(format!(
            "Cannot keep both copies: they do not conflict ({}). Nothing was written.",
            compared.decision
        ));
    }
    let copies = [
        (local, compared.local.as_slice()),
        (remote, compared.remote.as_slice()),
    ];
    let kept = keep_both(dest, copies).map_err(|e| format!("Cannot keep both copies: {e}"))?;
    for (path, bytes) in kept.iter().zip([&compared.local, &compared.remote]) {
        lines.push(format!(
            "kept\t{:x}\t{}\t{}",
            Sha256::digest(bytes),
            bytes.len(),
            path.to_string_lossy().escape_default()
        ));
    }
    Ok(lines)
}

fn copy_name(prefix: &str, source: &Path) -> Result<OsString, String> {
    let name = source
        .file_name()
        .filter(|n| {
            Path::new(n)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("crow"))
        })
        .ok_or_else(|| format!("{} is not named like a .crow file", source.display()))?;
    let mut copy = OsString::from(prefix);
    copy.push(name);
    Ok(copy)
}

/// Keeps LOCAL and REMOTE as separate verified copies in a folder this run creates.
fn keep_both(dest: &Path, copies: [(&Path, &[u8]); 2]) -> Result<[PathBuf; 2], String> {
    let nothing = |e: String| format!("{e}. Nothing was written.");
    let names = [
        copy_name("local-", copies[0].0).map_err(nothing)?,
        copy_name("remote-", copies[1].0).map_err(nothing)?,
    ];
    let parent = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    // A linked parent could point the copies somewhere the user did not name.
    for component in parent.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        if !fs::symlink_metadata(component)
            .map_err(|e| nothing(format!("{}: {e}", component.display())))?
            .is_dir()
        {
            return Err(nothing(format!("{} is not a folder", component.display())));
        }
    }
    let folder = fs::DirBuilder::new();
    #[cfg(unix)]
    let folder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut folder = folder;
        folder.mode(0o700);
        folder
    };
    // Creating the folder is the reservation. It fails on anything already named so,
    // links included, so nothing outside it can be touched.
    folder.create(dest).map_err(|e| {
        nothing(if e.kind() == ErrorKind::AlreadyExists {
            format!("{} already exists. Choose a new folder", dest.display())
        } else {
            format!("{}: {e}", dest.display())
        })
    })?;
    let mut created = Vec::new();
    let result = (|| -> Result<(), String> {
        for (&(source, bytes), name) in copies.iter().zip(&names) {
            publish(dest, name, source, bytes, &mut created)?;
        }
        sync_dir(dest)?;
        sync_dir(parent)
    })();
    match result {
        Ok(()) => Ok(names.map(|n| dest.join(n))),
        Err(e) => Err(match rollback(dest, &created) {
            Ok(()) => format!("{e}. Removed every copy this run made. Nothing was written."),
            Err(r) => format!("{e}. Rollback incomplete, inspect {}: {r}", dest.display()),
        }),
    }
}

/// Writes one copy under a hidden name, verifies it, then links it to its final name.
fn publish(
    dir: &Path,
    name: &OsStr,
    source: &Path,
    bytes: &[u8],
    created: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let original = Drawing::decode(bytes).map_err(|e| format!("{}: {e}", source.display()))?;
    let mut hidden = OsString::from(".");
    hidden.push(name);
    hidden.push(".partial");
    let partial = dir.join(hidden);
    let target = dir.join(name);
    let mut options = File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .write(true)
        .create_new(true)
        .open(&partial)
        .map_err(|e| format!("{}: {e}", partial.display()))?;
    created.push(partial.clone());
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("{}: {e}", partial.display()))?;
    drop(file);
    verify(&partial, bytes, &original, source)?;
    // Unlike a rename, a hard link fails instead of replacing an existing name.
    fs::hard_link(&partial, &target).map_err(|e| {
        format!(
            "Cannot publish {}: {e}. Choose a folder on a filesystem supporting hard links",
            target.display()
        )
    })?;
    created.push(target.clone());
    fs::remove_file(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
    created.retain(|p| p != &partial);
    verify(&target, bytes, &original, source)
}

/// A new handle checks what the filesystem returns, though the OS cache may serve it.
fn verify(path: &Path, bytes: &[u8], original: &Drawing, source: &Path) -> Result<(), String> {
    let written = read_copy(path)?;
    if written != bytes {
        return Err(format!(
            "{} does not match {}",
            path.display(),
            source.display()
        ));
    }
    let reopened = Drawing::decode(&written).map_err(|e| format!("{}: {e}", path.display()))?;
    if !reopened.matches_project(original) {
        return Err(format!(
            "{} reopens differently from {}",
            path.display(),
            source.display()
        ));
    }
    Ok(())
}

/// Removes only the files this run created, then the folder if nothing else was put there.
fn rollback(dir: &Path, created: &[PathBuf]) -> Result<(), String> {
    let mut problems = Vec::new();
    for path in created.iter().rev() {
        if let Err(e) = fs::remove_file(path) {
            problems.push(format!("{}: {e}", path.display()));
        }
    }
    if let Err(e) = fs::remove_dir(dir) {
        problems.push(format!("{}: {e}", dir.display()));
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

fn main() -> ExitCode {
    let (dest, [base, local, remote]) = match parse_args(env::args_os().skip(1)) {
        Ok(parsed) => parsed,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(dest.as_deref(), &base, &local, &remote) {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}", error.escape_debug());
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;
    use uuid::Uuid;

    fn scratch() -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("reconcile-tests")
            .join(Uuid::new_v4().to_string());
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn listing(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn modified(path: &Path) -> SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    /// A saved base and two copies of it whose first layer was renamed differently.
    fn versions() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut d = Drawing::new(32, 32).unwrap();
        d.begin(4., 4., 1.);
        d.push(28., 20., 1.);
        assert!(d.end());
        let base = d.encode().unwrap();
        let renamed = |name: &str| {
            let mut copy = Drawing::decode(&base).unwrap();
            copy.rename_layer(0, name.into()).unwrap();
            copy.encode().unwrap()
        };
        let (local, remote) = (renamed("Sky"), renamed("Sea"));
        (base, local, remote)
    }

    struct Inputs {
        paths: [PathBuf; 3],
        bytes: [Vec<u8>; 3],
        times: [SystemTime; 3],
    }

    impl Inputs {
        fn conflict(root: &Path) -> Self {
            let (base, local, remote) = versions();
            Self::new(root, [base, local, remote])
        }

        fn new(root: &Path, bytes: [Vec<u8>; 3]) -> Self {
            let paths = ["base.crow", "mine.crow", "theirs.crow"].map(|n| root.join(n));
            for (path, data) in paths.iter().zip(&bytes) {
                fs::write(path, data).unwrap();
            }
            let times = [0, 1, 2].map(|i| modified(&paths[i]));
            Self {
                paths,
                bytes,
                times,
            }
        }

        fn run(&self, dest: Option<&Path>) -> Result<Vec<String>, String> {
            let [base, local, remote] = &self.paths;
            run(dest, base, local, remote)
        }

        fn assert_untouched(&self) {
            for ((path, bytes), time) in self.paths.iter().zip(&self.bytes).zip(self.times) {
                assert_eq!(fs::read(path).unwrap(), *bytes, "{}", path.display());
                assert_eq!(modified(path), time, "{}", path.display());
            }
        }
    }

    #[test]
    fn conflict_keeps_both_verified_copies_and_leaves_originals() {
        let root = scratch();
        let inputs = Inputs::conflict(&root);
        let dest = root.join("both");

        let lines = inputs.run(Some(&dest)).unwrap();
        assert_eq!(lines[0], "conflict");
        assert_eq!(listing(&dest), ["local-mine.crow", "remote-theirs.crow"]);
        let local = fs::read(dest.join("local-mine.crow")).unwrap();
        let remote = fs::read(dest.join("remote-theirs.crow")).unwrap();
        assert_eq!(local, inputs.bytes[1]);
        assert_eq!(remote, inputs.bytes[2]);
        assert_eq!(Drawing::decode(&local).unwrap().layer_name(0), Some("Sky"));
        assert_eq!(Drawing::decode(&remote).unwrap().layer_name(0), Some("Sea"));
        let report = format!(
            "kept\t{:x}\t{}\t{}",
            Sha256::digest(&inputs.bytes[2]),
            inputs.bytes[2].len(),
            dest.join("remote-theirs.crow")
                .to_string_lossy()
                .escape_default()
        );
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[2], report);
        inputs.assert_untouched();
        assert_eq!(
            listing(&root),
            ["base.crow", "both", "mine.crow", "theirs.crow"]
        );

        // The kept copies still conflict with each other, so the user can compare again.
        assert_eq!(
            run(
                None,
                &inputs.paths[0],
                &dest.join("local-mine.crow"),
                &dest.join("remote-theirs.crow")
            )
            .unwrap(),
            ["conflict"]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn comparing_alone_writes_nothing() {
        let root = scratch();
        let inputs = Inputs::conflict(&root);
        assert_eq!(inputs.run(None).unwrap(), ["conflict"]);
        inputs.assert_untouched();
        assert_eq!(listing(&root), ["base.crow", "mine.crow", "theirs.crow"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn copies_are_kept_only_for_a_conflict() {
        let root = scratch();
        let (base, _, remote) = versions();
        let dest = root.join("both");
        for (decision, local, remote) in [
            ("same", base.clone(), base.clone()),
            ("take-remote", base.clone(), remote),
        ] {
            let inputs = Inputs::new(&root, [base.clone(), local, remote]);
            let err = inputs.run(Some(&dest)).unwrap_err();
            assert!(
                err.contains(&format!("do not conflict ({decision})")),
                "{err}"
            );
            assert!(err.contains("Nothing was written"), "{err}");
            assert!(!dest.exists());
            inputs.assert_untouched();
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn existing_destination_is_never_overwritten() {
        let root = scratch();
        let inputs = Inputs::conflict(&root);
        let folder = root.join("taken");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("local-mine.crow"), b"keep").unwrap();
        let file = root.join("file");
        fs::write(&file, b"file").unwrap();

        for dest in [&folder, &file] {
            let err = inputs.run(Some(dest)).unwrap_err();
            assert!(err.contains("already exists"), "{err}");
            assert!(err.contains("Nothing was written"), "{err}");
        }
        assert_eq!(listing(&folder), ["local-mine.crow"]);
        assert_eq!(fs::read(folder.join("local-mine.crow")).unwrap(), b"keep");
        assert_eq!(fs::read(&file).unwrap(), b"file");
        inputs.assert_untouched();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn failure_after_a_published_copy_removes_everything_it_made() {
        let root = scratch();
        let inputs = Inputs::conflict(&root);
        let dest = root.join("both");
        // The second copy cannot reopen, so the first one, already published, is undone.
        let err = keep_both(
            &dest,
            [
                (inputs.paths[1].as_path(), inputs.bytes[1].as_slice()),
                (inputs.paths[2].as_path(), b"DESIGN not really".as_slice()),
            ],
        )
        .unwrap_err();
        assert!(err.contains("theirs.crow"), "{err}");
        assert!(err.contains("Removed every copy"), "{err}");
        assert!(!dest.exists());
        inputs.assert_untouched();
        assert_eq!(listing(&root), ["base.crow", "mine.crow", "theirs.crow"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn copies_need_crow_names_before_anything_is_created() {
        let root = scratch();
        let (_, local, remote) = versions();
        let dest = root.join("both");
        let err = keep_both(
            &dest,
            [
                (Path::new("mine.crow"), local.as_slice()),
                (Path::new("theirs.txt"), remote.as_slice()),
            ],
        )
        .unwrap_err();
        assert!(err.contains("theirs.txt"), "{err}");
        assert!(!dest.exists());
        assert!(listing(&root).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rollback_keeps_files_it_did_not_create() {
        let root = scratch();
        let dir = root.join("both");
        fs::create_dir(&dir).unwrap();
        let own = dir.join("local-mine.crow");
        fs::write(&own, b"own").unwrap();
        fs::write(dir.join("foreign.crow"), b"foreign").unwrap();

        assert!(rollback(&dir, &[own]).is_err());
        assert_eq!(listing(&dir), ["foreign.crow"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn copies_are_private_and_links_are_refused() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let root = scratch();
        let inputs = Inputs::conflict(&root);
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o077;

        let missing = root.join("missing");
        let dangling = root.join("dangling");
        symlink(&missing, &dangling).unwrap();
        let err = inputs.run(Some(&dangling)).unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert!(!missing.exists());

        let linked = root.join("linked");
        symlink(&root, &linked).unwrap();
        let err = inputs.run(Some(&linked.join("both"))).unwrap_err();
        assert!(err.contains("is not a folder"), "{err}");
        assert!(!root.join("both").exists());
        fs::create_dir(root.join("sub")).unwrap();
        assert!(inputs.run(Some(&linked.join("sub/both"))).is_err());
        assert!(!root.join("sub/both").exists());

        let dest = root.join("both");
        inputs.run(Some(&dest)).unwrap();
        assert_eq!(mode(&dest), 0);
        for name in listing(&dest) {
            assert_eq!(mode(&dest.join(name)), 0);
        }
        inputs.assert_untouched();
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn unwritable_parent_fails_without_leaving_anything() {
        use std::fs::Permissions;
        use std::os::unix::fs::PermissionsExt;
        let root = scratch();
        let inputs = Inputs::conflict(&root);
        let locked = root.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, Permissions::from_mode(0o500)).unwrap();
        // Privileged users ignore folder modes, so only check where the mode applies.
        let applies = File::create_new(locked.join("probe")).is_err();
        let result = applies.then(|| inputs.run(Some(&locked.join("both"))));
        fs::set_permissions(&locked, Permissions::from_mode(0o700)).unwrap();
        if let Some(result) = result {
            let err = result.unwrap_err();
            assert!(err.contains("Nothing was written"), "{err}");
            assert!(listing(&locked).is_empty());
        }
        inputs.assert_untouched();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn keep_both_is_explicit_and_needs_three_files() {
        let args = |list: &[&str]| parse_args(list.iter().map(|s| OsString::from(*s)));
        assert!(args(&[]).is_err());
        assert!(args(&["a.crow", "b.crow"]).is_err());
        assert!(args(&["a.crow", "b.crow", "c.crow", "d.crow"]).is_err());
        assert!(args(&["--keep-both"]).is_err());
        assert!(args(&["--force", "a.crow", "b.crow", "c.crow"]).is_err());
        for invalid in ["", "--", "--keep-both"] {
            assert!(args(&["--keep-both", invalid, "a.crow", "b.crow", "c.crow"]).is_err());
        }
        assert!(args(&["--keep-both", "x", "--keep-both", "y", "a", "b", "c"]).is_err());

        let (dest, files) = args(&["a.crow", "b.crow", "c.crow"]).unwrap();
        assert_eq!(dest, None);
        assert_eq!(files, ["a.crow", "b.crow", "c.crow"].map(PathBuf::from));
        let (dest, files) = args(&["--keep-both", "./-out", "--", "-a.crow", "b", "c"]).unwrap();
        assert_eq!(dest, Some(PathBuf::from("./-out")));
        assert_eq!(files[0], PathBuf::from("-a.crow"));
    }
}
