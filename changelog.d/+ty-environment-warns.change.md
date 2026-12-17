A path that ty's `environment.python` names but that holds no readable environment, such as a tox environment not yet
created, now warns and leaves installed packages unchecked instead of failing the run. ty enforces its own setting, and
CI containers and pre-commit hooks that run simplint often lack the environment the project configures for ty. A
malformed ty configuration still fails the run, as do `--python` and `imports.python` naming no readable environment.
