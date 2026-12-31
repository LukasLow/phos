//! Lexical portability checks for compiler-generated Rust, not a Rust parser
//! or a sandbox for arbitrary native code.
use super::{CompileError, error};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    Word(&'a str),
    Literal,
    Punct(u8),
}

use Token::{Literal, Punct, Word};

// Rust's Pattern_White_Space set includes these non-ASCII characters.
fn whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'
            ..='\u{000D}' | ' ' | '\u{0085}' | '\u{200E}' | '\u{200F}' | '\u{2028}' | '\u{2029}'
    )
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || (!c.is_ascii() && !whitespace(c))
}

// Cooked strings and escaped chars. Escaped quotes are part of the literal.
fn quoted_end(bytes: &[u8], quote: usize) -> Option<usize> {
    let end = bytes[quote];
    let mut at = quote + 1;
    while let Some(&byte) = bytes.get(at) {
        if byte == end {
            return Some(at + 1);
        }
        at += if byte == b'\\' { 2 } else { 1 };
    }
    None
}

// Rust raw string prefixes: r, br, cr, with zero or more hashes.
fn raw_start(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let rest = &bytes[at..];
    let prefix = if rest.starts_with(b"br") || rest.starts_with(b"cr") {
        2
    } else if rest.starts_with(b"r") {
        1
    } else {
        return None;
    };
    let mut quote = at + prefix;
    while bytes.get(quote) == Some(&b'#') {
        quote += 1;
    }
    (bytes.get(quote) == Some(&b'"')).then_some((quote, quote - at - prefix))
}

fn raw_end(bytes: &[u8], quote: usize, hashes: usize) -> Option<usize> {
    let mut at = quote + 1;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'"' {
            let end = at + 1 + hashes;
            if bytes
                .get(at + 1..end)
                .is_some_and(|tail| tail.iter().all(|&b| b == b'#'))
            {
                return Some(end);
            }
        }
        at += 1;
    }
    None
}

// An apostrophe can start a character literal or a lifetime/label. Only
// consume a literal when it has a single scalar (or escape) and closing quote.
fn char_end(source: &str, at: usize) -> Result<Option<usize>, ()> {
    let rest = &source[at + 1..];
    if rest.starts_with('\\') {
        return quoted_end(source.as_bytes(), at).map(Some).ok_or(());
    }
    let Some(c) = rest.chars().next() else {
        return Ok(None);
    };
    let end = at + 1 + c.len_utf8();
    Ok((source.as_bytes().get(end) == Some(&b'\'')).then_some(end + 1))
}

fn block_comment_end(bytes: &[u8], at: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut at = at + 2;
    while at < bytes.len() {
        if bytes[at..].starts_with(b"/*") {
            depth += 1;
            at += 2;
        } else if bytes[at..].starts_with(b"*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                return Some(at);
            }
        } else {
            at += 1;
        }
    }
    None
}

fn tokens(source: &str) -> Result<Vec<Token<'_>>, CompileError> {
    let bytes = source.as_bytes();
    let malformed = || error("Ungültige Rust-Quelltext-Tokens beim Export.");
    let mut result = Vec::new();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let c = source[at..].chars().next().expect("token boundary");
        if whitespace(c) {
            at += c.len_utf8();
        } else if bytes[at..].starts_with(b"//") {
            at += bytes[at..]
                .iter()
                .position(|&b| b == b'\n')
                .unwrap_or(bytes.len() - at);
        } else if bytes[at..].starts_with(b"/*") {
            at = block_comment_end(bytes, at).ok_or_else(malformed)?;
        } else if let Some((quote, hashes)) = raw_start(bytes, at) {
            at = raw_end(bytes, quote, hashes).ok_or_else(malformed)?;
            result.push(Literal);
        } else if byte == b'"' {
            at = quoted_end(bytes, at).ok_or_else(malformed)?;
            result.push(Literal);
        } else if byte == b'\'' {
            if let Some(end) = char_end(source, at).map_err(|()| malformed())? {
                at = end;
                result.push(Literal);
            } else {
                at += 1;
                result.push(Punct(byte));
            }
        } else if word_char(c) {
            // Raw identifiers have the same syntactic name as plain ones.
            let start = if bytes[at..].starts_with(b"r#")
                && source[at + 2..].chars().next().is_some_and(word_char)
            {
                at + 2
            } else {
                at
            };
            at = start;
            for c in source[start..].chars().take_while(|&c| word_char(c)) {
                at += c.len_utf8();
            }
            result.push(Word(&source[start..at]));
        } else {
            at += 1;
            result.push(Punct(byte));
        }
    }
    Ok(result)
}

fn external_attribute(tokens: &[Token<'_>]) -> bool {
    let attribute = match tokens {
        [Punct(b'#'), Punct(b'['), rest @ ..]
        | [Punct(b'#'), Punct(b'!'), Punct(b'['), rest @ ..] => rest,
        _ => return false,
    };
    if matches!(attribute, [Word("path" | "link"), ..]) {
        return true;
    }
    // A cfg_attr may introduce either attribute conditionally. Do not rely on
    // the exporter machine's cfg to decide what a downstream Cargo build sees.
    if !matches!(attribute, [Word("cfg_attr"), ..]) {
        return false;
    }
    let mut depth = 1;
    let end = attribute
        .iter()
        .position(|token| {
            if *token == Punct(b'[') {
                depth += 1;
            } else if *token == Punct(b']') {
                depth -= 1;
            }
            depth == 0
        })
        .unwrap_or(attribute.len());
    attribute[..end].windows(2).any(|pair| {
        matches!(
            pair,
            [Word("path"), Punct(b'=')] | [Word("link"), Punct(b'(')]
        )
    })
}

// The export intentionally excludes file/environment-dependent macros,
// external module files and native linking. Inspect tokens, not text inside
// comments or literals, and leave the generated source unchanged.
pub(super) fn portable(source: &str) -> Result<(), CompileError> {
    let tokens = tokens(source)?;
    if tokens.iter().enumerate().any(|(i, _)| {
        let tail = &tokens[i..];
        external_attribute(tail)
            || matches!(
                tail,
                [
                    Word(
                        "include" | "include_str" | "include_bytes" | "env" | "option_env" | "file"
                    ),
                    Punct(b'!'),
                    Punct(b'(' | b'[' | b'{'),
                    ..
                ] | [Word("mod"), Word(_), Punct(b';'), ..]
                    | [Word("extern"), Literal | Punct(b'{'), ..]
            )
    }) {
        return Err(error(
            "Externe Rust-Quelldateien werden noch nicht unterstützt.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_nonportable_generated_sources() {
        for source in [
            "#[path = \"/root/native.rs\"] mod native;",
            "# /* attribute */ [ link(name = \"native\") ] unsafe extern \"C\" {}",
            "#[cfg_attr(unix, path = \"native.rs\")] mod native {}",
            "mod native;",
            "include_str!(env!(\"HOME\"));",
            "std::include_bytes /* separated */ ! [\"asset\"];",
            "r#file!{}",
            "include_bytes\u{200E}!(\"asset\")",
            "option_env!(\"HOME\")",
            "unsafe extern /* ABI */ \"C\" { fn foo(); }",
            "extern \"system\" { fn foo(); }",
        ] {
            assert!(portable(source).is_err(), "{source}");
        }
    }

    #[test]
    fn dependency_markers_in_literals_and_comments_are_not_tokens() {
        for source in [
            r#"let s = "file! include! #[path unsafe extern \"C\"";"#,
            r###"let s = r##"file! include_bytes!("x") #[link"#"##;"###,
            r##"let s = br#"file! include_str!"#; let c = cr#"env!()"#;"##,
            r#"let c = '"'; let b = b'\''; let u = '\u{1F600}'; let s = "file!";"#,
            "/* outer /* nested include!(\"x\") */ #[path */ fn valid() {}",
            "// file!() #[path\nfn valid<'a>(s: &'a str) -> &'a str { s }",
            "let café = \"file!\"; let _ = café;",
        ] {
            assert!(portable(source).is_ok(), "{source}");
        }
        assert!(portable("\"unterminated").is_err());
        assert!(portable("/* unterminated").is_err());
    }
}
