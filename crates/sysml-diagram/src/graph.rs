//! Turning a resolved [`Model`] into the graph a diagram draws.

use std::collections::{HashMap, HashSet};

use crate::columns;
use sysml_model::{ElementId, ElementKind, Model, Role, Value};

/// One entry of a box's feature compartment, e.g. `mass : Real`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feature {
    /// Whether the owner of the box inherits the feature rather than
    /// declaring it: `el-prefix = '^' | '/'`, and the standard's tables
    /// write `^attribute1 : Attribute1` in the box of a part whose
    /// definition declares it.
    pub inherited: bool,
    /// What the declaration was prefixed with that the line keeps:
    /// `derived`, `abstract` or `variation`, `constant`, `ref` and
    /// `individual`, in the order `UsagePrefix` writes them, and the `not`
    /// of a negated assertion. Every compartment element reads `el-prefix?
    /// UsagePrefix usage-cp`, and the prefix is part of what was declared.
    pub prefix: String,
    /// The keyword the line is written under, where it has one. A feature
    /// in a compartment named for its kind has none: the standard writes
    /// `attributes-compartment-element = el-prefix? UsagePrefix usage-cp`
    /// with `usage-cp = usageDeclaration ValuePart?`, so the word
    /// `attribute` is the compartment's and not the line's. It is kept in
    /// `features`, which holds every kind and says which only here, and
    /// on the lines that name a relationship (`specializes Base`).
    pub keyword: String,
    /// Whether the feature has no name of its own and redefines the one
    /// it is called by, which the declaration writes `:>> mass`.
    pub redefines: bool,
    /// The short name the feature declares beside its name, as the
    /// `Identification` of `usageDeclaration` writes it: `<e2> eng2`.
    /// Empty where it declares none.
    pub short_name: String,
    /// What the feature is called, which is what the compartment shows.
    pub name: String,
    /// Declared type, when the model reifies a `FeatureTyping` for it.
    pub ty: Option<String>,
    /// Declared multiplicity, rendered the way it was written: `[4]`.
    pub multiplicity: Option<String>,
    /// What the feature subsets, redefines or references by name, as the
    /// standard's compartments write it after the multiplicity: `subsets
    /// eng, eng2`, `redefines eng2`. Empty where it names nothing.
    pub specializes: String,
    /// Declared default or initial value, rendered as ` = 4` / ` := 4`.
    pub value: Option<String>,
    /// `in`, `out` or `inout`, when the feature declares a direction.
    /// The standard writes it in the line (`directed-features-compartment-element
    /// = el-prefix FeatureDirection DefinitionBodyItem*`) and draws it as
    /// an arrow inside a port's square.
    pub direction: Option<&'static str>,
}

impl Feature {
    /// A line that names one thing under a keyword and declares nothing
    /// else about it: `\u{ab}satisfy\u{bb} massLimit`.
    pub(crate) fn named(keyword: String, name: String) -> Feature {
        Feature {
            inherited: false,
            prefix: String::new(),
            keyword,
            redefines: false,
            short_name: String::new(),
            name,
            ty: None,
            multiplicity: None,
            specializes: String::new(),
            value: None,
            direction: None,
        }
    }

    /// A line of prose, which names nothing and is declared as nothing.
    pub(crate) fn prose(line: String) -> Feature {
        Feature::named(String::new(), line)
    }

    /// The compartment line as it appears in the drawing.
    pub fn label(&self) -> String {
        let mut line = String::new();
        if self.inherited {
            line.push('^');
        }
        if let Some(direction) = self.direction {
            line.push_str(direction);
            line.push(' ');
        }
        for word in [&self.prefix, &self.keyword] {
            if !word.is_empty() {
                line.push_str(word);
                line.push(' ');
            }
        }
        if self.redefines {
            line.push_str(":>> ");
        }
        if !self.short_name.is_empty() {
            line.push_str(&format!("<{}> ", self.short_name));
        }
        line.push_str(&self.name);
        if let Some(ty) = &self.ty {
            line.push_str(&format!(" : {ty}"));
        }
        if let Some(multiplicity) = &self.multiplicity {
            line.push_str(multiplicity);
        }
        if !self.specializes.is_empty() {
            line.push_str(&format!(" {}", self.specializes));
        }
        if let Some(value) = &self.value {
            line.push_str(value);
        }
        line
    }
}

/// How a node is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    /// A labelled box: a definition, part, state or action.
    #[default]
    Box,
    /// The filled circle a state machine or action flow starts from,
    /// carrying no label of its own.
    Initial,
    /// The ringed circle a flow ends at: `done`, which every action and
    /// state inherits, drawn the way the notation draws a final node.
    Final,
    /// The filled circle three or more connection ends meet at
    /// (`n-ary-connection-dot`), named beside it by the connection.
    ConnectionDot,
    /// The bar a flow splits at or comes back together at (`fork-node`,
    /// `join-node`, drawn alike).
    Bar,
    /// The diamond a flow chooses at or comes back together at
    /// (`decision-node`, `merge-node`, drawn alike).
    Diamond,
    /// The crossed circle a flow stops at (`terminate-node`).
    Cross,
    /// The folded-corner note a comment is written in (`comment-node`).
    Note,
    /// The folder of a package nothing drawn is in, where a line ends at
    /// it. One that holds anything is a [`Group`].
    Package,
}

/// The shape the standard draws an action- or state-flow node with. The
/// control nodes are not boxes: `fork-node` and `join-node` are bars,
/// `decision-node` and `merge-node` diamonds, `terminate-node` a circle
/// with a cross in it.
fn shape_of(kind: ElementKind) -> Shape {
    match kind {
        ElementKind::ForkNode | ElementKind::JoinNode => Shape::Bar,
        ElementKind::MergeNode | ElementKind::DecisionNode => Shape::Diamond,
        ElementKind::TerminateActionUsage => Shape::Cross,
        _ => Shape::Box,
    }
}

/// One box: a named definition and the features it declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// The element the box stands for.
    pub id: ElementId,
    /// Its name, as the box is labelled.
    pub name: String,
    /// SysML keyword shown in guillemets, e.g. `part def`.
    pub keyword: String,
    /// What the box holds, in the labelled compartments the standard
    /// stacks under the name: `attributes`, `parts`, `ports` and the
    /// rest. `extended-def = extended-def-name-compartment
    /// compartment-stack`, and `compartment-stack = (compartment)*`.
    pub compartments: Vec<Compartment>,
    /// Whether the element is declared `abstract`, which the drawing shows
    /// the UML way: the name set in italic.
    pub is_abstract: bool,
    /// The notation rounds the corners of usages and leaves definitions
    /// square.
    pub rounded: bool,
    /// Whether the outline is dashed, which is how the standard draws a
    /// usage its owner only refers to: `part-ref`, `item-ref`,
    /// `occurrence-ref`, `action-ref` and `state-ref` are the figures of
    /// `part`, `item` and the rest with the border broken.
    pub dashed: bool,
    /// The figure it is drawn as, where the notation gives it one other than a box.
    pub shape: Shape,
    /// The parts this box is itself assembled from, drawn inside it. Only
    /// an interconnection view fills this, and only one level deep.
    pub children: Vec<Node>,
    /// The relationships between those children, indexing `children`.
    /// A view holding the parts but not what wires them together is
    /// half of `interconnection-view`, and the half that says less.
    pub links: Vec<Edge>,
    /// The body of an `if` or a loop this one is drawn in, where it is
    /// drawn inside one: `then-body`, `else-body` and `loop-body` are
    /// compartments of their own, each titled with the word, and a step
    /// under none of them does not say which branch runs it.
    pub heading: Option<&'static str>,
    /// How many lines of the view run on past this box's border to a part
    /// drawn inside it (see [`Edge::inside`]), each of which is given a
    /// band of its own under the row of parts.
    pub doors: usize,
}

/// Where a line that crosses a box's border ends inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inside {
    /// Index into the [`Node::children`] of the box the line ends in.
    pub child: usize,
    /// The feature of that part the line attaches to, where it is not the
    /// whole of it.
    pub port: Option<String>,
}

/// The `start` and `done` every action and state inherits, drawn as the
/// dot a flow starts from and the ringed dot it ends at -- once each,
/// however many successions run from or to them. They are the library's
/// features rather than the definition's, so nothing else puts them on
/// the canvas, and `first start; then a; ... then done;` was drawn as
/// a flow with neither a beginning nor an end.
///
/// And the definition's own features that are no box of the view, where a
/// line ends at one: the port a connection delegates through (`connect p
/// to a.q;` in `part def Sys { port p; part a; }`), and the parameter a
/// flow comes from or goes to (`flow-end-node = parameter | proxy`). Each
/// was on the canvas nowhere, and every such line dropped in silence.
#[derive(Default)]
struct EndsOfFlow {
    start: Option<usize>,
    done: Option<usize>,
    /// By name: a feature declared again nearer is the one feature.
    features: HashMap<String, usize>,
}

impl EndsOfFlow {
    /// The node `target` is drawn as, where it is `start`, `done` or one of
    /// the definition's own features.
    fn at(
        &mut self,
        model: &Model,
        members: &[ElementId],
        target: ElementId,
        control: bool,
        nodes: &mut Vec<Node>,
    ) -> Option<usize> {
        let target = members
            .iter()
            .copied()
            .find(|&it| !is_box(model, it) && redefined(model, it).any(|gone| gone == target))
            .unwrap_or(target);
        let kind = model.kind(target);
        let name = model.effective_name(target)?;
        let own = members.contains(&target)
            && !kind.is_a(ElementKind::Connector)
            && !kind.is_a(ElementKind::TransitionUsage)
            // a flow of control is between things that happen
            && (!control || kind.is_a(ElementKind::OccurrenceUsage))
            && !library_feature(model, target);
        if own {
            return Some(*self.features.entry(name.to_string()).or_insert_with(|| {
                nodes.push(Node {
                    id: target,
                    keyword: match (direction_of(model, target), box_keyword(model, target)) {
                        (None, keyword) => keyword,
                        // a bare parameter is no more than its direction
                        (Some(way), _) if kind == ElementKind::ReferenceUsage => way.to_string(),
                        (Some(way), keyword) => format!("{way} {keyword}"),
                    },
                    name: box_label(model, target, name),
                    compartments: Vec::new(),
                    is_abstract: is_abstract(model, target),
                    rounded: true,
                    dashed: written_ref(model, target),
                    shape: Shape::Box,
                    children: Vec::new(),
                    links: Vec::new(),
                    heading: None,
                    doors: 0,
                });
                nodes.len() - 1
            }));
        }
        let (slot, shape) = match name {
            "start" => (&mut self.start, Shape::Initial),
            "done" => (&mut self.done, Shape::Final),
            _ => return None,
        };
        // only the library's own: a step the model itself calls `done`
        // is a box like any other
        if !library_feature(model, target) {
            return None;
        }
        Some(*slot.get_or_insert_with(|| {
            let mut node = initial_node(target);
            node.shape = shape;
            nodes.push(node);
            nodes.len() - 1
        }))
    }
}

/// Whether `feature` is declared by the standard library rather than by
/// the model: its outermost owner is one of the library's packages.
fn library_feature(model: &Model, feature: ElementId) -> bool {
    std::iter::successors(Some(feature), |&it| model.owner(it))
        .any(|it| model.kind(it) == ElementKind::LibraryPackage)
}

/// A step of a flow that is a node of it whether or not it is named:
/// `decide;`, `fork;`, `then assign x := 1;`, `then send s to p;`,
/// `accept s : S;`, `then action { ... }`. Each is written without a name
/// as often as with one, and skipped for having none, every succession
/// into or out of it went with it.
///
/// Only the definition's own: what it inherits nameless is the library's
/// machinery, not a step anybody wrote. And not what an `entry`, `do` or
/// `exit` declares, which the machine is drawn starting from or doing.
fn unnamed_step_of_the_flow(model: &Model, definition: ElementId, step: ElementId) -> bool {
    let kind = model.kind(step);
    let of_the_flow = kind.is_a(ElementKind::ControlNode)
        || kind.is_a(ElementKind::AssignmentActionUsage)
        || kind.is_a(ElementKind::SendActionUsage)
        || kind.is_a(ElementKind::AcceptActionUsage)
        || kind.is_a(ElementKind::TerminateActionUsage)
        || kind == ElementKind::ActionUsage;
    of_the_flow
        && model.owner(step) == Some(definition)
        && !matches!(
            model.member_role(step),
            Some(Role::Entry | Role::Do | Role::Exit)
        )
}

/// The filled circle a flow starts from, standing for `element`.
///
/// A machine's first succession is drawn running out of a dot rather
/// than out of a box, and so is the one an `entry` on its own declares:
/// the action there is the start itself, and a box for it would say the
/// machine does something before it begins. The dot carries no label, so
/// everything a box would say is left empty.
fn initial_node(element: ElementId) -> Node {
    Node {
        id: element,
        name: String::new(),
        keyword: String::new(),
        compartments: Vec::new(),
        is_abstract: false,
        rounded: false,
        dashed: false,
        shape: Shape::Initial,
        children: Vec::new(),
        links: Vec::new(),
        heading: None,
        doors: 0,
    }
}

/// Gather features into the compartments the standard stacks them in,
/// keeping the order they were declared and the order the compartments
/// were first needed.
fn into_compartments(name: &str, lines: Vec<(&'static str, Feature)>) -> Vec<Compartment> {
    let mut out: Vec<Compartment> = Vec::new();
    for (label, line) in lines {
        match out.iter_mut().find(|already| already.label == label) {
            Some(already) => already.lines.push(line),
            None => out.push(Compartment {
                label,
                lines: vec![line],
            }),
        }
    }
    fill_prose(name, &mut out);
    out
}

/// Every line of a box, whichever compartment it is in.
///
/// A reader of the model often wants what the box holds rather than how
/// the standard files it, and one iterator is easier to be right about
/// than a fold over the stack at each call site.
pub fn lines(node: &Node) -> impl Iterator<Item = &Feature> {
    node.compartments
        .iter()
        .flat_map(|compartment| compartment.lines.iter())
}

/// One labelled compartment of a box.
///
/// The standard names every compartment after what it holds -- the
/// figure for `parts-compartment` carries the word `parts` -- and a
/// reader tells a part from a port by which compartment it is in rather
/// than by the keyword on the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compartment {
    /// The word the standard writes in the compartment, e.g. `parts`.
    pub label: &'static str,
    /// The features listed in it, in declaration order.
    pub lines: Vec<Feature>,
}

/// Which compartment a member belongs in.
///
/// One arm per compartment the standard admits for a feature of that
/// kind, read off `compartment = | attributes-compartment | ...` and
/// the `*-compartment-element` production under each. `features` is
/// where anything else goes: it is the one the standard leaves open.
fn compartment_of(model: &Model, member: ElementId) -> &'static str {
    if let Some(role) = model.member_role(member) {
        return match role {
            Role::Subject => "subject",
            Role::Actor => "actors",
            Role::Stakeholder => "stakeholders",
            Role::Objective => "objective",
            Role::Frame => "frames",
            Role::Verify => "verifies",
            Role::Assume => "assume constraints",
            Role::Require => "require constraints",
            Role::Entry | Role::Do | Role::Exit => "state actions",
            // an enumeration's literals are variants of it, and the
            // standard gives them a compartment of their own:
            // `enums-compartment`
            Role::Variant if model.kind(member).is_a(ElementKind::EnumerationUsage) => "enums",
            Role::Variant => "variants",
            Role::Return | Role::Result => "result",
            Role::Render => "rendering",
        };
    }
    let kind = model.kind(member);
    // `end [1] part bead : TireBead;` goes in `ends-compartment`, whatever
    // the feature it declares happens to be
    if model.flag(member, "isEnd") {
        return "ends";
    }
    // A directed port is still a port: the standard keeps it in the ports
    // compartment and draws its direction as an arrow in the square on the
    // border, rather than moving it in with the parameters.
    //
    // The standard has two compartments for a directed feature and picks
    // by what owns it: a behaviour's are its `parameters`, and anything
    // else's are `directed features`.
    if model.maybe(member, "direction").is_some() && !kind.is_a(ElementKind::PortUsage) {
        // (`action a1 : Sub { in x; out y; }` is a step and not a
        // behaviour in the metamodel, and its `in x` is as much a
        // parameter as the definition's: `parameters-compartment` is on
        // `action` and `action-def` alike)
        let behaviour = model.owner(member).is_some_and(|owner| {
            model.kind(owner).is_a(ElementKind::Behavior)
                || model.kind(owner).is_a(ElementKind::Step)
        });
        return if behaviour {
            "parameters"
        } else {
            "directed features"
        };
    }
    // `individuals-compartment` and the two portion compartments come
    // from the flags the notation writes, not from a metaclass of their
    // own: `individual`, `snapshot` and `timeslice` are all occurrences.
    // An individual that is more than an occurrence stays with its kind:
    // `individual part :>> battery : BatteryA` is one of the parts, and
    // the `individual` its line begins with is what says the rest.
    if model.flag(member, "isIndividual") && kind == ElementKind::OccurrenceUsage {
        return "individuals";
    }
    // a portion says which it is; everything else is not a portion,
    // which is an answer and not a missing property
    match portion_kind(model, member) {
        Some("snapshot") => return "snapshots",
        Some(_) => return "timeslices",
        None => {}
    }
    for (metaclass, label) in COMPARTMENTS {
        if kind.is_a(metaclass) {
            return label;
        }
    }
    "features"
}

/// Which compartment a member of each kind goes in, most specific kind
/// first.
///
/// The metamodel makes a use case a kind of calculation and a metadata
/// usage a kind of item, so a row for the general kind above the special
/// one would answer for both and file the special one under the wrong
/// heading. `no_compartment_is_shadowed_by_a_more_general_one` holds the
/// order to that.
const COMPARTMENTS: [(ElementKind, &str); 29] = [
    // `successions-compartment` is the standard's own; a transition
    // has no compartment there at all, and is only ever the line
    (ElementKind::SuccessionAsUsage, "successions"),
    (ElementKind::IncludeUseCaseUsage, "include use cases"),
    (ElementKind::ExhibitStateUsage, "exhibit states"),
    (ElementKind::PerformActionUsage, "perform actions"),
    (ElementKind::SatisfyRequirementUsage, "satisfy requirements"),
    (ElementKind::AssertConstraintUsage, "assert constraints"),
    (ElementKind::AllocationUsage, "allocations"),
    (ElementKind::InterfaceUsage, "interfaces"),
    (ElementKind::FlowUsage, "flows"),
    (ElementKind::ConnectionUsage, "connections"),
    (ElementKind::StateUsage, "states"),
    (ElementKind::VerificationCaseUsage, "verifications"),
    (ElementKind::AnalysisCaseUsage, "analyses"),
    (ElementKind::UseCaseUsage, "use cases"),
    // `calcs-compartment ='calcs'`, not the metaclass spelled out
    (ElementKind::CalculationUsage, "calcs"),
    (ElementKind::ConcernUsage, "concerns"),
    // a viewpoint is a requirement in the metamodel and has a
    // compartment of its own in the notation, so it comes first
    (ElementKind::ViewpointUsage, "viewpoints"),
    (ElementKind::RequirementUsage, "requirements"),
    (ElementKind::ConstraintUsage, "constraints"),
    (ElementKind::ViewUsage, "views"),
    (ElementKind::RenderingUsage, "rendering"),
    (ElementKind::ActionUsage, "actions"),
    (ElementKind::PortUsage, "ports"),
    (ElementKind::MetadataUsage, "metadata"),
    (ElementKind::PartUsage, "parts"),
    (ElementKind::EnumerationUsage, "enums"),
    (ElementKind::AttributeUsage, "attributes"),
    (ElementKind::ItemUsage, "items"),
    (ElementKind::OccurrenceUsage, "occurrences"),
];

/// What an edge between two boxes means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// `from` specializes `to` (`part def Engine :> PowerSource`). Drives
    /// the layering: the supertype is drawn above its subtypes.
    Specialization,
    /// `from` declares the part `to` (`part def Vehicle { part eng :
    /// Engine; }`), so `to` is one of the things `from` is made of:
    /// `composite-feature-membership`, the filled diamond at the type
    /// and the usage node at the other end.
    Composition,
    /// `from` declares the feature `to` and does not own what it stands
    /// for (`part def Trip { ref part driver : Driver; }`), so `to` is
    /// something `from` refers to rather than something it is made of:
    /// `noncomposite-feature-membership`, the same diamond left hollow.
    Reference,
    /// `from` subsets `to` (`part big :> engine`). The standard draws it
    /// with the same hollow triangle a subclassification carries.
    Subsetting,
    /// `from` redefines `to` (`part redefines mcu`). The same triangle
    /// again, with a bar across the line.
    Redefinition,
    /// `from` references `to` (`part b2 references b1`, `::>`). The
    /// `reference-subsetting` figure: the hollow triangle again, with two
    /// pairs of dots behind it.
    ReferenceSubsetting,
    /// `from` is defined by `to` (`part plug : PlugHead`, where both are
    /// boxes). The triangle again, with the two dots of the colon the
    /// textual notation writes between a usage and its definition.
    Definition,
    /// `from` and `to` are wired together (`connect w.hub to a.mount`).
    /// Undirected: which end is `from` only reflects declaration order.
    Connection,
    /// A state machine goes from `from` to `to` (`transition off_to_on
    /// first off then on`). The `transition` figure: a plain line with an
    /// open arrowhead, labelled the UML way.
    Transition,
    /// One step follows another (`first a then b`, `succession a then b`).
    /// `aflow-succession` draws it dashed, which is what tells a step
    /// following a step from a state machine changing state. A guarded
    /// succession and a branch out of a `decide` are the same figure with
    /// `guard-expression` or `else` written on it (`else-branch`).
    Succession,
    /// One state follows another with nothing waited for (`entry; then
    /// off;`, `first on then done;`). `st-succession` has a plain figure
    /// and a dashed one and says nothing of when each applies; every
    /// state figure of the standard -- Table 17 and the vehicle states of
    /// Annex A -- draws the plain one, so a state transition view does too.
    StateSuccession,
    /// `from` satisfies the requirement `to` (`satisfy r by p`). Drawn the
    /// SysML way (`satisfy-edge`): a plain line with an open arrowhead,
    /// keyworded `\u{ab}satisfy\u{bb}` and pointing at the requirement.
    Satisfy,
    /// `from` and `to` are bound to the same value (`bind a = b`). A plain
    /// line with `=` written on it (`binding-connection`).
    Binding,
    /// `from` and `to` are joined by an interface (`interface i connect a
    /// to b`). A plain line keyworded `«interface»`.
    Interface,
    /// `from` is allocated to `to` (`allocate a to b`). An open arrowhead
    /// and the keyword `«allocate»` (`allocate-relationship`).
    Allocation,
    /// Something flows from `from` to `to` (`flow f from a.out to b.in`),
    /// drawn with the filled arrowhead the standard gives a flow.
    Flow,
    /// The same, ordered in time (`succession flow`), keyworded
    /// `«succession flow»`.
    SuccessionFlow,
    /// A message between two occurrences (`message m from a to b`), drawn
    /// with the open arrowhead the standard reserves for it.
    Message,
    /// `from` asserts the constraint `to` (`assert constraint c`), drawn
    /// with the open arrowhead and `«assert»` (`assert-edge`).
    Assert,
    /// `from` assumes the constraint `to` (`assume constraint c`),
    /// keyworded `«assume»` (`assume-edge`).
    Assume,
    /// `from` requires the constraint or requirement `to` (`require
    /// constraint c`), keyworded `«require»` (`require-edge`).
    Require,
    /// `from` performs the action `to` (`perform a`), the `perform-edge`.
    Perform,
    /// `from` exhibits the state `to` (`exhibit s`), the `exhibit-edge`.
    Exhibit,
    /// `from` verifies the requirement `to` (`verify r` in the objective
    /// of a verification case), keyworded `\u{ab}verify\u{bb}`
    /// (`verify-relationship`).
    Verify,
    /// `from` frames the concern `to` (`frame concern c`), keyworded
    /// `\u{ab}frame\u{bb}` (`frame-edge`).
    Frame,
    /// The use case `from` includes the use case `to` (`include u`),
    /// keyworded `\u{ab}include\u{bb}` (`include-use-case-relationship`).
    Include,
    /// `from` depends on `to` (`dependency use from A to B`). The one
    /// dashed line in the notation (`binary-dependency`), with an open
    /// arrowhead and the dependency's own name on it.
    Dependency,
    /// `to` is a portion of `from` (`snapshot s : O`, `timeslice t : O`).
    /// The `portion-relationship`: a plain line with the filled marker at
    /// the whole, the way a composition carries its diamond, and the
    /// `timeslice-or-snapshot-node` at the other end.
    Portion,
    /// `from` is an event of `to` (`event occurrence ev;`), keyworded
    /// `\u{ab}event\u{bb}` (`event-edge`).
    Event,
    /// `from` is a comment about `to` (`comment about A /* ... */`). The
    /// `annotation-link`: a dashed line with nothing on either end.
    Annotation,
    /// `from` is a client of the dependency `to` meets at
    /// (`n-ary-dependency-client-link`): dashed, and with no arrowhead,
    /// since the dot is not what the client depends on.
    Client,
    /// `to` is a definition declared inside the definition `from`
    /// (`part def A { part def Inner; }`): the `owned-membership` line,
    /// with the circled plus at the namespace that owns it. Drawn side by
    /// side with nothing between them, the two read as unrelated.
    Membership,
    /// The namespace `from` imports `to`, or what is in it (`private
    /// import Lib::*;`). The `import` figure: a dashed line with an open
    /// arrowhead at what is imported, keyworded `\u{ab}import\u{bb}` with
    /// the visibility written before the word and `*` or `**` after the
    /// guillemets (`top-level-import`, `recursive-import`).
    Import,
    /// The view `from` exposes `to` (`expose Lib::*;`), the same line
    /// keyworded `\u{ab}expose\u{bb}` (`expose-r`, `toplevel-expose-r`,
    /// `recursive-expose-r`).
    Expose,
}
impl Relation {
    /// The word a skin names this relation by: what a reader would call
    /// the line, in the words the notation uses for it.
    pub fn name(self) -> &'static str {
        match self {
            Relation::Specialization => "specialization",
            Relation::Composition => "composition",
            Relation::Reference => "reference",
            Relation::Subsetting => "subsetting",
            Relation::Redefinition => "redefinition",
            Relation::ReferenceSubsetting => "reference subsetting",
            Relation::Definition => "definition",
            Relation::Connection => "connection",
            Relation::Transition => "transition",
            Relation::Succession => "succession",
            Relation::StateSuccession => "state succession",
            Relation::Satisfy => "satisfy",
            Relation::Binding => "binding",
            Relation::Interface => "interface",
            Relation::Allocation => "allocation",
            Relation::Flow => "flow",
            Relation::SuccessionFlow => "succession flow",
            Relation::Message => "message",
            Relation::Assert => "assert",
            Relation::Assume => "assume",
            Relation::Require => "require",
            Relation::Perform => "perform",
            Relation::Exhibit => "exhibit",
            Relation::Verify => "verify",
            Relation::Frame => "frame",
            Relation::Include => "include",
            Relation::Dependency => "dependency",
            Relation::Portion => "portion",
            Relation::Event => "event",
            Relation::Annotation => "annotation",
            Relation::Client => "client",
            Relation::Membership => "membership",
            Relation::Import => "import",
            Relation::Expose => "expose",
        }
    }

    /// Every relation there is, so that a front end can say what it did
    /// not recognise.
    pub const ALL: &'static [Relation] = &[
        Relation::Specialization,
        Relation::Composition,
        Relation::Reference,
        Relation::Subsetting,
        Relation::Redefinition,
        Relation::ReferenceSubsetting,
        Relation::Definition,
        Relation::Connection,
        Relation::Transition,
        Relation::Succession,
        Relation::StateSuccession,
        Relation::Satisfy,
        Relation::Binding,
        Relation::Interface,
        Relation::Allocation,
        Relation::Flow,
        Relation::SuccessionFlow,
        Relation::Message,
        Relation::Assert,
        Relation::Assume,
        Relation::Require,
        Relation::Perform,
        Relation::Exhibit,
        Relation::Verify,
        Relation::Frame,
        Relation::Include,
        Relation::Dependency,
        Relation::Portion,
        Relation::Event,
        Relation::Annotation,
        Relation::Client,
        Relation::Membership,
        Relation::Import,
        Relation::Expose,
    ];
}

/// A relationship between two boxes. Both index fields index
/// [`Diagram::nodes`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    /// Index into [`Diagram::nodes`] of the box the line leaves.
    pub from: usize,
    /// And of the box it reaches.
    pub to: usize,
    /// What the line between them means.
    pub relation: Relation,
    /// The `rolename` the standard writes at each end: the feature the
    /// line attaches to (`hub`, `mount`), which is what tells two
    /// connections between the same pair apart. `None` where there is
    /// nothing to name -- a transition, or an end that is the box itself,
    /// as in `allocate tank to eng`. On an annotation link it is the line
    /// of the box's compartment the note is about, where it is about one
    /// (`element-inside-textual-compartment`).
    pub ends: (Option<String>, Option<String>),
    /// What the connection's own ends say of themselves, written at each
    /// end of the line: `connection-graphical` sets `rolename` there, and
    /// `multiplicity` and `c-adornment` beside it -- `src [0..1]` for `end
    /// [0..1] part src;`, or for `connect [0..1] src ::> a to b`. Apart
    /// from `ends`, which names the feature of the box the line lands on
    /// and so decides where on the border it lands.
    pub roles: (Option<String>, Option<String>),
    /// Where an end is a package rather than a box: the index into
    /// [`Diagram::groups`] of the frame the line stops on. `import` and
    /// `expose` run between namespace nodes, and a package is the one
    /// namespace drawn as a frame round what it holds. `from` or `to` is
    /// then a box inside that package, there for a reader that follows
    /// only boxes.
    pub frames: (Option<usize>, Option<usize>),
    /// Where an end is a part drawn inside `from` or `to` rather than the
    /// box itself: `transition first a then b.c;` ends at the `c` inside
    /// `b`, and a transition `b` declares may leave one of its own states
    /// for a state beside it. `ends` then names nothing at that end.
    pub inside: (Option<Inside>, Option<Inside>),
    /// A name for the relationship itself, drawn beside the line. Only a
    /// transition carries one: `transition subscribing first ... then ...`.
    pub label: Option<String>,
}

/// One swimlane: a performer and the nodes it carries out, in the order
/// the flow declares them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lane {
    pub name: String,
    /// Indices into [`Diagram::nodes`].
    pub nodes: Vec<usize>,
}

/// One package drawn as a frame around what it holds: `package-node`,
/// with its name in the tab and its members inside.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    /// How many drawn packages enclose this one.
    pub depth: usize,
    /// Indices into [`Diagram::nodes`] -- the definitions this package
    /// owns directly. What its sub-packages own is in their own groups.
    pub nodes: Vec<usize>,
}

/// The definitions to draw and the specializations between them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diagram {
    /// One box per definition drawn, in document order.
    pub nodes: Vec<Node>,
    /// The lines between them.
    pub edges: Vec<Edge>,
    /// `package-node` per package that holds any of them, in document
    /// order and nested by `depth`. Empty where nothing is packaged.
    pub groups: Vec<Group>,
    /// `perform-actions-swimlanes = (swimlane)*` -- the performers this
    /// view is partitioned by, empty where nothing says who performs
    /// what. A node in no lane is drawn in the view alongside them.
    pub lanes: Vec<Lane>,
    /// What the model says between things of which one at least is not on
    /// the canvas, each in a few words: `dependency from A to Integer`.
    /// The view leaves the line out, and whoever draws it can say so.
    pub not_drawn: Vec<String>,
}

/// Where one end of a line is drawn: a box, or a part drawn inside it, or
/// a package, which is a frame or a box once every box is known.
#[derive(Clone, PartialEq)]
enum Spot {
    Box(usize, Option<Inside>),
    Package(ElementId),
}

/// What is left to settle of the lines drawn so far.
#[derive(Default)]
struct Loose {
    /// The ends that are packages: which edge, whether it is the end the
    /// line reaches, and the package.
    packages: Vec<(usize, bool, ElementId)>,
    /// [`Diagram::not_drawn`].
    not_drawn: Vec<String>,
}

/// Draw a line between two spots, and say whether there was one to draw.
/// Two parts of one box are joined inside it, where it is drawn.
fn join(
    (from, to): (&Spot, &Spot),
    relation: Relation,
    label: Option<String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    loose: &mut Loose,
) {
    let mut edge = Edge {
        from: 0,
        to: 0,
        relation,
        roles: (None, None),
        frames: (None, None),
        inside: (None, None),
        ends: (None, None),
        label,
    };
    match (from, to) {
        (Spot::Box(at, Some(one)), Spot::Box(other, Some(two))) if at == other => {
            (edge.from, edge.to) = (one.child, two.child);
            nodes[*at].links.push(edge);
            return;
        }
        _ => {}
    }
    for (spot, second) in [(from, false), (to, true)] {
        let (at, within) = match second {
            false => (&mut edge.from, &mut edge.inside.0),
            true => (&mut edge.to, &mut edge.inside.1),
        };
        match spot {
            Spot::Box(node, inside) => (*at, *within) = (*node, inside.clone()),
            Spot::Package(package) => loose.packages.push((edges.len(), second, *package)),
        }
    }
    edges.push(edge);
}

/// What an element is called where the drawing says it left it out:
/// `A::m` for a feature, which no box of its own names.
fn mentioned(model: &Model, element: ElementId) -> String {
    let name = called(model, element).map_or_else(|| keyword(model.kind(element)), spelled);
    let owner = model.owner(element);
    let owner = owner.filter(|&owner| model.kind(owner).is_a(ElementKind::Type));
    match owner.and_then(|owner| called(model, owner)) {
        Some(owner) => format!("{}::{name}", spelled(owner)),
        None => name,
    }
}

/// Collect every named definition owned (directly or transitively) by one of
/// `roots`, plus the specializations that run between two collected ones.
///
/// A specialization pointing outside the collected set is not drawn as a
/// dangling stub -- with the standard library loaded, most of them would
/// leave the diagram anyway -- but it is not lost either: the standard's
/// `relationships-compartment` says it in words instead.
pub fn definition_diagram(model: &Model, roots: &[ElementId]) -> Diagram {
    definition_diagram_with_imports(model, roots, &HashMap::new())
}

/// [`definition_diagram`], told what each import and each `expose`
/// reaches so that it can be drawn as the line the notation has for it.
///
/// What an import names is settled by name resolution and is no property
/// of the model resolved from text, so whoever resolved it says: one
/// entry per `Import` element, to the namespace or the element it brings
/// in. An import with no entry is read from the model where a document
/// stored `importedNamespace` or `importedMembership` on it, and is
/// otherwise not drawn.
pub fn definition_diagram_with_imports(
    model: &Model,
    roots: &[ElementId],
    imports: &HashMap<ElementId, ElementId>,
) -> Diagram {
    let mut nodes: Vec<Node> = Vec::new();
    let mut index: HashMap<ElementId, usize> = HashMap::new();

    for &root in roots {
        for id in model.descendants(root) {
            // every classifier gets a box: SysML definitions and KerML's
            // own classifiers (`classifier`, `datatype`, `assoc`, ...)
            // alike, so a KerML model draws as more than an empty page
            if !model.kind(id).is_a(ElementKind::Classifier) {
                continue;
            }
            // Every port definition carries the conjugate the language
            // implies for it, `~PD`, which nobody wrote: a box for it beside
            // every `port def` is a definition the model never declared. A
            // port typed by one is joined to the definition it conjugates.
            if model.kind(id) == ElementKind::ConjugatedPortDefinition {
                continue;
            }
            let Some(name) = called(model, id) else {
                continue;
            };
            // roots may overlap, and a definition must not be drawn twice
            if index.contains_key(&id) {
                continue;
            }
            index.insert(id, nodes.len());
            nodes.push(Node {
                id,
                name: format!("{}{}", identified(model, id, name), parallel(model, id)),
                keyword: box_keyword(model, id),
                // what it holds waits for the usages that get a box of
                // their own, which are not listed in it as well
                compartments: Vec::new(),
                is_abstract: is_abstract(model, id),
                // only a usage is drawn with rounded corners, and every
                // box here stands for a classifier
                rounded: false,
                dashed: false,
                shape: Shape::Box,
                children: Vec::new(),
                links: Vec::new(),
                heading: None,
                doors: 0,
            });
        }
    }

    // A usage declared beside the definitions is a node of the view as
    // much as they are: `general-view` holds usage nodes too, and a model
    // written as usages -- `part charger { ... } part ukCharger :> charger;`
    // -- drew as whatever definitions it happened to name and nothing of
    // itself. So is a usage nested in one of those where it declares
    // something of its own, which a line in its owner's compartment has no
    // room to say; one that declares nothing stays that line.
    let mut usages: Vec<ElementId> = Vec::new();
    for &root in roots {
        for id in model.descendants(root) {
            if index.contains_key(&id) || !is_usage_node(model, id, &index) {
                continue;
            }
            let Some(name) = called(model, id) else {
                continue;
            };
            index.insert(id, nodes.len());
            usages.push(id);
            nodes.push(Node {
                id,
                // what it is called and what it holds both depend on which
                // other boxes there are, so both wait for all of them
                name: name.to_string(),
                // with the direction it was declared with, which
                // `RefPrefix` begins with and its line would have said:
                // `in item supply : Fuel` is an `«in item»`
                keyword: match direction_of(model, id) {
                    Some(direction) => format!("{direction} {}", box_keyword(model, id)),
                    None => box_keyword(model, id),
                },
                compartments: Vec::new(),
                is_abstract: is_abstract(model, id),
                rounded: true,
                dashed: written_ref(model, id),
                shape: shape_of(model.kind(id)),
                children: Vec::new(),
                links: Vec::new(),
                heading: None,
                doors: 0,
            });
        }
    }
    let boxed: HashSet<ElementId> = usages.iter().copied().collect();
    for node in &mut nodes {
        // a usage with a box of its own is not listed again in the box
        // that owns it: the notation draws a feature in a compartment or
        // as a node, and both at once is the feature twice
        let held = features_except(model, node.id, &boxed);
        if boxed.contains(&node.id) {
            node.compartments = into_compartments(&node.name, held);
            node.name = usage_label(model, node.id, &node.name, &index);
        } else {
            let name = called(model, node.id).unwrap_or_default();
            node.compartments = into_compartments(name, held);
        }
    }

    let mut edges = Vec::new();
    for (from, node) in nodes.iter().enumerate() {
        if boxed.contains(&node.id) {
            // the usage that owns this one is what it is a part of: the
            // same diamond a definition carries to what its features are
            // typed by, here to the feature itself
            //
            // One its owner performs, exhibits, asserts or includes is
            // joined to it by the line that says so (`perform-edge =
            // &performer-node ... &action`), which `annotations_of` draws
            // from the owner; a diamond beside it would say the same
            // membership twice.
            if let Some(&owner) = model
                .owner(node.id)
                .and_then(|owner| index.get(&owner))
                .filter(|_| annotation_relation(model, node.id).is_none())
            {
                edges.push(Edge {
                    from: owner,
                    to: from,
                    relation: feature_membership(model, node.id).unwrap_or(Relation::Composition),
                    roles: (None, None),
                    frames: (None, None),
                    inside: (None, None),
                    ends: (None, None),
                    label: None,
                });
            }
            // and what it is typed by is what defines it
            for ty in model.types_of(node.id) {
                let Some(&to) = index.get(&original_port(model, ty)) else {
                    continue;
                };
                let edge = Edge {
                    from,
                    to,
                    relation: Relation::Definition,
                    roles: (None, None),
                    frames: (None, None),
                    inside: (None, None),
                    ends: (None, None),
                    label: None,
                };
                if !edges.contains(&edge) {
                    edges.push(edge);
                }
            }
            annotations_of(model, node.id, from, &index, &mut edges);
            continue;
        }
        for &rel in model.owned(node.id) {
            // `type T :> A;` is a `Specialization` with a `general`: a
            // KerML type is no classifier
            let general = match model.kind(rel) {
                ElementKind::Subclassification => "superclassifier",
                ElementKind::Specialization => "general",
                _ => continue,
            };
            let Some(Value::Ref(target)) = model.maybe(rel, general) else {
                continue;
            };
            // `part def C :> C;` parses and resolves, and a line from a
            // box to itself says nothing a reader can follow; nor does a
            // second arrow for `part def F :> A, A;`, which is one fact
            let Some(&to) = index.get(target).filter(|&&to| to != from) else {
                continue;
            };
            let edge = Edge {
                from,
                to,
                relation: Relation::Specialization,
                roles: (None, None),
                frames: (None, None),
                inside: (None, None),
                ends: (None, None),
                label: None,
            };
            if !edges.contains(&edge) {
                edges.push(edge);
            }
        }
        // a definition declared inside another is drawn beside it, and the
        // `owned-membership` line is what says the one holds the other
        if let Some(&owner) = model.owner(node.id).and_then(|owner| index.get(&owner)) {
            edges.push(Edge {
                from: owner,
                to: from,
                relation: Relation::Membership,
                roles: (None, None),
                frames: (None, None),
                inside: (None, None),
                ends: (None, None),
                label: None,
            });
        }
        annotations_of(model, node.id, from, &index, &mut edges);
        // `connection def D { end a : A; end b : B; }` relates the
        // definitions its ends are typed by, which is the only thing
        // holding them together in a definition diagram
        for end in connector_ends(model, node.id) {
            let Some(&to) = index.get(&end.target) else {
                continue;
            };
            if from != to {
                edges.push(Edge {
                    from,
                    to,
                    relation: Relation::Connection,
                    roles: (None, None),
                    frames: (None, None),
                    inside: (None, None),
                    ends: (None, None),
                    label: Some(format!("{}{}", end.role, end.adornment)),
                });
            }
        }
    }
    // `part ukCharger :> charger;` is one of what `charger` is, and a
    // redeclaration with a box of its own redefines the box it replaces
    specializations_of(model, &usages, &index, &mut edges);
    // What the connectors, the dependencies and the notes are looked for
    // in. Roots may overlap or nest, and one reached from two of them
    // would be drawn twice; the owner of each root is looked in as well,
    // because a dependency or a `comment about` is written beside what it
    // is about rather than inside it, and the CLI's roots are a file's
    // top-level elements.
    let mut seen: HashSet<ElementId> = HashSet::new();
    let mut scope: Vec<ElementId> = Vec::new();
    for &root in roots {
        for id in model.owner(root).into_iter().chain(model.descendants(root)) {
            if seen.insert(id) {
                scope.push(id);
            }
        }
    }
    // A general view may hold what an interconnection view does
    // (`general-view =| interconnection-view`), and what that holds
    // between two usage nodes is a line here too: `connection`,
    // `binding-connection`, `interface`, `flow`, `succession-flow` and
    // `message` are its elements, and `general-relationship =|
    // allocate-relationship` names the allocation outright. Between two
    // lines of one compartment there is nothing to join, so only what
    // reaches a box at both ends is drawn.
    //
    // A plain succession is drawn with them: `then timeslice dayShift {
    // ... }` comes after the snapshot before it. Neither
    // `general-relationship` nor `interconnection-element` lists one, and
    // the only figures for it belong to the action flow, state transition
    // and sequence views. What it is drawn on is 7.13.1 -- "bindings and
    // successions are special kinds of connections", which "can be used
    // to assert the ordering of any kind of occurrences in time" -- and
    // `usage-edge =| succession`, the grammar's own list of what runs
    // between two usage nodes, with `aflow-succession` the figure. Left
    // out, the order the model gives its portions is nowhere in the view.
    for &child in &scope {
        // the succession a transition owns is how it relates its two
        // states, and is drawn as the transition or not at all
        if !model.kind(child).is_a(ElementKind::Connector)
            || model
                .owner(child)
                .is_some_and(|owner| model.kind(owner).is_a(ElementKind::TransitionUsage))
        {
            continue;
        }
        let ends = connector_ends(model, child);
        let relation = connector_relation(model, child);
        let directed = relation == Relation::Succession;
        if ends.len() > 2 && !directed {
            push_n_ary(
                model, child, &ends, &index, relation, &mut nodes, &mut edges,
            );
            continue;
        }
        let [first, second] = &ends[..] else { continue };
        let (Some(&from), Some(&to)) = (index.get(&first.target), index.get(&second.target)) else {
            continue;
        };
        if from != to {
            edges.push(Edge {
                from,
                to,
                relation,
                roles: if directed {
                    (None, None)
                } else {
                    (end_role(first), end_role(second))
                },
                frames: (None, None),
                inside: (None, None),
                ends: if directed {
                    (None, None)
                } else {
                    (rolename(model, first), rolename(model, second))
                },
                label: connector_label(model, child, relation),
            });
        }
    }
    // `satisfy-edge` and `verify-relationship` are general relationships
    // as well, each from whatever answers for the requirement to the
    // requirement, where both have a box.
    for &id in &scope {
        if model.kind(id).is_a(ElementKind::SatisfyRequirementUsage) {
            push_satisfaction(model, id, &index, &mut edges);
        }
        let Some(&from) = index.get(&id) else {
            continue;
        };
        for requirement in verified(model, id) {
            let Some(&to) = index.get(&requirement).filter(|&&to| to != from) else {
                continue;
            };
            edges.push(Edge {
                from,
                to,
                relation: Relation::Verify,
                roles: (None, None),
                frames: (None, None),
                inside: (None, None),
                ends: (None, None),
                label: Some(keyworded("verify", None)),
            });
        }
    }
    say_who_satisfies(model, &mut nodes, &index);
    // most dependencies are written in a package rather than inside a
    // definition, and may be between packages
    let mut loose = Loose::default();
    let place = |id: ElementId| match index.get(&id) {
        Some(&at) => Some(Spot::Box(at, None)),
        None => (model.kind(id).is_a(ElementKind::Package)
            && model.name(id).is_some()
            && seen.contains(&id))
        .then_some(Spot::Package(id)),
    };
    for &id in &scope {
        dependencies_of(model, id, &place, &mut nodes, &mut edges, &mut loose);
    }
    // What a definition relates to that is not on the canvas is said in
    // words rather than left unsaid: `relationships-compartment-element =
    // el-prefix? relationship-name QualifiedName`.
    for node in &mut nodes {
        let lines = unlisted_relationships(model, node.id, &index);
        if !lines.is_empty() {
            node.compartments.push(Compartment {
                label: "relationships",
                lines,
            });
        }
    }
    // `definition-name-with-alias` and `usage-name-with-alias` end
    // `('«alias»' QualifiedName (',' QualifiedName)*)?`: what else a box
    // answers to is written after its name
    for &id in &scope {
        if model.kind(id) != ElementKind::Membership {
            continue;
        }
        let (Some(alias), Some(target)) = (
            model.name(id),
            model.maybe(id, "memberElement").and_then(Value::as_id),
        ) else {
            continue;
        };
        let Some(&at) = index.get(&target) else {
            continue;
        };
        let qualified: Vec<String> = enclosing_packages(model, id)
            .into_iter()
            .map(|(_, package)| spelled(package))
            .chain([spelled(alias)])
            .collect();
        let name = &mut nodes[at].name;
        let already = name.contains("\u{ab}alias\u{bb}");
        name.push_str(if already { ", " } else { " \u{ab}alias\u{bb} " });
        name.push_str(&qualified.join("::"));
    }
    // a comment is a node of the drawing too, joined to what it is about
    for &id in &scope {
        let spots = (&index, &place as Place);
        notes_of(model, id, spots, &mut nodes, &mut edges, &mut loose);
    }
    // What a package documents about itself is a `documentation-node`
    // inside it: a package is a frame and has no compartment to write
    // prose in. Only a package that is drawn has an inside to hold one.
    // So is a comment or an annotation that names nothing it is about,
    // which is about the package it is written in.
    let round = |node: &Node| {
        enclosing_packages(model, node.id)
            .into_iter()
            .map(|it| it.0)
    };
    let framed: HashSet<ElementId> = nodes
        .iter()
        .flat_map(round)
        .chain(loose.packages.iter().map(|it| it.2))
        .collect();
    for &id in &scope {
        let about = model.owner(id).filter(|owner| framed.contains(owner));
        if about.is_some() && annotated(model, id).is_empty() {
            nodes.extend(note_of(model, id));
        }
    }
    // A package that a line ends at and nothing drawn is in is the figure
    // of a package with nothing in it. The innermost first, since one
    // drawn inside another makes a frame of that.
    let mut empty: Vec<ElementId> = loose.packages.iter().map(|it| it.2).collect();
    empty.sort_by_key(|&package| std::cmp::Reverse(enclosing_packages(model, package).len()));
    for package in empty {
        let framed = nodes.iter().flat_map(round).any(|it| it == package);
        if framed || nodes.iter().any(|node| node.id == package) {
            continue;
        }
        let mut node = initial_node(package);
        node.name = model.name(package).unwrap_or_default().to_string();
        node.shape = Shape::Package;
        index.insert(package, nodes.len());
        nodes.push(node);
    }

    let (groups, framed) = packages_of(model, &nodes);
    let drawn = |package| drawn_as(package, &index, (&groups, &framed));
    let spots = loose.packages.into_iter();
    for (at, second, (held, frame)) in
        spots.filter_map(|(at, second, package)| Some((at, second, drawn(package)?)))
    {
        let edge = &mut edges[at];
        match second {
            false => (edge.from, edge.frames.0) = (held, frame),
            true => (edge.to, edge.frames.1) = (held, frame),
        }
    }
    imports_of(
        model,
        &scope,
        imports,
        &index,
        (&groups, &framed),
        &mut edges,
    );

    Diagram {
        nodes,
        edges,
        groups,
        lanes: Vec::new(),
        not_drawn: loose.not_drawn,
    }
}

/// What an element of a general view is drawn as: a box, or a frame and a
/// box inside it for whoever follows only boxes.
fn drawn_as(
    element: ElementId,
    index: &HashMap<ElementId, usize>,
    (groups, framed): (&[Group], &[ElementId]),
) -> Option<(usize, Option<usize>)> {
    if let Some(&at) = index.get(&element) {
        return Some((at, None));
    }
    let frame = framed.iter().position(|&package| package == element)?;
    let held = groups[frame..]
        .iter()
        .enumerate()
        .take_while(|(below, group)| *below == 0 || group.depth > groups[frame].depth)
        .find_map(|(_, group)| group.nodes.first().copied())?;
    Some((held, Some(frame)))
}

/// The imports and the exposes written in `scope`, each as the dashed
/// arrow from the namespace that owns it to what it brings in.
///
/// `import`, `top-level-import` and `recursive-import` run `&namespace-node`
/// to `&namespace-node`, and `expose-r` and its two twins `&view` to
/// `&element`. A namespace is drawn as a box where it is a type and as a
/// frame where it is a package, so either end may be either; an end that
/// is neither -- the standard library, a package nothing drawn is in --
/// leaves no line to draw.
fn imports_of(
    model: &Model,
    scope: &[ElementId],
    imports: &HashMap<ElementId, ElementId>,
    index: &HashMap<ElementId, usize>,
    (groups, framed): (&[Group], &[ElementId]),
    edges: &mut Vec<Edge>,
) {
    let drawn_as = |element| drawn_as(element, index, (groups, framed));
    for &id in scope {
        let kind = model.kind(id);
        if !kind.is_a(ElementKind::Import) {
            continue;
        }
        let stored = || {
            let said = ["importedNamespace", "importedMembership"]
                .iter()
                .find_map(|property| model.maybe(id, property).and_then(Value::as_id))?;
            // an imported membership stands for the member it holds
            match model.kind(said).is_a(ElementKind::Membership) {
                true => model.maybe(said, "memberElement").and_then(Value::as_id),
                false => Some(said),
            }
        };
        let Some(target) = imports.get(&id).copied().or_else(stored) else {
            continue;
        };
        let (Some(owner), Some(to)) = (model.owner(id), drawn_as(target)) else {
            continue;
        };
        let Some(from) = drawn_as(owner) else {
            continue;
        };
        if from == to {
            continue;
        }
        let exposes = matches!(
            kind,
            ElementKind::MembershipExpose | ElementKind::NamespaceExpose
        );
        // `'«' VisibilityIndicator? 'import' '»'`, then `*` where it is
        // the members that are imported and `**` where it is everything
        // under them as well
        let reach = if model.flag(id, "isRecursive") {
            "**"
        } else if kind.is_a(ElementKind::NamespaceImport) {
            "*"
        } else {
            ""
        };
        let label = match (exposes, model.member_visibility(id)) {
            (true, _) => format!("\u{ab}expose\u{bb}{reach}"),
            (false, visibility) => {
                let word = visibility.map_or("", |it| it.keyword());
                format!(
                    "\u{ab}{}\u{bb}{reach}",
                    format!("{word} import").trim_start()
                )
            }
        };
        let edge = Edge {
            from: from.0,
            to: to.0,
            relation: if exposes {
                Relation::Expose
            } else {
                Relation::Import
            },
            roles: (None, None),
            frames: (from.1, to.1),
            inside: (None, None),
            ends: (None, None),
            label: Some(label),
        };
        if !edges.contains(&edge) {
            edges.push(edge);
        }
    }
}

/// Whether a usage gets a box of its own in a definition diagram, given
/// the boxes there already are.
///
/// One declared outside any type does, whatever kind of usage it is: it
/// is a member of a package, and there is no box whose compartment could
/// list it.
///
/// One a drawn type owns may be either -- the notation lets a feature be a
/// line of its owner's compartment or a node joined to its owner -- and is
/// a node where there is something to join it to or something for it to
/// hold: where what defines it has a box, or where it declares something
/// of its own. `composite-feature-membership` and its hollow twin run
/// from `&type-node` to `&usage-node`, and `portion-relationship` to a
/// `timeslice-or-snapshot-node`, so a diamond has a usage to end on and
/// never the definition that types it; that definition is reached from
/// the usage, by the line that says it is defined by it.
///
/// One that only says what it is, typed by nothing drawn, stays the line
/// its owner's compartment says it in, and so does every feature of the
/// standard library. So does a member with a role of
/// its own -- a subject, an actor, a variant, an `entry` action -- which
/// is no feature membership and has its own compartment.
fn is_usage_node(model: &Model, usage: ElementId, index: &HashMap<ElementId, usize>) -> bool {
    let Some(owner) = model.owner(usage) else {
        return false;
    };
    // `usage-node =| attribute | enumeration | occurrence | item |
    // port-usage | ...`: a usage of any kind is a node of the view. What
    // relates two others is the line between them, and a metadata usage
    // the note on what it annotates.
    let kind = model.kind(usage);
    // (`usage-node` has no bare reference in it: `in pin : PinNumber` is
    // a parameter, on the border and in its compartment)
    let node = kind.is_a(ElementKind::Usage)
        && kind != ElementKind::ReferenceUsage
        && !kind.is_a(ElementKind::ConnectorAsUsage)
        && !kind.is_a(ElementKind::TransitionUsage)
        && !kind.is_a(ElementKind::SatisfyRequirementUsage)
        && !kind.is_a(ElementKind::MetadataFeature);
    // (a file that writes no `package` has its members in the namespace
    // at the root of it, which is no type either)
    let holder = model.kind(owner);
    let packaged = node && holder.is_a(ElementKind::Namespace) && !holder.is_a(ElementKind::Type);
    // what a drawn type owns as a feature of it, and nothing a keyworded
    // line already joins to it (`perform action a : A;`)
    //
    // And nothing the standard library declares: drawn at all, it is
    // drawn whole -- a document that carries it, read back -- and a node
    // for each of its two thousand typed features is a page nobody can
    // read and an hour to lay out. Its definitions keep their lines.
    let featured = node
        && !library_feature(model, usage)
        && index.contains_key(&owner)
        && model.member_role(usage).is_none()
        && !model.flag(usage, "isEnd")
        && annotation_relation(model, usage).is_none();
    let defined = featured
        && feature_membership(model, usage).is_some()
        && model
            .types_of(usage)
            .any(|ty| index.contains_key(&original_port(model, ty)));
    if defined {
        return true;
    }
    // `timeslice-or-snapshot-node` is a usage node whatever it is a
    // portion of: `snapshot delivered { ... }` is a plain occurrence, and
    // what it says of its moment has no other box to be written in
    if !is_box(model, usage) && portion_kind(model, usage).is_none() && !packaged {
        return false;
    }
    if !model.kind(owner).is_a(ElementKind::Type) {
        return true;
    }
    index.contains_key(&owner)
        && model.member_role(usage).is_none()
        && !features_of(model, usage).is_empty()
}

/// `snapshot` or `timeslice` for a portion, and nothing for what is not
/// one -- which is an answer and not a missing property.
fn portion_kind(model: &Model, usage: ElementId) -> Option<&'static str> {
    match model.maybe(usage, "portionKind") {
        Some(Value::EnumLit("snapshot")) => Some("snapshot"),
        Some(Value::EnumLit("timeslice")) => Some("timeslice"),
        _ => None,
    }
}

/// What a usage's box is called in a definition diagram.
///
/// `plug : PlugHead` where nothing else says what defines it, and `plug`
/// where the line to `PlugHead` does: the box and the line would say the
/// same thing twice. Likewise `ukCharger` beside the `charger` it subsets,
/// rather than named for a type neither of them wrote.
fn usage_label(
    model: &Model,
    usage: ElementId,
    name: &str,
    index: &HashMap<ElementId, usize>,
) -> String {
    let mut declared = model.types_of(usage).peekable();
    let drawn = if declared.peek().is_some() {
        declared.all(|ty| index.contains_key(&original_port(model, ty)))
    } else {
        model.owned(usage).iter().any(|&rel| {
            let names = match model.kind(rel) {
                ElementKind::Subsetting => "subsettedFeature",
                ElementKind::Redefinition => "redefinedFeature",
                _ => return false,
            };
            model
                .maybe(rel, names)
                .and_then(Value::as_id)
                .is_some_and(|target| index.contains_key(&target))
        })
    };
    // what it references is the `reference-subsetting` line where that
    // has a box to reach, and part of the declaration where it has not
    let referenced = declared_reference(model, usage)
        .filter(|_| referenced_feature(model, usage).is_some_and(|to| !index.contains_key(&to)));
    let typed = declared_type(model, usage).filter(|_| !drawn);
    let mut label = declared_label(model, usage, name, typed, referenced);
    // `usage-name-with-alias` is the `UsageDeclaration`; the value a
    // compartment line would end in (`usage-cp = usageDeclaration
    // ValuePart?`) is kept beside it, or a feature drawn as a node would
    // say less than the same feature listed
    if let Some(value) = value_of(model, usage) {
        label.push_str(&value);
    }
    label
}

/// How a feature belongs to what owns it: a portion of it, a part it is
/// made of, or something it refers to.
///
/// Asked of every member, so both are properties the member may not have
/// at all -- a comment is neither a portion nor composite, and that is an
/// answer rather than a gap. `isComposite` keeps three cases: written
/// false is a reference, unwritten is nothing to draw.
fn feature_membership(model: &Model, feature: ElementId) -> Option<Relation> {
    if model.flag(feature, "isPortion") {
        return Some(Relation::Portion);
    }
    match model.maybe(feature, "isComposite") {
        Some(&Value::Bool(true)) => Some(Relation::Composition),
        Some(&Value::Bool(false)) => Some(Relation::Reference),
        _ => None,
    }
}

/// The packages the drawn definitions belong to, as frames to draw round
/// them, and the package each frame is drawn for.
///
/// `package-node` holds a `general-view` of what the package contains, so
/// a definition is drawn inside the package that owns it. A sub-package
/// counts its enclosing ones as depth and holds only what it owns
/// directly; a package whose members are all sub-packages still gets a
/// frame.
fn packages_of(model: &Model, nodes: &[Node]) -> (Vec<Group>, Vec<ElementId>) {
    let mut groups: Vec<Group> = Vec::new();
    // what each group is a frame for, so the same package is found again
    let mut framed: Vec<ElementId> = Vec::new();
    for (at, node) in nodes.iter().enumerate() {
        let chain = enclosing_packages(model, node.id);
        let Some(&(innermost, _)) = chain.last() else {
            continue;
        };
        for (depth, &(package, name)) in chain.iter().enumerate() {
            if framed.contains(&package) {
                continue;
            }
            // a package is drawn inside the one that encloses it, so it is
            // kept after that one and after everything already within it
            let position = depth
                .checked_sub(1)
                .and_then(|up| framed.iter().position(|&seen| seen == chain[up].0))
                .map_or(groups.len(), |above| {
                    above
                        + 1
                        + groups[above + 1..]
                            .iter()
                            .take_while(|group| group.depth > depth - 1)
                            .count()
                });
            groups.insert(
                position,
                Group {
                    name: name.to_string(),
                    depth,
                    nodes: Vec::new(),
                },
            );
            framed.insert(position, package);
        }
        let holder = framed
            .iter()
            .position(|&seen| seen == innermost)
            .expect("the chain's own packages were just made sure of");
        groups[holder].nodes.push(at);
    }
    (groups, framed)
}

/// The named packages above an element, outermost first.
///
/// A file's synthetic root and the anonymous wrappers a statement parses
/// into are packages that nothing can be said to be inside of, so a
/// package has to be named to hold anything.
fn enclosing_packages(model: &Model, element: ElementId) -> Vec<(ElementId, &str)> {
    let mut chain = Vec::new();
    let mut above = model.owner(element);
    while let Some(current) = above {
        if model.kind(current).is_a(ElementKind::Package) {
            if let Some(name) = model.name(current) {
                chain.push((current, name));
            }
        }
        above = model.owner(current);
    }
    chain.reverse();
    chain
}

/// The internal structure of one definition: a box per part, state or
/// action it is composed of, and an edge per connection or transition
/// declared between two of them.
///
/// The same shape serves a `part def`, a `state def` and an `action def`,
/// because all three are children of the definition related by a two-ended
/// statement. A line with an end that leaves the definition is not
/// drawn, and is listed in [`Diagram::not_drawn`].
pub fn interconnection_diagram(model: &Model, definition: ElementId) -> Diagram {
    let mut nodes: Vec<Node> = Vec::new();
    let mut index: HashMap<ElementId, usize> = HashMap::new();
    let members = assembled_from(model, definition);

    let mut drawn: HashMap<&str, usize> = HashMap::new();
    // `part k2 :>> k;` redeclares `k` under another name, and the nearer
    // one comes first: one box stands for both, as it does for a part
    // redeclared under its own name below
    let redefiners: HashMap<ElementId, ElementId> = members
        .iter()
        .flat_map(|&member| redefined(model, member).map(move |gone| (gone, member)))
        .collect();
    for &child in &members {
        if !is_box(model, child) && !is_held(model, child) {
            continue;
        }
        if let Some(&at) = redefiners.get(&child).and_then(|by| index.get(by)) {
            index.insert(child, at);
            continue;
        }
        // `if c { ... }` is a node whether or not it was given a name:
        // `if-else-action-node` and the two loop nodes carry the keyword
        // that says what they are, and `usage-name-with-alias` may be
        // empty
        let anonymous = matches!(
            model.kind(child),
            ElementKind::IfActionUsage
                | ElementKind::WhileLoopActionUsage
                | ElementKind::ForLoopActionUsage
        ) || unnamed_step_of_the_flow(model, definition, child);
        // `state-transition-node =| entry-action | do-action | exit-action`:
        // each is a node of the view, `entry-action-name-comp` over a
        // `state-subaction-body` that is `state-subaction-declaration?
        // ('{' ActionBodyItem* '}')?` -- the send, the accept or the
        // assignment written in place, which has no name to be a node by
        // and is the whole of what the node says. A bare `entry;` is
        // still the dot the machine starts from.
        let in_place = matches!(
            model.member_role(child),
            Some(Role::Entry | Role::Do | Role::Exit)
        ) && model.owner(child) == Some(definition)
            && model.effective_name(child).is_none()
            && model.kind(child) != ElementKind::ActionUsage;
        let Some(name) = model
            .effective_name(child)
            .or((anonymous || in_place).then_some(""))
        else {
            continue;
        };
        // A specialization that redeclares an inherited part names it
        // again, and the nearer one comes first. One box stands for
        // both, and both reach it: what the supertype connects is
        // written in terms of the part it declared. Two nameless nodes
        // are two nodes, though.
        if !name.is_empty() {
            if let Some(&at) = drawn.get(name) {
                index.insert(child, at);
                continue;
            }
            drawn.insert(name, nodes.len());
        }
        // a part is read as `role : Type`, unlike a definition's bare name
        let label = if in_place {
            effect_label(model, child)
        } else {
            // `usage-name-with-alias = '^'? UsageDeclaration ...`: what the
            // view holds because a supertype or the usage's definition
            // declares it is marked inherited, as the boxes nested a
            // level in are -- the standard's `«part» ^part1 : PartDef1`
            let own = name.is_empty()
                || model.owner(child) == Some(definition)
                || model
                    .owner(child)
                    .is_some_and(|owner| body_parameters(model, definition).contains(&owner));
            let inherited = if own { "" } else { "^" };
            format!("{inherited}{}", box_label(model, child, name))
        };
        let children = nested_parts(model, child);
        let links = links_between(model, child, &children);
        let mut features = features_with_type(model, child);
        // what an action written in place does is already its label
        if in_place {
            features.retain(|(label, _)| *label != EXPRESSION);
        }
        // whatever became a box inside is not also a compartment line
        let nested: HashSet<String> = children
            .iter()
            .filter_map(|child| model.effective_name(child.id))
            .map(spelled)
            .collect();
        features.retain(|(_, feature)| !nested.contains(&feature.name));
        index.insert(child, nodes.len());
        nodes.push(Node {
            id: child,
            keyword: box_keyword(model, child),
            compartments: into_compartments(&label, features),
            name: label,
            is_abstract: is_abstract(model, child),
            rounded: model.kind(child).is_a(ElementKind::Usage),
            dashed: written_ref(model, child),
            shape: shape_of(model.kind(child)),
            children,
            links,
            heading: None,
            doors: 0,
        });
    }

    // which part drawn inside each box an end may run on to
    let within: Vec<HashMap<ElementId, usize>> = nodes
        .iter()
        .map(|node| boxes_inside(model, node.id, &node.children))
        .collect();
    let mut edges = Vec::new();
    specializations_of(model, &members, &index, &mut edges);
    // `action A1; then J;` continues from whatever came before it, so a
    // succession that names only where it goes needs its source remembered
    let mut previous: Option<usize> = None;
    // An `entry` on its own is one action however many successions leave
    // it -- `entry; if x > 0 then a; if x <= 0 then b;` -- and
    // `state-transition-node` is one node per action, so the dot it is
    // drawn as is made once and every one of them leaves it.
    let mut entry: Option<usize> = None;
    let mut ends_of_flow = EndsOfFlow::default();
    let mut loose = Loose::default();
    for &child in &members {
        // (an item declared among the steps is no step, nor a parameter)
        let step = is_box(model, child) || model.kind(child) == ElementKind::OccurrenceUsage;
        if let Some(&at) = index.get(&child).filter(|_| step) {
            previous = Some(at);
        }
        if model.kind(child).is_a(ElementKind::SatisfyRequirementUsage) {
            push_satisfaction(model, child, &index, &mut edges);
            continue;
        }

        let ends = connector_ends(model, child);
        // what a statement of the model's own leaves out of the drawing
        let dropped = || {
            let kind = model.kind(child);
            let ends: Vec<String> = ends
                .iter()
                .map(|end| {
                    let chain = [&[end.target][..], &end.beyond[..]].concat();
                    path(model, &chain)
                })
                .collect();
            (kind.is_a(ElementKind::Connector) || kind.is_a(ElementKind::TransitionUsage))
                .then(|| format!("{} {}", keyword(kind), ends.join(" to ")))
                .filter(|_| !library_feature(model, child))
        };
        // `then J;` names only where the flow goes. Its source is whatever
        // stands before it, and when nothing does -- `entry; then off;` --
        // it is the filled circle a machine starts at.
        if let [only] = &ends[..] {
            if matches!(
                model.kind(child),
                ElementKind::SuccessionAsUsage | ElementKind::Succession
            ) {
                let to = index
                    .get(&only.target)
                    .copied()
                    .or_else(|| ends_of_flow.at(model, &members, only.target, true, &mut nodes));
                if let Some(to) = to {
                    let from = previous.or(entry).unwrap_or_else(|| {
                        nodes.push(initial_node(child));
                        nodes.len() - 1
                    });
                    if previous.is_none() {
                        entry = Some(from);
                    }
                    if from != to {
                        edges.push(Edge {
                            from,
                            to,
                            relation: flow_relation(model, child),
                            roles: (None, None),
                            frames: (None, None),
                            inside: (None, None),
                            ends: (None, None),
                            label: None,
                        });
                    }
                    // `previous` stays where it was: a succession is no
                    // occurrence, so the next `then` leaves the same
                    // place this one did (SysML 7.17.4)
                }
            }
            continue;
        }
        let relation = flow_relation(model, child);
        let directed = matches!(
            relation,
            Relation::Transition | Relation::Succession | Relation::StateSuccession
        );
        // `n-ary-connection = n-ary-connection-dot n-ary-segment+`: three
        // or more ends meet at a dot, with one segment running out to
        // each. Fanning them out from whichever end was written first
        // would say that end relates the others, which is not what an
        // n-ary connection means.
        if ends.len() > 2 && !directed {
            for end in &ends {
                if index.contains_key(&end.target) {
                    continue;
                }
                match ends_of_flow.at(model, &members, end.target, false, &mut nodes) {
                    Some(at) => drop(index.insert(end.target, at)),
                    None => loose.not_drawn.extend(dropped()),
                }
            }
            push_n_ary(
                model, child, &ends, &index, relation, &mut nodes, &mut edges,
            );
            continue;
        }
        let Some((first, rest)) = ends.split_first() else {
            continue;
        };
        let from = match index
            .get(&first.target)
            .copied()
            .or_else(|| ends_of_flow.at(model, &members, first.target, directed, &mut nodes))
        {
            Some(at) => at,
            // `entry; then off;` runs from the empty action an `entry`
            // on its own declares. That action is the filled circle a
            // machine starts at rather than a box of its own.
            None if model.member_role(first.target) == Some(Role::Entry) => *entry
                .get_or_insert_with(|| {
                    nodes.push(initial_node(child));
                    nodes.len() - 1
                }),
            None => {
                loose.not_drawn.extend(dropped());
                continue;
            }
        };
        for second in rest {
            let Some(to) = index
                .get(&second.target)
                .copied()
                .or_else(|| ends_of_flow.at(model, &members, second.target, directed, &mut nodes))
            else {
                loose.not_drawn.extend(dropped());
                continue;
            };
            // A state that handles an event and stays where it is is the
            // commonest transition there is, and dropping it said the event
            // was never handled. Anything else joining a box to itself is
            // a box standing for two declarations that redefine one
            // another, which is no line to draw.
            let mut inside = (
                part_inside(&within, from, first, directed),
                part_inside(&within, to, second, directed),
            );
            // two ends in one box are joined there, however far into its
            // parts each of them reaches
            if from == to && !directed {
                inside = (
                    deep_inside(model, &within, from, first),
                    deep_inside(model, &within, to, second),
                );
            }
            let child_of = |end: &Option<Inside>| end.as_ref().map(|it| it.child);
            if from == to
                && child_of(&inside.0) == child_of(&inside.1)
                && !model.kind(child).is_a(ElementKind::TransitionUsage)
            {
                loose.not_drawn.extend(dropped());
                continue;
            }
            // `off_to_on / send action`, after the UML convention of
            // naming the step and then what it does
            let label = connector_label(model, child, relation);
            // a transition names its states twice over; only a
            // connection's port labels add anything
            let roles = match directed {
                true => (None, None),
                false => (end_role(first), end_role(second)),
            };
            // between two parts of the box it is a line of the box's own,
            // as one written inside it would be
            if let (true, Some(one), Some(other)) = (from == to, &inside.0, &inside.1) {
                nodes[from].links.push(Edge {
                    from: one.child,
                    to: other.child,
                    relation,
                    roles,
                    frames: (None, None),
                    inside: (None, None),
                    ends: (one.port.clone(), other.port.clone()),
                    label,
                });
                continue;
            }
            // an end that runs on to the part itself names no feature of
            // the box round it
            let ends = match directed {
                true => (None, None),
                false => (
                    rolename(model, first).filter(|_| inside.0.is_none()),
                    rolename(model, second).filter(|_| inside.1.is_none()),
                ),
            };
            edges.push(Edge {
                from,
                to,
                relation,
                roles,
                frames: (None, None),
                inside,
                ends,
                label,
            });
        }
    }
    for &at in ends_of_flow.features.values() {
        index.insert(nodes[at].id, at);
    }
    edges.extend(across_borders(model, &nodes, &index, &within));
    for (at, node) in nodes.iter_mut().enumerate() {
        node.doors = edges
            .iter()
            .filter(|edge| {
                (edge.from == at && edge.inside.0.is_some())
                    || (edge.to == at && edge.inside.1.is_some())
            })
            .count();
    }
    // a `part big :> engine` whose `engine` is not one of the boxes says
    // it in words, the same way a definition does
    let performed = performers(model);
    say_who_satisfies(model, &mut nodes, &index);
    for node in &mut nodes {
        // the lane a node is drawn in is headed by the first performer,
        // so the compartment only has something left to say when there
        // is more than one
        let lines = performed_by(&performed, node.id);
        if lines.len() > 1 {
            node.compartments.push(Compartment {
                label: "performed by",
                lines,
            });
        }
        let lines = unlisted_relationships(model, node.id, &index);
        if !lines.is_empty() {
            node.compartments.push(Compartment {
                label: "relationships",
                lines,
            });
        }
    }
    // A definition assembled from nothing still has a boundary, and what
    // sits on that boundary is what this view is read for: the ports a
    // part is reached through. Drawn as itself it says that much, where
    // an empty canvas says nothing at all.
    if nodes.is_empty() {
        if let Some(name) = model.name(definition) {
            let mut compartments = into_compartments(name, features_of(model, definition));
            // only where there is something on the boundary to show: a
            // definition with nothing inside and nothing on it either is
            // a page with nothing on it, and saying so is the answer
            if compartments
                .iter()
                .any(|compartment| matches!(compartment.label, "ports" | "parameters"))
            {
                // the boundary is a box like any other, and what it
                // relates to that is not on the canvas is said in words
                // there as it is on the rest
                let lines = unlisted_relationships(model, definition, &index);
                if !lines.is_empty() {
                    compartments.push(Compartment {
                        label: "relationships",
                        lines,
                    });
                }
                nodes.push(Node {
                    id: definition,
                    name: identified(model, definition, name),
                    keyword: box_keyword(model, definition),
                    compartments,
                    is_abstract: is_abstract(model, definition),
                    rounded: model.kind(definition).is_a(ElementKind::Usage),
                    dashed: false,
                    shape: Shape::Box,
                    children: Vec::new(),
                    links: Vec::new(),
                    heading: None,
                    doors: 0,
                });
            }
        }
    }
    // `interconnection-view` holds `(dependencies-and-annotations-element)*`
    // as a general view does: a comment written in the definition about
    // one of its parts, or inside one of them, is a note of this view.
    // One about the definition itself is about the page and has no box to
    // be joined to. So are the dependencies between the parts, written in
    // the definition or beside it.
    let place = |id: ElementId| match index.get(&id) {
        Some(&at) => Some(Spot::Box(at, None)),
        // a part two boxes are each drawn with is neither one's
        None => {
            let mut held = within.iter().enumerate().filter_map(|(at, parts)| {
                let child = *parts.get(&id)?;
                Some(Spot::Box(at, Some(Inside { child, port: None })))
            });
            held.next().filter(|_| held.next().is_none())
        }
    };
    let spots = (&index, &place as Place);
    for scope in nesting_owners(model, definition)
        .into_iter()
        .chain(members.iter().copied())
    {
        dependencies_of(model, scope, &place, &mut nodes, &mut edges, &mut loose);
        notes_of(model, scope, spots, &mut nodes, &mut edges, &mut loose);
    }
    // (what is written beside the definition is mostly not about it, and is
    // no loss to its view)
    if let Some(beside) = model.owner(definition) {
        let mut apart = Loose::default();
        dependencies_of(model, beside, &place, &mut nodes, &mut edges, &mut apart);
    }
    // `perform-actions-swimlanes = (swimlane)*`: the view is partitioned
    // by who carries each node out, in the order the performers first
    // take part. What nothing says a performer for is in no lane.
    let mut lanes: Vec<Lane> = Vec::new();
    for (at, node) in nodes.iter().enumerate() {
        let Some(name) = performed.get(&node.id).and_then(|by| by.first()) else {
            continue;
        };
        match lanes.iter_mut().find(|lane| &lane.name == name) {
            Some(lane) => lane.nodes.push(at),
            None => lanes.push(Lane {
                name: name.clone(),
                nodes: vec![at],
            }),
        }
    }

    Diagram {
        nodes,
        edges,
        groups: Vec::new(),
        lanes,
        not_drawn: loose.not_drawn,
    }
}

/// The part drawn inside the box `at` that an end runs on to: the `c` of
/// `transition first a then b.c;`, and the `x` of `connect a.x to b;`,
/// which is a box of its own and no port of `a`.
///
/// A chain that goes on past the part -- `connect a.x.p to b` -- names
/// something deeper than is drawn. A connection stands a proxy in for that
/// on the border; what is left or entered by a transition or a succession
/// is a state or a step, and the nearest one drawn is the one that holds it.
fn part_inside(
    within: &[HashMap<ElementId, usize>],
    at: usize,
    end: &End,
    directed: bool,
) -> Option<Inside> {
    let (next, deeper) = end.beyond.split_first()?;
    if !deeper.is_empty() && !directed {
        return None;
    }
    let child = *within.get(at)?.get(next)?;
    Some(Inside { child, port: None })
}

/// [`part_inside`], of an end that may reach past the part: what it reaches
/// there is a port of it.
fn deep_inside(
    model: &Model,
    within: &[HashMap<ElementId, usize>],
    at: usize,
    end: &End,
) -> Option<Inside> {
    let (next, deeper) = end.beyond.split_first()?;
    let child = *within.get(at)?.get(next)?;
    let port = (!deeper.is_empty()).then(|| path(model, deeper));
    Some(Inside { child, port })
}

/// The lines a box declares between a part drawn inside it and something
/// that is not: a state beside it, the box itself, or a port on its border.
///
/// `transition first d then a;` inside a composite state leaves the state
/// `d` for one its own view does not hold, and `bind o = x.p;` hands a
/// port on to a part's. Both ends are on the canvas, so the line is too;
/// `links_between` draws only what joins two parts of one box.
fn across_borders(
    model: &Model,
    nodes: &[Node],
    index: &HashMap<ElementId, usize>,
    within: &[HashMap<ElementId, usize>],
) -> Vec<Edge> {
    let mut edges = Vec::new();
    for (at, (node, parts)) in nodes.iter().zip(within).enumerate() {
        if node.children.is_empty() {
            continue;
        }
        let on_border = |target: ElementId| {
            let name = spelled(model.effective_name(target)?);
            node.compartments
                .iter()
                .filter(|held| matches!(held.label, "ports" | "parameters"))
                .flat_map(|held| &held.lines)
                .any(|line| line.name == name)
                .then_some(name)
        };
        let owners = nesting_owners(model, node.id);
        for child in owners.iter().flat_map(|&owner| model.owned(owner)) {
            if model.flag(*child, "isImplied") {
                continue;
            }
            let ends = connector_ends(model, *child);
            let [first, second] = &ends[..] else { continue };
            let relation = flow_relation(model, *child);
            let directed = matches!(
                relation,
                Relation::Transition | Relation::Succession | Relation::StateSuccession
            );
            // which box an end is on, the part inside it, and what it is
            // of that box
            let resolve = |end: &End| -> Option<(usize, Option<Inside>, Option<String>)> {
                let role = rolename(model, end).filter(|_| !directed);
                if let Some(&part) = parts.get(&end.target) {
                    let inside = Inside {
                        child: part,
                        port: role,
                    };
                    return Some((at, Some(inside), None));
                }
                let owned = model
                    .owner(end.target)
                    .is_some_and(|owner| owners.contains(&owner));
                if let Some(name) = on_border(end.target).filter(|_| owned && end.beyond.is_empty())
                {
                    return Some((at, None, Some(name)));
                }
                let other = *index.get(&end.target)?;
                let inside = part_inside(within, other, end, directed);
                let role = role.filter(|_| inside.is_none());
                Some((other, inside, role))
            };
            let (Some(one), Some(other)) = (resolve(first), resolve(second)) else {
                continue;
            };
            let here =
                |end: &(usize, Option<Inside>, Option<String>)| end.0 == at && end.1.is_some();
            if here(&one) == here(&other) {
                continue;
            }
            edges.push(Edge {
                from: one.0,
                to: other.0,
                relation,
                roles: match directed {
                    true => (None, None),
                    false => (end_role(first), end_role(second)),
                },
                frames: (None, None),
                inside: (one.1, other.1),
                ends: (one.2, other.2),
                label: connector_label(model, *child, relation),
            });
        }
    }
    edges
}

/// Which line the standard draws for a two-ended statement.
///
/// The specification gives each its own notation -- clauses 8.2.3.13 to
/// 8.2.3.16 -- and drawing them all as one plain line loses what the
/// source said: that `a` is *bound* to `b`, or *allocated* to it, rather
/// than merely wired to it.
pub(crate) fn connector_relation(model: &Model, connector: ElementId) -> Relation {
    match model.kind(connector) {
        ElementKind::BindingConnector | ElementKind::BindingConnectorAsUsage => Relation::Binding,
        ElementKind::InterfaceUsage => Relation::Interface,
        ElementKind::AllocationUsage => Relation::Allocation,
        // KerML writes the same three without the usage around them --
        // `succession a then b;` in a `.kerml` file is a `Succession` --
        // and they mean what the SysML ones do
        ElementKind::SuccessionFlowUsage | ElementKind::SuccessionFlow => Relation::SuccessionFlow,
        // A message has no metaclass of its own: `Message : FlowUsage =
        // ... { isAbstract = true }` is how the standard writes one, so
        // the flag is what tells it from a flow.
        ElementKind::FlowUsage => match model.get(connector, "isAbstract") {
            Some(&Value::Bool(true)) => Relation::Message,
            _ => Relation::Flow,
        },
        ElementKind::Flow => Relation::Flow,
        ElementKind::SuccessionAsUsage | ElementKind::Succession => Relation::Succession,
        kind if kind.is_a(ElementKind::TransitionUsage) => Relation::Transition,
        _ => Relation::Connection,
    }
}

/// [`connector_relation`], as the view the statement is declared in draws
/// it.
///
/// A flow of actions has no `transition` edge: `first a if g then b;` and
/// the branches out of a `decide` are `aflow-succession` with a
/// `guard-expression`, or `else-branch`, both dashed. A state transition
/// view has `transition` for those and `st-succession` for a succession,
/// which every state figure of the standard draws plain.
fn flow_relation(model: &Model, connector: ElementId) -> Relation {
    let among_states = model.owner(connector).is_some_and(|owner| {
        model.kind(owner).is_a(ElementKind::StateDefinition)
            || model.kind(owner).is_a(ElementKind::StateUsage)
    });
    match connector_relation(model, connector) {
        Relation::Succession if among_states => Relation::StateSuccession,
        Relation::Transition if !among_states => Relation::Succession,
        relation => relation,
    }
}

/// Draw an n-ary connection the way the standard does: a dot carrying the
/// connection's own name, and a segment out to each end it names.
///
/// A dot with fewer than two segments joins nothing, so it is only drawn
/// once the ends that landed in the diagram are known.
fn push_n_ary(
    model: &Model,
    connector: ElementId,
    ends: &[End],
    index: &HashMap<ElementId, usize>,
    relation: Relation,
    nodes: &mut Vec<Node>,
    edges: &mut Vec<Edge>,
) {
    let landed: Vec<&End> = ends
        .iter()
        .filter(|end| index.contains_key(&end.target))
        .collect();
    if landed.len() < 2 {
        return;
    }
    let dot = nodes.len();
    nodes.push(Node {
        id: connector,
        // `cdot-label`, read beside the dot
        name: model.name(connector).unwrap_or_default().to_string(),
        keyword: String::new(),
        compartments: Vec::new(),
        is_abstract: false,
        rounded: false,
        dashed: false,
        shape: Shape::ConnectionDot,
        children: Vec::new(),
        links: Vec::new(),
        heading: None,
        doors: 0,
    });
    for end in landed {
        edges.push(Edge {
            from: dot,
            to: index[&end.target],
            relation,
            roles: (None, end_role(end)),
            frames: (None, None),
            inside: (None, None),
            ends: (None, rolename(model, end)),
            label: None,
        });
    }
}

/// The feature of the box one end of a line attaches to, and nothing at
/// all when that feature is the box itself. `allocate tank to eng`
/// attaches to the whole of `tank`, and a square labelled `tank` on the
/// box already labelled `tank` says nothing twice.
fn rolename(model: &Model, end: &End) -> Option<String> {
    let target = model.effective_name(end.target).map(spelled);
    let named = !end.role.is_empty() && target.as_ref() != Some(&end.role);
    named.then(|| end.role.clone())
}

/// What the connection's own end says of itself, written where the line
/// ends: `connection-graphical` sets `rolename` there with `multiplicity`
/// and `c-adornment` beside it, and `rolename = Identification?` is the
/// end's own name -- the `src` of `connect src ::> a to dst ::> b` --
/// rather than the feature it reaches. An end that declares neither a
/// name nor anything after one writes nothing.
fn end_role(end: &End) -> Option<String> {
    // an end declared with a type lends its name to the line already
    let name = end.name.as_deref().map(spelled);
    let name = name.filter(|name| *name != end.role).unwrap_or_default();
    let written = format!("{name}{}", end.adornment);
    let written = written.trim();
    (!written.is_empty()).then(|| written.to_string())
}

/// What the standard writes on a two-ended line.
///
/// Every one of these comes from the production that draws it --
/// `binding-connection` writes `=`, `allocate-relationship` writes
/// `«allocate»`, a flow writes what it carries -- and without them one
/// plain line would stand for six different statements.
pub(crate) fn connector_label(
    model: &Model,
    child: ElementId,
    relation: Relation,
) -> Option<String> {
    let written = match relation {
        Relation::Transition => return transition_label(model, child),
        Relation::Binding => "=".to_string(),
        Relation::Interface => keyworded("interface", model.name(child)),
        Relation::Allocation => keyworded("allocate", model.name(child)),
        Relation::SuccessionFlow => {
            let carried = carries(model, child);
            keyworded("succession flow", carried.as_deref())
        }
        // a flow and a message write what they carry and nothing else
        Relation::Flow | Relation::Message => carries(model, child)?,
        // `aflow-succession` carries the `guard-expression` of `first a if
        // g then b;`, and `else-branch` the word
        Relation::Succession if model.kind(child).is_a(ElementKind::TransitionUsage) => {
            return transition_label(model, child)
        }
        // `succession S first A1 then A2;` is named so it can be referred
        // to, and the line is the only place the drawing has to say so
        Relation::Succession | Relation::StateSuccession => model.name(child)?.to_string(),
        // `connection-label = UsageDeclaration`, which the standard's
        // table writes `«connection» connection1 : ConnectionDef1`. A
        // bare `connect a to b;` declares nothing to write.
        Relation::Connection if model.kind(child).is_a(ElementKind::ConnectionUsage) => {
            let declared = match (model.name(child), declared_type(model, child)) {
                (Some(name), Some(ty)) => format!("{} : {ty}", spelled(name)),
                (Some(name), None) => spelled(name),
                (None, Some(ty)) => format!(": {ty}"),
                (None, None) => return None,
            };
            keyworded("connection", Some(&declared))
        }
        _ => return None,
    };
    Some(written)
}

/// `«keyword»`, and the name after it when the statement was given one.
fn keyworded(keyword: &str, name: Option<&str>) -> String {
    match name {
        Some(name) => format!("\u{ab}{keyword}\u{bb} {name}"),
        None => format!("\u{ab}{keyword}\u{bb}"),
    }
}

/// What a flow carries, as `flow-label` writes it: `UsageDeclaration? ('of'
/// FlowPayloadFeatureMember)?`. A flow whose payload went unread is one
/// that appears to carry nothing.
fn carries(model: &Model, flow: ElementId) -> Option<String> {
    let payload = model
        .owned(flow)
        .iter()
        .find(|&&owned| model.kind(owned) == ElementKind::PayloadFeature)
        .and_then(|&owned| payload_label(model, owned));
    match (model.name(flow), payload) {
        (Some(name), Some(payload)) => Some(format!("{name} of {payload}")),
        (Some(name), None) => Some(name.to_string()),
        (None, Some(payload)) => Some(format!("of {payload}")),
        (None, None) => None,
    }
}

/// The `FlowPayloadFeatureMember` as the notation writes it: `Fuel`,
/// `Fuel[2]`, or `fuelCommand : FuelCommand` where the payload was
/// declared and named.
fn payload_label(model: &Model, payload: ElementId) -> Option<String> {
    let mut written = match (model.effective_name(payload), type_name(model, payload)) {
        (Some(name), Some(ty)) => format!("{name} : {ty}"),
        (Some(name), None) => name.to_string(),
        (None, Some(ty)) => ty,
        (None, None) => return None,
    };
    if let Some(range) = multiplicity_of(model, payload) {
        written.push_str(&range);
    }
    Some(written)
}

/// What to write beside a transition: `transition-label =
/// trigger-expression '/' ActionUsage`, with `trigger-expression =
/// AcceptParameterPart (guard-expression)?` -- what it waits for, the
/// guard, and the action it performs on the way across, as far as it
/// declares each. The production has no place for the transition's own
/// name, so `transition t1 first a accept Sig then b` is labelled `Sig`.
fn transition_label(model: &Model, transition: ElementId) -> Option<String> {
    let mut head: Vec<String> = Vec::new();
    if let Some(trigger) = first_reference(model, transition, "triggerAction") {
        let waits = trigger_label(model, trigger);
        if !waits.is_empty() {
            head.push(waits);
        }
    }
    if let Some(guard) = guard_text(model, transition) {
        head.push(format!("[{guard}]"));
    }
    let effect = first_reference(model, transition, "effectAction").map(|a| effect_label(model, a));
    match (head.is_empty(), effect) {
        // `else-branch`: the branch out of a decision that asks nothing
        // is the one taken otherwise, and only `else` declares one --
        // unlabelled, it read as one more branch always taken
        (true, None) => connector_ends(model, transition)
            .first()
            .is_some_and(|source| model.kind(source.target) == ElementKind::DecisionNode)
            .then(|| "else".to_string()),
        // the slash is what says the words after it are done and not
        // waited for, whether or not anything is written before it
        (true, effect) => effect.map(|effect| format!("/ {effect}")),
        (false, Some(effect)) => Some(format!("{} / {effect}", head.join(" "))),
        (false, None) => Some(head.join(" ")),
    }
}

/// What a transition does on the way across, as its declaration says it:
/// the standard's own state figures write `/ action1` and `/ send
/// StartSignal to Controller` after the slash, the `ActionUsage` of
/// `transition-label` being the effect as declared and not its kind.
///
/// A send is written from its three parameters -- what is sent, what it
/// is sent `via` and what it is sent `to` -- and a declared action by its
/// name and the type it declares. Where the model keeps neither, the
/// kind is what is left to say.
fn effect_label(model: &Model, effect: ElementId) -> String {
    if model.kind(effect).is_a(ElementKind::SendActionUsage) {
        let mut parameters = model
            .owned(effect)
            .iter()
            .copied()
            .filter(|&child| model.maybe(child, "direction").is_some())
            .map(|parameter| {
                bound_value(model, parameter).and_then(|bound| text_beneath(model, bound))
            });
        let mut written = "send".to_string();
        for word in ["", " via", " to"] {
            if let Some(text) = parameters.next().flatten() {
                written.push_str(&format!("{word} {text}"));
            }
        }
        if written != "send" {
            return written;
        }
    }
    // `assign t := 0` names what it assigns to through a membership and
    // hands the value over as its second parameter
    if model.kind(effect).is_a(ElementKind::AssignmentActionUsage) {
        let through = model
            .owned(effect)
            .iter()
            .find(|&&child| model.maybe(child, "direction").is_some())
            .and_then(|&parameter| bound_value(model, parameter))
            .and_then(|bound| text_beneath(model, bound));
        let target = model.owned(effect).iter().find_map(|&member| {
            (model.kind(member) == ElementKind::Membership)
                .then(|| model.name(model.maybe(member, "memberElement")?.as_id()?))
                .flatten()
        });
        // `assign a.b := 0` reaches `b` through `a`
        let target = target.map(|name| match &through {
            Some(through) => format!("{through}.{name}"),
            None => name.to_string(),
        });
        let value = model
            .owned(effect)
            .iter()
            .copied()
            .filter(|&child| model.maybe(child, "direction").is_some())
            .nth(1)
            .and_then(|parameter| bound_value(model, parameter))
            .and_then(|bound| text_beneath(model, bound));
        if let (Some(target), Some(value)) = (target, value) {
            return format!("assign {target} := {value}");
        }
    }
    let declared: Vec<&str> = model
        .types_of(effect)
        .filter_map(|ty| called(model, ty))
        .collect();
    match model.name(effect) {
        // the builder calls an effect that declares no name `effect`
        Some(name) if !declared.is_empty() => format!("{name} : {}", declared.join(", ")),
        Some(name) if name != "effect" => name.to_string(),
        _ => keyword(model.kind(effect)),
    }
}

/// What a transition waits for: the `AcceptParameterPart` its `accept`
/// is followed by.
///
/// `TriggerActionMember = 'accept' TriggerAction` and `TriggerAction :
/// AcceptActionUsage = AcceptParameterPart` -- the keyword belongs to the
/// membership and not to the part the label is made of, so it is not
/// written. What the transition waits for is the accept action's first
/// parameter, written as a flow's payload is: `accept Sig` reads `Sig`
/// and `accept s : Sig` reads `s : Sig`. Or the parameter is bound to a
/// time or a change, `after 5 [SI::s]` and `when n == 3`, where the word
/// is part of the parameter and tells a timeout from a message; and the
/// second parameter is the port it is accepted `via`. An `accept` that
/// names nothing leaves nothing to write.
fn trigger_label(model: &Model, trigger: ElementId) -> String {
    let mut parameters = model
        .owned(trigger)
        .iter()
        .copied()
        .filter(|&child| model.maybe(child, "direction").is_some());
    let waits = parameters.next().unwrap_or(trigger);
    let invoked = bound_value(model, waits).and_then(|bound| {
        let kind = model.maybe(bound, "kind")?.as_str()?;
        Some(format!("{kind} {}", text_beneath(model, bound)?))
    });
    let mut written = invoked
        .or_else(|| payload_label(model, waits))
        .unwrap_or_default();
    if let Some(via) = parameters
        .next()
        .and_then(|receiver| bound_value(model, receiver))
        .and_then(|bound| text_beneath(model, bound))
    {
        written.push_str(&format!(" via {via}"));
    }
    written.trim_start().to_string()
}

/// The expression a feature is bound to, where it is bound to one.
fn bound_value(model: &Model, feature: ElementId) -> Option<ElementId> {
    model
        .owned(feature)
        .iter()
        .find(|&&child| model.kind(child) == ElementKind::FeatureValue)
        .and_then(|&value| model.maybe(value, "value")?.as_id())
}

/// The text of the outermost expression under `element` that kept one.
///
/// An argument is wrapped in the features and expressions the language
/// reads it as, and only some of those keep the text they were written
/// as; the outermost one that did says the whole of it.
fn text_beneath(model: &Model, element: ElementId) -> Option<String> {
    let mut queue = std::collections::VecDeque::from([element]);
    let outermost = std::iter::from_fn(|| {
        let at = queue.pop_front()?;
        queue.extend(model.owned(at).iter().copied());
        Some(at)
    })
    .find(|&at| {
        model.kind(at) == ElementKind::TextualRepresentation
            || model.kind(at).is_a(ElementKind::LiteralExpression)
    })?;
    match model.kind(outermost) {
        ElementKind::TextualRepresentation => {
            model.maybe(outermost, "body")?.as_str().map(str::to_string)
        }
        _ => Some(expression_text(model, outermost)),
    }
}

/// The condition a transition is guarded by, as it was written. The guard
/// is the expression itself -- `GuardExpressionMember = 'if' ...
/// ownedRelatedElement += OwnedExpression` -- and keeps its text beside
/// whatever else it owns; a literal is its own text.
fn guard_text(model: &Model, transition: ElementId) -> Option<String> {
    let guard = first_reference(model, transition, "guardExpression")?;
    sysml_model::expression_text(model, guard)
}

/// The first element a `RefList` property points at.
fn first_reference(model: &Model, element: ElementId, property: &str) -> Option<ElementId> {
    match model.maybe(element, property) {
        Some(Value::RefList(items)) => items.first().copied(),
        _ => None,
    }
}

/// Draw `satisfy r by p;` as an edge from the satisfying feature to the
/// requirement.
///
/// `satisfy requirement r : R by p;` declares the requirement inline, so
/// the assertion itself stands for it -- but that form is an edge here, not
/// a box, and there is nothing on the canvas to point at.
fn push_satisfaction(
    model: &Model,
    assertion: ElementId,
    index: &HashMap<ElementId, usize>,
    edges: &mut Vec<Edge>,
) {
    // `not satisfy r by p;` asserts that it does not. Drawing it the
    // same way as `satisfy r by p;` would put the opposite of the model
    // on the canvas, and there is no line here for "does not".
    if model.flag(assertion, "isNegated") {
        return;
    }
    // the assertion has a box of its own only where nothing else on the
    // canvas stands for the requirement, so where a requirement is both
    // named and drawn, that is what the edge points at
    let requirement = match single_reference(model, assertion, "satisfiedRequirement") {
        Some(named) if !is_box(model, assertion) => named,
        _ => assertion,
    };
    let Some(satisfier) = satisfier_of(model, assertion) else {
        return;
    };
    let (Some(&to), Some(&from)) = (index.get(&requirement), index.get(&satisfier)) else {
        return;
    };
    if from != to {
        edges.push(Edge {
            from,
            to,
            relation: Relation::Satisfy,
            roles: (None, None),
            frames: (None, None),
            inside: (None, None),
            ends: (None, None),
            label: Some(keyworded("satisfy", None)),
        });
    }
}

/// What a satisfaction says satisfies the requirement: the feature after
/// `by`, and where there is none, whatever the assertion is written in.
/// `part part1 { satisfy requirement1; }` binds the requirement's subject
/// to `part1` itself, and the standard's own table draws that as
/// `satisfy-edge` from the part.
fn satisfier_of(model: &Model, assertion: ElementId) -> Option<ElementId> {
    single_reference(model, assertion, "satisfyingFeature").or_else(|| {
        model
            .owner(assertion)
            .filter(|&owner| model.kind(owner).is_a(ElementKind::Type))
    })
}

/// The requirements a verification case answers for: what the `verify`
/// lines of its objective name.
fn verified(model: &Model, case: ElementId) -> Vec<ElementId> {
    match model.maybe(case, "verifiedRequirement") {
        Some(Value::RefList(requirements)) => {
            // `verify requirement r : R;` declares what it verifies, and
            // it is what types it that is on the canvas
            let declared_here =
                |it| std::iter::successors(Some(it), |up| model.owner(*up)).any(|up| up == case);
            let traced = requirements.iter().map(|&it| match declared_here(it) {
                true => model.type_of(it).unwrap_or(it),
                false => it,
            });
            traced.collect()
        }
        _ => Vec::new(),
    }
}

/// Say in words what a line could not: a requirement satisfied by
/// something that is not on the canvas keeps a `satisfies-compartment`
/// naming it, and a verification case whose requirement is not there a
/// `verifies-compartment`.
fn say_who_satisfies(model: &Model, nodes: &mut [Node], index: &HashMap<ElementId, usize>) {
    let satisfied = satisfiers(model);
    for node in nodes {
        // what satisfies a requirement is drawn as a line where both ends
        // are on the canvas, and said in the compartment where they are
        // not
        let lines: Vec<Feature> = satisfied
            .get(&node.id)
            .into_iter()
            .flatten()
            // one already on the canvas is joined to the requirement by
            // the line the standard draws, and saying it twice adds
            // nothing
            .filter(|(by, _)| !index.contains_key(by))
            .map(|(_, name)| Feature::prose(name.clone()))
            .collect();
        if !lines.is_empty() {
            node.compartments.push(Compartment {
                label: "satisfies",
                lines,
            });
        }
        // `verifies-compartment-element = el-prefix? MemberPrefix
        // RequirementVerificationUsage`, which is written `verify r`
        let lines: Vec<Feature> = verified(model, node.id)
            .into_iter()
            .filter(|requirement| !index.contains_key(requirement))
            .filter_map(|requirement| called(model, requirement))
            .map(|name| Feature::named("verify".to_string(), spelled(name)))
            .collect();
        if !lines.is_empty() {
            node.compartments.push(Compartment {
                label: "verifies",
                lines,
            });
        }
    }
}

/// The element a single-valued reference property points at.
fn single_reference(model: &Model, element: ElementId, property: &str) -> Option<ElementId> {
    match model.maybe(element, property) {
        Some(Value::Ref(target)) => Some(*target),
        _ => None,
    }
}

/// An end declared with a type rather than a reference, as `connection def
/// Req1_Derivation { end #original r1 : Req1; }`. What it is typed by is
/// the box it reaches; its own name goes on the line.
fn typed_end(model: &Model, end: ElementId) -> Option<(ElementId, String)> {
    if !model.flag(end, "isEnd") {
        return None;
    }
    // `end [1] part bead : TireBead` writes the multiplicity between the
    // keyword and the feature, which makes the `end` an anonymous wrapper
    // around the feature it declares: what the end reaches is a level in,
    // while the multiplicity and the other adornments stay out here.
    std::iter::once(end)
        .chain(model.owned(end).iter().copied())
        .find_map(|feature| {
            // `end p2 : ~PD;` is joined to the `PD` it conjugates
            let target = original_port(model, model.type_of(feature)?);
            Some((target, model.name(feature).map(spelled).unwrap_or_default()))
        })
}

/// Whether an element gets a box of its own in an interconnection view.
///
/// A satisfy assertion is normally only an edge, drawn from the satisfier
/// to the requirement it names. Two forms have nothing to point at and so
/// stand for the requirement themselves: `satisfy requirement r : R by p;`,
/// which declares a requirement of its own rather than naming one already
/// on the canvas, and `satisfy requirement r by p;`, which names none.
fn is_box(model: &Model, element: ElementId) -> bool {
    let kind = model.kind(element);
    if kind.is_a(ElementKind::SatisfyRequirementUsage) {
        // one that declares its requirement is the requirement it
        // satisfies: `assertedConstraint` is the usage itself where it
        // refers to no other
        return single_reference(model, element, "satisfiedRequirement")
            .is_none_or(|satisfied| satisfied == element);
    }
    is_structure_box(kind)
}

/// Whether an element is one of the items or the occurrences an
/// interconnection view holds beside the parts (`interconnection-element
/// =| item | item-ref`). One with a direction is a parameter, and a portion
/// is the thing itself at some time of it.
fn is_held(model: &Model, element: ElementId) -> bool {
    matches!(
        model.kind(element),
        ElementKind::ItemUsage | ElementKind::OccurrenceUsage
    ) && direction_of(model, element).is_none()
        && portion_kind(model, element).is_none()
        && model.member_role(element).is_none()
        && !model.flag(element, "isEnd")
        && !library_feature(model, element)
}

/// Whether a usage is one of the things a definition is composed of,
/// rather than a relationship between two of them.
///
/// The exclusions matter because the metamodel makes every relationship a
/// specialization of what it relates: `ConnectionUsage` is a `PartUsage`,
/// and `TransitionUsage` is an `ActionUsage`. A named `connect c : Conn`
/// must be an edge only, never also a box.
fn is_structure_box(kind: ElementKind) -> bool {
    let composed = kind.is_a(ElementKind::PartUsage)
        || kind.is_a(ElementKind::StateUsage)
        || kind.is_a(ElementKind::ActionUsage)
        || kind.is_a(ElementKind::RequirementUsage)
        // KerML writes what SysML calls an action as a `step`, and a
        // behavior made of steps has to draw as more than an empty frame
        || kind.is_a(ElementKind::Step);
    let relates = kind.is_a(ElementKind::ConnectorAsUsage)
        || kind.is_a(ElementKind::TransitionUsage)
        // `satisfy r by p;` is a requirement usage in the metamodel, but
        // what it says is a relationship between two other things
        || kind.is_a(ElementKind::SatisfyRequirementUsage);
    composed && !relates
}

/// Each end of a connector as `(part it starts at, feature it attaches to)`,
/// read off the feature chains name resolution reified onto it. Anything
/// that is not a connector simply has no such ends.
///
/// `connect w.hub to a.mount` chains to `[w, hub]`, so the first entry
/// picks the box and the last names the port on it. A bare `connect w to a`
/// chains to `[w]`, where both are the same element.
fn connector_ends(model: &Model, connector: ElementId) -> Vec<End> {
    // A transition is not a connector: what it relates it relates
    // through the `Succession` it owns, and that is where its two ends
    // are.
    let connector = model
        .owned(connector)
        .iter()
        .copied()
        .find(|&child| model.kind(child).is_a(ElementKind::SuccessionAsUsage))
        .filter(|_| model.kind(connector).is_a(ElementKind::TransitionUsage))
        .unwrap_or(connector);
    // `require Load;` inside a requirement owns a reference of its own,
    // and it is not an end. What makes a member one is the `end` keyword
    // -- or that the thing owning it relates things for a living, which
    // is how `connect w.hub to a.mount` writes its two without one.
    let relates = model.kind(connector).is_a(ElementKind::Connector);
    model
        .owned(connector)
        .iter()
        .filter(|&&end| relates || model.flag(end, "isEnd"))
        .filter_map(|&end| {
            let (target, role) = chained_end(model, end).or_else(|| typed_end(model, end))?;
            Some(End {
                target,
                beyond: end_reaches(model, end).into_iter().skip(1).collect(),
                role,
                name: model.name(end).map(str::to_string),
                adornment: end_adornment(model, end),
            })
        })
        .collect()
}

/// One end of a two-ended statement: what it reaches, the `rolename` that
/// names it there, and what the standard writes after that name.
struct End {
    target: ElementId,
    /// The rest of the chain that reaches it, past `target`.
    beyond: Vec<ElementId>,
    role: String,
    /// The name the end itself declares, where it declares one.
    name: Option<String>,
    adornment: String,
}

/// The `multiplicity` and `c-adornment` the standard writes at an end,
/// after its rolename: `c-adornment = (a-property | a-direction |
/// a-subsetting | a-redefinition)*`.
///
/// (`readonly` is in that list but in neither grammar nor metamodel, so
/// there is no way to write one and nothing to draw.)
fn end_adornment(model: &Model, end: ElementId) -> String {
    let mut out = String::new();
    // The multiplicity written at an end is the cross multiplicity --
    // how many things at the far end go with one at this one -- and
    // `end [1] part bead : TireBead;` writes it on the cross feature,
    // in front of the declaration. The end itself is a participant of
    // the association, and `validateFeatureEndMultiplicity` gives every
    // one of those a multiplicity of 1..1: writing that beside each end
    // would say nothing and clutter every line.
    let crossing = sysml_model::owned_cross_feature(model, end);
    if let Some(range) = crossing.and_then(|it| multiplicity_of(model, it)) {
        out.push_str(&format!(" {range}"));
    }
    let written_on = crossing.unwrap_or(end);
    // (the events a message runs between are handed to it as parameters,
    // `MessageEventMember : ParameterMembership`, and `in` by being that;
    // the `message` figure writes nothing at either end)
    let of_a_message = model.kind(end) == ElementKind::EventOccurrenceUsage;
    if let Some(direction) = direction_of(model, written_on).filter(|_| !of_a_message) {
        out.push_str(&format!(" {direction}"));
    }
    for (flag, written) in [
        ("isOrdered", "ordered"),
        ("isAbstract", "abstract"),
        ("isDerived", "derived"),
    ] {
        if model.maybe(written_on, flag) == Some(&Value::Bool(true)) {
            out.push_str(&format!(" {written}"));
        }
    }
    if model.get(written_on, "isUnique") == Some(&Value::Bool(false)) {
        out.push_str(" nonunique");
    }
    // exact kinds, so the reference subsetting that gives the end its
    // rolename (`end ::> w.hub`) is not written out a second time; and
    // what the standard implies was not written at all -- an end
    // redefines the end at its position in what its type specializes,
    // and a drawing saying so would be putting words in the author's
    // mouth
    let refinements = model.owned(end).iter().filter_map(|&rel| {
        if model.flag(rel, "isImplied") {
            return None;
        }
        let (written, property) = match model.kind(rel) {
            ElementKind::Subsetting => ("subsets", "subsettedFeature"),
            ElementKind::Redefinition => ("redefines", "redefinedFeature"),
            _ => return None,
        };
        let name = model.name(model.maybe(rel, property)?.as_id()?)?;
        Some(format!(" {written} {name}"))
    });
    out.extend(refinements);
    out
}

/// [`sysml_model::end_reaches`], of a model read from a document as well:
/// one writes `chainingFeature` out, empty, on an end that is no chain, and
/// what the end refers to is then still to be read.
pub(crate) fn end_reaches(model: &Model, end: ElementId) -> Vec<ElementId> {
    let mut reached = sysml_model::end_reaches(model, end);
    let chain_of = |it| match model.maybe(it, "chainingFeature") {
        Some(Value::RefList(chain)) => Some(chain.clone()),
        _ => None,
    };
    if chain_of(end).is_some_and(|chain| chain.is_empty()) {
        // what a flow's end is said to redefine by being one is nothing
        // the flow reaches
        reached.retain(|&it| model.owner(it).is_some() && !library_feature(model, it));
        let named = model.owned(end).iter().find_map(|&rel| {
            (model.kind(rel) == ElementKind::ReferenceSubsetting)
                .then(|| model.get(rel, "referencedFeature")?.as_id())
                .flatten()
        });
        let chain = named.and_then(chain_of).filter(|chain| !chain.is_empty());
        reached.splice(0..0, chain.unwrap_or_else(|| named.into_iter().collect()));
    }
    reached
}

/// An end written inline, as `connect w.hub to a.mount`.
fn chained_end(model: &Model, end: ElementId) -> Option<(ElementId, String)> {
    let chain = end_reaches(model, end);
    let (part, reached) = chain.split_first()?;
    // `connect w.hub.pin to ...` reaches past the box's own features, and
    // the standard stands a proxy in for what it reached: `proxy-label =
    // '.'? FeatureChainMember`, the chain itself. Naming only its last
    // step would say `w` declares a `pin`.
    Some((*part, path(model, reached)))
}

/// The names of a chain's steps as the notation writes them, `x.'data in'`:
/// what a compartment calls each, so that a line finds the port it ends at.
fn path(model: &Model, steps: &[ElementId]) -> String {
    let named: Vec<String> = steps
        .iter()
        .filter_map(|&step| model.effective_name(step))
        .map(spelled)
        .collect();
    named.join(".")
}

/// One edge per client-supplier pair of every `dependency` in scope.
///
/// `Dependency = 'dependency' ( Identification? 'from' )? client += ...
/// 'to' supplier += ...`, and the standard draws `binary-dependency`
/// between each pair. A dependency naming several of either is written
/// out pairwise, which says the same thing as its n-ary figure.
fn dependencies_of(
    model: &Model,
    scope: ElementId,
    place: Place,
    nodes: &mut Vec<Node>,
    edges: &mut Vec<Edge>,
    loose: &mut Loose,
) {
    for &child in model.owned(scope) {
        if model.kind(child) != ElementKind::Dependency {
            continue;
        }
        let named = |property| match model.maybe(child, property) {
            // a dependency whose names went unresolved has neither list
            Some(Value::RefList(ends)) => ends.clone(),
            _ => Vec::new(),
        };
        let (clients, suppliers) = (named("client"), named("supplier"));
        let drawn = |ends: &[ElementId]| -> Vec<Spot> {
            ends.iter().filter_map(|&end| place(end)).collect()
        };
        // the ends off the canvas, after the word that says which they are
        let left_out = |word: &str, ends: &[ElementId]| {
            let names: Vec<String> = ends
                .iter()
                .filter(|&&end| place(end).is_none())
                .map(|&end| mentioned(model, end))
                .collect();
            (!names.is_empty()).then(|| format!("{word} {}", names.join(", ")))
        };
        let off_canvas = || {
            left_out("from", &clients)
                .into_iter()
                .chain(left_out("to", &suppliers))
        };
        let (from, to) = (drawn(&clients), drawn(&suppliers));
        let name = model.name(child).map(str::to_string);
        // `n-ary-dependency = &n-ary-association-dot (link &element-node)+`,
        // and the standard's note has it: two or more of either end makes
        // it n-ary, and then the links meet at a dot rather than crossing
        // pairwise.
        if from.len() > 1 || to.len() > 1 {
            // An end off the canvas is named beside the dot: `dependency
            // from A, B to ScalarValues::Integer` drawn as a dot joining
            // `A` and `B` and nothing else reads as a relationship between
            // the two clients.
            let said: Vec<String> = name.into_iter().chain(off_canvas()).collect();
            let dot = Spot::Box(nodes.len(), None);
            let mut node = initial_node(child);
            node.name = said.join(" ");
            node.shape = Shape::ConnectionDot;
            nodes.push(node);
            for end in &from {
                join((end, &dot), Relation::Client, None, nodes, edges, loose);
            }
            for end in &to {
                join((&dot, end), Relation::Dependency, None, nodes, edges, loose);
            }
            continue;
        }
        match (&from[..], &to[..]) {
            ([from], [to]) if from != to => {
                join((from, to), Relation::Dependency, name, nodes, edges, loose);
            }
            _ => {}
        }
        // (one the standard library writes is none of the author's)
        if off_canvas().next().is_some() && !library_feature(model, child) {
            let all = |ends: &[ElementId]| -> Vec<String> {
                ends.iter().map(|&end| mentioned(model, end)).collect()
            };
            loose.not_drawn.push(format!(
                "dependency from {} to {}",
                all(&clients).join(", "),
                all(&suppliers).join(", ")
            ));
        }
    }
}

/// Where a view draws an element, where it does.
type Place<'a> = &'a dyn Fn(ElementId) -> Option<Spot>;

/// One edge per thing a definition or usage asserts, assumes, requires,
/// frames, performs, exhibits or includes.
///
/// The standard draws each of these as a line of its own -- `assert-edge`,
/// `assume-edge`, `require-edge`, `frame-edge`, `perform-edge`,
/// `exhibit-edge`, `include-use-case-relationship`, `event-edge` -- and
/// listing them only in a compartment says the definition mentions them,
/// not that it answers for them.
fn annotations_of(
    model: &Model,
    definition: ElementId,
    from: usize,
    index: &HashMap<ElementId, usize>,
    edges: &mut Vec<Edge>,
) {
    let mut linked: Vec<(usize, Relation)> = Vec::new();
    for &child in model.owned(definition) {
        let Some(relation) = annotation_relation(model, child) else {
            continue;
        };
        // `assert not constraint c` says the constraint does not hold,
        // and `assert-edge` has no figure for that: the same line would
        // say the opposite of the model
        if model.flag(child, "isNegated") {
            continue;
        }
        // Each of these runs to a usage node -- `perform-edge` to
        // `&action`, `exhibit-edge` to `&state`, `assert-edge` to
        // `&constraint` -- so the line reaches the usage the member
        // names where that is on the canvas (`perform action1;`), or the
        // member itself where it declares what it performs and has a box.
        // Only where neither is drawn does it fall back on the
        // definition, which is at least what the member is one of:
        // `assert constraint c;` references the constraint rather than
        // declaring a typing of its own, so that is a reference or two
        // away.
        let Some(&to) = referenced_feature(model, child)
            .and_then(|named| index.get(&named))
            .or_else(|| index.get(&child))
            .or_else(|| resolved_type(model, child).and_then(|ty| index.get(&ty)))
        else {
            continue;
        };
        // one line per pair: `assert constraint a; assert constraint b;`
        // over two constraints of one definition says the same thing twice
        if from == to || linked.contains(&(to, relation)) {
            continue;
        }
        linked.push((to, relation));
        edges.push(Edge {
            from,
            to,
            relation,
            roles: (None, None),
            frames: (None, None),
            inside: (None, None),
            ends: (None, None),
            label: Some(keyworded(annotation_keyword(relation), None)),
        });
    }
}

/// Which of the keyworded lines a member is, if it is one of them.
fn annotation_relation(model: &Model, member: ElementId) -> Option<Relation> {
    // the role a membership was given comes first: `assume constraint c`
    // and `require constraint c` are both plain constraint usages, and
    // only the role says which
    match model.member_role(member) {
        Some(Role::Assume) => return Some(Relation::Assume),
        Some(Role::Require) => return Some(Relation::Require),
        Some(Role::Frame) => return Some(Relation::Frame),
        // an `entry`, `do` or `exit` action is its state's own, whether or
        // not it is written as a `perform`
        Some(Role::Entry | Role::Do | Role::Exit) => return None,
        _ => {}
    }
    match model.kind(member) {
        ElementKind::AssertConstraintUsage => Some(Relation::Assert),
        ElementKind::PerformActionUsage => Some(Relation::Perform),
        ElementKind::ExhibitStateUsage => Some(Relation::Exhibit),
        ElementKind::IncludeUseCaseUsage => Some(Relation::Include),
        ElementKind::EventOccurrenceUsage => Some(Relation::Event),
        _ => None,
    }
}

/// The feature a member names instead of declaring one: the `action1` of
/// `perform action1;`, read off its reference subsetting. `perform
/// flow.step;` names the step at the end of the chain.
fn referenced_feature(model: &Model, member: ElementId) -> Option<ElementId> {
    let named = model.owned(member).iter().find_map(|&rel| {
        (model.kind(rel) == ElementKind::ReferenceSubsetting)
            .then(|| model.get(rel, "referencedFeature")?.as_id())
            .flatten()
    })?;
    Some(match model.maybe(named, "chainingFeature") {
        Some(Value::RefList(chain)) => chain.last().copied().unwrap_or(named),
        _ => named,
    })
}

/// The keyword the standard writes on each of those lines.
fn annotation_keyword(relation: Relation) -> &'static str {
    match relation {
        Relation::Event => "event",
        Relation::Assume => "assume",
        Relation::Require => "require",
        Relation::Frame => "frame",
        Relation::Include => "include",
        Relation::Perform => "perform",
        Relation::Exhibit => "exhibit",
        _ => "assert",
    }
}

/// The port definition `~PD` conjugates, for a type that is one, and the
/// type itself otherwise. The conjugate has no box of its own, and a port
/// typed by it is a port of the definition it was implied from.
fn original_port(model: &Model, ty: ElementId) -> ElementId {
    match model.kind(ty) {
        ElementKind::ConjugatedPortDefinition => model.owner(ty).unwrap_or(ty),
        _ => ty,
    }
}

/// What the features of a definition subset or redefine, where the
/// drawing holds that too.
///
/// A specialization between two definitions is a subclassification; the
/// same thing between two usages is a subsetting, and a redeclaration
/// of one is a redefinition. All three are type relationships the
/// standard draws.
///
/// Read from everything the boxes were drawn from, inherited members
/// included: `part def SportsCar :> Car` holds Car's `part big :> eng`
/// as boxes of its own, and reading only what SportsCar owns drew the
/// two side by side as if unrelated -- and said nothing in words either,
/// since both ends were on the canvas.
fn specializations_of(
    model: &Model,
    members: &[ElementId],
    index: &HashMap<ElementId, usize>,
    edges: &mut Vec<Edge>,
) {
    for &child in members {
        let Some(&from) = index.get(&child) else {
            continue;
        };
        for &rel in model.owned(child) {
            let (relation, names) = match model.kind(rel) {
                ElementKind::Subsetting => (Relation::Subsetting, "subsettedFeature"),
                ElementKind::Redefinition => (Relation::Redefinition, "redefinedFeature"),
                // `part b2 references b1;` -- `reference-subsetting`, a
                // type relationship like the other two. What a keyworded
                // line already runs to (`perform action1;`) is not
                // joined to it a second time.
                ElementKind::ReferenceSubsetting
                    if annotation_relation(model, child).is_none()
                        && !model.kind(child).is_a(ElementKind::SatisfyRequirementUsage) =>
                {
                    (Relation::ReferenceSubsetting, "referencedFeature")
                }
                _ => continue,
            };
            let Some(&Value::Ref(target)) = model.maybe(rel, names) else {
                continue;
            };
            let Some(&to) = index.get(&target) else {
                continue;
            };
            // a redeclaration and what it redeclares are one box, and
            // what both of them say is one line
            if from == to
                || edges
                    .iter()
                    .any(|edge| (edge.from, edge.to, edge.relation) == (from, to, relation))
            {
                continue;
            }
            edges.push(Edge {
                from,
                to,
                relation,
                roles: (None, None),
                frames: (None, None),
                inside: (None, None),
                ends: (None, None),
                label: None,
            });
        }
    }
}

/// Everything a definition is assembled from: what it owns, and what it
/// inherits from the definitions it specializes, nearest first.
///
/// `part def BlinkingBoard :> ArduinoCompatibleBoard { part app : BlinkApp;
/// }` is a board with a sketch on it. Reading only what it owns draws the
/// sketch and none of the board -- and then every `connect` the board
/// declares is missing, and every `satisfy` naming one of its parts points
/// at nothing.
///
/// A usage is assembled from what its type is: `part v : Vehicle` drawn
/// from what the usage owns is an empty page.
pub(crate) fn assembled_from(model: &Model, definition: ElementId) -> Vec<ElementId> {
    nesting_owners(model, definition)
        .into_iter()
        .flat_map(|current| model.owned(current).iter().copied())
        .collect()
}

/// What a box calls itself: `wheels : Wheel[4]`, the way the model
/// declares it. A drawing that leaves the multiplicity off says there
/// is one of something the model said there are four of.
///
/// And nothing the model did not declare: `part big :> engine;` names no
/// type, and `big : Engine` would write a typing nobody wrote. What it
/// subsets is drawn as the line to it, or said in the box's
/// `relationships` where that is off the canvas.
fn box_label(model: &Model, usage: ElementId, name: &str) -> String {
    declared_label(
        model,
        usage,
        name,
        declared_type(model, usage),
        declared_reference(model, usage),
    )
}

/// [`box_label`], given the type and the reference to write -- either of
/// which a line of the drawing may already say.
fn declared_label(
    model: &Model,
    usage: ElementId,
    name: &str,
    typed: Option<String>,
    referenced: Option<String>,
) -> String {
    let name = identified(model, usage, name);
    let mut label = match typed {
        Some(ty) if name.is_empty() => format!(": {ty}"),
        Some(ty) => format!("{name} : {ty}"),
        None => name,
    };
    if let Some(many) = multiplicity_and_order(model, usage) {
        label.push_str(&many);
    }
    if let Some(referenced) = referenced {
        label.push_str(&format!(" references {referenced}"));
    }
    label.push_str(parallel(model, usage));
    label
}

/// What a usage that declares its own name says it `references`, which
/// is part of its `UsageDeclaration` and so of its name compartment:
/// `part q references p1;` is `q references p1`. The relationships
/// compartment has no word for it (`relationship-name` stops at
/// `subsets`), so off the canvas this is the only place it is said.
fn declared_reference(model: &Model, usage: ElementId) -> Option<String> {
    model.name(usage)?;
    let written = model.owned(usage).iter().any(|&rel| {
        model.kind(rel) == ElementKind::ReferenceSubsetting && !model.flag(rel, "isImplied")
    });
    let named = referenced_feature(model, usage).filter(|_| written)?;
    model.name(named).map(spelled)
}

/// `«parallel»` after the name of a state that runs its states at once:
/// `state-name-compartment` ends `('«' 'parallel' '»')?`. Without it a
/// parallel state reads as one that is in one of its states at a time.
fn parallel(model: &Model, state: ElementId) -> &'static str {
    if model.flag(state, "isParallel") {
        " \u{ab}parallel\u{bb}"
    } else {
        ""
    }
}

/// A type and everything it specializes, nearest first.
///
/// Inheritance is what a drawing has to follow to say what a box holds:
/// a usage is typed by a definition that is not on the canvas, and that
/// definition is one of another that is not there either. Stopping at
/// the first hop leaves the box saying less than the model does.
fn itself_and_supertypes(model: &Model, ty: ElementId) -> Vec<ElementId> {
    let mut out = Vec::new();
    let mut visited = HashSet::new();
    let mut queue = std::collections::VecDeque::from([ty]);
    while let Some(current) = queue.pop_front() {
        if !visited.insert(current) {
            continue;
        }
        out.push(current);
        for &rel in model.owned(current) {
            let general = match model.kind(rel) {
                ElementKind::Subclassification => "superclassifier",
                ElementKind::Specialization => "general",
                _ => continue,
            };
            if let Some(&Value::Ref(target)) = model.maybe(rel, general) {
                queue.push_back(target);
            }
        }
    }
    out
}

/// The keyword a box writes above its name, with the role the membership
/// gave it: `entry-action-name-comp = '\u{ab}' 'entry' OccurrenceUsagePrefix
/// 'action' '\u{bb}'`, so a state's entry action says which of the three it
/// is rather than reading as any other action -- and says `action`,
/// whatever kind of action was written after `entry`.
///
/// And with the prefix the declaration was written with, where the name
/// compartment has room for one: `'«' DefinitionPrefix 'part' 'def' '»'`
/// and `'«' OccurrenceUsagePrefix 'state' '»'` take `abstract` or
/// `variation`, `ref` and `individual`, in that order, and after them the
/// extension keywords (`#Sem`). An enumeration is a variation by
/// definition and is never written as one.
fn box_keyword(model: &Model, element: ElementId) -> String {
    let kind = model.kind(element);
    let role = match model.member_role(element) {
        Some(Role::Entry) => Some("entry"),
        Some(Role::Do) => Some("do"),
        Some(Role::Exit) => Some("exit"),
        _ => None,
    };
    let mut written = match role {
        Some(_) => "action".to_string(),
        None => keyword(kind),
    };
    // `DefinitionPrefix = BasicDefinitionPrefix? DefinitionExtensionKeyword*`
    // and its usage twin: `#Sem part def Tagged;` is a `«#Sem part def»`
    let extensions = extension_keywords(model, element);
    // `timeslice-name-compartment = '«timeslice»' usage-name-with-alias`:
    // the portion kind stands where `occurrence` would, and before the
    // kind of anything more than an occurrence -- `timeslice part`
    written = match portion_kind(model, element) {
        Some(portion) if kind == ElementKind::OccurrenceUsage => {
            format!("{portion} {extensions}").trim_end().to_string()
        }
        Some(portion) => format!("{portion} {extensions}{written}"),
        None => format!("{extensions}{written}"),
    };
    let enumeration = kind == ElementKind::EnumerationDefinition;
    let usage = kind.is_a(ElementKind::Usage);
    let prefixed = [
        (model.flag(element, "isIndividual"), "individual"),
        // `part-ref`, `«ref part»` in the standard's own tables
        (written_ref(model, element), "ref"),
        // `UsagePrefix` has `constant` and `derived` in it too, and a
        // feature drawn as a node keeps what its line would have said
        (usage && model.flag(element, "isConstant"), "constant"),
        (
            model.flag(element, "isVariation") && !enumeration,
            "variation",
        ),
        // `'«' DefinitionPrefix 'part' 'def' '»'`: the standard's tables
        // write `«abstract part def»`. A variation is abstract by being
        // one and says `variation`; an enumeration definition is a
        // variation.
        (is_abstract(model, element), "abstract"),
        (usage && model.flag(element, "isDerived"), "derived"),
    ];
    for (said, prefix) in prefixed {
        if said {
            written = format!("{prefix} {written}");
        }
    }

    match role {
        Some(role) => format!("{role} {written}"),
        None => written,
    }
}

/// The `#Name` keywords a declaration is extended with, each followed by
/// a space: the metadata usages it owns whose definition is, directly or
/// not, a `SemanticMetadata`.
///
/// The standard's note under `extended-def-name-compartment` has it: the
/// production holds only where the keyword "names a MetadataDefinition
/// that is a direct or indirect specialization of KerML metaclass
/// SemanticMetadata". Any other metadata is the note beside the box and
/// nothing in its name compartment.
fn extension_keywords(model: &Model, element: ElementId) -> String {
    let mut written = String::new();
    for &member in model.owned(element) {
        if !model.kind(member).is_a(ElementKind::MetadataFeature) {
            continue;
        }
        let Some(definition) = model.type_of(member) else {
            continue;
        };
        let semantic = itself_and_supertypes(model, definition)
            .into_iter()
            .any(|ty| model.name(ty) == Some("SemanticMetadata") && library_feature(model, ty));
        if let Some(name) = called(model, definition).filter(|_| semantic) {
            written.push_str(&format!("#{} ", spelled(name)));
        }
    }
    written
}

/// Whether a usage is one its owner only refers to, where it would have
/// been part of it: what the notation writes `ref` for.
///
/// The model keeps `isComposite`, and most of what is not composite is so
/// without anybody writing `ref` -- an attribute, a parameter, an end, a
/// port on a part, whatever a `perform` or an `exhibit` names, anything
/// declared in a package. Those are the cases `validateUsageIsReferential`
/// and its kin decide; a usage none of them covers is referential only
/// because its declaration said so.
fn written_ref(model: &Model, usage: ElementId) -> bool {
    // The one place the drawing asks. A usage declared `ref` in a package
    // is referential like every other usage there, and nothing else the
    // model holds tells it from one that is not, so the builder's record
    // of the keyword is asked first. A model read from an interchange
    // document has no such record, and is worked out as before.
    model.written_ref(usage) || inferred_ref(model, usage)
}

/// [`written_ref`], worked out from what the model holds: a usage that is
/// not composite where nothing but the keyword could have made it so.
fn inferred_ref(model: &Model, usage: ElementId) -> bool {
    let kind = model.kind(usage);
    if !kind.is_a(ElementKind::Usage)
        || model.maybe(usage, "isComposite") != Some(&Value::Bool(false))
    {
        return false;
    }
    let Some(owning) = model.owner(usage).map(|owner| model.kind(owner)) else {
        return false;
    };
    let implied = kind == ElementKind::ReferenceUsage
        || kind.is_a(ElementKind::AttributeUsage)
        || kind.is_a(ElementKind::EventOccurrenceUsage)
        || kind.is_a(ElementKind::PerformActionUsage)
        || kind.is_a(ElementKind::ExhibitStateUsage)
        || kind.is_a(ElementKind::IncludeUseCaseUsage)
        || kind.is_a(ElementKind::ConnectorAsUsage)
        || kind.is_a(ElementKind::MetadataFeature)
        || model.maybe(usage, "direction").is_some()
        || model.flag(usage, "isEnd")
        || referenced_feature(model, usage).is_some()
        || owning.is_a(ElementKind::DataType)
        || owning.is_a(ElementKind::AttributeUsage)
        // a port on anything but a port is a place to connect and not a
        // part
        || kind.is_a(ElementKind::PortUsage)
            && !owning.is_a(ElementKind::PortDefinition)
            && !owning.is_a(ElementKind::PortUsage);
    !implied && sysml_model::membership_kind(model, usage) == ElementKind::FeatureMembership
}

/// A name as the notation writes it: bare where it is a basic name, and
/// in single quotes where it is not -- the standard's tables keep them,
/// `'occurrence1-1' : 'OccurrenceDef1-1'`.
fn spelled(name: &str) -> String {
    let mut letters = name.chars();
    let basic = letters
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && letters.all(|ch| ch.is_alphanumeric() || ch == '_');
    if basic {
        return name.to_string();
    }
    let mut out = String::from("'");
    for ch in name.chars() {
        if matches!(ch, '\'' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('\'');
    out
}

/// What an element is called in its name compartment: its
/// `Identification`, `<short> name` where it declares both and `<short>`
/// where the short name is all it declares. `name` is what the drawing
/// already calls it, which for a nameless node is nothing.
fn identified(model: &Model, element: ElementId, name: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    let short = model
        .maybe(element, "declaredShortName")
        .and_then(Value::as_str);
    match short {
        Some(short) if model.name(element).is_none() => format!("<{}>", spelled(short)),
        Some(short) => format!("<{}> {}", spelled(short), spelled(name)),
        None => spelled(name),
    }
}

/// The types a usage declares after its colon, and nothing where it
/// declares none: what it subsets or redefines is typed, but that typing
/// is not something its own declaration wrote.
fn declared_type(model: &Model, usage: ElementId) -> Option<String> {
    let declared: Vec<String> = model
        .types_of(usage)
        .filter_map(|ty| {
            // `ConjugatedPortTyping = '~' QualifiedName`: the tilde is the
            // notation's and the name after it the port definition's, not
            // one unusual name to be put in quotes
            let conjugated = model.kind(ty) == ElementKind::ConjugatedPortDefinition;
            let written = spelled(called(model, original_port(model, ty))?);
            Some(match conjugated {
                true => format!("~{written}"),
                false => written,
            })
        })
        .collect();
    (!declared.is_empty()).then(|| declared.join(", "))
}

/// What a feature says it subsets, redefines and references, in the words
/// the standard's compartments write after the declaration: `part6S :
/// PartDef6S [m] subsets part6`, `part3R : PartDef3R redefines part3`.
///
/// Only what the declaration wrote -- an implied relationship is the
/// language's and not the author's -- and not the one a nameless feature
/// is called after, which `:>> mass` and `perform step` already say.
fn declared_specializations(model: &Model, feature: ElementId) -> String {
    let named = model.name(feature).is_some();
    let mut said: Vec<(&str, Vec<String>)> = Vec::new();
    for &rel in model.owned(feature) {
        if model.flag(rel, "isImplied") {
            continue;
        }
        let (word, property) = match model.kind(rel) {
            ElementKind::Subsetting => ("subsets", "subsettedFeature"),
            ElementKind::Redefinition if named => ("redefines", "redefinedFeature"),
            ElementKind::ReferenceSubsetting if named => ("references", "referencedFeature"),
            _ => continue,
        };
        let Some(target) = model.maybe(rel, property).and_then(Value::as_id) else {
            continue;
        };
        // `subsets a.b` names a chain, which has no name but its steps'
        let name = match (model.name(target), model.maybe(target, "chainingFeature")) {
            (Some(name), _) => spelled(name),
            (None, Some(Value::RefList(chain))) => chain
                .iter()
                .filter_map(|&step| model.name(step))
                .map(spelled)
                .collect::<Vec<_>>()
                .join("."),
            _ => continue,
        };
        if name.is_empty() {
            continue;
        }
        match said.iter_mut().find(|(already, _)| *already == word) {
            Some((_, names)) => names.push(name),
            None => said.push((word, vec![name])),
        }
    }
    said.into_iter()
        .map(|(word, names)| format!("{word} {}", names.join(", ")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The SysML keyword a metaclass is written with: `PartDefinition` becomes
/// `part def`, `AttributeUsage` becomes `attribute`, and a multi-word
/// metaclass such as `AnalysisCaseDefinition` becomes `analysis case def`.
pub(crate) fn keyword(kind: ElementKind) -> String {
    // KerML spells a few of its keywords tighter than the metaclass name
    match kind {
        ElementKind::DataType => return "datatype".to_string(),
        ElementKind::Structure => return "struct".to_string(),
        ElementKind::Association => return "assoc".to_string(),
        ElementKind::AssociationStructure => return "assoc struct".to_string(),
        _ => {}
    }
    // And so does SysML: the name compartment the standard writes is not
    // always the metaclass name spelled out. `«analysis def»`, not
    // `«analysis case def»`; `«loop»` for both loops, whichever kind.
    let written = match kind {
        ElementKind::AnalysisCaseDefinition => Some("analysis def"),
        ElementKind::AnalysisCaseUsage => Some("analysis"),
        ElementKind::VerificationCaseDefinition => Some("verification def"),
        ElementKind::VerificationCaseUsage => Some("verification"),
        ElementKind::CalculationDefinition => Some("calc def"),
        ElementKind::CalculationUsage => Some("calc"),
        ElementKind::EnumerationDefinition => Some("enum def"),
        ElementKind::EnumerationUsage => Some("enum"),
        ElementKind::AssignmentActionUsage => Some("assign"),
        ElementKind::IfActionUsage => Some("if"),
        ElementKind::WhileLoopActionUsage | ElementKind::ForLoopActionUsage => Some("loop"),
        // the metaclass is `SuccessionAsUsage`; the notation writes it
        // `succession a then b`
        ElementKind::SuccessionAsUsage | ElementKind::Succession => Some("succession"),
        // The control nodes and the rest below are spelled by the
        // notation rather than by the metaclass: `fork-node ='fork'`,
        // `ref-prefix ='ref'`, `alias-member ='alias'` and so on through
        // the BNF. Reading the metaclass name out instead gives
        // «fork node» and «reference», which are not what the model was
        // written with.
        ElementKind::ForkNode => Some("fork"),
        ElementKind::JoinNode => Some("join"),
        ElementKind::MergeNode => Some("merge"),
        ElementKind::DecisionNode => Some("decide"),
        ElementKind::ReferenceUsage => Some("ref"),
        ElementKind::Membership => Some("alias"),
        ElementKind::TextualRepresentation => Some("rep"),
        ElementKind::BindingConnector | ElementKind::BindingConnectorAsUsage => Some("binding"),
        ElementKind::Invariant => Some("inv"),
        ElementKind::BooleanExpression => Some("bool"),
        ElementKind::Expression => Some("expr"),
        _ => None,
    };
    if let Some(written) = written {
        return written.to_string();
    }
    let name = kind.name();
    // `Usage` and `Definition` are the abstract bases: stripping the suffix
    // would leave nothing, so they answer to their own name
    let (base, suffix) = match (name.strip_suffix("Definition"), name.strip_suffix("Usage")) {
        (Some(base), _) if !base.is_empty() => (base, " def"),
        (_, Some(base)) if !base.is_empty() => (base, ""),
        _ => (name, ""),
    };
    let mut out = String::new();
    for (i, ch) in base.char_indices() {
        if i > 0 && ch.is_uppercase() {
            out.push(' ');
        }
        out.extend(ch.to_lowercase());
    }
    out.push_str(suffix);
    out
}

/// What wires the nested parts of one usage together: the standard's
/// `interconnection-view` holds `(interconnection-element)*`, and a view
/// with the parts but nothing between them is the half that says less.
///
/// Read from the same owners `nested_parts` draws from, so a connection a
/// supertype declared joins the parts a subtype inherited.
///
/// And joins them where the subtype redeclared them: `connect a to b` in
/// `Base` is written in terms of Base's `a`, which `part redefines a` in
/// `Sub` replaces with a box of its own. Knowing only the boxes drawn, a
/// `part s : Sub` held both ends and no line between them.
fn links_between(model: &Model, usage: ElementId, children: &[Node]) -> Vec<Edge> {
    let at = boxes_inside(model, usage, children);
    let mut links = Vec::new();
    for owner in nesting_owners(model, usage) {
        for &child in model.owned(owner) {
            let ends = connector_ends(model, child);
            let [first, second] = &ends[..] else { continue };
            let (Some(&from), Some(&to)) = (at.get(&first.target), at.get(&second.target)) else {
                continue;
            };
            // a transition back to the state it leaves is drawn, as it is
            // on the canvas itself
            if from == to && !model.kind(child).is_a(ElementKind::TransitionUsage) {
                continue;
            }
            let relation = flow_relation(model, child);
            let directed = matches!(
                relation,
                Relation::Transition | Relation::Succession | Relation::StateSuccession
            );
            links.push(Edge {
                from,
                to,
                relation,
                roles: if directed {
                    (None, None)
                } else {
                    (end_role(first), end_role(second))
                },
                frames: (None, None),
                inside: (None, None),
                ends: if directed {
                    (None, None)
                } else {
                    (rolename(model, first), rolename(model, second))
                },
                label: connector_label(model, child, relation),
            });
        }
    }
    links
}

/// Which of the parts drawn inside a box each element is drawn as: the
/// part itself, what it redefines, and what a nearer owner declared again.
fn boxes_inside(model: &Model, usage: ElementId, children: &[Node]) -> HashMap<ElementId, usize> {
    let owners = nesting_owners(model, usage);
    let mut at: HashMap<ElementId, usize> = children
        .iter()
        .enumerate()
        .map(|(index, child)| (child.id, index))
        .collect();
    // what each box redefines, and what that redefined in turn, is the
    // same box
    for (index, child) in children.iter().enumerate() {
        let mut pending: Vec<ElementId> = redefined(model, child.id).collect();
        while let Some(gone) = pending.pop() {
            if let std::collections::hash_map::Entry::Vacant(entry) = at.entry(gone) {
                entry.insert(index);
                pending.extend(redefined(model, gone));
            }
        }
    }
    // and a part a nearer owner declared again under its own name stands
    // for the one further up, as `nested_parts` drew it
    for &owner in &owners {
        for &part in model.owned(owner) {
            if at.contains_key(&part) || !is_structure_box(model.kind(part)) {
                continue;
            }
            let Some(name) = model.effective_name(part) else {
                continue;
            };
            if let Some(index) = children
                .iter()
                .position(|child| model.effective_name(child.id) == Some(name))
            {
                at.insert(part, index);
            }
        }
    }
    at
}

/// Where a view of one thing reads its members from: the thing itself and
/// whatever it specializes, then the type it was declared with and
/// whatever that specializes, since `part w : Wheel;` declares nothing of
/// its own.
///
/// A definition names no type and answers with itself and its supertypes;
/// a usage answers with the type's.
pub(crate) fn nesting_owners(model: &Model, usage: ElementId) -> Vec<ElementId> {
    let mut seen = HashSet::new();
    itself_and_supertypes(model, usage)
        .into_iter()
        .chain(
            model
                .types_of(usage)
                .flat_map(|ty| itself_and_supertypes(model, ty)),
        )
        // What a structured control node writes in braces is one
        // parameter handed to it -- `ActionBodyParameterMember` -- and
        // the steps drawn inside the node are the ones that parameter
        // holds, a level in from the node itself.
        .chain(body_parameters(model, usage))
        .filter(|id| seen.insert(*id))
        .collect()
}

/// What a feature redefines, as it wrote it or as the language implies.
fn redefined(model: &Model, feature: ElementId) -> impl Iterator<Item = ElementId> + '_ {
    model.owned(feature).iter().filter_map(move |&rel| {
        (model.kind(rel) == ElementKind::Redefinition)
            .then(|| model.maybe(rel, "redefinedFeature")?.as_id())
            .flatten()
    })
}

/// The bodies a structured control node was handed, which is where the
/// steps it runs are written.
fn body_parameters(model: &Model, usage: ElementId) -> Vec<ElementId> {
    if !matches!(
        model.kind(usage),
        ElementKind::IfActionUsage
            | ElementKind::WhileLoopActionUsage
            | ElementKind::ForLoopActionUsage
    ) {
        return Vec::new();
    }
    model
        .owned(usage)
        .iter()
        .copied()
        .filter(|&it| model.kind(it) == ElementKind::ActionUsage && model.name(it).is_none())
        .collect()
}

/// The parts a box is assembled from, as boxes to draw inside it.
///
/// Taken from the usage and then its type, the same way its features are:
/// `part w : Wheel;` declares nothing itself, so the sub-parts come from
/// `Wheel`. Nesting stops here -- one level is what a box has room for.
///
/// What the nearer owner redeclares stands for what it redeclares, as it
/// does in the definition's own box: `part :>> x : Y;` is the `x` a
/// subtype holds, and `part k2 :>> k;` is all that is left of `k`.
fn nested_parts(model: &Model, usage: ElementId) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    let mut drawn: HashSet<&str> = HashSet::new();
    let mut replaced: HashSet<ElementId> = HashSet::new();
    let mut otherwise_last: Vec<Node> = Vec::new();
    let bodies = body_parameters(model, usage);
    for owner in nesting_owners(model, usage) {
        for &part in model.owned(owner) {
            // an action's steps and a state's states nest the same way a
            // part's parts do: `action-flow-compartment` and
            // `state-transition-compartment` hold the view, and drawing
            // only the parts leaves a behaviour as an empty frame
            if !is_structure_box(model.kind(part)) {
                continue;
            }
            // `else if q { ... }` is the branch an `if` was handed, an `if`
            // of its own and nameless as every one is. Left out, the steps
            // it guards were nowhere in the drawing; it is drawn as the
            // node it is, with the question it asks and what it runs.
            let otherwise = model.kind(part) == ElementKind::IfActionUsage
                && model.kind(owner) == ElementKind::IfActionUsage;
            // So is a step written without a name, `then send s to p;` or
            // a loop in the body of another, as it is in a flow's own
            // view: a body holding nothing else was an empty frame.
            let structured = matches!(
                model.kind(part),
                ElementKind::IfActionUsage
                    | ElementKind::WhileLoopActionUsage
                    | ElementKind::ForLoopActionUsage
            );
            let step = !bodies.contains(&part)
                && (owner == usage || bodies.contains(&owner))
                && (unnamed_step_of_the_flow(model, owner, part)
                    || (structured && model.member_role(part).is_none()));
            let nameless = model.effective_name(part).is_none() && (otherwise || step);
            let Some(name) = model.effective_name(part).or(nameless.then_some("")) else {
                continue;
            };
            // what this one redefines is gone too, whether it is drawn or
            // was itself redefined by something nearer
            replaced.extend(redefined(model, part));
            if replaced.contains(&part) || (!otherwise && !nameless && !drawn.insert(name)) {
                continue;
            }
            // `usage-name-with-alias = '^'? UsageDeclaration ...`: a part
            // the box holds because its definition declares it is marked
            // inherited, as the standard's `«part» ^part1 : PartDef1` is.
            // What an `if` or a loop runs is written in the body it was
            // handed, which is its own.
            let own = owner == usage || name.is_empty() || bodies.contains(&owner);
            let inherited = if own { "" } else { "^" };
            let label = format!("{inherited}{}", box_label(model, part, name));
            let (compartments, children) = if otherwise || (nameless && structured) {
                (
                    into_compartments(&label, features_of(model, part)),
                    nested_parts(model, part),
                )
            } else {
                let said = node_expression(model, part).into_iter();
                let lines = said.map(|line| (EXPRESSION, Feature::prose(line)));
                (into_compartments(&label, lines.collect()), Vec::new())
            };
            // which of the bodies an `if` or a loop was handed it is in
            let heading = match model.kind(usage) {
                ElementKind::IfActionUsage => {
                    let branch = if otherwise { part } else { owner };
                    model
                        .owned(usage)
                        .iter()
                        .filter(|&&it| {
                            matches!(
                                model.kind(it),
                                ElementKind::ActionUsage | ElementKind::IfActionUsage
                            )
                        })
                        .position(|&it| it == branch)
                        .map(|nth| if nth == 0 { "then body" } else { "else body" })
                }
                ElementKind::WhileLoopActionUsage | ElementKind::ForLoopActionUsage => {
                    bodies.contains(&owner).then_some("loop body")
                }
                _ => None,
            };
            let links = links_between(model, part, &children);
            let node = Node {
                id: part,
                name: label,
                keyword: box_keyword(model, part),
                compartments,
                is_abstract: is_abstract(model, part),
                rounded: model.kind(part).is_a(ElementKind::Usage),
                dashed: written_ref(model, part),
                shape: shape_of(model.kind(part)),
                links,
                children,
                heading,
                doors: 0,
            };
            // the branch taken otherwise is written after the one taken
            // first, and is read in that order
            if otherwise {
                otherwise_last.push(node);
            } else {
                out.push(node);
            }
        }
    }
    out.extend(otherwise_last);
    out
}

/// A part's own features followed by the ones its type declares.
///
/// `part w : Wheel;` usually declares nothing itself -- its ports come from
/// `Wheel` -- so a box listing only what the usage writes would be empty
/// even where a connection attaches to one of those ports. A feature the
/// usage redefines keeps the usage's own entry.
///
/// And one the usage or a nearer type redefines under another name is
/// not listed again under its own: `part k2 :>> k;` leaves no `k`.
fn features_with_type(model: &Model, usage: ElementId) -> Vec<(&'static str, Feature)> {
    let mut out = features_of(model, usage);
    let types: Vec<ElementId> = model
        .types_of(usage)
        .flat_map(|ty| itself_and_supertypes(model, ty))
        .collect();
    let replaced: HashSet<ElementId> = std::iter::once(usage)
        .chain(types.iter().copied())
        .flat_map(|owner| model.owned(owner).iter().copied())
        .flat_map(|member| redefined(model, member))
        .collect();
    for ty in types {
        for (label, mut inherited) in features_except(model, ty, &replaced) {
            // `el-prefix = '^'`: what the usage has because its
            // definition declares it, as the standard's `«part» part1`
            // lists `^attribute1 : Attribute1`
            inherited.inherited = true;
            match out
                .iter_mut()
                .map(|(_, own)| own)
                .find(|own| own.name == inherited.name)
            {
                // `attribute :>> forwardVoltage = 2 [V];` says the value
                // and leaves the type to what it redefines, so the two
                // entries are halves of one line rather than rivals
                Some(own) => {
                    own.ty = own.ty.take().or(inherited.ty);
                    own.multiplicity = own.multiplicity.take().or(inherited.multiplicity);
                    own.value = own.value.take().or(inherited.value);
                }
                None => out.push((label, inherited)),
            }
        }
    }
    out
}

/// The named features a definition declares directly, gathered into the
/// compartments the standard puts them in, in the order the compartments
/// were first needed.
///
/// Every feature, not only the usages SysML layers on top of them: a KerML
/// `step` or `feature` is what a KerML model is written out of, and a box
/// listing only usages is an empty box on every page of one.
fn features_of(model: &Model, definition: ElementId) -> Vec<(&'static str, Feature)> {
    features_except(model, definition, &HashSet::new())
}

/// [`features_of`], leaving out the members in `replaced`.
fn features_except(
    model: &Model,
    definition: ElementId,
    replaced: &HashSet<ElementId>,
) -> Vec<(&'static str, Feature)> {
    let mut out = Vec::new();
    out.extend(
        node_expression(model, definition)
            .into_iter()
            .map(|line| (EXPRESSION, Feature::prose(line))),
    );
    for &child in model.owned(definition) {
        if replaced.contains(&child) {
            continue;
        }
        // A view says what it exposes and what it filters by, and
        // neither is a feature: `exposes-compartment-element =
        // MembershipExpose | NamespaceExpose` and
        // `filters-compartment-element = el-prefix? MemberPrefix
        // OwnedExpression`.
        if let Some(line) = shown_relationship(model, child) {
            out.push(line);
            continue;
        }
        // The variable a `for` loop declares is written in its iterator
        // compartment (`ForVariableDeclarationMember 'in'
        // NodeParameterMember`), not listed again beside it.
        if model.kind(definition) == ElementKind::ForLoopActionUsage
            && model.kind(child) == ElementKind::ReferenceUsage
        {
            continue;
        }
        // `result-compartment-contents = OwnedExpression`: what a
        // calculation comes to is written as the expression it ends in. A
        // constraint's is the condition itself, which the standard's
        // figures write in the braces it is declared in.
        if model.member_role(child) == Some(Role::Result)
            && model.kind(child).is_a(ElementKind::Expression)
        {
            let kind = model.kind(definition);
            let condition = kind.is_a(ElementKind::ConstraintDefinition)
                || kind.is_a(ElementKind::ConstraintUsage);
            if let Some(text) = sysml_model::expression_text(model, child) {
                let (label, text) = match condition {
                    true => ("constraints", format!("{{ {text} }}")),
                    false => ("result", text),
                };
                out.extend(prose_lines(&text).map(|line| (label, line)));
            }
            continue;
        }
        // A transition is a line and nothing else: the states clause has
        // `state-transition-compartment` for the view and no compartment
        // to list one in, and listing it says the state owns an action by
        // that name.
        if !model.kind(child).is_a(ElementKind::Feature)
            || model.kind(child).is_a(ElementKind::TransitionUsage)
        {
            continue;
        }
        // An end name resolution reified stands for what the end
        // reaches and is drawn as a line, not listed as a member. It
        // carries no name of its own -- what it reaches lends it one --
        // so what tells it from a member written as a reference is that
        // it is an end.
        if model.name(child).is_none() && model.flag(child, "isEnd") {
            continue;
        }
        let compartment = compartment_of(model, child);
        // `state-actions-compartment-element = EntryActionMember |
        // DoActionMember | ExitActionMember`, each the word and then what
        // was declared after it: `entry action1`, `do send S() via cp`.
        // The word is what says which of the three a line is, and an
        // action written in place has no name to be listed by.
        let state_action = match model.member_role(child) {
            Some(Role::Entry) => Some("entry"),
            Some(Role::Do) => Some("do"),
            Some(Role::Exit) => Some("exit"),
            _ => None,
        };
        if let Some(word) = state_action {
            let declared = match model.effective_name(child) {
                Some(name) => Some(match declared_type(model, child) {
                    Some(ty) => format!("{} : {ty}", spelled(name)),
                    None => spelled(name),
                }),
                // `entry;` on its own declares the empty action a machine
                // starts from, which is the dot and no line of the box
                None if model.kind(child) == ElementKind::ActionUsage => None,
                None => Some(effect_label(model, child)),
            };
            if let Some(declared) = declared {
                out.push((compartment, Feature::named(word.to_string(), declared)));
            }
            continue;
        }
        // `objective-compartment-element = comp-prefix? MemberPrefix
        // ConstraintUsageDeclaration RequirementBody`: an objective is
        // seldom given a name, and what it says is its body -- the
        // standard's own compartments read `doc This is the objective
        // description.` and `require requirement1` under `objective`.
        if model.member_role(child) == Some(Role::Objective) && model.name(child).is_none() {
            for &said in model.owned(child) {
                let word = match (model.kind(said), model.member_role(said)) {
                    (ElementKind::Documentation, _) => "doc",
                    (_, Some(Role::Verify)) => "verify",
                    (_, Some(Role::Require)) => "require",
                    (_, Some(Role::Assume)) => "assume",
                    _ => continue,
                };
                let text = match word {
                    "doc" => model
                        .maybe(said, "body")
                        .and_then(Value::as_str)
                        .map(|body| wrapped(body, PROSE)),
                    _ => model
                        .effective_name(said)
                        .or_else(|| model.name(referenced_feature(model, said)?))
                        .map(|name| vec![spelled(name)]),
                };
                let mut text = text.unwrap_or_default().into_iter();
                if let Some(first) = text.next() {
                    out.push((compartment, Feature::named(word.to_string(), first)));
                }
                out.extend(text.map(|more| (compartment, Feature::prose(more))));
            }
            continue;
        }
        let Some(name) = model.effective_name(child).or_else(|| {
            // `satisfy requirement1;` names the requirement through the
            // assertion rather than by a reference of its own
            called(
                model,
                single_reference(model, child, "satisfiedRequirement")?,
            )
        }) else {
            out.extend(
                nameless_lines(model, child)
                    .into_iter()
                    .map(|line| (compartment, line)),
            );
            continue;
        };
        let redefines = model.name(child).is_none() && redefined(model, child).next().is_some();
        let short_name = model
            .maybe(child, "declaredShortName")
            .and_then(Value::as_str)
            .filter(|_| model.name(child).is_some())
            .map(spelled)
            .unwrap_or_default();
        let prefix = usage_prefix(model, child);
        // only the compartment that holds every kind has to say which kind
        // a line is, and `ref r;` has said it
        let keyword = match compartment {
            "features" if !prefix.split(' ').any(|word| word == "ref") => {
                keyword(model.kind(child))
            }
            _ => String::new(),
        };
        out.push((
            compartment,
            Feature {
                inherited: false,
                prefix,
                keyword,
                redefines,
                short_name,
                name: spelled(name),
                // only a type the line declares itself is written after
                // it: `:>> serialNumber = "FL-2207"` is typed by what it
                // redefines and `a9 :>> d1` by `d1`, and the line says
                // which rather than a typing nobody wrote
                ty: declared_type(model, child),
                multiplicity: multiplicity_and_order(model, child),
                specializes: declared_specializations(model, child),
                value: value_of(model, child).or_else(|| {
                    // `require-constraint-element` and the constraints
                    // compartments end in the body, which is what the
                    // constraint says
                    let condition = condition_of(model, child)?;
                    Some(match columns(&condition) <= PROSE {
                        true => format!(" {{ {condition} }}"),
                        false => " { \u{2026} }".to_string(),
                    })
                }),
                // `subject-compartment-element = MemberPrefix usage-cp`,
                // and the same of an actor and a stakeholder: each is a
                // parameter, `in` by being one, and the standard's
                // compartments write no direction on the line
                direction: match model.member_role(child) {
                    Some(Role::Subject | Role::Actor | Role::Stakeholder) => None,
                    _ => direction_of(model, child),
                },
            },
        ));
    }
    out
}

/// What a member with no name is listed as: a constraint is its
/// condition -- the standard's figures write `require {massActual <=
/// massRequired}` and `assert {boolean_expression1}` -- and a result its
/// type and the value it is bound to. Nothing else nameless says anything.
fn nameless_lines(model: &Model, member: ElementId) -> Vec<Feature> {
    if let Some(condition) = condition_of(model, member) {
        let mut lines: Vec<Feature> = prose_lines(&format!("{{ {condition} }}")).collect();
        lines[0].prefix = usage_prefix(model, member);
        return lines;
    }
    if model.member_role(member) != Some(Role::Return) {
        return Vec::new();
    }
    let mut said = match declared_type(model, member) {
        Some(ty) => format!(": {ty}"),
        None => String::new(),
    };
    said.push_str(&multiplicity_and_order(model, member).unwrap_or_default());
    said.push_str(&value_of(model, member).unwrap_or_default());
    prose_lines(&said).collect()
}

/// The condition a constraint declares in its own body, as it was written.
fn condition_of(model: &Model, constraint: ElementId) -> Option<String> {
    if !model.kind(constraint).is_a(ElementKind::ConstraintUsage) {
        return None;
    }
    let result = model
        .owned(constraint)
        .iter()
        .find(|&&child| model.member_role(child) == Some(Role::Result))?;
    let text = sysml_model::expression_text(model, *result)?;
    Some(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// An expression as compartment lines, however it was broken in the
/// source: no wider than a block of prose is let be.
fn prose_lines(text: &str) -> impl Iterator<Item = Feature> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    wrapped(&line, PROSE).into_iter().map(Feature::prose)
}

/// The label of the compartment that holds what a send, an accept or an
/// assignment says: none at all. `send-action-node`, `accept-action-node`
/// and `assign-action-node` write their expression under the name with no
/// title over it.
const EXPRESSION: &str = "";

/// What a send, an accept or an assignment says, as its node shows it:
/// `send-action-expression`, `accept-action-expression` and the target and
/// value of an assignment, under the keyword that names which it is.
fn node_expression(model: &Model, node: ElementId) -> Vec<String> {
    let kind = model.kind(node);
    let said = if kind.is_a(ElementKind::AcceptActionUsage) {
        trigger_label(model, node)
    } else if kind.is_a(ElementKind::SendActionUsage)
        || kind.is_a(ElementKind::AssignmentActionUsage)
    {
        // which begins with the keyword where it has anything to say, and
        // is the action's own name where it does not
        let written = effect_label(model, node);
        ["send ", "assign "]
            .iter()
            .find_map(|word| written.strip_prefix(word))
            .unwrap_or_default()
            .to_string()
    } else {
        return Vec::new();
    };
    wrapped(
        &said.split_whitespace().collect::<Vec<_>>().join(" "),
        PROSE,
    )
}

/// The prefix a compartment line keeps of its declaration, in the order
/// `UsagePrefix` writes it: `derived`, `abstract` or `variation`,
/// `constant`, `ref`, `individual`. A variation is abstract by definition
/// and is written as the one word. The standard's tables write `ref part9
/// : PartDef9` in a `parts` compartment, and `not` before the constraint
/// an `assert not` denies (`assert-constraints-compartment-element`).
fn usage_prefix(model: &Model, usage: ElementId) -> String {
    let mut words = Vec::new();
    if model.flag(usage, "isNegated") {
        words.push("not");
    }
    if model.flag(usage, "isDerived") {
        words.push("derived");
    }
    if model.flag(usage, "isVariation") {
        words.push("variation");
    } else if model.kind(usage) == ElementKind::FlowUsage && model.flag(usage, "isAbstract") {
        // being abstract is what makes a flow a message, and `message` is
        // what the notation has for it: `flows-compartment-element = ...
        // 'message' MessageDeclaration`
        words.push("message");
    } else if model.flag(usage, "isAbstract") {
        words.push("abstract");
    }
    if model.flag(usage, "isConstant") {
        words.push("constant");
    }
    if written_ref(model, usage) {
        words.push("ref");
    }
    if model.flag(usage, "isIndividual") {
        words.push("individual");
    }
    words.join(" ")
}

/// The compartment the condition of an `if` or a loop goes in, named for
/// the question the node asks: `if-condition ='if condition'`,
/// `while-condition ='while condition'`, `until-condition ='until
/// condition'`, `iteration ='for iterator'`.
fn condition_compartment(model: &Model, member: ElementId) -> Option<&'static str> {
    let owner = model.owner(member)?;
    // the sequence a `for` walks is the value of a parameter
    let walked = model.kind(owner) == ElementKind::ForLoopActionUsage
        && model.kind(member) == ElementKind::ReferenceUsage
        && direction_of(model, member) == Some("in");
    if !model.kind(member).is_a(ElementKind::Expression) && !walked {
        return None;
    }
    match model.kind(owner) {
        ElementKind::IfActionUsage => Some("if condition"),
        // `loop { ... } until n == 7;` stops once the condition holds,
        // which is the opposite of what a `while` asks. The standard has
        // the `untilArgument` be the loop's third parameter -- after the
        // `while` (or the empty one a bare `loop` is handed) and the body
        // -- and drawn under `while condition` it said the loop ran for
        // as long as `n == 7`.
        ElementKind::WhileLoopActionUsage if is_until_argument(model, owner, member) => {
            Some("until condition")
        }
        ElementKind::WhileLoopActionUsage => Some("while condition"),
        ElementKind::ForLoopActionUsage => Some("for iterator"),
        _ => None,
    }
}

/// Is `member` what a `while` loop asks after each pass, rather than
/// before it?
///
/// `deriveWhileLoopActionUsageUntilArgument` -- the `untilArgument` is the
/// third input parameter, the first two being what the loop asks before
/// each pass (empty for a bare `loop`) and the body it repeats.
fn is_until_argument(model: &Model, owner: ElementId, member: ElementId) -> bool {
    model
        .owned(owner)
        .iter()
        .copied()
        .filter(|&child| direction_of(model, child) == Some("in"))
        .nth(2)
        == Some(member)
}

/// The comments written about anything on the canvas, as notes joined to
/// what they are about.
///
/// `annotation-node` is a node of the drawing and `annotation-link` the
/// dashed line to what it annotates -- a comment listed nowhere says
/// something about nothing in particular.
fn notes_of(
    model: &Model,
    scope: ElementId,
    (index, place): (&HashMap<ElementId, usize>, Place),
    nodes: &mut Vec<Node>,
    edges: &mut Vec<Edge>,
    loose: &mut Loose,
) {
    // what an element documents about itself is its own
    // `documentation-compartment`, and no note beside it
    let written = model
        .owned(scope)
        .iter()
        .filter(|&&child| model.kind(child) != ElementKind::Documentation)
        .filter_map(|&child| Some((child, note_of(model, child)?)));
    for (child, note) in written {
        let named = annotated(model, child);
        // What a note is about is a box, or a line of one:
        // `annotation-link` may end on an
        // `element-inside-textual-compartment`, the feature where its
        // owner's box lists it. `comment about B::u` with `u` a line of
        // `B` is joined to that line and not left out for want of a box.
        let line_of = |target: ElementId| {
            let at = *index.get(&model.owner(target)?)?;
            let line = spelled(model.effective_name(target)?);
            lines(&nodes[at])
                .any(|listed| listed.name == line)
                .then_some((Spot::Box(at, None), Some(line)))
        };
        let mut about: Vec<(Spot, Option<String>)> = Vec::new();
        for &target in &named {
            let spot = place(target).map(|spot| (spot, None));
            match spot.or_else(|| line_of(target)) {
                Some(drawn) => about.push(drawn),
                None if library_feature(model, child) => {}
                None => loose.not_drawn.push(format!(
                    "{} about {}",
                    keyword(model.kind(child)),
                    mentioned(model, target)
                )),
            }
        }
        // `#Safety part def Boiler;` -- `PrefixMetadataAnnotation :
        // Annotation = '#' annotatingElement = PrefixMetadataUsage`, so
        // what a prefix annotates is whatever it stands before. Only
        // where it names nothing, though: `comment about u` inside `A`
        // is about `u`, and with `u` off the canvas it is about nothing
        // drawn, not about `A`.
        if named.is_empty() {
            let owner = model.owner(child).and_then(|owner| index.get(&owner));
            about.extend(owner.map(|&at| (Spot::Box(at, None), None)));
        }
        if about.is_empty() {
            continue;
        }
        let from = Spot::Box(nodes.len(), None);
        nodes.push(note);
        // the line carries nothing: what the note was declared as is
        // written inside it, and `rel-name` is the name of an annotation,
        // which the notation has no way to give one
        for (to, line) in about {
            join(
                (&from, &to),
                Relation::Annotation,
                None,
                nodes,
                edges,
                loose,
            );
            // the line of the box the link stops at, where it is about one
            if let Some(edge) = edges.last_mut() {
                edge.ends.1 = line;
            }
        }
    }
}

/// What an annotating element names as what it is about.
fn annotated(model: &Model, element: ElementId) -> Vec<ElementId> {
    model
        .owned(element)
        .iter()
        .filter(|&&rel| model.kind(rel) == ElementKind::Annotation)
        .filter_map(|&rel| model.get(rel, "annotatedElement")?.as_id())
        .collect()
}

/// The note an annotating element is drawn as, when it is one.
///
/// `comment-node` holds the prose of a comment, under `\u{ab}comment\u{bb}`
/// and its `Identification ('locale' STRING_VALUE)?` where it declares
/// either (`comment-with-keyword`), and bare where it declares neither.
/// `documentation-node` is the same under `\u{ab}doc\u{bb}`, and
/// `textual-representation-node` under `\u{ab}rep\u{bb}` with its
/// `language-string` before the text.
/// `metadata-feature-annotation-node` is the same folded-corner note with
/// `\u{ab}metadata\u{bb}`, what it was declared as, and the values it sets
/// (`metadata-feature-name-value-list`).
fn note_of(model: &Model, element: ElementId) -> Option<Node> {
    let kind = model.kind(element);
    let (keyword, name, lines) = match kind {
        ElementKind::Comment | ElementKind::Documentation => {
            // a note holds prose and nothing else, so it is drawn as a
            // first line and the ones the wrapping put after it
            //
            // A comment with no words in it is nothing to draw: an
            // empty box on a line to something it says nothing about.
            let mut prose = wrapped(model.maybe(element, "body")?.as_str()?, PROSE).into_iter();
            let mut declared = called(model, element)
                .map(|name| identified(model, element, name))
                .unwrap_or_default();
            if let Some(locale) = model.maybe(element, "locale").and_then(Value::as_str) {
                declared.push_str(&format!(" locale {}", quoted(locale)));
            }
            let declared = declared.trim_start().to_string();
            let word = match kind {
                ElementKind::Documentation => "doc",
                _ if declared.is_empty() => "",
                _ => "comment",
            };
            let first = match declared.is_empty() {
                true => prose.next()?,
                false => declared,
            };
            let rest: Vec<Feature> = prose.map(Feature::prose).collect();
            // one that declares something and says nothing is no note
            // either
            if !word.is_empty() && rest.is_empty() && model.kind(element) == ElementKind::Comment {
                return None;
            }
            (word.to_string(), first, rest)
        }
        // `rep R1 language "Python" /* ... */`. What the builder keeps of
        // an expression's own text is a representation of that
        // expression, which it names; one a model wrote names nothing.
        ElementKind::TextualRepresentation
            if model.maybe(element, "representedElement").is_none() =>
        {
            let language = model.maybe(element, "language")?.as_str()?;
            let language = format!("language {}", quoted(language));
            let prose = wrapped(model.maybe(element, "body")?.as_str()?, PROSE)
                .into_iter()
                .map(Feature::prose);
            match called(model, element) {
                Some(name) => (
                    "rep".to_string(),
                    identified(model, element, name),
                    std::iter::once(Feature::prose(language))
                        .chain(prose)
                        .collect(),
                ),
                None => ("rep".to_string(), language, prose.collect()),
            }
        }
        // `#Safety` names no metadata usage of its own, so what it is
        // typed by is the whole of its declaration
        ElementKind::MetadataUsage => (
            keyword(ElementKind::MetadataUsage),
            match model.effective_name(element) {
                Some(named) => box_label(model, element, named),
                None => type_name(model, element)?,
            },
            // `metadata-feature-name-value-list = (metadata-feature-name
            // '=' expression-text)*`: the name and the value, and none of
            // the `ref :>>` the body redefines the feature with
            features_of(model, element)
                .into_iter()
                .map(|(_, line)| Feature {
                    value: line.value,
                    ..Feature::prose(line.name)
                })
                .collect(),
        ),
        _ => return None,
    };
    Some(Node {
        id: element,
        name,
        keyword,
        compartments: vec![Compartment { label: "", lines }],
        is_abstract: false,
        rounded: false,
        dashed: false,
        shape: Shape::Note,
        children: Vec::new(),
        links: Vec::new(),
        heading: None,
        doors: 0,
    })
}

/// What satisfies each requirement, by the assertions that say so.
///
/// `satisfy r by p;` is drawn as a line where both ends are on the
/// canvas, and where they are not the requirement said nothing about
/// being satisfied at all. The standard keeps a `satisfies-compartment`
/// for it.
fn satisfiers(model: &Model) -> HashMap<ElementId, Vec<(ElementId, String)>> {
    let mut out: HashMap<ElementId, Vec<(ElementId, String)>> = HashMap::new();
    let assertions = model.ids().filter_map(|id| {
        model
            .kind(id)
            .is_a(ElementKind::SatisfyRequirementUsage)
            .then_some(())?;
        // `not satisfy r by p;` asserts that it does not, and a list of
        // what satisfies a requirement is no place to say so
        (!model.flag(id, "isNegated")).then_some(())?;
        let requirement = single_reference(model, id, "satisfiedRequirement")?;
        let by = satisfier_of(model, id)?;
        Some((requirement, by, called(model, by)?))
    });
    for (requirement, by, name) in assertions {
        let listed = out.entry(requirement).or_default();
        if !listed.iter().any(|(drawn, _)| *drawn == by) {
            listed.push((by, name.to_string()));
        }
    }
    out
}

/// Who performs each action, by the actions they say they perform.
///
/// `part torqueGenerator { perform providePower.generateTorque; }` is how
/// a model says which part carries out a step of a flow, and the standard
/// keeps a `performed-by-compartment` for exactly that. The performer is
/// whatever owns the `perform`, and it is rarely inside the action being
/// drawn, so the whole model is asked.
fn performers(model: &Model) -> HashMap<ElementId, Vec<String>> {
    let mut out: HashMap<ElementId, Vec<String>> = HashMap::new();
    let performances = model.ids().filter_map(|id| {
        (model.kind(id) == ElementKind::PerformActionUsage).then_some(())?;
        // only the form that names an action already declared elsewhere:
        // `perform action a;` declares the action it performs, and a box
        // saying it is performed by its own owner says nothing
        // -- `perform flow.step;` performs the step at the end of the chain
        let performed = referenced_feature(model, id)?;
        Some((performed, model.effective_name(model.owner(id)?)?))
    });
    for (performed, name) in performances {
        let listed = out.entry(performed).or_default();
        if !listed.iter().any(|drawn| drawn == name) {
            listed.push(name.to_string());
        }
    }
    out
}

/// The `performed-by-compartment` of one box, when anything says it
/// performs what the box stands for. Only an interconnection view has
/// one: a `perform` names a feature, never a definition, so a definition
/// diagram has no box for it to belong to.
fn performed_by(performers: &HashMap<ElementId, Vec<String>>, node: ElementId) -> Vec<Feature> {
    performers
        .get(&node)
        .into_iter()
        .flatten()
        .map(|name| Feature::prose(name.clone()))
        .collect()
}

/// The relationships of a definition whose other end is not drawn, in the
/// words the standard writes them with (`relationship-name = 'defines' |
/// 'defined by' | 'specializes' | ... | 'subsets' | ...`).
///
/// A specialization of something outside the drawing was simply dropped,
/// which leaves `part def Millis :> Integer` reading as a definition that
/// specializes nothing.
fn unlisted_relationships(
    model: &Model,
    definition: ElementId,
    index: &HashMap<ElementId, usize>,
) -> Vec<Feature> {
    let mut out = Vec::new();
    for &rel in model.owned(definition) {
        // what the language implies the author did not say: `part y = new
        // B();` has `B` specialize `Part` by implication, and a box that
        // said so read differently from its sibling for nothing written
        if model.flag(rel, "isImplied") {
            continue;
        }
        let (written, property) = match model.kind(rel) {
            ElementKind::Subclassification => ("specializes", "superclassifier"),
            ElementKind::Specialization => ("specializes", "general"),
            ElementKind::Subsetting => ("subsets", "subsettedFeature"),
            _ => continue,
        };
        let Some(target) = model.maybe(rel, property).and_then(Value::as_id) else {
            continue;
        };
        let Some(name) = model.name(target).filter(|_| !index.contains_key(&target)) else {
            continue;
        };
        let line = Feature::named(written.to_string(), name.to_string());
        if !out.contains(&line) {
            out.push(line);
        }
    }
    out
}

/// A member the standard lists that is a relationship rather than a
/// feature: what a view exposes, and the expression a package filters by.
fn shown_relationship(model: &Model, member: ElementId) -> Option<(&'static str, Feature)> {
    // What an `if` or a loop asks has no name of its own, only the text
    // it was written as, and goes in a compartment named for the question
    if let Some(label) = condition_compartment(model, member) {
        let asked = match model.kind(member) {
            ElementKind::ReferenceUsage => {
                let walked = model.owned(member).iter();
                let walked = walked
                    .copied()
                    .find_map(|it| model.maybe(it, "value")?.as_id());
                written_text(model, walked?)?
            }
            _ => written_text(model, member)?,
        };
        // A loop keeps the name it binds apart from the sequence it
        // iterates over, because they are two members of it. The
        // compartment shows the iteration the way it was written.
        let owner = model.owner(member)?;
        let bound = (model.kind(owner) == ElementKind::ForLoopActionUsage)
            .then(|| {
                model
                    .owned(owner)
                    .iter()
                    .find(|&&child| model.kind(child) == ElementKind::ReferenceUsage)
                    .and_then(|&child| model.name(child))
            })
            .flatten();
        return Some((
            label,
            Feature::prose(match bound {
                Some(bound) => format!("{bound} in {asked}"),
                None => asked,
            }),
        ));
    }
    let (compartment, keyword) = match model.kind(member) {
        ElementKind::MembershipExpose | ElementKind::NamespaceExpose => ("exposes", "expose"),
        ElementKind::ElementFilterMembership => ("filters", "filter"),
        // `documentation-compartment` holds what an element documents
        // about itself. The compartment is already labelled `doc`, so the
        // prose stands on its own. (What it says in another language is
        // a `textual-representation-node` beside it, not a line here.)
        ElementKind::Documentation => ("doc", ""),
        _ => return None,
    };
    // none of these names an element: what each says is the text it was
    // written as -- the name exposed, the expression filtered by, or the
    // prose itself, which is kept whole here and broken by [`fill_prose`],
    // the only place that knows how wide the box holding it has become
    let named = model
        .maybe(member, "body")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| written_text(model, member))?;
    Some((compartment, Feature::named(keyword.to_string(), named)))
}

/// A block of prose as compartment lines.
///
/// Where a comment was broken is where it fitted the source, not a box, so
/// the words are run together and broken again to a width a box can hold
/// -- a paragraph left on one line would set the width of everything drawn
/// beside it. The standard writes `…` where a compartment holds more than
/// it shows.
fn wrapped(text: &str, room: usize) -> Vec<String> {
    /// Lines of prose a box shows before the rest is left unsaid.
    const MOST: usize = 6;

    // the `*` margin of a block comment is decoration, not what it says
    fn said(line: &str) -> &str {
        line.trim().trim_start_matches('*').trim()
    }
    let mut lines: Vec<String> = Vec::new();
    for word in text.lines().flat_map(|line| said(line).split_whitespace()) {
        match lines.last_mut() {
            Some(line) if columns(line) + 1 + columns(word) <= room => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    if lines.len() > MOST {
        lines.truncate(MOST);
        lines[MOST - 1].push('\u{2026}');
    }
    lines
}

/// The width prose is broken to where a box is no wider than its prose.
const PROSE: usize = 48;

/// Break the prose in a box to the width the box already has.
///
/// A `doc` is the one compartment line long enough to need breaking, and
/// breaking it to a width of its own leaves it ragged inside a box that
/// something else has already made wider. So it is broken last, to
/// whatever room the rest of the box takes, and sets the width itself
/// only where it is the widest thing in there.
fn fill_prose(name: &str, compartments: &mut [Compartment]) {
    let counted = |text: &str| columns(text);
    // the name is set bold, which takes more room than its characters say
    let mut room = PROSE.max(counted(name) * 11 / 10);
    for compartment in compartments.iter() {
        if compartment.label == PROSE_COMPARTMENT {
            continue;
        }
        room = room.max(counted(compartment.label));
        for line in &compartment.lines {
            room = room.max(counted(&line.label()));
        }
    }
    for compartment in compartments
        .iter_mut()
        .filter(|held| held.label == PROSE_COMPARTMENT)
    {
        compartment.lines = compartment
            .lines
            .iter()
            .flat_map(|line| {
                // `\u{ab}rep\u{bb}` says which language the prose is in,
                // which is said once however long the prose runs
                let keyword = line.keyword.clone();
                wrapped(&line.name, room)
                    .into_iter()
                    .enumerate()
                    .map(move |(at, said)| Feature {
                        keyword: if at == 0 {
                            keyword.clone()
                        } else {
                            String::new()
                        },
                        ..Feature::prose(said)
                    })
            })
            .collect();
    }
}

/// The compartment the standard puts an element's own prose in.
const PROSE_COMPARTMENT: &str = "doc";

/// The text an element was written as, where the build kept one -- on the
/// element itself, or on the expression it owns.
fn written_text(model: &Model, element: ElementId) -> Option<String> {
    std::iter::once(element)
        .chain(model.owned(element).iter().copied())
        .find_map(|holder| {
            model
                .owned(holder)
                .iter()
                .filter(|&&rep| model.kind(rep) == ElementKind::TextualRepresentation)
                .find_map(|&rep| model.maybe(rep, "body")?.as_str().map(str::to_string))
        })
}

/// Was the element declared `abstract`? A definition that is has no
/// instances of its own, which the drawing is expected to say.
fn is_abstract(model: &Model, element: ElementId) -> bool {
    model.flag(element, "isAbstract") && !model.flag(element, "isVariation")
}

/// The direction a feature was declared with, when it declares one.
fn direction_of(model: &Model, feature: ElementId) -> Option<&'static str> {
    match model.maybe(feature, "direction") {
        Some(Value::EnumLit(direction)) => Some(direction),
        _ => None,
    }
}

/// The multiplicity a usage was declared with, as the text between its
/// brackets: `[4]`, `[0..1]`, `[*]`.
fn multiplicity_of(model: &Model, usage: ElementId) -> Option<String> {
    let Some(Value::Ref(range)) = model.get(usage, "multiplicity") else {
        return None;
    };
    let bound = |name: &str| -> Option<String> {
        let Some(Value::Ref(bound)) = model.maybe(*range, name) else {
            return None;
        };
        Some(expression_text(model, *bound))
    };
    match (bound("bound"), bound("lowerBound"), bound("upperBound")) {
        // (a document lists its bounds, and says which is the upper one)
        (Some(only), _, _) | (None, None, Some(only)) => Some(format!("[{only}]")),
        (None, Some(lower), Some(upper)) => Some(format!("[{lower}..{upper}]")),
        _ => None,
    }
}

/// The multiplicity and what is said after it: `[1..*] ordered nonunique`.
/// `MultiplicityProperties` belongs to the multiplicity in the grammar, and
/// a list drawn without them reads as a set.
fn multiplicity_and_order(model: &Model, usage: ElementId) -> Option<String> {
    let mut written = multiplicity_of(model, usage).unwrap_or_default();
    if model.flag(usage, "isOrdered") {
        written.push_str(" ordered");
    }
    if model.maybe(usage, "isUnique") == Some(&Value::Bool(false)) {
        written.push_str(" nonunique");
    }
    (!written.is_empty()).then_some(written)
}

/// The value a usage was declared with, as the clause that set it:
/// ` = 1200.0` for a value, ` := x` for an initial one, and either with
/// `default` in front where it is only a default.
///
/// `attribute x default = 3;` can be overridden where `attribute x = 3;`
/// cannot, and writing the first as the second said the value was bound.
fn value_of(model: &Model, usage: ElementId) -> Option<String> {
    let membership = model
        .owned(usage)
        .iter()
        .copied()
        .find(|&child| model.kind(child) == ElementKind::FeatureValue)?;
    let Some(Value::Ref(expression)) = model.maybe(membership, "value") else {
        return None;
    };
    let wrote = if model.flag(membership, "isInitial") {
        ":="
    } else {
        "="
    };
    let default = if model.flag(membership, "isDefault") {
        " default"
    } else {
        ""
    };
    Some(format!(
        "{default} {wrote} {}",
        expression_text(model, *expression)
    ))
}

/// An expression the way the source wrote it: a literal renders its value,
/// anything else kept its text when it was built.
fn expression_text(model: &Model, expression: ElementId) -> String {
    if model.kind(expression) == ElementKind::LiteralInfinity {
        return "*".to_string();
    }
    match model.maybe(expression, "value") {
        Some(Value::Int(int)) => return int.to_string(),
        Some(Value::Real(real)) => return format!("{real:?}"),
        Some(Value::Bool(bool)) => return bool.to_string(),
        // written back the way SysML quotes it, or `"say \"hi\""` comes
        // out as `"say "hi""`, which reads as two strings and a name
        Some(Value::String(string)) => return quoted(string),
        _ => {}
    }
    // a non-literal expression carries the text it was written as
    model
        .owned(expression)
        .iter()
        .copied()
        .find(|&child| model.kind(child) == ElementKind::TextualRepresentation)
        .and_then(|written| model.maybe(written, "body"))
        .and_then(|body| body.as_str())
        .unwrap_or("...")
        .to_string()
}

/// A string literal as SysML writes one: in double quotes, with what
/// KerML's `ESCAPE_SEQUENCE` spells escaped again.
fn quoted(string: &str) -> String {
    let mut out = String::from("\"");
    for ch in string.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// The type name of a usage, read off the `FeatureTyping` that name
/// resolution reified for its `:` clause -- or, where it wrote no `:`
/// clause, off whatever it subsets or redefines.
///
/// `part big :> engine;` is a part of the same kind `engine` is; drawing
/// it bare says less than the model does, and leaves a box that looks
/// like it stands for nothing in particular.
///
/// A feature typed by more than one type names each: `part p : B, C;` is
/// both, and naming the first said it was a `B` and nothing else.
fn type_name(model: &Model, usage: ElementId) -> Option<String> {
    let declared: Vec<&str> = model
        .types_of(usage)
        .filter_map(|ty| called(model, ty))
        .collect();
    if !declared.is_empty() {
        return Some(declared.join(", "));
    }
    called(model, resolved_type(model, usage)?).map(str::to_string)
}

/// What an element is called in a drawing: its name, or the short name
/// where that is all it declares. `part def <S>;` is called `S`, and
/// reading only the name left it out of every drawing.
fn called(model: &Model, element: ElementId) -> Option<&str> {
    model
        .effective_name(element)
        .or_else(|| model.effective_short_name(element))
}

/// What a feature is typed by, following what it subsets, redefines or
/// references until a type turns up.
///
/// A declared typing answers straight away. Otherwise `part big :> engine`
/// is one of whatever `engine` is, so the walk carries on from there. It
/// never has to decide what to do with something that is not a feature:
/// what a feature subsets, redefines or references is a feature too, which
/// is why `:> Fuel` for an `item def Fuel` leaves that name unresolved
/// rather than arriving here.
fn resolved_type(model: &Model, usage: ElementId) -> Option<ElementId> {
    let mut visited = HashSet::new();
    let mut queue = std::collections::VecDeque::from([usage]);
    while let Some(current) = queue.pop_front() {
        if !visited.insert(current) {
            continue;
        }
        if let Some(target) = model.type_of(current) {
            return Some(target);
        }
        for &rel in model.owned(current) {
            let names = match model.kind(rel) {
                ElementKind::Subsetting => "subsettedFeature",
                ElementKind::Redefinition => "redefinedFeature",
                ElementKind::ReferenceSubsetting => "referencedFeature",
                _ => continue,
            };
            if let Some(&Value::Ref(target)) = model.maybe(rel, names) {
                queue.push_back(target);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dependency and a comment written beside the definitions
    /// rather than inside one of them, as most models write them.
    const BESIDE: &str =
        "part def A;\npart def B;\ndependency A to B;\ncomment about A /* why */\n";

    /// One definition drawn with nothing beside it, so that what it owns
    /// is listed in its compartments: a feature typed by a definition
    /// that is drawn too is a node of its own.
    fn alone(ws: &sysml_semantics::Workspace, name: &str) -> Diagram {
        let only = ws
            .named_elements()
            .find(|(_, declared)| *declared == name)
            .map(|(id, _)| id)
            .unwrap();
        definition_diagram(ws.model(), &[only])
    }

    #[test]
    fn a_part_that_declares_only_what_it_refers_to_answers_to_that_name() {
        // `part ::> v` declares neither name nor short name, so KerML's
        // effective-name rule lends it the one it refers to; reading
        // declared names alone left it out of the drawing entirely
        let ws = resolved("part def V;\npart def Sys {\n\tpart v : V;\n\tpart ::> v;\n}\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let sys = diagram
            .nodes
            .iter()
            .find(|node| node.name == "Sys")
            .expect("the definition is drawn");
        let parts: Vec<&str> = sys
            .compartments
            .iter()
            .filter(|compartment| compartment.label == "parts")
            .flat_map(|compartment| compartment.lines.iter().map(|line| line.name.as_str()))
            .collect();
        // (the `v` it refers to is drawn as a node, joined to the `V`
        // that defines it, and is not listed a second time)
        assert_eq!(parts, ["v"]);
        assert!(diagram.nodes.iter().any(|node| node.name == "v"));
    }

    #[test]
    fn a_keyworded_member_is_drawn_as_one_line_not_two() {
        // each of these is composite as well as keyworded, and must not
        // get a composition diamond beside its own line
        let ws = resolved(
            "action def B;\n\
             state def S;\n\
             constraint def K;\n\
             part def Sys {\n\
             \tperform action b : B;\n\
             \texhibit state s : S;\n\
             \tassert constraint k : K;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let drawn: Vec<Relation> = diagram.edges.iter().map(|edge| edge.relation).collect();
        assert_eq!(
            drawn,
            [Relation::Perform, Relation::Exhibit, Relation::Assert]
        );
    }

    #[test]
    fn a_keyword_is_the_one_the_notation_writes_not_the_metaclass_name() {
        // each of these reads out of the metaclass as something the
        // language has no word for: «fork node», «reference», «boolean
        // expression»
        for (kind, written) in [
            (ElementKind::ForkNode, "fork"),
            (ElementKind::JoinNode, "join"),
            (ElementKind::MergeNode, "merge"),
            (ElementKind::DecisionNode, "decide"),
            (ElementKind::ReferenceUsage, "ref"),
            (ElementKind::Membership, "alias"),
            (ElementKind::TextualRepresentation, "rep"),
            (ElementKind::BindingConnector, "binding"),
            (ElementKind::BindingConnectorAsUsage, "binding"),
            (ElementKind::Invariant, "inv"),
            (ElementKind::BooleanExpression, "bool"),
            (ElementKind::Expression, "expr"),
        ] {
            assert_eq!(keyword(kind), written);
        }
    }

    #[test]
    fn a_comment_with_no_words_in_it_is_not_a_note() {
        let ws = resolved("part def A;\ncomment about A /* */\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(diagram.nodes.len(), 1);
        assert_eq!(diagram.edges, Vec::new());
    }

    #[test]
    fn a_definition_that_specializes_itself_is_joined_to_nothing() {
        let ws = resolved("part def C :> C;\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(diagram.nodes.len(), 1);
        assert_eq!(diagram.edges, Vec::new());
    }

    #[test]
    fn a_dependency_beside_the_definitions_is_still_drawn() {
        // the CLI draws a file's top-level elements, so the dependency
        // is a sibling of every root rather than a descendant of one
        let ws = resolved(BESIDE);
        let roots = ws.file_roots(0).to_vec();
        let diagram = definition_diagram(ws.model(), &roots);
        assert_eq!(
            diagram
                .edges
                .iter()
                .filter(|edge| edge.relation == Relation::Dependency)
                .count(),
            1
        );
        assert_eq!(
            diagram
                .edges
                .iter()
                .filter(|edge| edge.relation == Relation::Annotation)
                .count(),
            1
        );
    }

    #[test]
    fn overlapping_roots_draw_a_dependency_and_a_note_once_each() {
        let ws = resolved(BESIDE);
        let root = ws.root();
        let once = definition_diagram(ws.model(), &[root]);
        let twice = definition_diagram(ws.model(), &[root, root]);
        assert_eq!(twice.nodes.len(), once.nodes.len());
        assert_eq!(twice.edges.len(), once.edges.len());
    }

    #[test]
    fn a_special_kind_of_member_keeps_its_own_heading() {
        // every one of these is a subtype of a kind that has a
        // compartment of its own, and must not be filed under it (the
        // plain ones name no definition: typed by one that is drawn, each
        // would be a node of its own and no line here)
        let ws = resolved(
            "requirement def R;\n\
             state def S;\n\
             use case def U;\n\
             analysis def An;\n\
             verification def V;\n\
             item def I;\n\
             metadata def M;\n\
             part def Holder {\n\
             \tuse case u;\n\
             \tanalysis an;\n\
             \tverification v;\n\
             \texhibit state es : S;\n\
             \tinclude use case iu : U;\n\
             \tsatisfy requirement sr : R;\n\
             \titem it;\n\
             \tmetadata md : M;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let holder = diagram
            .nodes
            .iter()
            .find(|node| node.name == "Holder")
            .expect("the part definition is drawn");
        let filed: Vec<(&str, &str)> = holder
            .compartments
            .iter()
            .flat_map(|compartment| {
                compartment
                    .lines
                    .iter()
                    .map(move |line| (compartment.label, line.name.as_str()))
            })
            .collect();
        assert_eq!(
            filed,
            [
                ("use cases", "u"),
                ("analyses", "an"),
                ("verifications", "v"),
                ("exhibit states", "es"),
                ("include use cases", "iu"),
                ("satisfy requirements", "sr"),
                ("items", "it"),
                ("metadata", "md"),
            ]
        );
    }

    #[test]
    fn no_compartment_is_shadowed_by_a_more_general_one() {
        // a row whose kind is a subtype of an earlier row's is never
        // reached, and its members are filed under that earlier heading
        for (nth, (kind, label)) in COMPARTMENTS.iter().enumerate() {
            for (over, (general, above)) in COMPARTMENTS[..nth].iter().enumerate() {
                assert!(
                    !kind.is_a(*general),
                    "`{label}` (row {nth}) never answers: `{above}` (row {over}) does"
                );
            }
        }
    }
    use crate::tests::resolved;

    /// What a box says of itself, for one internal view.
    fn boxes(source: &str, owner: &str) -> Vec<(String, Vec<String>)> {
        let ws = resolved(source);
        let model = ws.model();
        let target = model
            .descendants(ws.root())
            .into_iter()
            .find(|&id| model.name(id) == Some(owner))
            .expect("the owner is declared");
        interconnection_diagram(model, target)
            .nodes
            .iter()
            .map(|node| (node.name.clone(), lines(node).map(Feature::label).collect()))
            .collect()
    }

    #[test]
    fn a_box_says_what_the_model_says_of_the_part() {
        // the type it was declared with and how many of it there are --
        // and where it wrote no type, none: what it subsets is the line
        // to `wheels`, and `spare : Wheel` is a typing nobody declared
        let drawn = boxes(
            "part def Wheel;\n\
             part def V {\n\
             \tpart wheels : Wheel[4];\n\
             \tpart spare :> wheels;\n\
             }\n",
            "V",
        );
        let names: Vec<&str> = drawn.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["wheels : Wheel[4]", "spare"]);
    }

    #[test]
    fn a_part_carries_what_its_type_inherits() {
        // the type of a part is not on the canvas, and neither is what
        // that type specializes, so a box has to say what it holds all
        // the way up -- and a redefinition says the value while leaving
        // the type to what it redefines
        let drawn = boxes(
            "attribute def Volt;\n\
             part def Base {\n\
             \tattribute forwardVoltage : Volt;\n\
             \tpart inner;\n\
             }\n\
             part def Led :> Base { attribute lit; }\n\
             part def Board {\n\
             \tpart statusLed : Led {\n\
             \t\tattribute :>> forwardVoltage = 2;\n\
             \t}\n\
             }\n",
            "Board",
        );
        assert_eq!(drawn.len(), 1, "{drawn:?}");
        let (name, features) = &drawn[0];
        assert_eq!(name, "statusLed : Led");
        assert_eq!(features, &[":>> forwardVoltage = 2", "^lit"]);
    }

    #[test]
    fn a_definition_is_assembled_from_what_it_inherits_too() {
        // and the connection its supertype declared holds, because both
        // faces of a redeclared part reach the one box drawn for it
        let drawn = boxes(
            "part def Motor;\n\
             part def Big :> Motor;\n\
             part def Chassis;\n\
             part def Base {\n\
             \tpart motor : Motor;\n\
             \tpart chassis : Chassis;\n\
             \tconnect motor to chassis;\n\
             }\n\
             part def Uprated :> Base { part redefines motor : Big; }\n",
            "Uprated",
        );
        let names: Vec<&str> = drawn.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["motor : Big", "^chassis : Chassis"]);

        let ws = resolved(
            "part def Motor;\npart def Big :> Motor;\npart def Chassis;\n\
             part def Base {\n\tpart motor : Motor;\n\tpart chassis : Chassis;\n\
             \tconnect motor to chassis;\n}\n\
             part def Uprated :> Base { part redefines motor : Big; }\n",
        );
        let model = ws.model();
        let uprated = model
            .descendants(ws.root())
            .into_iter()
            .find(|&id| model.name(id) == Some("Uprated"))
            .unwrap();
        let diagram = interconnection_diagram(model, uprated);
        assert_eq!(diagram.edges.len(), 1, "{:?}", diagram.edges);
        assert_eq!(diagram.edges[0].relation, Relation::Connection);
    }

    #[test]
    fn a_definition_is_joined_to_what_it_is_made_of() {
        // A port definition nothing is joined to reads as one nothing
        // uses, which is not what the model said. Values and items are
        // held the same way; a `ref` names something the definition
        // does not own, and behaviour is not what it is made of.
        let ws = resolved(
            "attribute def Volt;\n\
             item def Fuel;\n\
             port def Pin;\n\
             part def Wheel;\n\
             part def Driver;\n\
             action def Spin;\n\
             part def Car {\n\
             \tpart w : Wheel;\n\
             \tport p : Pin;\n\
             \tattribute v : Volt;\n\
             \titem f : Fuel;\n\
             \tref part driver : Driver;\n\
             \taction s : Spin;\n\
             }\n\
             calc def Trip { in item load : Fuel; }\n",
        );
        let model = ws.model();
        let diagram = definition_diagram(model, &[ws.root()]);
        let name = |at: usize| diagram.nodes[at].name.as_str();
        let joined = |relation| {
            let mut out: Vec<&str> = diagram
                .edges
                .iter()
                .filter(|edge| edge.relation == relation)
                .map(|edge| name(edge.to))
                .collect();
            out.sort_unstable();
            out
        };
        // `composite-feature-membership` runs from `&type-node` to
        // `&usage-node`: each diamond ends on the feature, and the
        // feature is joined to what defines it.
        //
        // an action a definition owns is composite too -- the standard
        // has `Parts::Part::ownedActions` for exactly that
        assert_eq!(joined(Relation::Composition), ["f", "s", "w"]);
        assert_eq!(
            joined(Relation::Definition),
            ["Driver", "Fuel", "Fuel", "Pin", "Spin", "Volt", "Wheel"]
        );
        // `ref` says reference outright, and so does a direction: a parameter is
        // not part of what its owner is. So does being an attribute --
        // `validateAttributeUsageIsReference` -- so `attribute v : Volt` is drawn
        // with the hollow diamond. A port is one as well:
        // `validatePortUsageIsReference` says a port owned by anything that is
        // not itself a port is referential, since `port p : Pin` says where a Car
        // connects and not what one is made of.
        assert_eq!(joined(Relation::Reference), ["driver", "load", "p", "v"]);
        // and no diamond ends on a definition
        assert!(diagram
            .edges
            .iter()
            .filter(|edge| matches!(edge.relation, Relation::Composition | Relation::Reference))
            .all(|edge| diagram.nodes[edge.to].rounded));
    }

    #[test]
    fn a_connection_with_named_ends_is_drawn() {
        // `l ::> a.p` names the end it gives the path of
        for ends in ["a.p to b.p", "l ::> a.p to r ::> b.p"] {
            let ws = resolved(&format!(
                "part def X {{ port p; }}\n\
                 part def V {{ part a : X; part b : X; connect {ends}; }}\n"
            ));
            let model = ws.model();
            let v = model
                .descendants(ws.root())
                .into_iter()
                .find(|&id| model.name(id) == Some("V"))
                .expect("V is declared");
            let drawn = interconnection_diagram(model, v)
                .edges
                .iter()
                .filter(|edge| edge.relation == Relation::Connection)
                .count();
            assert_eq!(drawn, 1, "{ends}");
        }
    }

    #[test]
    fn what_a_feature_subsets_or_redefines_is_drawn() {
        // The standard's type relationships are `subclassification |
        // subsetting | definition | redefinition | composite-feature-
        // membership | noncomposite-feature-membership`. Between two
        // definitions the specialization is a subclassification; the
        // same thing between two usages is a subsetting, and a
        // redeclaration of one a redefinition.
        let ws = resolved(
            "part def A;\n\
             part def Big :> A;\n\
             part def Rig {\n\
             \tpart a1 : A;\n\
             \tpart a2 :> a1;\n\
             \tpart a3 redefines Rig::a1 : Big;\n\
             }\n",
        );
        let model = ws.model();
        let rig = model
            .descendants(ws.root())
            .into_iter()
            .find(|&id| model.name(id) == Some("Rig"))
            .expect("Rig is declared");
        let diagram = interconnection_diagram(model, rig);
        let mut drawn: Vec<(&str, Relation)> = diagram
            .edges
            .iter()
            .map(|edge| (diagram.nodes[edge.to].name.as_str(), edge.relation))
            .collect();
        drawn.sort_by_key(|(name, relation)| (name.to_string(), format!("{relation:?}")));
        assert_eq!(
            drawn,
            [
                ("a1 : A", Relation::Redefinition),
                ("a1 : A", Relation::Subsetting)
            ]
        );
        // and each line carries the head the standard gives it
        let svg = crate::render(&diagram, &crate::Style::default());
        assert!(svg.contains("url(#redefinition)"), "{svg}");
        assert!(svg.contains("url(#subsetting)"), "{svg}");
    }

    #[test]
    fn a_negated_assertion_is_not_drawn_as_one_that_holds() {
        // `not satisfy r by p;` says p does not, and there is no line
        // here for "does not" -- drawing the same one as `satisfy`
        // would put the opposite of the model on the canvas.
        let ws = resolved(
            "part def A;\n\
             requirement def R;\n\
             part def Rig { part a : A; satisfy requirement r : R by a; }\n\
             part def Bad { part a : A; not satisfy requirement r : R by a; }\n",
        );
        let model = ws.model();
        let inside = |name: &str| {
            let owner = model
                .descendants(ws.root())
                .into_iter()
                .find(|&id| model.name(id) == Some(name))
                .expect("declared");
            interconnection_diagram(model, owner)
                .edges
                .iter()
                .filter(|edge| edge.relation == Relation::Satisfy)
                .count()
        };
        assert_eq!(inside("Rig"), 1);
        assert_eq!(inside("Bad"), 0);
    }

    #[test]
    fn a_feature_of_its_own_type_is_drawn_all_the_same() {
        // `part subparts : Assembly;` inside `Assembly` is a membership
        // like any other, and the standard exempts none from being
        // drawn. Leaving it out is a box that looks like nothing uses
        // it, of a definition that uses itself.
        let ws = resolved(
            "part def Assembly {\n\
             \tpart subparts : Assembly[0..*];\n\
             \tref part origin : Assembly;\n\
             }\n",
        );
        let model = ws.model();
        let diagram = definition_diagram(model, &[ws.root()]);
        // each is a usage node the definition is joined to by its
        // diamond, and joined back to the definition by what defines it
        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["Assembly", "subparts[0..*]", "origin"]);
        let mut drawn: Vec<Relation> = diagram.edges.iter().map(|edge| edge.relation).collect();
        drawn.sort_by_key(|relation| format!("{relation:?}"));
        assert_eq!(
            drawn,
            [
                Relation::Composition,
                Relation::Definition,
                Relation::Definition,
                Relation::Reference
            ]
        );
        assert!(diagram.edges.iter().all(|edge| edge.from != edge.to));
    }

    #[test]
    fn a_then_before_a_declaration_still_joins_it() {
        // `then action b;` writes no operand: what it flows into is the
        // declaration it wraps, and what it flows from is whatever
        // stands before it -- the same reading `then b;` gets
        let ws = resolved(
            "action def Step;\n\
             action def Pipe {\n\
             \taction a : Step;\n\
             \tthen action b : Step;\n\
             \tthen action c : Step;\n\
             }\n",
        );
        let model = ws.model();
        let pipe = model
            .descendants(ws.root())
            .into_iter()
            .find(|&id| model.name(id) == Some("Pipe"))
            .expect("Pipe is declared");
        let diagram = interconnection_diagram(model, pipe);
        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["a : Step", "b : Step", "c : Step"]);
        let joined: Vec<(usize, usize)> = diagram
            .edges
            .iter()
            .map(|edge| (edge.from, edge.to))
            .collect();
        assert_eq!(joined, [(0, 1), (1, 2)]);
        // `then` is a succession, which the standard draws dashed
        assert!(diagram
            .edges
            .iter()
            .all(|edge| edge.relation == Relation::Succession));
    }

    #[test]
    fn a_kerml_model_draws_as_more_than_empty_boxes() {
        // KerML is written out of `step` and `feature`, not the usages
        // SysML layers on them, and reading only usages leaves every
        // box on every page of one saying nothing
        let ws = {
            let mut ws = sysml_semantics::Workspace::new();
            ws.add_file(
                "k.kerml",
                "package K {\n\
                 \tbehavior Focus;\n\
                 \tbehavior T {\n\
                 \t\tstep one : Focus[2];\n\
                 \t\tfeature two = 5;\n\
                 \t\tstep other : Focus;\n\
                 \t\tsuccession one then other;\n\
                 \t}\n\
                 }\n",
            );
            ws.resolve_all();
            ws
        };
        let model = ws.model();
        let behaviour = model
            .descendants(ws.root())
            .into_iter()
            .find(|&id| model.name(id) == Some("T"))
            .expect("T is declared");

        let drawn = definition_diagram(model, &[ws.root()]);
        let t = drawn.nodes.iter().find(|n| n.name == "T").expect("T drawn");
        let labels: Vec<String> = lines(t).map(Feature::label).collect();
        assert!(
            labels.contains(&"step one : Focus[2]".to_string()),
            "{labels:?}"
        );
        assert!(
            labels.contains(&"feature two = 5".to_string()),
            "{labels:?}"
        );

        // and `succession a then b;` says what it joins, rather than
        // taking `a` for a name of its own and joining nothing
        let inside = interconnection_diagram(model, behaviour);
        let names: Vec<&str> = inside.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["one : Focus[2]", "other : Focus"]);
        assert_eq!(inside.edges.len(), 1, "{:?}", inside.edges);
        assert_eq!(inside.edges[0].relation, Relation::Succession);
    }

    #[test]
    fn a_compartment_line_carries_multiplicity_and_value() {
        let ws = resolved(
            "part def Wheel;\npart def V {\n\tpart wheels : Wheel[4];\n\tattribute m = 1.5;\n}\n",
        );
        // (drawn on its own: beside a box for `Wheel` the part is a node)
        let diagram = alone(&ws, "V");
        let v = diagram
            .nodes
            .iter()
            .find(|node| node.name == "V")
            .expect("V is drawn");
        let labels: Vec<String> = lines(v).map(Feature::label).collect();
        assert_eq!(labels, ["wheels : Wheel[4]", "m = 1.5"]);
    }

    #[test]
    fn a_compartment_line_survives_odd_declarations() {
        // three bounds fit no range, `=;` sets nothing, a string renders
        // quoted -- none of them may break the label
        let ws = resolved(
            "part def W;\npart def V {\n\tattribute a =;\n\tpart w : W[1..2..3];\n\
             \tattribute s = \"boot\";\n}\n",
        );
        let diagram = alone(&ws, "V");
        let v = diagram
            .nodes
            .iter()
            .find(|node| node.name == "V")
            .expect("V is drawn");
        // the standard files a line by what it is, so the two
        // attributes are together whatever order they were written in
        let labels: Vec<String> = lines(v).map(Feature::label).collect();
        assert_eq!(labels, ["a", "s = \"boot\"", "w : W"]);
        let stack: Vec<&str> = v.compartments.iter().map(|c| c.label).collect();
        assert_eq!(stack, ["attributes", "parts"]);
    }

    #[test]
    fn an_enumeration_lists_its_literals_as_enums_and_is_not_marked_abstract() {
        // `enums-compartment`, and Table 6 of the standard writes a plain
        // `«enum def»`: a variation is abstract without saying so
        let ws = resolved("enum def Color { enum red; green; }\n");
        let diagram = crate::definition_diagram(ws.model(), &[ws.root()]);
        let color = &diagram.nodes[0];
        assert_eq!(color.keyword, "enum def");
        assert!(!color.is_abstract);
        let titles: Vec<&str> = color.compartments.iter().map(|c| c.label).collect();
        assert_eq!(titles, ["enums"]);
    }

    #[test]
    fn an_abstract_definition_is_marked_as_one() {
        let ws = resolved("abstract part def PowerSource;\npart def Engine;\n");
        let diagram = crate::definition_diagram(ws.model(), &[ws.root()]);
        let marked: Vec<(&str, bool)> = diagram
            .nodes
            .iter()
            .map(|node| (node.name.as_str(), node.is_abstract))
            .collect();
        assert_eq!(marked, vec![("PowerSource", true), ("Engine", false)]);
    }

    #[test]
    fn collects_definitions_and_their_specializations() {
        let ws = resolved(
            "package P {\n\
             	abstract part def PowerSource;\n\
             	part def Engine :> PowerSource;\n\
             	part def Turbine :> PowerSource;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);

        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["PowerSource", "Engine", "Turbine"]);
        // the package itself is not a Definition, so it is not a box
        let keywords: Vec<&str> = diagram.nodes.iter().map(|n| n.keyword.as_str()).collect();
        assert_eq!(keywords, ["abstract part def", "part def", "part def"]);

        let edges: Vec<(&str, &str)> = diagram
            .edges
            .iter()
            .map(|e| {
                (
                    diagram.nodes[e.from].name.as_str(),
                    diagram.nodes[e.to].name.as_str(),
                )
            })
            .collect();
        assert_eq!(
            edges,
            [("Engine", "PowerSource"), ("Turbine", "PowerSource")]
        );
    }

    #[test]
    fn features_are_filed_by_kind_and_carry_their_resolved_type() {
        let ws = resolved(
            "part def FuelPort;\n\
             part def Engine {\n\
             	attribute power;\n\
             	port fuelIn : FuelPort;\n\
             }\n",
        );
        let diagram = alone(&ws, "Engine");
        let engine = diagram.nodes.iter().find(|n| n.name == "Engine").unwrap();

        assert_eq!(
            lines(engine).cloned().collect::<Vec<_>>(),
            [
                Feature::named(String::new(), "power".to_string()),
                Feature {
                    ty: Some("FuelPort".to_string()),
                    ..Feature::named(String::new(), "fuelIn".to_string())
                },
            ]
        );
        assert_eq!(lines(engine).next().unwrap().label(), "power");
        assert_eq!(lines(engine).nth(1).unwrap().label(), "fuelIn : FuelPort");
    }

    #[test]
    fn a_declared_direction_is_written_in_the_line_it_belongs_to() {
        let ws = resolved(
            "part def Fuel;\n\
             port def FuelPort;\n\
             part def Engine {\n\
             	in item supply : Fuel;\n\
             	out item spent : Fuel;\n\
             	inout port fuelIn : FuelPort;\n\
             }\n",
        );
        let diagram = alone(&ws, "Engine");
        let engine = diagram.nodes.iter().find(|n| n.name == "Engine").unwrap();

        // the direction reads at the front of the line, the way the
        // notation writes it
        let written: Vec<String> = lines(engine).map(Feature::label).collect();
        assert_eq!(
            written,
            [
                "in supply : Fuel",
                "out spent : Fuel",
                "inout fuelIn : FuelPort",
            ]
        );

        // a part's directed features are `directed features`; only a
        // behaviour's are its `parameters`, which is how the standard
        // picks between its two compartments for them
        let where_each: Vec<(&str, &str)> = engine
            .compartments
            .iter()
            .flat_map(|compartment| {
                compartment
                    .lines
                    .iter()
                    .map(move |line| (compartment.label, line.name.as_str()))
            })
            .collect();
        assert_eq!(
            where_each,
            [
                ("directed features", "supply"),
                ("directed features", "spent"),
                // and a directed port stays a port either way, because it
                // is still drawn on the border
                ("ports", "fuelIn"),
            ]
        );
    }

    /// `(from, to, relation)` for every edge, by name.
    fn edges_of(diagram: &Diagram) -> Vec<(&str, &str, Relation)> {
        diagram
            .edges
            .iter()
            .map(|e| {
                (
                    diagram.nodes[e.from].name.as_str(),
                    diagram.nodes[e.to].name.as_str(),
                    e.relation,
                )
            })
            .collect()
    }

    #[test]
    fn parts_become_composition_edges() {
        let ws = resolved(
            "part def Engine;\n\
             part def Wheel;\n\
             part def Vehicle {\n\
             	part eng : Engine;\n\
             	part front : Wheel;\n\
             	part rear : Wheel;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);

        // `composite-feature-membership = &type-node ... &usage-node`:
        // the diamond ends on the part, and the part is defined by its
        // definition -- two wheels are two parts of one definition
        assert_eq!(
            edges_of(&diagram),
            [
                ("Vehicle", "eng", Relation::Composition),
                ("eng", "Engine", Relation::Definition),
                ("Vehicle", "front", Relation::Composition),
                ("front", "Wheel", Relation::Definition),
                ("Vehicle", "rear", Relation::Composition),
                ("rear", "Wheel", Relation::Definition),
            ]
        );
    }

    #[test]
    fn only_parts_compose_and_only_resolved_ones() {
        let ws = resolved(
            "part def Engine;\n\
             part def Vehicle {\n\
             	attribute mass;\n\
             	part missing : NoSuchDefinition;\n\
             	part eng : Engine;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(
            edges_of(&diagram),
            [
                ("Vehicle", "eng", Relation::Composition),
                ("eng", "Engine", Relation::Definition)
            ]
        );
    }

    #[test]
    fn a_connection_definition_relates_what_its_ends_are_typed_by() {
        // nothing else holds these three together: no `:>`, no parts
        let ws = resolved(
            "requirement def Req1;\n\
             requirement def Req1_1;\n\
             requirement def Req1_2;\n\
             connection def Derivation {\n\
             \tend r1 : Req1;\n\
             \tend r1_1 : Req1_1;\n\
             \tend r1_2 : Req1_2;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["Req1", "Req1_1", "Req1_2", "Derivation"]);

        // one line out of the connection to each end's type, named for it
        let drawn: Vec<(&str, Option<&str>)> = diagram
            .edges
            .iter()
            .map(|e| (diagram.nodes[e.to].name.as_str(), e.label.as_deref()))
            .collect();
        assert_eq!(
            drawn,
            [
                ("Req1", Some("r1")),
                ("Req1_1", Some("r1_1")),
                ("Req1_2", Some("r1_2")),
            ]
        );
        assert!(diagram.edges.iter().all(|e| e.from == 3));

        // scoped at the connection alone, the ends reach outside it
        let derivation = diagram.nodes[3].id;
        let scoped = definition_diagram(ws.model(), &[derivation]);
        assert_eq!(scoped.nodes.len(), 1);
        assert!(scoped.edges.is_empty());
    }

    #[test]
    fn specializations_leaving_the_diagram_are_dropped() {
        // `Base::Anything` is not loaded here, so nothing resolves to a box
        let ws = resolved("part def A;\npart def B :> A;\n");
        let all = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(all.edges.len(), 1);

        // scope the diagram at B: A is outside it, so the edge has no target
        let b = all.nodes.iter().find(|n| n.name == "B").unwrap().id;
        let scoped = definition_diagram(ws.model(), &[b]);
        assert_eq!(scoped.nodes.len(), 1);
        assert!(scoped.edges.is_empty());
    }

    #[test]
    fn overlapping_roots_do_not_duplicate_boxes() {
        let ws = resolved("package P {\n\tpart def A;\n}\n");
        let root = ws.root();
        let once = definition_diagram(ws.model(), &[root]);
        let twice = definition_diagram(ws.model(), &[root, root]);
        assert_eq!(once, twice);
        assert_eq!(twice.nodes.len(), 1);
    }

    #[test]
    fn the_abstract_bases_keep_their_own_name() {
        // stripping the suffix off `Usage` or `Definition` leaves nothing
        assert_eq!(keyword(ElementKind::Usage), "usage");
        assert_eq!(keyword(ElementKind::Definition), "definition");
    }

    #[test]
    fn kerml_classifiers_are_drawn_with_their_specializations() {
        let mut ws = sysml_semantics::Workspace::new();
        ws.add_file(
            "model.kerml",
            "package Vehicles {\n\tclassifier Vehicle;\n\tclassifier Car specializes Vehicle;\n\
             \tdatatype Mass;\n\tstruct Chassis;\n\tassoc Owns;\n}\n",
        );
        ws.resolve_all();
        let diagram = crate::definition_diagram(ws.model(), &[ws.root()]);
        let drawn: Vec<(String, String)> = diagram
            .nodes
            .iter()
            .map(|node| (node.keyword.clone(), node.name.clone()))
            .collect();
        assert_eq!(
            drawn,
            [
                ("classifier".to_string(), "Vehicle".to_string()),
                ("classifier".to_string(), "Car".to_string()),
                ("datatype".to_string(), "Mass".to_string()),
                ("struct".to_string(), "Chassis".to_string()),
                ("assoc".to_string(), "Owns".to_string()),
            ]
        );
        assert_eq!(diagram.edges.len(), 1);
        assert_eq!(diagram.edges[0].relation, Relation::Specialization);
    }

    #[test]
    fn keywords_come_from_the_metaclass_name() {
        assert_eq!(keyword(ElementKind::PartDefinition), "part def");
        assert_eq!(keyword(ElementKind::AttributeUsage), "attribute");
        assert_eq!(keyword(ElementKind::UseCaseDefinition), "use case def");
        // neither suffix: the metaclass name itself, split into words
        assert_eq!(keyword(ElementKind::Subclassification), "subclassification");
    }

    #[test]
    fn a_name_compartment_is_written_the_way_the_standard_writes_it() {
        // where the standard's name compartment is not the metaclass name
        // spelled out, it is the standard that decides: `«analysis def»`,
        // not `«analysis case def»`
        for (kind, written) in [
            (ElementKind::AnalysisCaseDefinition, "analysis def"),
            (ElementKind::AnalysisCaseUsage, "analysis"),
            (ElementKind::VerificationCaseDefinition, "verification def"),
            (ElementKind::VerificationCaseUsage, "verification"),
            (ElementKind::CalculationDefinition, "calc def"),
            (ElementKind::CalculationUsage, "calc"),
            (ElementKind::EnumerationDefinition, "enum def"),
            (ElementKind::EnumerationUsage, "enum"),
            (ElementKind::AssignmentActionUsage, "assign"),
            (ElementKind::IfActionUsage, "if"),
            (ElementKind::WhileLoopActionUsage, "loop"),
            (ElementKind::ForLoopActionUsage, "loop"),
            // and where it is, the metaclass name still answers
            (ElementKind::SendActionUsage, "send action"),
            (ElementKind::AcceptActionUsage, "accept action"),
            (ElementKind::EventOccurrenceUsage, "event occurrence"),
        ] {
            assert_eq!(keyword(kind), written, "{kind:?}");
        }
    }

    /// Hand-built models reach the defensive paths that parsing cannot: an
    /// unnamed definition, a relationship with no target, and a typing whose
    /// target has no name.
    #[test]
    fn incomplete_elements_are_skipped() {
        let mut model = Model::new();
        let root = model.create(ElementKind::Package);

        let anonymous = model.create(ElementKind::PartDefinition);
        model.add_owned(root, anonymous);

        let named = model.create(ElementKind::PartDefinition);
        model.set(named, "declaredName", Value::String("A".to_string()));
        model.add_owned(root, named);

        // a Subclassification that never got its `superclassifier` set
        let dangling = model.create(ElementKind::Subclassification);
        model.add_owned(named, dangling);

        // a usage typed by an element that has no declaredName, behind a
        // relationship that is not the typing being looked for
        let usage = model.create(ElementKind::AttributeUsage);
        model.set(usage, "declaredName", Value::String("x".to_string()));
        model.add_owned(named, usage);
        let redefinition = model.create(ElementKind::Redefinition);
        model.add_owned(usage, redefinition);
        let unnamed_type = model.create(ElementKind::AttributeDefinition);
        model.add_owned(root, unnamed_type);
        let typing = model.create(ElementKind::FeatureTyping);
        model.set(typing, "type", Value::Ref(unnamed_type));
        model.add_owned(usage, typing);

        // an unnamed usage whose redefinition never resolved either, so
        // it answers to no name at all and never becomes a line
        let anonymous_usage = model.create(ElementKind::PartUsage);
        model.add_owned(named, anonymous_usage);
        let nameless = model.create(ElementKind::Redefinition);
        model.add_owned(anonymous_usage, nameless);

        // a subsetting that never got its `subsettedFeature` set, on a
        // usage an internal view does draw
        let inside = model.create(ElementKind::PartUsage);
        model.set(inside, "declaredName", Value::String("p".to_string()));
        model.add_owned(named, inside);
        let unresolved = model.create(ElementKind::Subsetting);
        model.add_owned(inside, unresolved);
        let internal = interconnection_diagram(&model, named);
        assert_eq!(internal.nodes.len(), 1, "{:?}", internal.nodes);
        assert!(internal.edges.is_empty(), "{:?}", internal.edges);

        let diagram = definition_diagram(&model, &[root]);
        assert_eq!(diagram.nodes.len(), 1);
        assert!(diagram.edges.is_empty());
        let named_lines: Vec<&str> = lines(&diagram.nodes[0])
            .map(|feature| feature.name.as_str())
            .collect();
        assert_eq!(named_lines, ["x", "p"], "only what answers to a name");
        assert_eq!(lines(&diagram.nodes[0]).next().unwrap().ty, None);
    }

    #[test]
    fn what_a_definition_answers_for_is_a_line_of_its_own() {
        // `assert-edge`, `assume-edge`, `require-edge`, `perform-edge`
        // and `exhibit-edge`: a compartment line says the definition
        // mentions these, not that it answers for them
        let ws = resolved(
            "constraint def Safe { true }\n\
             action def Warm;\n\
             state def Idle;\n\
             part def Oven {\n\
             \tconstraint c : Safe;\n\
             \tassert c;\n\
             \taction w : Warm;\n\
             \tperform w;\n\
             \tstate s : Idle;\n\
             \texhibit s;\n\
             \tassume constraint a : Safe;\n\
             \trequire constraint q : Safe;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let mut keyworded: Vec<(Relation, &str)> = diagram
            .edges
            .iter()
            .filter_map(|edge| Some((edge.relation, edge.label.as_deref()?)))
            .collect();
        keyworded.sort_by_key(|(_, label)| *label);
        assert_eq!(
            keyworded,
            [
                (Relation::Assert, "\u{ab}assert\u{bb}"),
                (Relation::Assume, "\u{ab}assume\u{bb}"),
                (Relation::Exhibit, "\u{ab}exhibit\u{bb}"),
                (Relation::Perform, "\u{ab}perform\u{bb}"),
                (Relation::Require, "\u{ab}require\u{bb}"),
            ]
        );
    }

    #[test]
    fn a_dependency_is_drawn_from_each_client_to_each_supplier() {
        // `Dependency = 'dependency' ( Identification? 'from' )? client
        // += ... 'to' supplier += ...`, drawn as `binary-dependency` --
        // each client-supplier pair is built and drawn as an edge
        let ws = resolved(
            "package P {\n\
             \tpart def A;\n\
             \tpart def B;\n\
             \tpart def Z;\n\
             \tdependency Use from A to B;\n\
             \tdependency Z to A, B;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let names = |at: usize| diagram.nodes[at].name.clone();
        let drawn: Vec<(String, String, Option<&str>)> = diagram
            .edges
            .iter()
            .filter(|edge| edge.relation == Relation::Dependency)
            .map(|edge| (names(edge.from), names(edge.to), edge.label.as_deref()))
            .collect();
        assert_eq!(
            drawn,
            [
                // the name before `from` is the dependency's own
                ("A".to_string(), "B".to_string(), Some("Use")),
                // `dependency Z to A, B` has two suppliers, which the
                // standard's note makes an n-ary dependency: the links
                // meet at a dot rather than crossing pairwise
                (String::new(), "A".to_string(), None),
                (String::new(), "B".to_string(), None),
            ]
        );
        let client: Vec<(String, String)> = diagram
            .edges
            .iter()
            .filter(|edge| edge.relation == Relation::Client)
            .map(|edge| (names(edge.from), names(edge.to)))
            .collect();
        assert_eq!(client, [("Z".to_string(), String::new())]);
        assert_eq!(
            diagram
                .nodes
                .iter()
                .filter(|node| node.shape == Shape::ConnectionDot)
                .count(),
            1
        );
    }

    #[test]
    fn what_a_definition_documents_about_itself_is_drawn() {
        // `documentation-compartment` holds the prose, and
        // `textual-representation-node` the language and what it says
        let ws = resolved(
            "part def Thing {\n\
             \tdoc /* A thing. And more about it than a single\n\
             \t * line of a compartment could ever hold, which\n\
             \t * is what the wrapping is for.\n\
             \t */\n\
             \trep asJson language \"json\" /* {} */\n\
             \tattribute a;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(
            diagram.nodes[0]
                .compartments
                .iter()
                .flat_map(|compartment| {
                    compartment
                        .lines
                        .iter()
                        .map(move |line| (compartment.label, line.label()))
                })
                .collect::<Vec<_>>(),
            [
                // the compartment is labelled `doc`, so the prose stands
                // on its own -- broken where a box can hold it rather
                // than where the comment happened to be written
                (
                    "doc",
                    "A thing. And more about it than a single line of".to_string()
                ),
                (
                    "doc",
                    "a compartment could ever hold, which is what the".to_string()
                ),
                ("doc", "wrapping is for.".to_string()),
                ("attributes", "a".to_string()),
            ]
        );
        // and the representation is the note beside it: `«rep»`, its
        // name, the language and the text
        let rep = &diagram.nodes[1];
        assert_eq!(
            (rep.shape, rep.keyword.as_str(), rep.name.as_str()),
            (Shape::Note, "rep", "asJson")
        );
        assert_eq!(
            lines(rep).map(Feature::label).collect::<Vec<_>>(),
            ["language \"json\"", "{}"]
        );
        assert_eq!(
            diagram.edges[0],
            Edge {
                from: 1,
                to: 0,
                relation: Relation::Annotation,
                roles: (None, None),
                frames: (None, None),
                inside: (None, None),
                ends: (None, None),
                label: None,
            }
        );
    }

    #[test]
    fn a_port_typed_by_a_definition_drawn_is_a_node_defined_by_it() {
        // `usage-node =| port-usage`, and `noncomposite-feature-membership`
        // ends on it: a port is referential, so the diamond is hollow, and
        // two ports of one definition are two nodes it defines
        let ws = resolved(
            "port def DigitalPin;\n\
             port def SerialPort;\n\
             part def Microcontroller {\n\
             \tport digital : DigitalPin;\n\
             \tport spare : DigitalPin;\n\
             \tport serial : SerialPort;\n\
             \tport bare;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(
            edges_of(&diagram),
            [
                ("Microcontroller", "digital", Relation::Reference),
                ("digital", "DigitalPin", Relation::Definition),
                ("Microcontroller", "spare", Relation::Reference),
                ("spare", "DigitalPin", Relation::Definition),
                ("Microcontroller", "serial", Relation::Reference),
                ("serial", "SerialPort", Relation::Definition),
            ]
        );
        // one typed by nothing drawn stays on the border and in the
        // compartment
        let micro = &diagram.nodes[2];
        let listed: Vec<String> = lines(micro).map(Feature::label).collect();
        assert_eq!(listed, ["bare"]);
    }

    #[test]
    fn a_parameter_stays_on_the_border_of_what_declares_it() {
        // `usage-node` lists no bare reference: a behaviour's parameters
        // are drawn on its border and listed in `parameters`, and no
        // diamond runs from the behaviour to what types them
        let ws = resolved(
            "attribute def Millis;\n\
             attribute def PinNumber;\n\
             action def SetPin {\n\
             \tin pin : PinNumber;\n\
             \tin wait : Millis;\n\
             \tout result : Millis;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert!(diagram.edges.is_empty(), "{:?}", diagram.edges);
        let listed: Vec<String> = lines(&diagram.nodes[2]).map(Feature::label).collect();
        assert_eq!(
            listed,
            [
                "in pin : PinNumber",
                "in wait : Millis",
                "out result : Millis"
            ]
        );
    }

    #[test]
    fn no_membership_line_names_an_end() {
        let ws = resolved(
            "part def Wheel;\n\
             part def Car {\n\
             \tpart front : Wheel;\n\
             \tpart rear : Wheel;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(diagram.edges.len(), 4);
        assert!(diagram.edges.iter().all(|edge| edge.ends == (None, None)));
    }

    #[test]
    fn prose_fills_a_box_that_something_else_has_widened() {
        // 50 characters, which is more than prose alone is broken to
        let prose = "An Arduino-compatible board with the sketch on it.";
        let doc = |source: &str| {
            let ws = resolved(source);
            let diagram = definition_diagram(ws.model(), &[ws.root()]);
            diagram.nodes[0]
                .compartments
                .iter()
                .filter(|held| held.label == "doc")
                .flat_map(|held| held.lines.iter().map(Feature::label))
                .collect::<Vec<_>>()
        };

        // on its own the prose is what makes the box wide, so it is
        // broken to the width prose is broken to
        assert_eq!(
            doc(&format!("part def Board {{ doc /* {prose} */ }}\n")),
            ["An Arduino-compatible board with the sketch on", "it."]
        );

        // a line the box has to be wide enough for anyway gives the prose
        // room it did not have, and it uses it
        assert_eq!(
            doc(&format!(
                "part def Board {{\n\
                 \tdoc /* {prose} */\n\
                 \tattribute aNameLongEnoughToWidenTheBoxWellPastWhatItsProseNeeds;\n\
                 }}\n"
            )),
            [prose]
        );
    }

    #[test]
    fn prose_is_broken_where_a_box_can_hold_it() {
        // a character an em across takes two of the columns prose is
        // broken to, so a line of them breaks where a line of letters
        // twice as long would
        assert_eq!(
            wrapped("\u{57fa}\u{677f} ab", 6),
            ["\u{57fa}\u{677f}", "ab"]
        );
        assert_eq!(wrapped("short", PROSE), ["short"]);
        // where the source broke a comment is not where a box breaks it
        assert_eq!(wrapped("first\nsecond", PROSE), ["first second"]);
        // and the `*` margin of a block comment is decoration
        assert_eq!(
            wrapped("\n * said\n * and more\n", PROSE),
            ["said and more"]
        );
        assert_eq!(wrapped("", PROSE), Vec::<String>::new());

        // no line runs past the width, and no word is broken to fit
        let prose = "the board shall show, without instruments, that it is running";
        assert_eq!(
            wrapped(prose, PROSE),
            [
                "the board shall show, without instruments, that",
                "it is running"
            ]
        );
        // the same prose in a wider box uses the room the box has
        assert_eq!(wrapped(prose, 80), [prose]);

        // a word too long for a line is left whole on one of its own
        let word = "x".repeat(80);
        assert_eq!(wrapped(&word, PROSE), std::slice::from_ref(&word));

        // and prose long enough to crowd the model out is left unsaid,
        // with the standard's ellipsis on the last line that is shown
        let long = wrapped(&"word ".repeat(200), PROSE);
        assert_eq!(long.len(), 6);
        assert!(long[5].ends_with('\u{2026}'));
        assert!(long[..5].iter().all(|line| line.chars().count() <= PROSE));
    }

    #[test]
    fn what_leaves_the_drawing_is_said_in_words() {
        // `relationships-compartment-element = el-prefix? relationship-name
        // QualifiedName` -- a specialization of something not drawn was
        // dropped, leaving the box reading as one that specializes nothing
        let ws = resolved(
            "part def Base;\n\
             package Shown {\n\
             \tpart def Here :> Shown::Also;\n\
             \tpart def Also;\n\
             \tpart def Away :> Base;\n\
             }\n",
        );
        let package = ws
            .named_elements()
            .find(|(_, name)| *name == "Shown")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = definition_diagram(ws.model(), &[package]);
        // `Also` is on the canvas, so that one is a line and not a word
        let away = diagram.nodes.iter().find(|n| n.name == "Away").unwrap();
        assert_eq!(
            away.compartments
                .iter()
                .map(|compartment| (compartment.label, compartment.lines[0].label()))
                .collect::<Vec<_>>(),
            [("relationships", "specializes Base".to_string())]
        );
        let here = diagram.nodes.iter().find(|n| n.name == "Here").unwrap();
        assert!(here.compartments.is_empty());
        assert_eq!(
            diagram
                .edges
                .iter()
                .filter(|edge| edge.relation == Relation::Specialization)
                .count(),
            1
        );
    }

    #[test]
    fn a_view_says_what_it_exposes_and_what_it_filters_by() {
        // `exposes-compartment`, `filters-compartment`,
        // `viewpoints-compartment` and `rendering-compartment`: neither an
        // expose nor a filter is a feature, and a view listing neither
        // says only that it exposes and filters something
        let ws = resolved(
            "package P {\n\
             \tpart def Thing;\n\
             \tviewpoint def Concerned;\n\
             \trendering def Tree;\n\
             \tview def Overview {\n\
             \t\tviewpoint c : Concerned;\n\
             \t\texpose P::Thing;\n\
             \t\tfilter @Safety;\n\
             \t\trendering asTree : Tree;\n\
             \t}\n\
             }\n",
        );
        // (on its own: beside their definitions the viewpoint and the
        // rendering are nodes)
        let diagram = alone(&ws, "Overview");
        let overview = diagram.nodes.iter().find(|n| n.name == "Overview").unwrap();
        assert_eq!(
            overview
                .compartments
                .iter()
                .flat_map(|compartment| {
                    compartment
                        .lines
                        .iter()
                        .map(move |line| (compartment.label, line.label()))
                })
                .collect::<Vec<_>>(),
            [
                // a viewpoint is a requirement in the metamodel, and has
                // a compartment of its own in the notation
                ("viewpoints", "c : Concerned".to_string()),
                ("exposes", "expose P::Thing".to_string()),
                ("filters", "filter @Safety".to_string()),
                ("rendering", "asTree : Tree".to_string()),
            ]
        );
    }

    #[test]
    fn a_portion_is_not_drawn_as_an_ordinary_composition() {
        // `portion-relationship` carries a marker of its own: a timeslice
        // is part of an occurrence in a way a wheel is not part of a car,
        // and an `\u{ab}event\u{bb}` line says what an event is an event of
        let ws = resolved(
            "occurrence def O;\n\
             part def P {\n\
             \toccurrence o : O;\n\
             \tsnapshot s : O;\n\
             \tevent occurrence ev : O;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let mut drawn: Vec<Relation> = diagram.edges.iter().map(|edge| edge.relation).collect();
        drawn.sort_by_key(|relation| format!("{relation:?}"));
        assert_eq!(
            drawn,
            [
                Relation::Composition,
                Relation::Definition,
                Relation::Definition,
                Relation::Event,
                Relation::Portion
            ]
        );
        // `portion-relationship` ends on a `timeslice-or-snapshot-node`
        let portion = diagram
            .edges
            .iter()
            .find(|edge| edge.relation == Relation::Portion)
            .unwrap();
        assert_eq!(diagram.nodes[portion.to].keyword, "snapshot");
        assert_eq!(diagram.nodes[portion.to].name, "s");
        let event = diagram
            .edges
            .iter()
            .find(|edge| edge.relation == Relation::Event)
            .unwrap();
        assert_eq!(event.label.as_deref(), Some("\u{ab}event\u{bb}"));
    }

    #[test]
    fn a_comment_is_a_note_joined_to_what_it_is_about() {
        // `annotation-node` is a node of the drawing and `annotation-link`
        // the dashed line to what it annotates -- and `comment about A, B`
        // may name more than one
        let ws = resolved(
            "package P {\n\
             \tpart def A;\n\
             \tpart def B;\n\
             \tcomment about A, B /* Said about both. */\n\
             \tcomment Named about A /* Just A. */\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let notes: Vec<(&str, &str, Vec<String>)> = diagram
            .nodes
            .iter()
            .filter(|node| node.shape == Shape::Note)
            .map(|node| {
                (
                    node.keyword.as_str(),
                    node.name.as_str(),
                    lines(node).map(Feature::label).collect(),
                )
            })
            .collect();
        // `comment-without-keyword` is the prose alone, and
        // `comment-with-keyword` writes `«comment»` and the name the
        // comment declares above it
        assert_eq!(
            notes,
            [
                ("", "Said about both.", Vec::new()),
                ("comment", "Named", vec!["Just A.".to_string()]),
            ]
        );
        let names = |at: usize| diagram.nodes[at].name.clone();
        assert_eq!(
            diagram
                .edges
                .iter()
                .filter(|edge| edge.relation == Relation::Annotation)
                .map(|edge| (names(edge.from), names(edge.to), edge.label.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("Said about both.".to_string(), "A".to_string(), None),
                ("Said about both.".to_string(), "B".to_string(), None),
                // the name is in the note, and the link carries nothing
                ("Named".to_string(), "A".to_string(), None),
            ]
        );
    }

    #[test]
    fn a_metadata_usage_is_the_same_note_with_what_it_sets() {
        // `metadata-feature-annotation-node` is the folded-corner note
        // again, with `\u{ab}metadata\u{bb}`, what it was declared as and
        // the values it sets
        let ws = resolved(
            "package P {\n\
             \tattribute def Level;\n\
             \tmetadata def Safety { attribute level : Level; }\n\
             \tpart def Reactor;\n\
             \tmetadata safe : Safety about Reactor { :>> level = 3; }\n\
             \t#Safety part def Boiler;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let notes: Vec<(&str, &str, Vec<String>)> = diagram
            .nodes
            .iter()
            .filter(|node| node.shape == Shape::Note)
            .map(|node| {
                (
                    node.keyword.as_str(),
                    node.name.as_str(),
                    lines(node).map(Feature::label).collect(),
                )
            })
            .collect();
        assert_eq!(
            notes,
            [
                (
                    "metadata",
                    "safe : Safety",
                    // `metadata-feature-name '=' expression-text`, and
                    // none of the `ref :>>` it is redefined with
                    vec!["level = 3".to_string()]
                ),
                // a prefix names no usage of its own, so what it is typed
                // by is the whole of its declaration
                ("metadata", "Safety", Vec::new()),
            ]
        );
        // and each is joined to what it annotates: the one it says it is
        // about, and for a prefix whatever it stands before
        let names = |at: usize| diagram.nodes[at].name.clone();
        assert_eq!(
            diagram
                .edges
                .iter()
                .filter(|edge| edge.relation == Relation::Annotation)
                .map(|edge| (names(edge.from), names(edge.to)))
                .collect::<Vec<_>>(),
            [
                ("safe : Safety".to_string(), "Reactor".to_string()),
                ("Safety".to_string(), "Boiler".to_string()),
            ]
        );
    }

    #[test]
    fn a_package_holds_what_it_owns_and_the_packages_below_it() {
        // `package-node` holds a `general-view` of the package's contents,
        // so a definition belongs to the package that owns it and a
        // sub-package counts the ones above it as depth
        let ws = resolved(
            "package Outer {\n\
             \tpart def A;\n\
             \tpackage Inner { part def C; }\n\
             }\n\
             package Other { part def E; }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let names = |at: &usize| diagram.nodes[*at].name.clone();
        assert_eq!(
            diagram
                .groups
                .iter()
                .map(|group| (
                    group.name.as_str(),
                    group.depth,
                    group.nodes.iter().map(names).collect::<Vec<_>>()
                ))
                .collect::<Vec<_>>(),
            [
                ("Outer", 0, vec!["A".to_string()]),
                ("Inner", 1, vec!["C".to_string()]),
                ("Other", 0, vec!["E".to_string()]),
            ]
        );
    }

    #[test]
    fn a_package_of_nothing_but_packages_is_still_a_frame() {
        // the frames it encloses are drawn inside it, so it is drawn even
        // though it owns no definition that could put it on the diagram
        let ws = resolved(
            "package Top {\n\
             \tpackage One { part def A; }\n\
             \tpackage Two { part def B; }\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(
            diagram
                .groups
                .iter()
                .map(|group| (group.name.as_str(), group.depth, group.nodes.len()))
                .collect::<Vec<_>>(),
            [("Top", 0, 0), ("One", 1, 1), ("Two", 1, 1)]
        );
    }

    #[test]
    fn a_definition_in_no_package_is_in_no_frame() {
        let ws = resolved("part def Loose;\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(diagram.nodes.len(), 1);
        assert!(diagram.groups.is_empty());
    }

    #[test]
    fn a_comment_about_nothing_drawn_is_not_drawn() {
        // the standard's note has it: a comment may be attached to zero
        // annotated elements, and one attached to nothing on the canvas
        // has no line to draw and nothing to sit beside
        let ws = resolved("package P { comment /* Said of the package. */ }\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert!(diagram.nodes.is_empty());
    }

    #[test]
    fn a_dependency_that_names_nothing_draws_nothing() {
        let ws = resolved(
            "package P {\n\
             \tpart def A;\n\
             \tdependency A to NotThere;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert!(diagram.edges.is_empty());
    }

    #[test]
    fn one_line_per_pair_however_often_the_model_says_it() {
        // one constraint of a definition, asserted twice, is one
        // `\u{ab}assert\u{bb}` between the same two boxes
        let ws = resolved(
            "constraint def Safe { true }\n\
             part def Oven {\n\
             \tconstraint c : Safe;\n\
             \tassert c;\n\
             \tassert c;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(
            diagram
                .edges
                .iter()
                .filter(|edge| edge.relation == Relation::Assert)
                .count(),
            1
        );
    }

    #[test]
    fn a_typing_without_a_reference_yields_no_type() {
        let mut model = Model::new();
        let definition = model.create(ElementKind::PartDefinition);
        model.set(definition, "declaredName", Value::String("A".to_string()));
        let usage = model.create(ElementKind::AttributeUsage);
        model.set(usage, "declaredName", Value::String("x".to_string()));
        model.add_owned(definition, usage);
        let typing = model.create(ElementKind::FeatureTyping);
        // `isImplied` is set, `type` is not
        model.set(typing, "isImplied", Value::Bool(true));
        model.add_owned(usage, typing);

        let diagram = definition_diagram(&model, &[definition]);
        assert_eq!(lines(&diagram.nodes[0]).next().unwrap().ty, None);
    }

    #[test]
    fn an_empty_model_yields_an_empty_diagram() {
        let ws = resolved("");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(diagram, Diagram::default());
    }
}

#[cfg(test)]
mod interconnection_tests {
    use super::*;
    use crate::tests::resolved;

    const CAR: &str = "part def Wheel { port hub; }\n\
                       part def Axle { port mount; }\n\
                       part def Car {\n\
                       \tpart w : Wheel;\n\
                       \tpart a : Axle;\n\
                       \tconnect w.hub to a.mount;\n\
                       }\n";

    fn definition(ws: &sysml_semantics::Workspace, name: &str) -> ElementId {
        ws.named_elements()
            .find(|(_, declared)| *declared == name)
            .map(|(id, _)| id)
            .unwrap()
    }

    #[test]
    fn a_definition_assembled_from_nothing_is_drawn_as_its_own_boundary() {
        // there are no parts inside to draw, but the ports on the
        // boundary are what the view is read for, and an empty canvas
        // does not say them
        let ws = resolved("port def Sig;\npart def Edge { port p : Sig; }\n");
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Edge"));
        assert_eq!(diagram.nodes.len(), 1);
        assert_eq!(diagram.nodes[0].name, "Edge");
        let shown: Vec<&str> = diagram.nodes[0]
            .compartments
            .iter()
            .map(|compartment| compartment.label)
            .collect();
        assert!(shown.contains(&"ports"), "{shown:?}");
    }

    #[test]
    fn draws_parts_and_the_connections_between_them() {
        let ws = resolved(CAR);
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Car"));

        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["w : Wheel", "a : Axle"]);
        assert!(diagram.nodes.iter().all(|n| n.keyword == "part"));
        assert_eq!(
            diagram.edges,
            [Edge {
                from: 0,
                to: 1,
                relation: Relation::Connection,
                roles: (None, None),
                frames: (None, None),
                inside: (None, None),
                ends: (Some("hub".to_string()), Some("mount".to_string())),
                label: None,
            }]
        );
    }

    #[test]
    fn an_n_ary_connection_meets_at_a_dot() {
        // ends written as their own members, and three of them:
        // `n-ary-connection = n-ary-connection-dot n-ary-segment+`
        let ws = resolved(
            "requirement def R;\n\
             package P {\n\
             \trequirement a : R;\n\
             \trequirement b : R;\n\
             \trequirement c : R;\n\
             \tconnection {\n\
             \t\tend ::> a;\n\
             \t\tend ::> b;\n\
             \t\tend ::> c;\n\
             \t}\n\
             }\n",
        );
        let package = ws
            .named_elements()
            .find(|(_, name)| *name == "P")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), package);

        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        // the fourth box is the dot, which this connection did not name
        assert_eq!(names, ["a : R", "b : R", "c : R", ""]);
        assert_eq!(diagram.nodes[3].shape, Shape::ConnectionDot);
        // one segment out of the dot to each end, rather than a fan from
        // whichever end happened to be written first
        assert_eq!(
            diagram
                .edges
                .iter()
                .map(|e| (e.from, e.to))
                .collect::<Vec<_>>(),
            [(3, 0), (3, 1), (3, 2)]
        );
        // an end that reaches the whole of `a` has no rolename to write:
        // a square labelled `a` on the box labelled `a` says it twice
        assert_eq!(diagram.edges[0].ends, (None, None));
    }

    #[test]
    fn a_named_n_ary_connection_reads_its_name_beside_the_dot() {
        let ws = resolved(
            "part def P;\n\
             part def Whole {\n\
             \tpart a : P;\n\
             \tpart b : P;\n\
             \tpart c : P;\n\
             \tconnection wiring {\n\
             \t\tend ::> a;\n\
             \t\tend ::> b;\n\
             \t\tend ::> c;\n\
             \t}\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Whole"));
        let dot = diagram
            .nodes
            .iter()
            .find(|node| node.shape == Shape::ConnectionDot)
            .unwrap();
        assert_eq!(dot.name, "wiring");
        assert_eq!(
            diagram.edges.iter().filter(|e| e.from == 3).count(),
            3,
            "one segment per end"
        );
    }

    #[test]
    fn an_n_ary_connection_reaching_one_box_draws_no_dot() {
        // a dot with a single segment joins nothing to anything
        let ws = resolved(
            "part def P;\n\
             part def Whole {\n\
             \tpart a : P;\n\
             \tconnection {\n\
             \t\tend ::> a;\n\
             \t\tend ::> P;\n\
             \t\tend ::> P;\n\
             \t}\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Whole"));
        assert!(diagram
            .nodes
            .iter()
            .all(|node| node.shape != Shape::ConnectionDot));
        assert!(diagram.edges.is_empty());
    }

    #[test]
    fn an_end_is_written_with_its_multiplicity_and_adornments() {
        // `connection-graphical` writes `rolename multiplicity
        // c-adornment` at each end, and `c-adornment = (a-property |
        // a-direction | a-subsetting | a-redefinition)*`
        let ws = resolved(
            "part def TireBead;\n\
             part def TireMountingRim;\n\
             connection def BeadSeat {\n\
             \tend [1] in ordered part bead : TireBead;\n\
             \tend [0..*] abstract derived nonunique part rim : TireMountingRim;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let mut written: Vec<&str> = diagram
            .edges
            .iter()
            .filter_map(|edge| edge.label.as_deref())
            .collect();
        written.sort_unstable();
        assert_eq!(
            written,
            [
                "bead [1] in ordered",
                "rim [0..*] abstract derived nonunique"
            ]
        );
    }

    #[test]
    fn a_payload_is_written_however_it_was_declared() {
        // `flow-label = UsageDeclaration? ('of' FlowPayloadFeatureMember)?`,
        // and a payload may be written as a bare type, a type with a
        // multiplicity, or a feature declared and named
        let ws = resolved(
            "part def A;\n\
             item def Fuel;\n\
             part def V {\n\
             \tpart a : A;\n\
             \tpart b : A;\n\
             \titem fuel : Fuel;\n\
             \tflow one of Fuel[2] from a to b;\n\
             \tflow two of carried :> fuel from a to b;\n\
             \tflow three of named : Fuel from a to b;\n\
             \tflow four from a to b;\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "V"));
        let written: Vec<&str> = diagram
            .edges
            .iter()
            .filter_map(|edge| edge.label.as_deref())
            .collect();
        assert_eq!(
            written,
            [
                "one of Fuel[2]",
                "two of carried : Fuel",
                "three of named : Fuel",
                // a flow that carries nothing named still says which flow
                // it is
                "four",
            ]
        );
    }

    #[test]
    fn a_payload_may_be_declared_rather_than_named_by_its_type() {
        // `PayloadFeature = Identification PayloadFeatureSpecializationPart
        // ValuePart? | Identification ValuePart | ...`: a payload may be
        // declared and typed, or declared and only given a value
        let ws = resolved(
            "part def A;\n\
             item def Fuel;\n\
             part def V {\n\
             \tpart a : A;\n\
             \tpart b : A;\n\
             \tflow one of named : Fuel [2] from a to b;\n\
             \tflow two of counted = 5 from a to b;\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "V"));
        let written: Vec<&str> = diagram
            .edges
            .iter()
            .filter_map(|edge| edge.label.as_deref())
            .collect();
        assert_eq!(written, ["one of named : Fuel[2]", "two of counted"]);
    }

    #[test]
    fn a_payload_may_redefine_the_one_it_inherits() {
        let ws = resolved(
            "part def A;\n\
             item def Fuel;\n\
             item def Diesel :> Fuel;\n\
             part def Base {\n\
             \tpart a : A;\n\
             \tpart b : A;\n\
             \tflow f of carried : Fuel from a to b;\n\
             }\n\
             part def Sub :> Base {\n\
             \tflow g :>> f of carried :>> Base::f::carried : Diesel from a to b;\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Sub"));
        let written: Vec<&str> = diagram
            .edges
            .iter()
            .filter_map(|edge| edge.label.as_deref())
            .collect();
        // the narrowed payload, and the inherited flow it redefines
        assert_eq!(written, ["g of carried : Diesel", "f of carried : Fuel"]);
    }

    #[test]
    fn an_end_that_refines_another_says_which() {
        // `a-subsetting` and `a-redefinition` -- what an end narrows in
        // the connection it specializes
        let ws = resolved(
            "part def TireBead;\n\
             part def TireMountingRim;\n\
             connection def Seating {\n\
             \tend part bead : TireBead;\n\
             \tend part rim : TireMountingRim;\n\
             }\n\
             connection def BeadSeat :> Seating {\n\
             \tend part inner : TireBead redefines bead;\n\
             \tend part outer : TireMountingRim subsets rim;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let mut written: Vec<&str> = diagram
            .edges
            .iter()
            .filter_map(|edge| edge.label.as_deref())
            .collect();
        written.sort_unstable();
        assert_eq!(
            written,
            ["bead", "inner redefines bead", "outer subsets rim", "rim"]
        );
    }

    #[test]
    fn each_two_ended_statement_gets_the_line_its_production_draws() {
        // clauses 8.2.3.13 to 8.2.3.16: six statements the notation draws
        // six different ways, which one plain line each would flatten
        let ws = resolved(
            "item def Fuel;\n\
             port def FuelPort;\n\
             part def Tank { port out1 : FuelPort; }\n\
             part def Engine { port in1 : FuelPort; }\n\
             part def Vehicle {\n\
             \tpart tank : Tank;\n\
             \tpart eng : Engine;\n\
             \tconnect tank.out1 to eng.in1;\n\
             \tflow fuel of Fuel from tank.out1 to eng.in1;\n\
             \tsuccession flow later of Fuel from tank.out1 to eng.in1;\n\
             \tbind tank.out1 = eng.in1;\n\
             \tallocate tank to eng;\n\
             \tinterface iface connect tank.out1 to eng.in1;\n\
             \tmessage note from tank to eng;\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Vehicle"));
        let drawn: Vec<(Relation, Option<&str>)> = diagram
            .edges
            .iter()
            .map(|edge| (edge.relation, edge.label.as_deref()))
            .collect();
        assert_eq!(
            drawn,
            [
                (Relation::Connection, None),
                (Relation::Flow, Some("fuel of Fuel")),
                (
                    Relation::SuccessionFlow,
                    Some("\u{ab}succession flow\u{bb} later of Fuel")
                ),
                (Relation::Binding, Some("=")),
                (Relation::Allocation, Some("\u{ab}allocate\u{bb}")),
                (Relation::Interface, Some("\u{ab}interface\u{bb} iface")),
                (Relation::Message, Some("note")),
            ]
        );

        // `allocate tank to eng` reaches the whole of each part, so
        // neither end has a rolename; the rest attach to a port
        let allocation = diagram
            .edges
            .iter()
            .find(|edge| edge.relation == Relation::Allocation)
            .unwrap();
        assert_eq!(allocation.ends, (None, None));
        let flow = diagram
            .edges
            .iter()
            .find(|edge| edge.relation == Relation::Flow)
            .unwrap();
        assert_eq!(
            flow.ends,
            (Some("out1".to_string()), Some("in1".to_string()))
        );
    }

    #[test]
    fn satisfaction_is_an_edge_from_the_satisfier_to_the_requirement() {
        let ws = resolved(
            "requirement def R;\n\
             part def P;\n\
             package K {\n\
             \trequirement r : R;\n\
             \tpart p : P;\n\
             \tsatisfy r by p;\n\
             }\n",
        );
        let package = ws
            .named_elements()
            .find(|(_, name)| *name == "K")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), package);

        // the assertion itself is not a box: it names a requirement
        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["r : R", "p : P"]);
        assert_eq!(diagram.edges.len(), 1);
        let edge = &diagram.edges[0];
        assert_eq!(edge.relation, Relation::Satisfy);
        assert_eq!((edge.from, edge.to), (1, 0));
        assert_eq!(edge.label.as_deref(), Some("\u{ab}satisfy\u{bb}"));
    }

    #[test]
    fn a_satisfaction_declaring_its_requirement_is_a_box_as_well() {
        let ws = resolved(
            "requirement def R;\n\
             part def P;\n\
             package K {\n\
             \tpart p : P;\n\
             \tsatisfy requirement r : R by p;\n\
             }\n",
        );
        let package = ws
            .named_elements()
            .find(|(_, name)| *name == "K")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), package);

        // nothing else stands for the requirement, so the assertion does
        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["p : P", "r : R"]);
        assert_eq!(diagram.edges.len(), 1);
        assert_eq!((diagram.edges[0].from, diagram.edges[0].to), (0, 1));
    }

    #[test]
    fn a_satisfaction_without_a_satisfier_is_not_drawn() {
        let ws = resolved(
            "requirement def R;\n\
             package K {\n\
             \trequirement r : R;\n\
             \tsatisfy r;\n\
             }\n",
        );
        let package = ws
            .named_elements()
            .find(|(_, name)| *name == "K")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), package);
        assert_eq!(diagram.nodes.len(), 1);
        assert!(diagram.edges.is_empty());
    }

    #[test]
    fn a_satisfier_outside_the_diagram_is_not_drawn() {
        let ws = resolved(
            "requirement def R;\n\
             part def P;\n\
             part outside : P;\n\
             package K {\n\
             \trequirement r : R;\n\
             \tsatisfy r by outside;\n\
             }\n",
        );
        let package = ws
            .named_elements()
            .find(|(_, name)| *name == "K")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), package);
        assert_eq!(diagram.nodes.len(), 1);
        assert!(diagram.edges.is_empty());
    }

    #[test]
    fn a_typed_end_still_finds_what_it_references() {
        // the end owns a typing as well as the reference
        let ws = resolved(
            "requirement def R;\n\
             package P {\n\
             \trequirement a : R;\n\
             \trequirement b : R;\n\
             \tconnection {\n\
             \t\tend e1 : R ::> a;\n\
             \t\tend e2 : R ::> b;\n\
             \t}\n\
             }\n",
        );
        let package = ws
            .named_elements()
            .find(|(_, name)| *name == "P")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), package);
        assert_eq!(diagram.edges.len(), 1);
        // the boxes it joins are `a` and `b` themselves, so neither end
        // has a rolename of its own to write
        assert_eq!((diagram.edges[0].from, diagram.edges[0].to), (0, 1));
        assert_eq!(diagram.edges[0].ends, (None, None));
    }

    #[test]
    fn an_end_that_reaches_deeper_is_named_by_the_chain_it_reaches_through() {
        // `proxy-label = '.'? FeatureChainMember`: `connect w.hub.pin`
        // reaches past what `w` declares, and naming only `pin` would say
        // `w` declares one
        let ws = resolved(
            "port def Pin;\n\
             part def Hub { port pin : Pin; }\n\
             part def Wheel { part hub : Hub; }\n\
             part def Axle { port mount : Pin; }\n\
             part def Car {\n\
             \tpart w : Wheel;\n\
             \tpart a : Axle;\n\
             \tconnect w.hub.pin to a.mount;\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Car"));
        assert_eq!(
            diagram.edges[0].ends,
            (Some("hub.pin".to_string()), Some("mount".to_string()))
        );
    }

    #[test]
    fn an_end_outside_the_definition_is_not_drawn() {
        // whichever side leaves the diagram, the line has nowhere to land
        for wiring in ["\tconnect w.hub to Wheel;\n", "\tconnect Wheel to w.hub;\n"] {
            let ws = resolved(&format!(
                "part def Wheel {{ port hub; }}\n\
                 part def Car {{\n\
                 \tpart w : Wheel;\n\
                 {wiring}\
                 }}\n"
            ));
            let diagram = interconnection_diagram(ws.model(), definition(&ws, "Car"));
            assert_eq!(diagram.nodes.len(), 1);
            assert!(diagram.edges.is_empty(), "{wiring}");
        }
    }

    #[test]
    fn a_connection_between_two_features_of_one_part_is_not_drawn() {
        let ws = resolved(
            "part def Wheel { port hub; port rim; }\n\
             part def Car {\n\
             \tpart w : Wheel;\n\
             \tconnect w.hub to w.rim;\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Car"));
        assert_eq!(diagram.nodes.len(), 1);
        assert!(diagram.edges.is_empty());
    }

    #[test]
    fn a_part_box_lists_the_ports_its_type_declares() {
        let ws = resolved(
            "part def Wheel { port hub; port rim; }\n\
             part def Car {\n\
             \tpart w : Wheel;\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Car"));
        let drawn: Vec<String> = lines(&diagram.nodes[0]).map(Feature::label).collect();
        // the usage declares nothing of its own, so both come from Wheel
        // and are marked as inherited (`el-prefix = '^'`)
        assert_eq!(drawn, ["^hub", "^rim"]);
    }

    #[test]
    fn a_part_box_carries_its_sub_parts_as_boxes() {
        let ws = resolved(
            "part def Bolt;\n\
             part def Wheel { port hub; part bolt : Bolt; }\n\
             part def Car {\n\
             \tpart w : Wheel;\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Car"));
        let wheel = &diagram.nodes[0];

        let nested: Vec<&str> = wheel.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(nested, ["^bolt : Bolt"]);
        // the sub-part is a box now, so it is not also a compartment line
        let lines: Vec<String> = lines(wheel).map(Feature::label).collect();
        assert_eq!(lines, ["^hub"]);
        // nesting stops at one level
        assert!(wheel.children[0].children.is_empty());
    }

    #[test]
    fn a_nested_view_holds_what_wires_it_together() {
        // `interconnection-view =| (interconnection-element)*`: the parts
        // inside a box and the connections between them are one view, and
        // the parts alone are the half that says less
        let ws = resolved(
            "port def Hub;\n\
             part def Wheel { port hub : Hub; }\n\
             part def Axle { port mount : Hub; }\n\
             part def Chassis {\n\
             \tpart w : Wheel;\n\
             \tpart a : Axle;\n\
             \tconnect w.hub to a.mount;\n\
             }\n\
             part def Car { part c : Chassis; }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Car"));
        let chassis = &diagram.nodes[0];
        assert_eq!(
            chassis
                .children
                .iter()
                .map(|child| child.name.as_str())
                .collect::<Vec<_>>(),
            ["^w : Wheel", "^a : Axle"]
        );
        assert_eq!(chassis.links.len(), 1);
        let link = &chassis.links[0];
        assert_eq!((link.from, link.to), (0, 1));
        assert_eq!(link.relation, Relation::Connection);
        assert_eq!(
            link.ends,
            (Some("hub".to_string()), Some("mount".to_string()))
        );
    }

    #[test]
    fn a_behaviour_nests_its_own_flow() {
        // `action-flow-compartment` holds the same kind of view, so an
        // action drawn as an empty frame is one whose steps went unsaid
        let ws = resolved(
            "action def Grind;\n\
             action def Brew;\n\
             action def MakeCoffee {\n\
             \taction g : Grind;\n\
             \taction b : Brew;\n\
             \tfirst g then b;\n\
             }\n\
             part def Machine { action make : MakeCoffee; }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Machine"));
        let make = &diagram.nodes[0];
        assert_eq!(
            make.children
                .iter()
                .map(|child| child.name.as_str())
                .collect::<Vec<_>>(),
            ["^g : Grind", "^b : Brew"]
        );
        assert_eq!(make.links.len(), 1);
        assert_eq!(make.links[0].relation, Relation::Succession);
        // and what became a box inside is not listed in a compartment too
        assert!(lines(make).all(|line| line.name != "g" && line.name != "b"));
    }

    #[test]
    fn a_succession_is_not_a_transition() {
        // `transition` and `st-succession` are two edges of a state
        // transition view: one waits for something and the other does
        // not, and each is its own relation
        let ws = resolved(
            "state def Modes {\n\
             \tstate off;\n\
             \tstate on;\n\
             \ttransition off_to_on first off then on;\n\
             \tsuccession on then off;\n\
             }\n\
             action def Steps { action a; action b; first a then b; }\n",
        );
        let relations = |name: &str| {
            interconnection_diagram(ws.model(), definition(&ws, name))
                .edges
                .iter()
                .map(|edge| edge.relation)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            relations("Modes"),
            [Relation::Transition, Relation::StateSuccession]
        );
        // and a step following a step in a flow of actions is neither:
        // `aflow-succession`, the dashed one
        assert_eq!(relations("Steps"), [Relation::Succession]);
    }

    #[test]
    fn a_behaviour_calls_its_directed_features_parameters() {
        let ws = resolved(
            "item def Fuel;\n\
             action def Burn {\n\
             \tin item supply : Fuel;\n\
             \tout item spent : Fuel;\n\
             }\n\
             part def Engine { action b : Burn; }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Engine"));
        assert_eq!(
            diagram.nodes[0]
                .compartments
                .iter()
                .map(|compartment| compartment.label)
                .collect::<Vec<_>>(),
            ["parameters"]
        );
    }

    #[test]
    fn a_portion_and_an_individual_have_compartments_of_their_own() {
        // `individuals-compartment`, `snapshots-compartment` and
        // `timeslices-compartment` come from the flags the notation
        // writes, and all three are occurrences
        let ws = resolved(
            "occurrence def O;\n\
             part def P {\n\
             \toccurrence o : O;\n\
             \tindividual i : O;\n\
             \tsnapshot s : O;\n\
             \ttimeslice t : O;\n\
             }\n",
        );
        // (on its own: beside a box for `O` each of them is a node)
        let diagram = definition_diagram(ws.model(), &[definition(&ws, "P")]);
        let part = diagram.nodes.iter().find(|n| n.name == "P").unwrap();
        assert_eq!(
            part.compartments
                .iter()
                .map(|compartment| compartment.label)
                .collect::<Vec<_>>(),
            ["occurrences", "individuals", "snapshots", "timeslices"]
        );
    }

    #[test]
    fn an_action_says_who_carries_it_out() {
        // `performed-by-compartment-contents = QualifiedName* '\u{2026}'?`:
        // `part p { perform flow.step; }` is how a model says which part
        // carries out a step, and the step said nothing about it
        let ws = resolved(
            "action def Generate;\n\
             action providePower {\n\
             \taction generateTorque : Generate;\n\
             }\n\
             part def Logical { perform providePower.generateTorque; }\n\
             part def Physical { perform providePower.generateTorque; }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "providePower"));
        // two performers, so the lane heading names one and the
        // compartment still has the rest to say
        assert_eq!(
            diagram.nodes[0]
                .compartments
                .iter()
                .map(|compartment| (
                    compartment.label,
                    compartment
                        .lines
                        .iter()
                        .map(Feature::label)
                        .collect::<Vec<_>>()
                ))
                .collect::<Vec<_>>(),
            [(
                "performed by",
                vec!["Logical".to_string(), "Physical".to_string()]
            )]
        );
    }

    #[test]
    fn a_requirement_says_what_satisfies_it_where_no_line_can() {
        // `satisfies-compartment = UsageDeclaration* '\u{2026}'?`: the
        // satisfaction is a line where both ends are on the canvas, and
        // where they are not the requirement said nothing at all
        let ws = resolved(
            "part def Rocket;\n\
             requirement def Lift;\n\
             part def System {\n\
             \trequirement lift : Lift;\n\
             \tpart rocket : Rocket;\n\
             \tsatisfy lift by rocket;\n\
             }\n\
             part def Other { part spare : Rocket; }\n\
             part def Wider { requirement lift2 : Lift; }\n\
             satisfy Wider::lift2 by Other::spare;\n",
        );
        // drawn together: the line says it, and the compartment does not
        let inside = interconnection_diagram(ws.model(), definition(&ws, "System"));
        assert!(inside
            .edges
            .iter()
            .any(|edge| edge.relation == Relation::Satisfy));
        assert!(inside.nodes.iter().all(|node| node.compartments.is_empty()));

        // the satisfier outside: no line to draw, so it is said in words
        let apart = interconnection_diagram(ws.model(), definition(&ws, "Wider"));
        assert_eq!(
            apart.nodes[0]
                .compartments
                .iter()
                .map(|compartment| (compartment.label, compartment.lines[0].label()))
                .collect::<Vec<_>>(),
            [("satisfies", "spare".to_string())]
        );
    }

    #[test]
    fn a_negated_satisfaction_is_no_satisfaction_to_list() {
        let ws = resolved(
            "part def Rocket;\n\
             requirement def Lift;\n\
             part def Other { part spare : Rocket; }\n\
             part def Wider { requirement lift2 : Lift; }\n\
             not satisfy Wider::lift2 by Other::spare;\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Wider"));
        assert!(diagram.nodes[0].compartments.is_empty());
    }

    #[test]
    fn a_view_is_partitioned_by_who_carries_each_node_out() {
        // `perform-actions-swimlanes = (swimlane)*`, one per performer in
        // the order they first take part
        let ws = resolved(
            "action def Generate;\n\
             action def Convert;\n\
             action providePower {\n\
             \taction generateTorque : Generate;\n\
             \taction convert : Convert;\n\
             \taction spare : Convert;\n\
             }\n\
             part def Engine { perform providePower.generateTorque; }\n\
             part def Gearbox { perform providePower.convert; }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "providePower"));
        let names = |at: &usize| diagram.nodes[*at].name.clone();
        assert_eq!(
            diagram
                .lanes
                .iter()
                .map(|lane| (
                    lane.name.as_str(),
                    lane.nodes.iter().map(names).collect::<Vec<_>>()
                ))
                .collect::<Vec<_>>(),
            [
                ("Engine", vec!["generateTorque : Generate".to_string()]),
                ("Gearbox", vec!["convert : Convert".to_string()]),
            ]
        );
        // `spare` is in no lane: nothing says who carries it out
        assert_eq!(diagram.nodes.len(), 3);
        // and the lane says who performs it, so the compartment does not
        // say it a second time
        assert!(diagram
            .nodes
            .iter()
            .all(|node| node.compartments.is_empty()));
    }

    #[test]
    fn an_action_that_declares_what_it_performs_says_nothing_twice() {
        // `perform action a;` declares the action it performs, so the
        // owner performing it is not news
        let ws = resolved(
            "action def Generate;\n\
             part def Logical { perform action generateTorque : Generate; }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Logical"));
        assert!(diagram.nodes[0].compartments.is_empty());
    }

    #[test]
    fn a_subsetting_that_leaves_the_view_is_said_in_words_too() {
        let ws = resolved(
            "part def Engine;\n\
             part def Car { part engine : Engine; }\n\
             part def Truck { part huge :> Car::engine; }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Truck"));
        assert_eq!(
            diagram.nodes[0]
                .compartments
                .iter()
                .map(|compartment| (compartment.label, compartment.lines[0].label()))
                .collect::<Vec<_>>(),
            [("relationships", "subsets engine".to_string())]
        );
    }

    #[test]
    fn a_branch_and_a_loop_say_what_they_ask() {
        // `if-condition ='if condition'`, `while-condition ='while
        // condition'` and `iteration ='for iterator'`: a node holding
        // only its body says a flow branches or repeats without saying
        // on what -- and the condition was being read and dropped
        let ws = resolved(
            "attribute def Real;\n\
             action def Step;\n\
             action def Machine {\n\
             \tattribute hot : Real;\n\
             \taction heat : Step;\n\
             \taction cool : Step;\n\
             \tif hot > 100 { action chill : Step; }\n\
             \twhile hot > 0 { action tick : Step; }\n\
             \tfor t in 1..3 { action each : Step; }\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Machine"));
        let asked: Vec<(&str, &str, String)> = diagram
            .nodes
            .iter()
            .flat_map(|node| {
                node.compartments.iter().map(move |compartment| {
                    (
                        node.keyword.as_str(),
                        compartment.label,
                        compartment.lines[0].label(),
                    )
                })
            })
            .collect();
        assert_eq!(
            asked,
            [
                ("if", "if condition", "hot > 100".to_string()),
                ("loop", "while condition", "hot > 0".to_string()),
                ("loop", "for iterator", "t in 1..3".to_string()),
            ]
        );
        // and each is a node of its own, named or not
        assert_eq!(
            diagram
                .nodes
                .iter()
                .map(|node| node.name.as_str())
                .collect::<Vec<_>>(),
            ["heat : Step", "cool : Step", "", "", ""]
        );
        // the body of a branch or a loop is drawn inside it -- each
        // holds an action flow view of its own
        assert_eq!(
            diagram
                .nodes
                .iter()
                .flat_map(|node| node.children.iter().map(|child| child.name.as_str()))
                .collect::<Vec<_>>(),
            ["chill : Step", "tick : Step", "each : Step"]
        );
    }

    #[test]
    fn a_loop_that_stops_when_asked_says_until_and_not_while() {
        // `until-condition ='until condition'`: `until n == 7` ends the
        // loop once it holds, the opposite of what a `while` asks, and
        // both were drawn as a `while condition`
        let ws = resolved(
            "attribute def Integer;\n\
             action def Step;\n\
             action def M {\n\
             \tattribute n : Integer;\n\
             \tloop { action l : Step; } until n == 7;\n\
             \twhile n < 10 { action w : Step; } until n == 5;\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "M"));
        let asked: Vec<Vec<(&str, String)>> = diagram
            .nodes
            .iter()
            .filter(|node| node.keyword == "loop")
            .map(|node| {
                node.compartments
                    .iter()
                    .flat_map(|compartment| {
                        compartment
                            .lines
                            .iter()
                            .map(move |line| (compartment.label, line.label()))
                    })
                    .collect()
            })
            .collect();
        assert_eq!(
            asked,
            [
                vec![("until condition", "n == 7".to_string())],
                vec![
                    ("while condition", "n < 10".to_string()),
                    ("until condition", "n == 5".to_string()),
                ],
            ]
        );
    }

    #[test]
    fn an_else_if_is_drawn_inside_the_if_it_is_the_otherwise_of() {
        // `else if q { ... }` hands the first `if` a second one, which
        // was drawn nowhere -- and with it every step it guards
        let ws = resolved(
            "action def Step;\n\
             action def A {\n\
             \tin p; in q;\n\
             \tif p { action x : Step; } else if q { action y : Step; } else { action z : Step; }\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "A"));
        let first = diagram
            .nodes
            .iter()
            .find(|node| node.keyword == "if")
            .expect("the first `if` is drawn");
        let asks = |node: &Node| -> Vec<(&str, String)> {
            node.compartments
                .iter()
                .flat_map(|compartment| {
                    compartment
                        .lines
                        .iter()
                        .map(move |line| (compartment.label, line.label()))
                })
                .collect()
        };
        assert_eq!(asks(first), [("if condition", "p".to_string())]);
        let inside: Vec<&str> = first
            .children
            .iter()
            .map(|it| it.keyword.as_str())
            .collect();
        // the branch taken first, then the one taken otherwise
        assert_eq!(first.children.len(), 2, "{inside:?}");
        assert!(first.children[0].name.starts_with('x'));
        let otherwise = &first.children[1];
        assert_eq!(otherwise.keyword, "if");
        assert_eq!(asks(otherwise), [("if condition", "q".to_string())]);
        let steps: Vec<&str> = otherwise
            .children
            .iter()
            .map(|it| it.name.as_str())
            .collect();
        assert_eq!(steps, ["y : Step", "z : Step"]);
    }

    #[test]
    fn a_bare_loop_is_the_same_node_asking_nothing() {
        // `WhileLoopNode : WhileLoopActionUsage = ... ( 'while'
        // ExpressionParameterMember | 'loop' EmptyParameterMember ) ...`
        let ws = resolved(
            "action def Step;\n\
             action def M {\n\
             \taction a : Step;\n\
             \tloop { action tick : Step; }\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "M"));
        let loop_node = diagram.nodes.iter().find(|n| n.keyword == "loop").unwrap();
        assert!(loop_node.compartments.is_empty(), "it asks nothing");
        assert_eq!(
            loop_node
                .children
                .iter()
                .map(|child| child.name.as_str())
                .collect::<Vec<_>>(),
            ["tick : Step"]
        );
    }

    #[test]
    fn a_transition_is_a_line_and_a_succession_has_a_compartment() {
        // the states clause gives a succession its own compartment
        // (`successions-compartment`) and a transition none at all: a
        // transition listed under `actions` says the state owns an action
        // by that name
        let ws = resolved(
            "state def Modes {\n\
             \tstate off;\n\
             \tstate on;\n\
             \ttransition off_to_on first off then on;\n\
             \tsuccession back first on then off;\n\
             }\n\
             part def Box { state m : Modes; }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Box"));
        let listed: Vec<(&str, &str)> = diagram.nodes[0]
            .compartments
            .iter()
            .flat_map(|compartment| {
                compartment
                    .lines
                    .iter()
                    .map(move |line| (compartment.label, line.name.as_str()))
            })
            .collect();
        assert_eq!(listed, [("successions", "back")]);
    }

    #[test]
    fn a_state_action_says_which_of_the_three_it_is() {
        // `entry-action-name-comp = '\u{ab}' 'entry' OccurrenceUsagePrefix
        // 'action' '\u{bb}'`, and the same for `do` and `exit`
        let ws = resolved(
            "action def Warm;\n\
             action def Watch;\n\
             action def Cool;\n\
             state def Heating {\n\
             \tentry action begin : Warm;\n\
             \tdo action keep : Watch;\n\
             \texit action stop : Cool;\n\
             }\n\
             part def Oven { state h : Heating; }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Oven"));
        assert_eq!(
            diagram.nodes[0]
                .children
                .iter()
                .map(|child| child.keyword.as_str())
                .collect::<Vec<_>>(),
            ["entry action", "do action", "exit action"]
        );
    }

    #[test]
    fn nested_parts_skip_what_cannot_be_drawn() {
        let ws = resolved(
            "part def Bolt;\n\
             part def Wheel { part bolt : Bolt; part loose; }\n\
             part def Car {\n\
             \tpart w : Wheel { part bolt : Bolt; }\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Car"));
        let nested: Vec<&str> = diagram.nodes[0]
            .children
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        // the usage writes `bolt` too, and the type's repeat is not drawn
        // twice; an untyped sub-part keeps its bare name, marked as the
        // type's and not the usage's own
        assert_eq!(nested, ["bolt : Bolt", "^loose"]);
    }

    #[test]
    fn an_unnamed_sub_part_is_skipped() {
        let mut model = Model::new();
        let definition = model.create(ElementKind::PartDefinition);
        let part = model.create(ElementKind::PartUsage);
        model.set(part, "declaredName", Value::String("w".to_string()));
        model.add_owned(definition, part);
        let anonymous = model.create(ElementKind::PartUsage);
        model.add_owned(part, anonymous);

        let diagram = interconnection_diagram(&model, definition);
        assert_eq!(diagram.nodes.len(), 1);
        assert!(diagram.nodes[0].children.is_empty());
    }

    #[test]
    fn a_part_redefining_a_feature_keeps_its_own_entry() {
        let ws = resolved(
            "port def Fast;\n\
             part def Wheel { port hub; }\n\
             part def Car {\n\
             \tpart w : Wheel { port hub : Fast; }\n\
             }\n",
        );
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Car"));
        let drawn: Vec<String> = lines(&diagram.nodes[0]).map(Feature::label).collect();
        assert_eq!(drawn, ["hub : Fast"]);
    }

    #[test]
    fn an_untyped_part_keeps_its_bare_name() {
        let ws = resolved("part def Car {\n\tpart w;\n}\n");
        let diagram = interconnection_diagram(ws.model(), definition(&ws, "Car"));
        assert_eq!(diagram.nodes[0].name, "w");
    }

    #[test]
    fn an_unnamed_part_is_skipped() {
        let mut model = Model::new();
        let definition = model.create(ElementKind::PartDefinition);
        let anonymous = model.create(ElementKind::PartUsage);
        model.add_owned(definition, anonymous);
        let diagram = interconnection_diagram(&model, definition);
        assert_eq!(diagram, Diagram::default());
    }
}

#[cfg(test)]
mod connector_box_tests {
    use super::*;
    use crate::tests::resolved;

    /// `ConnectionUsage` specializes `PartUsage`, so a named connection
    /// would become a box unless connectors are excluded.
    #[test]
    fn a_named_connection_is_an_edge_and_not_a_box() {
        let ws = resolved(
            "part def Wheel { port hub; }\n\
             part def Axle { port mount; }\n\
             connection def Link;\n\
             part def Car {\n\
             \tattribute mass;\n\
             \tpart w : Wheel;\n\
             \tpart a : Axle;\n\
             \tconnect wheelToAxle : Link connect w.hub to a.mount;\n\
             }\n",
        );
        let car = ws
            .named_elements()
            .find(|(_, name)| *name == "Car")
            .map(|(id, _)| id)
            .unwrap();

        let inner = interconnection_diagram(ws.model(), car);
        let names: Vec<&str> = inner.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["w : Wheel", "a : Axle"]);

        // the same exclusion keeps it out of the definition diagram's
        // composition edges, where it would otherwise be a part of Car
        let outer = definition_diagram(ws.model(), &[ws.root()]);
        let composed: Vec<&str> = outer
            .edges
            .iter()
            .filter(|e| e.relation == Relation::Composition)
            .map(|e| outer.nodes[e.to].name.as_str())
            .collect();
        assert_eq!(composed, ["w", "a"]);
    }
}

#[cfg(test)]
mod behaviour_tests {
    use super::*;
    use crate::tests::resolved;

    fn internal(source: &str, name: &str) -> Diagram {
        let ws = resolved(source);
        let owner = ws
            .named_elements()
            .find(|(_, declared)| *declared == name)
            .map(|(id, _)| id)
            .unwrap();
        interconnection_diagram(ws.model(), owner)
    }

    #[test]
    fn a_boundary_drawn_on_its_own_still_says_what_it_relates_to() {
        // the box the whole view is read inside is pushed before the
        // compartments are worked out, or it alone would go without them
        let diagram = internal(
            "part def Whole;\npart def Millis :> Whole { port p; }\n",
            "Millis",
        );
        let labels: Vec<&str> = diagram.nodes[0]
            .compartments
            .iter()
            .map(|compartment| compartment.label)
            .collect();
        assert!(labels.contains(&"relationships"), "{labels:?}");
    }

    #[test]
    fn the_internal_view_of_a_usage_shows_what_its_type_is_made_of() {
        // `--internal vehicle` on a usage must not draw an empty page:
        // the usage owns no parts of its own, and only its type does
        let diagram = internal(
            "part def Wheel;\n\
             part def Vehicle { part w : Wheel; }\n\
             part def Fleet { part vehicle : Vehicle; }\n",
            "vehicle",
        );
        let drawn: Vec<&str> = diagram
            .nodes
            .iter()
            .map(|node| node.name.as_str())
            .collect();
        // (marked as what the usage has from its definition)
        assert_eq!(drawn, ["^w : Wheel"]);
    }

    #[test]
    fn a_state_definition_draws_its_states_and_transitions() {
        let diagram = internal(
            "state def Modes {\n\
             \tstate off;\n\
             \tstate on;\n\
             \ttransition off_to_on first off then on;\n\
             \ttransition on_to_off first on then off;\n\
             }\n",
            "Modes",
        );

        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["off", "on"]);
        // `transition-label` has no place for a transition's name, and
        // one that waits for nothing and does nothing has nothing to say
        assert_eq!(
            diagram.edges,
            [
                Edge {
                    from: 0,
                    to: 1,
                    relation: Relation::Transition,
                    roles: (None, None),
                    frames: (None, None),
                    inside: (None, None),
                    ends: (None, None),
                    label: None,
                },
                Edge {
                    from: 1,
                    to: 0,
                    relation: Relation::Transition,
                    roles: (None, None),
                    frames: (None, None),
                    inside: (None, None),
                    ends: (None, None),
                    label: None,
                },
            ]
        );
    }

    #[test]
    fn a_transition_label_says_what_it_does_and_not_what_it_is_called() {
        let diagram = internal(
            "part def B { port p; }\n\
             state def S {\n\
             \tstate a;\n\
             \tstate b;\n\
             \tpart sink : B;\n\
             \ttransition t1 first a do send 1 to sink.p then b;\n\
             \ttransition first b do send 2 to sink.p then a;\n\
             }\n",
            "S",
        );
        let labels: Vec<Option<&str>> = diagram.edges.iter().map(|e| e.label.as_deref()).collect();
        // named or not, each says what it does on the way across
        assert_eq!(
            labels,
            [Some("/ send 1 to sink.p"), Some("/ send 2 to sink.p")]
        );
    }

    #[test]
    fn a_transition_label_carries_the_payload_it_waits_for() {
        let diagram = internal(
            "item def P;\n\
             state def S {\n\
             \tstate a;\n\
             \tstate b;\n\
             \ttransition t1 first a accept pub : P then b;\n\
             }\n",
            "S",
        );
        assert_eq!(diagram.edges[0].label.as_deref(), Some("pub : P"));

        // the whole of `transition-label`: trigger, guard, effect
        let full = internal(
            "item def P;\n\
             part def B { port pt; }\n\
             state def S {\n\
             \tstate a;\n\
             \tstate b;\n\
             \tpart sink : B;\n\
             \ttransition t1 first a accept pub : P if pub != null \
             do send 1 to sink.pt then b;\n\
             }\n",
            "S",
        );
        assert_eq!(
            full.edges[0].label.as_deref(),
            Some("pub : P [pub != null] / send 1 to sink.pt")
        );

        // a payload written as its type alone is the type it waits for:
        // `PayloadFeature = ... | OwnedFeatureTyping OwnedMultiplicity?`
        let untyped = internal(
            "attribute def Pub;\n\
             state def S {\n\
             \tstate a;\n\
             \tstate b;\n\
             \ttransition first a accept Pub then b;\n\
             }\n",
            "S",
        );
        assert_eq!(untyped.edges[0].label.as_deref(), Some("Pub"));
    }

    #[test]
    fn an_unnamed_succession_has_no_label() {
        let diagram = internal(
            "action def Flow {\n\
             \taction a;\n\
             \taction b;\n\
             \tfirst a then b;\n\
             }\n",
            "Flow",
        );
        assert_eq!(diagram.edges.len(), 1);
        assert_eq!(diagram.edges[0].label, None);
    }

    /// What must not drop out of an internal view without a word: a step
    /// written without a name, with every succession through it; the
    /// `start` and `done` a flow begins and ends at; a state that handles
    /// an event and stays; and a connection to the definition's own port.
    #[test]
    fn nothing_a_flow_or_a_wiring_runs_through_is_left_out() {
        let edges = |diagram: &Diagram| {
            let mut found: Vec<(String, String)> = diagram
                .edges
                .iter()
                .map(|e| {
                    let at = |n: usize| {
                        let node = &diagram.nodes[n];
                        match node.shape {
                            Shape::Initial => "(start)".to_string(),
                            Shape::Final => "(done)".to_string(),
                            Shape::Diamond => "<>".to_string(),
                            _ if node.name.is_empty() => format!("({})", node.keyword),
                            _ => node.name.clone(),
                        }
                    };
                    (at(e.from), at(e.to))
                })
                .collect();
            found.sort();
            found
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());

        // `start` and `done` are the library's, so this one is read with it
        let flow = {
            let mut ws = sysml_semantics::Workspace::new();
            ws.load_dir(&sysml_corpus::library()).unwrap();
            ws.add_file(
                "test.sysml",
                "action def W {\n\
             \tin x : ScalarValues::Integer;\n\
             \tfirst start;\n\
             \tthen action a;\n\
             \tthen assign x := 1;\n\
             \tthen decide;\n\
             \t\tif x > 1 then b;\n\
             \t\telse c;\n\
             \taction b;\n\
             \tthen done;\n\
             \taction c;\n\
             }\n",
            );
            ws.resolve_all();
            let owner = ws
                .named_elements()
                .find(|(_, declared)| *declared == "W")
                .map(|(id, _)| id)
                .unwrap();
            interconnection_diagram(ws.model(), owner)
        };
        assert_eq!(
            edges(&flow),
            [
                pair("(assign)", "<>"),
                pair("(start)", "a"),
                pair("<>", "b"),
                pair("<>", "c"),
                pair("a", "(assign)"),
                pair("b", "(done)"),
            ]
        );

        let machine = internal(
            "attribute def Sig;\n\
             state def M {\n\
             \tentry; then off;\n\
             \tstate off;\n\
             \ttransition stay first off accept Sig then off;\n\
             }\n",
            "M",
        );
        assert!(
            machine
                .edges
                .iter()
                .any(|e| e.from == e.to && e.relation == Relation::Transition),
            "{:?}",
            machine.edges
        );

        let wired = internal(
            "port def P;\n\
             part def A { port q : P; }\n\
             part def Sys {\n\
             \tport p : P;\n\
             \tpart a : A;\n\
             \tconnect p to a.q;\n\
             }\n",
            "Sys",
        );
        assert_eq!(edges(&wired), [pair("p : P", "a : A")]);
        // a feature of the model's own called `done` is no end of the flow
        let own = internal(
            "action def W {\n\tattribute done;\n\taction a;\n\tthen done;\n}\n",
            "W",
        );
        assert!(own.nodes.iter().all(|n| n.shape != Shape::Final));
        // and a port nothing inside connects to is not drawn
        let alone = internal("port def P;\npart def S { port p : P; part a; }\n", "S");
        assert!(alone.nodes.iter().all(|n| n.name != "p : P"));
    }

    #[test]
    fn a_control_node_is_drawn_as_its_glyph_not_as_a_box() {
        // `action-flow-node = start-node | done-node | terminate-node |
        // fork-node | join-node | decision-node | merge-node | ...`:
        // none of these is a box, and drawing them as boxes says a flow
        // splits at an action
        let diagram = internal(
            "action def Brew {\n\
             \taction heat;\n\
             \tfork split;\n\
             \tjoin gather;\n\
             \tmerge again;\n\
             \tdecide which;\n\
             \taction stop terminate;\n\
             \tfirst heat then split;\n\
             \tfirst split then gather;\n\
             \tfirst gather then which;\n\
             \tfirst which then again;\n\
             \tfirst again then stop;\n\
             }\n",
            "Brew",
        );
        let drawn: Vec<(&str, Shape)> = diagram
            .nodes
            .iter()
            .map(|node| (node.name.as_str(), node.shape))
            .collect();
        assert_eq!(
            drawn,
            [
                ("heat", Shape::Box),
                ("split", Shape::Bar),
                ("gather", Shape::Bar),
                ("again", Shape::Diamond),
                ("which", Shape::Diamond),
                ("stop", Shape::Cross),
            ]
        );
    }

    #[test]
    fn a_then_succession_continues_from_what_stands_before_it() {
        // `action A1; then J;` is the shorthand chain: A1 flows into J.
        // Only a `then` with nothing before it starts from a circle.
        let diagram = internal(
            "action def Flow {\n\
             \taction a;\n\
             \tthen j;\n\
             \tjoin j;\n\
             \tthen b;\n\
             \taction b;\n\
             }\n",
            "Flow",
        );
        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["a", "j", "b"]);
        // none of them is the start marker, and the join is the bar the
        // standard draws a `join-node` as
        assert_eq!(
            diagram.nodes.iter().map(|n| n.shape).collect::<Vec<_>>(),
            [Shape::Box, Shape::Bar, Shape::Box]
        );
        assert_eq!(
            diagram
                .edges
                .iter()
                .map(|e| (e.from, e.to))
                .collect::<Vec<_>>(),
            [(0, 1), (1, 2)]
        );

        // the `then`s under a fork all leave the fork, and every branch
        // under a decide leaves the decision (SysML 7.17.4/7.17.5): a
        // succession is no occurrence, so the next one does not start
        // where it arrived
        let fanned = internal(
            "action def Flow {\n\
             \tin x : ScalarValues::Integer;\n\
             \taction s;\n\
             \tthen fork f;\n\
             \t\tthen a;\n\
             \t\tthen b;\n\
             \taction a;\n\
             \taction b;\n\
             \tdecide d;\n\
             \t\tif x > 1 then a;\n\
             \t\tif x < 0 then c;\n\
             \t\telse b;\n\
             \taction c;\n\
             }\n",
            "Flow",
        );
        let at = |name: &str| fanned.nodes.iter().position(|n| n.name == name).unwrap();
        let mut edges: Vec<(usize, usize)> = fanned.edges.iter().map(|e| (e.from, e.to)).collect();
        edges.sort();
        let mut expected = vec![
            (at("s"), at("f")),
            (at("f"), at("a")),
            (at("f"), at("b")),
            (at("d"), at("a")),
            (at("d"), at("c")),
            (at("d"), at("b")),
        ];
        expected.sort();
        assert_eq!(edges, expected);

        // a succession into something that is not drawn has nowhere to go
        let nowhere = internal(
            "action def Flow {\n\
             \tattribute x;\n\
             \tthen x;\n\
             }\n",
            "Flow",
        );
        assert!(nowhere.nodes.is_empty());
        assert!(nowhere.edges.is_empty());
    }

    #[test]
    fn an_action_definition_draws_its_successions() {
        let diagram = internal(
            "action def Flow {\n\
             \taction a;\n\
             \tmerge m;\n\
             \taction b;\n\
             \tfirst a then m;\n\
             \tfirst m then b;\n\
             }\n",
            "Flow",
        );

        // the merge node is one of the boxes the flow runs through
        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["a", "m", "b"]);
        assert!(diagram
            .edges
            .iter()
            .all(|e| e.relation == Relation::Succession));
        assert_eq!(diagram.edges.len(), 2);
    }

    /// `TransitionUsage` is an `ActionUsage`, so a named transition would
    /// become a box unless relationships are excluded.
    #[test]
    fn a_named_transition_is_an_edge_and_not_a_box() {
        let diagram = internal(
            "state def Modes {\n\
             \tstate off;\n\
             \tstate on;\n\
             \ttransition named first off then on;\n\
             }\n",
            "Modes",
        );
        assert_eq!(diagram.nodes.len(), 2);
        assert_eq!(diagram.edges.len(), 1);
    }
}

#[cfg(test)]
mod initial_tests {
    use super::*;
    use crate::tests::resolved;

    #[test]
    fn an_entry_succession_starts_from_a_filled_circle() {
        let ws = resolved(
            "state def Modes {\n\
             \tentry; then off;\n\
             \tstate off;\n\
             \tstate on;\n\
             \ttransition first off then on;\n\
             }\n",
        );
        let modes = ws
            .named_elements()
            .find(|(_, name)| *name == "Modes")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), modes);

        // two states plus the circle the machine starts at
        assert_eq!(diagram.nodes.len(), 3);
        let initial = diagram
            .nodes
            .iter()
            .position(|n| n.shape == Shape::Initial)
            .unwrap();
        assert!(diagram.nodes[initial].name.is_empty());
        // `st-succession`, which a state view draws plain
        assert!(diagram
            .edges
            .iter()
            .any(|e| e.from == initial && e.relation == Relation::StateSuccession));
        assert_eq!(diagram.edges.len(), 2);
    }

    #[test]
    fn a_one_ended_connector_that_is_not_a_succession_is_skipped() {
        // `bind w = 1;` resolves one operand, and a binding is not the
        // entry point of anything
        let ws = resolved("part def Car {\n\tpart w;\n\tbind w = 1;\n}\n");
        let car = ws
            .named_elements()
            .find(|(_, name)| *name == "Car")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), car);
        assert_eq!(diagram.nodes.len(), 1);
        assert!(diagram.edges.is_empty());
    }

    #[test]
    fn an_entry_succession_into_nothing_drawable_is_skipped() {
        let ws = resolved("state def Modes {\n\tentry; then elsewhere;\n}\n");
        let modes = ws
            .named_elements()
            .find(|(_, name)| *name == "Modes")
            .map(|(id, _)| id)
            .unwrap();
        assert_eq!(
            interconnection_diagram(ws.model(), modes),
            Diagram::default()
        );
    }
}

#[cfg(test)]
mod faithfulness_tests {
    use super::*;
    use crate::tests::resolved;

    fn named(ws: &sysml_semantics::Workspace, name: &str) -> ElementId {
        ws.named_elements()
            .find(|(_, declared)| *declared == name)
            .map(|(id, _)| id)
            .unwrap()
    }

    fn drawn_lines(diagram: &Diagram, box_name: &str) -> Vec<String> {
        let node = diagram
            .nodes
            .iter()
            .find(|node| node.name == box_name)
            .unwrap_or_else(|| panic!("no box `{box_name}` in {:?}", diagram.nodes));
        lines(node).map(Feature::label).collect()
    }

    fn whole(source: &str) -> Diagram {
        let ws = resolved(source);
        definition_diagram(ws.model(), &[ws.root()])
    }

    fn internal(source: &str, name: &str) -> Diagram {
        let ws = resolved(source);
        interconnection_diagram(ws.model(), named(&ws, name))
    }

    #[test]
    fn a_default_is_written_as_one_and_not_as_a_binding() {
        let diagram = whole(
            "part def A {\n\tattribute x default = 3;\n\tattribute y = 4;\n\
             \tattribute z := 5;\n\tattribute w default := 6;\n}\n",
        );
        assert_eq!(
            drawn_lines(&diagram, "A"),
            ["x default = 3", "y = 4", "z := 5", "w default := 6"]
        );
    }

    #[test]
    fn a_string_is_written_back_the_way_sysml_quotes_it() {
        let diagram = whole("part def A {\n\tattribute s = \"s<&>\\\"q\\\"\";\n}\n");
        assert_eq!(drawn_lines(&diagram, "A"), ["s = \"s<&>\\\"q\\\"\""]);
        // and every escape KerML spells is spelled again
        assert_eq!(quoted("\\\n\t\r\u{8}\u{c}x"), "\"\\\\\\n\\t\\r\\b\\fx\"");
    }

    #[test]
    fn what_a_multiplicity_says_after_it_is_written_too() {
        let source = "part def B;\npart def A {\n\tpart q : B[1..*] ordered nonunique;\n\tpart r : B ordered;\n}\n";
        let ws = resolved(source);
        let diagram = definition_diagram(ws.model(), &[named(&ws, "A")]);
        assert_eq!(
            drawn_lines(&diagram, "A"),
            ["q : B[1..*] ordered nonunique", "r : B ordered"]
        );
        // and as nodes beside the definition that types them
        let names: Vec<String> = whole(source).nodes.into_iter().map(|n| n.name).collect();
        assert_eq!(names, ["B", "A", "q[1..*] ordered nonunique", "r ordered"]);
    }

    #[test]
    fn a_definition_keyword_carries_individual_and_variation() {
        let diagram = whole(
            "part def A;\nindividual part def Ind :> A;\n\
             variation part def V { variant part v1 : A; }\nenum def E { red; }\n",
        );
        let keywords: Vec<(&str, &str)> = diagram
            .nodes
            .iter()
            .map(|node| (node.name.as_str(), node.keyword.as_str()))
            .collect();
        assert_eq!(
            keywords,
            [
                ("A", "part def"),
                ("Ind", "individual part def"),
                ("V", "variation part def"),
                // an enumeration is a variation by definition, and is
                // never written as one
                ("E", "enum def"),
            ]
        );
    }

    #[test]
    fn a_parallel_state_says_it_is_one() {
        let diagram = internal(
            "state def M {\n\tstate busy parallel { state s1; state s2; }\n\tstate idle;\n}\n",
            "M",
        );
        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["busy \u{ab}parallel\u{bb}", "idle"]);
        let diagram = whole("state def M parallel { state a; state b; }\n");
        assert_eq!(diagram.nodes[0].name, "M \u{ab}parallel\u{bb}");
    }

    #[test]
    fn a_supertype_named_twice_is_one_arrow() {
        let diagram = whole("part def A;\npart def F :> A, A;\n");
        assert_eq!(edges_of_kind(&diagram, Relation::Specialization), [(1, 0)]);
    }

    fn edges_of_kind(diagram: &Diagram, relation: Relation) -> Vec<(usize, usize)> {
        diagram
            .edges
            .iter()
            .filter(|edge| edge.relation == relation)
            .map(|edge| (edge.from, edge.to))
            .collect()
    }

    #[test]
    fn a_feature_of_several_types_names_and_joins_each() {
        let diagram = whole("part def A { part p : B, C; }\npart def B;\npart def C;\n");
        // the part is a node, defined by each of the two
        assert_eq!(diagram.nodes[3].name, "p");
        assert_eq!(edges_of_kind(&diagram, Relation::Composition), [(0, 3)]);
        assert_eq!(
            edges_of_kind(&diagram, Relation::Definition),
            [(3, 1), (3, 2)]
        );
    }

    #[test]
    fn a_definition_named_only_by_its_short_name_is_drawn() {
        let diagram = whole("part def <S>;\npart def A { part s : S; }\n");
        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        // `DefinitionDeclaration` is an `Identification`, and one that
        // declares only a short name is written as it was: `<S>`
        assert_eq!(names, ["<S>", "A", "s"]);
        assert_eq!(edges_of_kind(&diagram, Relation::Definition), [(2, 0)]);
    }

    #[test]
    fn a_port_definition_brings_no_conjugate_box_of_its_own() {
        let diagram = whole("port def PD;\npart def H { port p : ~PD; }\n");
        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["PD", "H", "p"]);
        // a port typed by the conjugate is joined to what it conjugates
        assert_eq!(edges_of_kind(&diagram, Relation::Reference), [(1, 2)]);
        assert_eq!(edges_of_kind(&diagram, Relation::Definition), [(2, 0)]);
    }

    #[test]
    fn a_definition_inside_another_is_joined_to_its_owner() {
        let diagram = whole("part def A { part def Inner; }\npart def B;\n");
        assert_eq!(edges_of_kind(&diagram, Relation::Membership), [(0, 1)]);
        assert_eq!(Relation::Membership.name(), "membership");
    }

    #[test]
    fn a_named_succession_writes_its_name_on_the_line() {
        let diagram = internal(
            "action def P {\n\taction a1;\n\taction a2;\n\tsuccession s first a1 then a2;\n}\n",
            "P",
        );
        let labels: Vec<Option<&str>> = diagram
            .edges
            .iter()
            .map(|edge| edge.label.as_deref())
            .collect();
        assert_eq!(labels, [Some("s")]);
    }

    #[test]
    fn an_n_ary_dependency_names_the_ends_that_are_off_the_canvas() {
        let ws = resolved(
            "package P {\n\tpart def A;\n\tpart def B;\n\
             \tdependency d1 from A, B to Q::X;\n\tdependency from Q::X to A, B;\n}\n\
             package Q { part def X; }\n",
        );
        let diagram = definition_diagram(ws.model(), &[named(&ws, "P")]);
        let dots: Vec<&str> = diagram
            .nodes
            .iter()
            .filter(|node| node.shape == Shape::ConnectionDot)
            .map(|node| node.name.as_str())
            .collect();
        assert_eq!(dots, ["d1 to X", "from X"]);
    }

    #[test]
    fn a_comment_about_a_line_of_a_box_is_joined_to_that_line() {
        let diagram = whole(
            "package N { part def A { comment about B::u /* about u */ comment /* of A */ }\n\
             part def B { attribute u; } }\n",
        );
        // `annotation-link` may end on an
        // `element-inside-textual-compartment`: the note about `u` is
        // joined to the line of `B` that lists it, and not to `A`
        let about: Vec<(&str, &str, Option<&str>)> = diagram
            .edges
            .iter()
            .filter(|edge| edge.relation == Relation::Annotation)
            .map(|edge| {
                (
                    diagram.nodes[edge.from].name.as_str(),
                    diagram.nodes[edge.to].name.as_str(),
                    edge.ends.1.as_deref(),
                )
            })
            .collect();
        assert_eq!(about, [("about u", "B", Some("u")), ("of A", "A", None)]);
    }

    /// A model written as usages draws as them: the usages a package
    /// holds, the nested one that declares variants of its own, and the
    /// lines that say which is part of, one of and defined by which.
    #[test]
    fn a_usage_beside_the_definitions_is_a_box_of_the_view() {
        let diagram = whole(
            "package T {\n\tpart def PlugHead { attribute pins; }\n\
             \tabstract part charger {\n\
             \t\tvariation part plug : PlugHead { variant part typeA; variant part typeG; }\n\t}\n\
             \tpart ukCharger :> charger { part redefines plug = plug::typeG; }\n}\n",
        );
        let boxes: Vec<(&str, &str, bool)> = diagram
            .nodes
            .iter()
            .map(|node| (node.keyword.as_str(), node.name.as_str(), node.rounded))
            .collect();
        assert_eq!(
            boxes,
            [
                ("part def", "PlugHead", false),
                ("abstract part", "charger", true),
                ("variation part", "plug", true),
                ("part", "ukCharger", true),
            ]
        );
        let lines: Vec<(&str, &str, Relation)> = diagram
            .edges
            .iter()
            .map(|edge| {
                (
                    diagram.nodes[edge.from].name.as_str(),
                    diagram.nodes[edge.to].name.as_str(),
                    edge.relation,
                )
            })
            .collect();
        assert_eq!(
            lines,
            [
                ("charger", "plug", Relation::Composition),
                ("plug", "PlugHead", Relation::Definition),
                ("ukCharger", "charger", Relation::Subsetting),
            ]
        );
        let held = |name: &str| -> Vec<String> {
            let node = diagram.nodes.iter().find(|node| node.name == name).unwrap();
            node.compartments
                .iter()
                .flat_map(|held| {
                    held.lines
                        .iter()
                        .map(|line| format!("{}: {}", held.label, line.label()))
                })
                .collect()
        };
        // the nested usage with a box of its own is not listed again, and
        // the one that only says what it is stays a line
        assert_eq!(held("charger"), Vec::<String>::new());
        assert_eq!(held("plug"), ["variants: typeA", "variants: typeG"]);
        assert_eq!(held("ukCharger"), ["parts: :>> plug = plug::typeG"]);
    }

    /// What defines a usage is said on its box where no line can say it,
    /// and a usage a definition owns is a node where it declares something
    /// of its own.
    #[test]
    fn a_usage_names_its_type_only_where_no_line_reaches_it() {
        let ws = resolved(
            "package Lib { part def Wheel; }\n\
             package P { part w : Lib::Wheel[4]; part def Car { part eng { part cyl; } } }\n",
        );
        let diagram = definition_diagram(ws.model(), &[named(&ws, "P")]);
        let names: Vec<&str> = diagram
            .nodes
            .iter()
            .map(|node| node.name.as_str())
            .collect();
        assert_eq!(names, ["Car", "w : Wheel[4]", "eng"]);
        assert_eq!(drawn_lines(&diagram, "eng"), ["cyl"]);
        assert_eq!(edges_of_kind(&diagram, Relation::Composition), [(0, 2)]);
        assert_eq!(diagram.edges.len(), 1, "{:?}", diagram.edges);
    }

    /// `timeslice-or-snapshot-node`: a portion that says something of its
    /// own is a box joined to what it is a portion of, the ones written
    /// `then` follow the one before, and an individual part inside one is
    /// one of its parts.
    #[test]
    fn a_portion_that_declares_something_is_a_box_after_the_one_before_it() {
        let ws = resolved(
            "part def B;\npart def F { attribute n; part b : B; }\n\
             individual part f : F {\n\
             \tsnapshot start { attribute :>> n = 0; }\n\
             \tthen timeslice shift { individual part :>> b : B; }\n\
             \tsnapshot bare;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let boxes: Vec<(&str, &str)> = diagram
            .nodes
            .iter()
            .filter(|node| node.rounded)
            .map(|node| (node.keyword.as_str(), node.name.as_str()))
            .collect();
        assert_eq!(
            boxes,
            [
                ("part", "b"),
                ("individual part", "f"),
                ("snapshot", "start"),
                ("timeslice", "shift"),
                // the battery of the shift, a node because `B` is drawn
                ("individual part", "b"),
            ]
        );
        // the type a redefinition inherits is not written after it
        assert_eq!(drawn_lines(&diagram, "start"), [":>> n = 0"]);
        assert!(drawn_lines(&diagram, "shift").is_empty());
        // what declares nothing stays a line of its owner
        assert_eq!(drawn_lines(&diagram, "f"), ["bare"]);
        let at = |name: &str| diagram.nodes.iter().position(|n| n.name == name).unwrap();
        let joined = |relation: Relation| -> Vec<(usize, usize)> {
            diagram
                .edges
                .iter()
                .filter(|edge| edge.relation == relation)
                .map(|edge| (edge.from, edge.to))
                .collect()
        };
        assert_eq!(
            joined(Relation::Portion),
            [(at("f"), at("start")), (at("f"), at("shift"))]
        );
        assert_eq!(joined(Relation::Succession), [(at("start"), at("shift"))]);
    }

    #[test]
    fn a_nested_part_is_drawn_as_its_nearest_redefinition_says() {
        let source = "part def X;\npart def Y :> X;\n\
             part def Base { part x : X; part k : X; }\n\
             part def Sub :> Base { part :>> x : Y; part k2 :>> k : Y; }\n\
             part def Top { part s : Sub; }\n";
        let diagram = internal(source, "Top");
        let nested: Vec<&str> = diagram.nodes[0]
            .children
            .iter()
            .map(|child| child.name.as_str())
            .collect();
        // (each marked `^`: `s` holds them because `Sub` declares them)
        assert_eq!(nested, ["^x : Y", "^k2 : Y"]);
        // and the view of the definition itself agrees: `k` is `k2`
        let diagram = internal(source, "Sub");
        let names: Vec<&str> = diagram.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["x : Y", "k2 : Y"]);
    }

    #[test]
    fn a_subsetting_between_inherited_parts_is_drawn_in_the_subtype_too() {
        // the subtype draws Car's `eng` and `big` as boxes of its own, and
        // reading the relationships from what SportsCar owns alone left
        // the two side by side as if unrelated
        let source = "part def Car { part eng; part big :> eng; part other; }\n\
             part def SportsCar :> Car { part more; }\n\
             part def Tuned :> Car { part big2 :>> big; }\n";
        for name in ["Car", "SportsCar", "Tuned"] {
            let diagram = internal(source, name);
            let drawn: Vec<(&str, &str)> = diagram
                .edges
                .iter()
                .filter(|edge| edge.relation == Relation::Subsetting)
                .map(|edge| {
                    (
                        diagram.nodes[edge.from].name.as_str(),
                        diagram.nodes[edge.to].name.as_str(),
                    )
                })
                .collect();
            // a redeclaration of `big` is the box that subsets `eng` now,
            // and says so once
            // (and what a subtype has from `Car` is marked inherited)
            let expected = match name {
                "Car" => ("big", "eng"),
                "SportsCar" => ("^big", "^eng"),
                _ => ("big2", "^eng"),
            };
            assert_eq!(drawn, [expected], "{name}");
        }
    }

    #[test]
    fn a_connection_a_nested_part_inherits_reaches_the_parts_redeclared() {
        // Base's connections are written in terms of Base's `a` and `c`,
        // and the boxes drawn for `s : Sub` are Sub's redeclarations of
        // them: without that, the connections are dropped for want of an end
        let diagram = internal(
            "part def Base { part a; part b; part c; connect a to b; connect b to c; }\n\
             part def Sub :> Base { part redefines a; part c2 :>> c; }\n\
             part def Top { part s : Sub; part t : Base; }\n",
            "Top",
        );
        for node in &diagram.nodes {
            let mut joined: Vec<(&str, &str)> = node
                .links
                .iter()
                .map(|link| {
                    (
                        node.children[link.from].name.as_str(),
                        node.children[link.to].name.as_str(),
                    )
                })
                .collect();
            joined.sort();
            let expected = match node.name.as_str() {
                "s : Sub" => [("^a", "^b"), ("^b", "^c2")],
                _ => [("^a", "^b"), ("^b", "^c")],
            };
            assert_eq!(joined, expected, "{}", node.name);
        }
    }

    #[test]
    fn a_feature_redefined_under_another_name_is_listed_once() {
        let diagram = internal(
            "attribute def V;\npart def Base { attribute a : V; }\n\
             part def Sub :> Base { attribute a2 :>> a; }\n\
             part def Top { part s : Sub; }\n",
            "Top",
        );
        // and it says what it redefines rather than the type `a` gave it,
        // which its own declaration never wrote
        assert_eq!(drawn_lines(&diagram, "s : Sub"), ["^a2 redefines a"]);
    }

    #[test]
    fn a_trigger_says_what_it_waits_for_and_where() {
        let diagram = internal(
            "attribute def Go;\npart def Ctl;\n\
             state def M {\n\tin ctl : Ctl;\n\tattribute n;\n\
             \tentry; then idle;\n\tstate idle;\n\tstate busy;\n\
             \ttransition t2 first busy accept after 5 then idle;\n\
             \ttransition t3 first busy accept when n == 3 then idle;\n\
             \ttransition t4 first idle accept g : Go via ctl then busy;\n\
             \ttransition t5 first idle accept then busy;\n}\n",
            "M",
        );
        let labels: Vec<&str> = diagram
            .edges
            .iter()
            .filter_map(|edge| edge.label.as_deref())
            .collect();
        assert_eq!(
            labels,
            // and the one that waits for nothing in particular says nothing
            ["after 5", "when n == 3", "g : Go via ctl"]
        );
    }
}

/// What the graphical notation prescribes, production by production:
/// each test names the production or the table row it holds the drawing
/// to.
#[cfg(test)]
mod notation_tests {
    use super::*;
    use crate::tests::resolved;

    fn whole(source: &str) -> Diagram {
        let ws = resolved(source);
        definition_diagram(ws.model(), &[ws.root()])
    }

    fn internal(source: &str, name: &str) -> Diagram {
        let ws = resolved(source);
        let owner = ws
            .named_elements()
            .find(|(_, declared)| *declared == name)
            .map(|(id, _)| id)
            .unwrap();
        interconnection_diagram(ws.model(), owner)
    }

    /// Every line of the drawing as `(from, to, relation, label)`.
    /// One definition drawn with nothing beside it, so that what it owns
    /// is listed in its compartments.
    fn alone(source: &str, name: &str) -> Diagram {
        let ws = resolved(source);
        let only = ws
            .named_elements()
            .find(|(_, declared)| *declared == name)
            .map(|(id, _)| id)
            .unwrap();
        definition_diagram(ws.model(), &[only])
    }

    fn joined(diagram: &Diagram) -> Vec<(&str, &str, Relation, Option<&str>)> {
        diagram
            .edges
            .iter()
            .map(|edge| {
                (
                    diagram.nodes[edge.from].name.as_str(),
                    diagram.nodes[edge.to].name.as_str(),
                    edge.relation,
                    edge.label.as_deref(),
                )
            })
            .collect()
    }

    fn the_box<'a>(diagram: &'a Diagram, name: &str) -> &'a Node {
        diagram
            .nodes
            .iter()
            .find(|node| node.name == name)
            .unwrap_or_else(|| panic!("no box `{name}` in {:?}", names(diagram)))
    }

    fn names(diagram: &Diagram) -> Vec<&str> {
        diagram.nodes.iter().map(|n| n.name.as_str()).collect()
    }

    /// The lines of one box as `(compartment, line)`.
    fn held(node: &Node) -> Vec<(&'static str, String)> {
        node.compartments
            .iter()
            .flat_map(|compartment| {
                compartment
                    .lines
                    .iter()
                    .map(move |line| (compartment.label, line.label()))
            })
            .collect()
    }

    #[test]
    fn a_satisfaction_is_a_line_of_the_general_view_too() {
        // `general-relationship =| satisfy-edge`, from `&satisfier` to
        // `&requirement`. A satisfaction written inside a part names no
        // satisfier and means the part (Table 21, satisfy requirement
        // shorthand notation).
        let diagram = whole(
            "package M {\n\
             \trequirement requirement1;\n\
             \tpart part1 { satisfy requirement1; }\n\
             \tpart part2;\n\
             \tsatisfy requirement1 by part2;\n\
             }\n",
        );
        let satisfy = Some("\u{ab}satisfy\u{bb}");
        assert_eq!(
            joined(&diagram),
            [
                ("part1", "requirement1", Relation::Satisfy, satisfy),
                ("part2", "requirement1", Relation::Satisfy, satisfy),
            ]
        );
        // and the part lists what it satisfies, which names no feature of
        // its own to be listed by
        assert_eq!(
            held(the_box(&diagram, "part1")),
            [("satisfy requirements", "requirement1".to_string())]
        );
    }

    #[test]
    fn what_satisfies_a_requirement_off_the_canvas_is_said_in_words() {
        // `satisfies-compartment`, in the general view as in the
        // interconnection view
        let diagram = whole(
            "package M {\n\
             \trequirement r;\n\
             \tpart def W { part p3; satisfy r by p3; }\n\
             }\n",
        );
        assert_eq!(
            held(the_box(&diagram, "r")),
            [("satisfies", "p3".to_string())]
        );
    }

    #[test]
    fn a_verification_is_joined_to_what_it_verifies() {
        // `verify-relationship = &verification-case «verify» &requirement`,
        // and `verifies-compartment` where the requirement has no box
        let diagram = whole(
            "package V {\n\
             \trequirement requirement1;\n\
             \trequirement def R { requirement inner; }\n\
             \tverification vc1 { objective { verify requirement1; } }\n\
             \tverification def VC { objective obj { verify requirement1; verify R::inner; } }\n\
             }\n",
        );
        let verify = Some("\u{ab}verify\u{bb}");
        assert_eq!(
            joined(&diagram)
                .into_iter()
                .filter(|line| line.2 == Relation::Verify)
                .collect::<Vec<_>>(),
            [
                ("vc1", "requirement1", Relation::Verify, verify),
                ("VC", "requirement1", Relation::Verify, verify),
            ]
        );
        assert_eq!(
            held(the_box(&diagram, "VC")),
            [
                ("objective", "obj".to_string()),
                ("verifies", "verify inner".to_string()),
            ]
        );
    }

    #[test]
    fn a_keyworded_line_reaches_the_usage_it_names() {
        // `perform-edge = &performer-node ... &action`, `exhibit-edge ...
        // &state`, `assert-edge ... &constraint`, and so on down the
        // list: each ends on a usage node, and where the usage named is
        // on the canvas that is where the line goes
        let diagram = whole(
            "package M {\n\
             \tstate state1;\n\
             \tpart part1 { exhibit state1; }\n\
             \taction action1;\n\
             \tpart part2 { perform action1; }\n\
             \tconstraint constraint1;\n\
             \tpart part3 { assert constraint1; }\n\
             \tuse case useCase2;\n\
             \tuse case useCase1 { include useCase2; }\n\
             \trequirement requirement1;\n\
             \tconcern concern1;\n\
             \trequirement requirement2 { frame concern1; require requirement1; assume constraint1; }\n\
             \toccurrence occurrence1;\n\
             \tpart part4 { event occurrence1; }\n\
             }\n",
        );
        let word = |word: &'static str| Some(word);
        assert_eq!(
            joined(&diagram),
            [
                (
                    "part1",
                    "state1",
                    Relation::Exhibit,
                    word("\u{ab}exhibit\u{bb}")
                ),
                (
                    "part2",
                    "action1",
                    Relation::Perform,
                    word("\u{ab}perform\u{bb}")
                ),
                (
                    "part3",
                    "constraint1",
                    Relation::Assert,
                    word("\u{ab}assert\u{bb}")
                ),
                (
                    "useCase1",
                    "useCase2",
                    Relation::Include,
                    word("\u{ab}include\u{bb}")
                ),
                (
                    "requirement2",
                    "concern1",
                    Relation::Frame,
                    word("\u{ab}frame\u{bb}")
                ),
                (
                    "requirement2",
                    "requirement1",
                    Relation::Require,
                    word("\u{ab}require\u{bb}")
                ),
                (
                    "requirement2",
                    "constraint1",
                    Relation::Assume,
                    word("\u{ab}assume\u{bb}")
                ),
                (
                    "part4",
                    "occurrence1",
                    Relation::Event,
                    word("\u{ab}event\u{bb}")
                ),
            ]
        );
    }

    #[test]
    fn a_keyworded_line_reaches_the_usage_it_declares() {
        // `perform action charge { ... }` declares the action it
        // performs, and where that has a box the line is `perform-edge`
        // and not a feature membership beside it
        let diagram = whole(
            "package M {\n\
             \tpart charger { perform action charge { in attribute level; } }\n\
             }\n",
        );
        assert_eq!(
            joined(&diagram),
            [(
                "charger",
                "charge",
                Relation::Perform,
                Some("\u{ab}perform\u{bb}")
            )]
        );
    }

    #[test]
    fn an_assertion_that_is_denied_keeps_its_not() {
        // `assert-constraints-compartment-element` begins `( 'not' )?`,
        // and `assert-edge` has no figure for a constraint that is
        // asserted not to hold
        let diagram = whole(
            "package R {\n\
             \tconstraint neg1;\n\
             \tconstraint pos1;\n\
             \tpart vehicle1 { assert not neg1; assert pos1; }\n\
             }\n",
        );
        assert_eq!(
            held(the_box(&diagram, "vehicle1")),
            [
                ("assert constraints", "not neg1".to_string()),
                ("assert constraints", "pos1".to_string()),
            ]
        );
        assert_eq!(
            joined(&diagram),
            [(
                "vehicle1",
                "pos1",
                Relation::Assert,
                Some("\u{ab}assert\u{bb}")
            )]
        );
    }

    #[test]
    fn a_branch_of_a_flow_is_a_succession_that_says_when() {
        // `aflow-succession` carries the `guard-expression`, and
        // `else-branch` the word: an action flow has no `transition`
        let diagram = internal(
            "action def Main {\n\
             \tattribute n : ScalarValues::Integer;\n\
             \taction a1; action c1; action c3; action r1;\n\
             \tfirst a1 then d1;\n\
             \tdecide d1;\n\
             \t\tif n > 0 then c1;\n\
             \t\telse c3;\n\
             \tfirst c1 if n > 2 then r1;\n\
             }\n",
            "Main",
        );
        assert_eq!(
            joined(&diagram),
            [
                ("a1", "d1", Relation::Succession, None),
                ("d1", "c1", Relation::Succession, Some("[n > 0]")),
                ("d1", "c3", Relation::Succession, Some("else")),
                ("c1", "r1", Relation::Succession, Some("[n > 2]")),
            ]
        );
    }

    #[test]
    fn the_otherwise_of_a_decision_between_states_says_else_too() {
        // `transition` is the edge of a state transition view, plain as
        // `transition-2` draws it out of a decision
        let diagram = internal(
            "state def Dec {\n\
             \tattribute v : ScalarValues::Integer;\n\
             \tstate a; state b; state c;\n\
             \tfirst a then d;\n\
             \tdecide d;\n\
             \t\tif v > 1 then b;\n\
             \t\telse c;\n\
             }\n",
            "Dec",
        );
        assert_eq!(
            joined(&diagram),
            [
                ("a", "d", Relation::StateSuccession, None),
                ("d", "b", Relation::Transition, Some("[v > 1]")),
                ("d", "c", Relation::Transition, Some("else")),
            ]
        );
    }

    #[test]
    fn an_entry_with_two_ways_out_is_one_start() {
        // `state-transition-node`: one entry action is one node, however
        // many transitions leave it
        let diagram = internal(
            "state def D {\n\
             \tattribute x : ScalarValues::Integer;\n\
             \tentry;\n\
             \tif x > 0 then a;\n\
             \tif x <= 0 then b;\n\
             \tstate a; state b;\n\
             }\n",
            "D",
        );
        let starts: Vec<usize> = (0..diagram.nodes.len())
            .filter(|&at| diagram.nodes[at].shape == Shape::Initial)
            .collect();
        assert_eq!(starts.len(), 1, "{:?}", names(&diagram));
        assert_eq!(
            joined(&diagram),
            [
                ("", "a", Relation::Transition, Some("[x > 0]")),
                ("", "b", Relation::Transition, Some("[x <= 0]")),
            ]
        );
    }

    #[test]
    fn a_state_action_line_says_which_of_the_three_and_what() {
        // `state-actions-compartment-element = EntryActionMember |
        // DoActionMember | ExitActionMember` (Table 17: `entry action1 /
        // do action2 / exit action3`) -- named or written in place
        let source = "package T {\n\
             \titem def S; action monitor; action def PowerUp;\n\
             \tstate off {\n\
             \t\tattribute code : ScalarValues::Integer;\n\
             \t\tport cp;\n\
             \t\tentry assign code := 1;\n\
             \t\tdo send S() via cp;\n\
             \t\texit monitor;\n\
             \t}\n\
             \tstate on { entry; do action running : PowerUp; exit action bye; }\n\
             \tstate idle { entry action init; do monitor; exit action bye; }\n\
             }\n";
        let diagram = whole(source);
        let actions = |name: &str| -> Vec<String> {
            held(the_box(&diagram, name))
                .into_iter()
                .filter(|(compartment, _)| *compartment == "state actions")
                .map(|(_, line)| line)
                .collect()
        };
        assert_eq!(
            actions("off"),
            [
                "entry assign code := 1",
                "do send S() via cp",
                "exit monitor"
            ]
        );
        // an `entry;` on its own is the dot the machine starts from
        assert_eq!(actions("on"), ["do running : PowerUp", "exit bye"]);
        // and drawn as a node it is `«exit action»`, whatever kind of
        // action was written: `exit-action-name-comp = '«' 'exit'
        // OccurrenceUsagePrefix 'action' '»'`
        let inside = internal(source, "idle");
        let keywords: Vec<&str> = inside.nodes.iter().map(|n| n.keyword.as_str()).collect();
        assert_eq!(keywords, ["entry action", "do action", "exit action"]);
    }

    #[test]
    fn a_usage_referred_to_says_ref_and_has_a_broken_outline() {
        // `part-ref`, `action-ref`, `state-ref`: the figure of the usage
        // with a dashed border, `«ref part»` in Table 11, and `ref part9
        // : PartDef9` in the compartments of Tables 5 to 10
        let source = "package P {\n\
             \tpart def Eng;\n\
             \tpart def Base { part eng : Eng; ref part rp : Eng; attribute a; port p; }\n\
             \tpart w { ref part inner : Eng { attribute z; } part own { attribute y; } }\n\
             \tstate def M { state s; ref state r; }\n\
             \taction def A { action s; ref action r; }\n\
             }\n";
        let diagram = whole(source);
        // an attribute and a port are referential without anybody saying so
        assert_eq!(
            held(the_box(&alone(source, "Base"), "Base")),
            [
                ("parts", "eng : Eng".to_string()),
                ("parts", "ref rp : Eng".to_string()),
                ("attributes", "a".to_string()),
                ("ports", "p".to_string()),
            ]
        );
        let said = |diagram: &Diagram, name: &str| {
            let node = the_box(diagram, name);
            (node.keyword.clone(), node.dashed)
        };
        // and as nodes beside `Eng`, the one referred to is `part-ref`
        assert_eq!(said(&diagram, "rp"), ("ref part".to_string(), true));
        assert_eq!(said(&diagram, "eng"), ("part".to_string(), false));
        assert_eq!(said(&diagram, "inner"), ("ref part".to_string(), true));
        assert_eq!(said(&diagram, "own"), ("part".to_string(), false));
        // a part of a package is a part of nothing, and is not written
        // `ref` for that
        assert_eq!(said(&diagram, "w"), ("part".to_string(), false));
        for owner in ["M", "A"] {
            let inside = internal(source, owner);
            assert!(!the_box(&inside, "s").dashed);
            assert!(the_box(&inside, "r").dashed, "{owner}");
            assert!(the_box(&inside, "r").keyword.starts_with("ref "));
        }
    }

    #[test]
    fn a_subject_an_actor_and_a_stakeholder_are_written_without_a_direction() {
        // `subject-compartment-element = MemberPrefix usage-cp`, and the
        // actors and stakeholders the same (Table 21: `subject / s1`)
        let diagram = whole(
            "part def Vehicle; part def Driver;\n\
             use case def Drive { subject v : Vehicle; actor driver : Driver; }\n\
             concern def Safety { stakeholder auth : Driver; }\n",
        );
        assert_eq!(
            held(the_box(&diagram, "Drive")),
            [
                ("subject", "v : Vehicle".to_string()),
                ("actors", "driver : Driver".to_string()),
            ]
        );
        assert_eq!(
            held(the_box(&diagram, "Safety")),
            [("stakeholders", "auth : Driver".to_string())]
        );
    }

    #[test]
    fn an_action_usage_calls_its_directed_features_parameters_too() {
        // `parameters-compartment` belongs to `action` as it does to
        // `action-def`
        let diagram = internal(
            "action def Sub { in x; out y; }\n\
             action def Main { action a1 : Sub { in x; out y; } }\n",
            "Main",
        );
        let labels: Vec<&str> = the_box(&diagram, "a1 : Sub")
            .compartments
            .iter()
            .map(|compartment| compartment.label)
            .collect();
        assert_eq!(labels, ["parameters"]);
    }

    #[test]
    fn a_metadata_annotation_is_not_a_feature_membership() {
        // `@Safety;` is owned through an owning membership: its drawing
        // is the `metadata-feature-annotation-node` on its
        // `annotation-link`, and no `noncomposite-feature-membership`
        let diagram = whole("metadata def Safety;\npart def Brake { @Safety; }\n");
        assert_eq!(
            joined(&diagram),
            [("Safety", "Brake", Relation::Annotation, None)]
        );
    }

    #[test]
    fn a_compartment_line_keeps_what_its_declaration_said() {
        // `usage-cp = usageDeclaration ValuePart?` under `el-prefix?
        // UsagePrefix`: Tables 5 to 10 write `part3R : PartDef3R redefines
        // part3`, `part6S : PartDef6S [m] subsets part6` and the prefixes
        let source = "package T {\n\
             \tpart def Eng; part def V8 :> Eng; attribute def Real;\n\
             \tpart def Base {\n\
             \t\tpart eng : Eng[1];\n\
             \t\tpart <e2> eng2 : Eng;\n\
             \t\tpart 'spare eng' : Eng;\n\
             \t\tderived attribute d1 : Real;\n\
             \t\tconstant attribute c1 : Real = 1.0;\n\
             \t}\n\
             \tpart def Sub :> Base {\n\
             \t\tpart big : V8 :> eng;\n\
             \t\tpart eng3 : V8 redefines eng2;\n\
             \t\tpart multi : V8[2] subsets eng, 'spare eng';\n\
             \t\tattribute a9 :>> d1;\n\
             \t\tattribute :>> c1 = 2.0;\n\
             \t}\n\
             }\n";
        assert_eq!(
            held(the_box(&alone(source, "Base"), "Base")),
            [
                ("parts", "eng : Eng[1]".to_string()),
                ("parts", "<e2> eng2 : Eng".to_string()),
                ("parts", "'spare eng' : Eng".to_string()),
                ("attributes", "derived d1 : Real".to_string()),
                ("attributes", "constant c1 : Real = 1.0".to_string()),
            ]
        );
        // and no typing the declaration did not write: `a9` is typed by
        // what it redefines, and says that rather than `: Real`
        assert_eq!(
            held(the_box(&alone(source, "Sub"), "Sub")),
            [
                ("parts", "big : V8 subsets eng".to_string()),
                ("parts", "eng3 : V8 redefines eng2".to_string()),
                (
                    "parts",
                    "multi : V8[2] subsets eng, 'spare eng'".to_string()
                ),
                ("attributes", "a9 redefines d1".to_string()),
                ("attributes", ":>> c1 = 2.0".to_string()),
                // drawn alone, so what it specializes is said in words
                ("relationships", "specializes Base".to_string()),
            ]
        );
    }

    #[test]
    fn what_a_usage_references_is_a_line_or_part_of_its_name() {
        // `reference-subsetting` between two usage nodes; and where what
        // is referenced has no box, the `UsageDeclaration` of the name
        // compartment is the only place left to say it
        let source = "package Q {\n\
             \tpart def B;\n\
             \tpart b1 : B;\n\
             \tpart b2 references b1;\n\
             \tpart def X { part q references b1; }\n\
             }\n";
        let diagram = whole(source);
        assert_eq!(
            joined(&diagram)
                .into_iter()
                .filter(|line| line.2 == Relation::ReferenceSubsetting)
                .collect::<Vec<_>>(),
            [("b2", "b1", Relation::ReferenceSubsetting, None)]
        );
        // -- and not `q : B`, a typing `q` never declared
        assert_eq!(names(&internal(source, "X")), ["q references b1"]);
    }

    #[test]
    fn a_name_compartment_is_the_identification_and_the_aliases() {
        // `definition-name-with-alias = DefinitionDeclaration ('«alias»'
        // QualifiedName (',' QualifiedName)*)?` -- Table 4 writes `«part
        // def» <PD2> PartDef2` and `«alias» P::PartDefAlias1`, and Table 7
        // keeps the quotes of a name that needs them
        let diagram = whole(
            "package P {\n\
             \tpart def Car;\n\
             \tpart def <QD2> 'Q D2';\n\
             \tpart <sn> named : Car;\n\
             \tpart 'quoted name' : 'Q D2';\n\
             \talias Auto for Car;\n\
             \talias 'Motor Car' for Car;\n\
             }\n",
        );
        assert_eq!(
            names(&diagram),
            [
                "Car \u{ab}alias\u{bb} P::Auto, P::'Motor Car'",
                "<QD2> 'Q D2'",
                "<sn> named",
                "'quoted name'"
            ]
        );
    }

    #[test]
    fn a_comment_says_its_locale_and_a_package_its_doc() {
        // `comment-with-keyword = '«comment»' Identification ('locale'
        // STRING_VALUE)? text-block`, and `documentation-node` for what a
        // package -- a frame with no compartments -- documents of itself
        let diagram = whole(
            "package W {\n\
             \tdoc /* All of it. */\n\
             \tpart def A { comment locale \"fr_BE\" /* une pipe */ }\n\
             }\n",
        );
        let notes: Vec<(&str, &str, Vec<String>)> = diagram
            .nodes
            .iter()
            .filter(|node| node.shape == Shape::Note)
            .map(|node| {
                (
                    node.keyword.as_str(),
                    node.name.as_str(),
                    lines(node).map(Feature::label).collect(),
                )
            })
            .collect();
        assert_eq!(
            notes,
            [
                ("comment", "locale \"fr_BE\"", vec!["une pipe".to_string()]),
                ("doc", "All of it.", Vec::new()),
            ]
        );
        // the doc is inside the package's frame, joined to nothing
        assert_eq!(diagram.groups[0].nodes, [0, 1, 2]);
        assert_eq!(diagram.edges.len(), 1);
    }

    #[test]
    fn an_extension_keyword_is_written_in_the_name_compartment() {
        // `'«' DefinitionPrefix 'part' 'def' '»'` with `DefinitionPrefix =
        // BasicDefinitionPrefix? DefinitionExtensionKeyword*` -- and only
        // for metadata that is semantic, as the note under
        // `extended-def-name-compartment` has it
        // (`SemanticMetadata` is the library's, so this is read with it)
        let mut ws = sysml_semantics::Workspace::new();
        ws.load_dir(&sysml_corpus::library()).unwrap();
        ws.add_file(
            "test.sysml",
            "metadata def Sem :> Metaobjects::SemanticMetadata;\n\
             metadata def Plain;\n\
             #Sem abstract part def Tagged;\n\
             #Plain part def Marked;\n\
             #Sem part tg;\n",
        );
        ws.resolve_all();
        let root = ws
            .named_elements()
            .find(|(_, declared)| *declared == "Tagged")
            .and_then(|(id, _)| ws.model().owner(id))
            .expect("declared at the top of the file");
        let diagram = definition_diagram(ws.model(), &[root]);
        let keyword = |name: &str| the_box(&diagram, name).keyword.as_str();
        assert_eq!(keyword("Tagged"), "abstract #Sem part def");
        assert_eq!(keyword("Marked"), "part def");
        assert_eq!(keyword("tg"), "#Sem part");
    }

    #[test]
    fn a_connection_that_declares_something_says_so_on_its_line() {
        // `connection-label = UsageDeclaration`, which Table 11 writes
        // `«connection» connection1 : ConnectionDef1`
        let diagram = internal(
            "part def A;\n\
             connection def Pipe { end part src : A; end part dst : A; }\n\
             part def Sys {\n\
             \tpart a1 : A; part a2 : A; part a3 : A;\n\
             \tconnection pipe1 : Pipe connect a1 to a2;\n\
             \tconnection : Pipe connect a2 to a3;\n\
             \tconnect a1 to a3;\n\
             }\n",
            "Sys",
        );
        let labels: Vec<Option<&str>> = diagram.edges.iter().map(|e| e.label.as_deref()).collect();
        assert_eq!(
            labels,
            [
                Some("\u{ab}connection\u{bb} pipe1 : Pipe"),
                Some("\u{ab}connection\u{bb} : Pipe"),
                None,
            ]
        );
    }

    #[test]
    fn a_usage_of_any_kind_in_a_package_is_a_node() {
        // `usage-node =| attribute | enumeration | occurrence | item |
        // port-usage | ...` (Tables 5, 7, 8 and 10 show each as a node)
        let diagram = whole(
            "package U {\n\
             \tattribute def AD; item def ID; port def PD; occurrence def OD;\n\
             \tenum def ED { enum red; }\n\
             \tattribute at1 : AD { attribute inner = 1; }\n\
             \titem it1 : ID;\n\
             \tport po1 : PD;\n\
             \toccurrence oc1 : OD;\n\
             \tenum en1 : ED;\n\
             \tconstraint c1;\n\
             }\n",
        );
        let usages: Vec<(&str, &str, bool)> = diagram
            .nodes
            .iter()
            .filter(|node| node.rounded)
            .map(|node| (node.keyword.as_str(), node.name.as_str(), node.dashed))
            .collect();
        assert_eq!(
            usages,
            [
                ("attribute", "at1", false),
                ("item", "it1", false),
                ("port", "po1", false),
                ("occurrence", "oc1", false),
                ("enum", "en1", false),
                ("constraint", "c1", false),
            ]
        );
        assert_eq!(
            held(the_box(&diagram, "at1")),
            [("attributes", "inner = 1".to_string())]
        );
    }

    #[test]
    fn what_joins_two_usage_nodes_is_drawn_in_the_general_view() {
        // `general-view =| interconnection-view`, whose elements are
        // `connection`, `binding-connection`, `flow` and the rest, and
        // `general-relationship =| allocate-relationship` (Table 13:
        // `«part» part1 --«allocate»--> «part» part2`)
        let diagram = whole(
            "package X {\n\
             \tpart def P1; connection def CD { end part a : P1; end part b : P1; }\n\
             \titem def Fuel;\n\
             \tpart pa : P1; part pb : P1;\n\
             \tconnection cn1 : CD connect pa to pb;\n\
             \tallocate pa to pb;\n\
             \tbind pa = pb;\n\
             \tflow fl1 of Fuel from pa to pb;\n\
             }\n",
        );
        assert_eq!(
            joined(&diagram)
                .into_iter()
                .filter(|line| line.2 != Relation::Definition && line.0 == "pa")
                .collect::<Vec<_>>(),
            [
                (
                    "pa",
                    "pb",
                    Relation::Connection,
                    Some("\u{ab}connection\u{bb} cn1 : CD")
                ),
                (
                    "pa",
                    "pb",
                    Relation::Allocation,
                    Some("\u{ab}allocate\u{bb}")
                ),
                ("pa", "pb", Relation::Binding, Some("=")),
                ("pa", "pb", Relation::Flow, Some("fl1 of Fuel")),
            ]
        );
    }

    #[test]
    fn a_diamond_ends_on_the_feature_and_never_on_what_types_it() {
        // `composite-feature-membership` and `noncomposite-feature-
        // membership` are `&type-node` <>-- `&usage-node` (Table 4:
        // `«part def» PartDef1` to `«part» part2 : Part2`), and
        // `portion-relationship` an occurrence node to a
        // `timeslice-or-snapshot-node`. What defines the usage is joined
        // to it by the line that says so.
        let diagram = whole(
            "part def A { part x : B[2]; ref part r : B; attribute k; part own { attribute z; } }\n\
             part def B;\n\
             occurrence def Flight { snapshot sp : B; }\n",
        );
        assert_eq!(
            joined(&diagram),
            [
                ("A", "x[2]", Relation::Composition, None),
                ("x[2]", "B", Relation::Definition, None),
                ("A", "r", Relation::Reference, None),
                ("r", "B", Relation::Definition, None),
                ("A", "own", Relation::Composition, None),
                ("Flight", "sp", Relation::Portion, None),
                ("sp", "B", Relation::Definition, None),
            ]
        );
        // a feature with a box is not listed in its owner's as well, and
        // one with nothing to be joined to or to hold stays a line
        assert_eq!(
            held(the_box(&diagram, "A")),
            [("attributes", "k".to_string())]
        );
        assert_eq!(
            held(the_box(&diagram, "own")),
            [("attributes", "z".to_string())]
        );
        assert!(the_box(&diagram, "r").dashed);
        assert_eq!(the_box(&diagram, "sp").keyword, "snapshot");
    }

    #[test]
    fn a_feature_drawn_as_a_node_keeps_what_its_line_said() {
        // `usage-name-with-alias` is the `UsageDeclaration`, under a
        // keyword that takes the `UsagePrefix`
        let diagram = whole(
            "attribute def Real; item def Fuel;\n\
             part def T {\n\
             \tderived attribute d : Real;\n\
             \tconstant attribute c : Real = 1.0;\n\
             \tin item supply : Fuel;\n\
             \tabstract item <s> spare : Fuel[*] ordered;\n\
             }\n",
        );
        let said: Vec<(&str, &str)> = diagram
            .nodes
            .iter()
            .filter(|node| node.rounded)
            .map(|node| (node.keyword.as_str(), node.name.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                ("derived attribute", "d"),
                ("constant attribute", "c = 1.0"),
                ("in item", "supply"),
                ("abstract item", "<s> spare[*] ordered"),
            ]
        );
    }

    /// What each import under the root resolved to, as whoever resolved
    /// the model hands it to the drawing.
    fn importing(source: &str) -> Diagram {
        let mut ws = resolved(source);
        let imports: Vec<ElementId> = ws
            .model()
            .descendants(ws.root())
            .into_iter()
            .filter(|&id| ws.model().kind(id).is_a(ElementKind::Import))
            .collect();
        let reached: HashMap<ElementId, ElementId> = imports
            .into_iter()
            .filter_map(|id| Some((id, ws.import_of(id)?)))
            .collect();
        definition_diagram_with_imports(ws.model(), &[ws.root()], &reached)
    }

    #[test]
    fn an_import_and_an_expose_are_dashed_arrows_between_namespaces() {
        // `import`, `top-level-import` and `recursive-import`: `'«'
        // VisibilityIndicator? 'import' '»'`, `'»*'` and `'»**'` on a
        // dashed arrow from `&namespace-node` to `&namespace-node`; and
        // `expose-r`, `toplevel-expose-r`, `recursive-expose-r` from
        // `&view` to `&element`. A package is the namespace drawn as a
        // frame, so the line stops on the frame.
        let diagram = importing(
            "package Lib { part def L1; package Deep { part def D1; } }\n\
             package User {\n\
             \tpublic import Lib::*;\n\
             \tprivate import Lib::L1;\n\
             \tprivate import Lib::Deep::**;\n\
             \tprivate import ScalarValues::*;\n\
             \tpart def U1 { protected import Lib::Deep::D1; }\n\
             \tview v { expose Lib::*; expose User::U1; expose Lib::Deep::**; }\n\
             }\n",
        );
        let frames: Vec<&str> = diagram.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(frames, ["Lib", "Deep", "User"]);
        // each end as the frame it stops on, or the box
        let end = |node: usize, frame: Option<usize>| match frame {
            Some(frame) => format!("[{}]", diagram.groups[frame].name),
            None => diagram.nodes[node].name.clone(),
        };
        let drawn: Vec<(String, String, Relation, &str)> = diagram
            .edges
            .iter()
            .filter(|edge| matches!(edge.relation, Relation::Import | Relation::Expose))
            .map(|edge| {
                (
                    end(edge.from, edge.frames.0),
                    end(edge.to, edge.frames.1),
                    edge.relation,
                    edge.label.as_deref().unwrap(),
                )
            })
            .collect();
        let line = |from: &str, to: &str, relation, label: &'static str| {
            (from.to_string(), to.to_string(), relation, label)
        };
        assert_eq!(
            drawn,
            [
                line(
                    "[User]",
                    "[Lib]",
                    Relation::Import,
                    "\u{ab}public import\u{bb}*"
                ),
                line(
                    "[User]",
                    "L1",
                    Relation::Import,
                    "\u{ab}private import\u{bb}"
                ),
                line(
                    "[User]",
                    "[Deep]",
                    Relation::Import,
                    "\u{ab}private import\u{bb}**"
                ),
                // (the standard library has no frame to stop on)
                line("U1", "D1", Relation::Import, "\u{ab}protected import\u{bb}"),
                line("v", "[Lib]", Relation::Expose, "\u{ab}expose\u{bb}*"),
                line("v", "U1", Relation::Expose, "\u{ab}expose\u{bb}"),
                line("v", "[Deep]", Relation::Expose, "\u{ab}expose\u{bb}**"),
            ]
        );
        // an end on a frame still names a box inside it
        for edge in &diagram.edges {
            for (node, frame) in [(edge.from, edge.frames.0), (edge.to, edge.frames.1)] {
                assert!(node < diagram.nodes.len());
                if let Some(frame) = frame {
                    assert!(frame < diagram.groups.len());
                }
            }
        }
        // nobody told the drawing what the imports reach: none is drawn
        let ws = resolved(
            "package Lib { part def L1; }\npackage U { private import Lib::*; part def X; }\n",
        );
        let untold = definition_diagram(ws.model(), &[ws.root()]);
        assert!(untold.edges.is_empty(), "{:?}", untold.edges);
    }

    #[test]
    fn what_a_connection_end_says_of_itself_is_written_at_that_end() {
        // `connection-graphical`: `rolename`, `multiplicity` and
        // `c-adornment` at each `&connection-end`, with `rolename =
        // Identification?` the end's own name. Apart from the feature of
        // the box the line lands on, which is what `ends` names.
        let diagram = internal(
            "part def A { port pa; }\npart def Pipe;\n\
             part def Sys {\n\
             \tpart a1 : A; part a2 : A; part a3 : A;\n\
             \tconnection pipe1 : Pipe connect [1] src ::> a1 to [0..*] dst ::> a2;\n\
             \tconnect a2.pa to [2] a3.pa;\n\
             \tconnect a1 to a3;\n\
             }\n",
            "Sys",
        );
        let said: Vec<_> = diagram
            .edges
            .iter()
            .map(|edge| (edge.roles.clone(), edge.ends.clone()))
            .collect();
        let some = |text: &str| Some(text.to_string());
        assert_eq!(
            said,
            [
                ((some("src [1]"), some("dst [0..*]")), (None, None)),
                ((None, some("[2]")), (some("pa"), some("pa"))),
                ((None, None), (None, None)),
            ]
        );
    }

    #[test]
    fn a_state_action_written_in_place_is_a_node_of_the_state_view() {
        // `state-transition-node =| entry-action | do-action | exit-action`,
        // each `entry-action-name-comp = '«' 'entry' OccurrenceUsagePrefix
        // 'action' '»' usage-name-with-alias` over a `state-subaction-body`
        // that may be the `state-subaction-declaration` alone: the
        // assignment or the send written after the word
        let diagram = internal(
            "item def S; action monitor;\n\
             state def M {\n\
             \tattribute code : ScalarValues::Integer; port cp;\n\
             \tentry assign code := 1;\n\
             \tthen s1;\n\
             \tdo send S() via cp;\n\
             \texit monitor;\n\
             \tstate s1;\n\
             }\n",
            "M",
        );
        let nodes: Vec<(&str, &str)> = diagram
            .nodes
            .iter()
            .map(|node| (node.keyword.as_str(), node.name.as_str()))
            .collect();
        assert_eq!(
            nodes,
            [
                ("entry action", "assign code := 1"),
                ("do action", "send S() via cp"),
                ("exit action", "monitor"),
                ("state", "s1"),
            ]
        );
        // and the succession out of the entry action leaves its node
        assert_eq!(
            joined(&diagram),
            [("assign code := 1", "s1", Relation::StateSuccession, None)]
        );
        // a bare `entry;` is still the dot
        let bare = internal("state def N { entry; then s; state s; }\n", "N");
        assert!(bare.nodes.iter().any(|node| node.shape == Shape::Initial));
        assert_eq!(bare.nodes.len(), 2);
    }

    #[test]
    fn several_thens_after_one_step_all_leave_that_step() {
        // SysML 7.17.4: "the source of a succession represented using the
        // then shorthand is actually determined as the nearest occurrence
        // lexically previous to the then, skipping over any intervening
        // non-occurrence usages ... Since a succession is not an
        // occurrence usage, this allows several then successions to be
        // placed in a sequence after a common source action usage" -- its
        // own example is `fork fork1; then action1; then action2;`, "the
        // two successions following fork1 both have fork1 as their
        // source". A `then` that names a step declared elsewhere does not
        // become the place the next one leaves from.
        let after_a_step = internal(
            "action def Flow { action a1; action a2; action s; then a1; then a2; }\n",
            "Flow",
        );
        assert_eq!(
            joined(&after_a_step),
            [
                ("s", "a1", Relation::Succession, None),
                ("s", "a2", Relation::Succession, None),
            ]
        );
        let after_a_fork = internal(
            "action def Forked { action s; then fork fork1; then a1; then a2; \
             action a1; action a2; }\n",
            "Forked",
        );
        assert_eq!(
            joined(&after_a_fork),
            [
                ("s", "fork1", Relation::Succession, None),
                ("fork1", "a1", Relation::Succession, None),
                ("fork1", "a2", Relation::Succession, None),
            ]
        );
    }

    #[test]
    fn an_objective_with_no_name_says_what_its_body_says() {
        // `objective-compartment-element = comp-prefix? MemberPrefix
        // ConstraintUsageDeclaration RequirementBody`; the standard's own
        // compartments (Tables 23 and 25) read `doc This is the objective
        // description.` and `require requirement1` under `objective`
        let diagram = whole(
            "requirement def R1;\n\
             verification def VC {\n\
             \tobjective { doc /* Check it. */ verify r; }\n\
             \trequirement r : R1;\n\
             }\n\
             use case def U { objective { doc /* The user is served. */ } }\n\
             use case def Named { objective served { doc /* Kept. */ } }\n",
        );
        let objective = |name: &str| -> Vec<String> {
            held(the_box(&diagram, name))
                .into_iter()
                .filter(|(compartment, _)| *compartment == "objective")
                .map(|(_, line)| line)
                .collect()
        };
        assert_eq!(objective("VC"), ["doc Check it.", "verify r"]);
        assert_eq!(objective("U"), ["doc The user is served."]);
        assert_eq!(objective("Named"), ["served"]);
    }

    #[test]
    fn what_an_internal_view_inherits_is_marked_at_its_top_level_too() {
        // `usage-name-with-alias = '^'? UsageDeclaration ...`, Table 4's
        // "Inherited Usage" `«part» ^part1 : PartDef1`: the nodes of the
        // view itself, as the boxes nested in them already were
        let source = "part def Tank { part pump; }\n\
             part def BigTank :> Tank { part extra; }\n\
             part def Sys { part tank : BigTank { part own; } }\n";
        assert_eq!(names(&internal(source, "Tank")), ["pump"]);
        assert_eq!(names(&internal(source, "BigTank")), ["extra", "^pump"]);
        assert_eq!(names(&internal(source, "tank")), ["own", "^extra", "^pump"]);
    }

    #[test]
    fn a_transition_is_not_labelled_with_its_name() {
        // `transition-label = trigger-expression '/' ActionUsage` is all
        // the `transition` figure writes on the line, and neither it nor
        // Table 17 has a place for the transition's own name
        let diagram = internal(
            "item def S;\n\
             state def Tr { state a; state b;\n\
             \ttransition t first a then b;\n\
             \ttransition t2 first b accept S then a;\n\
             }\n",
            "Tr",
        );
        assert_eq!(
            joined(&diagram),
            [
                ("a", "b", Relation::Transition, None),
                ("b", "a", Relation::Transition, Some("S")),
            ]
        );
    }

    /// The part drawn inside each end's box, by name, where the line runs
    /// on to one.
    fn reaching(diagram: &Diagram) -> Vec<(String, String)> {
        let end = |at: usize, inside: &Option<Inside>| {
            let node = &diagram.nodes[at];
            match inside {
                Some(inside) => format!("{}/{}", node.name, node.children[inside.child].name),
                None => node.name.clone(),
            }
        };
        diagram
            .edges
            .iter()
            .map(|edge| (end(edge.from, &edge.inside.0), end(edge.to, &edge.inside.1)))
            .collect()
    }

    #[test]
    fn a_transition_into_or_out_of_a_composite_state_ends_on_the_state_it_names() {
        let diagram = internal(
            "state def S {\n\
             \tstate a;\n\
             \tstate b {\n\
             \t\tstate c; state d;\n\
             \t\ttransition first c accept after 1 then c;\n\
             \t\ttransition first d then a;\n\
             \t\ttransition first d then b;\n\
             \t}\n\
             \ttransition first a then b.c;\n\
             }\n",
            "S",
        );
        let owned = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(one, other)| (one.to_string(), other.to_string()))
                .collect()
        };
        assert_eq!(
            reaching(&diagram),
            owned(&[("a", "b/c"), ("b/d", "a"), ("b/d", "b")])
        );
        // and the one that stays where it is is drawn inside
        let b = diagram.nodes.iter().find(|node| node.name == "b").unwrap();
        assert_eq!(
            b.links
                .iter()
                .map(|link| (link.from, link.to))
                .collect::<Vec<_>>(),
            [(0, 0)]
        );
        assert_eq!(b.doors, 3);
    }

    #[test]
    fn a_connection_to_a_part_drawn_inside_another_ends_on_that_part() {
        let diagram = internal(
            "port def P;\n\
             part def V {\n\
             \tpart a { port o : P; part x { port p : P; } bind o = x.p; }\n\
             \tpart b;\n\
             \tconnect a.x to b;\n\
             \tconnect a.x.p to b;\n\
             }\n",
            "V",
        );
        let ends: Vec<_> = diagram
            .edges
            .iter()
            .map(|edge| (edge.inside.0.clone(), edge.ends.0.as_deref()))
            .collect();
        let x = |port: Option<&str>| {
            Some(Inside {
                child: 0,
                port: port.map(str::to_string),
            })
        };
        // the part itself is no port; what is deeper than is drawn has a
        // proxy on the border
        assert_eq!(ends[0], (x(None), None));
        assert_eq!(ends[1], (None, Some("x.p")));
        // and the port a part delegates through is joined to what is
        // inside it
        let bound = &diagram.edges[2];
        assert_eq!(bound.relation, Relation::Binding);
        assert_eq!((bound.from, bound.to), (0, 0));
        assert_eq!(bound.ends, (Some("o".to_string()), None));
        assert_eq!(bound.inside, (None, x(Some("p"))));
    }

    /// The general view of a whole file.
    fn general(source: &str) -> Diagram {
        let ws = resolved(source);
        definition_diagram(ws.model(), &[ws.root()])
    }

    /// Every line of the box called `name`, in its compartments.
    fn said(diagram: &Diagram, name: &str) -> Vec<(&'static str, Vec<String>)> {
        let node = diagram.nodes.iter().find(|node| node.name == name).unwrap();
        node.compartments
            .iter()
            .map(|held| (held.label, held.lines.iter().map(Feature::label).collect()))
            .collect()
    }

    #[test]
    fn a_constraint_and_a_calculation_say_what_they_come_to() {
        // `require-constraints-compartment` holds `RequirementConstraintUsage`
        // and `result-compartment-contents = OwnedExpression`
        let diagram = general(
            "requirement def R { attribute m;\n\
             \trequire constraint { m < 1 }\n\
             \tassume constraint {\n m > 0\n and m < 9 }\n\
             \trequire constraint named { m > 2 }\n\
             }\n\
             calc def Q { in x; x*x }\n\
             calc def Q2 { in x; return = x*x; }\n\
             constraint def K { in x; x>0 }\n\
             part def P { attribute x; assert not constraint { x > 3 } }\n",
        );
        let lines = |name: &str, label: &str| -> Vec<String> {
            said(&diagram, name)
                .into_iter()
                .find(|(held, _)| *held == label)
                .map(|(_, lines)| lines)
                .unwrap_or_default()
        };
        assert_eq!(
            lines("R", "require constraints"),
            ["{ m < 1 }", "named { m > 2 }"]
        );
        assert_eq!(lines("R", "assume constraints"), ["{ m > 0 and m < 9 }"]);
        assert_eq!(lines("Q", "result"), ["x*x"]);
        assert_eq!(lines("Q2", "result"), ["= x*x"]);
        assert_eq!(lines("K", "constraints"), ["{ x>0 }"]);
        assert_eq!(lines("P", "assert constraints"), ["not { x > 3 }"]);
    }

    #[test]
    fn a_send_an_accept_and_an_assignment_say_what_they_do() {
        let diagram = internal(
            "item def Sig;\n\
             action def M { port p; attribute n;\n\
             \taction snd send new Sig() via p;\n\
             \tthen action acc accept s : Sig via p;\n\
             \tthen action tick accept after 5;\n\
             \tthen action set assign n := n + 1;\n\
             }\n",
            "M",
        );
        let expression = |name: &str| said(&diagram, name).remove(0);
        assert_eq!(expression("snd"), ("", vec!["new Sig() via p".to_string()]));
        assert_eq!(expression("acc"), ("", vec!["s : Sig via p".to_string()]));
        assert_eq!(expression("tick"), ("", vec!["after 5".to_string()]));
        assert_eq!(expression("set"), ("", vec!["n := n + 1".to_string()]));
    }

    #[test]
    fn the_bodies_of_an_if_and_a_loop_are_told_apart() {
        // `then-body`, `else-body` and `loop-body` are compartments; and
        // a step with no name is a step of the body all the same
        let diagram = internal(
            "action def M { attribute n;\n\
             \taction i if n > 5 { action t; assign n := 1; } else { action e; }\n\
             \taction w while n < 9 { action b; }\n\
             }\n",
            "M",
        );
        let bodies = |name: &str| -> Vec<(String, Option<&str>)> {
            let node = diagram.nodes.iter().find(|node| node.name == name).unwrap();
            node.children
                .iter()
                .map(|child| {
                    let said = lines(child).map(Feature::label).collect::<String>();
                    (format!("{}{said}", child.name), child.heading)
                })
                .collect()
        };
        assert_eq!(
            bodies("i"),
            [
                ("t".to_string(), Some("then body")),
                ("n := 1".to_string(), Some("then body")),
                ("e".to_string(), Some("else body")),
            ]
        );
        assert_eq!(bodies("w"), [("b".to_string(), Some("loop body"))]);
    }

    #[test]
    fn a_message_is_not_labelled_with_the_direction_of_its_ends() {
        // the `message` figure writes nothing at either end; `in` is what
        // the events are by being handed to it as parameters
        let diagram = internal(
            "item def T;\n\
             part def V {\n\
             \tpart a { event occurrence e; } part b { event occurrence f; }\n\
             \tmessage m of T from a.e to b.f;\n\
             }\n",
            "V",
        );
        assert_eq!(diagram.edges[0].relation, Relation::Message);
        assert_eq!(diagram.edges[0].roles, (None, None));
    }

    #[test]
    fn a_specialization_nobody_wrote_is_not_said_in_words() {
        let ws = resolved("part def B;\npart def C { part x : B; }\n");
        let mut model = ws.model().clone();
        let b = ws
            .named_elements()
            .find(|(_, name)| *name == "B")
            .map(|(id, _)| id)
            .unwrap();
        let root = ws.root();
        let part = model.create(ElementKind::PartDefinition);
        model.set(part, "declaredName", Value::String("Part".into()));
        for implied in [true, false] {
            let rel = model.create(ElementKind::Subclassification);
            model.set(rel, "superclassifier", Value::Ref(part));
            model.set(rel, "isImplied", Value::Bool(implied));
            model.add_owned(b, rel);
            let words = said(&definition_diagram(&model, &[root]), "B");
            assert_eq!(words.is_empty(), implied, "{words:?}");
        }
        // a plain specialization is said the same way, and drawn the same
        // where what it is of has a box
        let c = ws
            .named_elements()
            .find(|(_, name)| *name == "C")
            .map(|(id, _)| id)
            .unwrap();
        for (of, general) in [(c, part), (c, b)] {
            let rel = model.create(ElementKind::Specialization);
            model.set(rel, "general", Value::Ref(general));
            model.add_owned(of, rel);
        }
        let drawn = definition_diagram(&model, &[root]);
        assert!(!said(&drawn, "C").is_empty());
        assert!(drawn
            .edges
            .iter()
            .any(|edge| edge.relation == Relation::Specialization));
    }

    #[test]
    fn an_import_a_document_stored_is_drawn_where_both_its_ends_are() {
        let ws = resolved(
            "package Lib { part def L1; }\n\
             package User { private import Lib::L1; part def U1; }\n\
             package Empty { private import Lib::*; }\n\
             package Own { private import Lib::*; part def O1; }\n",
        );
        let mut model = ws.model().clone();
        let root = ws.root();
        let named = |name: &str| {
            ws.named_elements()
                .find(|(_, declared)| *declared == name)
                .map(|(id, _)| id)
                .unwrap()
        };
        let imports: Vec<ElementId> = model
            .descendants(root)
            .into_iter()
            .filter(|&id| model.kind(id).is_a(ElementKind::Import))
            .collect();
        let membership = model.create(ElementKind::Membership);
        model.set(membership, "memberElement", Value::Ref(named("L1")));
        // a membership stands for its member, and what is not written
        // public or private says only that it is an import
        model.set(imports[0], "importedMembership", Value::Ref(membership));
        // a package nothing is drawn in, and one that imports itself
        model.set(imports[1], "importedNamespace", Value::Ref(named("Lib")));
        model.set(imports[2], "importedNamespace", Value::Ref(named("Own")));
        let lines = |model: &Model| -> Vec<Option<String>> {
            definition_diagram(model, &[root])
                .edges
                .into_iter()
                .map(|edge| edge.label)
                .collect()
        };
        assert_eq!(
            lines(&model),
            [Some("\u{ab}private import\u{bb}".to_string())]
        );
        // and one of something that has no box is not drawn
        let unowned = model.create(ElementKind::PartUsage);
        model.set(imports[0], "importedMembership", Value::Ref(unowned));
        assert!(lines(&model).is_empty());
    }

    #[test]
    fn a_connection_says_its_name_and_other_lines_nothing() {
        let diagram = internal(
            "part def S { part a; part b; connection c connect a to b; }\n",
            "S",
        );
        assert_eq!(
            diagram.edges[0].label.as_deref(),
            Some("\u{ab}connection\u{bb} c")
        );
        let mut model = Model::new();
        let part = model.create(ElementKind::PartUsage);
        assert_eq!(connector_label(&model, part, Relation::Satisfy), None);
    }

    #[test]
    fn what_a_model_leaves_out_is_not_guessed_at() {
        let mut model = Model::new();
        // of something nothing owns there is no telling why it refers
        let alone = model.create(ElementKind::PartUsage);
        model.set(alone, "isComposite", Value::Bool(false));
        assert!(!inferred_ref(&model, alone));
        // and a chain of features that have no names has none to be said
        let step = model.create(ElementKind::PartUsage);
        let chain = model.create(ElementKind::Feature);
        model.set(chain, "chainingFeature", Value::RefList(vec![step]));
        let rel = model.create(ElementKind::Subsetting);
        model.set(rel, "subsettedFeature", Value::Ref(chain));
        model.add_owned(alone, rel);
        assert_eq!(declared_specializations(&model, alone), "");
    }

    #[test]
    fn a_type_is_looked_for_once_however_many_ways_lead_to_it() {
        let ws = resolved("part d;\npart b :> d;\npart c :> d;\npart a :> b, c;\n");
        let a = ws
            .named_elements()
            .find(|(_, name)| *name == "a")
            .map(|(id, _)| id)
            .unwrap();
        assert_eq!(resolved_type(ws.model(), a), None);
    }

    #[test]
    fn an_objective_lists_what_it_requires_and_assumes() {
        let diagram = alone(
            "constraint c1;\nconstraint c2;\n\
             use case def U { objective { require c1; assume c2; } }\n",
            "U",
        );
        let said: Vec<(String, String)> = diagram.nodes[0]
            .compartments
            .iter()
            .flat_map(|held| &held.lines)
            .map(|line| (line.keyword.clone(), line.name.clone()))
            .collect();
        let line = |word: &str, name: &str| (word.to_string(), name.to_string());
        assert_eq!(said, [line("require", "c1"), line("assume", "c2")]);
    }

    #[test]
    fn a_comment_with_a_name_and_no_words_is_no_note() {
        let mut model = Model::new();
        let comment = model.create(ElementKind::Comment);
        model.set(comment, "declaredName", Value::String("c".into()));
        model.set(comment, "body", Value::String(String::new()));
        assert!(note_of(&model, comment).is_none());
    }

    #[test]
    fn a_conjugated_port_is_typed_by_a_tilde_and_a_name() {
        let ws = resolved(
            "port def PwrPort;\nport def 'a b';\n\
             part def D { port pIn : ~PwrPort; port q : ~'a b'; }\n",
        );
        let owner = ws
            .named_elements()
            .find(|(_, name)| *name == "D")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = definition_diagram(ws.model(), &[owner]);
        let ports: Vec<String> = diagram
            .nodes
            .iter()
            .find(|node| node.name == "D")
            .map(|node| lines(node).map(Feature::label).collect())
            .unwrap();
        assert_eq!(ports, ["pIn : ~PwrPort", "q : ~'a b'"]);
    }

    #[test]
    fn a_line_between_two_parts_of_one_box_is_drawn_inside_it_wherever_it_is_written() {
        let diagram = internal(
            "part def P {\n\
             \tpart a { part x { port p; } part y { port q; } }\n\
             \tpart b;\n\
             \tconnect a.x to a.y;\n\
             \tconnect a.x.p to a.y.q;\n\
             \tconnect a to b;\n\
             }\n",
            "P",
        );
        let a = the_box(&diagram, "a");
        let links: Vec<_> = a
            .links
            .iter()
            .map(|link| {
                (
                    link.from,
                    link.to,
                    link.ends.0.as_deref(),
                    link.ends.1.as_deref(),
                )
            })
            .collect();
        assert_eq!(links, [(0, 1, None, None), (0, 1, Some("p"), Some("q"))]);
        assert_eq!(reaching(&diagram), [("a".to_string(), "b".to_string())]);
        assert!(diagram.not_drawn.is_empty());
    }

    #[test]
    fn a_port_whose_name_is_quoted_is_the_port_its_line_ends_at() {
        let diagram = internal(
            "part def T {\n\
             \tpart a { port 'data in'; }\n\
             \tpart b { port q; }\n\
             \tconnect a.'data in' to b.q;\n\
             }\n",
            "T",
        );
        let a = the_box(&diagram, "a");
        let listed: Vec<&str> = lines(a).map(|line| line.name.as_str()).collect();
        assert_eq!(listed, ["'data in'"]);
        assert_eq!(diagram.edges[0].ends.0.as_deref(), Some("'data in'"));
    }

    #[test]
    fn a_usage_in_no_package_is_a_box_as_one_in_a_package_is() {
        let usages = "attribute x;\nport pt;\noccurrence o;\nitem i;\n";
        assert_eq!(names(&whole(usages)), ["x", "pt", "o", "i"]);
        let packaged = whole(&format!("package P {{ {usages} }}\n"));
        assert_eq!(names(&packaged), ["x", "pt", "o", "i"]);
    }

    #[test]
    fn a_dependency_between_packages_joins_their_frames() {
        let diagram = whole(
            "package P { part def X; }\npackage Q { part def Y; }\n\
             dependency from P to Q;\ndependency from P::X to Q;\n",
        );
        let frames: Vec<_> = diagram.edges.iter().map(|edge| edge.frames).collect();
        assert_eq!(frames, [(Some(0), Some(1)), (None, Some(1))]);
        assert!(diagram.not_drawn.is_empty());
    }

    #[test]
    fn a_package_with_nothing_drawn_in_it_is_a_folder_where_a_line_ends() {
        let diagram = whole(
            "package Top { package A; package B; package Lonely; attribute z;\n\
             \tdependency Use from A to B; }\n",
        );
        let shapes: Vec<_> = diagram
            .nodes
            .iter()
            .map(|node| (node.name.as_str(), node.shape == Shape::Package))
            .collect();
        assert_eq!(shapes, [("z", false), ("A", true), ("B", true)]);
        assert_eq!(
            joined(&diagram),
            [("A", "B", Relation::Dependency, Some("Use"))]
        );
        // and both are inside the package that holds them
        assert_eq!(diagram.groups[0].nodes, [0, 1, 2]);
    }

    #[test]
    fn a_comment_about_a_package_is_joined_to_its_frame() {
        let diagram = whole("package Q { part def Z; }\ncomment about Q, Q::Z /* both */\n");
        let ends: Vec<_> = diagram
            .edges
            .iter()
            .map(|edge| (edge.relation, edge.frames))
            .collect();
        assert_eq!(
            ends,
            [
                (Relation::Annotation, (None, Some(0))),
                (Relation::Annotation, (None, None))
            ]
        );
    }

    #[test]
    fn a_line_to_what_is_not_drawn_is_counted_as_left_out() {
        let diagram = whole(
            "part def A { attribute m; }\npart def B;\n\
             dependency from A::m to B;\ncomment c /* x */\ncomment about c /* y */\n",
        );
        assert_eq!(joined(&diagram), []);
        assert_eq!(
            diagram.not_drawn,
            ["dependency from A::m to B", "comment about c"]
        );
    }

    #[test]
    fn a_dependency_between_two_parts_is_a_line_of_the_interconnection_view() {
        let diagram = internal(
            "part def T { part a; part b; dependency d from a to b; }\n",
            "T",
        );
        assert_eq!(
            joined(&diagram),
            [("a", "b", Relation::Dependency, Some("d"))]
        );
    }

    #[test]
    fn a_dependency_between_two_parts_of_one_box_is_drawn_inside_it() {
        let diagram = internal(
            "part def T { part a { part x; part y; } dependency from a::x to a::y; }\n",
            "T",
        );
        assert!(diagram.edges.is_empty());
        let links = &the_box(&diagram, "a").links;
        assert_eq!((links[0].from, links[0].to), (0, 1));
        assert_eq!(links[0].relation, Relation::Dependency);
    }

    #[test]
    fn an_item_is_a_box_and_an_attribute_is_one_only_where_a_line_ends_at_it() {
        let diagram = internal(
            "part def P {\n\
             \titem fuel; part tank; occurrence trip; attribute seen; attribute plain;\n\
             \tconnect tank to fuel; connect trip to fuel; bind seen = tank;\n\
             }\n",
            "P",
        );
        let mut boxes = names(&diagram);
        boxes.sort();
        assert_eq!(boxes, ["fuel", "seen", "tank", "trip"]);
        assert_eq!(diagram.edges.len(), 3);
        assert!(diagram.not_drawn.is_empty());
    }

    #[test]
    fn an_action_s_own_parameters_are_the_ends_of_the_lines_that_name_them() {
        let diagram = internal(
            "action def A {\n\
             \tin a; out b; in unused;\n\
             \taction s { in i; out o; }\n\
             \tbind a = s.i;\n\
             \tflow from s.o to b;\n\
             }\n",
            "A",
        );
        assert_eq!(
            joined(&diagram),
            [
                ("a", "s", Relation::Binding, Some("=")),
                ("s", "b", Relation::Flow, None)
            ]
        );
        assert!(!names(&diagram).contains(&"unused"));
    }

    #[test]
    fn an_interface_end_typed_by_a_conjugated_port_ends_on_the_port() {
        for end in [
            "end a : PD; end b : ~PD;",
            "end port a : PD; end port b : ~PD;",
        ] {
            let diagram = whole(&format!("port def PD;\ninterface def I {{ {end} }}\n"));
            let ends: Vec<_> = diagram
                .edges
                .iter()
                .map(|edge| diagram.nodes[edge.to].name.as_str())
                .collect();
            assert_eq!(ends, ["PD", "PD"], "{end}");
        }
    }

    #[test]
    fn a_ref_says_so_once_and_a_message_is_a_message() {
        let diagram = alone("part def D { ref r; ref part q; message m; }\n", "D");
        let said: Vec<String> = lines(&diagram.nodes[0]).map(Feature::label).collect();
        assert_eq!(said, ["ref r", "ref q", "message m"]);
    }
}
