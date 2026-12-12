//! In-memory element model (abstract syntax) for SysML v2 / KerML.
//!
//! The metamodel — [`ElementKind`] (every metaclass), their inheritance
//! hierarchy, feature metadata and enumerations — is generated from the
//! official Ecore definition (see `vendor/metamodel/`, regenerate with
//! `cargo run -p sysmlv2-model --features codegen --bin sysml-codegen`).
//!
//! Elements live in an arena ([`Model`]) and reference each other by
//! [`ElementId`], which mirrors the standard API's UUID-per-element design
//! and sidesteps ownership cycles in the highly cyclic model graph.
//!
//! ```
//! use sysml_model::{ElementKind, Model, Value};
//!
//! let mut model = Model::new();
//! let pkg = model.create(ElementKind::Package);
//! model.set(pkg, "declaredName", Value::String("Vehicles".into()));
//! let part = model.create(ElementKind::PartDefinition);
//! model.add_owned(pkg, part);
//!
//! assert!(ElementKind::PartDefinition.is_a(ElementKind::Classifier));
//! assert_eq!(model.owner(part), Some(pkg));
//! ```

mod build;
/// What writes [`generated`] from the vendored metamodel. Behind the
/// `codegen` feature: it is a development tool, not part of the model.
#[cfg(feature = "codegen")]
pub mod codegen;
#[rustfmt::skip]
pub mod generated;

/// How visible a member is from outside what owns it.
///
/// Written from the keyword that declared it, so that the resolver and
/// the interchange read one answer rather than each working it out from
/// the syntax again, since each would look at different parts of it:
/// one sees a `private` on the wrapper of a declaration, the other only
/// on the declaration itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Vis {
    /// `public`, and what nothing written means for a member
    Public,
    /// `protected` -- inherited, but not reachable from outside
    Protected,
    /// `private`, and what nothing written means for an import
    Private,
}

impl Vis {
    /// The visibility a keyword names, as the standard spells it.
    pub fn written(word: &str) -> Option<Vis> {
        match word {
            "public" => Some(Vis::Public),
            "protected" => Some(Vis::Protected),
            "private" => Some(Vis::Private),
            _ => None,
        }
    }

    /// The keyword that names it, which is how the standard writes one
    /// down and how a model interchanges it.
    pub fn keyword(self) -> &'static str {
        match self {
            Vis::Public => "public",
            Vis::Protected => "protected",
            Vis::Private => "private",
        }
    }
}

/// What a membership makes of the element it owns.
///
/// The keyword that declared the member decides it here, and two other
/// crates read it back: the resolver, to know which members stand for
/// the ones their type declares, and the interchange, to write the
/// membership metaclass the standard names for each. It is an enum
/// rather than a string so that adding one is a compile error in both
/// until they say what it means -- spelling the same words separately
/// in each would let them drift apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// `subject x;` -- what a requirement, use case or verification is about
    Subject,
    /// `actor a;`
    Actor,
    /// `stakeholder s;`
    Stakeholder,
    /// `objective o;` -- what a case is trying to establish
    Objective,
    /// `variant v;` -- one alternative of a variation
    Variant,
    /// `return x;` -- a behaviour's result parameter
    Return,
    /// the trailing expression of a calculation body
    Result,
    /// `entry action a;`
    Entry,
    /// `do action a;`
    Do,
    /// `exit action a;`
    Exit,
    /// `assume constraint c;`
    Assume,
    /// `require constraint c;`
    Require,
    /// `frame concern c;`
    Frame,
    /// `verify r;` -- the requirement a verification case answers for
    Verify,
    /// `render asTreeDiagram;` -- how a view is drawn
    Render,
}

/// The membership an owned element is owned through.
///
/// The standard picks a metaclass by what the member is to its owner: a
/// declared role names it outright, a connector end gets an
/// `EndFeatureMembership`, a directed feature of a behavior is a
/// parameter, a trigger/guard/effect of a transition is a transition
/// feature, any other feature of a type sits behind a
/// `FeatureMembership`, and anything else behind an `OwningMembership`.
///
/// The model holds ownership directly and keeps the membership's own facts
/// on the member -- its visibility and its role, read through
/// [`Model::member_visibility`] and [`Model::member_role`] -- so whatever
/// needs the standard's view
/// -- an interchange writer, the constraint checker -- puts it back
/// together from here rather than each its own way.
pub fn membership_of(role: Role) -> ElementKind {
    // no catch-all: a role added to the model is a compile error here
    // until it says which membership the standard names for it
    match role {
        Role::Subject => ElementKind::SubjectMembership,
        Role::Actor => ElementKind::ActorMembership,
        Role::Stakeholder => ElementKind::StakeholderMembership,
        Role::Objective => ElementKind::ObjectiveMembership,
        Role::Variant => ElementKind::VariantMembership,
        Role::Return => ElementKind::ReturnParameterMembership,
        Role::Result => ElementKind::ResultExpressionMembership,
        Role::Entry | Role::Do | Role::Exit => ElementKind::StateSubactionMembership,
        Role::Assume | Role::Require => ElementKind::RequirementConstraintMembership,
        Role::Frame => ElementKind::FramedConcernMembership,
        Role::Verify => ElementKind::RequirementVerificationMembership,
        Role::Render => ElementKind::ViewRenderingMembership,
    }
}

/// The direction a membership fixes for what it owns, where it fixes
/// one.
///
/// `ParameterMembership::parameterDirection = FeatureDirectionKind::
/// _'in'` and `ReturnParameterMembership::parameterDirection =
/// FeatureDirectionKind::out`. A `subject`, an `actor`, a `stakeholder`
/// and a `return` are parameters of what owns them, and the notation
/// writes their direction nowhere: `input->first() = subjectParameter`
/// asks for a subject that is an input, and none of them was one.
pub fn parameter_direction(role: Role) -> Option<&'static str> {
    let membership = membership_of(role);
    if membership.is_a(ElementKind::ReturnParameterMembership) {
        Some("out")
    } else if membership.is_a(ElementKind::ParameterMembership) {
        Some("in")
    } else {
        None
    }
}

/// The metaclass of the membership that owns `owned`.
///
/// The notation writes almost none of them: a member declared inside a
/// namespace is owned through an `OwningMembership` and one declared as
/// a parameter through a `ParameterMembership`, and the text says so by
/// where it puts the member rather than by naming the relationship. The
/// declared role decides it where there is one; otherwise the owner's
/// own metaclass does.
pub fn membership_kind(model: &Model, owned: ElementId) -> ElementKind {
    if let Some(role) = model.member_role(owned) {
        return membership_of(role);
    }
    let owner_kind = match model.owner(owned) {
        Some(owner) => model.kind(owner),
        None => return ElementKind::OwningMembership,
    };
    // Not everything a type owns is a feature of it. KerML writes the
    // `[0..*]` of a type as `OwnedMultiplicity : OwningMembership` and a
    // `#Name` prefix as `PrefixMetadataMember : OwningMembership`, and a
    // metadata usage annotates what it is written on rather than being
    // part of it either way. That is what
    // `validateDefinitionVariationOwnedFeatureMembership` -- "a
    // variation owns no feature membership" -- says of `#Security enum
    // def C` and of `variation part x[1]`.
    //
    // The check is on `MetadataFeature`, which `MetadataUsage` specializes:
    // KerML's `#M class Tagged;` builds the former, and checked against the
    // SysML one only it came out a feature of the class it annotates.
    //
    // The bounds of a multiplicity are its members and not its features
    // either: `MultiplicityExpressionMember : OwningMembership`.
    if !model.kind(owned).is_a(ElementKind::Feature)
        || model.kind(owned).is_a(ElementKind::Multiplicity)
        || model.kind(owned).is_a(ElementKind::MetadataFeature)
        || !owner_kind.is_a(ElementKind::Type)
        || model.owning_member(owned)
        || is_bound_of(model, owned)
    {
        return ElementKind::OwningMembership;
    }
    // `ConnectorEndMember`, `FlowEndMember` and `SourceEndMember` are
    // each an `EndFeatureMembership`; the `end item a;` of a definition is
    // a member like any other, and so is the `end feature a;` of a
    // connector's body
    if model.flag(owned, "isEnd")
        && owner_kind.is_a(ElementKind::Connector)
        && !model.end_member(owned)
    {
        return ElementKind::EndFeatureMembership;
    }
    if transition_role(model, owned).is_some() {
        return ElementKind::TransitionFeatureMembership;
    }
    // What an expression hands over. `ArgumentMember : ParameterMembership
    // = ownedMemberParameter = Argument` and its kin are the only
    // productions that write one, and none of them writes a name --
    // `Argument : Feature = ownedRelationship += ArgumentValue`. A
    // `function f { in x; inout y; out z; }` writes its parameters as
    // `TypeBodyElement`s, which are ordinary feature memberships, and
    // `parameterDirection()` says a parameter membership's parameter is
    // always `in`: read the other way round, every `out` parameter in
    // the corpus would be one whose direction is not what its own
    // membership requires.
    //
    // An instantiation is what hands anything over: the `in :>> x;` of a
    // requirement, an expression too, is a member it declares. What a
    // constructor hands over is held by what it comes to: `ConstructorResult
    // : Feature = ArgumentList`.
    let constructed = || {
        let result = model.owner(owned)?;
        (model.member_role(result) == Some(Role::Return)
            && model.kind(model.owner(result)?) == ElementKind::ConstructorExpression)
            .then_some(())
    };
    if model.maybe(owned, "direction").is_some()
        && (owner_kind.is_a(ElementKind::InstantiationExpression) || constructed().is_some())
        && model.name(owned).is_none()
    {
        return ElementKind::ParameterMembership;
    }
    if is_node_parameter(model, owned, owner_kind) {
        return ElementKind::ParameterMembership;
    }
    ElementKind::FeatureMembership
}

/// Whether `owned` is a parameter an action node is handed where it is
/// written, rather than a feature declared in its body.
///
/// `PayloadParameterMember`, `NodeParameterMember`,
/// `ExpressionParameterMember`, `ActionBodyParameterMember` and
/// `EmptyParameterMember` are each a `ParameterMembership`, and the
/// standard library's own interchange file owns the payload and the
/// receiver of an accept, the target and the value of an assignment, the
/// condition and the body of a loop and the two inputs of a transition
/// through one. The builder stands each of them up with the direction
/// `in`; what an `if` or a loop writes in its braces is under the body
/// it is handed, so nothing else such a node owns has that direction,
/// and of the other nodes only the payload an accept names has a name.
fn is_node_parameter(model: &Model, owned: ElementId, owner_kind: ElementKind) -> bool {
    if model.maybe(owned, "direction") != Some(&Value::EnumLit("in")) {
        return false;
    }
    let structured = owner_kind.is_a(ElementKind::IfActionUsage)
        || owner_kind.is_a(ElementKind::LoopActionUsage);
    let handed = owner_kind.is_a(ElementKind::AcceptActionUsage)
        || owner_kind.is_a(ElementKind::SendActionUsage)
        || owner_kind.is_a(ElementKind::AssignmentActionUsage)
        || owner_kind.is_a(ElementKind::TerminateActionUsage)
        || owner_kind.is_a(ElementKind::TransitionUsage);
    let first = model
        .owner(owned)
        .is_some_and(|owner| model.owned(owner).first() == Some(&owned));
    structured || message_event(model, owned) || (handed && (model.name(owned).is_none() || first))
}

/// Whether `feature` is one of the two events a message runs between.
///
/// `MessageDeclaration = ... ( 'from' ownedRelationship +=
/// MessageEventMember 'to' ownedRelationship += MessageEventMember )?`,
/// with `MessageEventMember : ParameterMembership = ownedRelatedElement +=
/// MessageEvent` and `MessageEvent : EventOccurrenceUsage =
/// ownedRelationship += OwnedReferenceSubsetting`: `message m of T from a
/// to b;` is handed two events, each referring to what the notation
/// names, where `flow f of T from a to b;` has two ends. Name resolution
/// stands them up with the direction a parameter membership fixes and no
/// name; an `event occurrence` a flow's body declares has a place in the
/// text, and is a feature of the flow like any other.
pub fn message_event(model: &Model, feature: ElementId) -> bool {
    model.kind(feature) == ElementKind::EventOccurrenceUsage
        && model.maybe(feature, "direction") == Some(&Value::EnumLit("in"))
        && model.maybe(feature, "declaredName").is_none()
        && model
            .owner(feature)
            .is_some_and(|owner| model.kind(owner).is_a(ElementKind::FlowUsage))
}

/// Whether a member of a connector is one of the things it runs between:
/// an end, or an event of a message, which stands where a flow has one.
pub fn relates_through(model: &Model, member: ElementId) -> bool {
    model.flag(member, "isEnd") || message_event(model, member)
}

/// Whether `owned` is a bound of the multiplicity range that owns it.
fn is_bound_of(model: &Model, owned: ElementId) -> bool {
    // what this is asked of is owned, so it has an owner
    model.owner(owned).is_some_and(|range| {
        model.kind(range).is_a(ElementKind::MultiplicityRange)
            && ["bound", "lowerBound", "upperBound"]
                .iter()
                .any(|end| model.maybe(range, end) == Some(&Value::Ref(owned)))
    })
}

/// The cross feature an end feature owns, where the notation wrote one.
///
/// `ownedCrossFeature()` is "the first ownedMember of the Feature that is
/// a Feature, but not a Multiplicity or a MetadataFeature, and whose
/// owningMembership is not a FeatureMembership". The builder records which
/// those are -- the `[1]` of `end [1] part bead : TireBead;`, and a
/// `member feature` written in the end's body -- so a feature the end owns
/// as one of its own, `end feature b { feature c; }`, is not taken for one.
pub fn owned_cross_feature(model: &Model, end: ElementId) -> Option<ElementId> {
    if !model.flag(end, "isEnd") {
        return None;
    }
    model.owned(end).iter().copied().find(|&it| {
        model.kind(it).is_a(ElementKind::Feature)
            && !model.kind(it).is_a(ElementKind::Multiplicity)
            && !model.kind(it).is_a(ElementKind::MetadataFeature)
            && !membership_kind(model, it).is_a(ElementKind::FeatureMembership)
    })
}

/// The stretch of a statement one of the actions it carries is written
/// in, from the keyword that opens it: `accept` for a transition's
/// trigger, `do` for its effect.
///
/// `transition first a accept s via p do send x via q then b;` writes two
/// `via`s, and which action each belongs to is where it stands. Read off
/// the whole statement, a trigger with no `via` of its own took the one
/// the effect sends through.
pub fn clause(
    node: &sysml_syntax::SyntaxNode,
    opens: sysml_syntax::SyntaxKind,
) -> Option<sysml_syntax::TextRange> {
    use sysml_syntax::SyntaxKind::*;
    let mut parts = node
        .children_with_tokens()
        .skip_while(|part| part.kind() != opens);
    let start = parts.next()?.text_range().start();
    let end = parts
        .find(|part| {
            part.kind() != opens
                && matches!(
                    part.kind(),
                    IF_KW | DO_KW | THEN_KW | ELSE_KW | COND_EXPR | BODY
                )
        })
        .map_or(node.text_range().end(), |part| part.text_range().start());
    Some(sysml_syntax::TextRange::new(start, end))
}

/// The stretch of a transition its trigger is written in: the `accept`
/// before any `do`.
///
/// `transition first a do accept s then b;` accepts on its way across --
/// `EffectBehaviorUsage = ... | TransitionAcceptActionUsage` -- and waits
/// for nothing before it.
pub fn trigger_clause(node: &sysml_syntax::SyntaxNode) -> Option<sysml_syntax::TextRange> {
    use sysml_syntax::SyntaxKind::*;
    let first = node
        .children_with_tokens()
        .find(|part| matches!(part.kind(), ACCEPT_KW | DO_KW))?;
    (first.kind() == ACCEPT_KW)
        .then(|| clause(node, ACCEPT_KW))
        .flatten()
}

/// What an accept node waits for.
///
/// `deriveAcceptActionUsagePayloadParameter` -- "the payloadParameter of
/// an AcceptActionUsage is its first parameter" -- and a parameter is a
/// feature the node was handed, which is to say a directed one.
pub fn payload_parameter(model: &Model, accept: ElementId) -> Option<ElementId> {
    model
        .owned(accept)
        .iter()
        .copied()
        .find(|&child| model.maybe(child, "direction").is_some())
}

/// What a transition feature is to its transition -- the `kind` its
/// membership must state -- read off the references the transition stores.
pub fn transition_role(model: &Model, owned: ElementId) -> Option<&'static str> {
    let transition = model.owner(owned)?;
    if model.kind(transition) != ElementKind::TransitionUsage {
        return None;
    }
    let holds = |name: &str| match model.maybe(transition, name) {
        Some(Value::Ref(target)) => *target == owned,
        Some(Value::RefList(targets)) => targets.contains(&owned),
        _ => false,
    };
    if holds("triggerAction") {
        Some("trigger")
    } else if holds("guardExpression") {
        Some("guard")
    } else if holds("effectAction") {
        Some("effect")
    } else {
        None
    }
}

/// What an unnamed redefining usage redefines, so it can borrow the name.
///
/// `attribute :>> mass = 1200.0;` is written with no name of its own and
/// means the inherited `mass`; read as nameless it is dropped, and what
/// the model says a car's mass is goes unsaid.
pub fn redefined(model: &Model, usage: ElementId) -> Option<ElementId> {
    model.owned(usage).iter().copied().find_map(|child| {
        (model.kind(child) == ElementKind::Redefinition)
            .then(|| model.redefined_feature(child))
            .flatten()
    })
}

/// The text the builder kept of an expression it built as a tree: what
/// was written, off the textual representation beside it. A literal keeps
/// none, being all of what it says.
pub fn kept_text(model: &Model, expression: ElementId) -> Option<String> {
    model.owned(expression).iter().find_map(|&written| {
        (model.kind(written) == ElementKind::TextualRepresentation)
            .then(|| model.maybe(written, "body"))
            .flatten()?
            .as_str()
            .map(str::to_string)
    })
}

/// The written text of an expression element: the text kept beside it,
/// and a literal as the notation writes it.
///
/// A guard, a condition and the result of a body are each the expression
/// written, which may be a literal -- `while true { ... }` -- so whoever
/// reads one of them back as text reads it here.
pub fn expression_text(model: &Model, expression: ElementId) -> Option<String> {
    kept_text(model, expression).or_else(|| match model.maybe(expression, "value")? {
        Value::Int(int) => Some(int.to_string()),
        Value::Real(real) => Some(format!("{real:?}")),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::String(text) => Some(quoted(text)),
        _ => None,
    })
}

/// A string literal as the notation writes one: in double quotes, with
/// what KerML's `ESCAPE_SEQUENCE` spells escaped again.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// The trailing result expression of a calculation body, as written --
/// the last one wins, as the specification has it.
///
/// `ResultExpressionMember : ResultExpressionMembership = MemberPrefix
/// ownedRelatedElement += OwnedExpression`: the member is the expression
/// written, whatever kind of expression that is.
pub fn result_expression_text(model: &Model, element: ElementId) -> Option<String> {
    let mut text = None;
    for &child in model.owned(element) {
        if model.kind(child).is_a(ElementKind::Expression)
            && model.member_role(child) == Some(Role::Result)
        {
            if let Some(written) = expression_text(model, child) {
                text = Some(written);
            }
        }
    }
    text
}

/// The feature an expression that only names one refers to: the referent
/// of `x`, and what `x.u.v` chains to, which is `v`.
///
/// A dotted name is a `FeatureChainExpression` -- it refers to `x` and
/// chains through the rest -- and a reader that asks what a value *is*
/// where the whole of it is a name wants the feature the name ends at.
/// `targetFeature` is the member of the chain expression's first
/// membership that is no parameter's: the one feature it names, or the
/// chain it owns, whose last step is the feature reached
/// (`deriveFeatureFeatureTarget`).
pub fn referent_of(model: &Model, expression: ElementId) -> Option<ElementId> {
    match model.kind(expression) {
        ElementKind::FeatureReferenceExpression => {
            model.maybe(expression, "referent").and_then(Value::as_id)
        }
        ElementKind::FeatureChainExpression => {
            model
                .owned(expression)
                .iter()
                .find_map(|&member| match model.kind(member) {
                    ElementKind::Membership => {
                        model.maybe(member, "memberElement").and_then(Value::as_id)
                    }
                    ElementKind::Feature if model.owning_member(member) => {
                        model.chaining_feature(member).last().copied()
                    }
                    _ => None,
                })
        }
        _ => None,
    }
}

/// The `= value` a usage declared: a literal as the model holds it, or
/// anything else as the model wrote it.
#[derive(Clone, Debug, PartialEq)]
pub enum Declared {
    /// A value the builder evaluated.
    Literal(Literal),
    /// An expression it did not, as text.
    Text(String),
}

/// The four kinds of literal a declaration can hold. Narrower than
/// [`Value`] on purpose: a reader matching on this has no fifth arm to
/// write for a reference, and so no branch that can never run.
#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    /// `1.5`
    Real(f64),
    /// `3`
    Int(i64),
    /// `true`
    Bool(bool),
    /// `"text"`
    String(String),
}

/// The `= value` clause of a usage, where one was written.
pub fn declared_value(model: &Model, usage: ElementId) -> Option<Declared> {
    let membership = model
        .owned(usage)
        .iter()
        .copied()
        .find(|&child| model.kind(child) == ElementKind::FeatureValue)?;
    let expression = model.maybe(membership, "value")?.as_id()?;
    match literal_of(model, expression) {
        Some(literal) => Some(Declared::Literal(literal)),
        None => expression_text(model, expression).map(Declared::Text),
    }
}

/// The literal an expression is, or is the negation of.
///
/// `-2` is an `OperatorExpression` whose operator is `-` and whose one
/// argument is the `LiteralInteger` 2 -- the grammar has no negative
/// literal -- and whoever wants the number it stands for wants -2. So the
/// unary minus over a number is folded here, once, for every reader.
pub fn literal_of(model: &Model, expression: ElementId) -> Option<Literal> {
    match model.maybe(expression, "value") {
        Some(Value::Real(real)) => return Some(Literal::Real(*real)),
        Some(Value::Int(int)) => return Some(Literal::Int(*int)),
        Some(Value::Bool(flag)) => return Some(Literal::Bool(*flag)),
        Some(Value::String(text)) => return Some(Literal::String(text.clone())),
        _ => {}
    }
    if model.kind(expression) != ElementKind::OperatorExpression
        || model.maybe(expression, "operator").and_then(Value::as_str) != Some("-")
    {
        return None;
    }
    let mut arguments = model
        .owned(expression)
        .iter()
        .filter(|&&it| model.maybe(it, "direction") == Some(&Value::EnumLit("in")))
        .map(|&parameter| {
            model
                .owned(parameter)
                .iter()
                .filter(|&&it| model.kind(it) == ElementKind::FeatureValue)
                .find_map(|&it| model.maybe(it, "value")?.as_id())
        });
    let (Some(Some(only)), None) = (arguments.next(), arguments.next()) else {
        return None;
    };
    match literal_of(model, only)? {
        Literal::Int(int) => Some(Literal::Int(int.checked_neg()?)),
        Literal::Real(real) => Some(Literal::Real(-real)),
        _ => None,
    }
}

/// One end of a declared multiplicity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
    /// A literal integer.
    Exactly(i64),
    /// `*`.
    Many,
    /// Written as something this cannot put a number to: `[n]`, naming
    /// a feature.
    Unknown,
}

/// A multiplicity as the model wrote it: `[4]` is a `bound` on its own,
/// `[0..*]` a `lower` and an `upper`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Multiplicity {
    /// The one bound of `[n]`, which is both ends at once.
    pub bound: Option<Bound>,
    /// The lower end of `[a..b]`.
    pub lower: Option<Bound>,
    /// The upper end.
    pub upper: Option<Bound>,
}

/// Whether a feature is named after what it references, where it declares
/// no name: SysML's `namingFeature()` for a variant (`Usage`), a perform
/// (`PerformActionUsage`), and a constraint held by a
/// `RequirementConstraintMembership` (`ConstraintUsage`) -- which is
/// what a requirement assumes, requires, frames or verifies. KerML's
/// names a feature after what it redefines alone.
pub fn named_by_reference(model: &Model, feature: ElementId) -> bool {
    let held_by = model.member_role(feature).map(membership_of);
    let kind = model.kind(feature);
    held_by == Some(ElementKind::VariantMembership)
        || kind.is_a(ElementKind::PerformActionUsage)
        || kind.is_a(ElementKind::ConstraintUsage)
            && held_by.is_some_and(|it| it.is_a(ElementKind::RequirementConstraintMembership))
}

/// The declared multiplicity of a usage, or nothing where none was
/// written -- which the specification reads as what the usage subsets or
/// redefines has, or as one of the thing where it names neither (SysML
/// 7.6.3).
///
/// Every generator asks this; walking it separately in each would
/// decide differently what a bound that is not a literal means. It is
/// read once here and interpreted by whoever asks.
pub fn declared_multiplicity(model: &Model, usage: ElementId) -> Option<Multiplicity> {
    let Some(Value::Ref(range)) = model.get(usage, "multiplicity") else {
        return None;
    };
    let end = |name: &str| -> Option<Bound> {
        let Some(Value::Ref(bound)) = model.maybe(*range, name) else {
            return None;
        };
        if model.kind(*bound) == ElementKind::LiteralInfinity {
            return Some(Bound::Many);
        }
        match model.maybe(*bound, "value") {
            Some(Value::Int(int)) => Some(Bound::Exactly(*int)),
            _ => Some(Bound::Unknown),
        }
    };
    Some(Multiplicity {
        bound: end("bound"),
        lower: end("lowerBound"),
        upper: end("upperBound"),
    })
}

/// The standard library primitive that goes by this name, where one
/// does. One list, so that what a type bottoms out in cannot be a
/// primitive to one reader and a record to another.
pub fn primitive(name: &str) -> Option<&'static str> {
    Some(match name {
        "Real" => "Real",
        "Integer" => "Integer",
        "Natural" => "Natural",
        "Positive" => "Positive",
        "Boolean" => "Boolean",
        "String" => "String",
        _ => return None,
    })
}

/// The standard library primitive `ty` is, or specializes: the one of
/// [`primitive`]'s names that `ScalarValues` declares.
///
/// By name alone, a model's own `Q::Real` with a real and an imaginary
/// part was a `f64`, and a `part def String` the primitive string --
/// what decides it is which package declares it. And `attribute def Kg
/// :> Real;` is a `Real` as much as `Real` is, which reading the type's
/// own name missed.
pub fn library_primitive(model: &Model, ty: ElementId) -> Option<&'static str> {
    let mut seen = std::collections::HashSet::new();
    let mut queue = std::collections::VecDeque::from([ty]);
    while let Some(next) = queue.pop_front() {
        if !seen.insert(next) {
            continue;
        }
        let declared_by_the_library = model.owner(next).is_some_and(|package| {
            model.name(package) == Some("ScalarValues")
                && model
                    .owner(package)
                    .is_none_or(|root| model.owner(root).is_none())
        });
        if let Some(found) = model.name(next).and_then(primitive) {
            if declared_by_the_library {
                return Some(found);
            }
        }
        for &owned in model.owned(next) {
            if model.kind(owned).is_a(ElementKind::Specialization) {
                queue.extend(
                    model
                        .maybe(owned, "superclassifier")
                        .or_else(|| model.maybe(owned, "general"))
                        .and_then(Value::as_id),
                );
            }
        }
    }
    None
}

/// What a connector end reaches, in the order it reaches it.
///
/// An end refers to what it relates through an owned `ReferenceSubsetting`:
/// to the feature it names, or -- `connect w.hub to a.mount` -- to a chain
/// the subsetting owns, whose steps are the path. A model read from
/// elsewhere may hold the steps on the end itself.
pub fn end_reaches(model: &Model, end: ElementId) -> Vec<ElementId> {
    let mut reached = match model.maybe(end, "chainingFeature") {
        Some(Value::RefList(chain)) => chain.clone(),
        _ => model
            .owned(end)
            .iter()
            .filter(|&&child| model.kind(child) == ElementKind::ReferenceSubsetting)
            .filter_map(|&child| {
                let referenced = model.get(child, "referencedFeature")?.as_id()?;
                Some((child, referenced))
            })
            .flat_map(
                |(child, referenced)| match model.maybe(referenced, "chainingFeature") {
                    Some(Value::RefList(chain)) if model.owner(referenced) == Some(child) => {
                        chain.clone()
                    }
                    _ => vec![referenced],
                },
            )
            .collect(),
    };
    // A flow end keeps the path to what it relates and the feature that
    // flows through it apart -- `FlowEnd = ( OwnedReferenceSubsetting
    // '.' )? FlowFeatureMember` -- and the notation wrote them as one
    // name, which is what a reader of an end wants back. What flows is a
    // `Feature` in KerML and a `ReferenceUsage` in SysML, and the range
    // counting the end one is a feature too.
    if model.kind(end) == ElementKind::FlowEnd {
        reached.extend(
            model
                .owned(end)
                .iter()
                .filter(|&&child| {
                    model.kind(child).is_a(ElementKind::Feature)
                        && !model.kind(child).is_a(ElementKind::Multiplicity)
                })
                .flat_map(|&child| model.owned(child))
                .filter(|&&it| model.kind(it) == ElementKind::Redefinition)
                .filter_map(|&it| model.maybe(it, "redefinedFeature")?.as_id()),
        );
    }
    reached
}

pub use build::BUILT_FLAGS;
pub use build::{build_into, build_model, structured_node, Built};
pub use generated::{
    ElementKind, EnumType, FeatureMeta, FeatureType, Operation, PrimitiveType, Rule, DERIVATIONS,
    OPERATIONS, RULES,
};

/// Whether a value has the shape the metamodel gives a property.
///
/// A primitive property holds a value of that primitive type and an
/// enumerated one the literal it names. A property whose type is a class
/// holds a reference either way -- a list only where the metamodel gives
/// it an upper bound above one, though a single reference stands for a
/// list of one and every reader takes it as such.
fn fits(meta: &FeatureMeta, value: &Value) -> bool {
    match (meta.ty, value) {
        (FeatureType::Data(PrimitiveType::Boolean), Value::Bool(_)) => true,
        (
            FeatureType::Data(PrimitiveType::Integer | PrimitiveType::UnlimitedNatural),
            Value::Int(_),
        ) => true,
        (FeatureType::Data(PrimitiveType::Real), Value::Real(_)) => true,
        (FeatureType::Data(PrimitiveType::String), Value::String(_)) => true,
        (FeatureType::Enumeration(_), Value::EnumLit(_)) => true,
        (FeatureType::Class(_), Value::Ref(_)) => true,
        (FeatureType::Class(_), Value::RefList(_)) => meta.many,
        _ => false,
    }
}

/// Identifies an element within one [`Model`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ElementId(u32);

impl ElementId {
    /// Its place in the arena that issued it, for a caller keeping a
    /// table alongside the model.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// A property value on an element.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// A `Boolean`.
    Bool(bool),
    /// An `Integer`, or an `UnlimitedNatural` that is not `*`.
    Int(i64),
    /// A `Real`.
    Real(f64),
    /// A `String`.
    String(String),
    /// A literal of one of the metamodel enumerations (e.g. `"private"`).
    EnumLit(&'static str),
    /// One other element.
    Ref(ElementId),
    /// Any number of other elements, in the order the model holds them.
    RefList(Vec<ElementId>),
}

impl Value {
    /// The text of a value that is text: a `String` or an enumeration
    /// literal, and nothing for anything else.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            Value::EnumLit(s) => Some(s),
            _ => None,
        }
    }

    /// The truth value, if this is one.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(it) => Some(*it),
            _ => None,
        }
    }

    /// The integer, if this is one.
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(it) => Some(*it),
            _ => None,
        }
    }

    /// The real number, if this is one.
    pub fn as_real(&self) -> Option<f64> {
        match self {
            Value::Real(it) => Some(*it),
            _ => None,
        }
    }

    /// The element a single reference points at.
    pub fn as_id(&self) -> Option<ElementId> {
        match self {
            Value::Ref(id) => Some(*id),
            _ => None,
        }
    }

    /// The elements a multi-valued reference points at.
    pub fn as_ids(&self) -> Option<&[ElementId]> {
        match self {
            Value::RefList(ids) => Some(ids),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
struct ElementData {
    kind: ElementKind,
    owner: Option<ElementId>,
    owned: Vec<ElementId>,
    props: Vec<(&'static str, Value)>,
    /// What the membership owning this element says, when it says anything.
    ///
    /// The model holds ownership directly; the standard holds it through a
    /// `Membership` that can carry a visibility and be of a more specific
    /// metaclass. Both halves of that information live here, on the owned
    /// element, so a serializer can put the membership back together.
    membership: MemberSide,
    /// Whether the declaration wrote `ref`. See [`Model::written_ref`].
    wrote_ref: bool,
}

/// The membership-borne facts about one owned element.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct MemberSide {
    /// What the member was declared with; `None` is nothing written.
    visibility: Option<Vis>,
    /// The syntactic role that picks the membership's metaclass, when
    /// the member was declared in one. See [`Role`] for the roles.
    role: Option<Role>,
    /// Whether the notation owns this feature through a plain
    /// `OwningMembership` although its owner is a type. See
    /// [`Model::set_owning_member`].
    owning: bool,
    /// Whether this end was declared with `end` among its owner's members
    /// rather than in a connector's list of ends. See
    /// [`Model::set_end_member`].
    end_member: bool,
}

/// Arena holding every element of one model.
#[derive(Clone, Debug, Default)]
pub struct Model {
    elements: Vec<ElementData>,
}

impl Model {
    /// An empty model, holding no elements at all.
    pub fn new() -> Model {
        Model::default()
    }

    /// Add an element of `kind`, owned by nothing and holding no
    /// properties yet, and answer the id it was given.
    pub fn create(&mut self, kind: ElementKind) -> ElementId {
        let id = ElementId(u32::try_from(self.elements.len()).expect("model too large"));
        self.elements.push(ElementData {
            kind,
            owner: None,
            owned: Vec::new(),
            props: Vec::new(),
            membership: MemberSide::default(),
            wrote_ref: false,
        });
        id
    }

    /// How many elements it holds.
    pub fn len(&self) -> usize {
        self.elements.len()
    }

    /// Record the visibility written for the membership owning `id`.
    ///
    /// `public` is the default for a member, so writing it says nothing
    /// new -- but the source did write it, and an interchange that says
    /// so writes what the author wrote.
    pub fn set_member_visibility(&mut self, id: ElementId, visibility: Vis) {
        self.elements[id.index()].membership.visibility = Some(visibility);
    }

    /// The visibility of the membership owning `id`, when one was declared.
    pub fn member_visibility(&self, id: ElementId) -> Option<Vis> {
        self.elements[id.index()].membership.visibility
    }

    /// Record the syntactic role `id` was declared in, which decides the
    /// metaclass of the membership owning it. See [`Role`].
    pub fn set_member_role(&mut self, id: ElementId, role: Role) {
        self.elements[id.index()].membership.role = Some(role);
    }

    /// The declared role of `id`, when it has one.
    pub fn member_role(&self, id: ElementId) -> Option<Role> {
        self.elements[id.index()].membership.role
    }

    /// Record that `id` is a member of its owner without being one of its
    /// features: owned through a plain `OwningMembership`.
    ///
    /// A type owns most of the features written in it through a
    /// `FeatureMembership`, and the shape of the model says which ones it
    /// does not -- a multiplicity, a metadata annotation, a bound. Two
    /// productions say so with nothing the shape keeps: `TypeFeatureMember
    /// : OwningMembership = MemberPrefix 'member' FeatureElement`, and
    /// `OwnedCrossFeatureMember : OwningMembership`, the `[0..1]` of
    /// `end b2[0..1] feature b`. Which is why it is recorded rather than
    /// worked out, as the role is.
    pub fn set_owning_member(&mut self, id: ElementId) {
        self.elements[id.index()].membership.owning = true;
    }

    /// Whether `id` was declared a member and not a feature of its owner.
    /// See [`Model::set_owning_member`].
    pub fn owning_member(&self, id: ElementId) -> bool {
        self.elements[id.index()].membership.owning
    }

    /// Record that the end `id` was declared with `end` among the members
    /// of its owner, and not in a connector's list of ends.
    ///
    /// `ConnectorEndMember : EndFeatureMembership` is what `from a to b`
    /// and `(a, b)` write. An end declared in the body, `connector l {
    /// end feature a; }`, is any other member: `OwnedFeatureMember :
    /// FeatureMembership = MemberPrefix ownedRelatedElement +=
    /// FeatureElement`, as the reference implementation's library files
    /// have `Transfers::FlowTransfer::sourceOutputLink`. A connector owns
    /// ends of both kinds, and nothing in the shape of either says which.
    pub fn set_end_member(&mut self, id: ElementId) {
        self.elements[id.index()].membership.end_member = true;
    }

    /// Whether the end `id` was declared among its owner's members. See
    /// [`Model::set_end_member`].
    pub fn end_member(&self, id: ElementId) -> bool {
        self.elements[id.index()].membership.end_member
    }

    /// Record that the declaration of `id` wrote the `ref` keyword.
    /// See [`Model::written_ref`].
    pub fn set_written_ref(&mut self, id: ElementId) {
        self.elements[id.index()].wrote_ref = true;
    }

    /// Whether the declaration of `id` wrote `ref`.
    ///
    /// `RefPrefix = ... ( isReference ?= 'ref' )?` sets a property the
    /// metamodel derives -- `isReference = not isComposite` -- and the
    /// rules that make a usage referential whatever it wrote
    /// (`validateUsageIsReferential`: a directed usage, an end, one with
    /// no featuring type) make the keyword unrecoverable from the model:
    /// `ref part r1 : Car;` and `part myCar : Car;` in a package are both
    /// referential. The notation still tells them apart, so what was
    /// written is kept here, beside the model and not in it: it is no
    /// property of any metaclass and no interchange document has it.
    pub fn written_ref(&self, id: ElementId) -> bool {
        self.elements[id.index()].wrote_ref
    }

    /// Whether it holds none.
    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }

    /// Every element, in the order they were created.
    pub fn ids(&self) -> impl Iterator<Item = ElementId> + '_ {
        (0..self.elements.len() as u32).map(ElementId)
    }

    /// The metaclass `id` is of.
    pub fn kind(&self, id: ElementId) -> ElementKind {
        self.elements[id.index()].kind
    }

    /// What owns `id`, or nothing where it is a root.
    pub fn owner(&self, id: ElementId) -> Option<ElementId> {
        self.elements[id.index()].owner
    }

    /// What `id` owns, in the order it was given them.
    pub fn owned(&self, id: ElementId) -> &[ElementId] {
        &self.elements[id.index()].owned
    }

    /// Make `child` an owned element of `parent` (removing any prior owner).
    ///
    /// Ownership is a tree. An element made to own itself, or one of its
    /// own ancestors, would send every walk of that tree round for ever,
    /// so closing such a loop is refused here, at the one place that
    /// writes ownership, rather than guarded against by every reader.
    /// What builds a model from foreign data checks for it first.
    pub fn add_owned(&mut self, parent: ElementId, child: ElementId) {
        let mut ancestor = Some(parent);
        while let Some(id) = ancestor {
            assert!(
                id != child,
                "{child:?} would own {parent:?}, which is itself or one of its own ancestors"
            );
            ancestor = self.owner(id);
        }
        if let Some(old) = self.elements[child.index()].owner {
            self.elements[old.index()].owned.retain(|c| *c != child);
        }
        self.elements[child.index()].owner = Some(parent);
        self.elements[parent.index()].owned.push(child);
    }

    /// Put the listed children of `parent` in the order given, within
    /// the places they already hold among what it owns.
    ///
    /// What an element owns is in the order it was given it, and that
    /// order is the model's: `connectorEnd->at(1)` is the end a connector
    /// runs from. Two passes give a connector its ends -- the builder
    /// the ones the source declared, resolution the ones it only named
    /// -- so the order they arrive in is not the order they were written
    /// in, and whoever knows that order says it here. Everything not
    /// listed stays where it is; an element listed that `parent` does
    /// not own is passed over.
    pub fn reorder_owned(&mut self, parent: ElementId, order: &[ElementId]) {
        let owned = &mut self.elements[parent.index()].owned;
        let mut listed: Vec<ElementId> = Vec::new();
        for &child in order {
            if owned.contains(&child) && !listed.contains(&child) {
                listed.push(child);
            }
        }
        let mut next = listed.iter().copied();
        for slot in owned.iter_mut().filter(|slot| listed.contains(slot)) {
            *slot = next.next().expect("as many places as children listed");
        }
    }

    /// Set a property. The name is validated against the metamodel; setting
    /// a property the metaclass does not have is an error.
    ///
    /// So is a value of the wrong shape, where the assertions are on: the
    /// metamodel says what each property holds, and without the check
    /// `set(part, "isAbstract", Value::String("yes"))` would be accepted and
    /// written back out as a string where every reader expects a boolean.
    pub fn set(&mut self, id: ElementId, prop: &str, value: Value) -> &mut Model {
        let kind = self.kind(id);
        let meta = kind
            .feature(prop)
            .unwrap_or_else(|| panic!("{:?} has no property `{prop}`", kind));
        debug_assert!(
            fits(meta, &value),
            "{kind:?}::{prop} holds {meta:?}, not {value:?}"
        );
        let data = &mut self.elements[id.index()];
        if let Some(slot) = data.props.iter_mut().find(|(n, _)| *n == meta.name) {
            slot.1 = value;
        } else {
            data.props.push((meta.name, value));
        }
        self
    }

    /// Read a property the metaclass declares.
    ///
    /// The name is checked against the metamodel, as [`Model::set`] checks it,
    /// and for the same reason: `set` has always refused a property the
    /// metaclass does not have, so every writer guards itself, while `get`
    /// answered `None` and no reader did -- which made a misspelled name an
    /// element that quietly has no such property. `None` here means the model
    /// does not say.
    ///
    /// A flag that may not apply to this metaclass is [`Model::flag`]'s
    /// question.
    pub fn get(&self, id: ElementId, prop: &str) -> Option<&Value> {
        let kind = self.kind(id);
        debug_assert!(
            kind.feature(prop).is_some(),
            "{kind:?} has no property `{prop}`"
        );
        self.elements[id.index()]
            .props
            .iter()
            .find(|(n, _)| *n == prop)
            .map(|(_, v)| v)
    }

    /// A property this metaclass may not have at all.
    ///
    /// `None` both when the model does not say and when there is nothing for
    /// it to say -- a fair question wherever one walk meets several
    /// metaclasses. What a transition triggers on, asked of every element that
    /// might be a transition, is not a misspelling when the element turns out
    /// to be an accept node.
    ///
    /// [`get`] refuses that question, because there it cannot be told from a
    /// name that is simply wrong. Here it is the question.
    ///
    /// [`get`]: Model::get
    ///
    /// What an element holds, its metaclass declares: [`set`] is the only
    /// writer and refuses anything else, and an element keeps the metaclass
    /// it was made with. So a property held is a property declared, and one
    /// not held answers `None` whether it is declared or not -- which is
    /// read off the element, without asking the metaclass.
    ///
    /// [`set`]: Model::set
    pub fn maybe(&self, id: ElementId, prop: &str) -> Option<&Value> {
        self.elements[id.index()]
            .props
            .iter()
            .find(|(n, _)| *n == prop)
            .map(|(_, v)| v)
    }

    /// A declared flag, where the model says so.
    ///
    /// False both when the flag is not set and when the metaclass has no
    /// such flag at all: `isEnd` of a package is not a lie, since a
    /// package is not an end.
    pub fn flag(&self, id: ElementId, prop: &str) -> bool {
        self.maybe(id, prop) == Some(&Value::Bool(true))
    }

    /// The same, with the answer the specification gives where the source said
    /// nothing.
    ///
    /// [`flag`] reads what the model holds, and holding nothing is not the
    /// same as being false: this builder writes every flag in [`BUILT_FLAGS`]
    /// wherever a declaration carries it, so one of those missing is a
    /// declaration that said nothing -- and the metamodel's default is then
    /// the answer. `attribute label : String;` is unique, and nothing in the
    /// text says so.
    ///
    /// Any other property missing is this builder not building it, which says
    /// nothing about the model.
    ///
    /// [`flag`]: Model::flag
    pub fn declared_flag(&self, id: ElementId, prop: &str) -> bool {
        match self.maybe(id, prop) {
            Some(Value::Bool(flag)) => *flag,
            _ => {
                BUILT_FLAGS.contains(&prop)
                    && self
                        .kind(id)
                        .feature(prop)
                        .and_then(|meta| meta.default)
                        .unwrap_or(false)
            }
        }
    }

    /// The properties written on `id`, in the order they were set.
    ///
    /// Only what a model states: a derived property is worked out from
    /// the rest of the model rather than held, and `FeatureMeta::derived`
    /// says which those are.
    pub fn props(&self, id: ElementId) -> impl Iterator<Item = (&'static str, &Value)> {
        self.elements[id.index()].props.iter().map(|(n, v)| (*n, v))
    }

    /// What a feature is typed by, in the order the typings were
    /// written.
    ///
    /// A typing is not a property on the feature: parsing reifies each
    /// one as an owned [`ElementKind::FeatureTyping`] -- or the
    /// [`ElementKind::ConjugatedPortTyping`] that specializes it, for
    /// `port p : ~PD;` -- whose `type` is filled in once the name
    /// resolves, which is where every reader of a type has to look. A typing that never resolved is skipped, so
    /// this yields fewer answers than the model wrote.
    pub fn types_of(&self, feature: ElementId) -> impl Iterator<Item = ElementId> + '_ {
        self.owned(feature)
            .iter()
            .filter(|&&child| self.kind(child).is_a(ElementKind::FeatureTyping))
            .filter_map(|&child| self.get(child, "type").and_then(Value::as_id))
    }

    /// The first of [`Model::types_of`], which is the only one for
    /// every feature that names a single type.
    pub fn type_of(&self, feature: ElementId) -> Option<ElementId> {
        self.types_of(feature).next()
    }

    /// `declaredName`, the primary name of an element (if any).
    pub fn name(&self, id: ElementId) -> Option<&str> {
        self.get(id, "declaredName").and_then(Value::as_str)
    }

    /// The name an element answers to.
    ///
    /// Its `declaredName`; or, for a feature that declares neither a name nor
    /// a short name, the name of the feature it is named after -- KerML's
    /// `effectiveName()`, by which `attribute :>> mass;` is a feature named
    /// `mass`. Declaring only a short name is still declaring. The rule
    /// follows a chain of borrowed names to the one that finally declares
    /// something, and a chain that comes back round names nothing.
    ///
    /// KerML names a feature after what it redefines; SysML adds what it
    /// references, for a variant, a requirement's `assume`/`require` (and
    /// what it frames or verifies), and a `perform`. Those cases and no
    /// other reference subsetting.
    ///
    /// It reads the reified `Redefinition` and `ReferenceSubsetting`, so it
    /// answers only once those are resolved. The interchange, the diagram and
    /// the Rust generator each kept a copy of this rule, and no two agreed on
    /// the reference case.
    pub fn effective_name(&self, id: ElementId) -> Option<&str> {
        self.named_after(id, "declaredName")
    }

    /// [`Model::effective_name`], for the short name.
    pub fn effective_short_name(&self, id: ElementId) -> Option<&str> {
        self.named_after(id, "declaredShortName")
    }

    /// The element whose declaration [`Model::effective_name`] reads: `id`
    /// itself where it declares a name, and otherwise the far end of the
    /// chain of features it borrows one along.
    ///
    /// What renames a feature has to reach this one. `part :>> component;`
    /// declares no name of its own, so there is nothing in it to rewrite:
    /// an edit that treated it as the declaration would replace the whole
    /// line with the new name.
    pub fn naming_element(&self, id: ElementId) -> Option<ElementId> {
        let mut at = id;
        let mut visited = std::collections::HashSet::new();
        loop {
            // one that declared either name is named, and borrows nothing
            let declares = ["declaredName", "declaredShortName"]
                .iter()
                .any(|declared| self.maybe(at, declared).is_some());
            if declares {
                return Some(at);
            }
            if !visited.insert(at) {
                return None;
            }
            // a feature chain is named by the last feature it runs through:
            // `perform a.b;` borrows the name `b`
            if let Some(&last) = match self.maybe(at, "chainingFeature") {
                Some(Value::RefList(chain)) => chain.last(),
                _ => None,
            } {
                at = last;
                continue;
            }
            // A satisfaction is the exception that has to be made: no
            // `namingFeature()` the standard states reaches it --
            // `ConstraintUsage::namingFeature` names a constraint after
            // what it refers to only under a
            // `RequirementConstraintMembership` -- and a `satisfy spec
            // by v;` that answered to `spec` was brought in beside the
            // requirement itself by every `import P::**` over it.
            // `Feature::namingFeature()` is of a feature, by what it
            // redefines itself: `redefinition b redefines a;` in a package
            // names neither the package nor `b`
            if !self.kind(at).is_a(ElementKind::Feature) {
                return None;
            }
            // and by what it references only where SysML says so: a
            // variant (`Usage::namingFeature`), a perform
            // (`PerformActionUsage`), and a constraint a requirement
            // assumes, requires, frames or verifies
            // (`ConstraintUsage`, under a `RequirementConstraintMembership`)
            // -- not the unnamed end of `connector (x, c ::> b);`
            let referenced_names = named_by_reference(self, at);
            let of = at;
            at = self.owned(at).iter().find_map(|&rel| {
                let (target, specific) = match self.kind(rel) {
                    ElementKind::Redefinition => ("redefinedFeature", "redefiningFeature"),
                    ElementKind::ReferenceSubsetting if referenced_names => {
                        ("referencedFeature", "referencingFeature")
                    }
                    _ => return None,
                };
                if self
                    .maybe(rel, specific)
                    .and_then(Value::as_id)
                    .is_some_and(|it| it != of)
                {
                    return None;
                }
                self.maybe(rel, target).and_then(Value::as_id)
            })?;
        }
    }

    fn named_after(&self, id: ElementId, prop: &str) -> Option<&str> {
        let names = self.naming_element(id)?;
        self.maybe(names, prop).and_then(Value::as_str)
    }

    /// Depth-first traversal of the ownership tree from `root`.
    pub fn descendants(&self, root: ElementId) -> Vec<ElementId> {
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            out.push(id);
            stack.extend(self.owned(id).iter().rev().copied());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn children_are_put_in_the_order_given_where_they_already_stand() {
        // `connect a to x ::> b;` -- the builder stands `x` up and
        // resolution `a` after it, and the connector runs from `a`
        let mut model = Model::new();
        let owner = model.create(ElementKind::ConnectionUsage);
        let stranger = model.create(ElementKind::ReferenceUsage);
        let [first, between, second, last] = [(); 4].map(|()| {
            let child = model.create(ElementKind::ReferenceUsage);
            model.add_owned(owner, child);
            child
        });
        // what is not listed keeps its place, and so do the places the
        // listed ones are put in; naming one twice, or one that is not
        // owned here, changes nothing
        model.reorder_owned(owner, &[last, stranger, first, last, second]);
        assert_eq!(model.owned(owner), [last, between, first, second]);
        assert_eq!(model.owner(stranger), None);
    }

    #[test]
    fn kind_hierarchy() {
        use ElementKind::*;
        assert!(PartDefinition.is_a(ItemDefinition));
        assert!(PartDefinition.is_a(Classifier));
        assert!(PartDefinition.is_a(Element));
        assert!(!Classifier.is_a(PartDefinition));
        assert!(PartUsage.is_a(Usage));
        assert!(PartUsage.is_a(Feature));
        assert!(Element.is_abstract());
        assert_eq!(
            ElementKind::from_name("PartDefinition"),
            Some(PartDefinition)
        );
    }

    #[test]
    fn feature_metadata() {
        use ElementKind::*;
        let f = Element.feature("declaredName").unwrap();
        assert_eq!(f.ty, FeatureType::Data(PrimitiveType::String));
        assert!(!f.many);
        // inherited lookup
        assert!(PartDefinition.feature("declaredName").is_some());
        // memberships are containments of relationships
        let f = Namespace.feature("ownedMembership").unwrap();
        assert!(f.many);
        assert!(f.derived);
    }

    #[test]
    fn a_type_is_read_off_the_typing_that_resolved() {
        let mut model = Model::new();
        let part = model.create(ElementKind::PartUsage);
        let definition = model.create(ElementKind::PartDefinition);
        assert_eq!(model.type_of(part), None);

        // a typing whose name never resolved has no answer to give
        let unresolved = model.create(ElementKind::FeatureTyping);
        model.add_owned(part, unresolved);
        assert_eq!(model.type_of(part), None);

        let typing = model.create(ElementKind::FeatureTyping);
        model.set(typing, "type", Value::Ref(definition));
        model.add_owned(part, typing);
        assert_eq!(model.type_of(part), Some(definition));
        assert_eq!(model.types_of(part).count(), 1);

        // only a reference names an element
        assert_eq!(Value::Ref(definition).as_id(), Some(definition));
        assert_eq!(Value::Bool(true).as_id(), None);
        assert_eq!(
            Value::RefList(vec![definition]).as_ids(),
            Some([definition].as_slice())
        );
        assert_eq!(Value::Ref(definition).as_ids(), None);
    }

    #[test]
    fn arena_ownership() {
        let mut model = Model::new();
        let pkg = model.create(ElementKind::Package);
        let part = model.create(ElementKind::PartDefinition);
        model.add_owned(pkg, part);
        model.set(part, "declaredName", Value::String("Vehicle".into()));
        model.set(part, "isAbstract", Value::Bool(true));

        assert_eq!(model.owner(part), Some(pkg));
        assert_eq!(model.owned(pkg), &[part]);
        assert_eq!(model.name(part), Some("Vehicle"));
        assert_eq!(model.descendants(pkg).len(), 2);
    }

    /// `maybe` reads a property off the element without asking its
    /// metaclass whether it has one. It answers what asking first
    /// answers: of every element of a model built from text, for every
    /// property any metaclass declares and for one none does.
    #[test]
    fn a_property_that_may_not_be_there_is_read_as_if_the_metaclass_were_asked() {
        let parse = sysml_syntax::parse(
            "package P { private import Q::*; part def Wheel { attribute size : Size = 1; }
               abstract part def Car :> Vehicle { in ref part wheel[4] : Wheel redefines w; }
               connection def Link { end part a : Car; end part b : Car; }
               state def S { entry; state on; transition first on accept Go then on; } }",
        );
        let (model, _) = build_model(&parse);
        let mut names: Vec<&str> = generated::ELEMENT_KINDS
            .iter()
            .flat_map(|kind| kind.own_features().iter().map(|it| it.name))
            .collect();
        names.sort_unstable();
        names.dedup();
        names.push("definitelyNotAProperty");
        let mut held = 0;
        for id in model.ids() {
            for name in &names {
                let declared = model.kind(id).feature(name);
                let asked = declared.and_then(|_| model.get(id, name));
                assert_eq!(model.maybe(id, name), asked, "{:?}.{name}", model.kind(id));
                held += usize::from(asked.is_some());
            }
        }
        // not vacuous: the names, the flags, the directions, the values
        let elements = model.len();
        assert!(
            elements > 20 && held > 30,
            "{elements} elements, {held} held"
        );
    }

    /// A value answers as what it is and as nothing else.
    #[test]
    fn a_value_reads_as_the_kind_it_is() {
        let (yes, two, half) = (Value::Bool(true), Value::Int(2), Value::Real(0.5));
        assert_eq!(yes.as_bool(), Some(true));
        assert_eq!(two.as_int(), Some(2));
        assert_eq!(half.as_real(), Some(0.5));
        assert_eq!(
            (two.as_bool(), half.as_int(), yes.as_real()),
            (None, None, None)
        );
    }

    /// The text a string literal is written back as is one the parser
    /// reads as the string it was.
    #[test]
    fn a_string_is_written_back_with_its_escapes() {
        let mut model = Model::new();
        let literal = model.create(ElementKind::LiteralString);
        model.set(literal, "value", Value::String("a\\b\n\t\r\"c".to_string()));
        assert_eq!(
            expression_text(&model, literal).as_deref(),
            Some(r#""a\\b\n\t\r\"c""#)
        );
    }

    /// An end that holds the steps it goes through reaches the last.
    #[test]
    fn an_end_that_is_a_chain_reaches_through_its_steps() {
        let mut model = Model::new();
        let steps: Vec<ElementId> = (0..2).map(|_| model.create(ElementKind::Feature)).collect();
        let end = model.create(ElementKind::Feature);
        model.set(end, "chainingFeature", Value::RefList(steps.clone()));
        assert_eq!(end_reaches(&model, end), steps);
    }

    #[test]
    fn value_helpers_and_reparenting() {
        assert_eq!(Value::Bool(true).as_str(), None);
        assert_eq!(Value::EnumLit("private").as_str(), Some("private"));

        let mut model = Model::new();
        assert!(model.is_empty());
        let a = model.create(ElementKind::Package);
        let b = model.create(ElementKind::Package);
        let child = model.create(ElementKind::PartDefinition);
        assert!(!model.is_empty());
        model.add_owned(a, child);
        model.add_owned(b, child); // re-parent
        assert_eq!(model.owned(a), &[]);
        assert_eq!(model.owner(child), Some(b));
        // overwriting a property keeps a single slot
        model.set(child, "declaredName", Value::String("x".into()));
        model.set(child, "declaredName", Value::String("y".into()));
        assert_eq!(model.name(child), Some("y"));
        assert_eq!(model.props(child).count(), 1);
    }

    #[test]
    #[should_panic(expected = "has no property")]
    fn unknown_property_panics() {
        let mut model = Model::new();
        let pkg = model.create(ElementKind::Package);
        model.set(pkg, "notAProperty", Value::Bool(true));
    }

    #[test]
    #[should_panic(expected = "itself or one of its own ancestors")]
    fn an_element_cannot_own_itself() {
        let mut model = Model::new();
        let pkg = model.create(ElementKind::Package);
        model.add_owned(pkg, pkg);
    }

    #[test]
    #[should_panic(expected = "itself or one of its own ancestors")]
    fn an_element_cannot_own_its_own_ancestor() {
        let mut model = Model::new();
        let outer = model.create(ElementKind::Package);
        let inner = model.create(ElementKind::Package);
        let leaf = model.create(ElementKind::PartDefinition);
        model.add_owned(outer, inner);
        model.add_owned(inner, leaf);
        // closing the loop three levels up is refused the same way
        model.add_owned(leaf, outer);
    }

    fn named_feature(model: &mut Model, name: &str) -> ElementId {
        let feature = model.create(ElementKind::AttributeUsage);
        model.set(feature, "declaredName", Value::String(name.into()));
        feature
    }

    fn borrowing(model: &mut Model, kind: ElementKind, prop: &str, from: ElementId) -> ElementId {
        let feature = model.create(ElementKind::AttributeUsage);
        let rel = model.create(kind);
        model.set(rel, prop, Value::Ref(from));
        model.add_owned(feature, rel);
        feature
    }

    #[test]
    fn an_unnamed_feature_answers_to_the_name_of_what_it_redefines_or_a_variant_references() {
        let mut model = Model::new();
        let mass = named_feature(&mut model, "mass");
        model.set(mass, "declaredShortName", Value::String("m".into()));
        assert_eq!(model.effective_name(mass), Some("mass"));
        assert_eq!(model.effective_short_name(mass), Some("m"));

        // `attribute :>> mass;`
        let redefining = borrowing(
            &mut model,
            ElementKind::Redefinition,
            "redefinedFeature",
            mass,
        );
        assert_eq!(model.effective_name(redefining), Some("mass"));
        assert_eq!(model.effective_short_name(redefining), Some("m"));

        // `ref ::> <the redefining one>` -- a reference names nothing:
        // KerML's `namingFeature()` is what a feature redefines
        let referencing = borrowing(
            &mut model,
            ElementKind::ReferenceSubsetting,
            "referencedFeature",
            redefining,
        );
        assert_eq!(model.effective_name(referencing), None);
        // but a variant is named after what it references, SysML's
        // `Usage::namingFeature()` -- a chain, through a reference
        model.set_member_role(referencing, Role::Variant);
        assert_eq!(model.effective_name(referencing), Some("mass"));

        // a redefinition whose target never resolved names nothing
        let unresolved = model.create(ElementKind::AttributeUsage);
        let rel = model.create(ElementKind::Redefinition);
        model.add_owned(unresolved, rel);
        assert_eq!(model.effective_name(unresolved), None);

        // `attribute :> Mass;` -- a subsetting says what a feature is a
        // kind of, not what it is called, so there is no name to borrow
        let subsetting = borrowing(
            &mut model,
            ElementKind::Subsetting,
            "subsettedFeature",
            mass,
        );
        assert_eq!(model.effective_name(subsetting), None);

        // one that declares only a short name is named, and borrows nothing
        let short = model.create(ElementKind::AttributeUsage);
        model.set(short, "declaredShortName", Value::String("s".into()));
        let rel = model.create(ElementKind::Redefinition);
        model.set(rel, "redefinedFeature", Value::Ref(mass));
        model.add_owned(short, rel);
        assert_eq!(model.effective_name(short), None);
        assert_eq!(model.effective_short_name(short), Some("s"));
    }

    #[test]
    fn a_redefinition_cycle_names_nothing_rather_than_never_answering() {
        let mut model = Model::new();
        let a = model.create(ElementKind::AttributeUsage);
        let b = borrowing(&mut model, ElementKind::Redefinition, "redefinedFeature", a);
        let rel = model.create(ElementKind::Redefinition);
        model.set(rel, "redefinedFeature", Value::Ref(b));
        model.add_owned(a, rel);
        assert_eq!(model.effective_name(a), None);
        assert_eq!(model.effective_name(b), None);
    }

    /// The metamodel says what each property holds. A value of another
    /// shape is refused rather than kept and written back out as itself -- an
    /// `isAbstract` of `"yes"` where every reader expects a boolean.
    ///
    /// Only where the assertions are on: this is a check on the code
    /// that builds a model, not on the models it builds.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "PartDefinition::isAbstract")]
    fn a_property_refuses_a_value_of_the_wrong_shape() {
        let mut model = Model::new();
        let part = model.create(ElementKind::PartDefinition);
        model.set(part, "isAbstract", Value::String("yes".to_string()));
    }

    /// There is no role this does not know: `Role` is an
    /// enum and the match over it has no catch-all, so one added to the
    /// model does not fall through to plain ownership -- it stops the
    /// build until this match says which membership the standard names for it.
    /// What is left to check is the element that has no role at all.
    #[test]
    fn a_member_with_no_role_is_owned_plainly() {
        let mut model = Model::new();
        let package = model.create(ElementKind::Package);
        let part = model.create(ElementKind::PartUsage);
        model.add_owned(package, part);
        assert_eq!(membership_kind(&model, part), ElementKind::OwningMembership);
        // and an element with no owner at all needs no membership either
        let loose = model.create(ElementKind::PartUsage);
        assert_eq!(
            membership_kind(&model, loose),
            ElementKind::OwningMembership
        );
    }

    #[test]
    fn a_singly_referenced_transition_feature_is_recognized_too() {
        // an imported model may hold `guardExpression` as a single
        // reference rather than a list; both spellings name the guard
        let mut model = Model::new();
        let transition = model.create(ElementKind::TransitionUsage);
        let guard = model.create(ElementKind::Expression);
        model.add_owned(transition, guard);
        model.set(transition, "guardExpression", Value::Ref(guard));
        assert_eq!(transition_role(&model, guard), Some("guard"));
    }

    /// The three the standard spells, and nothing else: foreign data may
    /// say anything, and a word that names no visibility names none.
    #[test]
    fn a_visibility_is_read_back_from_the_word_that_names_it() {
        for visibility in [Vis::Public, Vis::Protected, Vis::Private] {
            assert_eq!(Vis::written(visibility.keyword()), Some(visibility));
        }
        assert_eq!(Vis::written("sideways"), None);
    }
}
