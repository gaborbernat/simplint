use ruff_python_ast::Stmt;

use super::lazy_modules::Module;
use super::lazy_targets::{Site, importer, is_exempt, reported_effects, sites};
use super::order_scan::{failure_hazards, import_hazards, order_scan, scoped_hazards};
use crate::lint::checker::Checker;

// Whether making `stmt` lazy, or only its imports of `key` when given, would defer what must stay eager: a module
// `side-effect-lazy-import` reports, as it would once the import is lazy, one Ruff's `ban-lazy` names, whether or not
// TID254 runs, since the project said it must not be lazy, or one whose load `order-dependent-lazy-import` shows the
// module's own code depends on.
pub(super) fn stays_eager(checker: &Checker, stmt: &Stmt, key: Option<&Module>) -> bool {
    let importer = importer(checker);
    let module_path = checker.module_path();
    let key = key.cloned().map(|key| key.resolve(module_path));
    let sites: Vec<Site> =
        sites(stmt, module_path).into_iter().filter(|site| key.as_ref().is_none_or(|key| site.key() == *key)).collect();
    sites.iter().any(|site| {
        site.banned(checker)
            || site
                .modules
                .iter()
                .any(|module| !is_exempt(importer.as_deref(), module) && !reported_effects(checker, module).is_empty())
    }) || is_order_dependent(checker, stmt, &sites)
}

// Whether something in the module would see the difference were `stmt` to defer `sites`, which the settings report.
fn is_order_dependent(checker: &Checker, stmt: &Stmt, sites: &[Site]) -> bool {
    !order_scan(checker).module_wide.is_empty()
        || !scoped_hazards(checker, stmt, sites).is_empty()
        || !import_hazards(checker, stmt, sites).is_empty()
        || !failure_hazards(checker, sites).is_empty()
}
