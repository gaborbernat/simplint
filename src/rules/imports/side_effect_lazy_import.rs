use std::collections::BTreeSet;
use std::path::Path;

use crate::lint::checker::Checker;
use crate::lint::registry::Rule;
use crate::project::{Change, Effect};

use super::lazy_reports::{accepting, deferred_summary, listed, located, report_deferred};
use super::lazy_targets::reported_effects;

pub fn side_effect_lazy_import(checker: &Checker) {
    report_deferred(checker, Rule::SideEffectLazyImport, |module, seen: &mut BTreeSet<(&Path, &Effect)>| {
        let mut effects = reported_effects(checker, module);
        effects.retain(|entry| seen.insert(*entry));
        message(module, effects)
    });
}

fn message(module: &str, effects: Vec<(&Path, &Effect)>) -> Option<String> {
    let effects: Vec<String> = effects
        .into_iter()
        .map(|(path, effect)| {
            let through = effect.through.as_ref().map_or_else(String::new, |through| {
                format!(" in `{}`, which the call at line {} runs", through.function, through.line)
            });
            format!(
                "{} `{}`: {}{through}",
                located(path, effect.line),
                accepting(effect.change.detector(), effect.change.subject(), module),
                describe(&effect.change)
            )
        })
        .collect();
    (!effects.is_empty()).then(|| {
        let listed = listed(Rule::SideEffectLazyImport, module, &effects);
        deferred_summary(Rule::SideEffectLazyImport, module, "changes shared state", &listed)
    })
}

fn describe(change: &Change) -> String {
    match change {
        Change::Write { place, delete: false } => format!("sets `{place}`"),
        Change::Write { place, delete: true } => format!("deletes `{place}`"),
        Change::Mutate { function, place } => format!("calls `{function}` on `{place}`, which sets its attributes"),
        Change::Fill { method, place } => format!("calls `{method}` on `{place}`, which changes it in place"),
        Change::SysModules => "uses `sys.modules`".to_owned(),
        Change::WalkSubclasses { receiver: Some(receiver) } => format!("calls `{receiver}.__subclasses__()`"),
        Change::WalkSubclasses { receiver: None } => "calls `__subclasses__()`".to_owned(),
        Change::Call { function } => format!("calls `{function}`"),
        Change::Registers { base, caller } => format!("subclasses `{base}`, whose `__subclasses__()` `{caller}` calls"),
        Change::Finalizer { class } => {
            format!("makes an instance of `{class}`, whose `__del__` runs when it is collected")
        }
        Change::StubOnlyNames => "declares public names the module never binds".to_owned(),
        Change::Raises { exception: Some(exception), .. } => format!("raises `{exception}`, which nothing catches"),
        Change::Raises { exception: None, bare: true } => "re-raises an exception nothing catches".to_owned(),
        Change::Raises { exception: None, bare: false } => "raises an exception nothing catches".to_owned(),
        Change::Asserts => "asserts a test that may fail, which nothing catches".to_owned(),
    }
}
