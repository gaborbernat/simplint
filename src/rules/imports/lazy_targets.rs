// What the lazy imports of a file defer: each import statement, the names of it that wait, and the modules those load,
// with the effects of those modules the settings report.
use std::path::Path;

use ruff_linter::registry::Rule as RuffRule;
use ruff_python_ast::{self as ast, Stmt};
use ruff_text_size::{Ranged, TextRange, TextSize};
use rustc_hash::FxHashSet;

use super::lazy_modules::{Declaration, Module, ModuleImport, declaration, module_imports};
use crate::lazy_kinds::LazyDetector;
use crate::lint::checker::Checker;
use crate::lint::registry::Rule;
use crate::project::Effect;
use crate::project::receivers::module_parts;
use crate::syntax::{is_lazy, is_within, module_and_packages};

// Each module a lazy import of the file defers, with the imported name it sits on: the imported module and each package
// that holds it, once per import statement, except a package of the importing file and a module the settings allow.
pub(super) fn deferred_modules<'c>(checker: &'c Checker) -> &'c [(TextRange, String)] {
    checker.state().lazy().deferred.get_or_init(|| {
        let importer = importer(checker);
        let mut deferred = Vec::new();
        for import in deferred_imports(checker) {
            let mut visited = FxHashSet::default();
            for site in &import.sites {
                // `from module import name` reads the name, which loads what `module` binds it lazily from.
                let behind = site.modules.iter().flat_map(|module| checker.project().loaded_by_reading(module));
                deferred.extend(
                    site.modules
                        .iter()
                        .map(String::as_str)
                        .chain(behind)
                        .filter(|module| !is_exempt(importer.as_deref(), module))
                        .filter(|module| visited.insert(*module))
                        .map(|module| (site.range, module.to_owned())),
                );
            }
        }
        deferred
    })
}

// Each import statement the file defers, with the names of it that wait for their first use.
pub(super) struct DeferredImport<'a> {
    pub(super) stmt: &'a Stmt,
    pub(super) sites: Vec<Site<'a>>,
}

pub(super) fn deferred_imports<'c, 'a>(checker: &'c Checker<'a>) -> &'c [DeferredImport<'a>] {
    checker.state().lazy().imports.get_or_init(|| {
        let module_path = checker.module_path();
        let listed = ListedModules::of(checker);
        // Ruff's TID254 reports a lazy import `ban-lazy` names, which leaves nothing for these rules to add.
        let ruff_bans = checker.settings.from_ruff.ruff_runs(RuffRule::LazyImportMismatch);
        module_imports(checker.body())
            .iter()
            .filter(|import| !import.dead && listed.may_defer(import))
            .map(|import| DeferredImport {
                stmt: import.stmt,
                sites: sites(import.stmt, module_path)
                    .into_iter()
                    .filter(|site| listed.defers(import, &site.key()) && !(ruff_bans && site.banned(checker)))
                    .collect(),
            })
            .filter(|import| !import.sites.is_empty())
            .collect()
    })
}

pub(super) fn reported_effects<'c>(checker: &Checker<'c>, module: &str) -> Vec<(&'c Path, &'c Effect)> {
    let mut effects = checker.project().load_effects(module);
    effects.retain(|(_, effect)| {
        reports(checker, Rule::SideEffectLazyImport, effect.change.detector(), effect.change.subject(), module)
    });
    effects
}

// Whether the filter setting leaves the rule to report what `detector` found on `subject` for `module`.
pub(super) fn reports(
    checker: &Checker,
    rule: Rule,
    detector: LazyDetector,
    subject: Option<&str>,
    module: &str,
) -> bool {
    checker.settings.project.knobs.filter_lazy_effects.reports(rule, detector, subject, module)
}

pub(super) fn importer(checker: &Checker) -> Option<String> {
    checker.module_path().map(|path| module_parts(path).join("."))
}

// The modules `__lazy_modules__` lists, and where the list starts.
struct ListedModules {
    listed: FxHashSet<Module>,
    start: Option<TextSize>,
}

impl ListedModules {
    fn of(checker: &Checker) -> Self {
        match declaration(checker) {
            Declaration::Listed(list) => Self {
                listed: list
                    .entries
                    .iter()
                    .filter(|entry| !entry.written_relative)
                    .map(|entry| entry.module.clone().resolve(checker.module_path()))
                    .collect(),
                start: Some(list.stmt.start()),
            },
            Declaration::Absent | Declaration::Unknown => Self { listed: FxHashSet::default(), start: None },
        }
    }

    // An import above the list has loaded before the list exists.
    fn may_defer(&self, import: &ModuleImport) -> bool {
        is_lazy(import.stmt) || import.governed && self.start.is_some_and(|start| import.stmt.start() > start)
    }

    fn defers(&self, import: &ModuleImport, key: &Module) -> bool {
        is_lazy(import.stmt) || self.listed.contains(key)
    }
}

// A package and the modules inside it have loaded before any of them runs its own imports.
pub(super) fn is_exempt(importer: Option<&str>, module: &str) -> bool {
    importer.is_some_and(|importer| is_within(importer, module))
}

// A name an import statement defers: the module `__lazy_modules__` compares, the member a `from` import takes from it,
// and the modules it loads, the deepest first.
pub(super) struct Site<'s> {
    pub(super) range: TextRange,
    pub(super) module: String,
    pub(super) member: Option<&'s str>,
    pub(super) modules: Vec<String>,
}

impl Site<'_> {
    pub(super) fn key(&self) -> Module {
        Module::Absolute(self.module.clone())
    }

    pub(super) fn banned(&self, checker: &Checker) -> bool {
        checker.settings.from_ruff.bans_lazy(&self.module, self.member)
    }
}

// Each name the import statement defers. A `from` import loads its source module and any name of it that is a
// submodule.
pub(super) fn sites<'s>(stmt: &'s Stmt, module_path: Option<&[String]>) -> Vec<Site<'s>> {
    // The import model holds only `import` and `from` statements.
    let Stmt::ImportFrom(ast::StmtImportFrom { module, names, level, .. }) = stmt else {
        return stmt
            .as_import_stmt()
            .into_iter()
            .flat_map(|import| &import.names)
            .map(|alias| Site {
                range: alias.name.range(),
                module: alias.name.to_string(),
                member: None,
                modules: module_and_packages(&alias.name).map(str::to_owned).collect(),
            })
            .collect();
    };
    let name = module.as_ref().map_or_else(String::new, ToString::to_string);
    let key = if *level == 0 { Module::Absolute(name) } else { Module::Relative { level: *level, name } };
    let Module::Absolute(source) = key.resolve(module_path) else {
        return Vec::new();
    };
    names
        .iter()
        .filter(|alias| alias.name.as_str() != "*")
        .map(|alias| {
            let submodule = format!("{source}.{}", alias.name);
            let modules = [submodule.as_str()].into_iter().chain(module_and_packages(&source)).map(str::to_owned);
            Site {
                range: alias.name.range(),
                module: source.clone(),
                member: Some(alias.name.as_str()),
                modules: modules.collect(),
            }
        })
        .collect()
}
