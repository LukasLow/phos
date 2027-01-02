# Phos

Phos is an experimental language with indentation-based syntax. Its compiler
translates `.phos` sources to Rust, invokes `rustc` and caches compiled modules.
The compiler includes the runtime and built-in operations.
The standard library provides [core:compute](stdlib/core/compute/__init__.phos)
and [bit](stdlib/bit/__init__.phos) for 64-bit unsigned integers.
Experimental modules live in
[phos_libs](https://github.com/LukasLow/phos_libs). See the
[open admission PRs](https://github.com/LukasLow/phos/pulls?q=is%3Apr+is%3Aopen+label%3A%22stdlib%3Aadmission%22+sort%3Acreated-desc) and [library plan](.spec/stdlib/README.md).

## Build and try it

Install a stable Rust toolchain with Cargo and a system linker. C interop also
requires `cc` and `ar`. From the repository root, run the API example.

```sh
cd phos
cargo build --locked
cd ../examples/api
../../phos/target/debug/phos run main.phos
../../phos/target/debug/phos test
../../phos/target/debug/phos api docs '"api_demo":main:double'
```

The example prints `6`. The last command prints the contract and its examples.
Single quotes preserve the double quotes around the project name in a shell.
Use `phos init hello` to create a project once the binary is on your PATH.
Run only trusted projects. Native interop can execute arbitrary code.

To run an explicit entry file with another extension, use
`phos run --file ./example.hl`. Phos still parses Phos syntax and resolves
imports using `.phos`. With a sibling checkout of the package repository,
`phos mod get ../phos_libs` registers a local dependency in the manifest.

## Examples with local packages

For the package examples, check out [phos_libs](https://github.com/LukasLow/phos_libs)
next to this repository. Their manifests refer to that checkout by relative
path. With `phos` on your PATH, try these commands from the Phos repository.

```sh
phos run examples/typed_errors/main.phos
phos run examples/http_roundtrip/main.phos
cd examples/http_roundtrip
phos api docs '"phos_libs":web_http'
phos api search --source deps --kind module
```

The round trip serves two requests on the loopback interface and exits.
The [HTTP server](examples/http_server/main.phos) keeps listening on
`127.0.0.1:8080` until you stop it. Other examples cover
[deadlines](examples/deadline/main.phos), [explicit reexports](examples/httpapi_demo/httpapi/__init__.phos),
[large numbers](examples/numbers/main.phos) and [environment lookups](examples/os_lookup/main.phos).
For a single file without a manifest, run
`phos run examples/standalone/hello.phos -- one two`. It prints `2`.

## Use Phos with Nix

Run `nix run . -- --version` from the repository root or use `nix develop`
for a Rust development shell. The default package includes the compiler
toolchain Phos needs to build programs.

To use Phos from another flake, add this repository as an input named
`phos` and put `inputs.phos.packages.${pkgs.system}.default` in your
package list. Run `nix flake update phos` in that flake and rebuild your
configuration to update Phos.

## VS Code

Run `phos editor vscode` with the VS Code `code` command on your PATH.
The CLI installs the bundled extension offline. It adds syntax highlighting
and indentation for `.phos` files and recognizes Phos manifests as TOML.
Run `phos skill editor vscode` for help.

## Find your way around

The [language specification](.spec/00-overview.md) covers Phos syntax and
semantics. The [API chapter](.spec/15-api.md) explains how to keep contracts,
examples and tests together in a source file.

- `phos skill --list` lists language topics and commands. Try `phos skill types`,
  `phos skill contracts` and `phos skill mod get`.
- `phos mod list` shows direct dependencies. `phos mod graph` shows active
  imports. Commit `phos.toml` and `phos.lock` together after `phos mod get`.
  Use `phos mod vendor` to store dependencies in `vendor/phos/` for offline builds.
- `phos api search double` searches available declarations offline.
  `phos api docs .main` reads the module overview and public declarations.
  `phos api docs .main:double` narrows the output to a single definition.
  `phos api diff old/ new/` compares two sets of declared contracts.
- `phos cache info` shows the compiler version, cache directory and usage.
  Set `PHOS_HOME` to override the default home directory `~/.phos`.
- `phos feedback` tells you where questions, bug reports and suggestions
  for the compiler, CLI, tooling and libraries are welcome.

## Development

Run `cargo soft` in `phos/` for the library and integration suite, or
`cargo slow` for the whole workspace including ignored tests. The compiler
uses Rust's standard library without third-party crates.

The command implementations live in [src/cli/args](phos/src/cli/args).
The [compiler pipeline](phos/src/lib/compiler/pipeline.rs) coordinates
[import resolution](phos/src/lib/compiler/04-imports), type and ownership
checks, and the [Rust backend](phos/src/lib/backend/rust).

See the [changelog](CHANGELOG.md) for user-facing changes and
[Contributing](CONTRIBUTING.md) for the development workflow.
Report security issues [privately](SECURITY.md).

## License

Mozilla Public License 2.0 (MPL-2.0). See [LICENSE](LICENSE).
