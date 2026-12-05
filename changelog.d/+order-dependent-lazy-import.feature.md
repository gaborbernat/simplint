New rule [`order-dependent-lazy-import`](../src/rules/imports/order_dependent_lazy_import.md) (SMP320) reports a lazy
import when the module's code depends on when it loads: it calls `exec` or `__subclasses__()`, defines `__del__`, reads
`sys.modules` or `globals()`, sets `builtins.__import__` or calls `os.chroot`. It also reports a package's lazy import
of a submodule the package rebinds, reads or deletes, and a lazy import of an outside module whose `ImportError` a `try`
of the run expects. `imports.filter-lazy-effects` matches the importing module, or the module the report names.
