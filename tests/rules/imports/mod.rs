// A file that tests one lazy-import rule starts with the rule's name, then its topic; `effects_filter`, `lazy_tiers`
// and `own_reads` test what the rules share, and `fixtures` holds what more than one file builds projects from.
mod cases;
mod effects_filter;
mod fixtures;
mod lazy_tiers;
mod module_imports;
mod order_dependent_lazy_import;
mod other_rules;
mod own_reads;
mod private_import_path;
mod side_effect_lazy_import_loads;
mod side_effect_lazy_import_reports;
mod uncertain_lazy_import_bodies;
mod uncertain_lazy_import_calls;
mod uncertain_lazy_import_classes;
mod uncertain_lazy_import_values;

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use test_case::test_case;

use crate::common;
use crate::common::LAZY_PYPROJECT;

#[test_case("future-annotations", "future_annotations.py", None ; "future_annotations")]
#[test_case("future-annotations", "future_annotations.py", Some("py310") ; "future_annotations_py310")]
#[test_case("future-annotations", "future_annotations_checking.py", None ; "future_annotations_type_checking")]
#[test_case("future-annotations", "future_annotations_joined.py", None ; "future_annotations_joined_statement")]
#[test_case("future-annotations", "future_annotations_class_bindings.py", None ; "future_annotations_class_bindings")]
#[test_case("future-annotations", "future_annotations_class_shadow.py", None ; "future_annotations_class_shadow")]
#[test_case("future-annotations", "future_annotations_quoted_union.py", None ; "future_annotations_quoted_union")]
#[test_case(
    "future-annotations", "future_annotations_quoted_union_right.py", None
    ; "future_annotations_quoted_union_right"
)]
#[test_case("future-annotations", "future_annotations_guarded_import.py", None ; "future_annotations_guarded_import")]
#[test_case("future-annotations", "future_annotations_comments.py", None ; "future_annotations_comments")]
#[test_case(
    "future-annotations", "future_annotations_trailing_comment.py", None
    ; "future_annotations_trailing_comment"
)]
#[test_case("import-cycle", "import_cycle.py", None ; "import_cycle")]
#[test_case("import-cycle", "import_cycle_partner.py", None ; "import_cycle_partner")]
#[test_case("import-cycle", "import_cycle_ring_a.py", None ; "import_cycle_ring")]
#[test_case("import-cycle", "import_cycle_chord_a.py", None ; "import_cycle_chord")]
#[test_case("import-cycle", "import_cycle_exceptions.py", None ; "import_cycle_exceptions")]
#[test_case("import-cycle", "import_cycle_lazy.py", Some("py315") ; "import_cycle_lazy")]
#[test_case("import-cycle", "import_cycle_pkg/core.py", None ; "import_cycle_package")]
#[test_case("import-cycle", "import_cycle_dead.py", None ; "import_cycle_dead")]
#[test_case("import-cycle", "import_cycle_platform.py", None ; "import_cycle_platform")]
#[test_case("import-cycle", "import_cycle_platform_partner.py", None ; "import_cycle_platform_partner")]
#[test_case("import-cycle", "test_import_cycle_fixture.py", None ; "import_cycle_test_module")]
#[test_case("absolute-sibling-import", "package/sub/module.py", None ; "absolute_sibling_import")]
#[test_case("absolute-sibling-import", "package/__init__.py", None ; "absolute_sibling_import_init")]
#[test_case("absolute-sibling-import", "package/sub/script.py", None ; "absolute_sibling_import_script")]
#[test_case("absolute-sibling-import", "package/sub/channel_exec.py", None ; "absolute_sibling_import_channel_exec")]
#[test_case("absolute-sibling-import", "package/sub/remote_worker.py", None ; "absolute_sibling_import_remote_worker")]
#[test_case(
    "absolute-sibling-import", "package/sub/reversed_guard.py", None
    ; "absolute_sibling_import_reversed_guard"
)]
#[test_case(
    "absolute-sibling-import", "multiline_module_docstring_ok.py", None ; "absolute_sibling_import_outside_package"
)]
#[test_case("module-attribute-import", "writers/module_fix.py", None ; "module_attribute_import_fix")]
#[test_case("module-attribute-import", "writers/module_alias.py", None ; "module_attribute_import_alias")]
#[test_case(
    "module-attribute-import", "writers/module_mixed.py", None
    ; "module_attribute_import_store_leaves_other_names"
)]
#[test_case("module-attribute-import", "writers/module_undefined.py", None ; "module_attribute_import_undefined")]
#[test_case("module-attribute-import", "writers/module_value.py", None ; "module_attribute_import_value")]
#[test_case("module-attribute-import", "writers/module_type_param.py", None ; "module_attribute_import_type_param")]
#[test_case("module-attribute-import", "writers/module_parameter.py", None ; "module_attribute_import_parameter")]
#[test_case("module-attribute-import", "writers/module_shadowed.py", None ; "module_attribute_import_shadowed")]
#[test_case("module-attribute-import", "writers/module_clash.py", None ; "module_attribute_import_clash")]
#[test_case("module-attribute-import", "writers/module_rebound.py", None ; "module_attribute_import_rebound")]
#[test_case("module-attribute-import", "writers/module_dunder.py", None ; "module_attribute_import_dunder")]
#[test_case("module-attribute-import", "writers/module_third_party.py", None ; "module_attribute_import_third_party")]
#[test_case("module-attribute-import", "writers/module_patched.py", None ; "module_attribute_import_patched")]
#[test_case("module-attribute-import", "writers/module_lazy.py", Some("py315") ; "module_attribute_import_lazy")]
#[test_case("module-attribute-import", "writers/module_computed.py", None ; "module_attribute_import_computed_write")]
#[test_case(
    "module-attribute-import", "writers/module_function_import.py", None
    ; "module_attribute_import_function_import"
)]
#[test_case(
    "module-attribute-import", "writers/module_branch_imports.py", None
    ; "module_attribute_import_branch_imports"
)]
#[test_case(
    "module-attribute-import", "writers/module_bound_elsewhere.py", None
    ; "module_attribute_import_bound_elsewhere"
)]
#[test_case("module-attribute-import", "writers/module_builtin_name.py", None ; "module_attribute_import_builtin_name")]
#[test_case("dependency-import-guard", "dependency_import_guard.py", None ; "dependency_import_guard")]
#[test_case("dependency-import-guard", "dependency_import_guard.py", Some("py310") ; "dependency_import_guard_py310")]
#[test_case(
    "dependency-import-guard", "dependency_import_guard_optional.py", None
    ; "dependency_import_guard_optional"
)]
#[test_case(
    "dependency-import-guard", "dependency_import_guard_function.py", None
    ; "dependency_import_guard_function"
)]
#[test_case("up-backport-import", "up_backport_import.py", Some("py311") ; "backport_import")]
#[test_case("up-backport-import", "up_backport_import.py", Some("py310") ; "backport_import_py310")]
#[test_case("up-backport-import", "up_backport_import_single.py", Some("py311") ; "backport_import_single")]
#[test_case("up-backport-import", "up_backport_import_inline.py", Some("py311") ; "backport_import_inline")]
#[test_case(
    "up-type-checking-lazy-import", "up_type_checking_lazy_import.py", Some("py315")
    ; "type_checking_lazy_import"
)]
#[test_case(
    "up-type-checking-lazy-import", "up_type_checking_lazy_import.py", None
    ; "type_checking_lazy_import_py314"
)]
#[test_case(
    "up-type-checking-lazy-import", "up_type_checking_lazy_import_shared.py", Some("py315")
    ; "type_checking_lazy_import_shared"
)]
#[test_case(
    "up-type-checking-lazy-import", "up_type_checking_lazy_import_attribute.py", Some("py315")
    ; "type_checking_lazy_import_attribute"
)]
#[test_case(
    "up-type-checking-lazy-import", "up_type_checking_lazy_import_comment.py", Some("py315")
    ; "type_checking_lazy_import_comment"
)]
#[test_case(
    "up-type-checking-lazy-import", "up_type_checking_lazy_import_typeshed.py", Some("py315")
    ; "type_checking_lazy_import_typeshed"
)]
#[test_case(
    "up-type-checking-lazy-import", "up_type_checking_lazy_import_inline.py", Some("py315")
    ; "type_checking_lazy_import_inline"
)]
#[test_case(
    "up-type-checking-lazy-import", "up_type_checking_lazy_import_ignored.py", Some("py315")
    ; "type_checking_lazy_import_ignored"
)]
#[test_case(
    "up-type-checking-lazy-import", "up_type_checking_lazy_import_module.py", Some("py315")
    ; "type_checking_lazy_import_module"
)]
#[test_case(
    "up-type-checking-lazy-import", "up_type_checking_lazy_import_typeshed_module.py", Some("py315")
    ; "type_checking_lazy_import_typeshed_module"
)]
#[test_case(
    "up-type-checking-lazy-import", "up_type_checking_lazy_import_already_lazy.py", Some("py315")
    ; "type_checking_lazy_import_already_lazy"
)]
#[test_case("up-lazy-modules-list", "up_lazy_modules_list.py", Some("py315") ; "lazy_modules_list")]
#[test_case("up-lazy-modules-list", "up_lazy_modules_list.py", None ; "lazy_modules_list_py314")]
#[test_case("up-lazy-modules-list", "up_lazy_modules_list_partial.py", Some("py315") ; "lazy_modules_list_partial")]
#[test_case("up-lazy-modules-list", "up_lazy_modules_list_mixed.py", Some("py315") ; "lazy_modules_list_mixed")]
#[test_case(
    "up-lazy-modules-list", "up_lazy_modules_list_nonliteral.py", Some("py315")
    ; "lazy_modules_list_nonliteral"
)]
#[test_case(
    "up-lazy-modules-list", "up_lazy_modules_list_comprehension.py", Some("py315")
    ; "lazy_modules_list_comprehension"
)]
#[test_case("up-lazy-modules-list", "up_lazy_modules_list_guarded.py", Some("py315") ; "lazy_modules_list_guarded")]
#[test_case("up-lazy-modules-list", "up_lazy_modules_list_inline.py", Some("py315") ; "lazy_modules_list_inline")]
#[test_case("up-lazy-modules-list", "up_lazy_modules_list_tuple.py", Some("py315") ; "lazy_modules_list_tuple")]
#[test_case("up-lazy-modules-list", "up_lazy_modules_list_set.py", Some("py315") ; "lazy_modules_list_set")]
#[test_case("up-lazy-modules-list", "up_lazy_modules_list_nested.py", Some("py315") ; "lazy_modules_list_nested")]
#[test_case("up-lazy-modules-list", "up_lazy_modules_list_lazy.py", Some("py315") ; "lazy_modules_list_already_lazy")]
#[test_case("missing-lazy-module", "missing_lazy_module.py", None ; "missing_lazy_module")]
#[test_case("missing-lazy-module", "missing_lazy_module.py", Some("py315") ; "missing_lazy_module_py315")]
#[test_case("missing-lazy-module", "missing_lazy_module_pkg/consumer.py", None ; "missing_lazy_module_package")]
#[test_case("missing-lazy-module", "missing_lazy_module_pkg/sub/tool.py", None ; "missing_lazy_module_parent")]
#[test_case(
    "missing-lazy-module", "missing_lazy_module_pkg/widget.py", None
    ; "missing_lazy_module_package_used_while_loading"
)]
#[test_case("missing-lazy-module", "missing_lazy_module_unsorted.py", None ; "missing_lazy_module_unsorted")]
#[test_case("missing-lazy-module", "missing_lazy_module_comments.py", None ; "missing_lazy_module_comments")]
#[test_case(
    "missing-lazy-module", "missing_lazy_module_own_line_comment.py", None
    ; "missing_lazy_module_own_line_comment"
)]
#[test_case("missing-lazy-module", "missing_lazy_module_dynamic.py", None ; "missing_lazy_module_dynamic")]
#[test_case("missing-lazy-module", "missing_lazy_module_bare_tuple.py", None ; "missing_lazy_module_bare_tuple")]
#[test_case("missing-lazy-module", "missing_lazy_module_wide.py", None ; "missing_lazy_module_wide")]
#[test_case("missing-lazy-module", "missing_lazy_module_absent.py", None ; "missing_lazy_module_absent")]
#[test_case("missing-lazy-module", "missing_lazy_module_above_list.py", None ; "missing_lazy_module_above_list")]
#[test_case("missing-lazy-module", "missing_lazy_module_load_paths.py", None ; "missing_lazy_module_load_paths")]
#[test_case(
    "ineffective-lazy-declaration", "ineffective_lazy_declaration_late_future.py", None
    ; "ineffective_lazy_declaration_late_future"
)]
#[test_case("up-lazy-modules-list", "up_lazy_modules_list_above.py", Some("py315") ; "lazy_modules_list_above_import")]
#[test_case("unsorted-lazy-modules", "unsorted_lazy_modules.py", None ; "unsorted_lazy_modules")]
#[test_case("unsorted-lazy-modules", "unsorted_lazy_modules_sorted.py", None ; "unsorted_lazy_modules_sorted")]
#[test_case("unsorted-lazy-modules", "unsorted_lazy_modules_exploded.py", None ; "unsorted_lazy_modules_exploded")]
#[test_case(
    "unsorted-lazy-modules", "unsorted_lazy_modules_inner_comment.py", None
    ; "unsorted_lazy_modules_inner_comment"
)]
#[test_case("unsorted-lazy-modules", "unsorted_lazy_modules_bare_tuple.py", None ; "unsorted_lazy_modules_bare_tuple")]
#[test_case("unsorted-lazy-modules", "unsorted_lazy_modules_set.py", None ; "unsorted_lazy_modules_set")]
#[test_case("unsorted-lazy-modules", "unsorted_lazy_modules_single.py", None ; "unsorted_lazy_modules_single")]
#[test_case("ineffective-lazy-declaration", "ineffective_lazy_declaration.py", None ; "ineffective_lazy_declaration")]
#[test_case(
    "ineffective-lazy-declaration", "ineffective_lazy_declaration_inner_comment.py", None
    ; "ineffective_lazy_declaration_inner_comment"
)]
#[test_case(
    "ineffective-lazy-declaration", "ineffective_lazy_declaration_late.py", None
    ; "ineffective_lazy_declaration_late"
)]
#[test_case(
    "ineffective-lazy-declaration", "ineffective_lazy_declaration_late_commented.py", None
    ; "ineffective_lazy_declaration_late_commented"
)]
#[test_case(
    "ineffective-lazy-declaration", "ineffective_lazy_declaration_late_shared_line.py", None
    ; "ineffective_lazy_declaration_late_shared_line"
)]
#[test_case(
    "ineffective-lazy-declaration", "ineffective_lazy_declaration_lazy.py", Some("py315")
    ; "ineffective_lazy_declaration_lazy"
)]
#[test_case(
    "ineffective-lazy-declaration", "ineffective_lazy_declaration_pkg/sub/tool.py", None
    ; "ineffective_lazy_declaration_package"
)]
#[test_case(
    "ineffective-lazy-declaration", "ineffective_lazy_declaration_pkg/sub/other.py", Some("py315")
    ; "ineffective_lazy_declaration_package_lazy"
)]
#[test_case(
    "ineffective-lazy-declaration", "ineffective_lazy_declaration_toplevel.py", None
    ; "ineffective_lazy_declaration_toplevel"
)]
#[test_case("suppressed-lazy-import", "suppressed_lazy_import.py", Some("py315") ; "suppressed_lazy_import")]
#[test_case(
    "suppressed-lazy-import", "suppressed_lazy_import_comment.py", None
    ; "suppressed_lazy_import_comment"
)]
#[test_case(
    "suppressed-lazy-import", "suppressed_lazy_import_shadowed.py", Some("py315")
    ; "suppressed_lazy_import_shadowed"
)]
#[test_case("side-effect-lazy-import", "side_effect_lazy_import.py", Some("py315") ; "side_effect_lazy_import")]
#[test_case("uncertain-lazy-import", "uncertain_lazy_import.py", Some("py315") ; "uncertain_lazy_import")]
#[test_case(
    "order-dependent-lazy-import", "order_dependent_lazy_import.py", Some("py315")
    ; "order_dependent_lazy_import"
)]
fn rule(rule: &str, fixture: &str, target_version: Option<&str>) {
    common::assert_rule_snapshot(rule, fixture, target_version.unwrap_or("py314"));
}

fn side_effects(root: &Path, args: &[&str]) -> Vec<String> {
    lazy_reports(root, "SMP318", args)
}

// Each report of the selected rules, with the entry of each item it lists replaced by its detector, or left out of an
// `order-dependent-lazy-import` item, so a test reads the items and what found them;
// `every_listed_entry_accepts_exactly_its_item` checks the entries.
fn lazy_reports(root: &Path, codes: &str, args: &[&str]) -> Vec<String> {
    printed_lazy_reports(root, codes, args).iter().map(|report| without_item_entries(report)).collect()
}

fn without_item_entries(report: &str) -> String {
    let keeps_detectors = !report.contains("`ignore::SMP320:");
    let mut kept = String::new();
    let mut rest = report;
    while let Some(start) = rest.find(" `ignore:") {
        let (before, entry) = rest.split_at(start);
        let end = entry[2..].find('`').expect("a closed entry") + 3;
        kept.push_str(before);
        match entry[2..end - 1].split(':').nth(2).expect("an entry with a kind") {
            rule if rule.starts_with("SMP") => kept.push_str(&entry[..end]),
            detector if keeps_detectors => kept.extend([" ", detector]),
            _ => {}
        }
        rest = &entry[end..];
    }
    kept + rest
}

// The tests ask what the analysis finds, so they report every tier, unless the project sets the filter itself, as one
// checking the default does.
fn every_tier(root: &Path) -> Vec<&'static str> {
    static SETTING: LazyLock<String> = LazyLock::new(|| format!("imports.filter-lazy-effects = [{EVERY_TIER}]"));
    let filtered = fs::read_to_string(root.join("pyproject.toml"))
        .is_ok_and(|pyproject| pyproject.contains("filter-lazy-effects"));
    if filtered { Vec::new() } else { vec!["--config", SETTING.as_str()] }
}

// The entries that turn on the tiers and the detectors the default leaves off, which a filter of a test's own starts
// with.
const EVERY_TIER: &str = "\"error::unproven\", \"error::unknown\", \"error::shared-random\", \"error::assertion\"";

fn lazy_diagnostics(root: &Path, codes: &str, args: &[&str]) -> Vec<serde_json::Value> {
    common::json(root, &[&["check", "--select", codes, "--output-format", "json"][..], args].concat())
}

// Each report of the selected rules as `row message`, where the row is that of the import it is on, with `/` between
// path parts.
fn lazy_rows(root: &Path, codes: &str, args: &[&str]) -> Vec<String> {
    lazy_diagnostics(root, codes, args)
        .iter()
        .map(|diagnostic| {
            format!("{} {}", diagnostic["location"]["row"], common::text(&diagnostic["message"]))
                .replace(std::path::MAIN_SEPARATOR, "/")
        })
        .collect()
}

// Each report of the selected rules as `file:row:column-row:column message`, with `/` between path parts.
fn printed_lazy_reports(root: &Path, codes: &str, args: &[&str]) -> Vec<String> {
    let diagnostics = lazy_diagnostics(root, codes, &[&every_tier(root), args].concat());
    let root = common::canonical(root);
    diagnostics
        .iter()
        .map(|diagnostic| {
            let file = Path::new(common::text(&diagnostic["filename"])).strip_prefix(&root).expect("a project file");
            let (start, end) = (&diagnostic["location"], &diagnostic["end_location"]);
            let message = common::text(&diagnostic["message"]);
            let (row, column, end_row, end_column) = (&start["row"], &start["column"], &end["row"], &end["column"]);
            format!("{}:{row}:{column}-{end_row}:{end_column} {message}", file.display())
                .replace(std::path::MAIN_SEPARATOR, "/")
        })
        .collect()
}

fn side_effects_of(files: &[(&str, &str)]) -> Vec<String> {
    let root = common::project(&[&[("pyproject.toml", LAZY_PYPROJECT)], files].concat());
    side_effects(root.path(), &["--no-cache"])
}

// Where the first line of `pkg/main.py` lazily imports a module with a ten-character name, such as `LAZY_MAIN` does.
const AT_MAIN: &str = "pkg/main.py:1:13-1:23";
const LAZY_MAIN: (&str, &str) = ("pkg/main.py", "lazy import pkg.target\n");

fn deferred(at: &str, module: &str, effects: &str) -> String {
    format!("{at} {}", common::deferred_message(module, effects))
}

fn deferred_target(effects: &str) -> String {
    deferred(AT_MAIN, "pkg.target", effects)
}

fn uncertain_of(settings: &str, codes: &str, files: &[(&str, &str)]) -> Vec<String> {
    let pyproject = format!("{LAZY_PYPROJECT}\n{settings}");
    let root = common::project(&[&[("pyproject.toml", pyproject.as_str())], files].concat());
    lazy_reports(root.path(), codes, &["--no-cache"])
}

fn uncertain(at: &str, module: &str, effects: &str) -> String {
    let effects = items(effects).into_iter().map(with_detector).collect::<Vec<_>>().join("; ");
    format!("{at} {}", common::uncertain_message(module, &effects))
}

fn uncertain_target(effects: &str) -> String {
    uncertain(AT_MAIN, "pkg.target", effects)
}

// Each item of an `uncertain-lazy-import` report, split at the `; ` that ends it, which no parenthesis holds.
fn items(effects: &str) -> Vec<&str> {
    let mut depth = 0_u32;
    let mut start = 0;
    let mut found = Vec::new();
    for (at, character) in effects.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => depth -= 1,
            ';' if depth == 0 => {
                found.push(&effects[start..at]);
                start = at + 2;
            }
            _ => {}
        }
    }
    found.push(&effects[start..]);
    found
}

// An item with its detector: one written after it, or else the one its family and cause name. A cause other than
// filling a name once makes it unsafe; no cause leaves it unknown.
fn with_detector(item: &str) -> String {
    let Some(described) = item.strip_suffix(')') else { return item.to_owned() };
    let (callee, detail) = described.split_once(" (").expect("an item names its callee");
    let cause = detail.split_once("; ").map(|(_, cause)| cause);
    let tier = match cause {
        None => "unknown",
        Some(cause) if cause.starts_with("fills ") => "unproven",
        Some(_) => "unsafe",
    };
    let detector = match (tier, detail.split([' ', ',']).next().expect("an item names its family")) {
        ("unsafe", "subclass-hook") if callee.ends_with(".__init_subclass__`") => "init-subclass".to_owned(),
        ("unsafe", "subclass-hook") => "metaclass".to_owned(),
        ("unproven", "subclass-hook") => "unproven-subclass-hook".to_owned(),
        ("unknown", "subclass-hook") => "unknown-base".to_owned(),
        (tier, "call") => format!("{tier}-function-call"),
        (tier, family) => format!("{tier}-{family}-call"),
    };
    format!("{item} {detector}")
}

// A report of `order-dependent-lazy-import`, whose `lead` says what waits for its first use and what depends on it.
fn order_dependent(at: &str, lead: &str, module: &str, entries: &str) -> String {
    format!("{at} {lead}: {entries}; accept all with `ignore::SMP320:{module}`")
}

fn modules_target(modules: &[(&str, &str)], target: &str) -> Vec<String> {
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/target.py", target)];
    uncertain_of("", "SMP319", &[&files[..], modules].concat())
}
