// How the lazy import rules word what they report: the entries they list, where each sits, and the filter entries that
// accept one or all of them.
use std::path::Path;

use itertools::Itertools;
use ruff_text_size::TextRange;
use rustc_hash::FxHashMap;

use super::lazy_targets::deferred_modules;
use crate::lazy_kinds::LazyDetector;
use crate::lint::checker::Checker;
use crate::lint::registry::Rule;
use crate::lint::relative_path;
use crate::settings::LazyFilter;

const LISTED_EFFECTS: usize = 5;

// Reports what `message` makes of each module an import line defers. A line lists each entry once, though several
// modules it defers load the file that makes it, so `message` keeps in `shown` what the line has shown already.
pub(super) fn report_deferred<S: Default>(
    checker: &Checker,
    rule: Rule,
    mut message: impl FnMut(&str, &mut S) -> Option<String>,
) {
    let mut shown: FxHashMap<TextRange, S> = FxHashMap::default();
    for (range, module) in deferred_modules(checker) {
        if let Some(message) = message(module, shown.entry(*range).or_default()) {
            checker.report(rule, *range, message);
        }
    }
}

// A message: what the report found, the entries it lists, and the filter entries that accept everything it lists, one
// per module blamed.
pub(super) fn summary<'m>(rule: Rule, lead: &str, listed: &str, blamed: impl IntoIterator<Item = &'m str>) -> String {
    let entries = blamed.into_iter().map(|module| format!("`{}`", LazyFilter::ignoring(rule, module))).join(", ");
    format!("{lead}: {listed}; accept all with {entries}")
}

// The message of a report on what the load of `module`, which a lazy import defers, `does`.
pub(super) fn deferred_summary(rule: Rule, module: &str, does: &str, listed: &str) -> String {
    let lead = format!("`{module}` {does} while it loads, which this lazy import defers to its first use");
    summary(rule, &lead, listed, [module])
}

// Where a listed entry sits, as a message prints it.
pub(super) fn located(path: &Path, line: u32) -> String {
    format!("`{}:{line}`", relative_path(path))
}

// The filter entry that ignores one thing a report lists, to paste into the setting: what `detector` found on `subject`
// for `module`. Each glob matches its name alone, with `?` standing for a `:`, which would end the field, and for a
// brace, which the setting refuses even escaped.
pub(super) fn accepting(detector: LazyDetector, subject: Option<&str>, module: &str) -> String {
    let glob = |name: &str| name.split([':', '{', '}']).map(globset::escape).collect::<Vec<_>>().join("?");
    format!("ignore:{}:{detector}:{}", subject.map_or_else(String::new, glob), glob(module))
}

pub(super) fn listed(rule: Rule, module: &str, entries: &[String]) -> String {
    listed_lines(rule, module, entries.iter().cloned(), entries, String::clone)
}

// The first entries, then how many more there are, so a message stays short on a module with many; verbose output
// lists every line when the entries leave some out. Only the entries listed are worded.
pub(super) fn listed_lines<T>(
    rule: Rule,
    module: &str,
    entries: impl ExactSizeIterator<Item = String>,
    lines: &[T],
    line: impl Fn(&T) -> String,
) -> String {
    let count = entries.len();
    let more = count.saturating_sub(LISTED_EFFECTS);
    if (more > 0 || count != lines.len()) && log::log_enabled!(log::Level::Debug) {
        log::debug!("{} `{module}` while it loads: {}", rule.code(), lines.iter().map(line).join("; "));
    }
    let listed = entries.take(LISTED_EFFECTS).join("; ");
    if more == 0 { listed } else { format!("{listed} (+{more} more)") }
}

#[cfg(test)]
mod tests {
    use test_case::test_case;

    use super::accepting;
    use crate::lazy_kinds::LazyDetector;
    use crate::lint::registry::Rule;
    use crate::settings::{LazyFilter, LazyFilterEntry};

    // The near miss is what the subject's characters, read as a glob, would match too.
    #[test_case(
        LazyDetector::ProcessCall, (Some("atexit.register"), "pkg.plugin"), (Some("atexit.registers"), "pkg.plugin"),
        "ignore:atexit.register:process-call:pkg.plugin"
        ; "subject"
    )]
    #[test_case(
        LazyDetector::ExecCall, (None, "pkg"), (None, "pkg.inner"), "ignore::exec-call:pkg"
        ; "no_subject"
    )]
    #[test_case(
        LazyDetector::UnsafeFunctionCall,
        (Some("pkg.ITEMS.copy()[0].append"), "pkg.target"),
        (Some("pkg.ITEMS.copy()0.append"), "pkg.target"),
        "ignore:pkg.ITEMS.copy()[[]0[]].append:unsafe-function-call:pkg.target"
        ; "brackets"
    )]
    #[test_case(
        LazyDetector::UnsafeMethodCall, (Some("pkg.*{a,b}?"), "pkg.target"), (Some("pkg.xa_"), "pkg.target"),
        "ignore:pkg.[*]?a,b?[?]:unsafe-method-call:pkg.target"
        ; "glob_characters"
    )]
    #[test_case(
        LazyDetector::UnsafeFunctionCall, (Some("pkg.f:g"), "pkg.target"), (Some("pkg.fg"), "pkg.target"),
        "ignore:pkg.f?g:unsafe-function-call:pkg.target"
        ; "colon"
    )]
    fn the_printed_entry_ignores_what_it_names_alone(
        detector: LazyDetector,
        named: (Option<&str>, &str),
        near: (Option<&str>, &str),
        printed: &str,
    ) {
        let entry = accepting(detector, named.0, named.1);
        let filter = LazyFilter::new(vec![LazyFilterEntry::try_from(entry.clone()).expect("a valid entry")]);
        let reports = |(subject, module): (Option<&str>, &str)| {
            filter.reports(Rule::UncertainLazyImport, detector, subject, module)
        };
        assert_eq!((entry.as_str(), reports(named), reports(near)), (printed, false, true));
    }
}
