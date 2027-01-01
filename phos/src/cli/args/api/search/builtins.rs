use super::{Hit, Source};

// Built-in modules and the runtime prelude are available without the stdlib.
pub(super) fn collect(add: &mut impl FnMut(Hit)) {
    let program = &*phos::compute::DECLARATIONS;
    if let Some(module) = &program.module_docs {
        add(Hit {
            source: Source::Core,
            kind: "module",
            name: phos::compute::NAME.into(),
            description: module.docs.searchable_text(),
            file: "<Compiler>".into(),
            line: 0,
        });
    }
    for api in &program.apis {
        add(Hit {
            source: Source::Core,
            kind: "def",
            name: format!("{}:{}", phos::compute::NAME, api.name),
            description: api.docs.searchable_text(),
            file: "<Compiler>".into(),
            line: 0,
        });
    }
    for (kind, name, description) in [
        ("type", "Int", "Vorzeichenbehaftete Ganzzahl mit 64 Bit."),
        ("type", "I32", "Vorzeichenbehaftete Ganzzahl mit 32 Bit."),
        ("type", "I64", "Vorzeichenbehaftete Ganzzahl mit 64 Bit."),
        ("type", "U8", "Vorzeichenlose Ganzzahl mit 8 Bit."),
        ("type", "U32", "Vorzeichenlose Ganzzahl mit 32 Bit."),
        ("type", "U64", "Vorzeichenlose Ganzzahl mit 64 Bit."),
        ("type", "Usize", "Vorzeichenlose Ganzzahl für Indizes."),
        ("type", "F64", "Gleitkommazahl mit 64 Bit."),
        ("type", "Bool", "Wahrheitswert true oder false."),
        ("type", "Str", "String für Text und Literale."),
        ("type", "I8", "Vorzeichenbehaftete Ganzzahl mit 8 Bit."),
        ("type", "I16", "Vorzeichenbehaftete Ganzzahl mit 16 Bit."),
        ("type", "I128", "Vorzeichenbehaftete Ganzzahl mit 128 Bit."),
        ("type", "U16", "Vorzeichenlose Ganzzahl mit 16 Bit."),
        ("type", "U128", "Vorzeichenlose Ganzzahl mit 128 Bit."),
        ("type", "F32", "Gleitkommazahl mit 32 Bit."),
        ("type", "Float", "Gleitkommazahl mit 64 Bit."),
        ("type", "Char", "Ein Unicode-Zeichen."),
        ("type", "Map", "Nach Schlüssel geordnete Einträge."),
        ("type", "AnyErr", "Gemeinsamer Fehlertyp."),
        ("type", "None", "Kein Wert."),
        ("type", "List", "Liste von Werten desselben Typs."),
        ("type", "Result", "Ergebnis mit Erfolgswert oder Fehler."),
        ("def", "print", "Gibt Werte als Textzeile aus."),
        ("def", "len", "Anzahl der Einträge einer Liste."),
        ("def", "Some", "Verpackt einen Wert vom Typ T als T?."),
        ("def", "Ok", "Erzeugt den Erfolgsfall eines Result."),
        ("def", "Err", "Erzeugt den Fehlerfall eines Result."),
    ] {
        add(Hit {
            source: Source::Core,
            kind,
            name: name.into(),
            description: description.into(),
            file: "<Compiler>".into(),
            line: 0,
        });
    }
}
