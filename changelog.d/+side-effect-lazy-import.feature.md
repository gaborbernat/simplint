New rule [`side-effect-lazy-import`](../src/rules/imports/side_effect_lazy_import.md) (SMP318) reports a lazy import of
a module whose load changes shared state, as writing another module's attribute or registering an `atexit` handler, runs
code simplint cannot follow, or raises an exception nothing catches. A run that names files also reads the project
modules their lazy imports reach. `imports.filter-lazy-effects` takes ordered `action:subject:kind:module` entries, the
last match deciding, and each report prints the entries that accept it.
