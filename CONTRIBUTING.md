# Contributing to Phos

Start with the [language specification](.spec/00-overview.md) and check
[open pull requests](https://github.com/LukasLow/phos/pulls) for overlapping
work. Base independent changes on the latest `main`. Keep each pull request
focused on one change. Discuss changes to language semantics or existing
public signatures before implementing them.

## Module changes

Keep one Phos module per file. Use `__init__.phos` for a directory API,
`import` for local bindings and `include` for public bindings. Test both
the public path and the absence of private names from that API. Only code
in the parent directory of `_internal/` or its descendants in the same package
can import its contents directly. Use `include` to expose selected names.

Keep the Rust directory entry in `_rust.rs` and register new integration tests
in `phos/tests/suite.rs`. See [module rules](.spec/09-modules-stdlib.md).

## Pull request stages

Open new pull requests as **Draft** (`gh pr create --draft`) while you work
on them. GitHub may show a check for a draft. The build and tests wait until
you mark the PR ready, and the draft cannot pass the merge gate.

Choose **Ready for review** (`gh pr ready`) to start CI and request review.
GitHub may require a maintainer to approve the CI run for a fork.

New commits on a ready PR start CI again. If a check fails, the PR stays
ready and the merge remains blocked. Read the failed check and push a fix,
or retry a run that failed because of a transient problem. Choose
**Convert to draft** (`gh pr ready --undo`) if you want to pause review.

The [review view](https://github.com/LukasLow/phos/pulls?q=is%3Apr+is%3Aopen+draft%3Afalse)
shows open PRs awaiting a review or merge decision, including PRs you
opened yourself.

## Build and check a change

Use stable Rust with Cargo, rustfmt, Clippy, Git and a system linker.
C interop needs `cc` and `ar`. The repository provides a Nix development
shell via `nix develop`. Use the compiler built from your checkout so its
embedded language help matches your sources.

From the repository root, try the [API example](examples/api/main.phos).

```sh
cd phos
cargo build --locked
cargo soft -- api_tests
cd ../examples/api
../../phos/target/debug/phos skill api contracts
../../phos/target/debug/phos api docs .main
../../phos/target/debug/phos test main.phos -p dev
../../phos/target/debug/phos test main.phos -p prod
```

Run only [trusted projects](SECURITY.md). Check for a `PHOS_STDLIB`
override if your local standard library differs from the bundled sources.
An isolated `PHOS_HOME` lets you reproduce a build with an empty cache.

## Local test selection

Run these targets at the repository root with Make and Python 3.11 or newer.

| Command | Scope |
| --- | --- |
| `make test-plan` | Print the baseline and selected checks without building |
| `make test` | Run the selected checks on the working tree |
| `make test BASE=release` | Compare with the latest reachable stable release on any branch |
| `make test BASE=HEAD` | Check uncommitted changes only |
| `make test-all` | Run the full suite on the current platform |

The default comparison on a feature branch or detached checkout starts at
the merge base with `origin/main`. On `main` it starts at the highest reachable
stable `vX.Y.Z` tag, falling back to the merge base before the first release.
An explicit `BASE=release` without a release runs everything. You can also
set `BASE` to a commit. An empty diff skips tests. The comparison includes
staged changes, unstaged changes and new files outside Git's ignore rules.

By default Make fetches main and version tags without moving your branch.
Use `OFFLINE=1` to select tests from local refs. This does not disable network
access inside the tests. An unavailable comparison base triggers a full run.
A misspelled explicit revision fails with an error.

## Compiler and language changes

- Keep Cargo files in [phos/](phos/). The compiler uses the Rust standard
  library without third-party crates.
- Add a regression test for the behavior you change. Register new Rust
  integration test modules in [suite.rs](phos/tests/suite.rs). Cargo's
  automatic test discovery is disabled here.
- One file defines one module. Moving `http.phos` to `http/__init__.phos`
  preserves the import path. Expose sibling definitions through explicit
  reexports. Use `http:ok(...)` for a module call and `user.name` for a field.
- Update the relevant specification and [offline guide](phos/src/cli/args/skill/static/).
  Command help lives in the implementing command's `SKILL` constant.
  Write the module overview in `api module:` and callable contracts in
  `api def` or `api templ`. See [API documentation and tests](.spec/15-api.md).
  Put executable checks in `test` blocks. A documentation example only
  receives a syntax check.

Before submitting a compiler change, run these commands from `phos/`.

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo slow
```

## Packages and standard library admission

Develop candidates in [phos_libs](https://github.com/LukasLow/phos_libs).
Use a flat name such as `web_http` and keep the public entry in
`__init__.phos`. Prefer Phos for algorithms and validation. Keep native
operations small and explain why they are needed. Exercise successful
calls, errors, boundary conditions and dependent packages in both profiles.
The [package guide](https://github.com/LukasLow/phos_libs#prüfen-und-weiterentwickeln)
describes the package regression runner.

Check the [library plan](.spec/stdlib/README.md) and run
[`python3 currentque.py`](currentque.py) before proposing admission.
Agree on each new file and directory under `stdlib/` with Lukas first.
Open one PR per module and put the full module path in the title.

The script lists the three newest open PRs across all namespaces whose
`stdlib:admission` label was last applied by LukasLow. Drafts count.
Slots follow PR creation time and are recalculated on each run.
This list does not block merges.

Agree on the public import path during review. A category in the plan does
not add a prefix to the import. For example, use `import bit` for the
module in `stdlib/bit/__init__.phos` and `import core:compute` for
`stdlib/core/compute/__init__.phos`.

Keep reference programs, benchmarks and verification data in the owning
package's `.dev/` directory. Put local measurements in `.dev/results/`.
For performance-sensitive changes, compare identical inputs with Go.
Report the command, versions, profile, platform, input sizes and variation
across repeated runs. Include memory use and allocations where relevant.

## Changelog

For a user-facing change, run `changie new` at the repository root in
`nix develop`. Describe the observable change in English and commit the
generated YAML file under [`.changes/unreleased/`](.changes/unreleased/).
Choose Added, Changed, Deprecated, Removed, Fixed or Security. Keep sensitive
details out of the public changelog.

Preview all pending changes without editing the shared changelog.

```sh
changie merge --dry-run --include-unreleased '## Unreleased'
```

The maintainer can refresh [CHANGELOG.md](CHANGELOG.md) with
`changie merge --include-unreleased '## Unreleased'`. For a release, run
`changie batch VERSION` with the agreed version number, then `changie merge`.
Review the version file and the generated changelog together before committing.

## CI selection and releases

Ready pull requests and pushes to main compare the checked-out revision with
the base commit. Documentation changes run documentation checks. An isolated
Rust integration test change runs the corresponding suite module plus format
and Clippy checks. Changes to shared fixtures or the compiler run the full
Linux suite. Three runners split the integration tests by exact test name,
distributing known slow native-build cases before the remaining tests.
Unit tests and Clippy run alongside them.

CI plans stdlib checks separately. It follows changed files through imports
and reexports, then assigns each affected library to one runner. For example,
a change to `core:compute` starts `stdlib-core` and a separate runner for
each library that uses it. Each runner tests only its own affected files in
Dev and Prod. All stdlib runners on a platform share one CLI build from the
same workflow run. They keep separate caches.

CLI-only edits and Rust tests do not trigger stdlib jobs. Compiler changes,
shared CI inputs, deleted sources and unresolved dependencies trigger all
libraries. Manual, nightly and release checks cover Linux, macOS and Windows.
Use `make test-plan` to see the local selection.

To release, open a same-repository PR from `release/vX.Y.Z` into `main`.
Increase the version in [Cargo.toml](phos/Cargo.toml), update the lockfile
and include the changelog above. Use a new stable version such as `0.0.3`.
The [release workflow](.github/workflows/release.yml) starts publication only
after that PR merges. It checks the merged commit on Linux, macOS and Windows,
then publishes the native CLI archives and SHA-256 checksums in GitHub Releases.
Ordinary pushes, tags and manual CI runs cannot publish. The CLI still needs
the Rust toolchain for native compilation.

## Review

From the repository root, check the diff and the links in tracked documents.

```sh
git diff --check
RUNNER_TEMP="${TMPDIR:-/tmp}" python3 -B .github/ci.py docs
```

Describe the observable change, compatibility impact, test commands,
results and any remaining limitations in the PR. The CI gate checks the
jobs selected for the change. The nightly workflow covers Linux, macOS
and Windows.

Contributions are covered by the [MPL 2.0](LICENSE). Preserve notices on
separately licensed files. Report sensitive issues [privately](SECURITY.md).
