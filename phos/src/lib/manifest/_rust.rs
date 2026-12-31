mod compiler_version;
mod project;

pub use compiler_version::declared_compiler_version;
pub use project::{
    PackageManifest, ProdTarget, discover_file_manifest, discover_manifest, discover_manifest_path,
    parse_manifest, valid_name,
};
pub(crate) use project::{parse_manifest_source, standalone_manifest, string_value};
