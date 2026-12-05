[`side-effect-lazy-import`](../src/rules/imports/side_effect_lazy_import.md) (SMP318),
[`missing-lazy-module`](../src/rules/imports/missing_lazy_module.md) (SMP314) and
[`up-type-checking-lazy-import`](../src/rules/imports/up_type_checking_lazy_import.md) (SMP306) read installed packages:
the imported module and its packages' `__init__.py`, from `site-packages` or an editable install. `--python`,
`imports.python` or ty's `environment.python` name the environment, else simplint looks where ty does, as
[the `python` setting](https://simplint.readthedocs.io/en/latest/configuration/rule-settings.html#python) lists.
`--show-settings` prints `linter.imports.python`, with where it came from, and `linter.imports.python_environment`.
