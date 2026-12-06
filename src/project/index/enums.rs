use rustc_hash::{FxHashMap, FxHashSet};

use super::FileId;
use super::classes::{ClassGraph, Reexports};
use crate::project::facts::ImportBinding;
use crate::syntax::ENUM_BASES;

// Parameter rules recognize enum annotations and defaults even when another module defines or re-exports the enum.
pub(super) fn enum_classes(
    graph: &ClassGraph,
    reexports: &Reexports,
    bindings: &[(FileId, FileId, &ImportBinding)],
) -> FxHashMap<FileId, FxHashSet<String>> {
    let enums = graph.descending_from(is_enum_base);
    let home = graph.home(reexports);
    let defined = graph.classes.keys().map(|(file, name)| (*file, name.as_str()));
    let imported = bindings.iter().map(|(importer, _, binding)| (*importer, binding.bound.as_str()));
    let mut found: FxHashMap<FileId, FxHashSet<String>> = FxHashMap::default();
    for (file, name) in defined.chain(imported) {
        if home(file, name).is_some_and(|key| enums.contains(&key)) {
            found.entry(file).or_default().insert(name.to_owned());
        }
    }
    found
}

pub(super) fn is_enum_base(module: &str, name: &str) -> bool {
    ENUM_BASES.iter().any(|base| base.split_once('.') == Some((module, name)))
}

#[cfg(test)]
mod tests {
    use test_case::test_case;

    use super::is_enum_base;

    #[test_case("enum", "Enum", true ; "enum")]
    #[test_case("enum", "IntEnum", true ; "int_enum")]
    #[test_case("enum", "StrEnum", true ; "str_enum")]
    #[test_case("enum", "Flag", true ; "flag")]
    #[test_case("enum", "IntFlag", true ; "int_flag")]
    #[test_case("enum", "ReprEnum", true ; "repr_enum")]
    #[test_case("enum", "EnumMeta", false ; "metaclass")]
    #[test_case("pkg", "Enum", false ; "other_module")]
    fn enum_bases(module: &str, name: &str, base: bool) {
        assert_eq!(is_enum_base(module, name), base);
    }
}
