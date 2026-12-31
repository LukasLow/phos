//! Complete bounded reference groups for proven ordinary local or direct-call identities.
use super::{analysis, document, outline::name_range, quote};
use phos::{
    checker::{DefinitionKind, LocalDefinition},
    lexer::{TokenKind, lex},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Range = (usize, usize, usize);

const MAX_LOCATIONS: usize = 129;
const MAX_RESPONSE: usize = 512 * 1024;

fn hit(range: Range, position: (usize, usize)) -> bool {
    range.0 == position.0 && (range.1..range.2).contains(&position.1)
}

// Positive definition evidence is not by itself a complete reference set.
// Establish a selected lexical identity, then certify every exact token
// with that spelling against the disjoint checker-resolved groups.
pub(super) struct CompleteGroup<'a> {
    pub name: &'a str,
    pub declaration: Range,
    pub selected: Range,
    pub kind: DefinitionKind,
    pub one_group: bool,
    pub ranges: Vec<Range>,
}

pub(super) fn complete_proof<'a>(
    text: &str,
    position: (usize, usize),
    facts: &'a [LocalDefinition],
) -> Option<CompleteGroup<'a>> {
    document::text_offset(text, position)?;
    let mut selected: Option<(&str, Range, DefinitionKind, Range)> = None;
    for fact in facts {
        let occurrence = name_range(text, &fact.name, fact.occurrence_span)?;
        let declaration = name_range(text, &fact.name, fact.declaration_span)?;
        if fact.kind == DefinitionKind::Local
            && (declaration.0, declaration.2) > (occurrence.0, occurrence.1)
        {
            return None;
        }
        let selected_range = if hit(occurrence, position) {
            Some(occurrence)
        } else if hit(declaration, position) {
            Some(declaration)
        } else {
            None
        };
        if let Some(selected_range) = selected_range {
            let identity = (fact.name.as_str(), declaration, fact.kind, selected_range);
            if selected.is_some_and(|prior| prior != identity) {
                return None;
            }
            selected = Some(identity);
        }
    }
    let (name, declaration, kind, selected) = selected?;
    let mut groups = BTreeMap::<Range, BTreeSet<Range>>::new();
    for fact in facts
        .iter()
        .filter(|fact| fact.kind == kind && fact.name == name)
    {
        let occurrence = name_range(text, name, fact.occurrence_span)?;
        let group = name_range(text, name, fact.declaration_span)?;
        if !groups.entry(group).or_default().insert(occurrence) {
            return None;
        }
    }
    let mut proved = BTreeSet::new();
    for (&group, occurrences) in &groups {
        if !proved.insert(group) {
            return None;
        }
        for &occurrence in occurrences {
            if !proved.insert(occurrence) {
                return None;
            }
        }
    }
    let tokens = lex(text, "buffer.phos").ok()?;
    let mut exact_tokens = BTreeSet::new();
    for token in tokens {
        if matches!(
            token.kind,
            TokenKind::Format(..) | TokenKind::RawForeignBlock { .. } | TokenKind::Embed(_)
        ) {
            return None;
        }
        if matches!(&token.kind, TokenKind::Ident(spelling) if spelling == name)
            && !exact_tokens.insert(name_range(text, name, token.span)?)
        {
            return None;
        }
    }
    if exact_tokens != proved {
        return None;
    }
    let one_group = groups.len() == 1;
    let mut ranges = groups.remove(&declaration)?;
    ranges.insert(declaration);
    (ranges.len() <= MAX_LOCATIONS).then(|| CompleteGroup {
        name,
        declaration,
        selected,
        kind,
        one_group,
        ranges: ranges.into_iter().collect(),
    })
}

pub(super) fn complete_group(
    text: &str,
    position: (usize, usize),
    facts: &[LocalDefinition],
    include_declaration: bool,
) -> Option<Vec<Range>> {
    let mut proof = complete_proof(text, position, facts)?;
    if !include_declaration {
        proof.ranges.retain(|range| *range != proof.declaration);
    }
    Some(proof.ranges)
}

fn run(
    uri: &str,
    text: &str,
    position: (usize, usize),
    include_declaration: bool,
) -> Option<String> {
    let program = analysis::bounded_syntax(text).ok()?;
    let facts = phos::checker::local_definitions(&program, "buffer.phos")?;
    let ranges = complete_group(text, position, &facts, include_declaration)?;
    let uri = quote(uri);
    let mut result = String::from("[");
    for (index, (row, start, end)) in ranges.into_iter().enumerate() {
        let location = format!(
            r#"{{"uri":{uri},"range":{{"start":{{"line":{row},"character":{start}}},"end":{{"line":{row},"character":{end}}}}}}}"#
        );
        let extra = location
            .len()
            .checked_add(usize::from(index != 0))?
            .checked_add(1)?;
        if result.len().checked_add(extra)? > MAX_RESPONSE {
            return None;
        }
        if index != 0 {
            result.push(',');
        }
        result.push_str(&location);
    }
    result.push(']');
    Some(result)
}

pub(super) fn local(
    uri: &str,
    text: &str,
    position: (usize, usize),
    include_declaration: bool,
) -> String {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || run(uri, text, position, include_declaration))
            .ok()
            .and_then(|thread| thread.join().ok())
            .flatten()
            .unwrap_or_else(|| "null".to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_complete_local_groups_are_disjoint_and_include_declaration_is_optional() {
        let text = concat!(
            "def choose(item Int) -> Int:\n",
            "    value := item\n",
            "    other := value + 1\n",
            "    value = other\n",
            "    return value\n",
            "def sibling() -> Int:\n",
            "    value := 9\n",
            "    return value\n",
        );
        let program = analysis::bounded_syntax(text).ok().unwrap();
        let facts = phos::checker::local_definitions(&program, "buffer.phos").unwrap();
        assert_eq!(
            complete_group(text, (1, 4), &facts, true),
            Some(vec![(1, 4, 9), (2, 13, 18), (3, 4, 9), (4, 11, 16)])
        );
        assert_eq!(
            complete_group(text, (3, 4), &facts, false),
            Some(vec![(2, 13, 18), (3, 4, 9), (4, 11, 16)])
        );
        assert_eq!(
            complete_group(text, (7, 11), &facts, true),
            Some(vec![(6, 4, 9), (7, 11, 16)])
        );
        assert_eq!(
            complete_group(text, (0, 11), &facts, true),
            Some(vec![(0, 11, 15), (1, 13, 17)])
        );
        let mut bad = facts.clone();
        bad.push(facts[1].clone());
        assert!(complete_group(text, (1, 4), &bad, true).is_none());
        let mut omitted = facts.clone();
        omitted.retain(|fact| !(fact.name == "value" && fact.occurrence_span.line == 4));
        assert!(complete_group(text, (1, 4), &omitted, true).is_none());
    }

    #[test]
    fn incomplete_or_unproved_local_references_decline() {
        for (text, position) in [
            (
                "def choose(item Int) -> Int:\n    value := value + item\n    return value\n",
                (2, 11),
            ),
            (
                "def choose(item Int) -> Int:\n    item = 2\n    return item\n",
                (2, 11),
            ),
            (
                "def choose() -> Int:\n    unused := 1\n    return 2\n",
                (1, 4),
            ),
            (
                "def helper(item Int) -> Int:\n    return item\ndef choose() -> Int:\n    callback := helper\n    return helper(1)\n",
                (4, 11),
            ),
            (
                "import .leaf\ndef choose(item Int) -> Int:\n    return item\n",
                (2, 11),
            ),
        ] {
            assert_eq!(
                local("file:///work/main.phos", text, position, true),
                "null",
                "{text}"
            );
        }
        let text = "def choose(item Int) -> Int:\n    value := item\n    other := \"value 😀\"\n    return value\n";
        let program = analysis::bounded_syntax(text).ok().unwrap();
        let facts = phos::checker::local_definitions(&program, "buffer.phos").unwrap();
        assert_eq!(
            complete_group(text, (1, 4), &facts, true),
            Some(vec![(1, 4, 9), (3, 11, 16)])
        );
    }
}
