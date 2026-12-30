//! Display the ranked measurements without changing measurement or ranking.
use std::{fmt::Write as _, time::Duration};

fn duration_text(duration: Duration) -> String {
    let ns = duration.as_nanos();
    if ns < 1_000 {
        return format!("{ns} ns");
    }
    const UNITS: [(u128, &str); 3] = [(1_000, "µs"), (1_000_000, "ms"), (1_000_000_000, "s")];
    let mut index = if ns >= UNITS[2].0 {
        2
    } else if ns >= UNITS[1].0 {
        1
    } else {
        0
    };
    loop {
        let (unit, label) = UNITS[index];
        // Integer half-up rounding to hundredths; Duration::MAX in ns plus
        // this sub-unit offset still fits u128.
        let step = unit / 100;
        let rounded = (ns + step / 2) / step;
        if rounded >= 100_000 && index < UNITS.len() - 1 {
            index += 1;
            continue;
        }
        return format!("{}.{:02} {label}", rounded / 100, rounded % 100);
    }
}

pub(super) fn report(
    rows: &[(String, Duration)],
    n: usize,
    total: usize,
    terminal: bool,
) -> String {
    let shown = n.min(rows.len());
    let measured = rows.len();
    let unmeasured = total - measured;
    let mut out = String::new();
    if terminal {
        writeln!(out, "Langsamste Tests · {shown} angezeigt · {measured} gemessen · {unmeasured} ohne Messwert").unwrap();
        let durations: Vec<_> = rows[..shown]
            .iter()
            .map(|(_, duration)| duration_text(*duration))
            .collect();
        let width = durations
            .iter()
            .map(|text| text.chars().count())
            .max()
            .unwrap_or(0);
        for ((id, _), duration) in rows[..shown].iter().zip(durations) {
            writeln!(out, "  {duration:>width$}  {id}").unwrap();
        }
    } else {
        writeln!(out, "Langsamste Tests (Ausführung, ns): {shown} von {measured} gemessen; {unmeasured} ohne Messwert").unwrap();
        for (id, duration) in &rows[..shown] {
            writeln!(out, "slowest\t{}\t{id}", duration.as_nanos()).unwrap();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_boundaries_and_rounding_carry() {
        for (ns, expected) in [
            (0, "0 ns"),
            (999, "999 ns"),
            (1_000, "1.00 µs"),
            (1_004, "1.00 µs"),
            (1_005, "1.01 µs"),
            (999_994, "999.99 µs"),
            (999_995, "1.00 ms"),
            (1_000_000, "1.00 ms"),
            (999_994_999, "999.99 ms"),
            (999_995_000, "1.00 s"),
            (1_000_000_000, "1.00 s"),
            (1_005_000_000, "1.01 s"),
        ] {
            assert_eq!(duration_text(Duration::from_nanos(ns)), expected, "{ns}");
        }
        assert_eq!(duration_text(Duration::MAX), "18446744073709551616.00 s");
    }
    #[test]
    fn stable_machine_format_and_terminal_counters_alignment() {
        let rows = vec![
            ("long".into(), Duration::from_nanos(1_234_567)),
            ("short".into(), Duration::from_nanos(999)),
            ("zero".into(), Duration::ZERO),
        ];
        assert_eq!(
            report(&rows, 2, 4, true),
            "Langsamste Tests · 2 angezeigt · 3 gemessen · 1 ohne Messwert\n  1.23 ms  long\n   999 ns  short\n"
        );
        assert_eq!(
            report(&rows, 10, 4, false),
            "Langsamste Tests (Ausführung, ns): 3 von 3 gemessen; 1 ohne Messwert\nslowest\t1234567\tlong\nslowest\t999\tshort\nslowest\t0\tzero\n"
        );
        assert_eq!(
            report(&[], 3, 2, true),
            "Langsamste Tests · 0 angezeigt · 0 gemessen · 2 ohne Messwert\n"
        );
        assert_eq!(
            report(&rows, 10, 4, true),
            "Langsamste Tests · 3 angezeigt · 3 gemessen · 1 ohne Messwert\n  1.23 ms  long\n   999 ns  short\n     0 ns  zero\n"
        );
    }
}
