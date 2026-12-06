New opt-in rule [`uncertain-lazy-import`](../src/rules/imports/uncertain_lazy_import.md) (SMP319) reports a lazy import
of a project module whose load calls, decorates with, or runs through a base's `__init_subclass__` or metaclass code of
another project module, or runs a method of a module-level instance, since that code then waits for the first use.
`imports.filter-lazy-effects` applies as for SMP318 and selects by tier: `unsafe` code, which makes a change that
outlives the call, reports by default; `unproven` and `unknown` code, read without proof or not readable, do not.
