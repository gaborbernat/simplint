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
    pub found: PythonEnvironment,
    site_packages: Vec<SystemPathBuf>,
}

impl Environment {
    pub fn prefix(&self) -> &Path {
        self.found.sys_prefix().as_std_path()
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
        // A stale activation is no project setting, so it only warns.
        let found = locate(python, root, cwd)?
            .unwrap_or_else(|error| {
                warn_user!("{error}; installed packages are not checked for `{}`", root.display());
                None
            })
            .map(Arc::new);
        self.0.lock().expect("no worker panics while looking").insert(root.to_path_buf(), found.clone());
        Ok(found)
    }
}

// The project's environment, found as ty finds it: ty reads `pyvenv.cfg` and the directory layout, and starts no
// interpreter. `imports.python` or `--python` comes first, then ty's own setting, then `VIRTUAL_ENV`, an active Conda
// environment, the `.venv` of the project directory or of the settings root, and the interpreter on `PATH`. A
// configured path that names no environment fails, as an explicit choice; a discovered one that is broken comes back as
// the message to give, and a broken `.venv` is passed over.
pub fn locate(python: &Python, root: &Path, cwd: &Path) -> Result<Result<Option<Environment>, String>> {
    let system = OsSystem::new(utf8(cwd)?);
    let ty = python.ty()?;
    let Located { path, setting } = match (python, &ty) {
        (_, Some(ty)) => ty,
        (Python::Off, None) => return Ok(Ok(None)),
        (Python::Discover { project_dir, .. }, None) => {
            let directory = [project_dir.as_path(), root].into_iter().find(|dir| dir.join(".venv").is_dir());
            // ty's message for a missing `site-packages` does not say which variable named the environment.
            return Ok(
                match PythonEnvironment::discover(SystemPath::from_std_path(directory.unwrap_or(root)), &system) {
                    Ok(found) => found
                        .map(|found| {
                            let named =
                                format!("Invalid {} `{}`", found.origin(), found.sys_prefix().as_std_path().display());
                            with_site_packages(found, &system).map_err(|error| format!("{named}: {error}"))
                        })
                        .transpose(),
                    Err(error) => Err(error.to_string()),
                },
            );
        }
        (Python::Configured(located), None) => located,
    };
    let origin = match setting {
        None => SysPrefixPathOrigin::PythonCliFlag,
        Some(setting) => SysPrefixPathOrigin::ConfigFileSetting(Arc::new(utf8(&setting.file)?), None),
    };
    let found =
        PythonEnvironment::new(utf8(path)?, origin, &system).and_then(|found| with_site_packages(found, &system));
    // ty's message names ty's own setting, so the context names the setting and the file that set it.
    match setting {
        Some(Setting { file, key, .. }) => {
            found.map(|found| Ok(Some(found))).with_context(|| format!("Invalid `{key}` in {}", file.display()))
        }
        None => Ok(Ok(Some(found?))),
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
