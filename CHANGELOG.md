# Phos changelog

## Unreleased
### Added
* Read module overviews from `api module:` with `phos api docs` and find them with `phos api search --kind module`.
* Build and run Phos programs with the Rust backend, inspect generated Rust with `phos emit` and read offline help with `phos skill`.
### Changed
* Move a file module such as `http.phos` to `http/__init__.phos` without changing its import path. Folder modules expose their own definitions and explicit reexports.
### Fixed
* Check index bounds on nested fields and invalidate the affected bounds after writes, including in standard library modules.
