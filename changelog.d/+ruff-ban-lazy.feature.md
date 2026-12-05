simplint reads Ruff's `lint.flake8-tidy-imports.ban-lazy` and matches it as Ruff's TID254 does.
[`missing-lazy-module`](../src/rules/imports/missing_lazy_module.md) (SMP314) and
[`up-type-checking-lazy-import`](../src/rules/imports/up_type_checking_lazy_import.md) (SMP306) never make a module it
names lazy. [`side-effect-lazy-import`](../src/rules/imports/side_effect_lazy_import.md) (SMP318) and
[`uncertain-lazy-import`](../src/rules/imports/uncertain_lazy_import.md) (SMP319) leave a lazy import of such a module
to TID254 when Ruff selects it.
