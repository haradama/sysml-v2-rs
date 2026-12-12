//! Rust from a resolved SysML model.
//!
//! Two kinds of thing come out of one pass over the model:
//!
//! **Data and structure.** A `part def`, `item def`, `attribute def` or
//! `port def` becomes a struct: attributes and composed parts become
//! fields (multiplicities as containers -- `[*]` a `Vec`, `[0..1]` an
//! `Option`, `[n]` an array), inherited features are flattened in with
//! redefinitions shadowing what they redefine, and a composition cycle is
//! broken with a `Box` at the edge that closes it. Declared values become
//! a `Default` implementation where every field has one. An `enum def` --
//! and a variation with `variant` members -- becomes an enum. An
//! `abstract` definition contributes its features to its subtypes but gets
//! no struct of its own.
//!
//! **Calculations.** A `calc def` becomes a function over its `in`
//! parameters and a `calc` usage of a struct a method over its fields.
//! Result expressions in the simple subset translate as written (numeric
//! literals keep their spelling, so mixed-type arithmetic surfaces as a
//! Rust type error, not a coercion); anything richer keeps its SysML text
//! behind a `todo!`. An `abstract calc def` declares no formula, so it
//! becomes a trait with one method and no default body: what the model
//! leaves open the compiler asks for.
//!
//! **Behaviour against existing APIs.** A port typed by a `port def`
//! carrying a `@code { ... }` binding becomes a generic parameter bound to
//! the real Rust trait, and each `perform`ed bound action a method
//! delegating through that port with the API's own signature: `async`,
//! `Result` and the receiver the binding states. A `state def` becomes a
//! state machine: an enum of states, an enum of the events its transitions
//! accept, a hooks trait carrying guards, effects and entry/exit
//! notifications, and a `step` function over the transition table.
//!
//! What has no generated shape is written into the output as a comment
//! rather than dropped. The output is deterministic and intended to be
//! committed next to the model; regenerating and diffing is the drift
//! check.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use sysml_model::{ElementId, ElementKind, Model, Role, Value};

use crate::binding;

/// What every generated struct and enum derives, where its fields let
/// it. `Default` joins them when the model gave every field a value.
const DERIVED: [&str; 3] = ["Debug", "Clone", "PartialEq"];
use crate::expr::{self, translate_as, translate_to, Numbers};

/// The Rust a model implies, and what the model left for a person to
/// write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Generated {
    /// The Rust the model implies, as one module.
    pub rust: String,
    /// Every place the generator stopped short, in the order it met
    /// them. The output says each of these in a comment too -- that is
    /// for whoever reads the file; this is for whoever has to fill the
    /// gap, and a work list is a poor thing to have to find by reading.
    pub open: Vec<Open>,
}

/// One thing the generator did not write, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    /// What kind of gap it is.
    pub kind: OpenKind,
    /// What in the model it is about, by the name the model gives it.
    pub sysml: String,
    /// What has to be written in Rust, where there is a name for it: the
    /// trait whose method is yours to implement.
    pub rust: Option<String>,
    /// Why the generator stopped short, in words a person can act on.
    pub why: String,
}

/// What kind of gap it is -- which decides who fills it and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenKind {
    /// A definition the model left abstract became a trait with no
    /// default body: the compiler will ask for it.
    Trait,
    /// An expression outside the translated subset kept the model's own
    /// words behind a `todo!`.
    Todo,
    /// A state machine's guards, effects and entry/exit notifications.
    Hooks,
    /// Something with no generated shape at all, said in a comment.
    Skipped,
}

impl OpenKind {
    /// The word for it, for an answer written as JSON.
    pub fn name(self) -> &'static str {
        match self {
            OpenKind::Trait => "trait",
            OpenKind::Todo => "todo",
            OpenKind::Hooks => "hooks",
            OpenKind::Skipped => "skipped",
        }
    }
}

/// What stops code generation outright (a model this generator cannot
/// write faithfully); everything smaller is a comment in the output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RustgenError {
    /// A performed action's binding names no port of the part.
    NoPortForAction {
        /// The part the port is declared on.
        part: String,
        /// The action performed over it.
        action: String,
        /// The Rust path the `@code` metadata binds it to.
        path: String,
    },
}

impl std::fmt::Display for RustgenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RustgenError::NoPortForAction { part, action, path } => write!(
                f,
                "`{part}` performs `{action}` bound to `{path}`, but no port of the part \
                 provides that API"
            ),
        }
    }
}

impl std::error::Error for RustgenError {}

/// Rust source for the definitions under `roots`.
pub fn generate(model: &Model, roots: &[ElementId]) -> Result<Generated, RustgenError> {
    // A name may be written over lines -- `'spin\nup'` has one in it -- and
    // the comments that say what a thing is called in SysML would end
    // half way through it. What is generated is generated of a copy
    // where none does.
    let broken: Vec<(ElementId, &str, String)> = model
        .ids()
        .flat_map(|id| ["declaredName", "declaredShortName"].map(|prop| (id, prop)))
        .filter_map(|(id, prop)| {
            let name = model.maybe(id, prop)?.as_str()?;
            name.contains(['\n', '\r'])
                .then(|| (id, prop, on_one_line(name)))
        })
        .collect();
    if !broken.is_empty() {
        let mut model = model.clone();
        for (id, prop, name) in broken {
            model.set(id, prop, Value::String(name));
        }
        return generate(&model, roots);
    }
    let mut out = String::new();
    writeln!(
        out,
        "// generated by `sysml rustgen` -- DO NOT EDIT\n//\n\
         // Definitions of the model become structs and enums; ports bound to\n\
         // existing Rust APIs become generic parameters, `perform`ed actions\n\
         // methods, and state definitions state machines. What the model\n\
         // leaves abstract becomes a trait for you to implement -- alongside\n\
         // this file, not in it.\n\
         //\n\
         // An expression is spelled the way the model spells it, and a\n\
         // signature carries the parameters the model declares, so the lints\n\
         // that ask for a different spelling have nothing to say about a file\n\
         // nobody edits. What the model declares is written whether or not\n\
         // the caller reaches for it, which is the other thing a lint would\n\
         // otherwise ask about.\n\
         // On one line because that is where `rustfmt` puts it, and a\n\
         // generated file a reader never edits is still a file they run\n\
         // `cargo fmt` over: written the other way, the first thing this\n\
         // generator emits is the first thing that comes back as a diff.\n\
         #![allow(dead_code, clippy::manual_range_contains, clippy::too_many_arguments)]"
    )
    .expect("writing to a String cannot fail");

    let generator = Generator::collect(model, roots);
    for &def in &generator.order {
        generator.definition(def, &mut out)?;
    }
    for (def, why) in &generator.skipped {
        let name = model.name(*def).expect("collected named");
        generator.open(OpenKind::Skipped, name, None, why);
        writeln!(out, "\n// not generated: `{}` -- {why}", on_one_line(name))
            .expect("writing to a String cannot fail");
    }
    for &root in roots {
        for usage in model.descendants(root) {
            let Some(why) = outside_any_definition(model, usage) else {
                continue;
            };
            let name = model.effective_name(usage).unwrap_or("(unnamed)");
            generator.open(OpenKind::Skipped, name, None, &why);
            writeln!(out, "\n// not generated: `{}` -- {why}", on_one_line(name))
                .expect("writing to a String cannot fail");
        }
    }
    generator.requirements(roots, &mut out);
    Ok(Generated {
        rust: out,
        open: generator.open.into_inner(),
    })
}

/// Why a usage is not generated, where it is one a package declares and
/// not a definition: what is written is types and functions, and it is
/// neither. Not the requirements, and not what satisfies or verifies one,
/// which are what the tests are written from.
fn outside_any_definition(model: &Model, usage: ElementId) -> Option<String> {
    let kind = model.kind(usage);
    let loose = model
        .owner(usage)
        .is_none_or(|it| matches!(model.kind(it), ElementKind::Namespace) || packages(model, it));
    let written = matches!(
        kind,
        ElementKind::RequirementUsage
            | ElementKind::SatisfyRequirementUsage
            | ElementKind::VerificationCaseUsage
            | ElementKind::MetadataUsage
    );
    (loose && kind.is_a(ElementKind::Usage) && !written && !model.flag(usage, "isImplied"))
        .then(|| format!("{} outside any definition has no Rust shape", kind.name()))
}

/// Whether an element is a package.
fn packages(model: &Model, element: ElementId) -> bool {
    model.kind(element).is_a(ElementKind::Package)
}

/// How one definition will be generated.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Struct,
    Enum,
    Variation,
    StateMachine,
    /// A `calc def` -- or a `constraint def`, which is one returning a
    /// boolean: a function over its `in` parameters.
    Calculation,
    /// An `action def`: a trait, since a behaviour is not something this
    /// generator can write.
    Action,
    /// Abstract: features flatten into subtypes, no item of its own.
    Flattened,
    /// A model's own scalar quantity -- `attribute def Payload :>
    /// MassValue;` -- which is the `f64` any quantity is, under its own
    /// name; or its own specialization of a primitive, which is that
    /// primitive under its own name. Written as a struct, it was the library's machinery for a
    /// quantity value flattened into fields, beside a default that was
    /// the number.
    Quantity,
}

struct Generator<'a> {
    model: &'a Model,
    order: Vec<ElementId>,
    /// Definitions this generator has no shape for, in declaration
    /// order, and why, so that the output says so instead of passing
    /// over them.
    skipped: Vec<(ElementId, String)>,
    shapes: HashMap<ElementId, Shape>,
    /// Generated types that can answer `Default::default()`.
    defaultable: HashSet<ElementId>,
    /// Structs whose fields all support `Debug`/`Clone`/`PartialEq`.
    derivable: HashSet<ElementId>,
    /// Composition edges broken with a `Box` to keep structs finite.
    boxed: HashSet<(ElementId, ElementId)>,
    /// References to what leads back to them, which are no field.
    circling: HashSet<ElementId>,
    /// Which definitions specialize their way into a circle, as far as it
    /// has been asked: a chain of `n` of them asks it of each of them, for
    /// each of them.
    circular: RefCell<HashMap<ElementId, bool>>,
    /// Per struct: its generic parameters and what each composed field
    /// passes along, so parts with API ports compose.
    plans: HashMap<ElementId, Plan>,
    /// Every generated type's fields, worked out once they stop
    /// changing. Empty until then.
    fields: HashMap<ElementId, Option<Vec<Field>>>,
    /// What the generator stopped short of writing. A cell because the
    /// pass writes through `&self`: the alternative is to thread a
    /// second `&mut` beside the output through every one of these
    /// methods, which says nothing the name of this field does not.
    open: RefCell<Vec<Open>>,
    /// What each calculation that is called comes to, as far as it has
    /// been asked -- and nothing for one being found out, which is what
    /// one that calls itself asks of itself.
    comes_to: RefCell<HashMap<ElementId, Option<String>>>,
}

impl Generator<'_> {
    /// Remember a gap the output is about to say in a comment. The two
    /// are written together at every site so that neither can be added
    /// without the other.
    fn open(
        &self,
        kind: OpenKind,
        sysml: impl Into<String>,
        rust: Option<String>,
        why: impl Into<String>,
    ) {
        self.open.borrow_mut().push(Open {
            kind,
            sysml: sysml.into(),
            rust,
            why: why.into(),
        });
    }

    /// The body a calculation's formula becomes, and whether the model's own
    /// words had to be left inside a `todo!` because they are past the
    /// translated subset.
    ///
    /// A calculation is written twice -- as a free function and as a method on
    /// the type that owns one -- and this is the part that does not differ.
    /// What the model did not say is recorded as an opening at the same
    /// moment, so the list of what a person still has to write cannot fall out
    /// of step with the `todo!`s.
    fn formula_body(
        &self,
        clause: &Option<ValueClause>,
        translated: Option<expr::Translated>,
        sysml: impl Into<String>,
        rust: String,
    ) -> (String, bool) {
        let (body, unfit) = match (clause, translated) {
            (_, Some(translated)) => (translated.rust, false),
            (Some(ValueClause::Literal(rust)), None) => (rust.clone(), false),
            // the model's own words, and `{` in them is the model's, not
            // a placeholder for `todo!` to fill
            (Some(ValueClause::Text(text)), None) => (format!("todo!(\"{{}}\", {text:?})"), true),
            (None, None) => ("todo!()".to_string(), false),
        };
        if body.starts_with("todo!") {
            self.open(
                OpenKind::Todo,
                sysml,
                Some(rust),
                match clause {
                    Some(ValueClause::Text(text)) => {
                        format!("the formula is beyond the translated subset: `{text}`")
                    }
                    _ => "the model states no formula".to_string(),
                },
            );
        }
        (body, unfit)
    }
}

mod behavior;
mod claims;
mod parameters;
mod plan;
mod ports;
mod shape;

/// The generic signature of one struct and how its fields use it.
#[derive(Default)]
struct Plan {
    /// Parameters in declaration order: `(name, trait bound)`.
    params: Vec<(String, String)>,
    /// The parameter names each composed usage instantiates its type with.
    arguments: HashMap<ElementId, Vec<String>>,
    /// Fields dropped because a composition cycle would need endless
    /// parameters, by name and note.
    dropped: HashMap<ElementId, String>,
}

impl<'a> Generator<'a> {}

/// What the model claims about its requirements: which features
/// satisfy each, and which verification cases answer for it, each with
/// the Rust path its binding names where it names one.
#[derive(Default)]
struct Claims {
    satisfiers: HashMap<ElementId, Vec<String>>,
    verifications: HashMap<ElementId, Vec<(String, Option<String>)>>,
}

/// A port of a part, once its type turned out to be a bound API trait.
struct Port {
    name: String,
    type_name: String,
    parameter: String,
    trait_path: String,
}

/// One data field of a generated struct.
#[derive(Clone)]
struct Field {
    name: String,
    /// The name Rust knows it by, which is `ident(name)` unless another
    /// field of the same struct got there first.
    spelled: String,
    usage: ElementId,
    ty: FieldType,
    container: Container,
    /// The element type sits behind a `Box`, breaking a composition cycle.
    boxed: bool,
    /// The declared `= value`, already rendered as Rust.
    default: Option<String>,
}

/// What a definition's members flatten into.
#[derive(Default)]
struct Flattened {
    fields: Vec<Field>,
    /// The names two generals of it both hand down, neither of them
    /// redefining the other's.
    clashes: Vec<String>,
    /// The references among its members that are no field, since what they
    /// refer to leads back to them.
    circling: Vec<(String, ElementId)>,
}

/// The names taken in one Rust namespace. What SysML keeps apart Rust
/// may not -- `fuelTank`, `fuel_tank` and `'fuel tank'` are three names
/// in a model and one in Rust -- so the second one to want a spelling
/// is numbered rather than written twice over.
#[derive(Default)]
struct Namespace(HashSet<String>);

impl Namespace {
    fn take(&mut self, wanted: String) -> String {
        let mut spelled = wanted.clone();
        let mut at = 1;
        while !self.0.insert(spelled.clone()) {
            at += 1;
            spelled = format!("{wanted}_{at}");
        }
        spelled
    }
}

#[derive(Clone, PartialEq)]
enum FieldType {
    Scalar(&'static str),
    Generated(ElementId),
    External(String),
}

/// What a multiplicity wraps the element type in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Container {
    One,
    Optional,
    Many,
    Array(i64),
}

/// The `= value` clause of a usage: a literal already rendered as Rust,
/// or the SysML text of an expression, still to translate.
enum ValueClause {
    Literal(String),
    Text(String),
}

/// One transition, ready to be written into the table.
struct Transition {
    usage: ElementId,
    /// Whether the model named it; an unnamed one is called after its
    /// two ends.
    named: bool,
    name: String,
    source: String,
    target: String,
    event: String,
    /// The accepted payload: its parameter name and Rust type.
    payload: Option<(String, String)>,
    /// The parameter itself.
    accepts: Option<ElementId>,
    /// The guard's SysML text, for the hook's documentation.
    guard: Option<String>,
    effect: bool,
}

impl Transition {
    /// How the transition is referred to in what is written about it.
    fn shown(&self) -> String {
        if self.named {
            format!("`{}`", self.name)
        } else {
            format!(
                "the transition `first {} then {}`",
                self.source, self.target
            )
        }
    }
}

/// A compiled action body: the traits its parts demand of whoever
/// implements it, and the statements that perform them in order.
struct Body {
    supertraits: Vec<String>,
    lines: Vec<String>,
}

/// The state a machine starts in. Written `entry; then dark;` -- an
/// entry action with a succession out of it -- or `first start then
/// dark;`, out of the `start` every action has, or as a transition out of
/// either, so it is neither the first state declared nor anything a state
/// says of itself.
pub(crate) fn initial_state(model: &Model, owned: &[ElementId]) -> Option<ElementId> {
    let mut owned = owned.iter();
    owned.find_map(|&other| entered_by(model, other))
}

/// The state a succession or a transition says its machine starts in. A
/// transition that waits for something, or may not be taken, says no
/// such thing.
pub(crate) fn entered_by(model: &Model, member: ElementId) -> Option<ElementId> {
    let says =
        |it: &str| matches!(model.get(member, it), Some(Value::RefList(list)) if !list.is_empty());
    let relates = match model.kind(member) {
        ElementKind::TransitionUsage => {
            let conditions = ["triggerAction", "guardExpression", "effectAction"];
            if conditions.iter().any(|it| says(it)) {
                return None;
            }
            let mut owned = model.owned(member).iter().copied();
            owned.find(|&it| model.kind(it).is_a(ElementKind::SuccessionAsUsage))?
        }
        kind if kind.is_a(ElementKind::SuccessionAsUsage) => member,
        _ => return None,
    };
    let ends: Vec<ElementId> = model
        .owned(relates)
        .iter()
        .filter(|&&end| crate::connector_end(model, end))
        .filter_map(|&end| sysml_model::end_reaches(model, end).last().copied())
        .collect();
    let (from, to) = (*ends.first()?, *ends.get(1)?);
    starts(model, from).then_some(to)
}

/// Whether what leaves `from` says where a machine starts: its `entry`, or
/// the `start` the library gives a state and every action --
/// `States::StateAction::start`, `Actions::Action::start`.
pub(crate) fn starts(model: &Model, from: ElementId) -> bool {
    model.member_role(from) == Some(Role::Entry) || of_every_action(model, from, "start")
}

/// Whether `feature` is the one called `name` the library gives a state and
/// every action: the `start` it begins with, the `done` it ends at.
pub(crate) fn of_every_action(model: &Model, feature: ElementId, name: &str) -> bool {
    let declared_by = || {
        let declared_in = model.owner(feature)?;
        Some((
            model.name(model.owner(declared_in)?)?,
            model.name(declared_in)?,
        ))
    };
    model.name(feature) == Some(name)
        && matches!(
            declared_by(),
            Some(("States", "StateAction") | ("Actions", "Action"))
        )
}

/// The subactions in an order the successions allow, or nothing where
/// they lead in a circle.
fn ordered(
    steps: &[ElementId],
    after: &HashMap<ElementId, Vec<ElementId>>,
) -> Option<Vec<ElementId>> {
    let mut order: Vec<ElementId> = Vec::new();
    let mut left: Vec<ElementId> = steps.to_vec();
    while !left.is_empty() {
        // whatever nothing left is waiting on can go next
        let next = left.iter().position(|&step| {
            !left
                .iter()
                .any(|&other| after.get(&other).is_some_and(|nexts| nexts.contains(&step)))
        })?;
        order.push(left.remove(next));
    }
    Some(order)
}

/// Which numeric types a calculation's parameters disagree over, if they
/// do. Rust combines none of them without a cast, so the formula says
/// more than the model's does, and this is why.
fn mixed_numerics(params: &[(String, String)]) -> Option<String> {
    let numeric: Vec<&(String, String)> = params
        .iter()
        .filter(|(_, ty)| matches!(ty.as_str(), "f64" | "i64" | "u64"))
        .collect();
    let mut kinds: Vec<&str> = numeric.iter().map(|(_, ty)| ty.as_str()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    if kinds.len() < 2 {
        return None;
    }
    let named: Vec<String> = numeric
        .iter()
        .map(|(name, ty)| format!("`{name}` is {ty}"))
        .collect();
    Some(format!(
        "Mixed numeric parameters ({}). Rust combines none of these without a cast, \
         so a formula over more than one of them casts the narrower to the wider.",
        named.join(", ")
    ))
}

/// The return clause of a signature -- nothing at all where there is
/// nothing to return, since `-> ()` is noise, and noise clippy objects to.
fn returns_clause(returns: &str) -> String {
    if returns == "()" {
        String::new()
    } else {
        format!(" -> {returns}")
    }
}

/// Whether a Rust type is `Copy`, so that reading a value of it twice
/// costs nothing. What is not gets a `.clone()` wherever it is read
/// more than once. Three places asked this and had to agree.
fn copyable(ty: &str) -> bool {
    matches!(
        ty,
        "f64"
            | "f32"
            | "i64"
            | "i32"
            | "i16"
            | "i8"
            | "isize"
            | "u64"
            | "u32"
            | "u16"
            | "u8"
            | "usize"
            | "bool"
            | "char"
    )
}

/// A type under the container its multiplicity asks for.
fn contained(base: String, container: Container) -> String {
    match container {
        Container::One => base,
        Container::Optional => format!("Option<{base}>"),
        Container::Many => format!("Vec<{base}>"),
        Container::Array(n) => format!("[{base}; {n}]"),
    }
}

/// The least number of values a usage's multiplicity admits, where it is
/// a number: `[*]` is `0`, `[2..*]` is `2`, `[n..*]` is no number. A usage
/// with no declared multiplicity has none to say.
fn lower_bound(model: &Model, usage: ElementId) -> Option<i64> {
    use sysml_model::Bound;
    let declared = stated_multiplicity(model, usage)?;
    match declared.bound.or(declared.lower) {
        Some(Bound::Exactly(n)) if n >= 0 => Some(n),
        // `[*]` alone is `0..*`
        Some(Bound::Many) if declared.bound.is_some() => Some(0),
        _ => None,
    }
}

/// The multiplicity a usage has: the one it declares, or else the one of
/// what it subsets or redefines. SysML 7.6.3: "If a multiplicity is not
/// declared for a usage, then the usage inherits the multiplicity
/// constraints of any other usages it subsets or redefines. If no tighter
/// constraint is inherited, the effective default is the most general
/// multiplicity [0..*]. However, a tighter default of [1..1] is implicitly
/// declared for the usage if" it is an attribute, item or port usage owned
/// by a definition or usage, and "does not have any explicit owned
/// subsettings or owned redefinitions".
///
/// So `attribute mass :>> ISQ::mass;` and `in m :> ISQ::mass;` are as
/// many as `ISQ::mass`, which is `[*]`; nothing here answers `[1..1]`
/// for them. An end has its own, `[1..1]` whether or not it says so.
/// `None` is the default of one, for a usage that names nothing above it.
pub(crate) fn stated_multiplicity(
    model: &Model,
    usage: ElementId,
) -> Option<sysml_model::Multiplicity> {
    let own = sysml_model::declared_multiplicity(model, usage);
    if own.is_some() || model.flag(usage, "isEnd") {
        return own;
    }
    let said = |feature: ElementId| -> Vec<ElementId> {
        let owned = model.owned(feature).iter().copied();
        owned
            .filter(|&rel| !model.flag(rel, "isImplied"))
            .filter_map(|rel| match model.kind(rel) {
                ElementKind::Redefinition => model.redefined_feature(rel),
                ElementKind::Subsetting | ElementKind::ReferenceSubsetting => model
                    .maybe(rel, "subsettedFeature")
                    .or_else(|| model.maybe(rel, "referencedFeature"))
                    .and_then(Value::as_id),
                _ => None,
            })
            .collect()
    };
    // what a feature has: its own, or else -- where it names nothing
    // above it -- the default of one (`None`), or else what the first of
    // those above it has, nearest first; a cycle inherits nothing
    fn effective(
        model: &Model,
        feature: ElementId,
        said: &dyn Fn(ElementId) -> Vec<ElementId>,
        seen: &mut HashSet<ElementId>,
    ) -> Option<Option<sysml_model::Multiplicity>> {
        if !seen.insert(feature) {
            return None;
        }
        if let Some(own) = sysml_model::declared_multiplicity(model, feature) {
            return Some(Some(own));
        }
        let above = said(feature);
        if above.is_empty() {
            return Some(None);
        }
        above
            .into_iter()
            .find_map(|it| effective(model, it, said, seen))
    }
    let above = said(usage);
    if above.is_empty() {
        return None;
    }
    let mut seen = HashSet::from([usage]);
    let inherited = above
        .into_iter()
        .find_map(|it| effective(model, it, &said, &mut seen));
    match inherited {
        Some(found) => found,
        // what inherits no tighter constraint has the most general
        None => Some(sysml_model::Multiplicity {
            bound: None,
            lower: Some(sysml_model::Bound::Exactly(0)),
            upper: Some(sysml_model::Bound::Many),
        }),
    }
}

/// The multiplicity of a usage, as the container it implies.
fn multiplicity(model: &Model, usage: ElementId) -> Container {
    use sysml_model::Bound;
    let Some(declared) = stated_multiplicity(model, usage) else {
        return Container::One;
    };
    // Read as the two numbers the plan reads, so that what is written
    // two ways is one container: `[1]` and `[1..1]` are both one of the
    // thing, `[3]` and `[3..3]` both three. Matched on how the bound was
    // spelled, `[1]` became `[T; 1]` and `[3..3]` a `Vec`.
    let number = |end: Option<Bound>| match end {
        Some(Bound::Exactly(n)) if n >= 0 => Some(n),
        _ => None,
    };
    let (lower, upper) = match declared.bound {
        Some(bound) => (number(Some(bound)), number(Some(bound))),
        None => (number(declared.lower), number(declared.upper)),
    };
    match (lower, upper) {
        // the multiplicity everything has by default, said out loud
        (Some(1), Some(1)) => Container::One,
        (Some(0), Some(1)) => Container::Optional,
        // `[0]` is a multiplicity of nothing, which Rust spells as an
        // array of nothing; a `Vec` would claim it can hold more
        (Some(lower), Some(upper)) if lower == upper => Container::Array(lower),
        _ => Container::Many,
    }
}

/// The `= value` a usage declared, as far as Rust can start from it: a
/// literal as itself, a closed simple expression (`2.0 * 3.0`) as
/// written, a name as whatever the feature it refers to starts from --
/// any other expression over other features has no place in
/// `Default::default()`.
fn default_of(model: &Model, usage: ElementId) -> Option<String> {
    default_within(model, usage, &|path| path.last().copied())
}

/// [`default_of`], for a usage standing where other features may have been
/// redefined: `within` says which feature a path of them -- `eng.power` --
/// leads to there.
fn default_within(
    model: &Model,
    usage: ElementId,
    within: &dyn Fn(&[ElementId]) -> Option<ElementId>,
) -> Option<String> {
    // A number, a truth value or a text is a value of a scalar, and a
    // field the generator gives a type of its own -- a struct, an
    // enumeration -- holds none of them: `attribute x : String = "a";`
    // where the package declares a `part def 'String'` of its own.
    let scalar = held_type(model, usage).is_none_or(|ty| scalar_type(model, ty).is_some());
    let valued = valued(model, usage)?;
    match value_clause_as(model, valued, usage)? {
        ValueClause::Literal(_) if !scalar => None,
        ValueClause::Literal(rust) => Some(rust),
        ValueClause::Text(text) => match translate_as(
            &text,
            numbers_for(model, usage),
            &crate::quantity::units_under(model, valued),
            &|_| None,
            &|_| None,
        ) {
            // A `Natural` is a `u64`, and `3 - 5` is a constant Rust
            // refuses to compile rather than wrap: what a difference
            // comes to is left to whoever knows what the model meant
            Some(translated)
                if translated.rust.contains('-')
                    && held_type(model, usage).and_then(|ty| scalar_type(model, ty))
                        == Some("u64") =>
            {
                None
            }
            Some(translated) => Some(translated.rust),
            // A value that is only a name refers to a feature, and name
            // resolution wrote down which one, so the value to start
            // from is that feature's own -- written for this field, not
            // for that one. One step: what the feature it names starts
            // from has to be a value in itself, or there is nothing here
            // to write.
            None => {
                let referent = within(&referents_of(model, valued)?)?;
                if let Some(variant) = enum_variant(model, referent, usage) {
                    return Some(variant);
                }
                match value_clause_as(model, self::valued(model, referent)?, usage)? {
                    ValueClause::Literal(rust) => Some(rust),
                    ValueClause::Text(_) => None,
                }
            }
        },
    }
}

/// The numbers a requirement states about itself, in the order it states
/// them -- the bounds of `attribute lowerBound : Millis = 100;` and its
/// like.
///
/// A verification is handed these rather than repeating them, so the
/// requirement stays the only place they are written: changing one changes
/// the call, and a verification that no longer fits stops compiling.
fn declared_values(model: &Model, requirement: ElementId) -> Vec<String> {
    model
        .owned(requirement)
        .iter()
        .filter(|&&child| model.kind(child) == ElementKind::AttributeUsage)
        .filter_map(|&child| default_of(model, child))
        .collect()
}

/// `Level::low` as the variant it is, where `usage` holds a value of the
/// enumeration `value` is one of: what the value is worth -- `low =
/// 0.25` -- is no `Level`, and a field that started from it did not
/// compile.
///
/// Spelled as the enumeration spells its variants, in the same order.
fn enum_variant(model: &Model, value: ElementId, usage: ElementId) -> Option<String> {
    if model.kind(value) != ElementKind::EnumerationUsage {
        return None;
    }
    let def = model.owner(value)?;
    if model.kind(def) != ElementKind::EnumerationDefinition || held_type(model, usage) != Some(def)
    {
        return None;
    }
    let mut spelling = Namespace::default();
    let variant = model
        .owned(def)
        .iter()
        .filter(|&&child| model.kind(child) == ElementKind::EnumerationUsage)
        .filter_map(|&child| Some((child, model.name(child)?)))
        .map(|(child, name)| (child, spelling.take(type_ident(&camel(name)))))
        .find(|(child, _)| *child == value)?
        .1;
    Some(format!("{}::{variant}", type_ident(model.name(def)?)))
}

/// The features a usage's value goes through, where the whole value is a
/// name -- `attribute pin : PinNumber = ledPinNumber;` -- or a chain of
/// them: `= eng.power` is `[eng, power]`.
fn referents_of(model: &Model, usage: ElementId) -> Option<Vec<ElementId>> {
    let membership = model
        .owned(usage)
        .iter()
        .copied()
        .find(|&child| model.kind(child) == ElementKind::FeatureValue)?;
    let expression = model.maybe(membership, "value")?.as_id()?;
    path_of(model, expression)
}

/// The features a reference -- `b` -- or a chain of them -- `a.b` -- goes
/// through, the one it comes to last.
fn path_of(model: &Model, expression: ElementId) -> Option<Vec<ElementId>> {
    let referent = sysml_model::referent_of(model, expression)?;
    if model.kind(expression) != ElementKind::FeatureChainExpression {
        return Some(vec![referent]);
    }
    let owned = model.owned(expression);
    // a chain's first operand is what leads to the rest of it
    let operand = owned.iter().find_map(|&operand| {
        model
            .owned(operand)
            .iter()
            .find(|&&value| model.kind(value) == ElementKind::FeatureValue)
            .and_then(|&value| model.maybe(value, "value")?.as_id())
    })?;
    let mut path = path_of(model, operand)?;
    match owned
        .iter()
        .map(|&member| model.chaining_feature(member))
        .find(|chain| !chain.is_empty())
    {
        Some(chain) => path.extend(chain),
        None => path.push(referent),
    }
    Some(path)
}

/// Whether `low` is `high`, or redefines it, directly or through what it
/// redefines.
pub(crate) fn redefines(model: &Model, low: ElementId, high: ElementId) -> bool {
    lineage_of(model, low).contains(&high)
}

/// A feature and all it redefines, nearest first.
pub(crate) fn lineage_of(model: &Model, feature: ElementId) -> Vec<ElementId> {
    let mut found = vec![feature];
    let mut at = 0;
    while at < found.len() {
        let owned = model.owned(found[at]).iter();
        let redefined = owned
            .filter(|&&child| model.kind(child) == ElementKind::Redefinition)
            .filter_map(|&child| model.redefined_feature(child));
        for feature in redefined {
            if !found.contains(&feature) {
                found.push(feature);
            }
        }
        at += 1;
    }
    found
}

/// The feature whose `= value` a usage starts from: itself, where it
/// writes one, or what it redefines -- `attribute :>> x;` says nothing of
/// what `x` is, which is therefore what it was. KerML: "If the Feature does
/// not have an owned FeatureValue, but the set of effective default values
/// of the Features it redefines has a single unique member, then this is
/// the effective default value of the original Feature."
fn valued(model: &Model, usage: ElementId) -> Option<ElementId> {
    let says = |feature: ElementId| sysml_model::declared_value(model, feature).is_some();
    let mut answer = None;
    let mut seen = HashSet::new();
    let mut waiting = vec![usage];
    while let Some(at) = waiting.pop() {
        if !seen.insert(at) {
            continue;
        }
        if says(at) {
            // two answers are none
            if answer.replace(at).is_some() {
                return None;
            }
            continue;
        }
        waiting.extend(
            model
                .owned(at)
                .iter()
                .filter(|&&child| model.kind(child) == ElementKind::Redefinition)
                .filter_map(|&child| model.redefined_feature(child)),
        );
    }
    answer
}

/// The trailing result expression of a calculation body, where one was
/// written, still to translate.
fn result_clause(model: &Model, element: ElementId) -> Option<ValueClause> {
    sysml_model::result_expression_text(model, element).map(ValueClause::Text)
}

/// The Rust scalar a SysML type stands for, where it stands for one.
/// Fields and parameters both ask this, so that one model type cannot
/// be a `f64` in a struct and something else in a signature.
fn scalar_of(primitive: &'static str) -> Option<&'static str> {
    Some(match primitive {
        "Real" => "f64",
        "Integer" => "i64",
        // `Positive` is a `Natural` the model has ruled zero out of;
        // Rust has no such integer that is also `Default`
        "Natural" | "Positive" => "u64",
        "Boolean" => "bool",
        _ => "String",
    })
}

/// The type a feature holds values of: its own typing, or -- where it
/// writes none -- that of what it redefines or subsets, as far up as it
/// takes. `attribute mass :> ISQ::mass;` declares no type and is a
/// `MassValue` all the same, since a subset of the masses is masses.
///
/// Asked by every reader of what a field or a parameter holds, so that
/// one feature cannot be a `MassValue` to the struct and nothing to the
/// plan.
pub(crate) fn held_type(model: &Model, feature: ElementId) -> Option<ElementId> {
    let mut seen = HashSet::new();
    let mut next = Some(feature);
    // a feature that subsets itself, however far round, holds nothing
    // anyone wrote down
    while let Some(at) = next.filter(|&at| seen.insert(at)) {
        if let Some(ty) = model.type_of(at) {
            return Some(ty);
        }
        next = redefined(model, at).or_else(|| {
            model.owned(at).iter().find_map(|&child| {
                (model.kind(child) == ElementKind::Subsetting)
                    .then(|| model.subsetted_feature(child))
                    .flatten()
            })
        });
    }
    None
}

/// The Rust scalar a type stands for: a primitive by its name, and a
/// scalar quantity -- `ISQ::MassValue`, or a model's own specialization
/// of one -- as the `f64` of SI coherent units it holds.
fn scalar_type(model: &Model, ty: ElementId) -> Option<&'static str> {
    sysml_model::library_primitive(model, ty)
        .and_then(scalar_of)
        .or_else(|| crate::quantity::is_scalar_quantity(model, ty).then_some("f64"))
}

/// Whether a usage is typed by something Rust spells as a float. SysML
/// writes `attribute shift : Real = 1670;` and means 1670.0; Rust reads
/// that literal as an integer and refuses it, so the point has to be
/// put back.
fn wants_float(model: &Model, usage: ElementId) -> bool {
    let Some(target) = held_type(model, usage) else {
        return false;
    };
    match binding(model, target).and_then(|bound| bound.get(binding::ITEM).cloned()) {
        Some(path) => path == "f32" || path == "f64",
        None => scalar_type(model, target) == Some("f64"),
    }
}

/// A real as Rust spells it. `{:?}` writes `inf` and `NaN`, which are
/// what a model overflowing a `f64` -- `1e999` -- arrives as and which
/// Rust does not read back as anything.
pub(crate) fn real_literal(real: f64) -> String {
    match real {
        _ if real.is_nan() => "f64::NAN".to_string(),
        f64::INFINITY => "f64::INFINITY".to_string(),
        f64::NEG_INFINITY => "f64::NEG_INFINITY".to_string(),
        _ => format!("{real:?}"),
    }
}

/// How the value of `usage` wants its numbers written, by what it holds.
fn numbers_for(model: &Model, usage: ElementId) -> Numbers {
    if wants_float(model, usage) {
        return Numbers::Reals;
    }
    Numbers::of(held_type(model, usage).and_then(|ty| scalar_type(model, ty)))
}

/// The `= value` clause of a usage, ready for translation.
fn value_clause(model: &Model, usage: ElementId) -> Option<ValueClause> {
    value_clause_as(model, valued(model, usage)?, usage)
}

/// The `= value` clause of `from`, written for a field like `usage`:
/// `attribute y : Real = c;` starts from what `c` declares, and that is
/// `2.0` for `y` though it is `2` for `c`.
fn value_clause_as(model: &Model, from: ElementId, usage: ElementId) -> Option<ValueClause> {
    use sysml_model::{Declared, Literal};
    let rust = match sysml_model::declared_value(model, from)? {
        Declared::Text(text) => return Some(ValueClause::Text(text)),
        // an `Integer` holds no `1.5`, and written as it is the field
        // does not compile; what is left over goes where a value Rust
        // cannot start from goes
        Declared::Literal(Literal::Real(real))
            if matches!(
                numbers_for(model, usage),
                Numbers::Integers | Numbers::Naturals
            ) =>
        {
            return Some(ValueClause::Text(real_literal(real)))
        }
        // nor does a `Natural` hold a `-2`
        Declared::Literal(Literal::Int(int))
            if int < 0 && numbers_for(model, usage) == Numbers::Naturals =>
        {
            return Some(ValueClause::Text(int.to_string()))
        }
        Declared::Literal(Literal::Real(real)) => real_literal(real),
        Declared::Literal(Literal::Int(int)) if wants_float(model, usage) => format!("{int}.0"),
        Declared::Literal(Literal::Int(int)) => format!("{int}"),
        Declared::Literal(Literal::Bool(flag)) => format!("{flag}"),
        Declared::Literal(Literal::String(text)) => format!("{text:?}.to_string()"),
    };
    Some(ValueClause::Literal(rust))
}

// Read from `sysml-model`, where every generator's model walks live;
// re-exported so the modules of this one keep reading them through
// `super::*`.
pub(crate) use sysml_model::{expression_text, redefined};

/// The `@code { :>> name = value; ... }` pairs of one element, if it
/// carries a binding.
fn binding(model: &Model, element: ElementId) -> Option<HashMap<String, String>> {
    let mut out = HashMap::new();
    for &child in model.owned(element) {
        if model.kind(child) != ElementKind::MetadataUsage {
            continue;
        }
        // `@Safety { :>> level = "high"; }` has the shape of a binding
        // and means nothing of the sort; only the metadata definition
        // this crate owns says which item an element stands for
        if model.type_of(child).and_then(|def| model.name(def)) != Some(binding::DEF) {
            continue;
        }
        for &setting in model.owned(child) {
            let redefined = model.owned(setting).iter().copied().find_map(|rel| {
                if model.kind(rel) != ElementKind::Redefinition {
                    return None;
                }
                match model.maybe(rel, "redefinedFeature") {
                    Some(Value::Ref(target)) => Some(*target),
                    _ => None,
                }
            });
            let value = model.owned(setting).iter().copied().find_map(|part| {
                if model.kind(part) != ElementKind::FeatureValue {
                    return None;
                }
                match model.maybe(part, "value") {
                    Some(Value::Ref(literal)) => Some(*literal),
                    _ => None,
                }
            });
            let (Some(redefined), Some(value)) = (redefined, value) else {
                continue;
            };
            let Some(name) = model.name(redefined) else {
                continue;
            };
            // `literal_of` rather than the literal's own `value`: `-2`
            // is a minus over a literal, and still the number it says
            let rendered = match sysml_model::literal_of(model, value) {
                Some(sysml_model::Literal::String(text)) => text,
                Some(sysml_model::Literal::Bool(flag)) => flag.to_string(),
                Some(sysml_model::Literal::Int(int)) => int.to_string(),
                _ => continue,
            };
            out.insert(name.to_string(), rendered);
        }
    }
    // A binding to something written in another language is not this
    // generator's: `@code { language = "python"; item = "app.Tank"; }`
    // says a Python class exists, and reading it as a Rust path would
    // write a use of something no crate has.
    if out.get(binding::LANGUAGE).map(String::as_str) != Some(binding::RUST) {
        return None;
    }
    (!out.is_empty()).then_some(out)
}

/// The element's documentation text, if it has any, laid out as it was
/// written: a `doc /* ... */` spanning several lines keeps its lines, and
/// each of them loses the indentation and the `*` that line it up in the
/// model text -- neither of which belongs in a Rust doc comment.
fn documentation(model: &Model, element: ElementId) -> Option<String> {
    model.owned(element).iter().find_map(|&child| {
        if model.kind(child) != ElementKind::Documentation {
            return None;
        }
        let body = model.maybe(child, "body")?.as_str()?;
        let lines: Vec<&str> = body
            .lines()
            .map(|line| {
                let line = line.trim_start();
                let line = line.strip_prefix('*').unwrap_or(line);
                // one space after the `*` is the marker's own; any
                // further indentation the writer meant, so it stays
                let line = line.strip_prefix(' ').unwrap_or(line);
                line.trim_end()
            })
            .skip_while(|line| line.is_empty())
            .collect();
        let end = lines.iter().rposition(|line| !line.is_empty())? + 1;
        Some(lines[..end].join("\n"))
    })
}

/// SysML text as it reads on the one line of a comment.
///
/// A guard or a value may be written over several lines -- `if s.level >
/// 3` and `and s.hot` below it -- and a `//` comment ends at the first of
/// them, leaving the rest to be read as code. Every run of white space,
/// line breaks included, is one space here.
pub(crate) fn on_one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Documentation as Rust doc comments, one line of `///` per line of the
/// original, each behind `indent` so a field's docs sit with the field.
fn doc_comment(doc: &str, indent: &str, out: &mut String) {
    for line in doc.lines() {
        if line.is_empty() {
            writeln!(out, "{indent}///").unwrap();
        } else {
            writeln!(out, "{indent}/// {line}").unwrap();
        }
    }
}

/// `<...>` unless there is nothing to put in it.
fn angle(list: &str) -> String {
    if list.is_empty() {
        String::new()
    } else {
        format!("<{list}>")
    }
}

/// `StockVisibility` -> `stock_visibility`: the case Rust asks of
/// everything but a type, and SysML of nothing.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for (at, ch) in name.chars().enumerate() {
        if ch.is_uppercase() {
            if at > 0 {
                out.push('_');
            }
            out.extend(ch.to_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// `store` -> `Store`, for parameters, variants and event names.
fn camel(name: &str) -> String {
    let mut out = String::new();
    let mut upper = true;
    for ch in name.chars() {
        if ch == '_' {
            upper = true;
        } else if upper {
            out.extend(ch.to_uppercase());
            upper = false;
        } else {
            out.push(ch);
        }
    }
    out
}

/// A definition's name with what owns it in front, for saying which of
/// two things with one name is meant.
fn qualified_of(model: &Model, def: ElementId) -> String {
    let mut parts = Vec::new();
    let mut at = Some(def);
    while let Some(id) = at {
        if let Some(name) = model.name(id) {
            parts.push(name.to_string());
        }
        at = model.owner(id);
    }
    parts.reverse();
    parts.join("::")
}

/// Whether Rust will accept a character inside an identifier.
///
/// Rust's rule is Unicode's XID, which `char::is_alphanumeric` is not:
/// it says yes to `²` and to the Arabic-Indic digits, and `x²` is not a
/// name Rust can spell. Letters and ASCII digits are the part of XID
/// this generator needs, and anything else is dropped.
///
/// "Letters" is not `is_alphabetic` alone, which also says yes to `🄰`
/// and a combining mark, neither of which Rust accepts in a name; a letter
/// here is one XID admits, and only one XID admits at the start is put
/// at the start (see [`starts_a_name`]).
fn spellable(ch: char) -> bool {
    (ch.is_alphabetic() && unicode_ident::is_xid_continue(ch)) || ch.is_ascii_digit()
}

/// Whether Rust lets a name begin with `ch`: an ASCII digit or a mark that
/// may only continue a name is put after a `_`.
fn starts_a_name(ch: char) -> bool {
    unicode_ident::is_xid_start(ch) || ch == '_'
}

/// A SysML name as the name of a Rust *type*. An escaped name holds
/// whatever the modeller wrote -- `'Ideal Gas Parcel'` is one name in
/// SysML -- and Rust spells type names out of a much smaller alphabet,
/// so anything it cannot use joins the words up instead of ending the
/// name early.
fn type_ident(name: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for ch in name.chars() {
        if spellable(ch) {
            if upper {
                out.extend(ch.to_uppercase());
                upper = false;
            } else {
                out.push(ch);
            }
        } else {
            // a space or a hyphen joins two words rather than cutting one
            upper = !out.is_empty();
        }
    }
    if out.is_empty() {
        // a name Rust cannot spell one character of -- `'+'`, `''` --
        // still has to be called something, and `_` is not a name
        out.push_str("Unnamed");
    } else if !out.starts_with(starts_a_name) {
        out.insert(0, '_');
    }
    if TAKEN_TYPES.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

/// Type names a generated file cannot have, because it uses them for
/// something else. Rust's own keywords are here for the obvious reason;
/// so are the prelude names and primitives this generator writes -- a
/// `part def Vec` taking `Vec` would leave every `Vec<T>` in the file
/// naming a struct that has no parameter, and a `part def Default` the
/// same for every derive.
const TAKEN_TYPES: [&str; 62] = [
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "if", "impl", "in",
    "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "Self", "static", "struct", "super", "trait", "true", "try", "type",
    "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield", "Box", "Vec",
    "Option", "String", "Default", "Result", "bool", "f64", "i64", "u64", "std",
];

/// A SysML name as the Rust name of a field, parameter or method:
/// `spectralRadius` -> `spectral_radius`, since the model's own
/// convention is the one Rust keeps for types; anything Rust cannot
/// spell in an identifier becomes `_`; and a reserved word is taken raw,
/// or suffixed where no raw form exists.
pub(crate) fn ident(name: &str) -> String {
    /// Everything Rust has taken, including what it has only reserved.
    const RESERVED: [&str; 51] = [
        "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "do",
        "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "if", "impl", "in", "let",
        "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref", "return",
        "static", "struct", "trait", "true", "try", "type", "typeof", "unsafe", "unsized", "use",
        "virtual", "where", "while", "yield",
        // no raw form exists for these, so they take a suffix instead
        "crate", "self", "Self", "super",
    ];
    /// The keywords `r#` cannot rescue.
    const SUFFIXED: [&str; 4] = ["crate", "self", "Self", "super"];

    // an escaped name may hold anything at all -- `'provide transportation'`
    // is one name in SysML -- and Rust spells identifiers out of a much
    // smaller alphabet
    let name: String = snake(name)
        .chars()
        .map(|ch| if spellable(ch) || ch == '_' { ch } else { '_' })
        .collect();
    let name = if !name.is_empty() && !name.starts_with(starts_a_name) {
        format!("_{name}")
    } else if name.is_empty() || name == "_" {
        // `_` is a pattern, not a name, and a name Rust can spell no
        // part of still has to be called something
        "unnamed".to_string()
    } else {
        name
    };
    if SUFFIXED.contains(&name.as_str()) {
        format!("{name}_")
    } else if RESERVED.contains(&name.as_str()) {
        format!("r#{name}")
    } else {
        name
    }
}
