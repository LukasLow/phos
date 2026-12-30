//! CLI build identity. The selected Phos project profile is independent.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REVISION: &str = env!("PHOS_BUILD_REVISION");
const SOURCE: &str = env!("PHOS_SOURCE_ID");

/// Never abbreviate the commit in a compiler artifact key.
pub(crate) const CACHE_ID: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    "-",
    env!("PHOS_BUILD_REVISION"),
    "-",
    env!("PHOS_SOURCE_ID")
);

pub(crate) fn build_tag() -> &'static str {
    REVISION.get(..12).unwrap_or(SOURCE)
}

pub fn display() -> String {
    let suffix = if env!("PHOS_DEV_BUILD") == "true" {
        "-WIP"
    } else {
        ""
    };
    let origin = if REVISION.is_empty() { "src" } else { "git" };
    format!("{VERSION}{suffix}+{origin}.{}", build_tag())
}
