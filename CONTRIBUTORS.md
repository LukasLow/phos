# Contributing to Phos

Start with the [contribution guide](CONTRIBUTING.md) for pull requests
and checks. The [module specification](.spec/09-modules-stdlib.md)
covers public names, aliases and executable entry points.

For example, a package can expose HTTP through `include .lib:web_http`
in its root `__init__.phos`. Use `from .response include status` in the
HTTP module to expose just one name. Keep implementation dependencies
local with `import`. Put Phos regression cases in the owning module’s
`.tests/` directory and run `phos test .` there from the module root.
Dot-prefixed paths are omitted from Git dependency snapshots.
