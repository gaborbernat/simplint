use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::lazy_kinds::{LazyDetector, LazyFamily};
use crate::lint::checker::Checker;
use crate::lint::registry::Rule;
use crate::project::{CallCause, Cause, Change, Doubt, UncertainCall};

use super::lazy_reports::{accepting, deferred_summary, listed_lines, located, report_deferred};
use super::lazy_targets::{reported_effects, reports};

pub fn uncertain_lazy_import(checker: &Checker) {
    report_deferred(checker, Rule::UncertainLazyImport, |module, seen| message(checker, module, seen));
}

fn message<'c>(
    checker: &Checker<'c>,
    module: &str,
    seen: &mut FxHashSet<(&'c Path, &'c UncertainCall)>,
) -> Option<String> {
    let calls = checker.project().uncertain_calls(module);
    if calls.is_empty() {
        return None;
    }
    let reported = side_effect_lines(checker, module);
    let kept: Vec<(&Path, &UncertainCall)> = calls
        .into_iter()
        .filter(|(path, call)| {
            reports(checker, Rule::UncertainLazyImport, detector(call), Some(&call.callee), module)
                && !reported.contains(&(*path, call.line))
        })
        .filter(|entry| seen.insert(*entry))
        .collect();
    let groups = grouped(&kept);
    (!groups.is_empty()).then(|| {
        let entries = groups.iter().map(|Group { path, call, count }| {
            let detail = if call.read { "method, read".to_owned() } else { call.family.to_string() };
            let at = located(path, call.line);
            let entry = accepting(detector(call), Some(&call.callee), module);
            let cause = call.cause.as_ref().map_or_else(String::new, |cause| format!("; {}", worded(cause)));
            match count {
                1 => format!("`{}` ({detail} at {at}{cause}) `{entry}`", call.callee),
                _ => format!("`{}` ({detail}, x{count}, first at {at}{cause}) `{entry}`", call.callee),
            }
        });
        let listed = listed_lines(Rule::UncertainLazyImport, module, entries, &kept, |(path, call)| {
            format!("{} {}: {}", located(path, call.line), call.family, describe(call))
        });
        let does = "runs code of other project modules not proven harmless";
        deferred_summary(Rule::UncertainLazyImport, module, does, &listed)
    })
}

// The lines `side-effect-lazy-import` reports of what the module's load runs, which this rule leaves to it. A method
// filling another module's container is no call this rule reports, so the other calls of its line stay.
fn side_effect_lines<'a>(checker: &Checker<'a>, module: &str) -> FxHashSet<(&'a Path, u32)> {
    if !checker.settings.rules.contains(Rule::SideEffectLazyImport) {
        return FxHashSet::default();
    }
    reported_effects(checker, module)
        .into_iter()
        .filter(|(_, effect)| !matches!(effect.change, Change::Fill { .. }))
        .map(|(path, effect)| (path, effect.line))
        .collect()
}

// A callee at its first line, with how many lines run it.
struct Group<'c> {
    path: &'c Path,
    call: &'c UncertainCall,
    count: usize,
}

// Each callee once; a callee run by several families, or found by several detectors, counts once each, as each group
// prints the entry that accepts it.
fn grouped<'c>(calls: &[(&'c Path, &'c UncertainCall)]) -> Vec<Group<'c>> {
    let mut groups: Vec<Group> = Vec::new();
    let mut positions: FxHashMap<(&str, LazyFamily, bool, Doubt), usize> = FxHashMap::default();
    for &(path, call) in calls {
        let key = (call.callee.as_str(), call.family, call.read, call.doubt);
        let position = *positions.entry(key).or_insert_with(|| {
            groups.push(Group { path, call, count: 0 });
            groups.len() - 1
        });
        groups[position].count += 1;
    }
    groups
}

// An unknown object, a module `__getattr__` and an unknown member read have their own detectors; the rest go by the
// family, the index giving a call of any family but a decorator, a subclass hook or a method the call family.
fn detector(call: &UncertainCall) -> LazyDetector {
    match (call.doubt, call.family) {
        (Doubt::Object, _) => LazyDetector::UnknownObject,
        (Doubt::Getattr, _) => LazyDetector::ModuleGetattr,
        (Doubt::UnknownRead, _) => LazyDetector::AttributeRead,
        (Doubt::Unsafe { .. }, LazyFamily::Decorator) => LazyDetector::UnsafeDecoratorCall,
        (Doubt::Unsafe { metaclass: true }, LazyFamily::SubclassHook) => LazyDetector::Metaclass,
        (Doubt::Unsafe { metaclass: false }, LazyFamily::SubclassHook) => LazyDetector::InitSubclass,
        (Doubt::Unsafe { .. }, LazyFamily::Method) => LazyDetector::UnsafeMethodCall,
        (Doubt::Unsafe { .. }, _) => LazyDetector::UnsafeFunctionCall,
        (Doubt::Unknown, LazyFamily::Decorator) => LazyDetector::UnknownDecoratorCall,
        (Doubt::Unknown, LazyFamily::SubclassHook) => LazyDetector::UnknownBase,
        (Doubt::Unknown, LazyFamily::Method) => LazyDetector::UnknownMethodCall,
        (Doubt::Unknown, _) => LazyDetector::UnknownFunctionCall,
        (Doubt::Unproven, LazyFamily::Decorator) => LazyDetector::UnprovenDecoratorCall,
        (Doubt::Unproven, LazyFamily::SubclassHook) => LazyDetector::UnprovenSubclassHook,
        (Doubt::Unproven, LazyFamily::Method) => LazyDetector::UnprovenMethodCall,
        (Doubt::Unproven, _) => LazyDetector::UnprovenFunctionCall,
    }
}

fn describe(call: &UncertainCall) -> String {
    let callee = &call.callee;
    match call.family {
        LazyFamily::Decorator => format!("decorates with `{callee}`"),
        LazyFamily::SubclassHook => format!("defining a subclass runs `{callee}`"),
        LazyFamily::Method if call.read => format!("reads `{callee}`"),
        _ => format!("calls `{callee}`"),
    }
}

fn worded(cause: &CallCause) -> String {
    match cause {
        CallCause::Unsafe(Cause::Changes { subject, call: false }) => format!("changes `{subject}`"),
        CallCause::Unsafe(Cause::Changes { subject, call: true }) => format!("calls a method of `{subject}`"),
        CallCause::Unsafe(Cause::Rebinds(name)) => format!("rebinds `{name}`"),
        CallCause::Unsafe(Cause::ProcessCall(function)) => format!("calls `{function}`"),
        CallCause::Unsafe(Cause::SharedArgument { function, subject }) => {
            format!("passes `{subject}` to `{function}`")
        }
        CallCause::Unsafe(Cause::LoadEffect { module, changes: Some(changes) }) => {
            format!("imports `{module}`, whose load changes `{changes}`")
        }
        CallCause::Unsafe(Cause::LoadEffect { module, changes: None }) => format!("imports `{module}`"),
        CallCause::Unsafe(Cause::Initializer) => "initializes an object it did not build".to_owned(),
        CallCause::Caches(name) => format!("fills `{name}` once"),
    }
}
