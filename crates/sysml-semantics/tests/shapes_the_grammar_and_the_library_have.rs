//! The shape a resolved model has, held against the production that
//! writes it and the library's own interchange files.
//!
//! Each of these parsed, resolved every name and passed every
//! constraint with a model that was close to the text and not it: a
//! chain read as its last feature, an end that had written what the
//! notation leaves to be understood, a message built as the flow it is
//! not. The corpus cannot show any of it, so each is held here.

use sysml_model::{end_reaches, membership_kind, ElementId, ElementKind, Value};
use sysml_semantics::Workspace;

fn resolved(name: &str, text: &str) -> Workspace {
    let mut ws = Workspace::default();
    ws.add_file(name, text);
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    ws
}

/// `text` over the published library, and the file it is.
fn over_the_library(name: &str, text: &str) -> (Workspace, usize) {
    let mut ws = Workspace::new();
    ws.load_dir(&sysml_corpus::library())
        .expect("the library loads");
    let file = ws.add_file(name, text);
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    (ws, file)
}

/// What the last file loaded declares, and what was built under it, in
/// the order it was made: the model itself, where a library is under it.
fn in_model(ws: &Workspace) -> Vec<ElementId> {
    let last = ws.file_count() - 1;
    let mut all: Vec<ElementId> = ws
        .file_roots(last)
        .iter()
        .flat_map(|&root| ws.model().descendants(root))
        .collect();
    all.sort();
    all
}

fn named(ws: &Workspace, name: &str) -> ElementId {
    let model = ws.model();
    in_model(ws)
        .into_iter()
        .find(|&id| model.maybe(id, "declaredName").and_then(Value::as_str) == Some(name))
        .unwrap_or_else(|| panic!("nothing is called `{name}`"))
}

/// The elements of exactly `kind` the model declares.
fn of_kind(ws: &Workspace, kind: ElementKind) -> Vec<ElementId> {
    let model = ws.model();
    in_model(ws)
        .into_iter()
        .filter(|&id| model.kind(id) == kind)
        .collect()
}

fn owned(ws: &Workspace, owner: ElementId, kind: ElementKind) -> Vec<ElementId> {
    let model = ws.model();
    model
        .owned(owner)
        .iter()
        .copied()
        .filter(|&child| model.kind(child) == kind)
        .collect()
}

fn value_of(ws: &Workspace, feature: ElementId) -> ElementId {
    let model = ws.model();
    model
        .owned(feature)
        .iter()
        .filter(|&&it| model.kind(it) == ElementKind::FeatureValue)
        .find_map(|&it| model.maybe(it, "value")?.as_id())
        .expect("a value")
}

fn name_of(ws: &Workspace, id: ElementId) -> String {
    ws.model().name(id).unwrap_or("?").to_string()
}

/// The ends of a connector: what each refers to, and whether it says so
/// only by implication.
fn ends(ws: &Workspace, connector: ElementId) -> Vec<(String, bool)> {
    let model = ws.model();
    model
        .owned(connector)
        .iter()
        .copied()
        .filter(|&it| model.flag(it, "isEnd"))
        .map(|end| {
            let reference = owned(ws, end, ElementKind::ReferenceSubsetting);
            let implied = reference.iter().any(|&it| model.flag(it, "isImplied"));
            let reached = end_reaches(model, end)
                .iter()
                .map(|&it| name_of(ws, it))
                .collect::<Vec<_>>()
                .join(".");
            (reached, implied)
        })
        .collect()
}

const CHAINS: &str = "package P {
    part def T { ref part u : T; attribute v; }
    part x : T;
    attribute one = x.u;
    attribute two = x.u.v;
    attribute off = (x).u.v;
}";

/// `FeatureChainExpression = ownedRelationship +=
/// NonFeatureChainPrimaryArgumentMember '.' ownedRelationship +=
/// FeatureChainMember`: `x.u.v` refers to `x` and chains through `u` to
/// `v`. It was one reference to `v`, which said nothing of `x`.
#[test]
fn a_dotted_name_refers_to_its_first_name_and_chains_to_the_rest() {
    let ws = resolved("m.sysml", CHAINS);
    let model = ws.model();
    let (x, u, v) = (named(&ws, "x"), named(&ws, "u"), named(&ws, "v"));

    let one = value_of(&ws, named(&ws, "one"));
    assert_eq!(model.kind(one), ElementKind::FeatureChainExpression);
    let from = value_of(&ws, model.owned(one)[0]);
    assert_eq!(model.maybe(from, "referent"), Some(&Value::Ref(x)));
    let [to] = owned(&ws, one, ElementKind::Membership)[..] else {
        panic!("one feature chained to");
    };
    assert_eq!(model.maybe(to, "memberElement"), Some(&Value::Ref(u)));

    for name in ["two", "off"] {
        let chain = value_of(&ws, named(&ws, name));
        assert_eq!(model.kind(chain), ElementKind::FeatureChainExpression);
        let from = value_of(&ws, model.owned(chain)[0]);
        assert_eq!(
            model.maybe(from, "referent"),
            Some(&Value::Ref(x)),
            "{name}"
        );
        // `OwnedFeatureChainMember : OwningMembership = ownedMemberElement
        // = FeatureChain`, a feature chaining through each name in turn
        let [to] = owned(&ws, chain, ElementKind::Feature)
            .into_iter()
            .filter(|&it| model.owning_member(it))
            .collect::<Vec<_>>()[..]
        else {
            panic!("{name}: one chain");
        };
        assert_eq!(membership_kind(model, to), ElementKind::OwningMembership);
        assert_eq!(model.chaining_feature(to), [u, v], "{name}");
        let steps: Vec<ElementId> = owned(&ws, to, ElementKind::FeatureChaining)
            .into_iter()
            .filter_map(|it| model.maybe(it, "chainingFeature")?.as_id())
            .collect();
        assert_eq!(steps, [u, v], "{name}");
    }
}

/// A name is one reference however it is built, and each name chained
/// off an expression is one of its own.
#[test]
fn a_chain_is_looked_up_once() {
    let mut ws = Workspace::default();
    ws.add_file("m.sysml", CHAINS);
    let stats = ws.resolve_all();
    // `T` twice, `x.u`, `x.u.v`, and of `(x).u.v` the `x`, then `u` and
    // `v` each read from what stands before it
    assert_eq!((stats.resolved, stats.unresolved), (7, 0));
    // a second pass finds the same, and makes nothing twice
    let (elements, references) = (ws.model().len(), ws.references().len());
    let again = ws.resolve_all();
    assert_eq!((again.resolved, again.unresolved), (7, 0));
    assert_eq!(ws.model().len(), elements);
    assert_eq!(ws.references().len(), references);
}

/// A name is looked up where the expression is written, not from inside
/// the invocation it is an argument of: the `target` of `'.'`'s own
/// `source` parameter is no `target` of this model's.
#[test]
fn an_argument_names_what_is_in_scope_where_it_is_written() {
    let (ws, _) = over_the_library(
        "m.sysml",
        "package P {
            attribute def V { attribute d; }
            attribute def C {
                attribute source : V;
                attribute target : V;
                assert constraint same { source.d == target.d }
            }
        }",
    );
    let model = ws.model();
    let wanted = [named(&ws, "source"), named(&ws, "target")];
    let chains = of_kind(&ws, ElementKind::FeatureChainExpression);
    assert_eq!(chains.len(), 2);
    for (chain, wanted) in chains.into_iter().zip(wanted) {
        let from = value_of(&ws, model.owned(chain)[0]);
        assert_eq!(model.maybe(from, "referent"), Some(&Value::Ref(wanted)));
    }
}

/// `SpecializationPart : Type = SPECIALIZES ownedRelationship +=
/// OwnedSpecialization` for a type, and `SuperclassingPart : Classifier =
/// SPECIALIZES ownedRelationship += OwnedSubclassification` for a
/// classifier.
#[test]
fn a_type_that_is_no_classifier_specializes_outright() {
    let ws = resolved(
        "m.kerml",
        "package P {
            type A { feature f; }
            type T :> A;
            type U specializes A, T { feature g :> f; }
            classifier K;
            classifier C :> K;
        }",
    );
    let model = ws.model();
    let (a, t, u) = (named(&ws, "A"), named(&ws, "T"), named(&ws, "U"));
    let general = |of: ElementId| -> Vec<ElementId> {
        owned(&ws, of, ElementKind::Specialization)
            .into_iter()
            .map(|it| {
                assert_eq!(model.maybe(it, "specific"), Some(&Value::Ref(of)));
                model.maybe(it, "general").and_then(Value::as_id).unwrap()
            })
            .collect()
    };
    assert_eq!(general(t), [a]);
    assert_eq!(general(u), [a, t]);
    assert!(of_kind(&ws, ElementKind::Subclassification)
        .iter()
        .all(|&it| model.owner(it) == Some(named(&ws, "C"))));
    let [subclassification] = owned(&ws, named(&ws, "C"), ElementKind::Subclassification)[..]
    else {
        panic!("one subclassification");
    };
    assert_eq!(
        model.maybe(subclassification, "superclassifier"),
        Some(&Value::Ref(named(&ws, "K")))
    );
    // and what `U` inherits through it is in scope: `g :> f` resolved
}

/// `SourceEnd : ReferenceUsage = ( ownedRelationship += OwnedMultiplicity
/// )?`: the `[1]` of `then [1] occurrence c;` and of `[0..1] then b;` is
/// the multiplicity of the end the succession runs from.
#[test]
fn a_succession_counts_the_end_it_runs_from() {
    let ws = resolved(
        "m.sysml",
        "package P {
            part def Q { occurrence a; then [1] occurrence c; }
            action def A { action a; action b; first a; [0..1] then b; }
        }",
    );
    let model = ws.model();
    let successions = of_kind(&ws, ElementKind::SuccessionAsUsage);
    assert_eq!(successions.len(), 2);
    for (succession, bounds) in successions.into_iter().zip([1, 2]) {
        assert!(owned(&ws, succession, ElementKind::MultiplicityRange).is_empty());
        assert_eq!(model.maybe(succession, "multiplicity"), None);
        let ends: Vec<ElementId> = model
            .owned(succession)
            .iter()
            .copied()
            .filter(|&it| model.flag(it, "isEnd"))
            .collect();
        let [source, target] = ends[..] else {
            panic!("two ends");
        };
        let [range] = owned(&ws, source, ElementKind::MultiplicityRange)[..] else {
            panic!("the source end is counted");
        };
        assert_eq!(
            model.maybe(source, "multiplicity"),
            Some(&Value::Ref(range))
        );
        assert_eq!(membership_kind(model, range), ElementKind::OwningMembership);
        let literals = model
            .owned(range)
            .iter()
            .filter(|&&it| model.kind(it) == ElementKind::LiteralInteger)
            .count();
        assert_eq!(literals, bounds);
        // a range of its own, and so no multiplicity unwritten beside it
        assert!(owned(&ws, source, ElementKind::Multiplicity).is_empty());
        assert!(owned(&ws, target, ElementKind::MultiplicityRange).is_empty());
    }
    // what stands before a named end is another thing: the cross
    // multiplicity, a feature of the end that holds the range
    let ws = resolved(
        "m.sysml",
        "action def A { action a; action b; first [1] a then [0..1] b; }",
    );
    let [succession] = of_kind(&ws, ElementKind::SuccessionAsUsage)[..] else {
        panic!("one succession");
    };
    for &end in ws.model().owned(succession) {
        assert!(owned(&ws, end, ElementKind::MultiplicityRange).is_empty());
        assert_eq!(owned(&ws, end, ElementKind::Feature).len(), 1);
    }
}

/// An end the notation leaves unwritten refers to what it relates by
/// implication: the library's interchange files have no
/// `ReferenceSubsetting` on either end of `then private action
/// whileLoop`, and an implied one on each where implied relationships
/// are written.
#[test]
fn an_end_left_unwritten_refers_by_implication() {
    let ws = resolved(
        "m.sysml",
        "action def A {
            action a;
            then action b;
            then c;
            action c;
            first a then c;
        }",
    );
    let successions = of_kind(&ws, ElementKind::SuccessionAsUsage);
    let said: Vec<Vec<(String, bool)>> = successions.iter().map(|&it| ends(&ws, it)).collect();
    assert_eq!(
        said,
        [
            // `then action b;` writes neither
            vec![("a".to_string(), true), ("b".to_string(), true)],
            // `then c;` writes where it runs to
            vec![("b".to_string(), true), ("c".to_string(), false)],
            // and `first a then c;` both
            vec![("a".to_string(), false), ("c".to_string(), false)],
        ]
    );
}

/// An end SysML writes owns a `Multiplicity` nobody wrote, with no bounds
/// of its own, that subsets `Base::exactlyOne` by implication -- as every
/// end of a SysML connector in the library's interchange files does. An
/// end KerML writes owns none, as there.
#[test]
fn an_end_is_one_without_a_range_of_literals() {
    let (mut ws, _) = over_the_library(
        "m.sysml",
        "package P {
            part def Q { part a; part b; connect a to b; bind a = b; connect x ::> a to b; }
            action def A { action a; action b; first a then b; }
        }",
    );
    let root = ws.root();
    let exactly_one = ws
        .resolve_from(
            root,
            &[String::new(), "Base".to_string(), "exactlyOne".to_string()],
        )
        .expect("the library declares it");
    let model = ws.model();
    let ends: Vec<ElementId> = in_model(&ws)
        .into_iter()
        .filter(|&id| model.flag(id, "isEnd"))
        .collect();
    assert_eq!(ends.len(), 8);
    for end in ends {
        assert!(owned(&ws, end, ElementKind::MultiplicityRange).is_empty());
        let [one] = owned(&ws, end, ElementKind::Multiplicity)[..] else {
            panic!("one multiplicity");
        };
        assert!(model
            .owned(one)
            .iter()
            .all(|&it| model.flag(it, "isImplied")));
        let subsets: Vec<ElementId> = owned(&ws, one, ElementKind::Subsetting)
            .into_iter()
            .filter_map(|it| model.maybe(it, "subsettedFeature")?.as_id())
            .collect();
        assert_eq!(subsets, [exactly_one]);
        // nothing the text wrote, so nothing a reader of what was
        // declared finds
        assert_eq!(sysml_model::declared_multiplicity(model, end), None);
    }

    let ws = resolved(
        "m.kerml",
        "package P { class Q { feature a; feature b; connector from a to b; } }",
    );
    let model = ws.model();
    let ends: Vec<ElementId> = model.ids().filter(|&id| model.flag(id, "isEnd")).collect();
    assert_eq!(ends.len(), 2);
    for end in ends {
        assert!(owned(&ws, end, ElementKind::Multiplicity).is_empty());
        assert!(owned(&ws, end, ElementKind::MultiplicityRange).is_empty());
    }
}

/// `TransitionUsage = 'transition' ( UsageDeclaration 'first' )?
/// ownedRelationship += FeatureChainMember ... 'then' ownedRelationship +=
/// TransitionSuccessionMember`, with `TransitionSuccessionMember :
/// OwningMembership` and `TransitionSuccession = ownedRelationship +=
/// EmptyEndMember ownedRelationship += ConnectorEndMember` -- the shape
/// of `transition aTransition first start ... then done;` in the
/// library's `Actions` interchange file.
#[test]
fn a_transition_names_what_it_leaves_and_owns_a_succession_that_does_not() {
    let ws = resolved(
        "m.sysml",
        "state def S {
            state s1 { state s3; }
            state s2;
            transition t first s1 if true then s2;
            transition u first s1.s3 then s2;
            state s4;
            accept S then s1;
        }",
    );
    let model = ws.model();
    let (s1, s3) = (named(&ws, "s1"), named(&ws, "s3"));

    let t = named(&ws, "t");
    let source = model.owned(t)[0];
    assert_eq!(model.kind(source), ElementKind::Membership);
    assert_eq!(model.maybe(source, "memberElement"), Some(&Value::Ref(s1)));

    // `first s1.s3` is a chain the transition owns as a member
    let u = named(&ws, "u");
    let source = model.owned(u)[0];
    assert_eq!(model.kind(source), ElementKind::Feature);
    assert_eq!(
        membership_kind(model, source),
        ElementKind::OwningMembership
    );
    assert_eq!(model.chaining_feature(source), [s1, s3]);

    for transition in [t, u] {
        let [succession] = owned(&ws, transition, ElementKind::SuccessionAsUsage)[..] else {
            panic!("one succession");
        };
        assert_eq!(
            membership_kind(model, succession),
            ElementKind::OwningMembership
        );
    }
    let [succession] = owned(&ws, t, ElementKind::SuccessionAsUsage)[..] else {
        panic!("one succession");
    };
    assert_eq!(
        ends(&ws, succession),
        [("s1".to_string(), true), ("s2".to_string(), false)]
    );

    // `TargetTransitionUsage` writes no source, and names none
    let [target] = of_kind(&ws, ElementKind::TransitionUsage)
        .into_iter()
        .filter(|&it| model.name(it).is_none())
        .collect::<Vec<_>>()[..]
    else {
        panic!("one transition with no name");
    };
    assert!(owned(&ws, target, ElementKind::Membership).is_empty());
    let [succession] = owned(&ws, target, ElementKind::SuccessionAsUsage)[..] else {
        panic!("one succession");
    };
    assert_eq!(
        ends(&ws, succession),
        [("s4".to_string(), true), ("s1".to_string(), false)]
    );
    // made once, however often it is resolved
    let mut again = resolved(
        "m.sysml",
        "state def S { state a; state b; transition first a then b; }",
    );
    let before = again.model().len();
    again.resolve_all();
    assert_eq!(again.model().len(), before);
}

/// `MessageDeclaration = ... ( 'from' ownedRelationship +=
/// MessageEventMember 'to' ownedRelationship += MessageEventMember )?`,
/// `MessageEventMember : ParameterMembership = ownedRelatedElement +=
/// MessageEvent` and `MessageEvent : EventOccurrenceUsage =
/// ownedRelationship += OwnedReferenceSubsetting`.
#[test]
fn a_message_runs_between_two_events_and_has_no_ends() {
    let ws = resolved(
        "m.sysml",
        "package P {
            item def I;
            part def Q {
                part a { port p; }
                part b { port q; }
                message m of I from a to b;
                message n of I from a.p to b.q;
                flow f of I from a.p to b.q;
            }
        }",
    );
    let model = ws.model();
    let reached = |message: &str| -> Vec<String> {
        let message = named(&ws, message);
        assert!(model.flag(message, "isAbstract"));
        assert!(model
            .owned(message)
            .iter()
            .all(|&it| !model.flag(it, "isEnd")));
        assert!(owned(&ws, message, ElementKind::FlowEnd).is_empty());
        let events = owned(&ws, message, ElementKind::EventOccurrenceUsage);
        assert_eq!(events.len(), 2);
        events
            .into_iter()
            .map(|event| {
                assert!(sysml_model::message_event(model, event));
                assert!(sysml_model::relates_through(model, event));
                assert_eq!(
                    membership_kind(model, event),
                    ElementKind::ParameterMembership
                );
                assert_eq!(model.maybe(event, "direction"), Some(&Value::EnumLit("in")));
                assert_eq!(model.maybe(event, "isComposite"), Some(&Value::Bool(false)));
                assert_eq!(owned(&ws, event, ElementKind::ReferenceSubsetting).len(), 1);
                // nothing flows through it: no feature redefining `a`
                assert!(owned(&ws, event, ElementKind::ReferenceUsage).is_empty());
                end_reaches(model, event)
                    .iter()
                    .map(|&it| name_of(&ws, it))
                    .collect::<Vec<_>>()
                    .join(".")
            })
            .collect()
    };
    assert_eq!(reached("m"), ["a", "b"]);
    // a path is the chain the event's reference subsetting owns
    assert_eq!(reached("n"), ["a.p", "b.q"]);
    let n = named(&ws, "n");
    for event in owned(&ws, n, ElementKind::EventOccurrenceUsage) {
        let [reference] = owned(&ws, event, ElementKind::ReferenceSubsetting)[..] else {
            panic!("one reference");
        };
        let chain = model
            .maybe(reference, "referencedFeature")
            .and_then(Value::as_id)
            .unwrap();
        assert_eq!(model.owner(chain), Some(reference));
        assert_eq!(model.chaining_feature(chain).len(), 2);
    }
    // and what the message relates is still what it names
    let related: Vec<String> = model
        .maybe(named(&ws, "m"), "relatedFeature")
        .and_then(Value::as_ids)
        .unwrap()
        .iter()
        .map(|&it| name_of(&ws, it))
        .collect();
    assert_eq!(related, ["a", "b"]);

    // a flow is another thing, and has its two ends
    let f = named(&ws, "f");
    assert_eq!(owned(&ws, f, ElementKind::FlowEnd).len(), 2);
    assert!(owned(&ws, f, ElementKind::EventOccurrenceUsage).is_empty());
}

/// `deriveUsageMayTimeVary`: a usage may vary where what owns it is an
/// occurrence, and `:=` changes nothing of that -- so
/// `validateFeatureValueIsInitial`, "if a FeatureValue has isInitial =
/// true, then its featureWithValue must have isVariable = true", can say
/// no.
#[test]
fn an_initial_value_is_reported_of_a_usage_that_cannot_vary() {
    let (mut ws, file) = over_the_library(
        "m.sysml",
        "package P {
            attribute top := 1;
            attribute def D { attribute inData := 1; attribute fixed = 1; }
            part def Q { attribute inPart := 2; part z; ref part r := z; }
            action def A { attribute inAction := 1; action sub { attribute deeper := 2; } }
        }",
    );
    let checked = ws.check_rules(&[file]);
    let mut reported: Vec<String> = checked
        .violations
        .iter()
        .map(|it| {
            assert_eq!(it.rule, "validateFeatureValueIsInitial", "{it:?}");
            let value = it.element;
            name_of(&ws, ws.model().owner(value).unwrap())
        })
        .collect();
    reported.sort();
    assert_eq!(reported, ["inData", "top"]);
}

/// "A Usage parsed with isEnd = true for which mayTimeVary = true must
/// also have isConstant set to true, even though this is not explicitly
/// notated in the textual notation" -- the note the grammar puts under
/// `ValuePart`. So `validateFeatureEndIsConstant` holds of the ends of a
/// connection, which may vary, and is not asked of the ends of a binding,
/// which may not.
#[test]
fn an_end_that_may_vary_is_constant_unsaid() {
    let (mut ws, file) = over_the_library(
        "m.sysml",
        "package P {
            part def A;
            connection def C { end part e1 : A; end part e2 : A; }
            part def Q { part a : A; part b : A; connect a to b; bind a = b; connection c : C connect a to b; }
        }",
    );
    let checked = ws.check_rules(&[file]);
    assert_eq!(checked.violations, [], "{:?}", checked.violations);
    assert!(checked.held.contains(&"validateFeatureEndIsConstant"));
    assert!(checked.held.contains(&"validateFeatureIsVariable"));
}

/// `deriveAssertConstraintUsageAssertedConstraint`, which
/// `satisfiedRequirement` redefines: "if referencedFeatureTarget() = null
/// then self". A satisfaction that declares its requirement is the
/// requirement it satisfies, and what types it is a definition, which is
/// no `RequirementUsage`.
#[test]
fn a_satisfaction_that_declares_its_requirement_satisfies_itself() {
    let ws = resolved(
        "m.sysml",
        "package P {
            requirement def R;
            part def V;
            part ctx {
                requirement spec : R;
                part v : V;
                satisfy spec by v;
                satisfy requirement declared : R by v;
                satisfy requirement by v;
            }
        }",
    );
    let model = ws.model();
    let satisfied = |satisfaction: ElementId| {
        model
            .maybe(satisfaction, "satisfiedRequirement")
            .and_then(Value::as_id)
    };
    let all = of_kind(&ws, ElementKind::SatisfyRequirementUsage);
    let [referring, declaring, bare] = all[..] else {
        panic!("three satisfactions");
    };
    assert_eq!(satisfied(referring), Some(named(&ws, "spec")));
    assert_eq!(model.name(declaring), Some("declared"));
    assert_eq!(satisfied(declaring), Some(declaring));
    assert_eq!(satisfied(bare), Some(bare));
    for satisfaction in all {
        assert_eq!(
            model.maybe(satisfaction, "satisfyingFeature"),
            Some(&Value::Ref(named(&ws, "v")))
        );
    }
}

/// `deriveFeatureFeaturingType`: the featuring types of a chain are those
/// it is given and those of its first step. What `fn.samples.value` chains
/// to is no feature of the expression's own owner for being written inside
/// it, so `validateFeatureChainExpressionConformance` -- the target "must
/// be featured within the result parameter of the argument" -- holds.
#[test]
fn a_chain_is_featured_where_its_first_step_is() {
    let (mut ws, file) = over_the_library(
        "m.sysml",
        "package P {
            attribute def Pair { attribute value; }
            attribute def Sampled { attribute samples : Pair[0..*]; }
            calc def Values {
                in fn : Sampled;
                return : Base::Anything[0..*] = fn.samples.value;
            }
        }",
    );
    ws.materialize_implied();
    let checked = ws.check_rules(&[file]);
    assert!(checked.violations.is_empty(), "{:?}", checked.violations);
}
