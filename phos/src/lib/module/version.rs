//! Numeric identifiers are compared as decimal strings, without a machine word limit.
use std::cmp::Ordering;

fn numeric(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit())
}
fn number(s: &str) -> bool {
    !s.is_empty() && numeric(s) && (s == "0" || !s.starts_with('0'))
}
fn identifiers(s: &str, pre: bool) -> bool {
    s.split('.').all(|p| {
        !p.is_empty()
            && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && (!pre || !numeric(p) || number(p))
    })
}
fn parts(s: &str) -> Option<([&str; 3], Option<&str>)> {
    let s = match s.split_once('+') {
        Some((s, b)) if identifiers(b, false) => s,
        Some(_) => return None,
        None => s,
    };
    let (core, pre) = match s.split_once('-') {
        Some((s, p)) if identifiers(p, true) => (s, Some(p)),
        Some(_) => return None,
        None => (s, None),
    };
    let v: [&str; 3] = core.split('.').collect::<Vec<_>>().try_into().ok()?;
    v.iter().all(|x| number(x)).then_some((v, pre))
}
pub(super) fn group(s: &str) -> Option<String> {
    if super::git::valid_sha(s) {
        return Some(s.into());
    }
    let ([a, b, _], pre) = parts(s)?;
    Some(if pre.is_some() || (a == "0" && b == "0") {
        s.into()
    } else if a == "0" {
        format!("0.{b}")
    } else {
        a.into()
    })
}
pub(super) fn stable(s: &str) -> bool {
    matches!(parts(s), Some((_, None)))
}
fn id(s: &str) -> (bool, usize, &str) {
    if numeric(s) {
        (false, s.len(), s)
    } else {
        (true, 0, s)
    }
}
pub(super) fn compare(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (x, p) = parts(a).unwrap();
    let (y, q) = parts(b).unwrap();
    x.map(id).cmp(&y.map(id)).then_with(|| match (p, q) {
        (Some(p), Some(q)) => p.split('.').map(id).cmp(q.split('.').map(id)),
        _ => q.cmp(&p),
    })
}
#[test]
fn semver() {
    for v in [
        "1.0.0-01",
        "1.2",
        "01.2.3",
        "1.0.0+",
        "1.0.0-a..b",
        "1.0.0-ä",
    ] {
        assert!(group(v).is_none())
    }
    assert_eq!(compare("1.0.0-beta12", "1.0.0-beta.12"), Ordering::Greater);
    assert_eq!(compare("1.0.0-beta.2", "1.0.0-beta.12"), Ordering::Less);
    assert_eq!(compare("1.0.0+01", "1.0.0+x"), Ordering::Equal);
    assert_eq!(group("0.0.2").unwrap(), "0.0.2");
    assert_eq!(group("0.2.1").unwrap(), "0.2");
    assert_ne!(group("1.0.0-beta12"), group("1.0.0-beta.12"));
}
