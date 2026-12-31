# Reporting security issues in Phos

Report a suspected vulnerability privately to the repository owner, LukasLow.
Use **Report a vulnerability** in the affected GitHub repository when available.
Keep sensitive details out of public issues, pull requests and CI logs.

Include the Phos version or commit, operating system, build profile, affected
package and revision, the smallest reproduction you can share, the observed
impact and any workaround. Use dummy data. Remove credentials, private paths,
private repository URLs and proprietary source code from logs and lockfiles.

## Running Phos projects

Phos builds native programs. Review the project, its dependencies and any
Rust or C code before building or testing. Programs and tests run with the
permissions of the invoking account. An API's `permission` field documents
intended access. It does not enforce a sandbox.

Keep `PHOS_HOME` (by default `~/.phos`) and any `PHOS_STDLIB` override under
your control. Review changes to `phos.toml`, `phos.lock` and vendored sources.
A local path dependency follows the files on disk, so editing a neighboring
checkout can change what a project builds.

To inspect available documentation offline, use `phos skill`,
`phos api search` or `phos api docs`. These commands do not execute the
documented examples.
