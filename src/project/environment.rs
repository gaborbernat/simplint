use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow};
use ruff_cache::{CacheKey, CacheKeyHasher};
use ruff_db::system::{OsSystem, SystemPath, SystemPathBuf};
use ruff_linter::warn_user;
use rustc_hash::FxHashMap;
use ty_site_packages::{PythonEnvironment, SitePackagesDiscoveryError, SysPrefixPathOrigin};

use crate::project::cache;
use crate::settings::{Located, Python, Setting};

// An environment and the `site-packages` directories its installed packages live in.
pub struct Environment {
    found: PythonEnvironment,
    site_packages: Vec<SystemPathBuf>,
}

impl Environment {
    pub fn prefix(&self) -> &Path {
        self.found.sys_prefix().as_std_path()
    }

    pub fn origin(&self) -> &SysPrefixPathOrigin {
        self.found.origin()
    }

    pub fn site_packages(&self) -> &[SystemPathBuf] {
        &self.site_packages
    }

    // Installing, upgrading or removing a distribution writes its metadata directory into `site-packages`, which
    // changes the directory's time; a cached result that resolved its imports against the environment holds only
    // while none did.
    pub fn digest(&self, hasher: &mut CacheKeyHasher) {
        self.prefix().cache_key(hasher);
        for directory in &self.site_packages {
            cache::stat_key(directory.as_std_path(), hasher);
        }
    }
}

// The environment found for each project root, so a run that indexes again, as its lazy imports reach more modules or
// its fixes rewrite files, looks for it, and warns about a broken one, once.
#[derive(Default)]
pub struct Environments(Mutex<FxHashMap<PathBuf, Option<Arc<Environment>>>>);

impl Environments {
    pub fn of(&self, python: &Python, root: &Path, cwd: &Path) -> Result<Option<Arc<Environment>>> {
        if let Some(found) = self.0.lock().expect("no worker panics while looking").get(root) {
            return Ok(found.clone());
        }
        let found = match locate(python, root, cwd) {
            Lookup::Found(environment) => Some(Arc::new(environment)),
            // A stale activation or ty's setting is no simplint setting, so it only warns.
            Lookup::Broken(reason) => {
                warn_user!("{reason}; installed packages are not checked for `{}`", root.display());
                None
            }
            Lookup::Invalid(error) => return Err(error),
            Lookup::Absent => None,
        };
        self.0.lock().expect("no worker panics while looking").insert(root.to_path_buf(), found.clone());
        Ok(found)
    }
}

pub enum Lookup {
    Found(Environment),
    // A discovered environment, or one ty's setting names, that is broken, with the message to give.
    Broken(String),
    // A setting that names no environment, or that cannot be read: an explicit choice, so it fails.
    Invalid(anyhow::Error),
    Absent,
}

// The project's environment, found as ty finds it: ty reads `pyvenv.cfg` and the directory layout, and starts no
// interpreter. `imports.python` or `--python` comes first, then ty's own setting, then `VIRTUAL_ENV`, an active Conda
// environment, the `.venv` of the project directory or of the settings root, and the interpreter on `PATH`. A broken
// `.venv` is passed over.
pub fn locate(python: &Python, root: &Path, cwd: &Path) -> Lookup {
    let (system, ty) = match utf8(cwd).and_then(|cwd| Ok((OsSystem::new(cwd), python.ty()?))) {
        Ok(found) => found,
        Err(error) => return Lookup::Invalid(error),
    };
    let located = match (python, &ty) {
        // ty's setting is ty's to enforce, and it often names an environment a tool such as tox creates only later, so a
        // run that merely borrows it warns as it does for a stale activation.
        (_, Some(ty)) => {
            return configured(ty, &system).map_or_else(|error| Lookup::Broken(format!("{error:#}")), Lookup::Found);
        }
        (Python::Off, None) => return Lookup::Absent,
        (Python::Discover { project_dir, .. }, None) => return discover(project_dir, root, &system),
        (Python::Configured(located), None) => located,
    };
    configured(located, &system).map_or_else(Lookup::Invalid, Lookup::Found)
}

fn discover(project_dir: &Path, root: &Path, system: &OsSystem) -> Lookup {
    let directory = [project_dir, root].into_iter().find(|dir| dir.join(".venv").is_dir()).unwrap_or(root);
    match PythonEnvironment::discover(SystemPath::from_std_path(directory), system) {
        Ok(Some(found)) => {
            // ty's message for a missing `site-packages` does not say which variable named the environment.
            let named = format!("Invalid {} `{}`", found.origin(), found.sys_prefix().as_std_path().display());
            with_site_packages(found, system)
                .map_or_else(|error| Lookup::Broken(format!("{named}: {error}")), Lookup::Found)
        }
        Ok(None) => Lookup::Absent,
        Err(error) => Lookup::Broken(error.to_string()),
    }
}

fn configured(Located { path, setting }: &Located, system: &OsSystem) -> Result<Environment> {
    let origin = match setting {
        None => SysPrefixPathOrigin::PythonCliFlag,
        Some(setting) => SysPrefixPathOrigin::ConfigFileSetting(Arc::new(utf8(&setting.file)?), None),
    };
    let found = PythonEnvironment::new(utf8(path)?, origin, system).and_then(|found| with_site_packages(found, system));
    // ty's message names ty's own setting, so the context names the setting and the file that set it.
    match setting {
        Some(Setting { file, key, .. }) => found.with_context(|| format!("Invalid `{key}` in {}", file.display())),
        None => Ok(found?),
    }
}

// ty looks for `site-packages` only when asked, and an environment without one is as broken as a missing one.
fn with_site_packages(found: PythonEnvironment, system: &OsSystem) -> Result<Environment, SitePackagesDiscoveryError> {
    let site_packages = found.site_packages_paths(system)?.into_vec();
    Ok(Environment { found, site_packages })
}

fn utf8(path: &Path) -> Result<SystemPathBuf> {
    SystemPathBuf::from_path_buf(path.to_path_buf()).map_err(|path| anyhow!("{} is not a UTF-8 path", path.display()))
}
