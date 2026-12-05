[`missing-lazy-module`](../src/rules/imports/missing_lazy_module.md) (SMP314) does not propose an import that
[`side-effect-lazy-import`](../src/rules/imports/side_effect_lazy_import.md) (SMP318) or
[`order-dependent-lazy-import`](../src/rules/imports/order_dependent_lazy_import.md) (SMP320) would report, whether or
not either is selected, and [`up-type-checking-lazy-import`](../src/rules/imports/up_type_checking_lazy_import.md)
(SMP306) reports such an import without a fix. `imports.filter-lazy-effects` decides which modules count, so a module
whose every effect it ignores may be made lazy.
