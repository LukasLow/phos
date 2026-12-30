//! Shared, versioned test identity for discovery and future runners/reporters.
use crate::api::Test;
use std::collections::HashMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TestScope {
    Project(String),
    Stdlib,
    Standalone,
}

/// The line is intentionally not an identity component: inserting unrelated
/// lines or changing the body does not rename a test.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TestId {
    pub scope: TestScope,
    pub source: PathBuf,
    pub name: String,
    /// One-based occurrence among tests with this name in this source module.
    pub occurrence: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestDescriptor {
    pub id: TestId,
    pub line: usize,
}

/// Optional observer for the duration of a completed test child process.
pub type TestObserver<'a> = dyn FnMut(&TestDescriptor, std::time::Duration) + 'a;

/// A case-sensitive literal name selection, shared by discovery and execution.
/// Ordinals and module paths stay part of the unfiltered descriptor identity.
pub struct TestNameFilter<'a> {
    pub name: &'a str,
    pub exact: bool,
}

impl TestNameFilter<'_> {
    pub fn matches(&self, test: &TestDescriptor) -> bool {
        if self.exact {
            test.id.name == self.name
        } else {
            test.id.name.contains(self.name)
        }
    }
}

fn encode(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
            write!(f, "{}", char::from(byte))?;
        } else {
            write!(f, "%{byte:02X}")?;
        }
    }
    Ok(())
}

fn source_key(f: &mut fmt::Formatter<'_>, path: &Path) -> fmt::Result {
    let mut slash = false;
    for component in path.components() {
        if component == Component::RootDir {
            f.write_str("/")?;
            slash = false;
        } else {
            if slash {
                f.write_str("/")?;
            }
            encode(f, component.as_os_str().as_encoded_bytes())?;
            slash = true;
        }
    }
    Ok(())
}

impl fmt::Display for TestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("test:v1:")?;
        match &self.scope {
            TestScope::Project(name) => {
                f.write_str("project:")?;
                encode(f, name.as_bytes())?;
                f.write_str(":")?;
            }
            TestScope::Stdlib => f.write_str("stdlib:")?,
            TestScope::Standalone => f.write_str("standalone:")?,
        }
        source_key(f, &self.source)?;
        f.write_str("::")?;
        encode(f, self.name.as_bytes())?;
        write!(f, "#{}", self.occurrence)
    }
}

/// Preserve source declaration order, including repeated names within a file.
/// Callers provide the canonical module source path relative to the scope root
/// (or the absolute path for standalones), not a lossy compiler symbol name.
pub fn describe_tests(scope: TestScope, source: &Path, tests: &[Test]) -> Vec<TestDescriptor> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    tests
        .iter()
        .map(|test| {
            let count = seen.entry(&test.name).or_default();
            *count += 1;
            TestDescriptor {
                id: TestId {
                    scope: scope.clone(),
                    source: source.to_owned(),
                    name: test.name.clone(),
                    occurrence: *count,
                },
                line: test.span.line,
            }
        })
        .collect()
}
