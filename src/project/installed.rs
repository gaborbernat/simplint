use std::path::{Path, PathBuf};
use std::sync::Mutex;

use itertools::Itertools;
use rayon::prelude::*;
use ruff_cache::CacheKeyHasher;
use rustc_hash::FxHashMap;

use crate::project::Effect;
use crate::project::cache::{self, Stat};
use crate::project::facts::LoadEffects;

const WHAT: &str = "installed modules";

// What a run took from the environments: whether a module one of its lazy imports defers lay outside the run, which
// ties its results to the environment, and the load-time effects of each installed module it read, by path, with the
// modification time and size it was read at.
#[derive(Default, PartialEq)]
struct Reads {
    outside_run: bool,
    files: FxHashMap<String, (Stat, Vec<Effect>)>,
}

#[derive(rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
struct Stored {
    outside_run: bool,
    files: Vec<(String, Stat, Vec<Effect>)>,
}

// What the last run of the same files read from the environments, so a run that defers the same installed modules
// reads none of their sources again, and what this run reads, for the next. Each set of files keeps its own record, so
// a run of one file does not evict what a run of the whole tree read, which its cached results are stored under.
#[derive(Default)]
pub struct InstalledModules {
    file: Option<PathBuf>,
    last: Reads,
    this: Mutex<Reads>,
}

impl InstalledModules {
    pub fn open(cache_dir: &Path, files: u64) -> Self {
        let file = cache::keyed_file(cache_dir, WHAT, &files);
        let last = cache::load::<Stored>(&file).map_or_else(Reads::default, |stored| Reads {
            outside_run: stored.outside_run,
            files: stored.files.into_iter().map(|(path, stat, effects)| (path, (stat, effects))).collect(),
        });
        Self { file: Some(file), last, this: Mutex::default() }
    }

    // A run whose lazy imports defer only modules of the run, or none, holds whatever the environments hold.
    pub fn depends_on_environment(&self) -> bool {
        self.last.outside_run
    }

    // The installed sources the last run read, as they are now: a cached result that depends on one of them holds only
    // while it is unchanged.
    pub fn digest(&self, hasher: &mut CacheKeyHasher) {
        for path in self.last.files.keys().sorted_unstable() {
            cache::stat_key(Path::new(path), hasher);
        }
    }

    // Records that a module this run's lazy imports defer lies outside the run, which the next run's digest depends on.
    pub fn defers_outside_run(&self) {
        self.this.lock().expect("no worker panics while reading").outside_run = true;
    }

    // What each installed module of `targets`, a source path and its module name, changes while it loads.
    pub fn read(&self, targets: &[(&Path, &str)]) -> Vec<Option<Vec<Effect>>> {
        let read: Vec<Option<(String, Stat, Vec<Effect>)>> =
            targets.par_iter().map(|(path, module)| self.read_one(path, module)).collect();
        let mut this = self.this.lock().expect("no worker panics while reading");
        read.into_iter()
            .map(|found| {
                let (key, stat, effects) = found?;
                this.files.insert(key, (stat, effects.clone()));
                Some(effects)
            })
            .collect()
    }

    // The cached effects while the file keeps the time and size it was read at, otherwise those of its source now. A
    // module whose source cannot be read or parsed has none.
    fn read_one(&self, path: &Path, module: &str) -> Option<(String, Stat, Vec<Effect>)> {
        let key = path.to_str().expect("ty names installed files by UTF-8 paths");
        let stat = cache::stat(path)?;
        let effects = match self.last.files.get(key) {
            Some((stored, effects)) if *stored == stat => effects.clone(),
            _ => LoadEffects::of_installed(path, &std::fs::read_to_string(path).ok()?, module)?.effects,
        };
        Some((key.to_owned(), stat, effects))
    }

    // Writes what this run read when it differs from what the last run read, and says whether it does.
    pub fn persist(&self) -> bool {
        let this = self.this.lock().expect("no worker panics while reading");
        let Some(file) = self.file.as_ref().filter(|_| *this != self.last) else {
            return false;
        };
        let files = this.files.iter().map(|(path, (stat, effects))| (path.clone(), *stat, effects.clone())).collect();
        cache::store(file, &Stored { outside_run: this.outside_run, files }, WHAT);
        true
    }

    // What the next run starts from: what this one read.
    pub fn into_next_run(self) -> Self {
        Self {
            file: None,
            last: self.this.into_inner().expect("no worker panics while reading"),
            this: Mutex::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use tempfile::TempDir;

    use super::InstalledModules;
    use crate::project::{Change, Effect};

    const SIX: &str = "import sys\n\nsys.modules[__name__ + \".moves\"] = sys.modules[__name__]\n";

    // The line of each `sys.modules` change of the one module read.
    fn sys_modules(installed: &InstalledModules, six: &Path) -> Option<Vec<u32>> {
        installed.defers_outside_run();
        let effects: Option<Vec<Effect>> = installed.read(&[(six, "six")]).pop().expect("one module read");
        effects.map(|effects| {
            effects.into_iter().filter(|effect| effect.change == Change::SysModules).map(|effect| effect.line).collect()
        })
    }

    #[test]
    fn unchanged_module_is_not_read_again() {
        let root = TempDir::new().expect("create a temporary directory");
        let six = root.path().join("six.py");
        fs::write(&six, SIX).expect("write the module");
        let first = InstalledModules::open(root.path(), 0);
        let read = sys_modules(&first, &six);
        let written = first.persist();
        let modified = fs::metadata(&six).and_then(|metadata| metadata.modified()).expect("stat the module");
        // Same size, and the effect moves to line 2, so only a cached read still says line 3.
        fs::write(&six, SIX.replace("import sys\n\n", "import sys;\n")).expect("edit in place");
        let edited = fs::File::options().write(true).open(&six).expect("open the module");
        edited.set_times(fs::FileTimes::new().set_modified(modified)).expect("keep the modification time");
        let second = InstalledModules::open(root.path(), 0);
        let cached = sys_modules(&second, &six);
        assert_eq!((read, written, cached, second.persist()), (Some(vec![3]), true, Some(vec![3]), false));
    }

    #[test]
    fn damaged_cache_is_a_miss() {
        let root = TempDir::new().expect("create a temporary directory");
        let six = root.path().join("six.py");
        fs::write(&six, SIX).expect("write the module");
        let first = InstalledModules::open(root.path(), 0);
        sys_modules(&first, &six);
        first.persist();
        fs::write(first.file.as_ref().expect("a cache file"), [0xff; 64]).expect("damage the cache");
        let reopened = InstalledModules::open(root.path(), 0);
        assert_eq!((reopened.last.files.is_empty(), reopened.depends_on_environment()), (true, false));
    }

    #[test]
    fn missing_module_has_no_effects() {
        let root = TempDir::new().expect("create a temporary directory");
        assert!(sys_modules(&InstalledModules::default(), &root.path().join("six.py")).is_none());
    }

    #[test]
    fn undecodable_module_has_no_effects() {
        let root = TempDir::new().expect("create a temporary directory");
        let six = root.path().join("six.py");
        fs::write(&six, [0xff, 0xfe]).expect("write the module");
        assert!(sys_modules(&InstalledModules::default(), &six).is_none());
    }
}
