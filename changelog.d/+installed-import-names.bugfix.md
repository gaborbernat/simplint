[`unused-dependency`](../src/rules/imports/unused_dependency.md) (SMP313) and
[`undeclared-dependency`](../src/rules/imports/undeclared_dependency.md) (SMP312) read the modules each requirement
installs from the project's environment, the one `VIRTUAL_ENV` names or else a `.venv` beside the project. A
distribution whose import name differs from its own, such as `node-semver` installing `nodesemver`, no longer reports as
unused. Without an environment, matching a distribution name to an import ignores underscores.
