use phos::driver::{CompileError, Driver};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Project(PathBuf, Driver);
impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target/tmp")
            .join(format!(
                "units-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("phos.toml"),
            "[package]\nnamespace = \"test/units\"\n",
        )
        .unwrap();
        let driver = Driver::with_cache_dir(dir.join("cache")).unwrap();
        Self(dir, driver)
    }
    fn source(&self, src: &str) {
        fs::write(self.0.join("main.phos"), src).unwrap();
    }
    fn run(&self, prod: bool) -> String {
        let (out, _) = self
            .1
            .run(&self.0.join("main.phos"), prod)
            .unwrap_or_else(|e| panic!("{}", e.render()));
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    }
    fn reject(&self, src: &str, msg: &str) {
        self.source(src);
        let err = self.1.check(&self.0.join("main.phos")).unwrap_err();
        assert!(
            matches!(err, CompileError::Frontend(_)) && err.render().contains(msg),
            "{src}\n{}",
            err.render()
        );
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const MONEY: &str = r#"type Money unit I64:
    base Cent "ct"
    Euro := 100 Cent "€"
    Third := 1/3 Cent "third"
"#;

#[test]
fn integer_money_is_exact_and_copy() {
    let p = Project::new();
    p.source(&format!(
        r#"{MONEY}
def pay(price Money) -> Money:
    return price

def main():
    price := 100 Money.Euro + 50 Money.Cent
    extra Money := 12 Euro
    print(price.to(Money.Cent), price.to(Money.Euro))
    print(pay(12 Euro), extra * 3, price // 2, price - extra)
    print(9007199254740993 Money.Cent, 0.29 Money.Euro, 3 Money.Third)
    print(price > extra, price != extra, pay(extra) == extra)
"#
    ));
    let rs = p.1.emit_rust(&p.0, false).unwrap();
    assert!(rs.contains("#[repr(transparent)]") && rs.contains("pub struct Money(pub i64)"));
    assert_eq!(
        p.run(false),
        "10050 100.5\n1200 3600 5025 8850\n9007199254740993 29 1\ntrue true true\n"
    );
}

#[test]
fn cache_tracks_factors_and_literal_suffixes() {
    let p = Project::new();
    let src = format!("{MONEY}\ndef main():\n    print(2 Money.Euro)\n");
    p.source(&src);
    assert_eq!(p.run(false), "200\n");
    p.source(&src.replace("100 Cent", "20 Cent"));
    assert_eq!(p.run(false), "40\n");
    p.source(
        &src.replace("100 Cent", "20 Cent")
            .replace("2 Money.Euro", "2 Money.Cent"),
    );
    assert_eq!(p.run(false), "2\n");
}

#[test]
fn user_dimensions_and_struct_fields() {
    let p = Project::new();
    let src = r#"type Jobs unit F64:
    base Job "job"

type Duration unit F64:
    base Tick "tick"

type Throughput unit Jobs / Duration:
    base Rate "job/tick"

type Batch all:
    count Jobs

def rate(batch Batch, elapsed Duration) -> Throughput:
    return batch.count / elapsed

def main():
    batch := Batch(count=30 Job)
    speed := rate(batch, 5 Tick)
    speed *= 2
    speed -= 1 Rate
    print(speed.to(Throughput.Rate))
"#;
    p.source(src);
    assert_eq!(p.run(false), "11.0\n");
    p.reject(&src.replace("30 Job", "30 Duration.Tick"), "Dimension");
    p.reject(
        &src.replace("Jobs / Duration", "Jobs / Missing"),
        "Dimension",
    );
}

#[test]
fn local_module_preserves_unit_identity_and_parameter_context() {
    let p = Project::new();
    fs::write(
        p.0.join("wallet.phos"),
        format!("{MONEY}\ndef pay(coord_x Money) -> Money:\n    return coord_x * 2\n"),
    )
    .unwrap();
    p.source("import .wallet\ndef main():\n    total := wallet:pay(12 Euro) + 1 wallet:Money.Cent\n    print(total.to(wallet:Money.Cent))\n");
    for prod in [false, true] {
        assert_eq!(p.run(prod), "2401\n");
    }
    p.reject(
        &format!("import .wallet\n{MONEY}\ndef main():\n    coord_x := wallet:pay(1 Money.Cent)\n"),
        "Dimension",
    );
}

fn measurement_project() -> Project {
    let p = Project::new();
    fs::write(
        p.0.join("units.phos"),
        r#"type Length unit F64:
    base M "m"
    Km := 1000 M "km"
    Cm := 1/100 M "cm"
    Mm := 1/1000 M "mm"

type Time unit F64:
    base Sec "s"
    Hr := 3600 Sec "h"

type Speed unit Length / Time:
    base Mps "m/s"
    Kph := 5/18 Mps "km/h"

type Mass unit F64:
    base Kg "kg"

type Accel unit Speed / Time:
    base Mps2 "m/s²"

type Force unit Mass * Accel:
    base N "N"

type Energy unit Force * Length:
    base J "J"

type Power unit Energy / Time:
    base W "W"

type Area unit Length * Length:
    base M2 "m²"
"#,
    )
    .unwrap();
    p
}

#[test]
fn si_in_dev_and_prod() {
    let p = measurement_project();
    p.source(
        r#"from .units import Length, Time, Speed

def double_speed(speed Speed) -> Speed:
    return speed * 2.0

def main():
    dist := 100 Length.Km + 500 Length.M
    speed := 100 Length.Km / 2 Time.Hr
    fast := double_speed(3 Speed.Mps)
    print(dist.to(Length.M), speed.to(Speed.Kph))
    print(fast.to(Speed.Kph), fast.to(Speed.Mps))
    print((fast * 2 Time.Sec).to(Length.M))
    square := fast * fast
    print((square / fast).to(Speed.Mps))
"#,
    );
    for prod in [false, true] {
        assert_eq!(p.run(prod), "100500.0 50.0\n21.6 6.0\n12.0\n6.0\n");
    }
}

#[test]
fn local_import_and_derived_units() {
    let p = measurement_project();
    p.source(
        r#"from .units import Length, Time, Mass, Accel, Force, Energy, Power, Area

type Acceleration unit Length / Time / Time:
    base A "m/s²"

def main():
    item_d := 12 Length.M
    item_t := 2 Time.Sec
    first_arg Acceleration := item_d / item_t / item_t
    item_f := 2 Mass.Kg * first_arg
    print(first_arg.to(Accel.Mps2), item_f.to(Force.N), (item_f * item_d).to(Energy.J), (item_f * item_d / item_t).to(Power.W))
    print((item_d * item_d).to(Area.M2), 1 Length.Mm < 1 Length.Cm)
"#,
    );
    assert_eq!(p.run(false), "3.0 6.0 72.0 36.0\n144.0 true\n");
}

#[test]
fn invalid_units_fail_in_frontend() {
    let p = measurement_project();
    for (line, msg) in [
        ("coord_x := 10 Length.M + 5 Time.Sec", "Dimension"),
        ("coord_x := 1 Money.Cent + 1 Length.M", "Dimension"),
        ("coord_x := 1 Length.M == 1 Time.Sec", "Dimension"),
        ("coord_x Speed := speed * speed", "Dimension"),
        ("coord_x := dist.to(Speed.Kph)", "Dimension"),
        ("coord_x := 2 * dist Length.M", "Zahlenliteralen"),
        ("coord_x := 1 Money.Third", "ganzzahligen"),
        ("coord_x := 1 Euro", "Zieltyp"),
        ("coord_x := 1 Length.Bad", "Skala"),
        ("coord_x := pay(dist)", "Dimension"),
        ("coord_x := 92233720368547759 Money.Euro", "Zahlenbereich"),
    ] {
        p.reject(&format!("from .units import Length, Time, Speed\n{MONEY}\ndef pay(coord_x Money) -> Money:\n    return coord_x\ndef main():\n    speed := 1 Speed.Mps\n    dist := 1 Length.M\n    {line}\n"),msg);
    }
    p.reject(
        "from .units import Length, Time, Speed\ndef bad(coord_x Speed) -> Speed:\n    return coord_x * coord_x\n",
        "Dimension",
    );
    p.reject(
        "type Bad unit I64:\n    base A \"a\"\n    B := 1/0 A \"b\"\n",
        "positive",
    );
}

#[test]
fn round_once_and_convert_as_number() {
    let p = measurement_project();
    p.source(
        r#"from .units import Length, Time, Speed

def number(item_s Speed) -> F64:
    return item_s.to(Speed.Mps)

def main():
    print(number(0.05 Speed.Kph))
    print(number(3 Speed.Mps) * 2.0)
    print(9007199254740993 Length.M == 9007199254740992 Length.M)
    print(9007199254740995 Length.M == 9007199254740996 Length.M)
"#,
    );
    assert_eq!(p.run(false), "0.013888888888888888\n6\ntrue\ntrue\n");
}

#[test]
fn rejects_invalid_declarations_and_non_numeric_conversions() {
    let p = measurement_project();
    p.reject(
        "type A unit B:\n    base A1 \"a\"\ntype B unit A:\n    base B1 \"b\"\n",
        "zyklisch",
    );
    p.reject(
        "type A unit I64:\n    base One \"a\"\n    One := 2 One \"b\"\n",
        "Doppelte",
    );
    p.reject(
        "from .units import Length\ndef main():\n    coord_x := 1 Time.Sec\n",
        "Skala",
    );
    p.reject(
        "from .units import Length, Time, Speed\ndef bad(item_d Length) -> Length:\n    return item_d.to(Length.M)\n",
        "Dimension",
    );
    p.reject(
        "from .units import Length, Time, Speed\ndef main():\n    coord_x := 3 Length.M\n    coord_y := coord_x M\n",
        "Zahlenliteralen",
    );
}
