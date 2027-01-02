use super::{Hit, Source};

// Names understood by codegen and the runtime prelude without an import.
pub(super) fn collect(add: &mut impl FnMut(Hit)) {
    for (kind, name, description) in [
        (
            "type",
            "BigInt",
            "Ganze Zahl mit Vorzeichen und dynamischer Bitbreite. Division mit //, Rest mit %.",
        ),
        (
            "type",
            "Rational",
            "Exakter Bruch aus zwei BigInt-Werten. Division mit /, Dezimalliterale ohne Rundung.",
        ),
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
        ("type", "I256", "Vorzeichenbehaftete Ganzzahl mit 256 Bit."),
        ("type", "U256", "Vorzeichenlose Ganzzahl mit 256 Bit."),
        ("type", "I512", "Vorzeichenbehaftete Ganzzahl mit 512 Bit."),
        ("type", "U512", "Vorzeichenlose Ganzzahl mit 512 Bit."),
        (
            "type",
            "I1024",
            "Vorzeichenbehaftete Ganzzahl mit 1024 Bit.",
        ),
        ("type", "U1024", "Vorzeichenlose Ganzzahl mit 1024 Bit."),
        (
            "type",
            "I2048",
            "Vorzeichenbehaftete Ganzzahl mit 2048 Bit.",
        ),
        ("type", "U2048", "Vorzeichenlose Ganzzahl mit 2048 Bit."),
        (
            "type",
            "I4096",
            "Vorzeichenbehaftete Ganzzahl mit 4096 Bit.",
        ),
        (
            "type",
            "F128",
            "Binäre Gleitkommazahl mit 128 Bit und 113 Bit Genauigkeit.",
        ),
        (
            "type",
            "F256",
            "Binäre Gleitkommazahl mit 256 Bit und 237 Bit Genauigkeit.",
        ),
        (
            "type",
            "F512",
            "Binäre Gleitkommazahl mit 512 Bit und 489 Bit Genauigkeit.",
        ),
        (
            "type",
            "F1024",
            "Binäre Gleitkommazahl mit 1024 Bit und 997 Bit Genauigkeit.",
        ),
        (
            "type",
            "F2048",
            "Binäre Gleitkommazahl mit 2048 Bit und 2017 Bit Genauigkeit.",
        ),
        (
            "type",
            "F4096",
            "Binäre Gleitkommazahl mit 4096 Bit und 4061 Bit Genauigkeit.",
        ),
        ("type", "U4096", "Vorzeichenlose Ganzzahl mit 4096 Bit."),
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
