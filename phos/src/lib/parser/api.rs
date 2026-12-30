use super::*;
use crate::api::{Contract, Documentation, Test, annotated, attachment, signature};
use std::collections::{BTreeSet, HashSet};

impl Parser<'_> {
    pub(super) fn word(&self, word: &str) -> bool {
        matches!(&self.peek().kind,TokenKind::Ident(s) if s==word)
    }
    pub(super) fn text_field(&mut self) -> Result<String, PhosError> {
        if let TokenKind::Str(value) = &self.peek().kind
            && !value.trim().is_empty()
        {
            let value = value.clone();
            self.bump();
            return Ok(value);
        }
        Err(PhosError::new(
            self.file,
            self.peek().span,
            "API/Test erwartet nichtleeren Text in Anführungszeichen.",
        ))
    }
    pub(super) fn api_indent(&mut self) -> Result<(), PhosError> {
        self.expect(&TokenKind::Colon, "API-Doppelpunkt")?;
        self.expect(&TokenKind::Newline, "API-Zeilenumbruch")?;
        self.expect(&TokenKind::Indent, "eingerückter API-Block")?;
        self.skip_newlines();
        Ok(())
    }
    pub(super) fn parse_api(&mut self) -> Result<(Contract, Vec<Test>), PhosError> {
        let span = self.bump().span;
        let template = self.word("templ");
        self.bump();
        let (mut name, _) = self.expect_ident("API-Name")?;
        if !template && self.eat(&TokenKind::Dot) {
            name.push('.');
            name.push_str(&self.expect_ident("API-Methode")?.0);
        }
        let generics = self.parse_generics()?;
        self.api_indent()?;
        let mut seen = HashSet::new();
        let mut inputs = Vec::new();
        let mut params = HashSet::new();
        let mut permissions = BTreeSet::new();
        let mut output = String::new();
        let mut errors = String::new();
        let mut version = String::new();
        let mut removed = None;
        let mut migration = None;
        let mut docs = Documentation::default();
        let mut tests = Vec::new();
        while !self.check(&TokenKind::Dedent) {
            if self.word("test") {
                tests.push(self.parse_test()?);
                self.skip_newlines();
                continue;
            }
            let (field, at) = self.expect_ident("API-Feld")?;
            if !seen.insert(field.clone()) {
                return Err(PhosError::new(
                    self.file,
                    at,
                    format!("Doppeltes API-Feld {field}"),
                ));
            }
            match field.as_str() {
                "version" => version = self.text_field()?,
                "docs" => {
                    self.parse_docs(&mut docs)?;
                    self.skip_newlines();
                    continue;
                }
                "description" => self.docs_description(&mut docs, at)?,
                "deprecated" => {
                    self.text_field()?;
                }
                "removed" => removed = Some(self.text_field()?),
                "migration" => migration = Some(self.text_field()?),
                "input" | "permission" if self.word("None") => {
                    self.bump();
                }
                "input" | "permission" => {
                    self.api_indent()?;
                    while !self.eat(&TokenKind::Dedent) {
                        if field == "input" && self.eat(&TokenKind::SelfKw) {
                            let Some((receiver, _)) =
                                name.split_once('.').filter(|_| inputs.is_empty())
                            else {
                                return Err(PhosError::new(
                                    self.file,
                                    at,
                                    "API erwartet self nur als ersten Methodenparameter",
                                ));
                            };
                            if self.word(receiver) {
                                self.bump();
                            }
                            let mode = self.try_parse_attach()?.map(|a| a.0);
                            inputs.push(format!("self{}", attachment(mode, true)));
                        } else if field == "input" {
                            let (arg, pos) = self.expect_ident("API-Parameter")?;
                            if !params.insert(arg.clone()) {
                                return Err(PhosError::new(
                                    self.file,
                                    pos,
                                    "Doppelter API-Parameter",
                                ));
                            }
                            let ty = self.parse_type()?;
                            let ty = annotated(&ty, self.try_parse_attach()?.map(|a| a.0), true);
                            inputs.push(format!("{arg} {ty}"));
                        } else {
                            let (mut arg, pos) = self.expect_ident("API-Berechtigung")?;
                            if self.eat(&TokenKind::Colon) {
                                arg.push(':');
                                if self.eat(&TokenKind::Fn) {
                                    arg.push_str("def");
                                } else {
                                    arg.push_str(&self.expect_ident("Berechtigung")?.0);
                                }
                            }
                            let valid = match arg.as_str() {
                                "build:def" | "build:templ" => template,
                                "fs:write" | "fs:read" | "os:exec" => true,
                                "stdout" | "stderr" | "cli:args" | "network" | "env:read"
                                | "ffi:c" | "ffi:rs" => !template,
                                _ => false,
                            };
                            if !valid || !permissions.insert(arg) {
                                return Err(PhosError::new(
                                    self.file,
                                    pos,
                                    "Ungültige oder doppelte API-Berechtigung",
                                ));
                            }
                        }
                        self.expect(&TokenKind::Newline, "API-Zeilenumbruch")?;
                        self.skip_newlines();
                    }
                    self.skip_newlines();
                    continue;
                }
                "output" => {
                    let ty = self.parse_type()?;
                    output = annotated(&ty, self.try_parse_attach()?.map(|a| a.0), false);
                }
                "errors" => errors = crate::fingerprint::canonical_type(&self.parse_type()?),
                _ => {
                    return Err(PhosError::new(
                        self.file,
                        at,
                        format!("Unbekanntes API-Feld {field}"),
                    ));
                }
            }
            self.expect(&TokenKind::Newline, "API-Zeilenumbruch")?;
            self.skip_newlines();
        }
        let last_line = self.tokens[..self.pos]
            .iter()
            .rev()
            // Newline carries the closing line of a triple-quoted description.
            .find(|t| t.kind == TokenKind::Newline)
            .unwrap()
            .span
            .line;
        self.bump();
        for field in ["version", "input", "output", "errors"] {
            if !seen.contains(field) {
                return Err(PhosError::new(
                    self.file,
                    span,
                    format!("API-Feld {field} fehlt"),
                ));
            }
        }
        if removed.is_some() != migration.is_some() {
            return Err(PhosError::new(
                self.file,
                span,
                "API benötigt removed und migration zusammen",
            ));
        }
        let result = if errors == "None" {
            output
        } else {
            format!("Result[{output},{errors}]")
        };
        let mut signature = signature(&name, &generics, &inputs, &result);
        if template {
            signature.insert_str(0, "templ ");
        }
        Ok((
            Contract {
                template,
                docs,
                name,
                version,
                signature,
                errors,
                permissions,
                removed,
                migration,
                span,
                last_line,
            },
            tests,
        ))
    }

    pub(super) fn parse_test(&mut self) -> Result<Test, PhosError> {
        let span = self.bump().span;
        let name = self.text_field()?;
        self.expect(&TokenKind::Colon, "Test-Doppelpunkt")?;
        self.in_test = true;
        let body = self.parse_block()?;
        self.in_test = false;
        Ok(Test { name, span, body })
    }

    pub(super) fn parse_assert(&mut self) -> Result<Stmt, PhosError> {
        let span = self.bump().span;
        let value = self.parse_expr()?;
        let expr = Expr::Call {
            callee: Box::new(Expr::Ident("#assert".into(), span)),
            args: vec![CallArg {
                name: None,
                value,
                span,
            }],
            span,
        };
        Ok(Stmt::Expr { expr, span })
    }
}
