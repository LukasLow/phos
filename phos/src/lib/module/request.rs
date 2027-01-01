use super::{Result, version};
use crate::manifest::valid_name;
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Request {
    pub(super) id: String,
    pub(super) version: String,
}
impl Request {
    pub(super) fn from_cli(cache: &std::path::Path, spec: &str) -> Result<Self> {
        let spec = spec.strip_prefix("https://").unwrap_or(spec);
        if let Some(id) = spec.strip_suffix("@current") {
            if id.contains('@') {
                return Err(format!("Ungültige Paketquelle: {spec}").into());
            }
            let mut request = Self::parse(id)?;
            request.version = super::git::head(cache, &request.id)?;
            return Ok(request);
        }
        let Some(id) = spec.strip_suffix("@latest") else {
            return Self::parse(spec);
        };
        if id.contains('@') {
            return Err(format!("Ungültige Paketquelle: {spec}").into());
        }
        Self::parse(id)
    }

    pub(super) fn parse(spec: &str) -> Result<Self> {
        let (id, v) = match spec.split_once('@') {
            Some((id, v)) if version::group(v).is_some() => (id, v),
            None => (spec, ""),
            _ => return Err(format!("Ungültige SemVer-Version: {spec}").into()),
        };
        let (source, name) = id
            .split_once('#')
            .unwrap_or((id, id.rsplit('/').next().unwrap()));
        let host = source.split('/').next().unwrap();
        if (!source.contains('/') && !id.contains('#'))
            || !valid_name(name)
            || !host.contains('.')
            || !host.split('.').all(|p| {
                !p.is_empty()
                    && !p.starts_with('-')
                    && !p.ends_with('-')
                    && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            || !source.split('/').all(|s| {
                !matches!(s, "" | "." | "..")
                    && !s.eq_ignore_ascii_case(".git")
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
        {
            return Err(format!("Ungültige Paketquelle: {spec}").into());
        }
        Ok(Self {
            id: id.into(),
            version: v.into(),
        })
    }
    pub(super) fn directory(&self) -> String {
        let version = &self.version;
        let name = self.id.split_once('#').map_or("", |(_, name)| name);
        if super::git::valid_sha(version) {
            format!("{name}@commit")
        } else {
            format!("{name}@v{version}")
        }
    }
    pub(super) fn key(&self) -> String {
        format!("{}@{}", self.id, version::group(&self.version).unwrap())
    }
    pub(super) fn name(&self) -> &str {
        self.id.rsplit(['#', '/']).next().unwrap()
    }
}
impl std::fmt::Display for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}{}{}",
            self.id,
            if self.version.is_empty() { "" } else { "@" },
            self.version
        )
    }
}
