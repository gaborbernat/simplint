use std::path::{Path, PathBuf};
use std::time::Instant;

use log::debug;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use super::files::RunFile;
use crate::project::cache;
use crate::project::{FileFacts, Parts, SearchRoots};

const WHAT: &str = "reached modules";

// One indexing of the run: the passes of its linted files, or the project modules outside it that its lazy imports
// reach, which the next round indexes without linting them, so a named file gets the load-effect reports a run of the
// whole tree gives it.
pub(super) enum Round<T> {
    Linted(T),
    Reaches(Vec<PathBuf>),
    // The cached results do not all hold with the modules the last run reached, which the run then finds again.
    Missed,
}

// What the rounds of a run carry to the next: the facts collected, which the next takes instead of collecting them
// again, and whether the round tries the modules the last run reached.
#[derive(Default)]
pub(super) struct Carried {
    pub(super) known: FxHashMap<PathBuf, FileFacts>,
    pub(super) probing: bool,
}

// The modules the lazy imports of the same named files reached in the last run, which a run tries first: when its
// cached results all hold with them, it needs neither the walk nor a second round. They hold only while no file the
// run indexes changed, and while the layout of the search roots, which the digest of a run with a rule that reads load
// effects holds, is the same, so no module the walk looked for appeared and none it found went away.
pub(super) struct Remembered {
    file: PathBuf,
    pub(super) reached: Vec<PathBuf>,
}

impl Remembered {
    pub(super) fn open(cache_dir: &Path, named: &[&Path]) -> Self {
        let file = cache::keyed_file(cache_dir, WHAT, named);
        let reached = cache::load::<Vec<String>>(&file)
            .map(|reached| reached.into_iter().map(PathBuf::from).collect())
            .unwrap_or_default();
        Self { file, reached }
    }

    // Records what this run reached when it differs.
    pub(super) fn remember(&self, reached: &[&Path]) {
        if reached.iter().copied().eq(self.reached.iter().map(PathBuf::as_path)) {
            return;
        }
        let Some(paths) = reached.iter().map(|path| path.to_str().map(str::to_owned)).collect::<Option<Vec<_>>>()
        else {
            return;
        };
        cache::store(&self.file, &paths, WHAT);
    }
}

// The facts of the round's files: what an earlier round collected, which `known` carries, else what `collect` finds for
// the file at its position.
pub(super) fn round_facts(
    files: &[RunFile],
    known: &mut FxHashMap<PathBuf, FileFacts>,
    collect: impl Fn(usize, &RunFile) -> Option<FileFacts> + Sync,
) -> Vec<Option<FileFacts>> {
    let carried: Vec<Option<FileFacts>> = files.iter().map(|file| known.remove(file.path)).collect();
    files
        .par_iter()
        .enumerate()
        .zip(carried)
        .map(|((at, file), carried)| carried.or_else(|| collect(at, file)))
        .collect()
}

// The project modules outside the run, and `skipped`, that the lazy imports of the linted files reach. Excludes do not
// apply, since an excluded module still runs when imported. With some found, the facts move to `known`, from which the
// next round takes them instead of collecting them again.
pub(super) fn reached(
    files: &[RunFile],
    facts: &mut Vec<Option<FileFacts>>,
    skipped: &[&Path],
    roots: &SearchRoots,
    parts: Parts,
    known: Option<&mut FxHashMap<PathBuf, FileFacts>>,
) -> Vec<PathBuf> {
    if !parts.has(Parts::LOAD_EFFECTS) {
        return Vec::new();
    }
    let run: Vec<(&Path, bool, Option<&FileFacts>)> = files
        .iter()
        .zip(facts.iter())
        .map(|(file, facts)| (file.path, file.linted, facts.as_ref()))
        .chain(skipped.iter().map(|path| (*path, false, None)))
        .collect();
    let start = Instant::now();
    let reached = roots.load_dependencies(&run, parts);
    debug!("Found {} modules the lazy imports reach outside the run in: {:?}", reached.len(), start.elapsed());
    if let Some(known) = known.filter(|_| !reached.is_empty()) {
        known.extend(
            files.iter().zip(facts.drain(..)).filter_map(|(file, facts)| Some((file.path.to_path_buf(), facts?))),
        );
    }
    reached
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::Remembered;

    #[test]
    fn next_run_tries_the_modules_written() {
        let root = TempDir::new().expect("create a temporary directory");
        let named = root.path().join("a.py");
        Remembered::open(root.path(), &[&named]).remember(&[&root.path().join("b.py")]);
        assert_eq!(Remembered::open(root.path(), &[&named]).reached, [root.path().join("b.py")]);
    }

    // A record that cannot be written leaves the next run nothing to try, so it finds the modules again.
    #[test]
    fn next_run_tries_nothing_when_the_record_is_blocked() {
        let root = TempDir::new().expect("create a temporary directory");
        let named = root.path().join("a.py");
        let remembered = Remembered::open(root.path(), &[&named]);
        fs::create_dir_all(&remembered.file).expect("put a directory where the record goes");
        // The failure is logged, whose message is only built at a level that shows it.
        log::set_max_level(log::LevelFilter::Error);
        remembered.remember(&[&root.path().join("b.py")]);
        assert_eq!(Remembered::open(root.path(), &[&named]).reached, Vec::<PathBuf>::new());
    }

    // The record holds paths as text, so a module whose path is not UTF-8 is found again on every run.
    #[cfg(unix)]
    #[test]
    fn module_whose_path_is_not_utf8_is_not_remembered() {
        use std::os::unix::ffi::OsStrExt;

        let root = TempDir::new().expect("create a temporary directory");
        let named = root.path().join("a.py");
        let reached = root.path().join(std::ffi::OsStr::from_bytes(b"b\xff.py"));
        Remembered::open(root.path(), &[&named]).remember(&[&reached]);
        assert_eq!(Remembered::open(root.path(), &[&named]).reached, Vec::<PathBuf>::new());
    }
}
