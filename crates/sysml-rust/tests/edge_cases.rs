//! The generator's own rules, on small models: what becomes a comment,
//! what becomes an error, and how names survive.

const SCALARS: &str = "package ScalarValues {\n\
    \tabstract datatype Boolean;\n\
    \tabstract datatype String;\n\
    \tabstract datatype Real;\n\
    \tabstract datatype Integer;\n\
    \tabstract datatype Natural;\n\
    \tabstract datatype Positive;\n\
    \tabstract datatype Complex;\n}\n";

/// A miniature bound API package, the shape `sysml import-rust` writes.
const API: &str = "package Api {\n\
    \tprivate import ScalarValues::*;\n\
    \tmetadata def code {\n\
    \t\tattribute writtenIn : String;\n\
    \t\tattribute path : String;\n\
    \t\tattribute module : String;\n\
    \t\tattribute takesSelf : String;\n\
    \t\tattribute isAsync : Boolean;\n\
    \t\tattribute isFallible : Boolean;\n\
    \t\tattribute capabilities : String;\n\
    \t}\n\
    \tport def Store { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store\"; } }\n\
    \tport def Metrics { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Metrics\"; } }\n\
    \taction def Ping { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store::ping\"; :>> takesSelf = \"&self\"; :>> isAsync = false; :>> isFallible = false; } }\n\
    \taction def Consume { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store::consume\"; :>> takesSelf = \"self\"; } }\n\
    \taction def Orphan { @code { :>> writtenIn = \"rust\"; :>> path = \"elsewhere::Api::orphan\"; :>> takesSelf = \"&self\"; } }\n\
    \taction def Unbound;\n\
    \taction def Fuzzy { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store::fuzzy\"; :>> takesSelf = \"&self\"; } in blob : Plain; }\n\
    \taction def Purge { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store::purge\"; :>> takesSelf = \"&self\"; :>> isFallible = true; } out error : String; }\n\
    \taction def Shuffle { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store::shuffle\"; :>> takesSelf = \"&self\"; } inout buffer : String; }\n\
    \taction def Vanish { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store::vanish\"; :>> takesSelf = \"&self\"; :>> isFallible = true; } out result : String; }\n\
    \taction def Count { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store::count\"; :>> takesSelf = \"&self\"; :>> isFallible = false; } out result : Real; }\n\
    \taction def Watch { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store::watch\"; :>> takesSelf = \"&mut self\"; :>> isAsync = true; :>> isFallible = true; } in sku : String; out result : Payload; out error : String; }\n\
    \titem def Payload { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Payload\"; } }\n\
    \tport def Plain;\n}\n";

fn generate(system: &str) -> Result<String, sysml_rust::RustgenError> {
    written(system).map(|generated| generated.rust)
}

/// The same, with what was left open beside it.
fn generated(system: &str) -> sysml_rust::Generated {
    written(system).unwrap()
}

fn written(system: &str) -> Result<sysml_rust::Generated, sysml_rust::RustgenError> {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file("scalars.kerml", SCALARS);
    ws.add_file("api.sysml", API);
    let file = ws.add_file("system.sysml", system);
    let stats = ws.resolve_all();
    assert_eq!(stats.unresolved, 0, "the test model must resolve");
    let roots = ws.file_roots(file).to_vec();
    sysml_rust::generate(ws.model(), &roots)
}

/// Generated Rust, put to the only test that counts: `rustc` on it.
///
/// The assertions elsewhere in this file say what the output should
/// contain; this says the whole of it is a Rust file, which is what
/// catches the shape nobody thought to assert about.
#[track_caller]
fn compiles(rust: &str) {
    let at = std::env::temp_dir().join(format!(
        "sysml-rust-edge-{}-{}.rs",
        std::process::id(),
        COMPILED.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(&at, rust).unwrap();
    let out = std::process::Command::new(std::env::var("RUSTC").unwrap_or("rustc".into()))
        .args([
            "--crate-type",
            "lib",
            "--edition",
            "2021",
            "--emit=metadata",
        ])
        .arg("-o")
        .arg(at.with_extension("rmeta"))
        .arg(&at)
        .output()
        .expect("rustc runs");
    assert!(
        out.status.success(),
        "generated Rust does not compile:\n{}\n---\n{rust}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_file(&at);
    let _ = std::fs::remove_file(at.with_extension("rmeta"));
}

static COMPILED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[test]
fn what_has_no_shape_becomes_a_comment_not_silence() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Node {\n\
         \t\tport plain : Plain;\n\
         \t\tport store : Store;\n\
         \t\tattribute label;\n\
         \t\tpart sub : Node;\n\
         \t\tperform action ping : Ping;\n\
         \t\tperform action gone : Consume;\n\
         \t\tperform action unbound : Unbound;\n\
         \t}\n}\n",
    )
    .unwrap();
    // the bound port becomes a generic; the API package's own defs are
    // not regenerated, and composing a generic struct has no plain shape
    assert!(rust.contains("pub struct Node<Store: fake::Store>"));
    assert!(
        rust.contains("// not generated: port `plain` -- its type is neither bound nor generated")
    );
    assert!(rust.contains("// not generated: `label` -- no Rust type for its SysML type"));
    assert!(rust.contains(
        "// not generated: `sub` -- a composition cycle through API ports has no finite generic signature"
    ));
    assert!(!rust.contains("pub sub:"));
    assert!(rust.contains("pub fn ping(&self)"));
    assert!(rust.contains("-- `fake::Store::consume` consumes its receiver"));
    assert!(rust.contains("-- `Unbound` carries no `@code` binding"));
}

#[test]
fn signatures_follow_the_binding_not_guesswork() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Cellar {\n\
         \t\tport main_store : Store;\n\
         \t\tperform action purge : Purge;\n\
         \t\tperform action fuzz : Fuzzy;\n\
         \t\tperform action shuffle : Shuffle;\n\
         \t\tperform action vanish : Vanish;\n\
         \t}\n\
         \tpart def Ledger {\n\
         \t\tref;\n\
         \t\tattribute 'loop' : Boolean;\n\
         \t\tattribute ratio : Real;\n\
         \t\tattribute shift : Integer;\n\
         \t}\n}\n",
    )
    .unwrap();
    // an error-only fallible call returns Result<(), _>
    assert!(rust.contains("pub fn purge(&self) -> Result<(), String>"));
    // but one that says it can fail without saying with what would have
    // to be declared as returning something the real function does not
    assert!(rust.contains(
        "// not generated: perform `vanish` -- it can fail, but the model does not say with what"
    ));
    assert!(!rust.contains("fn vanish"));
    // an unmappable parameter and an inout parameter degrade to comments
    assert!(rust.contains("parameter `blob` has no Rust type"));
    assert!(
        rust.contains("pub fn shuffle(&self)"),
        "inout is dropped, not fatal"
    );
    // underscored port names camel into parameters
    assert!(rust.contains("MainStore: fake::Store"));
    // a portless part still gets its struct, keywords become raw idents
    assert!(rust.contains("pub struct Ledger {"));
    assert!(rust.contains("pub r#loop: bool,"));
    assert!(rust.contains("pub ratio: f64,"));
    assert!(rust.contains("pub shift: i64,"));
}

#[test]
fn data_definitions_flatten_compose_and_recurse() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tenum def Color {\n\t\tenum red;\n\t\tenum green;\n\t}\n\
         \tabstract part def Asset {\n\t\tattribute owner : String;\n\t}\n\
         \tpart def Machine :> Asset {\n\
         \t\tdoc /* One machine on the floor. */\n\
         \t\tattribute serial : String = \"SN-0\";\n\
         \t\tattribute mass : Real = 120.5;\n\
         \t\tattribute color : Color;\n\
         \t\tattribute shift : Integer = -2;\n\
         \t\tattribute active : Boolean = true;\n\
         \t}\n\
         \tpart def Rack {\n\
         \t\tattribute slots : Integer[4];\n\
         \t}\n\
         \tpart def Chain {\n\
         \t\tpart next : Chain[0..1];\n\
         \t\tpart parts : Machine[*];\n\
         \t\tpart wheel : Wheel;\n\
         \t}\n\
         \tpart def Refined :> Machine {\n\
         \t\tattribute :>> mass = 99.0;\n\
         \t}\n\
         \tport def Gauge {\n\t\tattribute reading : Real;\n\t}\n\
         \tpart def Panel {\n\t\tport gauge : Gauge;\n\t}\n\
         \tvariation part def Wheel {\n\
         \t\tvariant part steel : Machine;\n\
         \t\tvariant part alloy;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // enums, with the first value as the default
    assert!(rust.contains("pub enum Color {"));
    assert!(rust.contains("    #[default]\n    Red,"));
    // the abstract base flattens into the subtype and gets no struct
    assert!(rust.contains("// `Asset` is abstract"));
    assert!(!rust.contains("pub struct Asset"));
    assert!(rust.contains("pub struct Machine {"));
    assert!(rust.contains("pub owner: String,"));
    // multiplicities: array, option-of-box on the cycle, vec
    assert!(rust.contains("pub slots: [i64; 4],"));
    assert!(rust.contains("pub next: Option<Box<Chain>>,"));
    assert!(rust.contains("pub parts: Vec<Machine>,"));
    // declared values become Default, redefinition overrides the value
    assert!(rust.contains("impl Default for Machine"));
    assert!(rust.contains("mass: 120.5,"));
    assert!(rust.contains("serial: \"SN-0\".to_string(),"));
    assert!(rust.contains("shift: -2,"));
    assert!(rust.contains("active: true,"));
    assert!(rust.contains("pub struct Refined {"));
    assert!(rust.contains("mass: 99.0,"));
    // a variation composes like any value type
    assert!(rust.contains("pub wheel: Wheel,"));
    // an unbound port composes the port def's own struct
    assert!(rust.contains("pub struct Gauge {"));
    assert!(rust.contains("pub gauge: Gauge,"));
    // a variation is an enum, typed variants carrying their struct
    assert!(rust.contains("pub enum Wheel {"));
    assert!(rust.contains("Steel(Machine),"));
    assert!(rust.contains("    Alloy,"));
    // an array is as startable as what it repeats, built without asking
    // the element to be `Copy`; empty containers start empty
    assert!(rust.contains("impl Default for Rack"));
    assert!(rust.contains("slots: std::array::from_fn(|_| Default::default()),"));
    assert!(rust.contains("impl Default for Chain"));
}

#[test]
fn a_port_is_a_field_that_default_has_to_start_too() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tport def Signal {\n\t\tattribute level : Real;\n\t}\n\
         \tpart def Layer {\n\
         \t\tdoc /* One layer.\n\
         \t\t     *\n\
         \t\t     * Its dimensions are counts, so they cannot be zero.\n\
         \t\t     */\n\
         \t\tattribute size : Positive = 8;\n\
         \t\tattribute scaling : Real = 1.0;\n\
         \t\tport emit : Signal;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // `Positive` is a `Natural` the model has ruled zero out of
    assert!(rust.contains("pub size: u64,"));
    assert!(rust.contains("size: 8,"));
    // the port is a field of the struct, so `Default` has to fill it in
    // -- a `Self { .. }` short of a field does not compile
    assert!(rust.contains("pub emit: Signal,"));
    assert!(rust.contains("impl Default for Layer"));
    assert!(rust.contains("emit: Default::default(),"));
    // documentation keeps the lines it was written on, and loses the
    // `*` that lines them up in the model text
    assert!(rust.contains(
        "/// One layer.\n\
         ///\n\
         /// Its dimensions are counts, so they cannot be zero.\n"
    ));
    assert!(!rust.contains("/// One layer. *"));
}

#[test]
fn names_arrive_in_rusts_case_and_clear_of_the_words_it_reserves() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Layer {\n\
         \t\tattribute inputScaling : Real = 1.0;\n\
         \t\tattribute 'loop' : Integer = 2;\n\
         \t\tattribute 'self' : Real;\n\
         \t\tcalc scaled : Real = inputScaling * 2.0;\n\
         \t\tcalc widened : Integer = Widen('loop', 'loop');\n\
         \t}\n\
         \tcalc def Widen {\n\
         \t\tin reservoirSize : Integer;\n\
         \t\tin inputDimension : Integer;\n\
         \t\treturn : Integer = 1 + inputDimension + reservoirSize;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // the model's own case is the one Rust keeps for types alone
    assert!(rust.contains("pub struct Layer {"));
    assert!(rust.contains("pub input_scaling: f64,"));
    assert!(rust.contains("input_scaling: 1.0,"));
    // a reserved word takes its raw form, and the four with no raw form
    // a suffix instead
    assert!(rust.contains("pub r#loop: i64,"));
    assert!(rust.contains("pub self_: f64,"));
    // what is declared and what reads it have to move together, or the
    // renaming would generate expressions over names that do not exist
    assert!(rust.contains("pub fn widen(reservoir_size: i64, input_dimension: i64) -> i64 {"));
    // a calculation a method calls is called by the name Rust gave it
    assert!(rust.contains("widen(self.r#loop, self.r#loop)"), "{rust}");
    assert!(rust.contains("(1 + input_dimension) + reservoir_size"));
    assert!(rust.contains("self.input_scaling * 2.0"));
}

#[test]
fn what_the_model_leaves_abstract_is_asked_for_rather_than_panicked_over() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tabstract calc def Activate {\n\
         \t\tdoc /* Componentwise, whatever it turns out to be. */\n\
         \t\tin x : Real;\n\
         \t\treturn : Real;\n\
         \t}\n\
         \tcalc def Blend {\n\
         \t\tin a : Real;\n\
         \t\tin b : Real;\n\
         \t\treturn : Real;\n\
         \t}\n\
         \tcalc def Twice {\n\
         \t\tin a : Real;\n\
         \t\treturn : Real = a * 2.0;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // abstract: a trait with one method and no default body, so the
    // compiler asks for it instead of a `todo!` reached at runtime
    assert!(rust.contains("pub trait Activate {\n    fn activate(&self, x: f64) -> f64;\n}"));
    assert!(!rust.contains("pub fn activate"));
    assert!(rust.contains("/// Componentwise, whatever it turns out to be."));
    // not abstract, only unwritten: the model claimed a formula it did
    // not give, and that is the generator's `todo!`, not the reader's
    // duty to implement
    assert!(rust.contains("pub fn blend(a: f64, b: f64) -> f64 {"));
    assert!(!rust.contains("pub trait Blend"));
    assert!(rust.contains("todo!()"));
    // and a formula it can read still translates
    assert!(rust.contains("a * 2.0"));
}

#[test]
fn a_calc_usage_performs_its_definition_over_what_the_part_bound() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute def Vector {\n\t\tattribute component : Real[*];\n\t}\n\
         \tabstract calc def Blend {\n\
         \t\tin previous : Vector;\n\
         \t\tin excitation : Vector;\n\
         \t\tin leak : Real;\n\
         \t\treturn : Vector;\n\
         \t}\n\
         \tcalc def Widen {\n\
         \t\tin size : Integer;\n\
         \t\tin extra : Integer;\n\
         \t\treturn : Integer = size + extra;\n\
         \t}\n\
         \tpart def Pool {\n\
         \t\tattribute stored : Vector;\n\
         \t\tattribute leakRate : Real;\n\
         \t\tattribute capacity : Integer;\n\
         \t\tcalc step : Blend {\n\
         \t\t\tin previous = stored;\n\
         \t\t\tin leak = leakRate;\n\
         \t\t}\n\
         \t\tcalc widen : Widen {\n\
         \t\t\tin size = capacity;\n\
         \t\t}\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // a bound parameter is read off the part -- cloned, since the method
    // only borrows it -- and an unbound one stays the caller's to give;
    // the abstract definition's implementation comes along as the trait
    assert!(rust.contains("pub fn step(&self, with: &impl Blend, excitation: Vector) -> Vector {"));
    assert!(rust.contains("with.blend(self.stored.clone(), excitation, self.leak_rate)"));
    // a definition that had a formula is simply called: no trait, and a
    // scalar read needs no clone
    assert!(rust.contains("pub fn widen(&self, extra: i64) -> i64 {"));
    assert!(rust.contains("widen(self.capacity, extra)"));
    // the parameters a usage binds declare no type of their own, and
    // that is not a reason to skip the method
    assert!(!rust.contains("not generated: calc"));
}

#[test]
fn a_performed_calculation_takes_literals_and_keeps_its_provider_apart() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tabstract calc def Blend {\n\
         \t\tdoc /* Documentation is a child, and no parameter of anything. */\n\
         \t\tin : Real;\n\
         \t\tin with : Real;\n\
         \t\tin leak : Real;\n\
         \t\treturn : Real;\n\
         \t}\n\
         \tpart def Pool {\n\
         \t\tattribute rate : Real;\n\
         \t\tcalc step : Blend {\n\
         \t\t\tin leak = 0.25;\n\
         \t\t}\n\
         \t\tcalc scaled : Real = rate * 2.0;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // a parameter of the definition named `with` would collide with the
    // implementation the caller brings, so that one steps aside instead
    assert!(rust.contains("pub fn step(&self, with_: &impl Blend, with: f64) -> f64 {"));
    // a literal binding is passed as written, and the nameless parameter
    // is skipped on both sides, so the call still fits the trait
    assert!(rust.contains("fn blend(&self, with: f64, leak: f64) -> f64;"));
    assert!(rust.contains("with_.blend(with, 0.25)"));
    // a usage with a formula of its own is not a performance of anything
    assert!(rust.contains("pub fn scaled(&self) -> f64 {"));
}

#[test]
fn a_calculation_that_cannot_be_performed_says_which_part_of_it_stopped() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute elsewhere : Real = 1.0;\n\
         \tport def Signal;\n\
         \tpart def Probe {\n\t\tport wire : Signal;\n\t}\n\
         \tabstract calc def Untyped {\n\t\tin odd : Complex;\n\t\treturn : Real;\n\t}\n\
         \tabstract calc def NoResult {\n\t\tin a : Real;\n\t\treturn : Complex;\n\t}\n\
         \tabstract calc def Rich {\n\t\tin leak : Real;\n\t\treturn : Real;\n\t}\n\
         \tabstract calc def Reads {\n\t\tin probe : Probe;\n\t\treturn : Real;\n\t}\n\
         \tpart def Pool {\n\
         \t\tpart sensor : Probe;\n\
         \t\tcalc one : Untyped;\n\
         \t\tcalc two : NoResult;\n\
         \t\tcalc three : Rich {\n\t\t\tin leak = elsewhere;\n\t\t}\n\
         \t\tcalc four : Reads {\n\t\t\tin probe = sensor;\n\t\t}\n\
         \t\tcalc five : Probe;\n\
         \t\tcalc six = 1.0;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // every refusal names the parameter that caused it, and none of them
    // is silence
    assert!(rust.contains("calc `one` -- parameter `odd` of `Untyped` has no Rust type"));
    assert!(rust.contains("calc `two` -- the result of `NoResult` has no Rust type"));
    assert!(rust.contains("calc `three` -- `leak` is bound to `elsewhere`, beyond the simple"));
    assert!(rust.contains("calc `four` -- `probe` is read off the part, and `Probe` cannot be"));
    assert!(!rust.contains("pub fn one"));
    // typed by something that is no calculation at all, the usage is not
    // a performance of anything and falls back to being one itself
    assert!(rust.contains("pub fn five(&self) -> Probe {"));
    // and typed by nothing at all, there is nothing to perform and no
    // result to return either
    assert!(rust.contains("calc `six` -- its result has no Rust type"));
}

#[test]
fn behaviour_constraints_and_states_are_asked_for_rather_than_dropped() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute def Vector {\n\t\tattribute component : Real[*];\n\t}\n\
         \taction def Harvest {\n\
         \t\tdoc /* Drive it and keep what it passes through. */\n\
         \t\tin stream : Vector[1..*];\n\
         \t\tin seed : Natural;\n\
         \t\tout kept : Vector[*];\n\
         \t\tout count : Natural;\n\
         \t}\n\
         \taction def Reset;\n\
         \tconstraint def Stable {\n\t\tin radius : Real;\n\t\tradius < 1.0\n\t}\n\
         \tstate def Phase {\n\
         \t\tstate idle;\n\
         \t\tstate running;\n\
         \t\ttransition go first idle then running;\n\
         \t}\n\
         \tpart def Pool {\n\
         \t\tattribute radius : Real = 0.5;\n\
         \t\tattribute seed : Natural = 7;\n\
         \t\tperform action gather : Harvest {\n\t\t\tin seed = seed;\n\t\t}\n\
         \t\tperform action clear : Reset;\n\
         \t\tassert constraint steady : Stable {\n\t\t\tin radius = radius;\n\t\t}\n\
         \t\tstate phase : Phase;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // a behaviour is a trait: the model names it without saying how it
    // runs, and several `out` parameters make a tuple of the result
    assert!(rust
        .contains("fn harvest(&mut self, stream: Vec<Vector>, seed: u64) -> (Vec<Vector>, u64);"));
    // nothing in and nothing out needs no return clause at all
    assert!(rust.contains("fn reset(&mut self);"));
    // a constraint is boolean by definition, declared or not
    assert!(rust.contains("pub fn stable(radius: f64) -> bool {"));
    assert!(rust.contains("radius < 1.0"));
    // performing one reads the bound parameters off the part, exactly as
    // a performed calculation does
    assert!(
        rust.contains("pub fn gather(&self, with: &mut impl Harvest, stream: Vec<Vector>) -> (Vec<Vector>, u64) {")
    );
    assert!(rust.contains("with.harvest(stream, self.seed)"));
    assert!(rust.contains("pub fn clear(&self, with: &mut impl Reset) {"));
    // an assertion is the means of asking, since Rust cannot be held to
    // the model's claim that it holds
    assert!(rust.contains("pub fn steady(&self) -> bool {"));
    assert!(rust.contains("stable(self.radius)"));
    // and the state a part is in is a field, starting where the machine
    // starts
    assert!(rust.contains("pub phase: PhaseState,"));
    assert!(rust.contains("phase: PhaseState::initial(),"));
    assert!(!rust.contains("not generated"));
}

#[test]
fn a_behaviour_or_a_claim_it_cannot_write_is_named_along_with_its_reason() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Thing;\n\
         \taction def OneOut {\n\t\tin : Real;\n\t\tin a : Real;\n\t\tout only : Real;\n\t}\n\
         \taction def BadIn {\n\t\tin odd : Complex;\n\t\tout r : Real;\n\t}\n\
         \taction def BadOut {\n\t\tin a : Real;\n\t\tout odd : Complex;\n\t}\n\
         \tpart def Pool {\n\
         \t\tattribute rate : Real;\n\
         \t\tperform action one : OneOut {\n\t\t\tin a = rate;\n\t\t}\n\
         \t\tperform action bad : BadIn;\n\
         \t\tperform action worse : BadOut;\n\
         \t\tassert constraint loose : Thing;\n\
         \t\tassert constraint mystery;\n\
         \t\tstate stray : Thing;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // one result is that result, and a nameless parameter is skipped on
    // both sides of the call
    assert!(rust.contains("fn one_out(&mut self, a: f64) -> f64;"));
    assert!(rust.contains("pub fn one(&self, with: &mut impl OneOut) -> f64 {"));
    // a definition it cannot write is a comment naming what stopped it,
    // and so is every use of that definition
    assert!(rust.contains("action def `BadIn` -- parameter `odd` has no Rust type"));
    assert!(rust.contains("action def `BadOut` -- a result of it has no Rust type"));
    assert!(rust.contains("perform `bad` -- parameter `odd` of `BadIn` has no Rust type"));
    assert!(rust.contains("perform `worse` -- a result of it has no Rust type"));
    // a claim about something that is no constraint, and a state whose
    // definition is no machine, are refused by name rather than in
    // silence
    assert!(rust.contains("assert `loose` -- `Thing` is no generated constraint"));
    assert!(rust.contains("assert `mystery` -- its constraint did not resolve"));
    assert!(rust.contains("state `stray` -- its definition is no generated state machine"));
}

#[test]
fn a_calculation_calls_another_only_where_it_can_name_the_function() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Thing;\n\
         \tcalc def Twice {\n\t\tin a : Real;\n\t\treturn : Real = a * 2.0;\n\t}\n\
         \tcalc def Zero {\n\t\treturn : Real = 0.0;\n\t}\n\
         \tabstract calc def Opaque {\n\t\tin a : Real;\n\t\treturn : Real;\n\t}\n\
         \tconstraint def Small {\n\t\tin a : Real;\n\t\tTwice(a) < 10.0 and Zero() >= 0.0\n\t}\n\
         \tconstraint def Blocked {\n\t\tin a : Real;\n\t\tOpaque(a) < 1.0\n\t}\n\
         \tconstraint def Absurd {\n\t\tin a : Real;\n\t\tThing(a) < 1.0\n\t}\n\
         }\n",
    )
    .unwrap();
    // a definition that generated a function can be called, with
    // arguments or without
    assert!(rust.contains("(twice(a) < 10.0) && (zero() >= 0.0)"));
    // an abstract one generated a trait, and a trait method is not
    // callable out of nowhere -- so the formula stays the model's own
    assert!(rust.contains("todo!(\"{}\", \"Opaque(a) < 1.0\")"));
    // and neither is something that is no calculation at all
    assert!(rust.contains("todo!(\"{}\", \"Thing(a) < 1.0\")"));
}

#[test]
fn the_long_tail_of_shapes_and_signatures() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tdoc /* the whole package */\n\
         \tenum def Mood {\n\
         \t\tdoc /* how it feels */\n\
         \t\tenum calm;\n\
         \t\tattribute loudness : Real;\n\
         \t}\n\
         \tvariation part def Pick {\n\
         \t\tdoc /* one of these */\n\
         \t\tvariant part first_choice;\n\
         \t}\n\
         \tpart def A2 :> B2;\n\
         \tpart def B2 :> A2;\n\
         \tstate def Panel;\n\
         \tpart def Holder {\n\
         \t\tpart loose;\n\
         \t\taction helper;\n\
         \t\tattribute external_item : Payload;\n\
         \t\tattribute machinelike : Panel;\n\
         \t\tattribute counted : Integer[count];\n\
         \t\tattribute window : Integer[2..5];\n\
         \t\tattribute count : Integer;\n\
         \t\tattribute vague : Real =;\n\
         \t\tattribute derived_default : Real = 1.0 + 2.0;\n\
         \t\tport gauge : Meter {\n\t\t\tdoc /* the meter */\n\t\t}\n\
         \t}\n\
         \tport def Meter {\n\t\tattribute level : Real;\n\t}\n\
         \tpart def Caller {\n\
         \t\tport store : Store;\n\
         \t\tperform action local : LocalPing;\n\
         \t}\n\
         \taction def LocalPing {\n\
         \t\t@code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store::local\"; :>> takesSelf = \"&self\"; }\n\
         \t\tin holder : Holder;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // docs travel onto enums, variations and ports
    assert!(rust.contains("/// how it feels"));
    assert!(rust.contains("/// one of these"));
    assert!(rust.contains("/// the meter"));
    // a mutual specialization cannot flatten and says so
    assert!(rust.contains("// not generated: `A2` -- its specializations form a circle"));
    assert!(rust.contains("// not generated: `B2` -- its specializations form a circle"));
    // externals as fields; state machines are not value types
    assert!(rust.contains("pub external_item: fake::Payload,"));
    assert!(rust.contains("// not generated: `machinelike` -- no Rust type for its SysML type"));
    // untyped members and stray actions become notes
    assert!(rust.contains("// not generated: `loose` -- no Rust type for its SysML type"));
    assert!(rust.contains("`helper` -- ActionUsage not generated"));
    // an enumeration says what it left out: a member that is not one of
    // its values has nowhere to go in a Rust enum
    assert!(rust.contains("// not generated: `loudness` -- only `enum` values become variants"));
    // a named or ranged bound degrades to a Vec
    assert!(rust.contains("pub counted: Vec<i64>,"));
    assert!(rust.contains("pub window: Vec<i64>,"));
    // a valueless or computed default falls back to the type's own;
    // the External field keeps Holder from any Default impl at all
    assert!(rust.contains("pub vague: f64,"));
    assert!(rust.contains("pub derived_default: f64,"));
    assert!(!rust.contains("impl Default for Holder"));
    // a parameter typed by a generated struct uses that struct
    assert!(rust.contains("pub fn local(&self, holder: Holder)"));
}

#[test]
fn generic_parts_compose_with_their_parameters_carried_along() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Probe {\n\
         \t\tport store : Store;\n\
         \t\tperform action ping : Ping;\n\
         \t}\n\
         \tpart def Bay {\n\
         \t\tattribute label : String;\n\
         \t\tpart probe : Probe;\n\
         \t}\n\
         \tpart def Hall {\n\
         \t\tpart left_bay : Bay;\n\
         \t\tpart right_bay : Bay;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // the parameter travels up two levels, renamed after each field
    assert!(rust.contains("pub struct Bay<ProbeStore: fake::Store>"));
    assert!(rust.contains("pub probe: Probe<ProbeStore>,"));
    assert!(rust.contains(
        "pub struct Hall<LeftBayProbeStore: fake::Store, RightBayProbeStore: fake::Store>"
    ));
    assert!(rust.contains("pub left_bay: Bay<LeftBayProbeStore>,"));
    assert!(rust.contains("pub right_bay: Bay<RightBayProbeStore>,"));
    // generic structs claim neither Default nor derives
    assert!(!rust.contains("impl Default for Bay"));
    assert!(!rust.contains("#[derive(Debug, Clone, PartialEq)]\npub struct Bay"));
}

#[test]
fn a_declared_value_that_is_a_name_is_the_value_it_names() {
    // `= pinNumber` says where the number lives rather than repeating
    // it, and `Default` has to start from the same place the model
    // does -- through the port that became a generic parameter too.
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute pinNumber : Integer = 13;\n\
         \tattribute computed : Integer = pinNumber + 1;\n\
         \tpart def Board {\n\
         \t\tport store : Store;\n\
         \t\tattribute pin : Integer = pinNumber;\n\
         \t\tattribute derivedPin : Integer = computed;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(
        rust.contains("impl<Store: fake::Store + Default> Default for Board<Store>"),
        "{rust}"
    );
    assert!(rust.contains("pin: 13,"), "{rust}");
    // a name whose own value is an expression leaves nothing to start
    // from, and `Default` says so the only way it can
    assert!(rust.contains("derived_pin: Default::default(),"), "{rust}");
}

#[test]
fn requirement_stubs_dedupe_and_survive_odd_satisfactions() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Probe {\n\
         \t\tport store : Store;\n\
         \t\tperform action ping : Ping;\n\
         \t}\n\
         \tpart def Rig {\n\
         \t\tpart x_y : Probe;\n\
         \t\tpart xY : Probe;\n\
         \t}\n\
         \trequirement def Latency {\n\t\tdoc /* under 100ms */\n\t}\n\
         \trequirement def Coverage;\n\
         \trequirement def Untested;\n\
         \trequirement def Bounded {\n\
         \t\tattribute lower : Integer = 1;\n\
         \t\tattribute upper : Integer = 9;\n\
         \t}\n\
         \tverification def CheckBounded {\n\
         \t\t@code { :>> writtenIn = \"rust\"; :>> path = \"crate::checks::bounded\"; }\n\
         \t\tobjective { verify requirement : Bounded; }\n\
         \t}\n\
         \tverification def CheckUntested {\n\
         \t\tobjective { verify requirement : Untested; }\n\
         \t}\n\
         \trequirement : Latency;\n\
         \trequirement <'G.1'> vehicleSpecification {\n\
         \t\trequirement restated : Latency;\n\
         \t}\n\
         \tpart probe : Probe;\n\
         \tpart rig : Rig;\n\
         \tsatisfy requirement : Latency by probe;\n\
         \trequirement def Denied;\n\
         \tnot satisfy requirement : Denied by probe;\n\
         \tsatisfy requirement covered : Coverage by rig;\n\
         \tsatisfy requirement : Untested;\n\
         \tpackage Inner {\n\
         \t\trequirement def Latency;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // colliding parameter names get a bump instead of a clash
    assert!(rust.contains("pub struct Rig<XYStore: fake::Store, XYStore1: fake::Store>"));
    assert!(rust.contains("pub x_y: Probe<XYStore>,"));
    // one stub per requirement name, docs and satisfiers where they exist
    assert_eq!(rust.matches("fn latency()").count(), 1);
    assert!(rust.contains("/// under 100ms"));
    assert!(rust.contains("/// Satisfied by `probe`."));
    // `not satisfy` says the opposite, so nothing
    // answers for `Denied` and its stub names no one
    assert!(rust.contains("fn denied() {}"), "{rust}");
    // the declaring form names its requirement by typing, not after the
    // keyword, and traces through all the same
    assert!(rust.contains("/// Satisfied by `rig`."));
    // a requirement a verification case answers for runs it, and is
    // handed the numbers the requirement states about itself
    assert!(rust.contains("/// Verified by `CheckBounded`."));
    assert!(rust.contains("crate::checks::bounded(1, 9);"), "{rust}");
    // one whose case names no Rust stays on the list of what is owed
    assert!(rust.contains("/// Verified by `CheckUntested`."));
    assert!(rust.contains("fn untested() {}"));
    // a requirement stated only as a usage is its own, and says so
    assert!(rust.contains("/// SysML: `requirement vehicleSpecification`"));
    // one typed by a definition only restates it -- verifying `Latency`
    // is what verifies it, so it is not a second thing to verify
    assert!(!rust.contains("fn restated()"), "{rust}");
}

#[test]
fn state_machines_cover_their_table() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \titem def Job { attribute weight : Natural; }\n\
         \tstate def Flow {\n\
         \t\tstate rest;\n\
         \t\tstate busy;\n\
         \t\ttransition start first rest accept job : Job if job.weight > 0 do send job to rest then busy;\n\
         \t\ttransition stop first busy if true then rest;\n\
         \t\ttransition label first rest accept tag : String then busy;\n\
         \t\ttransition remote first busy accept p : Payload then rest;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // a trigger typed by a generated item carries it in the event
    assert!(rust.contains("Start(Job),"));
    // a scalar-typed trigger carries its scalar, as a field would
    assert!(rust.contains("    Label(String),"), "{rust}");
    // a bound item rides along by its Rust path
    assert!(rust.contains("Remote(fake::Payload),"));
    // guard without payload, guard with payload, effect hook and call
    assert!(rust.contains("fn guard_stop(&self) -> bool"));
    assert!(rust.contains("if hooks.guard_start(job)"));
    assert!(rust.contains("/// SysML effect of `start`."));
    assert!(rust.contains("hooks.effect_start(job);"));
    assert!(rust.contains("hooks.on_exit_rest();"));
}

/// `accept go : Boolean` waits for a boolean, and the event it reacts to
/// has to carry one. The event was a bare variant whenever the payload
/// was a scalar rather than a generated or bound type -- at the state
/// definition's level and inside a state body alike -- so the guard
/// over it had nothing to read and stayed `true`. A hook takes the
/// payload by reference, and a number is compared only as a number, so
/// the guard reads through it.
#[test]
fn a_trigger_carries_a_scalar_payload() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tstate def M {\n\
         \t\tstate a; state b;\n\
         \t\tstate c { accept go : Boolean if go then a; }\n\
         \t\ttransition up first a accept lvl : Integer if lvl > 3 then b;\n\
         \t\ttransition fine first b accept r : Real if r < 2 then c;\n\
         \t\ttransition say first b accept tag : String if tag == \"x\" then a;\n\
         \t\ttransition quiet first a accept n : Natural then c;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("    CToA(bool),"), "{rust}");
    assert!(rust.contains("    Up(i64),"), "{rust}");
    assert!(rust.contains("    Fine(f64),"), "{rust}");
    assert!(rust.contains("    Say(String),"), "{rust}");
    assert!(rust.contains("    Quiet(u64),"), "{rust}");
    // the guards translate over the payload rather than defaulting
    assert!(
        rust.contains("fn guard_up(&self, lvl: &i64) -> bool {\n        (*lvl) > 3\n"),
        "{rust}"
    );
    assert!(rust.contains("(*r) < 2.0"), "{rust}");
    assert!(rust.contains("tag.clone() == \"x\""), "{rust}");
    assert!(
        rust.contains("fn guard_c_to_a(&self, go: &bool) -> bool {\n        (*go)\n"),
        "{rust}"
    );
    assert!(
        rust.contains("(MState::C, MEvent::CToA(go)) if hooks.guard_c_to_a(go) => {"),
        "{rust}"
    );
    // no guard and no effect reads the payload, so nothing binds it
    assert!(
        rust.contains("(MState::A, MEvent::Quiet(_)) => {"),
        "{rust}"
    );
    compiles(&rust);
}

#[test]
fn a_perform_whose_action_never_resolved_is_a_comment() {
    // no unresolved==0 assertion here: the point is what generation does
    // when resolution failed upstream
    let mut ws = sysml_semantics::Workspace::new();
    let file = ws.add_file(
        "system.sysml",
        "package S {\n\tpart def Node {\n\t\tperform action ghost : Nowhere;\n\t}\n}\n",
    );
    let stats = ws.resolve_all();
    assert!(stats.unresolved > 0);
    let roots = ws.file_roots(file).to_vec();
    let rust = sysml_rust::generate(ws.model(), &roots).unwrap().rust;
    assert!(rust.contains("perform `ghost` -- its action did not resolve"));
}

#[test]
fn foreign_models_with_odd_bindings_do_not_confuse_the_reader() {
    // hand-built shapes an importer would never write: relationships
    // without targets, values that are not literals, unnamed attributes
    use sysml_model::{ElementKind, Model, Value};
    let mut model = Model::new();
    let part = model.create(ElementKind::PartDefinition);
    model.set(part, "declaredName", Value::String("Odd".to_string()));
    let perform = model.create(ElementKind::PerformActionUsage);
    model.set(perform, "declaredName", Value::String("go".to_string()));
    model.add_owned(part, perform);
    // a typing that never says what it types
    let typing = model.create(ElementKind::FeatureTyping);
    model.add_owned(perform, typing);

    // a metadata usage whose settings are broken in every way
    let rust_def = model.create(ElementKind::MetadataDefinition);
    model.set(rust_def, "declaredName", Value::String("code".to_string()));
    let meta = model.create(ElementKind::MetadataUsage);
    let says_code = model.create(ElementKind::FeatureTyping);
    model.set(says_code, "type", Value::Ref(rust_def));
    model.add_owned(meta, says_code);
    model.add_owned(part, meta);
    // a second usage of somebody else's metadata definition, whose
    // settings look exactly like a binding's and are none of this
    // generator's business
    let safety = model.create(ElementKind::MetadataDefinition);
    model.set(safety, "declaredName", Value::String("Safety".to_string()));
    let tagged = model.create(ElementKind::MetadataUsage);
    let says_safety = model.create(ElementKind::FeatureTyping);
    model.set(says_safety, "type", Value::Ref(safety));
    model.add_owned(tagged, says_safety);
    model.add_owned(part, tagged);
    let hollow = model.create(ElementKind::ReferenceUsage);
    model.add_owned(meta, hollow);
    let untargeted = model.create(ElementKind::Redefinition);
    model.add_owned(hollow, untargeted);
    let unvalued = model.create(ElementKind::FeatureValue);
    model.add_owned(hollow, unvalued);

    let numbered = model.create(ElementKind::ReferenceUsage);
    model.add_owned(meta, numbered);
    let redefinition = model.create(ElementKind::Redefinition);
    model.add_owned(numbered, redefinition);
    let attribute = model.create(ElementKind::AttributeUsage);
    model.set(
        attribute,
        "declaredName",
        Value::String("retries".to_string()),
    );
    model.add_owned(part, attribute);
    model.set(redefinition, "redefinedFeature", Value::Ref(attribute));
    let value = model.create(ElementKind::FeatureValue);
    model.add_owned(numbered, value);
    let literal = model.create(ElementKind::LiteralInteger);
    model.set(literal, "value", Value::Int(3));
    model.add_owned(value, literal);
    model.set(value, "value", Value::Ref(literal));

    // a setting that redefines something with no name at all, and one
    // whose value is an element that holds no literal: neither says
    // anything a binding could be read out of
    let nameless = model.create(ElementKind::ReferenceUsage);
    model.add_owned(meta, nameless);
    let to_nothing = model.create(ElementKind::Redefinition);
    model.add_owned(nameless, to_nothing);
    let anonymous = model.create(ElementKind::AttributeUsage);
    model.add_owned(part, anonymous);
    model.set(to_nothing, "redefinedFeature", Value::Ref(anonymous));
    let holds_a_literal = model.create(ElementKind::FeatureValue);
    model.add_owned(nameless, holds_a_literal);
    let three = model.create(ElementKind::LiteralInteger);
    model.set(three, "value", Value::Int(3));
    model.add_owned(holds_a_literal, three);
    model.set(holds_a_literal, "value", Value::Ref(three));

    let valueless = model.create(ElementKind::ReferenceUsage);
    model.add_owned(meta, valueless);
    let to_retries = model.create(ElementKind::Redefinition);
    model.add_owned(valueless, to_retries);
    model.set(to_retries, "redefinedFeature", Value::Ref(attribute));
    let holds_nothing = model.create(ElementKind::FeatureValue);
    model.add_owned(valueless, holds_nothing);
    let empty = model.create(ElementKind::Expression);
    model.add_owned(holds_nothing, empty);
    model.set(holds_nothing, "value", Value::Ref(empty));

    let rust = sysml_rust::generate(&model, &[part]).unwrap().rust;
    // The binding says a good deal and never says which language it is
    // about, so it is not this generator's: `@code` is written by models
    // bound to any language, and a Python class this generator took for
    // a Rust path would be a use of something no crate has. Read as no
    // binding at all, the definition is generated.
    assert!(rust.contains("struct Odd"), "{rust}");

    // and with the language said, it is an imported API and generated
    // not at all
    let spoken = model.create(ElementKind::ReferenceUsage);
    model.add_owned(meta, spoken);
    let to_language = model.create(ElementKind::Redefinition);
    model.add_owned(spoken, to_language);
    let language = model.create(ElementKind::AttributeUsage);
    model.set(
        language,
        "declaredName",
        Value::String("writtenIn".to_string()),
    );
    model.add_owned(part, language);
    model.set(to_language, "redefinedFeature", Value::Ref(language));
    let says_rust = model.create(ElementKind::FeatureValue);
    model.add_owned(spoken, says_rust);
    let rust_literal = model.create(ElementKind::LiteralString);
    model.set(rust_literal, "value", Value::String("rust".to_string()));
    model.add_owned(says_rust, rust_literal);
    model.set(says_rust, "value", Value::Ref(rust_literal));

    let rust = sysml_rust::generate(&model, &[part]).unwrap().rust;
    assert!(!rust.contains("struct Odd"), "{rust}");

    // without the metadata, the dangling typing is a comment
    let mut plain = Model::new();
    let part = plain.create(ElementKind::PartDefinition);
    plain.set(part, "declaredName", Value::String("Bare".to_string()));
    let perform = plain.create(ElementKind::PerformActionUsage);
    plain.set(perform, "declaredName", Value::String("go".to_string()));
    plain.add_owned(part, perform);
    let typing = plain.create(ElementKind::FeatureTyping);
    plain.add_owned(perform, typing);
    // an unnamed member contributes nothing, quietly -- even when it
    // carries a redefinition that never says what it redefines
    let anonymous = plain.create(ElementKind::AttributeUsage);
    plain.add_owned(part, anonymous);
    let hollow_redefinition = plain.create(ElementKind::Redefinition);
    plain.add_owned(anonymous, hollow_redefinition);
    let rust = sysml_rust::generate(&plain, &[part]).unwrap().rust;
    assert!(rust.contains("perform `go` -- its action did not resolve"));
    assert!(rust.contains("pub struct Bare"));

    // a hand-built machine with a broken transition: one end, and that
    // end a feature that chains to nothing -- the transition is skipped
    let mut machine = Model::new();
    let flow = machine.create(ElementKind::StateDefinition);
    machine.set(flow, "declaredName", Value::String("Flow".to_string()));
    let rest = machine.create(ElementKind::StateUsage);
    machine.set(rest, "declaredName", Value::String("rest".to_string()));
    machine.add_owned(flow, rest);
    let broken = machine.create(ElementKind::TransitionUsage);
    machine.set(broken, "declaredName", Value::String("broken".to_string()));
    machine.add_owned(flow, broken);
    let unchained = machine.create(ElementKind::Feature);
    machine.add_owned(broken, unchained);
    let rust = sysml_rust::generate(&machine, &[flow]).unwrap().rust;
    assert!(rust.contains("pub enum FlowState {"));
    assert!(!rust.contains("Broken"), "the transition must be skipped");
}

#[test]
fn half_broken_binding_settings_are_passed_over() {
    use sysml_model::{ElementKind, Model, Value};
    let mut model = Model::new();
    let part = model.create(ElementKind::PartDefinition);
    model.set(part, "declaredName", Value::String("Shaky".to_string()));
    let meta = model.create(ElementKind::MetadataUsage);
    model.add_owned(part, meta);

    // a setting redefining an UNNAMED attribute: value present, no key
    let unnamed_target = model.create(ElementKind::AttributeUsage);
    model.add_owned(part, unnamed_target);
    let nameless = model.create(ElementKind::ReferenceUsage);
    model.add_owned(meta, nameless);
    let redefinition = model.create(ElementKind::Redefinition);
    model.add_owned(nameless, redefinition);
    model.set(redefinition, "redefinedFeature", Value::Ref(unnamed_target));
    let value = model.create(ElementKind::FeatureValue);
    model.add_owned(nameless, value);
    let literal = model.create(ElementKind::LiteralInteger);
    model.set(literal, "value", Value::Int(1));
    model.add_owned(value, literal);
    model.set(value, "value", Value::Ref(literal));

    // a setting whose literal never got a value
    let named_target = model.create(ElementKind::AttributeUsage);
    model.set(
        named_target,
        "declaredName",
        Value::String("path".to_string()),
    );
    model.add_owned(part, named_target);
    let hollow = model.create(ElementKind::ReferenceUsage);
    model.add_owned(meta, hollow);
    let redefinition = model.create(ElementKind::Redefinition);
    model.add_owned(hollow, redefinition);
    model.set(redefinition, "redefinedFeature", Value::Ref(named_target));
    let value = model.create(ElementKind::FeatureValue);
    model.add_owned(hollow, value);
    let empty = model.create(ElementKind::LiteralString);
    model.add_owned(value, empty);
    model.set(value, "value", Value::Ref(empty));

    // no usable pair survived, so the part carries no binding and is a
    // plain generated struct
    let rust = sysml_rust::generate(&model, &[part]).unwrap().rust;
    assert!(rust.contains("pub struct Shaky"));
}

#[test]
fn an_action_no_port_provides_is_an_error() {
    let error = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tpart def Node {\n\
         \t\tport store : Store;\n\
         \t\tperform action stray : Orphan;\n\
         \t}\n}\n",
    )
    .unwrap_err();
    let text = error.to_string();
    assert!(text.contains("`Node` performs `stray`"), "{text}");
    assert!(text.contains("elsewhere::Api::orphan"), "{text}");
    assert!(!format!("{error:?}").is_empty());
}

#[test]
fn ports_and_parts_that_collide_still_name_their_parameters() {
    // a port whose camel-cased name equals the part's falls back to an
    // indexed parameter, and two ports coexist
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tpart def Depot {\n\
         \t\tport depot : Store;\n\
         \t\tport metrics : Metrics;\n\
         \t\tperform action ping : Ping;\n\
         \t}\n}\n",
    )
    .unwrap();
    assert!(rust.contains("pub struct Depot<P0: fake::Store, Metrics: fake::Metrics>"));
    assert!(rust.contains("pub depot: P0,"));
    assert!(rust.contains("self.depot.ping()"));
}

#[test]
fn calculations_translate_where_the_simple_subset_allows() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tcalc def Area {\n\
         \t\tin w : Real;\n\
         \t\tin h : Real;\n\
         \t\tw * h\n\
         \t}\n\
         \tcalc def Braking { in v : Real; return d : Real = v * v / 2.0; }\n\
         \tcalc def Weird { in x : Real; return r : Real = x[1]; }\n\
         \tcalc def Blank { in a : Real; return r : Real; }\n\
         \tcalc def Squared { in x : Real; return r : Real = x ** 2; }\n\
         \tcalc def Anon { in : Real; return r : Real = 1.0; }\n\
         \titem def Job { attribute weight : Integer; }\n\
         \tpart def Sensor {\n\
         \t\tattribute gain : Real = 2.0;\n\
         \t\tattribute offset : Real;\n\
         \t\tcalc reading : Real { in raw : Real; raw * gain + offset }\n\
         \t\tcalc silent : Real;\n\
         \t\tcalc def Inner { in a : Real; a + 1.0 }\n\
         \t}\n\
         \tstate def Chime {\n\
         \t\tstate quiet;\n\
         \t\tstate loud;\n\
         \t\ttransition ring first quiet accept p : Payload if p then loud;\n\
         \t\ttransition spark first quiet accept q : Job if q.weight[1] > 1 then loud;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // a trailing result expression, its bool-or-unified type inferred
    assert!(rust.contains("pub fn area(w: f64, h: f64) -> f64 {\n    w * h\n}"));
    // a declared return parameter with its own value clause
    assert!(rust.contains("pub fn braking(v: f64) -> f64 {\n    (v * v) / 2.0\n}"));
    // beyond the subset: the formula stays in the model's words
    assert!(rust.contains("/// The formula is beyond the simple subset"));
    assert!(rust.contains(
        "#[allow(unused_variables)]\npub fn weird(x: f64) -> f64 {\n    todo!(\"{}\", \"x[1]\")\n}"
    ));
    // typed but formula-less: an honest empty todo
    assert!(rust.contains("pub fn blank(a: f64) -> f64 {\n    todo!()\n}"));
    // `**` is Rust's `powf`, and a whole-number exponent is spelled as
    // the real number it stands for
    assert!(rust.contains("pub fn squared(x: f64) -> f64 {\n    f64::powf(x, 2.0)\n}"));
    // a literal return value, an anonymous `in` skipped from the arguments
    assert!(rust.contains("pub fn anon() -> f64 {\n    1.0\n}"));
    // a calc usage reads the struct through `self`, its own params plainly
    assert!(rust.contains(
        "    pub fn reading(&self, raw: f64) -> f64 {\n        (raw * self.gain) + self.offset\n    }"
    ));
    assert!(rust.contains("    pub fn silent(&self) -> f64 {\n        todo!()\n    }"));
    // a nested calc def generates at the top level, not as a note
    assert!(rust.contains("pub fn inner(a: f64) -> f64 {\n    a + 1.0\n}"));
    assert!(!rust.contains("CalculationDefinition not generated"));
    // guards that do not translate to a bool keep their open default
    assert!(rust.contains("fn guard_ring(&self, p: &fake::Payload) -> bool {\n        true\n    }"));
    assert!(rust.contains("fn guard_spark(&self, q: &Job) -> bool {\n        true\n    }"));
}

#[test]
fn calculations_note_what_they_cannot_type() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tcalc def Mixed { in a : Real; in b : Boolean; a * b }\n\
         \tcalc def Loose { in a : Real; }\n\
         \tcalc def Untyped { in a : Unbound; a }\n\
         \tcalc def Opaque { return r : Unbound; }\n\
         \tpart def Meter {\n\
         \t\tattribute reach : Real;\n\
         \t\tcalc opaque : Unbound;\n\
         \t\tcalc unfit : Real { in k : Unbound; k }\n\
         \t\tcalc fixed : Real = 9.8;\n\
         \t\tcalc odd : Real = reach[1];\n\
         \t\tcalc alone : Real { in : Integer; 4.0 }\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // arithmetic over what is no number and a missing formula both leave the type open
    assert!(rust.contains(
        "// not generated: calc def `Mixed` -- its result type is neither declared nor inferable"
    ));
    assert!(rust.contains(
        "// not generated: calc def `Loose` -- its result type is neither declared nor inferable"
    ));
    assert!(rust.contains("// not generated: calc def `Untyped` -- parameter `a` has no Rust type"));
    assert!(rust.contains("// not generated: calc def `Opaque` -- its return has no Rust type"));
    assert!(rust.contains("// not generated: calc `opaque` -- its result has no Rust type"));
    assert!(rust.contains("// not generated: calc `unfit` -- parameter `k` has no Rust type"));
    // literal clauses and untranslated formulas on calc usages
    assert!(rust.contains("    pub fn fixed(&self) -> f64 {\n        9.8\n    }"));
    assert!(rust.contains("    /// The formula is beyond the simple subset"));
    assert!(rust.contains("        todo!(\"{}\", \"reach[1]\")"));
    assert!(rust.contains("    pub fn alone(&self) -> f64 {\n        4.0\n    }"));
}

#[test]
fn what_the_model_is_made_of_is_said_even_where_it_cannot_be_written() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tport def Fuel {\n\t\tout item rate : Real;\n\t}\n\
         \tport def FuelIn {\n\t\tin item rate : Real;\n\t}\n\
         \tinterface def FuelLine {\n\
         \t\tend supplier : Fuel;\n\
         \t\tend consumer : FuelIn;\n\
         \t}\n\
         \taction def Wash {\n\t\tout washed : Real;\n\t}\n\
         \taction def Fit {\n\t\tin start : Real;\n\t\tout weights : Real;\n\t}\n\
         \taction def Session {\n\
         \t\taction wash : Wash;\n\
         \t\taction fit : Fit;\n\
         \t\taction;\n\
         \t\tfirst wash then fit;\n\
         \t\tflow from wash.washed to fit.start;\n\
         \t}\n\
         \tview def Overview;\n\
         \tviewpoint def Stakeholder;\n\
         \tpart def Stage {\n\
         \t\tattribute 'cross section' : Real;\n\
         \t\tattribute '2nd reading' : Real;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // an interface is its ends, which is a struct like any other
    assert!(rust.contains("pub struct FuelLine {"));
    assert!(rust.contains("pub supplier: Fuel,"));
    assert!(rust.contains("pub consumer: FuelIn,"));
    // a behaviour still cannot be written, but what the model says it is
    // made of goes to whoever has to write it
    assert!(rust.contains("/// Made of `wash : Wash`, `fit : Fit`."));
    assert!(rust.contains("/// then: `wash` -> `fit`"));
    assert!(rust.contains("/// flow: `washed` -> `start`"));
    // and a definition with no Rust shape at all is named, not passed
    // over in silence
    assert!(rust.contains("// not generated: `Overview` -- ViewDefinition has no Rust shape"));
    assert!(
        rust.contains("// not generated: `Stakeholder` -- ViewpointDefinition has no Rust shape")
    );
    // an escaped name holds whatever the modeller wrote; Rust spells
    // identifiers out of a smaller alphabet, and cannot start one with a
    // digit
    assert!(rust.contains("pub cross_section: f64,"));
    assert!(rust.contains("pub _2nd_reading: f64,"));
}

#[test]
fn a_dataflow_the_model_wired_completely_becomes_the_body() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \taction def Wash {\n\t\tin stream : Real;\n\t\tin steps : Integer;\n\t\tout washed : Real;\n\t}\n\
         \taction def Reap {\n\t\tin stream : Real;\n\t\tin start : Real;\n\
         \t\tout rows : Real;\n\t\tout teacher : Real;\n\t}\n\
         \taction def Fit {\n\t\tin rows : Real;\n\t\tin teacher : Real;\n\t\tout weights : Real;\n\t}\n\
         \taction def Session {\n\
         \t\tin stream : Real;\n\t\tin washout : Integer;\n\t\tout weights : Real;\n\
         \t\taction wash : Wash {\n\t\t\tin stream = Session::stream;\n\t\t\tin steps = Session::washout;\n\t\t}\n\
         \t\taction reap : Reap {\n\t\t\tin stream = Session::stream;\n\t\t}\n\
         \t\taction fit : Fit;\n\
         \t\tfirst wash then reap;\n\
         \t\tflow from wash.washed to reap.start;\n\
         \t\tfirst reap then fit;\n\
         \t\tflow from reap.rows to fit.rows;\n\
         \t\tflow from reap.teacher to fit.teacher;\n\
         \t\tflow from fit.weights to weights;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // the parts it is made of are what it demands of its implementor,
    // and the wiring is the body -- the order from the successions, the
    // arguments from the flows and the bindings, the result from the
    // flow into its own `out`
    assert!(
        rust.contains(concat!(
            "pub trait Session: Wash + Reap + Fit {\n",
            "    fn session(&mut self, stream: f64, washout: i64) -> f64 {\n",
            "        let wash = self.wash(stream, washout);\n",
            "        let reap = self.reap(stream, wash);\n",
            "        let fit = self.fit(reap.0, reap.1);\n",
            "        fit\n",
            "    }\n",
            "}\n",
        )),
        "{rust}"
    );
}

#[test]
fn a_dataflow_with_a_gap_in_it_is_not_written_half_way() {
    // the same shape, with nothing feeding `fit.teacher` and nothing
    // producing the result: an implementation that guessed at either
    // would be worse than one that asks
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \taction def Reap {\n\t\tin stream : Real;\n\t\tout rows : Real;\n\t}\n\
         \taction def Fit {\n\t\tin rows : Real;\n\t\tin teacher : Real;\n\t\tout weights : Real;\n\t}\n\
         \taction def Session {\n\
         \t\tin stream : Real;\n\t\tout weights : Real;\n\
         \t\taction reap : Reap {\n\t\t\tin stream = Session::stream;\n\t\t}\n\
         \t\taction fit : Fit;\n\
         \t\tfirst reap then fit;\n\
         \t\tflow from reap.rows to fit.rows;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("pub trait Session {\n    fn session(&mut self, stream: f64) -> f64;\n}"));
    // and what the model did say is still handed to whoever writes it,
    // along with which gap stopped the rest -- a modeller one flow short
    // should not have to guess which one
    assert!(rust.contains("/// Made of `reap : Reap`, `fit : Fit`."));
    assert!(rust.contains("/// then: `reap` -> `fit`"));
    assert!(rust.contains("/// Not performed here: nothing feeds `fit.teacher`."));
    // a leaf behaviour is not a dataflow with a gap in it, and is not
    // told off for having no parts
    assert!(
        rust.contains(
            "/// SysML: `action def Reap`\n\
             /// The model names this behaviour without saying how it runs; \
             the implementation is yours.\n\
             pub trait Reap {"
        ),
        "{rust}"
    );
}

#[test]
fn a_dataflow_is_refused_by_name_for_each_way_it_can_be_short() {
    // an array of a struct, a result made of several outs, a flow whose
    // end names the `in` of the same name, a literal bound to an input,
    // and one parameter fed to two subactions: the shapes an emulator
    // written this way actually has
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute def Word {\n\t\tattribute bits : Natural;\n\t}\n\
         \tpart def Regs {\n\t\tattribute x : Word[8] ordered;\n\t}\n\
         \taction def Fetch {\n\t\tin pc : Word;\n\t\tin bias : Natural;\n\t\tout word : Word;\n\t}\n\
         \taction def Run {\n\
         \t\tin regs : Regs;\n\t\tin pc : Word;\n\
         \t\tout regs : Regs;\n\t\tout pc : Word;\n\t}\n\
         \taction def Cycle {\n\
         \t\tin regs : Regs;\n\t\tin pc : Word;\n\
         \t\tout nextRegs : Regs;\n\t\tout nextPc : Word;\n\
         \t\taction fetch : Fetch {\n\t\t\tin pc = Cycle::pc;\n\t\t\tin bias = 4;\n\t\t}\n\
         \t\taction run : Run {\n\t\t\tin regs = Cycle::regs;\n\t\t\tin pc = Cycle::pc;\n\t\t}\n\
         \t\tfirst fetch then run;\n\
         \t\tflow from run.regs to nextRegs;\n\
         \t\tflow from run.pc to nextPc;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // an array of a struct starts without asking the struct to be `Copy`
    assert!(rust.contains("x: std::array::from_fn(|_| Default::default()),"));
    // `pc` goes to two subactions, so the first takes a copy; a literal
    // bound to an input is passed as written; and `run.regs` names the
    // `in` of that name, which the `out` is what was meant by
    assert!(
        rust.contains(concat!(
            "        let fetch = self.fetch(pc.clone(), 4);\n",
            "        let run = self.run(regs, pc);\n",
            "        (run.0, run.1)\n",
        )),
        "{rust}"
    );
}

#[test]
fn a_behaviour_performing_what_was_never_generated_says_so() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \taction def Outer {\n\
         \t\tin a : Real;\n\t\tout b : Real;\n\
         \t\taction bound : Ping;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(
        rust.contains("/// Not performed here: `bound` performs no generated action."),
        "{rust}"
    );
}

#[test]
fn a_flow_that_does_not_join_two_subactions_is_named_as_the_gap() {
    // a flow out of the definition's own parameter rather than out of a
    // subaction: there is no earlier call to read it from
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute def Pair {\n\t\tattribute rows : Real;\n\t}\n\
         \taction def Reap {\n\t\tin stream : Pair;\n\t\tout rows : Real;\n\t}\n\
         \taction def Fit {\n\t\tin rows : Real;\n\t\tout weights : Real;\n\t}\n\
         \taction def Session {\n\
         \t\tin stream : Pair;\n\t\tout weights : Real;\n\
         \t\taction reap : Reap {\n\t\t\tin stream = Session::stream;\n\t\t}\n\
         \t\taction fit : Fit;\n\
         \t\tfirst reap then fit;\n\
         \t\tflow from stream to fit.rows;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(
        rust.contains("/// Not performed here: a flow that does not come out of a subaction."),
        "{rust}"
    );
}

#[test]
fn a_behaviour_that_produces_nothing_performs_its_parts_for_their_effect() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \taction def Log {\n\t\tin line : String;\n\t}\n\
         \taction def Twice {\n\
         \t\tin line : String;\n\
         \t\taction first_ : Log {\n\t\t\tin line = Twice::line;\n\t\t}\n\
         \t\taction second : Log {\n\t\t\tin line = Twice::line;\n\t\t}\n\
         \t\tfirst first_ then second;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // nothing to return, so nothing is returned -- and the line fed to
    // both is cloned for the first of them
    assert!(
        rust.contains(concat!(
            "    fn twice(&mut self, line: String) {\n",
            "        let first_ = self.log(line.clone());\n",
            "        let second = self.log(line);\n",
            "    }\n",
        )),
        "{rust}"
    );
}

#[test]
fn one_output_read_by_two_subactions_is_read_twice() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute def Rows {\n\t\tattribute n : Natural;\n\t}\n\
         \taction def Reap {\n\t\tin seed : Natural;\n\t\tout rows : Rows;\n\t}\n\
         \taction def Score {\n\t\tin rows : Rows;\n\t\tout score : Natural;\n\t}\n\
         \taction def Keep {\n\t\tin rows : Rows;\n\t\tout kept : Natural;\n\t}\n\
         \taction def Both {\n\
         \t\tin seed : Natural;\n\t\tout total : Natural;\n\t\tout kept : Natural;\n\
         \t\taction reap : Reap {\n\t\t\tin seed = Both::seed;\n\t\t}\n\
         \t\taction scoring : Score;\n\
         \t\taction keeping : Keep;\n\
         \t\tfirst reap then scoring;\n\
         \t\tfirst scoring then keeping;\n\
         \t\tflow from reap.rows to scoring.rows;\n\
         \t\tflow from reap.rows to keeping.rows;\n\
         \t\tflow from scoring.score to total;\n\
         \t\tflow from keeping.kept to kept;\n\
         \t}\n\
         \tpart def Held {\n\t\tport store : Store;\n\t\tattribute seats : Natural[4] ordered;\n\t}\n\
         }\n",
    )
    .unwrap();
    // one producer, two consumers: the first of them takes a copy. Only
    // one flow arrives at each, so the second may take it
    assert!(
        rust.contains("let scoring = self.score(reap.clone());"),
        "{rust}"
    );
    assert!(rust.contains("let keeping = self.keep(reap);"), "{rust}");
    // an array of something bound to an API type cannot be started, so
    // the struct holding it gets no `Default`
    assert!(!rust.contains("impl Default for Held"), "{rust}");
}

#[test]
fn a_formula_over_two_numeric_types_says_so_where_the_error_will_be() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tcalc def Mean {\n\t\tin sum : Real;\n\t\tin count : Natural;\n\
         \t\treturn : Real = sum / count;\n\t}\n\
         \tcalc def Half {\n\t\tin sum : Real;\n\t\tin count : Real;\n\
         \t\treturn : Real = sum / count;\n\t}\n\
         }\n",
    )
    .unwrap();
    // Rust takes no quotient of these two as the model writes it, and the
    // reason the formula says more belongs where its reader is looking
    assert!(
        rust.contains("/// Mixed numeric parameters (`sum` is f64, `count` is u64)."),
        "{rust}"
    );
    // and one that agrees with itself is not told off
    assert!(
        rust.contains("pub fn half(sum: f64, count: f64) -> f64 {"),
        "{rust}"
    );
    assert_eq!(
        rust.matches("Mixed numeric parameters").count(),
        1,
        "{rust}"
    );
}

/// SysML names an escaped name anything at all -- `'Ideal Gas Parcel'`
/// is one name -- and Rust spells type names out of a much smaller
/// alphabet. Two names that differ only in what Rust cannot spell arrive
/// at the same type, and only one of them can have it.
#[test]
fn names_rust_cannot_spell_are_joined_up_and_never_collide() {
    let rust = generate(
        "package S {\n\
         \tpart def 'Ideal Gas Parcel';\n\
         \tpart def '2nd Stage';\n\
         \tpart def '+/-';\n\
         \tpart def IdealGasParcel;\n\
         \tpart def 'match';\n\
         \tpart def Vec;\n\
         \tpart def 'x²';\n\
         \tpackage Inner {\n\t\tpart def 'Ideal-Gas-Parcel';\n\t}\n\
         }\n",
    )
    .unwrap();
    // the words join up rather than the name ending at the first space,
    // a leading digit gets out of Rust's way, and a name with nothing
    // Rust can use still has to be called something
    assert!(rust.contains("pub struct IdealGasParcel"), "{rust}");
    assert!(rust.contains("pub struct _2ndStage"), "{rust}");
    // `_` is a pattern rather than a name, so a name Rust can spell no
    // part of gets one that at least says so
    assert!(rust.contains("pub struct Unnamed "), "{rust}");
    // three names arrive at `IdealGasParcel`; the first keeps it and the
    // others are named by where they came from, not written twice over
    assert_eq!(
        rust.matches("pub struct IdealGasParcel").count(),
        1,
        "{rust}"
    );
    assert!(
        rust.contains(
            "// not generated: `IdealGasParcel` -- `IdealGasParcel` is already the Rust name of `S::Ideal Gas Parcel`"
        ),
        "{rust}"
    );
    assert!(
        rust.contains("// not generated: `Ideal-Gas-Parcel` -- `IdealGasParcel` is already the Rust name of `S::Ideal Gas Parcel`"),
        "{rust}"
    );
    // a keyword, and a prelude name the file writes itself, both get out
    // of the way rather than shadowing what the generator needs
    assert!(rust.contains("pub struct match_"), "{rust}");
    assert!(rust.contains("pub struct Vec_"), "{rust}");
    // a superscript is alphanumeric and is not part of any Rust name
    assert!(rust.contains("pub struct x "), "{rust}");
    compiles(&rust);
}

/// A behaviour that performs itself would have to be its own supertrait,
/// which Rust reads as a circle and refuses.
#[test]
fn a_behaviour_made_of_itself_is_refused_by_name() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \taction def Prep {\n\t\tin whole : Real;\n\t\tout ready : Real;\n\t}\n\
         \taction def Grind {\n\
         \t\tin bean : Real;\n\t\tout dust : Real;\n\
         \t\taction prep : Prep {\n\t\t\tin whole = Grind::bean;\n\t\t}\n\
         \t\taction again : Grind;\n\
         \t\tfirst prep then again;\n\
         \t\tflow from prep.ready to again.bean;\n\
         \t\tflow from again.dust to dust;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(
        rust.contains("/// Not performed here: it is made of itself."),
        "{rust}"
    );
    assert!(!rust.contains("pub trait Grind: Grind"), "{rust}");
}

/// Two shapes a model reaches that a signature cannot: a succession with
/// one end, and a repeated field of a type that lives in someone else's
/// crate.
///
/// `then prep;` written before anything a step could follow says a step
/// follows, and there is nothing for it to follow: the succession names
/// one end and the other is nowhere.
#[test]
fn a_one_ended_succession_and_an_array_of_a_bound_type() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \taction def Prep {\n\t\tin whole : Real;\n\t\tout ready : Real;\n\t}\n\
         \taction def Once {\n\
         \t\tin bean : Real;\n\t\tout dust : Real;\n\
         \t\tthen prep;\n\
         \t\taction prep : Prep {\n\t\t\tin whole = Once::bean;\n\t\t}\n\
         \t\tflow from prep.ready to dust;\n\
         \t}\n\
         \tpart def Crate {\n\t\titem batch : Payload[3];\n\t}\n\
         }\n",
    )
    .unwrap();
    // one end is written and the other is not there, so an order
    // cannot be read off it
    assert!(
        rust.contains("/// Not performed here: a succession whose ends did not resolve."),
        "{rust}"
    );
    // three of someone else's type is an array, and nothing here knows
    // how to start one
    assert!(rust.contains("pub batch: [fake::Payload; 3],"), "{rust}");
    assert!(!rust.contains("impl Default for Crate"), "{rust}");
}

/// The shapes an API binding can ask for that a model written by hand
/// rarely does: a receiver that mutates, a call to await, a `Result` of
/// both halves, and a parameter typed by the API's own item. Their
/// documentation comes along, and a calculation whose result is a
/// comparison is a `bool`.
#[test]
fn a_binding_says_how_the_call_is_made_and_the_signature_follows() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tdoc /* what the package is for */\n\
         \tpart def Cellar {\n\
         \t\tdoc /* where the store is kept */\n\
         \t\tport main_store : Store;\n\
         \t\tperform action watch : Watch;\n\
         \t\tperform action count : Count;\n\
         \t\tcalc def Cold {\n\
         \t\t\tdoc /* whether it is cold enough */\n\
         \t\t\tin t : Real;\n\t\t\tt < 4.0\n\t\t}\n\
         \t}\n\
         \tstate def Cooling {\n\
         \t\tdoc /* how the cellar behaves */\n\
         \t\tstate warm;\n\t\tstate cold;\n\
         \t\ttransition chill first warm then cold;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // the receiver, the await and both halves of the Result are the
    // binding's, not a guess
    assert!(
        rust.contains(
            "pub async fn watch(&mut self, sku: String) \
             -> Result<fake::Payload, String> {"
        ),
        "{rust}"
    );
    assert!(rust.contains(".watch(sku).await"), "{rust}");
    // one that cannot fail returns its result plainly
    assert!(rust.contains("pub fn count(&self) -> f64 {"), "{rust}");
    // a comparison is a `bool`
    assert!(rust.contains("pub fn cold(t: f64) -> bool {"), "{rust}");
    // and what the model documents, the Rust documents
    assert!(rust.contains("/// where the store is kept"), "{rust}");
    assert!(rust.contains("/// whether it is cold enough"), "{rust}");
    assert!(rust.contains("/// how the cellar behaves"), "{rust}");
}

/// A model can say which Rust type it means -- `u16` rather than the
/// `i64` an unbounded `Integer` gets -- and a struct holding one is no
/// longer left without derives for it: the binding says what that type
/// can do, since only the model knows.
#[test]
fn a_bound_type_is_the_type_the_model_names() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute def Millis :> Integer { @code { :>> writtenIn = \"rust\"; :>> path = \"u16\"; :>> capabilities = \"Debug, Clone, PartialEq\"; } }\n\
         \tattribute def Ticks :> Integer { @code { :>> writtenIn = \"rust\"; :>> path = \"u8\"; } }\n\
         \tpart def Timer {\n\
         \t\tattribute period : Millis = 500;\n\
         \t\tattribute plain : Integer = 7;\n\
         \t\tcalc def Left { in now : Millis; in started : Millis; now - started }\n\
         \t}\n\
         \tattribute def Volts :> Real { @code { :>> writtenIn = \"rust\"; :>> path = \"f32\"; :>> capabilities = \"Debug, Clone, PartialEq, Default\"; } }\n\
    \tpart def Counter { attribute seen : Ticks; }\n\
    \tpart def Rail { attribute level : Volts; }\n\
         }\n",
    )
    .unwrap();
    // the width the model named, everywhere the type is used
    assert!(rust.contains("pub period: u16,"), "{rust}");
    assert!(rust.contains("pub plain: i64,"), "{rust}");
    assert!(
        rust.contains("pub fn left(now: u16, started: u16) -> u16 {"),
        "{rust}"
    );
    // what the binding claims, the struct may derive
    assert!(
        rust.contains("#[derive(Debug, Clone, PartialEq)]\npub struct Timer"),
        "{rust}"
    );
    // and what it claims nothing about, it may not: this generator says
    // nothing about a type it did not write
    assert!(rust.contains("pub struct Counter"), "{rust}");
    assert!(
        !rust.contains("#[derive(Debug, Clone, PartialEq)]\npub struct Counter"),
        "{rust}"
    );
}

/// Two paths to one general are not a circle. Reaching `Base` through
/// both `Left` and `Right` once meant "its specializations form a
/// circle" and no struct at all, which is what dropped 30 definitions
/// of the official corpus.
#[test]
fn a_diamond_flattens_and_only_a_real_circle_is_refused() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Base { attribute id : Integer; }\n\
         \tpart def Left :> Base { attribute l : Real; }\n\
         \tpart def Right :> Base { attribute r : Real; }\n\
         \tpart def Both :> Left, Right { attribute b : Boolean; }\n\
         \tpart def Ouro :> Round;\n\
         \tpart def Round :> Ouro;\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("pub struct Both"), "{rust}");
    // the inherited field arrives once, however many ways there are to it
    assert_eq!(rust.matches("pub id: i64,").count(), 4, "{rust}");
    assert!(
        rust.contains("// not generated: `Ouro` -- its specializations form a circle"),
        "{rust}"
    );
    compiles(&rust);
}

/// Metadata is how a model says anything about anything, and only one
/// definition of it -- this crate's own `@code` -- says which Rust item
/// something stands for. A `@Safety { :>> level = "high"; }` read
/// as a binding would make its part vanish without so much as a note.
#[test]
fn somebody_elses_metadata_is_not_a_rust_binding() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tmetadata def Safety { attribute level : String; }\n\
         \tpart def Engine {\n\
         \t\t@Safety { :>> level = \"high\"; }\n\
         \t\tattribute power : Real;\n\
         \t}\n\
         \tpart def Car { part e : Engine; }\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("pub struct Engine"), "{rust}");
    assert!(rust.contains("pub power: f64,"), "{rust}");
    assert!(rust.contains("pub e: Engine,"), "{rust}");
    compiles(&rust);
}

/// A struct has a size only if everything it holds inline does. The
/// cycle detector must look past the declared members of structs, or
/// a circle closing through an inherited field, or through the payload
/// of a variation's variant, reaches `rustc` with no `Box` in it.
#[test]
fn a_cycle_through_an_inherited_field_or_a_variant_payload_is_boxed() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Base { part b : B; }\n\
         \tpart def A :> Base;\n\
         \tpart def B { part a : A; }\n\
         \tpart def Tree { part root : Node; }\n\
         \tvariation part def Node { variant part leaf; variant part branch : Tree; }\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("pub b: Box<B>,"), "{rust}");
    assert!(rust.contains("Branch(Box<Tree>),"), "{rust}");
    compiles(&rust);
}

/// A variation is an enum, and whatever holds one asks it for a
/// `Default` -- which it can only have through a variant that carries
/// no payload, since that is the only kind `#[default]` accepts.
#[test]
fn a_variation_starts_at_its_first_payload_less_variant() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tvariation part def Mode { variant part off; variant part on; }\n\
         \tpart def Payload { attribute p : Real; }\n\
         \tvariation part def Loaded { variant part full : Payload; }\n\
         \tpart def Holder { part m : Mode; }\n\
         \tpart def Carrier { part l : Loaded; }\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("#[derive(Default)]\npub enum Mode"), "{rust}");
    assert!(rust.contains("    #[default]\n    Off,"), "{rust}");
    assert!(rust.contains("impl Default for Holder"), "{rust}");
    // every variant carries something, so nothing can start it and
    // nothing holding it can start either
    assert!(
        !rust.contains("#[derive(Default)]\npub enum Loaded"),
        "{rust}"
    );
    assert!(!rust.contains("impl Default for Carrier"), "{rust}");
    compiles(&rust);
}

/// SysML has one numeric tower and Rust has several. `1670` written
/// against a `Real` is a real, and Rust reads it as an integer and
/// refuses to put it in an `f64` -- or to multiply one by it.
#[test]
fn a_whole_number_against_a_real_gets_the_point_rust_needs() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Wheel {\n\
         \t\tattribute shift : Real = 1670;\n\
         \t\tattribute mass : Real = -5;\n\
         \t\tattribute area : Real = 2 * 3;\n\
         \t\tattribute count : Integer = 7;\n\
         \t}\n\
         \tcalc def Twice { in x : Real; return : Real = x * 2; }\n\
         \tcalc def Whole { in n : Integer; return : Integer = n * 2; }\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("shift: 1670.0,"), "{rust}");
    assert!(rust.contains("mass: -5.0,"), "{rust}");
    assert!(rust.contains("area: 2.0 * 3.0,"), "{rust}");
    assert!(rust.contains("x * 2.0"), "{rust}");
    // an integer target keeps the spelling the model chose
    assert!(rust.contains("count: 7,"), "{rust}");
    assert!(rust.contains("n * 2\n"), "{rust}");
    compiles(&rust);
}

/// Two ways a real reached `rustc` as something it will not read: a
/// literal base with no type to look `powf` up on, and a value the
/// model wrote that no `f64` holds.
#[test]
fn a_real_is_spelled_so_that_rust_reads_it_back() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Sq { attribute area : Real = 3.0 ** 2; attribute big : Real = 1e999; }\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("area: f64::powf(3.0, 2.0),"), "{rust}");
    assert!(rust.contains("big: f64::INFINITY,"), "{rust}");
    compiles(&rust);
}

/// SysML tells `fuelTank`, `fuel_tank` and `'fuel tank'` apart and Rust
/// does not. Every namespace Rust has -- a struct's fields, an enum's
/// variants, the module's own types and functions -- is settled here so
/// that what a model keeps apart stays apart.
#[test]
fn names_that_arrive_at_one_rust_spelling_are_told_apart() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Car {\n\
         \t\tattribute fuelTank : Real;\n\
         \t\tattribute fuel_tank : Real;\n\
         \t\tattribute 'fuel tank' : Real;\n\
         \t\tattribute '' : Real;\n\
         \t\tattribute '+' : Real;\n\
         \t}\n\
         \tenum def E { enum a_b; enum aB; }\n\
         \tcalc def fooBar { in x : Real; return : Real = x; }\n\
         \tcalc def FooBar { in x : Real; return : Real = x; }\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("pub fuel_tank: f64,"), "{rust}");
    assert!(rust.contains("pub fuel_tank_2: f64,"), "{rust}");
    assert!(rust.contains("pub fuel_tank_3: f64,"), "{rust}");
    assert!(rust.contains("pub unnamed: f64,"), "{rust}");
    assert!(rust.contains("pub unnamed_2: f64,"), "{rust}");
    assert!(rust.contains("    AB,"), "{rust}");
    assert!(rust.contains("    AB_2,"), "{rust}");
    // two calculations arrive at one function, and Rust keeps functions
    // in a namespace of their own, so only the name they share matters
    assert_eq!(rust.matches("pub fn foo_bar(").count(), 1, "{rust}");
    assert!(
        rust.contains(
            "// not generated: `FooBar` -- `foo_bar` is already the Rust name of `S::fooBar`"
        ),
        "{rust}"
    );
    compiles(&rust);
}

/// A state machine writes three types the state definition never named
/// -- `FooState`, `FooEvent`, `FooHooks` -- and its states and events
/// become enum variants, which are types and must be spelled as such.
#[test]
fn a_state_machine_spells_its_states_and_reserves_the_names_it_derives() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tstate def 'Traffic Light' {\n\
         \t\tstate 'red light';\n\
         \t\tstate green;\n\
         \t\tstate waiting { accept go : ScalarValues::Boolean then green; }\n\
         \t\ttransition 'go-green' first 'red light' then green;\n\
         \t}\n\
         \tpart def Junction { state s : 'Traffic Light'; }\n\
         \tstate def Foo { state a; state b; transition t first a then b; }\n\
         \tpart def FooState { attribute x : Real; }\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("pub enum TrafficLightState"), "{rust}");
    // a transition inside a state leaves from it, and is a row of the
    // table like any other, not left out with a note saying so.
    // Its `go : Boolean` rides in the event, unread by any guard or effect.
    assert!(
        rust.contains("(TrafficLightState::Waiting, TrafficLightEvent::WaitingToGreen(_)) => {"),
        "{rust}"
    );
    assert!(!rust.contains("transition inside state"), "{rust}");
    assert!(rust.contains("    RedLight,"), "{rust}");
    assert!(rust.contains("    GoGreen,"), "{rust}");
    assert!(rust.contains("pub s: TrafficLightState,"), "{rust}");
    // the machine wrote `FooState` first, so the part cannot have it
    assert!(
        rust.contains(
            "// not generated: `FooState` -- `FooState` is already the Rust name of `S::Foo`"
        ),
        "{rust}"
    );
    compiles(&rust);
}

/// Three types a signature reached for that the file never wrote: an
/// abstract definition, which flattens into its subtypes; an action,
/// which becomes a trait; and a state definition, whose three types are
/// none of them called what it is called.
#[test]
fn a_signature_names_only_what_the_file_writes_as_a_type() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tabstract item def Cmd { attribute code : Integer; }\n\
         \tstate def M { state a; state b; transition t first a accept c : Cmd then b; }\n\
         \tcalc def F { in c : Cmd; return : Real = 1.0; }\n\
         \taction def Act { in q : Other; }\n\
         \taction def Other;\n\
         }\n",
    )
    .unwrap();
    assert!(!rust.contains("(Cmd)"), "{rust}");
    assert!(!rust.contains(": Cmd"), "{rust}");
    assert!(!rust.contains(": Other"), "{rust}");
    compiles(&rust);
}

/// A `state def` with no states becomes an enum with no values, so it
/// has no `initial()` and nothing holding one can start.
#[test]
fn a_part_holding_a_stateless_machine_has_no_default() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tstate def Idle;\n\
         \tpart def P { attribute x : Real; state s : Idle; }\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("pub s: IdleState,"), "{rust}");
    assert!(!rust.contains("impl Default for P"), "{rust}");
    compiles(&rust);
}

/// A port's name becomes a generic parameter, which is a type name and
/// has to be spelled as one -- `port 'my port'` was writing
/// `pub struct Node<My port: ...>`.
#[test]
fn a_generic_parameter_is_named_the_way_a_type_is() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Node { port 'my port' : Store; part inner : Child; }\n\
         \tpart def Child { port store : Store; }\n\
         }\n",
    )
    .unwrap();
    assert!(
        rust.contains("pub struct Node<MyPort: fake::Store, InnerStore: fake::Store>"),
        "{rust}"
    );
}

/// Every multiplicity a model can write, as the container it means.
/// `[1..1]` is the default said out loud and `[0]` is nothing at all;
/// neither comes out as a `Vec`, which claims neither.
#[test]
fn a_multiplicity_becomes_the_container_it_states() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Thing { attribute v : Real; }\n\
         \tpart def Crate {\n\
         \t\tpart exactlyOne : Thing[1..1];\n\
         \t\tpart none : Thing[0];\n\
         \t\tpart twoToFive : Thing[2..5];\n\
         \t\tpart opt : Thing[0..1];\n\
         \t\tpart many : Thing[*];\n\
         \t\tpart three : Thing[3];\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("pub exactly_one: Thing,"), "{rust}");
    assert!(rust.contains("pub none: [Thing; 0],"), "{rust}");
    assert!(rust.contains("pub two_to_five: Vec<Thing>,"), "{rust}");
    assert!(rust.contains("pub opt: Option<Thing>,"), "{rust}");
    assert!(rust.contains("pub many: Vec<Thing>,"), "{rust}");
    assert!(rust.contains("pub three: [Thing; 3],"), "{rust}");
    compiles(&rust);
}

/// What the generator was handed that it could not write as Rust that
/// compiles, it writes otherwise or leaves open and says so: a
/// number specialized under a name of its own, a redefinition under a
/// new name, two generals handing down one name, text joined with `+`,
/// and values an `Integer` cannot hold.
#[test]
fn what_the_types_say_is_what_compiles() {
    let rust = generate(
        "package P {\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute def Kg :> Real;\n\
         \tpackage Q { abstract attribute def Real { attribute re : ScalarValues::Real; } }\n\
         \tpart def X1 { attribute x : Integer; }\n\
         \tpart def X2 { attribute x : String; }\n\
         \tpart def R2 :> X1 { attribute y :>> x = 7; }\n\
         \tpart def Both :> X1, X2;\n\
         \tpart def A {\n\
         \t\tattribute k : Kg = 1.0;\n\
         \t\tattribute q : Q::Real;\n\
         \t\tattribute st : String = \"x\" + \"y\";\n\
         \t\tattribute pw : Integer = 2 ** 3;\n\
         \t\tattribute big : Integer = 99999999999999999999;\n\
         \t\tattribute i : Integer = 1.5;\n\
         \t\tattribute one : Integer[1..1];\n\
         \t\tattribute three : Integer[3];\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("pub type Kg = f64;"), "{rust}");
    assert!(rust.contains("pub k: f64,"), "{rust}");
    // a model's own `Real` is not the library's
    assert!(!rust.contains("pub q: f64"), "{rust}");
    assert!(
        rust.contains("pub struct R2 {\n    pub y: i64,\n}"),
        "{rust}"
    );
    assert!(
        rust.contains("`x` is handed down by two generals that do not redefine one another"),
        "{rust}"
    );
    assert!(
        rust.contains("st: \"x\".to_string() + &\"y\".to_string(),"),
        "{rust}"
    );
    for open in ["pw", "big", "i"] {
        assert!(
            rust.contains(&format!("// left open: `{open}`")),
            "{open}: {rust}"
        );
    }
    assert!(rust.contains("pub one: i64,"), "{rust}");
    assert!(rust.contains("pub three: [i64; 3],"), "{rust}");
    assert!(rust.contains("/// SysML: `attribute def Kg`"), "{rust}");
    compiles(&rust);
}

#[test]
fn a_call_is_to_the_calculation_the_model_resolved_it_to_not_one_that_shares_its_name() {
    // `C` imports `B`, so its `F` is `B::F` -- the one with a formula --
    // and not the abstract `A::F` that shares the name. Which of the two
    // a lookup by name found depended on how a hash map was laid out, so
    // the same model came out two ways.
    let model = "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpackage A { abstract calc def F { in x : Real; return : Real; } }\n\
         \tpackage B { calc def F { in x : Real; return : Real; x * 2.0 } }\n\
         \tpackage C { private import B::*; calc def G { in a : Real; return : Real; F(a) } }\n\
         }\n";
    let rust = generate(model).unwrap();
    assert!(
        rust.contains("pub fn g(a: f64) -> f64 {\n    f(a)\n}"),
        "{rust}"
    );
    for _ in 0..12 {
        assert_eq!(
            generate(model).unwrap(),
            rust,
            "the output is not deterministic"
        );
    }
    compiles(&rust);

    // two `F`s with formulas: the second lost the Rust name `f` to the
    // first, so a call meaning the second has no function to call, and
    // calling the first would compute something else
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpackage A { calc def F { in x : Real; in y : Real; return : Real; x - y } }\n\
         \tpackage B {\n\
         \t\tcalc def F { in y : Real; in x : Real; return : Real; x / y }\n\
         \t\tcalc def G { in a : Real; return : Real; F(y = a, x = 2.0) }\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(
        rust.contains("todo!(\"{}\", \"F(y = a, x = 2.0)\")"),
        "{rust}"
    );
    assert!(!rust.contains("f(2.0, a)"), "{rust}");
    compiles(&rust);
}

#[test]
fn a_machine_starts_in_the_state_its_entry_names_not_the_first_one_declared() {
    let rust = generate(
        "package S {\n\
         \tstate def M {\n\
         \t\tentry; then b;\n\
         \t\tstate a;\n\
         \t\tstate b;\n\
         \t\ttransition go first a then b;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(
        rust.contains("    pub fn initial() -> Self {\n        MState::B\n    }"),
        "{rust}"
    );
    assert!(rust.contains("`entry; then b;`"), "{rust}");
    compiles(&rust);
}

#[test]
fn an_unnamed_transition_is_a_row_of_the_table_called_after_its_ends() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tstate def M {\n\
         \t\tstate a;\n\
         \t\tstate b;\n\
         \t\ttransition first b if true then a;\n\
         \t\ttransition b_to_a first a then b;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // the model's own `b_to_a` keeps its name, and the unnamed one is
    // called after its ends clear of it
    assert!(rust.contains("    BToA2,\n    BToA,\n"), "{rust}");
    assert!(
        rust.contains("(MState::B, MEvent::BToA2) if hooks.guard_b_to_a_2() => {"),
        "{rust}"
    );
    assert!(rust.contains("(MState::A, MEvent::BToA) => {"), "{rust}");
    compiles(&rust);
}

/// The behaviours below are made of these.
const STEPS: &str = "\tprivate import ScalarValues::*;\n\
     \taction def Measure { out reading : Real; }\n\
     \taction def Log { in reading : Real; }\n\
     \taction def Note { in text : String; }\n";

#[test]
fn a_decision_runs_the_one_branch_its_guards_choose() {
    let rust = generate(&format!(
        "package S {{\n{STEPS}\
         \taction def Choose {{\n\
         \t\tin flag : Boolean;\n\
         \t\tin level : Real;\n\
         \t\taction measure : Measure;\n\
         \t\taction high : Log;\n\
         \t\taction low : Log;\n\
         \t\taction neither : Log;\n\
         \t\taction finish : Measure;\n\
         \t\tfirst measure then d;\n\
         \t\tdecide d;\n\
         \t\t\tif flag then high;\n\
         \t\t\tif level > 1.0 then low;\n\
         \t\t\telse neither;\n\
         \t\tfirst high then m;\n\
         \t\tfirst low then m;\n\
         \t\tfirst neither then m;\n\
         \t\tmerge m;\n\
         \t\tfirst m then finish;\n\
         \t\tflow measure.reading to high.reading;\n\
         \t\tflow measure.reading to low.reading;\n\
         \t\tflow measure.reading to neither.reading;\n\
         \t}}\n\
         }}\n"
    ))
    .unwrap();
    assert!(
        rust.contains(concat!(
            "    fn choose(&mut self, flag: bool, level: f64) {\n",
            "        let measure = self.measure();\n",
            "        if flag {\n",
            "            let high = self.log(measure);\n",
            "        } else if level > 1.0 {\n",
            "            let low = self.log(measure);\n",
            "        } else {\n",
            "            let neither = self.log(measure);\n",
            "        }\n",
            "        let finish = self.measure();\n",
            "    }\n",
        )),
        "{rust}"
    );
    compiles(&rust);
}

#[test]
fn if_while_and_loop_actions_are_rusts_own_if_while_and_loop() {
    let rust = generate(&format!(
        "package S {{\n{STEPS}\
         \taction def Run {{\n\
         \t\tin flag : Boolean;\n\
         \t\tin text : String;\n\
         \t\taction measure : Measure;\n\
         \t\twhile flag {{ action again : Measure; action lg : Log; flow again.reading to lg.reading; }}\n\
         \t\tif flag {{ action more : Measure; }} else {{ action less : Measure; }}\n\
         \t\tloop action forever {{\n\
         \t\t\taction x : Log;\n\
         \t\t\tflow measure.reading to x.reading;\n\
         \t\t\taction say : Note {{ in text = Run::text; }}\n\
         \t\t}} until flag;\n\
         \t\tthen action last : Measure;\n\
         \t}}\n\
         }}\n"
    ))
    .unwrap();
    assert!(
        rust.contains(concat!(
            "    fn run(&mut self, flag: bool, text: String) {\n",
            "        let measure = self.measure();\n",
            "        while flag {\n",
            "            let again = self.measure();\n",
            "            let lg = self.log(again);\n",
            "        }\n",
            "        if flag {\n",
            "            let more = self.measure();\n",
            "        } else {\n",
            "            let less = self.measure();\n",
            "        }\n",
            "        loop {\n",
            "            let x = self.log(measure);\n",
            // read again on every pass, so it is not taken on the first
            "            let say = self.note(text.clone());\n",
            "            if flag {\n",
            "                break;\n",
            "            }\n",
            "        }\n",
            "        let last = self.measure();\n",
            "    }\n",
        )),
        "{rust}"
    );
    compiles(&rust);
}

#[test]
fn control_flow_a_body_cannot_honour_is_named_rather_than_dropped() {
    let rust = generate(&format!(
        "package S {{\n{STEPS}\
         \taction def Leaks {{\n\
         \t\tin flag : Boolean;\n\
         \t\tout result : Real;\n\
         \t\tif flag {{ action inner : Measure; flow inner.reading to result; }}\n\
         \t}}\n\
         \taction def Unguarded {{\n\
         \t\tin flag : Boolean;\n\
         \t\taction measure : Measure;\n\
         \t\taction lg : Log;\n\
         \t\tfirst measure;\n\
         \t\tif flag then lg;\n\
         \t\tflow measure.reading to lg.reading;\n\
         \t}}\n\
         \taction def Meets {{\n\
         \t\tin flag : Boolean;\n\
         \t\taction a : Measure;\n\
         \t\taction b : Measure;\n\
         \t\taction c : Measure;\n\
         \t\tdecide d;\n\
         \t\t\tif flag then a;\n\
         \t\t\telse b;\n\
         \t\tfirst a then c;\n\
         \t\tfirst b then c;\n\
         \t}}\n\
         \taction def Sends {{\n\
         \t\taction measure : Measure;\n\
         \t\tsend 1 to measure;\n\
         \t}}\n\
         }}\n"
    ))
    .unwrap();
    for (def, why) in [
        (
            "Leaks",
            "`result` is produced only inside a branch or a loop",
        ),
        ("Unguarded", "the succession out of `measure` is guarded"),
        (
            "Meets",
            "the ways out of `d` meet again other than at a `merge`, at `c`",
        ),
        ("Sends", "is a `send` -- no generated body performs one"),
    ] {
        let at = rust.find(&format!("pub trait {def}")).expect(def);
        let before = &rust[..at];
        let said = &before[before.rfind("/// SysML: `action def").unwrap()..];
        assert!(said.contains("Not performed here: "), "{def}: {said}");
        assert!(said.contains(why), "{def}: {said}");
    }
    compiles(&rust);
}

/// A state or a transition named after a Rust keyword, and two states
/// that spell alike in Rust, each get a hook of their own.
///
/// A hook is a prefix and a name, and `on_entry_r#move` is no Rust name
/// at all; `'a b'` and `a_b` both wanted `on_entry_a_b`.
#[test]
fn every_state_and_transition_has_a_hook_rust_can_name() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute def Go;\n\
         \tstate def M {\n\
         \t\tentry; then move;\n\
         \t\tstate move;\n\
         \t\tstate 'type';\n\
         \t\tstate 'a b';\n\
         \t\tstate a_b;\n\
         \t\ttransition 'type' first move accept g : Go if true then 'type';\n\
         \t\ttransition t2 first 'a b' accept Go then a_b;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("fn on_entry_move(&mut self)"), "{rust}");
    assert!(rust.contains("fn guard_type(&self"), "{rust}");
    assert!(rust.contains("fn on_entry_a_b(&mut self)"), "{rust}");
    assert!(rust.contains("fn on_entry_a_b_2(&mut self)"), "{rust}");
    assert!(!rust.contains("_r#"), "{rust}");
    compiles(&rust);
}

/// What a comment quotes from the model stays inside the comment.
///
/// A guard or a value written over several lines put its second line
/// after the comment's end, where it was read as code.
#[test]
fn model_text_quoted_in_a_comment_stays_on_its_line() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute def Sig { attribute level : Integer; attribute hot : Boolean; }\n\
         \tstate def M {\n\
         \t\tstate a; state b;\n\
         \t\ttransition t1 first a accept s : Sig\n\
         \t\t\tif s.level > 3\n\
         \t\t\t   and s.hot\n\
         \t\t\tthen b;\n\
         \t}\n\
         \tpart def P {\n\
         \t\tattribute x : Real = 1.0;\n\
         \t\tattribute y : Real = x * // twice\n\
         \t\t\t2.0;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(
        rust.contains("/// SysML guard: `[s.level > 3 and s.hot]`"),
        "{rust}"
    );
    assert!(rust.contains("`= x * // twice 2.0` is beyond"), "{rust}");
    compiles(&rust);
}

/// Two methods of one struct that spell alike in Rust are two methods.
#[test]
fn two_calculations_that_spell_alike_are_two_methods() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def P {\n\
         \t\tattribute x : Real = 1.0;\n\
         \t\tcalc fooBar : Real { x }\n\
         \t\tcalc foo_bar : Real { x * 2 }\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("pub fn foo_bar(&self)"), "{rust}");
    assert!(rust.contains("pub fn foo_bar_2(&self)"), "{rust}");
    compiles(&rust);
}

/// A formula reads a chain only through features that hold one value,
/// joins text the way Rust does, and makes the numbers on either side of
/// an operator the same kind of number.
#[test]
fn a_formula_is_rust_that_types_or_is_left_to_write() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Inner { attribute amount : Real = 2.0; attribute n : Integer = 1; }\n\
         \tpart def P {\n\
         \t\tattribute name : String = \"n\";\n\
         \t\tattribute r : Real = 2.0;\n\
         \t\tattribute i : Integer = 3;\n\
         \t\tpart line : Inner[0..1];\n\
         \t\tpart lines : Inner[*];\n\
         \t\tpart one : Inner;\n\
         \t\tcalc through : Real { one.amount * 2 }\n\
         \t\tcalc maybe : Real { line.amount * 2 }\n\
         \t\tcalc several : Real { lines.amount }\n\
         \t\tcalc greeting : String { \"a\" + name + \"!\" }\n\
         \t\tcalc big : Boolean { r > 1 and i < 2 }\n\
         \t\tcalc mixed : Real { one.amount ** 2 + one.n }\n\
         \t\tcalc half : Real { i / 2 }\n\
         \t}\n\
         \tcalc def Inferred { in a : Real; in b : Real; a * b + 1 }\n\
         \tconstraint def Pos { in v : Real; v > 0 }\n\
         }\n",
    )
    .unwrap();
    let body = |name: &str| {
        let at = rust.find(&format!("fn {name}(")).expect(name);
        let rest = &rust[at..];
        rest[rest.find('{').unwrap() + 1..rest.find("\n    }").unwrap_or(rest.len())]
            .trim()
            .to_string()
    };
    assert_eq!(body("through"), "self.one.amount * 2.0");
    // an `Option` and a `Vec` have no `amount`
    assert!(body("maybe").starts_with("todo!"), "{rust}");
    assert!(body("several").starts_with("todo!"), "{rust}");
    assert_eq!(
        body("greeting"),
        "(\"a\".to_string() + &self.name.clone()) + &\"!\".to_string()"
    );
    assert_eq!(body("big"), "(self.r > 1.0) && (self.i < 2)");
    assert_eq!(
        body("mixed"),
        "f64::powf(self.one.amount, 2.0) + (self.one.n as f64)"
    );
    assert_eq!(body("half"), "(self.i as f64) / 2.0");
    assert!(rust.contains("(a * b) + 1.0"), "{rust}");
    assert!(rust.contains("v > 0.0"), "{rust}");
    compiles(&rust);
}

/// A value that names another feature starts from that feature's value
/// as this field holds it, and an enumeration's value is its variant.
///
/// `attribute y : Real = c;` with `c : Integer = 2` wrote `y: 2`, which
/// is no `f64`, and `lvl : Level = Level::low` with `low = 0.25` wrote
/// `lvl: 0.25`; `Color::green` was never written at all, so the field
/// started at `Color::Red`.
#[test]
fn a_value_that_names_a_feature_is_written_for_the_field_it_starts() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tenum def Level :> Real { low = 0.25; high = 0.75; }\n\
         \tenum def Color { red; green; }\n\
         \tpart def P {\n\
         \t\tattribute c : Integer = 2;\n\
         \t\tattribute y : Real = c;\n\
         \t\tattribute lvl : Level = Level::high;\n\
         \t\tattribute col : Color = Color::green;\n\
         \t\tattribute nat : Natural = 3 - 5;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("y: 2.0,"), "{rust}");
    assert!(rust.contains("lvl: Level::High,"), "{rust}");
    assert!(rust.contains("col: Color::Green,"), "{rust}");
    // a `u64` refuses `3 - 5` at compile time, so it is left to write
    assert!(rust.contains("nat: Default::default(),"), "{rust}");
    compiles(&rust);
}

/// Two behaviours made of each other are no supertraits of each other.
#[test]
fn behaviours_made_of_each_other_are_no_circle_of_traits() {
    let rust = generate(
        "package S {\n\
         \taction def A1 { action b : B1; }\n\
         \taction def B1 { action a : A1; }\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("pub trait A1 {"), "{rust}");
    assert!(rust.contains("pub trait B1 {"), "{rust}");
    assert!(
        rust.contains("Not performed here: it is made of itself, by way of `B1`."),
        "{rust}"
    );
    compiles(&rust);
}

/// A declared value on a field that holds more or fewer than one value
/// is written in the container's form where one value is exactly what
/// the model says, and is left open, aloud, where it is not.
#[test]
fn a_declared_value_reaches_an_option_a_vec_and_an_array_of_one() {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file("scalars.kerml", SCALARS);
    let file = ws.add_file(
        "system.sysml",
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def P {\n\
         \t\tattribute opt : Integer[0..1] = 3;\n\
         \t\tattribute many : Integer[*] = 3;\n\
         \t\tattribute single : Real[1] = 2.5;\n\
         \t\tattribute word : String[0..*] = \"w\";\n\
         \t\tattribute three : Real[3] = 1.5;\n\
         \t\tattribute twoOrMore : Integer[2..*] = 4;\n\
         \t}\n\
         }\n",
    );
    ws.resolve_all();
    let roots = ws.file_roots(file).to_vec();
    let generated = sysml_rust::generate(ws.model(), &roots).unwrap();
    let rust = &generated.rust;
    assert!(rust.contains("opt: Some(3),"), "{rust}");
    assert!(rust.contains("many: vec![3],"), "{rust}");
    assert!(rust.contains("single: 2.5,"), "{rust}");
    assert!(rust.contains("word: vec![\"w\".to_string()],"), "{rust}");
    // one value is no three, and repeating it is a choice the model
    // never made
    assert!(
        rust.contains("// left open: `three` starts at its type's default"),
        "{rust}"
    );
    assert!(
        rust.contains("// left open: `twoOrMore` starts at its type's default"),
        "{rust}"
    );
    for name in ["three", "twoOrMore"] {
        assert!(
            generated
                .open
                .iter()
                .any(|open| open.why.starts_with(&format!("`{name}` starts"))),
            "{name}: {:?}",
            generated.open
        );
    }
    compiles(rust);
}

/// What a general does is done by every struct below it: its calcs and
/// performs are methods there, its API ports generic parameters, and a
/// calc redefined below is the one written.
#[test]
fn behaviour_declared_on_a_general_is_a_method_of_its_subtypes() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tprivate import Api::*;\n\
         \taction def Brake { in force : Real; }\n\
         \tabstract part def Base {\n\
         \t\tattribute k : Real = 2;\n\
         \t\tcalc twice : Real { k * 2 }\n\
         \t\tcalc thrice : Real { k * 3 }\n\
         \t\tperform action brake : Brake;\n\
         \t\tport store : Store;\n\
         \t\tperform action ping : Ping;\n\
         \t}\n\
         \tpart def Car :> Base { attribute :>> k = 5; calc :>> thrice : Real { k * 30 } }\n\
         \tpart def Truck :> Car;\n\
         }\n",
    )
    .unwrap();
    for name in ["Car", "Truck"] {
        let at = rust
            .find(&format!("impl<Store: fake::Store> {name}<Store> {{"))
            .unwrap_or_else(|| panic!("{name} has methods and the port's parameter:\n{rust}"));
        let block = &rust[at..rust[at..].find("\n}\n").map_or(rust.len(), |end| at + end)];
        assert!(
            block.contains("pub fn twice(&self) -> f64"),
            "{name}: {block}"
        );
        assert!(block.contains("self.k * 30.0"), "{name}: {block}");
        assert!(!block.contains("self.k * 3.0"), "{name}: {block}");
        assert!(
            block.contains("pub fn brake(&self, with: &mut impl Brake, force: f64)"),
            "{name}: {block}"
        );
        assert!(block.contains("self.store.ping()"), "{name}: {block}");
    }
    compiles(&format!(
        "{rust}\nmod fake {{ pub trait Store {{ fn ping(&self); }} }}\n"
    ));
}

/// A perform the model leaves unnamed is still performed: `perform
/// inner;` under the name it refers to, `perform action : Steer;` under
/// its type's, and the method says the name is not the model's.
#[test]
fn an_unnamed_perform_is_a_method_called_after_what_it_performs() {
    let rust = generate(
        "package S {\n\
         \taction def Steer;\n\
         \tpart def Car {\n\
         \t\tperform action : Steer;\n\
         \t\taction inner : Steer;\n\
         \t\tperform inner;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(
        rust.contains("pub fn steer(&self, with: &mut impl Steer)"),
        "{rust}"
    );
    assert!(
        rust.contains("pub fn inner(&self, with: &mut impl Steer)"),
        "{rust}"
    );
    assert!(
        rust.contains("/// Unnamed in the model: called here after its type.\n    pub fn steer("),
        "{rust}"
    );
    compiles(&rust);
}

/// A type's own functions -- `impl Gauge { pub fn new() -> Self; pub fn
/// total(&self) -> f64; pub fn grow(&mut self, amount: f64) }` -- are what
/// `sysml import-rust` writes as action defs bound to `fake::Gauge::new`
/// and the like. No trait declares them, so no port provides them, and
/// performing one was refused as an API no port of the part provides. One
/// that takes a receiver is called through the field holding a `Gauge`;
/// one that takes none on the type itself; and a part that holds no
/// `Gauge` -- or holds it as perhaps none -- says why it cannot.
#[test]
fn a_type_s_own_function_is_performed_through_what_holds_the_type() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tprivate import Api::*;\n\
         \titem def Gauge { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Gauge\"; } }\n\
         \taction def GaugeNew { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Gauge::new\"; :>> takesSelf = \"\"; :>> isAsync = false; :>> isFallible = false; } out result : Gauge; }\n\
         \taction def Total { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Gauge::total\"; :>> takesSelf = \"&self\"; :>> isAsync = false; :>> isFallible = false; } out result : Real; }\n\
         \taction def Grow { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Gauge::grow\"; :>> takesSelf = \"&mut self\"; :>> isAsync = false; :>> isFallible = false; } in amount : Real; }\n\
         \tpart def Meter {\n\
         \t\titem gauge : Gauge;\n\
         \t\tperform action total : Total;\n\
         \t\tperform action grow : Grow;\n\
         \t\tperform action fresh : GaugeNew;\n\
         \t}\n\
         \tpart def Bare { perform action total : Total; perform action fresh : GaugeNew; }\n\
         \tpart def Maybe { item gauge : Gauge[0..1]; perform action total : Total; }\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("self.gauge.total()"), "{rust}");
    assert!(
        rust.contains("pub fn grow(&mut self, amount: f64)")
            && rust.contains("self.gauge.grow(amount)"),
        "{rust}"
    );
    assert!(rust.contains("fake::Gauge::new()"), "{rust}");
    assert!(
        rust.contains("// not generated: perform `total` -- `fake::Gauge::total` is called on a `fake::Gauge`, and `Bare` holds none"),
        "{rust}"
    );
    assert!(
        rust.contains("`Maybe` holds `gauge` as perhaps none"),
        "{rust}"
    );
    compiles(&format!(
        "{rust}\nmod fake {{\n\
         #[derive(Clone, Debug, Default, PartialEq)] pub struct Gauge;\n\
         impl Gauge {{\n\
         pub fn new() -> Self {{ Gauge }}\n\
         pub fn total(&self) -> f64 {{ 0.0 }}\n\
         pub fn grow(&mut self, amount: f64) {{ let _ = amount; }}\n\
         }}\n}}\n"
    ));
}

/// An API function said to take no receiver is called on its type, and a
/// port is a value of that type, so it is not called through the port.
#[test]
fn a_function_of_a_port_s_api_with_no_receiver_is_not_called_through_it() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \taction def Open { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store::open\"; :>> takesSelf = \"\"; :>> isAsync = false; :>> isFallible = false; } }\n\
         \tpart def Node {\n\
         \t\tport store : Store;\n\
         \t\tperform action open : Open;\n\
         \t}\n}\n",
    )
    .unwrap();
    assert!(
        rust.contains("`fake::Store::open` takes no receiver, and a port is called through one"),
        "{rust}"
    );
}

/// A type's own function called on one of it has no one to be called on
/// where the part holds several.
#[test]
fn a_type_s_own_function_is_not_performed_through_several_of_it() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tprivate import Api::*;\n\
         \titem def Gauge { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Gauge\"; } }\n\
         \taction def Total { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Gauge::total\"; :>> takesSelf = \"&self\"; :>> isAsync = false; :>> isFallible = false; } out result : Real; }\n\
         \tpart def Many { item gauge : Gauge[*]; perform action total : Total; }\n\
         }\n",
    )
    .unwrap();
    assert!(
        rust.contains("`Many` holds `gauge` as several of them"),
        "{rust}"
    );
}

/// A number is no start for a field whose type is a struct, nor a
/// variant of one enumeration for a field of another.
#[test]
fn a_value_of_another_type_is_no_start_for_a_field() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute def Box { attribute side : Real; }\n\
         \tenum def Level { low; high; }\n\
         \tenum def Color { red; green; }\n\
         \tpart def P {\n\
         \t\tattribute b : Box = 3;\n\
         \t\tattribute lvl : Level = Color::green;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    // each starts at its type's default, the struct's given no `3`
    assert!(rust.contains("    pub b: Box_,\n"), "{rust}");
    assert!(!rust.contains("b: 3"), "{rust}");
    assert!(
        rust.contains("// left open: `lvl` starts at its type's default: `= Color::green`"),
        "{rust}"
    );
}

/// A formula's numbers are of two Rust types wherever the model's are of
/// two, and each was written as it came: a `Natural` negated or added to
/// an `Integer`, and an argument written for the caller's numbers rather
/// than for the parameter it is handed to, did not compile.
#[test]
fn numbers_of_two_kinds_agree_or_are_left_to_write() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tcalc def Neg { in n : Natural; return : Integer = -n; }\n\
         \tcalc def Sum { in n : Natural; in i : Integer; return : Integer = n + i; }\n\
         \tcalc def Less { in n : Natural; in m : Natural; return : Integer = n - m; }\n\
         \tcalc def Still { in n : Natural; in m : Natural; return : Natural = n - m; }\n\
         \tcalc def Guess { in n : Natural; in m : Natural; n - m }\n\
         \tcalc def Short { in n : Natural; in i : Integer; return : Natural = n + i; }\n\
         \tcalc def Twice { in n : Natural; return : Natural = n * 2; }\n\
         \tcalc def Mix { in a : Integer; in b : Real; return : Real = a * b - 2; }\n\
         \tcalc def Call { in x : Real; in k : Natural;\n\
         \t\treturn : Real = Mix(2, x) + Mix(b = 3, a = k) + Twice(k); }\n\
         \tcalc def Round { in x : Integer; return : Integer = Mix(x, 2); }\n\
         \tcalc def Few { in x : Real; return : Real = Mix(2); }\n\
         \tcalc def Maybe { in a : Real[0..1]; return : Real = a; }\n\
         \tcalc def More { in a : Real[*]; return : Real = -a + 1; }\n\
         \tcalc def All { in a : Real[*]; return : Real[*] = a; }\n\
         \tcalc def Same { in a : Real[*]; in b : Real[*]; return : Boolean = a == b; }\n\
         \tcalc def Pick { in b : Boolean; in a : Real[*]; return : Real = if b ? a else 1; }\n\
         \tcalc def Power { in n : Natural; return : Real = n ** 2 + 2 ** n; }\n\
         \tconstraint def Above { in n : Natural; n > -1 and 3 - 5 < n }\n\
         \tconstraint def Both { in k : Natural; Above(k) and Above(1) }\n\
         \tcalc def Told { in s : String; return : String = s; }\n\
         \tcalc def Wrong { return : String = Told(3); }\n\
         \tpart def P { attribute n : Natural = -2; }\n\
         }\n",
    )
    .unwrap();
    for says in [
        "-(n as i64)",
        "    (n as i64) + i\n",
        "(n: u64, m: u64) -> i64 {\n    (n as i64) - (m as i64)\n",
        "(n: u64, m: u64) -> u64 {\n    n - m\n",
        "(mix(2, x) + mix(k as i64, 3.0)) + (twice(k) as f64)",
        "todo!(\"{}\", \"n + i\")",
        "todo!(\"{}\", \"Mix(x, 2)\")",
        "todo!(\"{}\", \"Mix(2)\")",
        "todo!(\"{}\", \"a\")",
        "todo!(\"{}\", \"-a + 1\")",
        "todo!(\"{}\", \"if b ? a else 1\")",
        "todo!(\"{}\", \"Told(3)\")",
        "(a: Vec<f64>, b: Vec<f64>) -> bool {\n    a == b\n",
        "f64::powf(n as f64, 2.0) + f64::powf(2.0, n as f64)",
        "((n as i64) > (-1)) && ((3 - 5) < (n as i64))",
        "above(k) && above(1)",
        "`n` starts at its type's default: `= -2` is beyond",
    ] {
        assert!(rust.contains(says), "{says}\n---\n{rust}");
    }
    compiles(&rust);
}

/// What a body says of a part -- `part eng : Engine { attribute :>> power
/// = 99.0; }` -- was dropped, and the part started as its type does.
#[test]
fn what_a_part_s_own_body_says_is_what_it_starts_as() {
    let generated = generated(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Wheel { attribute r : Real = 1.0; attribute load : Real; }\n\
         \tpart def Engine {\n\
         \t\tattribute power : Real default 10.0; attribute twin : Real = power;\n\
         \t\tattribute three : Integer = 3; part w : Wheel { :>> load = power; }\n\
         \t}\n\
         \tpart def Car {\n\
         \t\tattribute base : Real default 3.0;\n\
         \t\tpart eng : Engine { attribute :>> power = 99.0; part :>> w { :>> r = base; }\n\
         \t\t\tattribute extra : Real; doc /* quick */ }\n\
         \t\tpart full : Wheel { :>> r = 1.5; :>> load = 2.5; }\n\
         \t\tpart ws : Wheel[4] { :>> r = 2.0; }\n\
         \t\tpart spare : Wheel[0..1] { :>> r = 3.0; }\n\
         \t\tpart odd : Engine { :>> power = base * 2; attribute :>> three : Natural; }\n\
         \t\tpart again : Engine { :>> power = base; }\n\
         \t\tpart told : Engine = eng { :>> power = 1.0; }\n\
         \t}\n\
         \tpart def Fast :> Car { attribute :>> base = 7.0; part :>> eng { :>> power = 5.0; } }\n\
         \tpart def Tree { part kids : Tree[0..1] { part :>> kids; } }\n\
         }\n",
    );
    let rust = &generated.rust;
    for says in [
        // and whatever follows what is restated follows it here
        "            eng: Engine {\n                power: 99.0,\n                twin: 99.0,\n\
         \x20               w: Wheel {\n                    r: 3.0,\n                    \
         load: 99.0,\n                },\n                ..Default::default()\n            },\n",
        "            eng: Engine {\n                power: 5.0,\n                twin: 5.0,\n\
         \x20               w: Wheel {\n                    r: 7.0,\n                    \
         load: 5.0,\n                },\n                ..Default::default()\n            },\n",
        // every field of it, so nothing is left for `Default` to fill
        "            full: Wheel {\n                r: 1.5,\n                load: 2.5,\n\
         \x20           },\n",
        "            ws: std::array::from_fn(|_| Wheel {\n                r: 2.0,\n",
        "            w: Wheel {\n                load: 10.0,\n                ..Default",
        "`eng` says `extra` of its own, which its type has no field for",
        "`spare` says `r` of its own, and its type's default is all it starts from",
        "`odd.power` starts as its type says: `= base * 2` is beyond",
        "`odd.twin` starts as its type says, and not from what is restated here",
        "`odd` says `three` of its own, of another type than its type's",
    ] {
        assert!(rust.contains(says), "{says}\n---\n{rust}");
    }
    assert!(
        generated.open.iter().any(|it| it.why.contains("`extra`")),
        "{:?}",
        generated.open
    );
    compiles(rust);
}

/// A field bound to another -- `copy = base` -- started from what that one
/// was where it was declared, whatever a specialization made of it.
#[test]
fn a_value_that_names_a_feature_follows_what_redefines_it() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute k : Real = 4.0;\n\
         \tpart def Engine { attribute power : Real default 10.0; }\n\
         \tpart def Wheel { attribute r : Real = 1.0; }\n\
         \tpart def Axle { part left : Wheel { :>> r = 8.0; } }\n\
         \tpart def Car {\n\
         \t\tattribute base : Integer default 3; attribute copy : Integer = base;\n\
         \t\tattribute out : Real = k; part eng : Engine; attribute deep : Real = eng.power;\n\
         \t\tpart ax : Axle; attribute far : Real = ax.left.r;\n\
         \t}\n\
         \tpart def Fast :> Car { attribute :>> base = 7; part :>> eng { :>> power = 5.0; } }\n\
         \tpart def Slow :> Car { attribute :>> base; attribute :>> copy; }\n\
         \tpart def A { attribute x : Integer = 1; }\n\
         \tpart def B { attribute y : Integer = 2; }\n\
         \tpart def Torn :> A, B { attribute z :>> x, y; }\n\
         }\n",
    )
    .unwrap();
    assert!(
        rust.contains(
            "            base: 7,\n            eng: Engine {\n                power: 5.0,\n\
             \x20           },\n            copy: 7,\n            out: 4.0,\n            \
             deep: 5.0,\n            ax: Default::default(),\n            far: 8.0,\n"
        ),
        "{rust}"
    );
    // what is redefined without a value is worth what it was; two things
    // redefined at once, worth two, are worth neither
    assert!(
        rust.contains("            base: 3,\n            copy: 3,\n"),
        "{rust}"
    );
    assert!(
        rust.contains("pub struct Torn {\n    pub z: i64,"),
        "{rust}"
    );
    assert!(!rust.contains("            z: "), "{rust}");
    compiles(&rust);
}

/// A general reached before the one that redefines its feature handed the
/// feature down all the same: `x` as it was first declared, or beside the
/// `y` that stands in its place. What is redefined is not inherited.
#[test]
fn what_a_general_redefines_is_not_inherited_by_another_way() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def A { attribute x : Integer default 1; port p : Api::Plain; }\n\
         \tpart def B :> A { attribute :>> x default 2; port q :>> p; }\n\
         \tpart def C :> A { attribute y :>> x default 3; }\n\
         \tpart def D :> A, B;\n\
         \tpart def E :> A, C;\n\
         \tpart def B2 :> A { attribute :>> x default 9; }\n\
         \tpart def F :> B, B2;\n\
         }\n",
    )
    .unwrap();
    let of = |name: &str| {
        let at = rust.find(&format!("/// SysML: `part def {name}`")).unwrap();
        let rest = &rust[at + 1..];
        &rest[..rest.find("/// SysML").unwrap_or(rest.len())]
    };
    assert!(of("D").contains("x: 2,"), "{rust}");
    assert!(!of("D").contains("not generated: `x`"), "{rust}");
    assert_eq!(rust.matches("port `p`").count(), 4, "{rust}");
    assert!(!of("D").contains("port `p`"), "{rust}");
    assert!(
        of("E").contains("y: 3,") && !of("E").contains("x:"),
        "{rust}"
    );
    // two that do clash still do
    assert!(of("F").contains("// not generated: `x`"), "{rust}");
}

/// A `ref part` refers to a thing it does not own, and a field owns what
/// it holds: two that refer to each other were a struct around a `Box` of
/// the other, which compiled and could never be built.
#[test]
fn references_that_lead_back_to_each_other_are_no_field() {
    let generated = generated(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tpart def Node { ref part peer : Peer; attribute n : Integer = 1; }\n\
         \tpart def Peer { ref part node : Node; }\n\
         \tpart def Low :> Node;\n\
         \tpart def Own { part kid : Kid; }\n\
         \tpart def Kid { ref part dad : Own; }\n\
         \tpart def Ring { ref part next : Ring; ref part maybe : Ring[0..1];\n\
         \t\tref part every : Ring[*]; ref part two : Ring[2]; ref part none : Ring[0]; }\n\
         \tpart def Uses { ref part node : Node; }\n\
         }\n",
    );
    let rust = &generated.rust;
    for says in [
        "// not generated: `peer` -- it refers to a `Peer`, which leads back here",
        "pub struct Node {\n    pub n: i64,\n}",
        "pub struct Low {\n    pub n: i64,\n}",
        "pub struct Own {\n    pub kid: Kid,\n}",
        "pub struct Kid {\n}",
        "// not generated: `dad`",
        "    pub maybe: Option<Box<Ring>>,\n    pub every: Vec<Ring>,\n    pub none: [Box<Ring>; 0],\n}",
        "// not generated: `two`",
        // one that does not is the field it was
        "pub struct Uses {\n    pub node: Node,\n}",
    ] {
        assert!(rust.contains(says), "{says}\n---\n{rust}");
    }
    // said of the definition and of whatever inherits it
    assert_eq!(
        rust.matches("// not generated: `peer`").count(),
        2,
        "{rust}"
    );
    assert!(
        generated.open.iter().any(|it| it.why.contains("`peer`")),
        "{:?}",
        generated.open
    );
    compiles(&format!(
        "{rust}\npub fn built() -> (Node, Peer, Own) {{ Default::default() }}\n"
    ));
}

/// A machine is in the states it inherits as much as in those it declares:
/// they and their transitions were left out, the machine's own transition
/// between an inherited state and one of its own with them.
#[test]
fn a_machine_has_the_states_it_inherits() {
    let rust = generate(
        "package S {\n\
         \titem def Msg;\n\
         \tstate def Base { entry; then idle; state idle { accept m : Msg then busy; }\n\
         \t\tstate busy; transition back first busy then idle; }\n\
         \tstate def Sub :> Base { state extra; state :>> busy { accept m : Msg then extra; }\n\
         \t\ttransition on first idle accept m : Msg then extra; }\n\
         \tstate def Own :> Base { entry; then last; state last; }\n\
         \tstate def Both parallel { state a; }\n\
         \tstate def Below :> Both;\n\
         \tpart def P { state s : Sub; state b : Below; }\n\
         }\n",
    )
    .unwrap();
    for says in [
        "pub enum SubState {\n    Extra,\n    Busy,\n    Idle,\n}",
        "        SubState::Idle\n",
        "(SubState::Busy, SubEvent::Back)",
        "(SubState::Idle, SubEvent::IdleToBusy(_))",
        "(SubState::Idle, SubEvent::On(_))",
        "(SubState::Busy, SubEvent::BusyToExtra(_))",
        "        OwnState::Last\n",
        "// not generated: state def `Below` -- its states are parallel",
        "// not generated: state `b`",
        "s: SubState::initial(),",
    ] {
        assert!(rust.contains(says), "{says}\n---\n{rust}");
    }
    compiles(&rust);
}

/// What a state definition says and no row of the table holds: each was
/// left out with nothing said.
#[test]
fn what_a_machine_s_table_cannot_hold_is_said() {
    let generated = generated(
        "package S {\n\
         \titem def Msg; action def Act; abstract part def Any; part def Pd;\n\
         \tstate def T { state z; }\n\
         \tstate def M {\n\
         \t\tentry action start : Act; then a; do action watch; exit;\n\
         \t\tin part p : Pd;\n\
         \t\tstate a { entry action go : Act; do action turn { } exit leave; }\n\
         \t\taction leave : Act;\n\
         \t\tstate b { entry; then in1; state in1; }\n\
         \t\tstate c : T;\n\
         \t\tstate d { entry assign x := 1; attribute x; }\n\
         \t\ttransition t1 first a accept Msg via p then b;\n\
         \t\ttransition t2 first b accept after 5 then a;\n\
         \t\ttransition t3 first b accept when true then a;\n\
         \t\ttransition t4 first b accept x : Any then a;\n\
         \t\ttransition t5 first a then finish;\n\
         \t\ttransition first b then finish;\n\
         \t\tsuccession a then b;\n\
         \t\taction finish;\n\
         \t}\n\
         }\n",
    );
    let rust = &generated.rust;
    for says in [
        "the machine's own `entry`, `start` -- nothing runs it here",
        "the machine's own `do`, `watch` -- nothing runs it here",
        "the succession `a` -> `b` -- only a transition is a row of the table",
        "the `do` of state `a`, `turn` -- nothing runs it here",
        "the states inside state `b` -- the machine is in `b`",
        "the states of `T`, which state `c` is one of",
        "what `t1` accepts through, `p`",
        "what `t2` waits for, `accept after 5`",
        "what `t3` waits for, `accept when true`",
        "what `t4` accepts, a `Any` -- no Rust type for its SysML type",
        "transition `t5` -- an end of it is no state of this machine",
        "the transition `b` -> `finish` -- an end of it is no state of this machine",
    ] {
        assert!(
            rust.contains(&format!("// not generated: {says}")),
            "{says}\n---\n{rust}"
        );
        assert!(
            generated.open.iter().any(|it| it.why.contains(says)),
            "{says}"
        );
    }
    for says in [
        "        MState::A\n",
        "    /// SysML: `entry` performs `go`.\n    fn on_entry_a(",
        "    /// SysML: `exit` performs `leave`.\n    fn on_exit_a(",
        "    /// SysML: `entry` performs what the model writes there.\n    fn on_entry_d(",
        "    /// SysML: `accept Msg`.\n    T1,\n",
    ] {
        assert!(rust.contains(says), "{says}\n---\n{rust}");
    }
    // `entry;` and `exit;` say nothing to say
    assert!(!rust.contains("own `exit`"), "{rust}");
    compiles(rust);
}

/// `enum def Level :> Integer { low = 1; high = 10; }` became `{ Low, High
/// }`, and what either is worth was nowhere.
#[test]
fn the_values_of_an_enumeration_are_what_its_members_are_worth() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tenum def Level :> Integer { low = 1; high = 10; }\n\
         \tenum def Word :> String { enum yes = \"y\"; enum no = \"n\"; }\n\
         \tenum def Part :> Integer { enum some = 1; enum none; }\n\
         \tenum def Loose { a = 1; b = 2; }\n\
         \tenum def Plain { red; green; }\n\
         }\n",
    )
    .unwrap();
    for says in [
        "pub fn value(self) -> i64 {\n        match self {\n            Level::Low => 1,\n            \
         Level::High => 10,\n",
        "Word::Yes => \"y\".to_string(),",
        "// not generated: the value of `some` -- `value()` is written only where",
        "// not generated: the value of `a` --",
        "// not generated: the value of `b` --",
    ] {
        assert!(rust.contains(says), "{says}\n---\n{rust}");
    }
    assert_eq!(rust.matches("pub fn value(").count(), 2, "{rust}");
    assert_eq!(rust.matches("not generated").count(), 3, "{rust}");
    compiles(&rust);
}

/// `perform action :>> w` performs what the `w` it redefines performs; it
/// was said to perform an action that did not resolve.
#[test]
fn a_redefined_perform_performs_what_it_redefines_does() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \taction def Do { in a : Real; }\n\
         \taction def Rest;\n\
         \tpart def Q { perform action w : Do { in a = 1.0; } action r : Rest; perform r; }\n\
         \tpart def Q2 :> Q { perform action :>> w { in a = 3.0; } }\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("with.r#do(3.0)"), "{rust}");
    assert!(!rust.contains("did not resolve"), "{rust}");
    compiles(&rust);
}

/// Whether a definition specializes itself was asked of everything above
/// it, for everything above it, for every definition: a chain of twice as
/// many took ten times as long, and this one over a minute.
#[test]
fn a_long_chain_of_generals_is_read_once() {
    let mut text = "package S { part def D0 { attribute x; }\n".to_string();
    for at in 1..500 {
        text += &format!("part def D{at} :> D{};\n", at - 1);
    }
    text += "part def C0 :> C499;\n";
    for at in 1..500 {
        text += &format!("part def C{at} :> C{};\n", at - 1);
    }
    let begun = std::time::Instant::now();
    let rust = generate(&(text + "}\n")).unwrap();
    assert!(rust.contains("pub struct D499"), "{rust}");
    assert!(rust.contains("`C250` -- its specializations form a circle"));
    assert!(
        begun.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        begun.elapsed()
    );
}

/// `sysml import-rust` writes the path of `fn r#do` as `do`, which no
/// call can be spelled by; and a port called `logger` made the generic
/// parameter `Logger`, which a field of the file's own type `Logger` was
/// then declared with.
#[test]
fn what_a_port_is_bound_to_is_spelled_clear_of_rust_and_of_the_file() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \taction def Run { @code { :>> writtenIn = \"rust\"; :>> path = \"fake::Store::do\"; :>> takesSelf = \"&self\"; :>> isFallible = false; } }\n\
         \tpart def Logger;\n\
         \tpart def P1;\n\
         \tpart def Node {\n\
         \t\tport store : Store;\n\
         \t\tport logger : Metrics;\n\
         \t\tpart kept : Logger;\n\
         \t\tpart one : P1;\n\
         \t\tperform action run : Run;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("self.store.r#do()"), "{rust}");
    assert!(rust.contains("pub kept: Logger,"), "{rust}");
    assert!(!rust.contains("Logger: fake"), "{rust}");
    compiles(&format!(
        "mod fake {{ pub trait Store {{ fn r#do(&self); }} pub trait Metrics {{}} }}\n{}",
        rust.replace("#![allow", "#[allow")
    ));
}

/// What an `accept` listens through is said to be left out, whatever it
/// is written as.
#[test]
fn an_accept_through_a_literal_is_said_like_any_other() {
    use sysml_model::{ElementKind, Value};
    let mut ws = sysml_semantics::Workspace::new();
    let file = ws.add_file(
        "system.sysml",
        "package S {\n\
         \titem def Ev;\n\
         \tstate def M {\n\
         \t\tentry; then a; state a; state b;\n\
         \t\ttransition t1 first a accept e : Ev then b;\n\
         \t}\n\
         }\n",
    );
    ws.resolve_all();
    let roots = ws.file_roots(file).to_vec();
    // the notation's own reader keeps nothing of `via 5`; a model read
    // from elsewhere may hold it
    let mut model = ws.model().clone();
    let accept = model
        .ids()
        .find(|&it| model.kind(it) == ElementKind::AcceptActionUsage)
        .unwrap();
    let parameters = model.owned(accept).iter().copied();
    let through = parameters
        .filter(|&it| model.direction(it).is_some())
        .nth(1)
        .unwrap();
    let says = model.create(ElementKind::FeatureValue);
    let five = model.create(ElementKind::LiteralInteger);
    model.set(five, "value", Value::Int(5));
    model.set(says, "value", Value::Ref(five));
    model.add_owned(through, says);
    model.add_owned(says, five);
    let rust = sysml_rust::generate(&model, &roots).unwrap().rust;
    assert!(
        rust.contains("what `t1` accepts through -- the event says nothing of where it came from"),
        "{rust}"
    );
}

/// A model that binds its numbers to `u16` works in `u16`.
#[test]
fn a_formula_over_one_bound_type_is_worked_out_in_it() {
    let rust = generate(
        "package S {\n\
         \tprivate import Api::*;\n\
         \tprivate import ScalarValues::*;\n\
         \tattribute def U :> Integer { @code { :>> writtenIn = \"rust\"; :>> path = \"u16\"; :>> capabilities = \"Debug, Clone, PartialEq\"; } }\n\
         \tattribute def F :> Real { @code { :>> writtenIn = \"rust\"; :>> path = \"f32\"; :>> capabilities = \"Debug, Clone, PartialEq\"; } }\n\
         \tattribute def I :> Integer { @code { :>> writtenIn = \"rust\"; :>> path = \"isize\"; } }\n\
         \tattribute def N :> Integer { @code { :>> writtenIn = \"rust\"; :>> path = \"usize\"; } }\n\
         \tcalc def Since { in a : U; in b : U; a - b }\n\
         \tcalc def Until { in a : U; in b : U; return : U = Since(a, b) + a; }\n\
         \tcalc def Half { in a : F; in b : F; (a + b) / 2 }\n\
         \tcalc def Apart { in a : U; in b : U; a / b }\n\
         \tcalc def Mixed { in a : U; in b : F; in c : Integer; return : Real = a + b + c; }\n\
         \tcalc def Sized { in a : I; in b : N; return : Integer = a + b; }\n\
         \tcalc def Less { in a : F; in b : Real; return : F = a + b; }\n\
         \tcalc def Narrow { in a : U; in b : Integer; return : U = a + b; }\n\
         \tconstraint def More { in a : U; in b : U; a > b }\n\
         }\n",
    )
    .unwrap();
    for signature in [
        "pub fn since(a: u16, b: u16) -> u16 {\n    a - b\n}",
        "pub fn until(a: u16, b: u16) -> u16 {\n    since(a, b) + a\n}",
        "pub fn half(a: f32, b: f32) -> f32 {\n    (a + b) / 2.0\n}",
        "pub fn apart(a: u16, b: u16) -> f64 {",
        // a whole number worked out may be past what a `u16` holds
        "pub fn narrow(a: u16, b: i64) -> u16 {\n    todo!(",
        "pub fn more(a: u16, b: u16) -> bool {",
    ] {
        assert!(rust.contains(signature), "{signature}\n{rust}");
    }
    assert_eq!(rust.matches("todo!(").count(), 1, "{rust}");
    compiles(&rust);
}

/// A name with a line break in it ends no comment half way, and a
/// definition called `std` takes no path the generated code writes.
#[test]
fn a_name_over_two_lines_and_one_called_std_still_compile() {
    let rust = generate(
        "package S {\n\
         \tprivate import ScalarValues::*;\n\
         \tenum def Color { enum 'dark\\nred'; }\n\
         \tpart def std { attribute a : Real [3]; }\n\
         \tpart def 'spin\\nup' {\n\
         \t\tattribute 'a\\nb' : Real = 3.0;\n\
         \t\tattribute 'c\\nd' : Real = 'a\\nb' ** 2;\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    assert!(rust.contains("/// SysML: `enum dark red`"), "{rust}");
    assert!(rust.contains("pub struct std_ {"), "{rust}");
    compiles(&rust);
}

/// `accept S via 5` listens through a value that is no name.
#[test]
fn what_an_accept_listens_through_is_said_though_it_has_no_name() {
    let rust = generate(
        "package S { item def Go; state def W { entry; then a; state a; state b; \
         transition first a accept Go via 5 then b; } }",
    )
    .unwrap();
    assert!(rust.contains("accepts through"), "{rust}");
}
