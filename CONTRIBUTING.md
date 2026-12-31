# Contributing to Phos

Start with the [language specification](.spec/00-overview.md) and check
[open pull requests](https://github.com/LukasLow/phos/pulls) for overlapping
work. Base independent changes on the latest `main`. Keep each pull request
focused on one change. Discuss changes to language semantics or existing
public signatures before implementing them.

## Pull request stages

Open new pull requests as **Draft** (`gh pr create --draft`) while you work
on them. Drafts do not start PR CI, including when you push new commits.
GitHub Actions converts PRs opened as ready to drafts after creation.

Choose **Ready for review** (`gh pr ready`) when you want to start PR CI
and ask the maintainer to review the change. GitHub may require a maintainer
to approve the CI run for a fork.

If CI fails or times out for the current PR revision, GitHub Actions
returns the PR to draft. When a PR needs more work, choose **Convert to
draft** (`gh pr ready --undo`). After you push your changes, choose
**Ready for review** again to start CI for the updated revision.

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

Check the [library plan](.spec/stdlib/README.md) and [queue](QUEUE.md) on
`main` before proposing admission. The queue holds at most three modules
across all namespaces. Agree on each new file and directory under `stdlib/`
with Lukas first. Link one admission PR per module in the queue and link
back to the queue from the PR. A namespace such as `web:` has no API of its
own. The final module path, for example `web:http`, is agreed during review.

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
