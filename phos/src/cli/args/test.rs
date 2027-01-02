use super::api::test_files;
use phos::{
    comptime::BuildContext,
    driver::{Driver, PreparedTests, TestDiscovery},
    test_id::{TestId, TestNameFilter, TestObserver},
};
use std::collections::HashSet;
use std::{fs, io::IsTerminal, path::Path, time::Duration};

#[path = "test_since.rs"]
mod since;
#[path = "test_times.rs"]
mod times;

pub const SKILL: &str = r##"phos test [PFAD] [-p dev|prod] [--list] [--since REF|auto] [--explain] [--filter NAME | -f NAME] [--exact] [--slowest N] [--timeout MS] [--timings]

Führt benannte Tests auf Dateiebene und in aktiven API-Blöcken aus. Der
Standardpfad ist der aktuelle Ordner. Ein Datei- oder Ordnerpfad grenzt
die Auswahl ein. Das Profil ist standardmäßig dev. Mit -p prod prüfst du
die Produktionszweige und führst die Tests optimiert aus.

Phos durchsucht auch .tests/ und dessen Unterordner nach .phos-Dateien.
Andere versteckte Ordner wie .dev/ und .bench/ bleiben außen vor. Testdateien
importieren die zu prüfenden Module explizit. Mit phos test .tests führst du
nur die Tests in diesem Verzeichnisbaum aus.

    phos test --list
    phos test main.phos -f "positive Zahl" --exact
    phos test . --timeout 1000 --slowest 5 --timings
    phos test --since HEAD --explain

--list liefert je Fall drei tabgetrennte Felder mit stabiler ID, Testname
und Quelle samt Zeile. Die ID enthält Paket oder absoluten Skriptpfad,
Datei, Namen und Vorkommen gleichnamiger Tests. Verschobene Zeilen ändern
sie nicht. Die Liste entsteht offline ohne rustc oder Testausführung. Phos
lädt dazu den Quellgraphen des gewählten Profils und expandiert Templates. Git-Abhängigkeiten
müssen lokal vorliegen.

--filter sucht eine wörtliche Zeichenfolge im Namen mit Beachtung der
Großschreibung. --exact verlangt den ganzen Namen. Beginnt er mit einem
Bindestrich, verwende --filter=NAME. Ein Filter ohne Treffer liefert
Exit-Code 1, auch zusammen mit --list.

--since REF prüft betroffene Tests seit dem gemeinsamen Git-Vorfahren
mit REF, einschließlich lokaler Änderungen. Nur eindeutig bestimmbare,
kleine lokale Quellgraphen werden eingeschränkt. Öffentliche Reexporte
mit include fallen zunächst auf den vollen gewählten Testumfang zurück,
auch wenn eine geänderte Datei ein solches Include nur in Basis, HEAD oder
Index besaß.
Eine einzelne neu
versionierte gewöhnliche Testdatei auf Projektebene kann bei unveränderten
übrigen Dateien und eindeutig isolierten importfreien Graphen allein gewählt
werden. Eine einzelne entfernte gewöhnliche Testdatei auf Projektebene
führt im vollständigen Projektumfang zu null betroffenen verbleibenden
Tests, wenn alle früheren und aktuellen Quellen isoliert und die
verbleibenden Dateien unverändert sind. Eine einzelne identisch
umbenannte isolierte Testdatei wird nur mit ihrer neuen Test-ID
ausgewählt. Eine identische versionierte Umbenennung auf Projektebene
mit genau einer ebenfalls versionierten direkten relativen Importänderung
von altem zu neuem Namen nutzt die nachgewiesenen alten und neuen
Importkanten; andere Kanten und Dateien bleiben unverändert. Bei genau
einer entfernten gewöhnlichen Quelle und einer
veränderten verbleibenden Quelle auf Projektebene bleiben möglicherweise
frühere Import-Abhängigkeiten konservativ ausgewählt. Nur nachweislich
unveränderte importfreie unabhängige Testdateien oder vollständig
nachweisbar unveränderte einfache relative Abhängigkeitsgraphen werden
übersprungen; das rekonstruiert den früheren Graphen nicht vollständig.
Bei Unsicherheit bleibt der gesamte gewählte Testumfang erhalten. Das gilt
stets auf Nicht-Unix-Systemen (z. B. Windows) und bei nicht versionierten
oder ignorierten Dateien im Projekt, auch erzeugten Ausgaben.
--since auto verwendet lokal den vorhandenen symbolischen origin/HEAD,
nicht einen geratenen Branch. In
GitHub Actions kann die Basis aus einem vertrauenswürdigen lokalen
pull_request-/pull_request_target-Ereignis mit überprüften Basis- und
Head-Commits und passendem Checkout stammen. Andere CI-Umgebungen,
fehlende oder uneindeutige Basisdaten bewahren den vollständigen Umfang.
Es gibt keinen Fetch. --explain verlangt --since und nennt den aufgelösten
Commit, gemeinsamen Vorfahren, die Zahl geänderter Pfade und ausgewählter
Tests sowie die Auswahlentscheidung auf stderr, auch bei der Testausführung.
Mit --list bleibt stdout die ID-Liste, sonst die normale Testausgabe.

Jeder Test läuft als separates natives Programm mit deinen Rechten.
Verwende nur vertrauenswürdige Projekte. --timeout MS begrenzt die Laufzeit
des direkten Testprozesses ab Start. Beim Ablauf meldet Phos TIMEOUT,
wertet den Fall als fehlgeschlagen und fährt mit den übrigen Tests fort.
Die Frist umfasst weder Kompilierung noch selbst gestartete weitere Prozesse.

--slowest N zeigt auf stderr die N längsten Laufzeiten. Umgeleitet stehen
die Werte als TSV mit Nanosekunden und ID bereit. Mit --timeout zählen
Messungen im Testkörper, bei Zeitüberschreitung dient die Frist als
Rangwert. Beide Optionen verlangen positive ganze Zahlen und schließen
--list aus. --timings misst separat Compilerphasen und Cacheentscheidungen.

Ein ausführbares Beispiel findest du mit phos skill api contracts."##;

fn has_tests(root: &Path, path: &Path) -> Result<bool, String> {
    let src = phos::timings::measure("filesystem", || fs::read_to_string(path))
        .map_err(|e| e.to_string())?;
    // Match the existing runner's directory selection (including API tests).
    Ok(!root.is_dir()
        || src
            .lines()
            .any(|line| line.split_whitespace().next() == Some("test")))
}

/// The global timings scanner must not consume an option's value.
pub(crate) fn takes_filter_value(arg: &str) -> bool {
    matches!(
        arg,
        "-p" | "--filter" | "-f" | "--slowest" | "--timeout" | "--since"
    )
}

fn parse_timeout(value: &str) -> Result<Duration, String> {
    if !value.is_empty()
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && let Ok(ms) = value.parse::<u64>()
        && ms > 0
    {
        return Ok(Duration::from_millis(ms));
    }
    Err("--timeout erwartet eine positive ganze Zahl (Millisekunden)".into())
}

fn parse_slowest(value: &str) -> Result<usize, String> {
    if !value.is_empty()
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && let Ok(n) = value.parse::<usize>()
        && n != 0
    {
        return Ok(n);
    }
    Err("--slowest erwartet eine positive ganze Zahl".into())
}

/// Register only selected identities and keep the resolved graph only
/// if at least one test in it will execute. Dropping excluded graphs here
/// bounds their retention to a single file during the preflight.
fn retain_selected_graph(
    prepared: PreparedTests,
    filter: Option<&TestNameFilter<'_>>,
    ids: &mut HashSet<TestId>,
) -> Result<Option<PreparedTests>, String> {
    let mut selected = false;
    for test in prepared.descriptors() {
        if filter.is_some_and(|filter| !filter.matches(test)) {
            continue;
        }
        if !ids.insert(test.id.clone()) {
            return Err(format!("Mehrdeutige Test-ID: {}", test.id));
        }
        selected = true;
    }
    Ok(selected.then_some(prepared))
}

fn rank(rows: &mut [(String, Duration)]) {
    rows.sort_by(|(left_id, left), (right_id, right)| {
        right.cmp(left).then_with(|| left_id.cmp(right_id))
    });
}

pub fn run(args: &[String]) -> Result<bool, String> {
    let mut list = false;
    let mut slowest = None;
    let mut timeout = None;
    let mut exact = false;
    let mut name = None;
    let mut target = None;
    let mut profile = None;
    let mut revision = None;
    let mut explain = false;
    const EXPECTED: &str = "Erwartet Datei oder Ordner, optional -p dev|prod, --list, --since REF, --explain und --filter NAME (-f NAME) [--exact] [--slowest N] [--timeout MS]";
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-p" if profile.is_none() => {
                profile = Some(match args.next().map(String::as_str) {
                    Some("dev") => BuildContext::dev(),
                    Some("prod") => BuildContext::prod(),
                    _ => return Err(EXPECTED.into()),
                });
            }
            "--list" if !list => list = true,
            "--exact" if !exact => exact = true,
            "--explain" if !explain => explain = true,
            "--since" if revision.is_none() => {
                let value = args.next().ok_or(EXPECTED)?.as_str();
                if value.is_empty() || value.starts_with('-') {
                    return Err(EXPECTED.into());
                }
                revision = Some(value);
            }
            value if revision.is_none() && value.starts_with("--since=") => {
                let value = value.strip_prefix("--since=").unwrap();
                if value.is_empty() || value.starts_with('-') {
                    return Err(EXPECTED.into());
                }
                revision = Some(value);
            }
            "--timeout" if timeout.is_none() => {
                timeout = Some(parse_timeout(args.next().ok_or(EXPECTED)?)?);
            }
            value if timeout.is_none() && value.starts_with("--timeout=") => {
                timeout = Some(parse_timeout(value.strip_prefix("--timeout=").unwrap())?);
            }
            "--slowest" if slowest.is_none() => {
                slowest = Some(parse_slowest(args.next().ok_or(EXPECTED)?)?);
            }
            value if slowest.is_none() && value.starts_with("--slowest=") => {
                slowest = Some(parse_slowest(value.strip_prefix("--slowest=").unwrap())?);
            }
            value if matches!(value, "--filter" | "-f") && name.is_none() => {
                let value = args.next().ok_or(EXPECTED)?;
                if value.is_empty() || value.starts_with('-') {
                    return Err(EXPECTED.into());
                }
                name = Some(value.as_str());
            }
            value
                if name.is_none()
                    && (value.starts_with("--filter=") || value.starts_with("-f=")) =>
            {
                let value = value
                    .strip_prefix("--filter=")
                    .or_else(|| value.strip_prefix("-f="))
                    .expect("matched filter option");
                if value.is_empty() {
                    return Err(EXPECTED.into());
                }
                name = Some(value);
            }
            arg if target.is_none() && !arg.starts_with('-') => {
                target = Some(Path::new(arg));
            }
            _ => return Err(EXPECTED.into()),
        }
    }
    if (exact && name.is_none())
        || (list && (slowest.is_some() || timeout.is_some()))
        || (explain && revision.is_none())
    {
        return Err(EXPECTED.into());
    }
    let ctx = profile.unwrap_or_else(BuildContext::dev);
    let name_filter = name.map(|name| TestNameFilter { name, exact });
    let root = target.unwrap_or(Path::new("."));
    let mut paths = phos::timings::measure("filesystem-discovery", || test_files(root))?;
    let selection = if let Some(revision) = revision {
        match since::select(root, &paths, revision, &ctx, name_filter.as_ref(), list) {
            Ok(selection) => {
                if name_filter.is_some() && !selection.filter_matched {
                    return Err("Keine Tests entsprechen dem Namensfilter im gewählten Ziel".into());
                }
                if explain {
                    eprintln!(
                        "--since: Basis {}{}; gemeinsamer Vorfahr {}; {} geänderte Pfade; {} von {} Tests ausgewählt.",
                        selection.basis_label,
                        selection.requested,
                        selection.base,
                        selection.changed_paths,
                        selection.selected_tests,
                        selection.scoped_tests,
                    );
                    for (path, selected) in &selection.decisions {
                        eprintln!(
                            "{}: {}",
                            path.display(),
                            if *selected {
                                "ausgewählt"
                            } else {
                                "nicht betroffen oder ausgefiltert"
                            }
                        );
                    }
                }
                Some(selection)
            }
            Err(reason) => {
                eprintln!(
                    "--since: {reason}; alle Tests im gewählten Umfang werden berücksichtigt."
                );
                paths = phos::timings::measure("filesystem-discovery", || test_files(root))?;
                None
            }
        }
    } else {
        None
    };
    if list && let Some(selection) = &selection {
        for (_, prepared) in &selection.graphs {
            for test in prepared
                .descriptors()
                .iter()
                .filter(|test| name_filter.as_ref().is_none_or(|f| f.matches(test)))
            {
                println!(
                    "{}\t{:?}\t{:?}:{}",
                    test.id, test.id.name, test.id.source, test.line
                );
            }
        }
        return Ok(true);
    }
    if list {
        let discovery = TestDiscovery::open().map_err(|e| e.render())?;
        let mut tests = Vec::new();
        let mut ids = HashSet::new();
        for path in paths {
            if has_tests(root, &path)? {
                for test in discovery
                    .list_file_with_context(&path, &ctx)
                    .map_err(|e| e.render())?
                {
                    if !ids.insert(test.id.clone()) {
                        return Err(format!("Mehrdeutige Test-ID: {}", test.id));
                    }
                    if name_filter
                        .as_ref()
                        .is_none_or(|filter| filter.matches(&test))
                    {
                        tests.push(test);
                    }
                }
            }
        }
        if tests.is_empty() && name_filter.is_some() {
            return Err("Keine Tests entsprechen dem Namensfilter im gewählten Ziel".into());
        }
        for test in tests {
            println!(
                "{}\t{:?}\t{:?}:{}",
                test.id, test.id.name, test.id.source, test.line
            );
        }
        return Ok(true);
    }

    let preflight = timeout.is_some() || slowest.is_some();
    let driver = Driver::new().map_err(|e| e.render())?;
    let mut plan = Vec::new();
    let mut ids = HashSet::new();
    let precise = selection.is_some();
    if let Some(selection) = selection {
        plan.extend(
            selection
                .graphs
                .into_iter()
                .map(|(path, prepared)| (path, Some(prepared))),
        );
    } else {
        for path in paths {
            if preflight {
                if !has_tests(root, &path)? {
                    continue;
                }
                let prepared = driver
                    .prepare_test_file_with_context(&path, &ctx)
                    .map_err(|e| e.render())?;
                if let Some(prepared) =
                    retain_selected_graph(prepared, name_filter.as_ref(), &mut ids)?
                {
                    plan.push((path, Some(prepared)));
                }
            } else {
                plan.push((path, None));
            }
        }
    }
    let mut total = 0;
    let mut failed = 0;
    let mut rows = Vec::new();
    for (path, prepared) in plan {
        let prepared = match prepared {
            Some(prepared) => prepared,
            None => {
                if !has_tests(root, &path)? {
                    continue;
                }
                driver
                    .prepare_test_file_with_context(&path, &ctx)
                    .map_err(|e| e.render())?
            }
        };
        let mut record = |descriptor: &phos::test_id::TestDescriptor, duration| {
            rows.push((descriptor.id.to_string(), duration));
        };
        let observer: Option<&mut TestObserver<'_>> = slowest.map(|_| &mut record as _);
        let (count, failures) = driver
            .execute_prepared_tests(prepared, name_filter.as_ref(), observer, timeout)
            .map_err(|e| e.render())?;
        total += count;
        failed += failures;
    }
    if total == 0 && name_filter.is_some() && !precise {
        return Err("Keine Tests entsprechen dem Namensfilter im gewählten Ziel".into());
    }
    println!("{total} Tests, {failed} fehlgeschlagen");
    if let Some(n) = slowest {
        rank(&mut rows);
        eprint!(
            "{}",
            times::report(&rows, n, total, std::io::stderr().is_terminal())
        );
    }
    Ok(failed == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    #[test]
    fn preflight_discards_prepared_graphs_without_selected_tests() {
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let root =
            std::env::temp_dir().join(format!("phos-preflight-retention-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let cleanup = Cleanup(root.clone());
        fs::write(root.join("phos.toml"), "name = \"probe\"\n").unwrap();
        fs::write(
            root.join("excluded.phos"),
            "test \"skip\":\n    assert true\n",
        )
        .unwrap();
        fs::write(
            root.join("selected.phos"),
            "test \"skip\":\n    assert true\ntest \"chosen\":\n    assert true\ntest \"chosen\":\n    assert true\n",
        )
        .unwrap();
        let driver = Driver::with_cache_dir(root.join("cache")).unwrap();
        let filter = TestNameFilter {
            name: "chosen",
            exact: true,
        };
        let mut ids = HashSet::new();
        let excluded = driver
            .prepare_test_file(&root.join("excluded.phos"))
            .unwrap();
        assert!(
            retain_selected_graph(excluded, Some(&filter), &mut ids)
                .unwrap()
                .is_none()
        );
        assert!(ids.is_empty());

        let selected = driver
            .prepare_test_file(&root.join("selected.phos"))
            .unwrap();
        let retained = retain_selected_graph(selected, Some(&filter), &mut ids)
            .unwrap()
            .expect("selected file is retained");
        assert_eq!(retained.descriptors().len(), 3); // unfiltered graph, stable ordinals
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().all(|id| id.name == "chosen"));
        let duplicate = driver
            .prepare_test_file(&root.join("selected.phos"))
            .unwrap();
        assert!(retain_selected_graph(duplicate, Some(&filter), &mut ids).is_err());
        drop(retained);
        drop(driver);
        drop(cleanup);
    }

    #[test]
    fn controlled_slowest_rank_and_ties() {
        let mut rows = vec![
            ("b".into(), Duration::from_nanos(10)),
            ("z".into(), Duration::from_nanos(1)),
            ("a".into(), Duration::from_nanos(10)),
            ("c".into(), Duration::from_nanos(12)),
        ];
        rank(&mut rows);
        assert_eq!(
            rows.iter()
                .take(2)
                .map(|row| row.0.as_str())
                .collect::<Vec<_>>(),
            ["c", "a"]
        );
        assert_eq!(
            rows.iter()
                .take(99)
                .map(|row| row.0.as_str())
                .collect::<Vec<_>>(),
            ["c", "a", "b", "z"]
        );
        // Durations that display identically still use the exact order.
        let mut close = vec![
            ("a".into(), Duration::from_nanos(1_000_001)),
            ("z".into(), Duration::from_nanos(1_000_002)),
        ];
        rank(&mut close);
        assert!(times::report(&close, 2, 2, true).ends_with("  1.00 ms  z\n  1.00 ms  a\n"));
        assert_eq!(parse_slowest("3").unwrap(), 3);
        for bad in [
            "0",
            "",
            "-1",
            "+1",
            "1.5",
            "999999999999999999999999999999999999999",
        ] {
            assert!(parse_slowest(bad).is_err());
        }
    }
}
