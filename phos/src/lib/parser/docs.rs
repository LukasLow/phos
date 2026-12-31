use super::*;
use crate::api::Documentation;

impl Parser<'_> {
    pub(super) fn parse_module_docs(&mut self) -> Result<crate::api::ModuleDocs, PhosError> {
        let span = self.bump().span;
        self.bump(); // module
        self.api_indent()?;
        if !self.word("docs") {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "api module erwartet genau einen docs-Block.",
            ));
        }
        self.bump();
        let mut docs = Documentation::default();
        self.parse_docs(&mut docs)?;
        self.skip_newlines();
        self.expect(&TokenKind::Dedent, "Ende von api module nach docs")?;
        Ok(crate::api::ModuleDocs {
            span,
            docs,
            last_line: self.api_last_line(),
        })
    }

    pub(super) fn api_last_line(&self) -> usize {
        self.tokens[..self.pos]
            .iter()
            .rev()
            .find(|token| token.kind == TokenKind::Newline)
            .expect("an API block always starts on a new line")
            .span
            .line
    }

    pub(super) fn docs_description(
        &mut self,
        docs: &mut Documentation,
        at: Span,
    ) -> Result<(), PhosError> {
        if docs.description.is_some() {
            return Err(PhosError::new(
                self.file,
                at,
                "Doppelte API-Beschreibung. Nutze description nur einmal.",
            ));
        }
        docs.description = Some(self.text_field()?);
        Ok(())
    }

    pub(super) fn parse_docs(&mut self, docs: &mut Documentation) -> Result<(), PhosError> {
        self.api_indent()?;
        while !self.eat(&TokenKind::Dedent) {
            let (field, at) = self.expect_ident("API-Dokumentationsfeld")?;
            match field.as_str() {
                "summary" if docs.summary.is_none() => {
                    let text = self.text_field()?;
                    if text.contains(['\n', '\r']) {
                        return Err(PhosError::new(
                            self.file,
                            at,
                            "summary muss einzeilig sein.",
                        ));
                    }
                    docs.summary = Some(text);
                }
                "description" => self.docs_description(docs, at)?,
                "example" => {
                    self.expect(&TokenKind::Colon, "Doppelpunkt nach example")?;
                    // Parse statements for syntax only. They never enter a test or function.
                    self.parse_block()?;
                    let end = self.tokens[..self.pos]
                        .iter()
                        .rev()
                        .find(|t| t.kind == TokenKind::Newline)
                        .unwrap()
                        .span
                        .line;
                    docs.examples.push(at.line..=end);
                    self.skip_newlines();
                    continue;
                }
                "see" if docs.see.is_empty() => {
                    self.api_indent()?;
                    while !self.eat(&TokenKind::Dedent) {
                        let path = self.parse_module_path()?;
                        let mut name = path.display_str();
                        if self.eat(&TokenKind::Dot) {
                            if path.segments.len() + usize::from(path.root.is_some()) < 2 {
                                return Err(PhosError::new(
                                    self.file,
                                    path.span,
                                    "API-Verweis auf eine Methode benötigt Modul und Typ, z. B. .main:User.adult.",
                                ));
                            }
                            let (method, _) = self.expect_ident("Methodenname")?;
                            name.push('.');
                            name.push_str(&method);
                        }
                        if docs.see.contains(&name) {
                            return Err(PhosError::new(
                                self.file,
                                path.span,
                                "Doppelter API-Verweis.",
                            ));
                        }
                        docs.see.push(name);
                        self.expect(&TokenKind::Newline, "Zeilenumbruch nach API-Verweis")?;
                        self.skip_newlines();
                    }
                    self.skip_newlines();
                    continue;
                }
                _ => {
                    return Err(PhosError::new(
                        self.file,
                        at,
                        format!("Unbekanntes oder doppeltes API-Dokumentationsfeld {field}"),
                    ));
                }
            }
            self.expect(
                &TokenKind::Newline,
                "Zeilenumbruch nach API-Dokumentationsfeld",
            )?;
            self.skip_newlines();
        }
        Ok(())
    }
}
