use itertools::Itertools;
use ruff_diagnostics::Fix;
use ruff_text_size::{Ranged, TextRange};
use rustc_hash::FxHashSet;

use super::lazy_modules::lazy_keyword_removal;
use super::lazy_reports::{accepting, listed, located, summary};
use super::lazy_targets::{DeferredImport, deferred_imports};
use super::order_scan::{
    Finding, KeyAccess, Namespace, NamespaceRead, OrderHazard, failure_hazards, import_hazards, order_scan,
    scoped_hazards,
};
use crate::lazy_kinds::LazyDetector;
use crate::lint::checker::Checker;
use crate::lint::registry::Rule;
use crate::project::IMPORT_HOOK;
use crate::syntax::is_lazy;

// What the module's code does that any deferred import may meet is reported once per detector, at the start of the
// file; what concerns some imports, by the names they bind or the modules they load, is reported on each of those.
pub fn order_dependent_lazy_import(checker: &Checker) {
    let imports = deferred_imports(checker);
    let Some(first) = imports.first() else {
        return;
    };
    let module_wide = &order_scan(checker).module_wide;
    let mut removals =
        imports.iter().filter(|import| is_lazy(import.stmt)).map(|import| lazy_keyword_removal(checker, import.stmt));
    let fix = removals.next().map(|removal| Fix::unsafe_edits(removal, removals));
    let imported = match imports.len() {
        1 => "This module's lazy import waits for its first use".to_owned(),
        count => format!("This module's {count} lazy imports wait for their first use"),
    } + ", and the module's own code depends on when that is";
    // What no one import stands for sits at the start of the file, so only a directive there or for the whole file
    // silences it, not one on a line that happens to hold the first import.
    for detector in module_wide.iter().map(|hazard| hazard.detector).unique() {
        let hazards: Vec<&OrderHazard> = module_wide.iter().filter(|hazard| hazard.detector == detector).collect();
        report(checker, (first, TextRange::default()), &imported, &hazards, fix.clone());
    }
    let reported_wide: FxHashSet<LazyDetector> = module_wide.iter().map(|hazard| hazard.detector).collect();
    for import in imports {
        let mut hazards = scoped_hazards(checker, import.stmt, &import.sites);
        hazards.retain(|hazard| !reported_wide.contains(&hazard.detector));
        hazards.extend(import_hazards(checker, import.stmt, &import.sites));
        let fix = || is_lazy(import.stmt).then(|| Fix::unsafe_edit(lazy_keyword_removal(checker, import.stmt)));
        if !hazards.is_empty() {
            let lead = "This import waits for its first use, and the module's own code depends on when that is";
            report(checker, (import, import.stmt.range()), lead, &hazards.iter().collect::<Vec<_>>(), fix());
        }
        let failures = failure_hazards(checker, &import.sites);
        if !failures.is_empty() {
            let lead = "This import waits for its first use, and so does the `ImportError` it may raise";
            report(checker, (import, import.stmt.range()), lead, &failures.iter().collect::<Vec<_>>(), fix());
        }
    }
}

fn report(
    checker: &Checker,
    (import, range): (&DeferredImport, TextRange),
    lead: &str,
    hazards: &[&OrderHazard],
    fix: Option<Fix>,
) {
    let own = &order_scan(checker).own;
    let entries: Vec<String> = hazards
        .iter()
        .map(|hazard| {
            let entry = accepting(hazard.detector, hazard.subject.as_deref(), hazard.blamed(own));
            match hazard.at {
                Some(at) => format!("line {} {} `{entry}`", checker.line_number(at), worded(&hazard.finding)),
                None => format!("{} `{entry}`", worded(&hazard.finding)),
            }
        })
        .collect();
    let listed = listed(Rule::OrderDependentLazyImport, &import.sites[0].module, &entries);
    let blamed = hazards.iter().map(|hazard| hazard.blamed(own)).unique();
    let message = summary(Rule::OrderDependentLazyImport, lead, &listed, blamed);
    checker.report_fix(Rule::OrderDependentLazyImport, range, message, fix, "Remove `lazy`");
}

fn worded(finding: &Finding) -> String {
    match finding {
        Finding::GuardedElsewhere { path, line, module } => format!(
            "{} imports `{module}` expecting `ImportError`; this lazy import raises it at first use instead",
            located(path, *line)
        ),
        Finding::GuardedByImporter { path, line, module } => format!(
            "{} imports `{module}` expecting `ImportError`; this lazy import no longer raises there",
            located(path, *line)
        ),
        Finding::Shadows { member } => {
            format!("binds `{member}`, which this import then gets in place of the submodule")
        }
        Finding::UsesSubmoduleName { name, submodule, deleted } => {
            format!("{} `{name}`, which only loading `{submodule}` binds", if *deleted { "deletes" } else { "reads" })
        }
        Finding::BindsSubmoduleName { bound, submodule } => {
            format!("binds `{bound}`, which loading `{submodule}` replaces with the module")
        }
        Finding::SysModules => "uses `sys.modules` beyond a literal key, so it may see any module".to_owned(),
        Finding::SysModulesKey { name, access: KeyAccess::Read } => format!("reads `{name}` from `sys.modules`"),
        Finding::SysModulesKey { name, access: KeyAccess::Probe } => format!("tests for `{name}` in `sys.modules`"),
        Finding::SysModulesKey { name, access: KeyAccess::Write } => {
            format!("changes the `{name}` entry of `sys.modules`")
        }
        Finding::RunsCode { builtin, any: false } => format!("calls `{builtin}` on code that reads this name"),
        Finding::RunsCode { builtin, any: true } => format!("calls `{builtin}` on code that may read any name"),
        Finding::WalksSubclasses { shown, any: false } => {
            format!("calls `{shown}.__subclasses__()`, which misses the subclasses this import defines")
        }
        Finding::WalksSubclasses { shown, any: true } => {
            format!("calls `{shown}.__subclasses__()`, whose subclasses any import may define")
        }
        Finding::Finalizer { path, any: false } => format!("defines `{path}.__del__`, which reads this name"),
        Finding::Finalizer { path, any: true } => {
            format!("defines `{path}.__del__`, which calls code that may read any name")
        }
        Finding::Chroot { function } => format!("uses `{function}`, which can move any module out of reach"),
        Finding::ImportHook { deleted } => format!(
            "{} `{IMPORT_HOOK}`, which each deferred import calls when it loads",
            if *deleted { "deletes" } else { "sets" }
        ),
        Finding::Namespace { construct, read } => {
            let construct = match construct {
                Namespace::Call(builtin) => format!("`{builtin}()`"),
                Namespace::VarsOfModule => "`vars()` on the module".to_owned(),
                Namespace::ModuleDict => "the module's `__dict__`".to_owned(),
                Namespace::Globals(text) => format!("`{text}`"),
            };
            match read {
                NamespaceRead::Named => format!("reads this name through {construct}"),
                NamespaceRead::Computed => format!("reads {construct} by a computed key, which may be any lazy name"),
                NamespaceRead::Whole => format!("uses {construct} as a whole, which holds every lazy name"),
            }
        }
    }
}
