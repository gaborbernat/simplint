use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use log::{debug, error};
use rayon::prelude::*;
use ruff_linter::package::PackageRoot;
use ruff_linter::{SuppressionKind, warn_user_once};
use ruff_workspace::resolver::Resolver;
use rustc_hash::FxHashMap;

use super::digest::{run_digest, run_files};
use super::discover::{Discovered, discover, linted_roots, stdin_resolver};
use super::files::{Documentation, Plan, ProjectInputs, RunFile, documentation, needs_load_facts};
use super::rounds::{DiscoveredFile, file_facts, index_and_lint};
use super::rounds_reach::{Carried, Remembered, Round, reached, round_facts};
use super::{
    Diagnostics, Mode, Overlay, Resolved, StdinLint, io_error, lint_path, lint_stdin, reports_io_errors, warn_missing,
    write_source,
};
use crate::project::cache::{self, FileKey};
use crate::project::environment::Environments;
use crate::project::installed::InstalledModules;
use crate::project::{Deferral, DocReferences, Ending, External, FileFacts, Parts, SearchRoots};
use crate::run::cache::{Cache, Caches, Fingerprints, FullDisplay, Unrun};
use crate::settings::Settings;

// Ruff's `add_noqa`: a file that cannot be read or written is logged and left as it is.
pub(crate) fn add_suppressions(
    files: &[PathBuf],
    resolved: &Resolved,
    kind: SuppressionKind,
    reason: Option<&str>,
) -> Result<usize> {
    // A suppression comment changes no file's facts, so one round is final.
    let roots = linted_roots(files);
    let (counts, missing) = for_each_file(
        files,
        resolved,
        &Plumbing::plain(Ending::Drop, &Overlay::default(), resolved),
        |DiscoveredFile { path, linter, .. }| {
            let source = match std::fs::read_to_string(path) {
                Ok(source) => source,
                Err(error) => {
                    error!("Failed to extract source from {}: {error}", path.display());
                    return 0;
                }
            };
            let (count, output) = linter.add_suppressions(path, &source, kind, reason);
            if count > 0
                && let Err(error) = write_source(path, &roots, &source, &output)
            {
                error!("Failed to add suppression to {}: {error}", path.display());
                return 0;
            }
            count
        },
    )?;
    warn_missing(&missing);
    Ok(counts.into_iter().flatten().flatten().sum())
}

pub(crate) struct CacheUse {
    enabled: bool,
    full: Option<FullDisplay>,
}

impl CacheUse {
    // As in Ruff, the cache is only read and written while `noqa` comments apply.
    pub(crate) fn new(no_cache: bool, mode: &Mode, full: Option<FullDisplay>) -> Self {
        let enabled = !no_cache && mode.noqa.is_enabled();
        // Only generated fixes keep their reports in the cache, so only then can the `full` text be kept with them.
        let full = full.filter(|_| enabled && mode.fix.is_generate());
        Self { enabled, full }
    }
}

pub(crate) fn check_files(
    files: &[PathBuf],
    resolved: &Resolved,
    mode: &Mode,
    usage: &CacheUse,
    ending: Ending,
) -> Result<Diagnostics> {
    let full = usage.full.as_ref();
    let fingerprints = Fingerprints::default();
    let overlay = Overlay::default();
    // Applied fixes reach the disk, and a diff run keeps its fixes in the overlay; either way other files' facts come
    // from them.
    let rewrote = |diagnostics: &Diagnostics| !diagnostics.fixed.is_empty();
    // Without fixes a file's reports need no index once the run's digest matches the one they were stored under.
    let reuse = |file: &RunFile, cache: &Cache, key: FileKey| {
        let base = fingerprints.base(&file.identity());
        cache.reused(file.path, key, base, full)
    };
    let reuse = mode.fix.is_generate().then_some(&reuse as &Reuse<'_, Diagnostics>);
    let plumbing = Plumbing {
        cache_dir: resolved.cache_dir.as_deref().filter(|_| usage.enabled),
        rewrote: (!mode.fix.is_generate()).then_some(&rewrote),
        reuse,
        ending,
        overlay: &overlay,
        cwd: &resolved.cwd,
        environments: &resolved.environments,
    };
    let (results, missing) = for_each_file(files, resolved, &plumbing, |file| {
        let lint = |settled| lint_path(file.path, &file.linter, mode, settled, &overlay);
        let Some((cache, key)) = file.cache else {
            return lint(None).diagnostics;
        };
        cache.lint_or_reuse(file.path, key, fingerprints.of(&file.linter, mode), full, lint)
    })?;
    let file_results = results.into_iter().flatten().filter_map(|passes| passes.into_iter().reduce(Diagnostics::then));
    Ok(file_results.fold(Diagnostics::default(), |left, right| left + right) + missing_diagnostics(missing, resolved))
}

// Ruff's `io-error` for each path the run names that does not exist, or a warning each while that rule is off.
fn missing_diagnostics(missing: Vec<(PathBuf, String)>, resolved: &Resolved) -> Diagnostics {
    if !reports_io_errors(&resolved.ruff_settings.resolved.settings.linter) {
        warn_missing(&missing);
        return Diagnostics::default();
    }
    Diagnostics {
        inner: missing.into_iter().map(|(path, message)| io_error(&path, message)).collect(),
        ..Diagnostics::default()
    }
}

// Ruff's `check_stdin`: the source comes from standard input, and no other file of the run is linted. Otherwise it is
// linted as the file it stands for would be, so its settings, package and search roots come from that file's absolute
// path. A name the file filters leave out reports nothing, and with `--fix` its source goes out unchanged, as Ruff
// writes it.
pub(crate) fn check_stdin(path: &Path, source: &str, resolved: &Resolved, mode: &Mode) -> Result<StdinLint> {
    let absolute = std::path::absolute(path).expect("clap rejects an empty `--stdin-filename`");
    let Some(ruff_resolver) = stdin_resolver(&absolute, resolved)? else {
        return Ok(StdinLint {
            diagnostics: Diagnostics::default(),
            output: mode.fix.is_apply().then(|| source.to_owned()),
        });
    };
    lint_alone(&absolute, source, resolved, &ruff_resolver, |file| lint_stdin(path, source, &file.linter, mode))
}

// A file linted with no other file of the run, as standard input is, against an index of the file and the modules its
// lazy imports reach, which come from the disk, as in a run that names the file.
fn lint_alone<T: Send>(
    absolute: &Path,
    source: &str,
    resolved: &Resolved,
    ruff_resolver: &Resolver,
    work: impl Fn(&DiscoveredFile) -> T + Sync,
) -> Result<T> {
    let docs = OnceCell::new();
    let mut known: FxHashMap<PathBuf, FileFacts> = FxHashMap::default();
    reach_rounds(&[absolute], Vec::new(), resolved, |paths, settings| {
        let packages = ruff_resolver.package_roots(paths);
        let roots = SearchRoots::new(&resolved.ruff_settings.resolved.settings, packages.values().flatten().copied());
        let mut files = round_files(paths, settings, ruff_resolver, &packages, &roots, 1).into_iter();
        let alone = files.next().expect("the file is the first of each round");
        // A module of another nested project is indexed with that project's files, which the file's index does not
        // see.
        let (files, others): (Vec<RunFile>, Vec<RunFile>) = files.partition(|file| file.nested == alone.nested);
        let files: Vec<RunFile> = std::iter::once(alone)
            .chain(files)
            .enumerate()
            .map(|(at, file)| RunFile { at, linted: at == 0, ..file })
            .collect();
        let Plan { rules, parts } = Plan::of(&[&files[0]], resolved)?;
        let parts = if needs_load_facts(&files[0].settings, || Some(Deferral::of(source))) {
            parts
        } else {
            parts.without(Parts::LOAD)
        };
        let docs = docs.get_or_init(|| {
            documentation(&[&files[0]], &resolved.settings_resolver.root.root, rules, None)
                .remove(&files[0].nested)
                .unwrap_or_default()
        });
        let mut facts = round_facts(&files, &mut known, |_, file| {
            let parts = parts.for_file(file.settings.is_test);
            let (module_path, importable) = (file.module_path.as_deref(), file.importable.as_deref());
            if file.linted {
                return FileFacts::collect(absolute, source, module_path, importable, parts);
            }
            // A module that cannot be read is left out of the index, as in a run that names it.
            let source = std::fs::read_to_string(file.path).ok()?;
            FileFacts::collect(file.path, &source, module_path, importable, parts)
        });
        let others: Vec<&Path> = others.iter().map(|file| file.path).collect();
        let outside = reached(&files, &mut facts, &others, &roots, parts, Some(&mut known));
        if !outside.is_empty() {
            return Ok(Round::Reaches(outside));
        }
        let mut passes = index_and_lint(
            &files,
            (
                parts,
                &ProjectInputs::of(&files, &roots, &resolved.environments, &resolved.cwd, parts)?,
                &roots.startup_names(),
            ),
            &InstalledModules::default(),
            &roots,
            facts,
            docs,
            &External::default(),
            &vec![None; files.len()],
            &Plumbing::plain(Ending::Drop, &Overlay::default(), resolved),
            &work,
        )?;
        Ok(Round::Linted(passes.pop().and_then(|mut file| file.pop()).expect("the file is linted once")))
    })
}

// The rounds of a run: each indexes the named files and the modules outside the run that the earlier rounds found
// their lazy imports reach, starting from `dependencies`, until one lints. `round` gets the paths and the settings of
// each.
fn reach_rounds<T>(
    named: &[&Path],
    mut dependencies: Vec<PathBuf>,
    resolved: &Resolved,
    mut round: impl FnMut(&[&Path], &[Arc<Settings>]) -> Result<Round<T>>,
) -> Result<T> {
    let for_file = |path: &Path| resolved.settings_resolver.for_file(path);
    let mut settings: Vec<Arc<Settings>> =
        named.iter().copied().chain(dependencies.iter().map(PathBuf::as_path)).map(for_file).collect::<Result<_>>()?;
    loop {
        let paths: Vec<&Path> = named.iter().copied().chain(dependencies.iter().map(PathBuf::as_path)).collect();
        match round(&paths, &settings)? {
            Round::Linted(done) => return Ok(done),
            Round::Reaches(reached) => {
                settings.extend(reached.iter().map(PathBuf::as_path).map(for_file).collect::<Result<Vec<_>>>()?);
                dependencies.extend(reached);
            }
            Round::Missed => {
                settings.truncate(named.len());
                dependencies.clear();
            }
        }
    }
}

// The files of a round, of which the first `linted` are linted, each with its settings and the Ruff settings and
// package of its directory.
fn round_files<'a>(
    paths: &[&'a Path],
    settings: &'a [Arc<Settings>],
    resolver: &'a Resolver<'a>,
    packages: &FxHashMap<&'a Path, Option<PackageRoot<'a>>>,
    roots: &SearchRoots,
    linted: usize,
) -> Vec<RunFile<'a>> {
    let mut initializers = cfg!(all(windows, target_arch = "aarch64")).then(FxHashMap::default);
    paths
        .iter()
        .zip(settings)
        .enumerate()
        .map(|(at, (&path, settings))| {
            let ruff = resolver.resolve_with_path(path);
            let package = path.parent().and_then(|parent| packages.get(parent)).copied().flatten();
            RunFile {
                at,
                linted: at < linted,
                ..RunFile::new(
                    path,
                    settings,
                    &ruff.settings,
                    ruff.config_path(),
                    package,
                    roots,
                    initializers.as_mut(),
                )
            }
        })
        .collect()
}

// Hands `work` the linter of a module of `source` in a project of its own, set up by the `check` arguments `args`, for
// tests of what runs on a linter.
#[cfg(test)]
pub(crate) fn with_linter<T: Send>(
    source: &str,
    args: &[&str],
    work: impl Fn(&crate::lint::Linter, &Path) -> T + Sync,
) -> T {
    let directory = tempfile::TempDir::new().expect("temporary directory");
    let path = directory.path().join("module.py");
    let resolved = resolved_of(&[&["--isolated", "--no-cache"], args].concat());
    let (_, ruff_resolver) =
        super::discover::project_files(std::slice::from_ref(&path), &resolved).expect("the project resolves");
    lint_alone(&path, source, &resolved, &ruff_resolver, |file| work(&file.linter, &path)).expect("the module lints")
}

// The settings the `check` arguments `args` resolve to.
#[cfg(test)]
fn resolved_of(args: &[&str]) -> Resolved {
    use clap::{Args, FromArgMatches};

    use crate::cli::args::{CheckCommand, GlobalConfigArgs};

    let matches = GlobalConfigArgs::augment_args(CheckCommand::augment_args(clap::Command::new("check")))
        .get_matches_from([&["check"], args].concat());
    let check = CheckCommand::from_arg_matches(&matches).expect("the check arguments parse");
    let global_options = GlobalConfigArgs::from_arg_matches(&matches).expect("the global arguments parse");
    Resolved::new(&check, &global_options).expect("the settings resolve")
}

// Ruff's per-file loop over the discovered files, with the import index of the whole run built first, and the caches
// in `plumbing.cache_dir` read before and written after. With `rewrote` set, the files a round rewrites are indexed and
// linted again, as `lint_rounds` tells. The paths the run names that do not exist come back with the passes, for the
// caller to report.
fn for_each_file<T: Send>(
    files: &[PathBuf],
    resolved: &Resolved,
    plumbing: &Plumbing<'_, T>,
    work: impl Fn(&DiscoveredFile) -> T + Sync,
) -> Result<Checked<T>> {
    let start = Instant::now();
    let Discovered { python, unlinted, resolver, missing } = discover(files, resolved)?;
    debug!("Identified files to lint in: {:?}", start.elapsed());
    if python.is_empty() {
        warn_user_once!("No Python files found under the given path(s)");
        return Ok((None, missing));
    }
    let named: Vec<&Path> = python.iter().chain(&unlinted).map(PathBuf::as_path).collect();
    // A run without fixes first tries the modules a run of the same files reached last time.
    let remembered = plumbing.reuse.and(plumbing.cache_dir).map(|cache_dir| Remembered::open(cache_dir, &named));
    let dependencies: Vec<PathBuf> =
        remembered.as_ref().map(|remembered| remembered.reached.clone()).unwrap_or_default();
    let mut carried = Carried { probing: !dependencies.is_empty(), ..Carried::default() };
    let passes = reach_rounds(&named, dependencies, resolved, |paths, settings| {
        let packages = resolver.package_roots(paths);
        let roots = SearchRoots::new(&resolved.ruff_settings.resolved.settings, packages.values().flatten().copied());
        // Each nested project is indexed and linted on its own, so the files are grouped by project, and kept in the
        // run's order within a group, where the linted ones come first.
        let mut indexed = round_files(paths, settings, &resolver, &packages, &roots, python.len());
        indexed.sort_by(|left, right| (&left.nested, left.at).cmp(&(&right.nested, right.at)));
        let linted: Vec<&RunFile> = indexed.iter().filter(|file| file.linted).collect();
        let Plan { rules, parts } = Plan::of(&linted, resolved)?;
        if let Some(cache_dir) = plumbing.cache_dir {
            cache::prepare(cache_dir);
        }
        let docs = || documentation(&linted, &resolved.settings_resolver.root.root, rules, plumbing.cache_dir);
        let round = index_cached(&indexed, parts, (&roots, &packages), docs, plumbing, &mut carried, &work)?;
        match &round {
            Round::Linted(_) => {
                if let Some(remembered) = &remembered {
                    remembered.remember(&paths[named.len()..]);
                }
            }
            Round::Missed => carried.probing = false,
            Round::Reaches(_) => {}
        }
        Ok(round)
    })?;
    Ok((Some(passes), missing))
}

// Read documentation while opening the caches. If the run digest matches for every linted file, use their cached
// results. Otherwise collect the missing facts and build each project's index.
fn index_cached<'f, T: Send>(
    indexed: &'f [RunFile<'f>],
    parts: Parts,
    (roots, packages): (&SearchRoots, &FxHashMap<&'f Path, Option<PackageRoot<'f>>>),
    docs: impl FnOnce() -> Documentation + Send,
    plumbing: &Plumbing<'_, T>,
    carried: &mut Carried,
    work: &(impl Fn(&DiscoveredFile) -> T + Sync),
) -> Result<Round<Vec<Vec<T>>>> {
    let (caches, docs) = rayon::join(
        || {
            plumbing.cache_dir.map(|cache_dir| {
                Caches::open(
                    cache_dir,
                    packages.iter().map(|(parent, package)| package.map_or(*parent, PackageRoot::path)),
                )
            })
        },
        docs,
    );
    index_once(indexed, parts, roots, (caches.as_ref(), &docs), plumbing, carried, work)
}

// One indexing and linting of the run. A run whose linted files defer no import, and whose fixes cannot write the
// first one, collects no load facts: the only fixes that write `lazy` into a file without it are those of
// `missing-lazy-module` and `up-type-checking-lazy-import`, which open the gate themselves.
fn index_once<T: Send>(
    indexed: &[RunFile<'_>],
    parts: Parts,
    roots: &SearchRoots,
    (caches, docs): (Option<&Caches>, &Documentation),
    plumbing: &Plumbing<'_, T>,
    carried: &mut Carried,
    work: &(impl Fn(&DiscoveredFile) -> T + Sync),
) -> Result<Round<Vec<Vec<T>>>> {
    let startup = roots.startup_names();
    let groups: Vec<&[RunFile]> = indexed.chunk_by(|left, right| left.nested == right.nested).collect();
    // The views open before the run's digest is known, since the cached files tell whether the run may defer an
    // import, which decides the parts the digest holds.
    let unrun = caches.map(|caches| {
        let checked = filetime::FileTime::now();
        let keys: Vec<Option<FileKey>> = indexed.par_iter().map(|file| FileKey::of(file.path, checked)).collect();
        Opened { views: caches.views(), keys }
    });
    let parts = if parts.has(Parts::LOAD_EFFECTS) && !may_defer_any(indexed, unrun.as_ref(), plumbing.overlay) {
        parts.without(Parts::LOAD)
    } else {
        parts
    };
    let inputs: Vec<ProjectInputs> = groups
        .iter()
        .map(|group| ProjectInputs::of(group, roots, plumbing.environments, plumbing.cwd, parts))
        .collect::<Result<_>>()?;
    let installed = installed_modules(plumbing.cache_dir, &inputs, indexed);
    let linted = indexed.iter().filter(|file| file.linted).count();
    let digest = |keys: &[Option<FileKey>], installed: &InstalledModules| {
        run_digest(indexed, keys, linted, roots, &startup, &inputs, installed, docs, parts)
    };
    // Only the cache needs a digest of the project inputs.
    let mut opened = unrun.map(|Opened { views, keys }| {
        let run = digest(&keys, &installed);
        Opened { views: views.into_iter().map(|(root, view)| (root, view.run_under(run))).collect(), keys }
    });
    let file_caches: Vec<Option<(&Cache, FileKey)>> = opened.as_ref().map_or_else(
        || vec![None; indexed.len()],
        |opened| indexed.iter().enumerate().map(|(position, file)| file_cache(file, opened, position)).collect(),
    );
    if let Some(reuse) = plumbing.reuse {
        if let Some(passes) = reused(indexed, &file_caches, reuse) {
            persist_views(opened.map(|opened| opened.views), plumbing.ending)?;
            return Ok(Round::Linted(passes));
        }
        if carried.probing {
            return Ok(Round::Missed);
        }
    }
    let retain = retained_parses(indexed, &file_caches);
    let mut facts = round_facts(indexed, &mut carried.known, |at, file| {
        file_facts(file, file_caches[at], parts, plumbing.overlay, retain[at])
    });
    // The next round reads the facts this one collected back: from the cache, or without one, from `known`.
    let outside = reached(indexed, &mut facts, &[], roots, parts, opened.is_none().then_some(&mut carried.known));
    if !outside.is_empty() {
        persist_views(opened.map(|opened| opened.views), plumbing.ending)?;
        return Ok(Round::Reaches(outside));
    }
    let mut passes: Vec<(usize, Vec<T>)> = Vec::new();
    let no_docs = DocReferences::default();
    let no_external = External::default();
    let external = if indexed.iter().any(|file| file.nested.is_some()) {
        outer_names(indexed, &facts)
    } else {
        External::default()
    };
    let mut remaining = &file_caches[..];
    for (project, project_inputs) in groups.iter().zip(&inputs) {
        let (project_caches, rest) = remaining.split_at(project.len());
        remaining = rest;
        let project_passes = index_and_lint(
            project,
            (parts, project_inputs, &startup),
            &installed,
            roots,
            facts.drain(..project.len()).collect(),
            docs.get(&project[0].nested).unwrap_or(&no_docs),
            if project[0].nested.is_some() { &external } else { &no_external },
            project_caches,
            plumbing,
            work,
        )?;
        passes.extend(project.iter().filter(|file| file.linted).map(|file| file.at).zip(project_passes));
    }
    // The next run starts from what this one read from the environments, so the reports go under the digest it
    // computes.
    if installed.persist()
        && let Some(Opened { views, keys }) = &mut opened
    {
        let run = digest(keys, &installed.into_next_run());
        for cache in views.values_mut() {
            cache.store_under(run);
        }
    }
    persist_views(opened.map(|opened| opened.views), plumbing.ending)?;
    Ok(Round::Linted(in_file_order(passes)))
}

// Only the rules that read load effects of installed modules read the environments, so only their runs read what the
// last one took from them.
fn installed_modules(cache_dir: Option<&Path>, inputs: &[ProjectInputs], indexed: &[RunFile]) -> InstalledModules {
    cache_dir
        .filter(|_| inputs.iter().any(|project| !project.environments.is_empty()))
        .map_or_else(InstalledModules::default, |cache_dir| InstalledModules::open(cache_dir, run_files(indexed)))
}

// The passes of the linted files from their cached reports, when every one of them has its reports cached.
fn reused<T: Send>(
    indexed: &[RunFile],
    file_caches: &[Option<(&Cache, FileKey)>],
    reuse: &Reuse<'_, T>,
) -> Option<Vec<Vec<T>>> {
    let reused: Option<Vec<(usize, Vec<T>)>> = indexed
        .par_iter()
        .zip(file_caches)
        .filter(|(file, _)| file.linted)
        .map(|(file, cached)| {
            let (cache, key) = (*cached)?;
            Some((file.at, vec![reuse(file, cache, key)?]))
        })
        .collect();
    reused.map(in_file_order)
}

// The run's cache views, by the directory each serves, and each file's key by its position among the indexed files,
// which are sorted by project, unlike `RunFile::at`.
struct Opened<'c, V = Cache<'c>> {
    views: FxHashMap<&'c Path, V>,
    keys: Vec<Option<FileKey>>,
}

// As in Ruff, a file's cache is its package's, or its directory's outside a package.
fn file_cache<'c, V>(file: &RunFile, opened: &'c Opened<'c, V>, position: usize) -> Option<(&'c V, FileKey)> {
    let parent = file.path.parent().expect("a discovered file lies in a directory");
    Some((&opened.views[file.package.map_or(parent, PackageRoot::path)], opened.keys[position]?))
}

// Whether a linted file may defer an import, which alone gives the load-effect rules anything to look at: an unchanged
// file tells from its cache, any other from its source. `missing-lazy-module` may write the first `__lazy_modules__`
// of a file whose settings require one, and `up-type-checking-lazy-import` may make a guarded import lazy, and each
// leaves alone a module with load effects, so such files count too.
fn may_defer_any(indexed: &[RunFile], opened: Option<&Opened<Unrun>>, overlay: &Overlay) -> bool {
    indexed.par_iter().enumerate().filter(|(_, file)| file.linted).any(|(position, file)| {
        needs_load_facts(&file.settings, || {
            opened
                .and_then(|opened| file_cache(file, opened, position))
                .and_then(|(cache, key)| cache.deferral(file.path, key))
                .or_else(|| overlay.source(file.path).ok().map(|source| Deferral::of(&source)))
        })
    })
}

// Large files benefit most from a second use of the tree. Limit the total source bytes retained across the run.
fn retained_parses(indexed: &[RunFile], file_caches: &[Option<(&Cache, FileKey)>]) -> Vec<bool> {
    let mut sizes: Vec<_> = file_caches
        .iter()
        .enumerate()
        .filter_map(|(at, cache)| {
            let size = cache.as_ref()?.1.length;
            (indexed[at].linted && size > 48 * 1024).then_some((size, at))
        })
        .collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let mut retain = vec![false; indexed.len()];
    let mut budget = 8 * 1024 * 1024;
    for (size, at) in sizes {
        if size <= budget {
            retain[at] = true;
            budget -= size;
        }
    }
    retain
}

fn persist_views(views: Option<FxHashMap<&Path, Cache>>, ending: Ending) -> Result<()> {
    let Some(views) = views else {
        return Ok(());
    };
    views.into_values().collect::<Vec<_>>().into_par_iter().try_for_each(|cache| cache.persist(ending))
}

// The passes of the linted files, in the order the run lists them.
fn in_file_order<T>(mut passes: Vec<(usize, T)>) -> Vec<T> {
    passes.sort_unstable_by_key(|(at, _)| *at);
    passes.into_iter().map(|(_, pass)| pass).collect()
}

// What the files outside every nested project read, which the files of a nested project count as used by.
fn outer_names(indexed: &[RunFile], facts: &[Option<FileFacts>]) -> External {
    let mut external = External::default();
    for facts in
        indexed.iter().zip(facts).filter(|(file, _)| file.nested.is_none()).filter_map(|(_, facts)| facts.as_ref())
    {
        external.imported.extend(facts.imported_names().map(str::to_owned));
        external.read.extend(facts.read_names().map(str::to_owned));
        external.assigned.extend(facts.assigned_names().map(str::to_owned));
        external.opaque.extend(facts.doctests().map(str::to_owned));
        external.computed.extend(facts.computed_reads());
    }
    external
}

// The passes of a run's files, which are `None` when there is no Python file to check, and the paths the run names that
// do not exist, with the message each reports.
type Checked<T> = (Option<Vec<Vec<T>>>, Vec<(PathBuf, String)>);

pub(super) struct Plumbing<'a, T> {
    pub(super) cache_dir: Option<&'a Path>,
    pub(super) rewrote: Option<&'a Rewrite<'a, T>>,
    pub(super) reuse: Option<&'a Reuse<'a, T>>,
    pub(super) ending: Ending,
    pub(super) overlay: &'a Overlay,
    pub(super) cwd: &'a Path,
    pub(super) environments: &'a Environments,
}

impl<'a, T> Plumbing<'a, T> {
    pub(super) fn plain(ending: Ending, overlay: &'a Overlay, resolved: &'a Resolved) -> Self {
        Self {
            cache_dir: None,
            rewrote: None,
            reuse: None,
            ending,
            overlay,
            cwd: &resolved.cwd,
            environments: &resolved.environments,
        }
    }
}

// A check of a file's cached reports, given the file, its cache and its key, from which the run skips the index.
type Reuse<'a, T> = dyn Fn(&RunFile, &Cache, FileKey) -> Option<T> + Sync + 'a;

// Whether a pass rewrote a file, which a later round has to index again.
type Rewrite<'a, T> = dyn Fn(&T) -> bool + Sync + 'a;

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::{Ending, Overlay, Plumbing, for_each_file, resolved_of};

    // A file another process removes once a round rewrote it has no key to cache its next pass under and no facts to
    // index again, so the rounds go on without them.
    #[test]
    fn file_removed_once_rewritten_is_left_out_of_the_next_round() {
        let root = TempDir::new().expect("create a temporary directory");
        let module = root.path().join("module.py");
        fs::write(&module, "x = 1\n").expect("write the module");
        let cache_dir = root.path().join("cache");
        let cache_arg = cache_dir.to_string_lossy();
        let resolved = resolved_of(&["--isolated", "--cache-dir", &cache_arg]);
        let overlay = Overlay::default();
        let rewrote = |removed: &bool| *removed;
        let plumbing = Plumbing {
            cache_dir: Some(&cache_dir),
            rewrote: Some(&rewrote),
            ..Plumbing::plain(Ending::Drop, &overlay, &resolved)
        };
        let (passes, missing) = for_each_file(std::slice::from_ref(&module), &resolved, &plumbing, |file| {
            fs::remove_file(file.path).is_ok()
        })
        .expect("the run goes on");
        assert_eq!((passes, missing.is_empty(), module.exists()), (Some(vec![vec![true]]), true, false));
    }
}
