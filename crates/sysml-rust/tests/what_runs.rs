//! What the generated Rust does when it is run, held to what the model
//! says -- and, where it cannot be made to say the same, that it says so.

use sysml_rust::plan::{Definition, Plan};
use sysml_semantics::Workspace;

fn workspace(text: &str) -> (Workspace, Vec<sysml_model::ElementId>) {
    let mut ws = Workspace::new();
    for (name, text) in sysml_stdlib::FILES {
        ws.add_file(*name, text);
    }
    let text = format!(
        "package S {{\n\tprivate import ScalarValues::*;\n\tprivate import ISQ::*;\n\
         \tprivate import SI::*;\n{text}\n}}\n"
    );
    let file = ws.add_file("s.sysml", &text);
    assert!(ws.file_parse(file).ok(), "the test model must parse");
    let stats = ws.resolve_all();
    assert_eq!(stats.unresolved, 0, "the test model must resolve");
    let roots = ws.file_roots(file).to_vec();
    (ws, roots)
}

fn generated(text: &str) -> sysml_rust::Generated {
    let (ws, roots) = workspace(text);
    sysml_rust::generate(ws.model(), &roots).unwrap()
}

fn plan_of(text: &str) -> Plan {
    let (mut ws, roots) = workspace(text);
    sysml_rust::plan::of(&mut ws, &roots)
}

fn planned<'p>(plan: &'p Plan, of: &str) -> &'p Definition {
    plan.definitions.iter().find(|it| it.of == of).unwrap()
}

/// What `text` generates, with `main` beside it, compiled and run.
#[track_caller]
fn runs(text: &str, beside: &str, main: &str) -> String {
    let rust = generated(text).rust;
    let at = std::env::temp_dir().join(format!(
        "sysml-rust-runs-{}-{}",
        std::process::id(),
        BUILT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let source = at.with_extension("rs");
    std::fs::write(
        &source,
        format!("{rust}\n{beside}\nfn main() {{\n{main}\n}}\n"),
    )
    .unwrap();
    let out = std::process::Command::new(std::env::var("RUSTC").unwrap_or("rustc".into()))
        .args(["--edition", "2021", "-A", "warnings", "-o"])
        .arg(&at)
        .arg(&source)
        .output()
        .expect("rustc runs");
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(out.status.success(), "{said}\n---\n{rust}");
    let out = std::process::Command::new(&at).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(out.status.success(), "{said}\n---\n{rust}");
    let _ = std::fs::remove_file(&at);
    let _ = std::fs::remove_file(&source);
    rust
}

static BUILT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Four actions that write down that they ran.
const ACTS: &str = "action def A; action def B; action def C; action def D;";
const LOG: &str = "#[derive(Default)] struct Log(String);\n\
    impl A for Log { fn a(&mut self) { self.0.push('a'); } }\n\
    impl B for Log { fn b(&mut self) { self.0.push('b'); } }\n\
    impl C for Log { fn c(&mut self) { self.0.push('c'); } }\n\
    impl D for Log { fn d(&mut self) { self.0.push('d'); } }\n\
    impl Run for Log {}\n\
    fn ran(it: impl FnOnce(&mut Log)) -> String { let mut log = Log::default(); it(&mut log); log.0 }\n";

/// Why `Run` is left to the implementor.
#[track_caller]
fn why_not(text: &str) -> String {
    let rust = generated(&format!("{ACTS}\n{text}")).rust;
    let why = rust
        .lines()
        .find_map(|line| line.strip_prefix("/// Not performed here: "));
    why.unwrap_or_else(|| panic!("`Run` was performed:\n{rust}"))
        .to_string()
}

#[test]
fn a_way_out_of_a_decision_that_ends_there_runs_nothing() {
    runs(
        &format!(
            "{ACTS}\naction def Run {{ in stop : Boolean; first start; then decide;\n\
             if stop then done; else a; action a : A; then done; }}"
        ),
        LOG,
        "assert_eq!(ran(|it| it.run(true)), \"\"); assert_eq!(ran(|it| it.run(false)), \"a\");",
    );
    // and it does not run what comes after the `merge` it never arrives at
    runs(
        &format!(
            "{ACTS}\naction def Run {{ in stop : Boolean; first start; then decide d;\n\
             if stop then a; else b; action a : A; then done;\n\
             action b : B; then m; merge m; then c; action c : C; }}"
        ),
        LOG,
        "assert_eq!(ran(|it| it.run(true)), \"a\"); assert_eq!(ran(|it| it.run(false)), \"bc\");",
    );
    // an `else` that only ends is none
    runs(
        &format!(
            "{ACTS}\naction def Run {{ in go : Boolean; first start; then decide d;\n\
             if go then a; else done; action a : A; then done; }}"
        ),
        LOG,
        "assert_eq!(ran(|it| it.run(true)), \"a\"); assert_eq!(ran(|it| it.run(false)), \"\");",
    );
}

#[test]
fn a_decision_no_one_if_can_say_is_declined() {
    // three ways, two of which meet: what follows runs on those two only
    assert_eq!(
        why_not(
            "action def Run { in n : Integer; first start; then decide d;\n\
             if n == 1 then a; if n == 2 then b; else done;\n\
             action a : A; then m; action b : B; then m; merge m; then c; action c : C; }"
        ),
        "the ways out of `d` do not all arrive at one `merge`, and what comes after it runs on \
         some of them only."
    );
    // two guards onto one step are two ways, and not one of them twice
    assert_eq!(
        why_not(
            "action def Run { in n : Integer; first start; then decide d;\n\
             if n == 1 then a; if n == 2 then a; else b; action a : A; action b : B; }"
        ),
        "the ways out of `d` meet again other than at a `merge`, at `a`."
    );
    // where a way goes is no step of this behaviour
    assert_eq!(
        why_not(
            "action elsewhere : A;\n\
             action def Run { in q : Boolean; first start; then decide d;\n\
             if q then elsewhere; else a; action a : A; }"
        ),
        "a `decide` leads to `elsewhere`, which is no step beside it."
    );
    // a guard is honoured on the way out of a `decide`, to `done` too
    assert_eq!(
        why_not("action def Run { in q : Boolean; action a : A; if q then done; }"),
        "the succession out of `a` is guarded, and a guard is honoured here only on the way out \
         of a `decide`."
    );
}

#[test]
fn a_behaviour_does_what_it_inherits() {
    let rust = runs(
        "action def Put { in y : Real; }\n\
         action def Got { out v : Integer; }\n\
         action def P0 { in x : Real; action a : Put { in y = x; } }\n\
         action def P1 :> P0 { action b : Put { in y = 2; } }\n\
         action def Base { in force : Real; out heat : Real; }\n\
         action def Brake :> Base;\n\
         action def Pipe { action s : Got; action k : Put; flow from s.v to k.y; }\n\
         action def Pipe2 :> Pipe { action :>> k : Put; }\n\
         calc def Twice { in x : Real; return r : Real; }\n\
         calc def Really :> Twice { return :>> r = x * 2; }\n\
         calc def Sum { in a : Real; in b : Real; return : Real = a - b; }\n\
         calc def Over :> Sum { in far : Real; in near : Real; }\n\
         calc def More :> Sum { in :>> b; in c : Real; }",
        "#[derive(Default)] struct Log(Vec<f64>);\n\
         impl Put for Log { fn put(&mut self, y: f64) { self.0.push(y); } }\n\
         impl Got for Log { fn got(&mut self) -> i64 { 7 } }\n\
         impl P1 for Log {}\n impl Pipe2 for Log {}\n\
         impl Brake for Log { fn brake(&mut self, force: f64) -> f64 { force } }",
        "let mut log = Log::default(); log.p1(5.0); log.0.sort_by(f64::total_cmp);\n\
         assert_eq!(log.0, [2.0, 5.0]);\n\
         let mut log = Log::default(); log.pipe2(); assert_eq!(log.0, [7.0]);\n\
         assert_eq!(log.brake(1.0), 1.0);\n\
         assert_eq!(really(4.0), 8.0);\n\
         assert_eq!(over(5.0, 3.0), 2.0);\n",
    );
    // the parameters a definition declares come before those it inherits
    assert!(rust.contains("pub fn over(far: f64, near: f64) -> f64 {\n    far - near\n}"));
    assert!(
        rust.contains("pub fn more(b: f64, c: f64, a: f64) -> f64 {"),
        "{rust}"
    );
}

#[test]
fn a_behaviour_made_of_itself_by_inheriting_it_is_no_circle_of_traits() {
    let rust = runs(
        "action def Outer { action i : Inner; }\n\
         action def Inner :> Outer;",
        "",
        "",
    );
    assert!(
        rust.contains("/// Not performed here: it is made of itself."),
        "{rust}"
    );
}

#[test]
fn a_step_with_steps_of_its_own_is_not_performed_without_them() {
    assert_eq!(
        why_not("action def Run { action a : A { action b : B; } }"),
        "`a` has steps of its own."
    );
}

/// And what subsets several is as many: SysML 7.6.3 gives a usage that
/// says nothing of how many the constraints of what it subsets or
/// redefines, and the default of one only where it names neither --
/// `part one : Wheel :> wheels;` is `[2]` with them, and `attribute mass
/// :>> ISQ::mass;` `[*]`.
#[test]
fn what_redefines_several_is_several() {
    let model = "part def Wheel; part def Big :> Wheel;\n\
         part def V { part wheels : Wheel[4]; attribute speeds : Real[*]; part spare : Wheel[0..1]; }\n\
         part def C :> V { part :>> wheels : Big; attribute :>> speeds; part :>> spare : Big; }\n\
         part def D :> V { part :>> wheels : Big[2]; part one : Wheel :> wheels; }\n\
         part def E { attribute mass :>> ISQ::mass; attribute other :> ISQ::mass; }\n\
         action def Take { in every : Real[*]; } action def Also :> Take { in :>> every; }";
    let rust = runs(
        model,
        "",
        "let c = C::default(); let _: &[Big; 4] = &c.wheels; let _: &Vec<f64> = &c.speeds;\n\
         let _: &Option<Big> = &c.spare; let _: [Big; 2] = D::default().wheels;\n\
         let _: [Wheel; 2] = D::default().one; let _: Vec<f64> = E::default().mass;\n\
         let _: Vec<f64> = E::default().other;",
    );
    assert!(
        rust.contains("fn also(&mut self, every: Vec<f64>);"),
        "{rust}"
    );
    let plan = plan_of(model);
    let bounds: Vec<_> = planned(&plan, "S::C")
        .features
        .iter()
        .map(|it| {
            let bounds = &it.multiplicity;
            (it.name.as_str(), bounds.lower, bounds.upper)
        })
        .collect();
    assert_eq!(
        bounds,
        [
            ("wheels", 4, Some(4)),
            ("speeds", 0, None),
            ("spare", 0, Some(1))
        ]
    );
}

#[test]
fn what_a_part_asserts_not_to_hold_does_not() {
    runs(
        "constraint def K { in x : Real; x > 2 }\n\
         part def W { attribute m : Real; assert not constraint k1 : K { in x = W::m; }\n\
         assert constraint k2 : K { in x = m; } }",
        "",
        "let w = W { m: 3.0 }; assert!(!w.k1()); assert!(w.k2());",
    );
}

const GO: &str = "item def Go { attribute armed : Boolean; attribute mass :> ISQ::mass[1];\n\
     attribute n : Integer; attribute level : Real; attribute word : String; attribute w : Deep; }\n\
     attribute def Deep { attribute many : Real[*]; attribute b : Integer; }";

#[test]
fn a_guard_over_what_an_event_carries_is_what_the_model_says() {
    let generated = generated(&format!(
        "{GO}\nstate def M {{ entry; then a; state a; state b;\n\
         transition t1 first a accept x : Go if x.w.many > 1 then b; }}"
    ));
    // one that cannot be read passes, and that is said
    assert!(
        generated
            .rust
            .contains("    /// Beyond the translated subset: it passes until you write it.\n"),
        "{}",
        generated.rust
    );
    assert!(generated
        .open
        .iter()
        .any(|it| it.why
            == "the guard `x.w.many > 1` is beyond the translated subset, and passes until it is \
            written" && it.rust.as_deref() == Some("MHooks::guard_t1")));
    let guards = [
        "x.armed",
        "x.mass > 1500 [g]",
        "x.n / 2 > 1",
        "x.level > 3",
        "x.word == \"hi\" and x.word != \"ho\"",
        "x.w.b > 3",
        "x.n",
    ];
    let rows: Vec<String> = guards
        .iter()
        .enumerate()
        .map(|(at, guard)| format!("transition t{at} first a accept x : Go if {guard} then b;"))
        .collect();
    runs(
        &format!(
            "{GO}\nstate def M {{ entry; then a; state a; state b;\n{}\n\
             transition u1 first a accept v : Integer if v > 3 then b;\n\
             transition u2 first a accept v : String if v == \"y\" then b;\n\
             transition u3 first a accept v : Boolean if v then b;\n\
             transition u4 first a accept v : Deep if v.b > 3 then b; }}",
            rows.join("\n")
        ),
        "struct H; impl MHooks for H {}",
        "let quiet = Go::default();\n\
         let loud = Go { armed: true, mass: 2.0, n: 3, level: 3.5, word: \"hi\".into(),\n\
         w: Deep { b: 4, ..Default::default() } };\n\
         let h = H;\n\
         assert!(!h.guard_t0(&quiet)); assert!(h.guard_t0(&loud));\n\
         assert!(!h.guard_t1(&quiet)); assert!(h.guard_t1(&loud));\n\
         assert!(!h.guard_t2(&quiet)); assert!(h.guard_t2(&loud));\n\
         assert!(!h.guard_t3(&quiet)); assert!(h.guard_t3(&loud));\n\
         assert!(!h.guard_t4(&quiet)); assert!(h.guard_t4(&loud));\n\
         assert!(!h.guard_t5(&quiet)); assert!(h.guard_t5(&loud));\n\
         assert!(!h.guard_u1(&3)); assert!(h.guard_u1(&4));\n\
         assert!(!h.guard_u2(&\"n\".into())); assert!(h.guard_u2(&\"y\".into()));\n\
         assert!(!h.guard_u3(&false)); assert!(h.guard_u3(&true));\n\
         assert!(h.guard_u4(&loud.w));",
    );
}

#[test]
fn whole_numbers_read_off_a_structure_divide_as_the_model_does() {
    runs(
        "attribute def W { attribute n : Integer; attribute m : Integer; attribute d : Real; }\n\
         constraint def K { in w : W; w.n / w.m > 1 }\n\
         constraint def Far { in w : W; w.d > 3 }",
        "",
        "assert!(k(W { n: 3, m: 2, d: 0.0 })); assert!(far(W { n: 0, m: 0, d: 3.5 }));",
    );
}

#[test]
fn a_parameter_is_bound_however_the_model_says_which() {
    runs(
        "calc def Less { in x : Real; in y : Real; return : Real = x - y; }\n\
         calc def Deeper :> Less { in :>> x; }\n\
         part def P { attribute w : Real = 3; attribute k : Integer = 5;\n\
         calc a : Less { in :>> x = w; in y = 1; }\n\
         calc b : Less { in side = w; in other = k; }\n\
         calc c : Less { in y = 2; in x = k; }\n\
         calc d : Deeper { in :>> x = w; in y = P::k; }\n\
         calc e : Less { in y = 2; } }",
        "",
        "let p = P::default();\n\
         assert_eq!(p.a(), 2.0); assert_eq!(p.b(), -2.0); assert_eq!(p.c(), 3.0);\n\
         assert_eq!(p.d(), -2.0); assert_eq!(p.e(9.0), 7.0);",
    );
}

#[test]
fn a_binding_to_somebody_elses_feature_is_not_one_of_ours() {
    // read by its last segment, `Other::w` was this part's own `w`
    let rust = generated(
        "calc def Sq { in x : Real; return : Real = x * x; }\n\
         part def Other { attribute w : Real; }\n\
         part def P { attribute w : Real; calc s : Sq { in x = Other::w; }\n\
         calc t { in x : Real = Other::w; return : Real = x; } }",
    )
    .rust;
    for calc in ["s", "t"] {
        let note = format!("calc `{calc}` -- `x` is bound to `Other::w`, beyond the simple subset");
        assert!(rust.contains(&note), "{rust}");
    }
}

#[test]
fn a_machine_starts_where_a_transition_out_of_its_entry_goes() {
    let model =
        "state def F { entry action initial; state a; state b; transition initial then b; }\n\
         state def G { state a; state b; transition first start then b; }\n\
         state def H { state a; state b; transition first start if true then b; }\n\
         state def I { entry; then b; state a; state b; transition first a then b; }";
    let rust = runs(
        model,
        "",
        "assert_eq!(FState::initial(), FState::B); assert_eq!(GState::initial(), GState::B);\n\
         assert_eq!(IState::initial(), IState::B);",
    );
    // only the one that may not be taken is no start
    assert_eq!(
        rust.matches("not generated: the transition").count(),
        1,
        "{rust}"
    );
    let plan = plan_of(model);
    let starts = |of: &str| {
        let machine = planned(&plan, of);
        let rows = machine.transitions.iter();
        let rows: Vec<_> = rows.map(|it| it.from.as_str()).collect();
        (machine.initial.clone(), rows)
    };
    assert_eq!(starts("S::F"), (Some("b".to_string()), vec![]));
    assert_eq!(starts("S::G"), (Some("b".to_string()), vec![]));
    assert_eq!(starts("S::I"), (Some("b".to_string()), vec!["a"]));
}

#[test]
fn a_number_is_handed_on_as_the_number_it_is_for() {
    let rust = runs(
        "action def Go1 { in distance : Real; }\n\
         action def Give { out whole : Integer; out real : Real; }\n\
         action def Trip { in n : Integer; in far : Boolean;\n\
         action o : Go1 { in distance = 10; } then action p : Go1 { in distance = n + 1; }\n\
         then if n > 3 { action q : Go1 { in distance = n * 2; } } }\n\
         action def Wide { in n : Real; if n > 3 { action q : Go1 { in distance = n; } } }\n\
         action def Read { out r : Real; action g : Give; flow from g.whole to r; }\n\
         calc def Sq { in x : Real; return : Real = x * x; }\n\
         calc def Sum { in a : Real; in b : Integer; a * b }\n\
         part def P { attribute i : Integer = 4; calc three : Sq { in x = 3; }\n\
         calc four : Sq { in x = i; } }",
        "#[derive(Default)] struct Log(Vec<f64>);\n\
         impl Go1 for Log { fn go1(&mut self, distance: f64) { self.0.push(distance); } }\n\
         impl Give for Log { fn give(&mut self) -> (i64, f64) { (7, 8.0) } }\n\
         impl Trip for Log {}\n impl Wide for Log {}\n impl Read for Log {}",
        "let mut log = Log::default(); log.trip(4, true); assert_eq!(log.0, [10.0, 5.0, 8.0]);\n\
         let mut log = Log::default(); log.wide(3.5); assert_eq!(log.0, [3.5]);\n\
         assert_eq!(log.read(), 7.0); assert_eq!(sum(1.5, 2), 3.0);\n\
         assert_eq!(P::default().three(), 9.0); assert_eq!(P::default().four(), 16.0);",
    );
    assert!(rust.contains("self.go1((n as f64) + 1.0)"), "{rust}");
    // a real number is no whole one, and text is neither
    let rust = generated(
        "constraint def K { in n : Integer; n > 0 }\n\
         part def P { attribute r : Real; attribute s : String; attribute b : Boolean;\n\
         attribute many : Integer[*];\n\
         assert constraint k1 : K { in n = r; } assert constraint k2 : K { in n = s; }\n\
         assert constraint k3 : K { in n = many; } assert constraint k4 : K { in n = r + 1; }\n\
         assert constraint k5 : K { in n = r > 1; } }\n\
         calc def Not { in b : Boolean; in s : String; return : Real = b * 2; }\n\
         calc def Nor { in b : Boolean; in s : String; return : Real = s * 2; }",
    )
    .rust;
    for at in 1..=5 {
        assert!(!rust.contains(&format!("pub fn k{at}")), "{rust}");
    }
    assert_eq!(
        rust.matches("the body is left to write").count(),
        2,
        "{rust}"
    );
}

#[test]
fn what_flows_into_a_step_is_what_it_is_for_or_is_declined() {
    for (from, to) in [("String", "Real"), ("Real", "Integer"), ("Real[*]", "Real")] {
        let rust = generated(&format!(
            "action def Give {{ out v : {from}; }} action def Take {{ in v : {to}; }}\n\
             action def Run {{ action g : Give; action t : Take; flow from g.v to t.v; }}"
        ))
        .rust;
        assert!(
            rust.contains("/// Not performed here: `t.v` cannot be what flows into it."),
            "{rust}"
        );
    }
}

#[test]
fn a_parameter_called_what_a_function_is_does_not_hide_it() {
    runs(
        "calc def Area { in w : Real; in h : Real; return : Real = w * h; }\n\
         calc def Tank { in area : Real; in d : Real; return : Real = area + Area(d, d); }\n\
         calc def Level { in level : Real; return : Real = level + 1; }\n\
         part def P { calc l : Level; }",
        "",
        "assert_eq!(tank(1.0, 2.0), 5.0); assert_eq!(P::default().l(1.0), 2.0);",
    );
}

#[test]
fn what_is_read_twice_is_not_taken_the_first_time() {
    let rust = runs(
        "calc def Mean { in xs : Real[*]; return : Real = 6; }\n\
         calc def Score { in xs : Real[*]; return : Real = Mean(xs) / Mean(xs); }\n\
         calc def Join { in a : String; in b : String; return : String = a + b + a; }\n\
         action def Ex { in xs : Real[*]; }\n\
         action def E { in xs : Real[*]; action a : Ex { in xs = E::xs; }\n\
         then action b : Ex { in xs = E::xs; } }",
        "#[derive(Default)] struct Log(usize);\n\
         impl Ex for Log { fn ex(&mut self, xs: Vec<f64>) { self.0 += xs.len(); } }\n\
         impl E for Log {}",
        "assert_eq!(score(vec![1.0]), 1.0); assert_eq!(join(\"x\".into(), \"y\".into()), \"xyx\");\n\
         let mut log = Log::default(); log.e(vec![1.0, 2.0]); assert_eq!(log.0, 4);",
    );
    assert!(rust.contains("self.ex(xs.clone());"), "{rust}");
    assert!(rust.contains("self.ex(xs);"), "{rust}");
}

#[test]
fn what_cannot_be_cloned_is_not_handed_on_twice() {
    // a structure holding itself derives nothing
    let rust = runs(
        "part def N { part next : N[0..1]; }\n\
         action def Use { in n : N; }\n\
         action def Two { in n : N; action a : Use { in n = Two::n; }\n\
         then action b : Use { in n = Two::n; } }\n\
         action def Make { out n : N; }\n\
         action def Twice { action m : Make; action a : Use; action b : Use;\n\
         flow from m.n to a.n; flow from m.n to b.n; }\n\
         calc def Of { in n : N; return : Real = 1; }\n\
         calc def Both { in n : N; return : Real = Of(n) + Of(n); }",
        "",
        "",
    );
    assert!(
        rust.contains(
            "/// Not performed here: `a.n` is bound to `Two::n`, past what this generator \
             translates."
        ),
        "{rust}"
    );
    assert!(
        rust.contains("/// Not performed here: `a.n` cannot be what flows into it.")
            || rust.contains("/// Not performed here: `b.n` cannot be what flows into it."),
        "{rust}"
    );
    assert!(rust.contains("todo!(\"{}\", \"Of(n) + Of(n)\")"), "{rust}");
}

#[test]
fn every_requirement_has_a_test_of_its_own() {
    let rust = generated(
        "requirement def MassLimit; requirement massLimit;\n\
         package Q1 { requirement R; } package Q2 { requirement R; }",
    )
    .rust;
    for test in ["mass_limit", "mass_limit_2", "r", "r_2"] {
        assert!(rust.contains(&format!("    fn {test}() {{}}\n")), "{rust}");
    }
    assert!(rust.contains("/// SysML: `requirement R`"), "{rust}");
    assert!(rust.contains("/// SysML: `requirement S::Q2::R`"), "{rust}");
}

#[test]
fn an_expression_is_rust_that_compiles() {
    runs(
        "constraint def Cold { in t : Real; t > (-40) }\n\
         calc def Text { in a : String; in b : String; return : String = (a + \" \") + (b + \"!\"); }\n\
         calc def Long { in n : Integer; return : Real = n [km]; }\n\
         constraint def Yes { in flag : Boolean; (flag) }",
        "",
        "assert!(cold(-39.0)); assert!(!cold(-40.0));\n\
         assert_eq!(text(\"a\".into(), \"b\".into()), \"a b!\");\n\
         assert_eq!(long(2), 2000.0); assert!(yes(true));",
    );
}

#[test]
fn what_joins_the_members_of_a_part_is_said() {
    let rust = generated(
        "part def W; port def Plug;\n\
         part def Con { part a : W; part b : W; connect a to b; connection cc connect a to b;\n\
         bind a = b; allocate a to b; interface ii connect a to b; flow from a to b; }\n\
         part def Less :> Con;",
    )
    .rust;
    for note in [
        "from `a` to `b` -- ConnectionUsage not generated",
        "`cc` from `a` to `b` -- ConnectionUsage not generated",
        "from `a` to `b` -- BindingConnectorAsUsage not generated",
        "from `a` to `b` -- AllocationUsage not generated",
        "`ii` from `a` to `b` -- InterfaceUsage not generated",
        "from `a` to `b` -- FlowUsage not generated",
    ] {
        // once for the part, and once for the part that inherits it
        let note = format!("// not generated: {note}\n");
        assert_eq!(rust.matches(&note).count(), 2, "{note}\n{rust}");
    }
}

#[test]
fn what_a_package_declares_outside_any_definition_is_said_and_planned() {
    let model = "part def V; item def Go; action def Act { in n : Integer; }\n\
         part system : V; action main : Act { action inner; } attribute g : Real = 9.81;\n\
         state st { entry; then a; state a; state b; transition first a accept Go then b; }\n\
         constraint cc { 1 > 2 } calc ca : Real; requirement r;";
    let generated = generated(model);
    for (name, kind) in [
        ("system", "PartUsage"),
        ("main", "ActionUsage"),
        ("g", "AttributeUsage"),
        ("st", "StateUsage"),
        ("cc", "ConstraintUsage"),
    ] {
        let note = format!(
            "// not generated: `{name}` -- {kind} outside any definition has no Rust shape\n"
        );
        assert!(generated.rust.contains(&note), "{note}\n{}", generated.rust);
        assert!(generated.open.iter().any(|it| it.sysml == name), "{name}");
    }
    assert!(!generated.rust.contains("not generated: `r`"));
    let plan = plan_of(model);
    let main = planned(&plan, "S::main");
    assert_eq!(main.specializes, ["S::Act"]);
    assert_eq!(main.steps.len(), 1);
    let machine = planned(&plan, "S::st");
    assert_eq!(machine.initial.as_deref(), Some("a"));
    assert_eq!(machine.transitions.len(), 1);
    for of in ["S::cc", "S::ca"] {
        planned(&plan, of);
    }
}

#[test]
fn the_plan_says_what_a_part_does_and_how_it_is_joined() {
    let plan = plan_of(
        "item def Go; action def Act; calc def Sum { return : Real = 1; }\n\
         state def M { entry; then b; state a; state b { state b1; state b2;\n\
         transition first b1 accept Go then b2; } }\n\
         part def W;\n\
         part def P { part a : W; part b : W; bind a = b; perform action act : Act;\n\
         calc sum : Sum; exhibit state m : M; }",
    );
    let part = planned(&plan, "S::P");
    let joined = &part.connections[0];
    assert_eq!(joined.connected_by.as_deref(), Some("Links::SelfLink"));
    let mut performs: Vec<&str> = part.performs.iter().map(|it| it.name.as_str()).collect();
    performs.sort_unstable();
    assert_eq!(performs, ["act", "m", "sum"]);
    // a state inside another is called by the way to it
    let machine = planned(&plan, "S::M");
    let row = &machine.transitions[0];
    assert_eq!((row.from.as_str(), row.to.as_str()), ("b.b1", "b.b2"));
}

#[test]
fn a_calculation_of_a_part_says_what_it_gives_back_in_any_way_it_may() {
    runs(
        "part def P { attribute w : Real = 3; attribute n : Integer = 2;\n\
         calc a { return : Real = w * 2; }\n\
         calc b { w * 2 }\n\
         calc c { n + 1 }\n\
         calc d { n > 1 }\n\
         calc e { in k : Real = n; return : Real = k * w; }\n\
         calc f { in q : Real; q + w }\n\
         calc g : Real { return = w; } }",
        "",
        "let p = P::default(); assert_eq!(p.a(), 6.0); assert_eq!(p.b(), 6.0);\n\
         assert_eq!(p.c(), 3i64); assert!(p.d()); assert_eq!(p.e(), 6.0);\n\
         assert_eq!(p.f(1.0), 4.0); assert_eq!(p.g(), 3.0);",
    );
}

#[test]
fn what_a_calculation_comes_to_is_read_off_the_ones_it_calls() {
    runs(
        "calc def Nat { in a : Natural; in b : Natural; a - b }\n\
         calc def Twice { in a : Natural; in b : Natural; Nat(a, b) * 2 }\n\
         calc def Fact { in n : Integer; return : Integer = if n <= 1 ? 1 else n * Fact(n - 1); }\n\
         calc def Keep { in n : Natural; n + 1 }\n\
         calc def Same { in w : String; w }",
        "",
        "assert_eq!(nat(1, 2), -1i64); assert_eq!(twice(1, 2), -2i64); assert_eq!(fact(5), 120);\n\
         assert_eq!(keep(1), 2u64); assert_eq!(same(\"x\".into()), \"x\");",
    );
}

#[test]
fn a_calculation_is_called_wherever_a_value_is_wanted() {
    runs(
        "calc def Sq { in x : Real; return : Real = x * x; }\n\
         constraint def Big { in x : Real; x > 10 }\n\
         action def Put { in y : Real; }\n\
         action def Run { in 'my n' : Real;\n\
         if Big('my n') { action a : Put { in y = Sq('my n'); } } }\n\
         part def P { attribute w : Real = 3; calc s : Sq { in x = Sq(w); }\n\
         calc t { in sq : Real = Sq(w); return : Real = sq + Sq(2); } }",
        "#[derive(Default)] struct Log(Vec<f64>);\n\
         impl Put for Log { fn put(&mut self, y: f64) { self.0.push(y); } }\n\
         impl Run for Log {}",
        "let mut log = Log::default(); log.run(5.0); log.run(11.0); assert_eq!(log.0, [121.0]);\n\
         let p = P::default(); assert_eq!(p.s(), 81.0); assert_eq!(p.t(), 13.0);",
    );
}

#[test]
fn several_numbers_are_not_one() {
    let rust = generated(
        "calc def Sq { in x : Real; return : Real = x * x; }\n\
         calc def Wrapped { in xs : Real[*]; return : Real = Sq((xs)); }\n\
         calc def Far { in xs : Real[*]; return : Real = xs [km]; }",
    )
    .rust;
    for text in ["Sq((xs))", "xs [km]"] {
        assert!(
            rust.contains(&format!("todo!(\"{{}}\", \"{text}\")")),
            "{rust}"
        );
    }
}

#[test]
fn a_parameter_inherited_by_two_ways_is_one() {
    let rust = generated(
        "action def Top { in x : Real; }\n\
         action def L :> Top; action def R :> Top; action def Both :> L, R;",
    )
    .rust;
    assert!(rust.contains("fn both(&mut self, x: f64);"), "{rust}");
}

#[test]
fn a_note_stays_on_its_line_whatever_the_model_is_called() {
    runs(
        "part 'two\\nlines';\n\
         part def P { part a; part b; connection 'two\\nmore' connect a to b; }",
        "",
        "",
    );
}

/// What a part claims of itself, and what the states of a machine do.
#[test]
fn a_plan_says_what_is_asserted_and_what_each_state_does() {
    let plan = plan_of(
        "constraint def Small { in v : Real; v < 3.0 } action def Warm;\n\
         part def Car { attribute m : Real; constraint ok { m > 0.0 }\n\
         assert constraint c1 { m > 1.0 } assert constraint c2 : Small { in v = m; }\n\
         assert not constraint { m > 9.0 } assert ok; }\n\
         state def W { state on { entry action a : Warm; exit action b;\n\
         state idle { do action d : Warm; } } state off; state { do action e; } }",
    );
    let said: Vec<_> = planned(&plan, "S::Car")
        .asserts
        .iter()
        .map(|it| {
            (
                it.name.as_deref(),
                it.negated,
                it.constraint.as_deref(),
                it.expression.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            (Some("c1"), false, None, Some("m > 1.0")),
            (Some("c2"), false, Some("S::Small"), None),
            (None, true, None, Some("m > 9.0")),
            (None, false, Some("S::Car::ok"), None),
        ]
    );
    let does: Vec<_> = planned(&plan, "S::W")
        .state_actions
        .iter()
        .map(|it| {
            (
                it.state.as_str(),
                it.on_entry.as_deref(),
                it.during.as_deref(),
                it.on_exit.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        does,
        [
            ("on", Some("a"), None, Some("b")),
            ("on.idle", None, Some("d"), None)
        ]
    );
}
