//! What the builder makes of the less common alternatives of a
//! production: whose multiplicity a bracket is, which metaclass a
//! keyword before a declaration makes of it, and what a comment says.

use sysml_model::{build_model, membership_kind, ElementId, ElementKind, Model, Role, Value};
use sysml_syntax::{parse, parse_dialect, Dialect};

fn built(source: &str) -> Model {
    let parsed = parse(source);
    assert!(parsed.ok(), "{source:?}: {:?}", parsed.errors());
    build_model(&parsed).0
}

fn built_kerml(source: &str) -> Model {
    let parsed = parse_dialect(source, Dialect::KerML);
    assert!(parsed.ok(), "{source:?}: {:?}", parsed.errors());
    build_model(&parsed).0
}

fn of_kind(model: &Model, kind: ElementKind) -> Vec<ElementId> {
    model.ids().filter(|&id| model.kind(id) == kind).collect()
}

fn named(model: &Model, name: &str) -> ElementId {
    model
        .ids()
        .find(|&id| model.name(id) == Some(name))
        .unwrap_or_else(|| panic!("nothing is called `{name}`"))
}

fn owns(model: &Model, owner: ElementId, kind: ElementKind) -> usize {
    model
        .owned(owner)
        .iter()
        .filter(|&&it| model.kind(it) == kind)
        .count()
}

/// `PayloadFeature = Identification? PayloadFeatureSpecializationPart
/// ValuePart? | OwnedFeatureTyping OwnedMultiplicity? | OwnedMultiplicity
/// OwnedFeatureTyping`: the multiplicity and the value written after
/// `accept` are the payload's, and the action that waits is counted by
/// neither.
#[test]
fn what_an_accept_writes_of_its_payload_is_the_payloads() {
    for source in [
        "action def A { accept S [1]; }",
        "action def A { accept [1] S; }",
        "action def A { accept s : S [1]; }",
        "action def A { action a accept s : S [1]; }",
        "state def Q { state q; accept s : S [1] then q; }",
    ] {
        let model = built(source);
        let [accept] = of_kind(&model, ElementKind::AcceptActionUsage)[..] else {
            panic!("{source}: one accept");
        };
        assert_eq!(
            owns(&model, accept, ElementKind::MultiplicityRange),
            0,
            "{source}"
        );
        let payload = model.owned(accept)[0];
        assert_eq!(
            owns(&model, payload, ElementKind::MultiplicityRange),
            1,
            "{source}"
        );
    }
    let model = built("action def A { accept s : S [1] = 3; }");
    let [accept] = of_kind(&model, ElementKind::AcceptActionUsage)[..] else {
        panic!("one accept");
    };
    assert_eq!(owns(&model, accept, ElementKind::FeatureValue), 0);
    assert_eq!(
        owns(&model, named(&model, "s"), ElementKind::FeatureValue),
        1
    );
    // a payload that is neither counted nor given a value has neither
    let model = built("action def A { accept s : S; }");
    assert_eq!(
        owns(&model, named(&model, "s"), ElementKind::MultiplicityRange),
        0
    );
}

/// `PayloadParameterMember`, `NodeParameterMember`,
/// `ExpressionParameterMember` and `ActionBodyParameterMember` are each a
/// `ParameterMembership`, and the standard library's own interchange file
/// owns the parameters of an accept, an assignment, a loop and a
/// transition through one.
#[test]
fn what_an_action_node_is_handed_is_owned_as_a_parameter() {
    let model = built(
        "action def A {\n\
         \tattribute x;\n\
         \taction a accept s : S via p;\n\
         \taction b assign x := 1;\n\
         \taction c send 1 via p;\n\
         \tif true { }\n\
         \twhile true { }\n\
         \tfor i in (1, 2) { }\n\
         }\n",
    );
    let parameters = |owner: ElementId| -> Vec<ElementKind> {
        model
            .owned(owner)
            .iter()
            .filter(|&&it| model.kind(it).is_a(ElementKind::Feature))
            .map(|&it| membership_kind(&model, it))
            .collect()
    };
    let parameter = ElementKind::ParameterMembership;
    assert_eq!(parameters(named(&model, "a")), [parameter; 2]);
    assert_eq!(parameters(named(&model, "b")), [parameter; 2]);
    assert_eq!(parameters(named(&model, "c")), [parameter; 3]);
    let [branch] = of_kind(&model, ElementKind::IfActionUsage)[..] else {
        panic!("one if");
    };
    assert_eq!(parameters(branch), [parameter; 2]);
    let [repeats] = of_kind(&model, ElementKind::WhileLoopActionUsage)[..] else {
        panic!("one while");
    };
    assert_eq!(parameters(repeats), [parameter; 2]);
    // `ForVariableDeclarationMember : FeatureMembership`, then the two
    // the loop is handed
    let [each] = of_kind(&model, ElementKind::ForLoopActionUsage)[..] else {
        panic!("one for");
    };
    assert_eq!(
        parameters(each),
        [ElementKind::FeatureMembership, parameter, parameter]
    );
    // what an action declares in its body is a feature of it still
    let model = built("action def A { in x; action a { in y; } }");
    assert_eq!(
        membership_kind(&model, named(&model, "y")),
        ElementKind::FeatureMembership
    );
}

/// `ForVariableDeclaration : ReferenceUsage = UsageDeclaration`: the
/// short name written after `for` is the variable's, not the loop's.
#[test]
fn a_short_name_after_for_is_the_loop_variables() {
    let model = built("action def A { for <k> kk in (1, 2) { } }");
    let variable = named(&model, "kk");
    assert_eq!(
        model.maybe(variable, "declaredShortName"),
        Some(&Value::String("k".to_string()))
    );
    let [each] = of_kind(&model, ElementKind::ForLoopActionUsage)[..] else {
        panic!("one for");
    };
    assert_eq!(model.maybe(each, "declaredShortName"), None);
    assert_eq!(model.owner(variable), Some(each));
    // and the loop's own, written before the keyword, is the loop's
    let model = built("action def A { action <l> each for i in (1, 2) { } }");
    assert_eq!(
        model.maybe(named(&model, "each"), "declaredShortName"),
        Some(&Value::String("l".to_string()))
    );
}

/// `IfNode : IfActionUsage = ActionNodePrefix 'if' ...`, where
/// `ActionNodePrefix = OccurrenceUsagePrefix ActionNodeUsageDeclaration?`
/// names the node: an `if` named with `action` is the same metaclass as
/// one that is not.
#[test]
fn an_if_named_before_what_it_asks_is_an_if() {
    let model = built("action def A { action i2 if true action t1 { } else action e1 { } }");
    let branch = named(&model, "i2");
    assert_eq!(model.kind(branch), ElementKind::IfActionUsage);
    assert_eq!(model.owner(named(&model, "t1")), Some(branch));
    assert_eq!(model.owner(named(&model, "e1")), Some(branch));
    let model = built("action def A { action if true { } }");
    assert_eq!(of_kind(&model, ElementKind::IfActionUsage).len(), 1);
    // a conditional in a value is a value, and the action is an action
    let model = built("action def A { action a { attribute v = if true ? 1 else 2; } }");
    assert_eq!(model.kind(named(&model, "a")), ElementKind::ActionUsage);
    // and a loop named the same way is handed the body it names
    let model = built("action def A { action w while true action wb { } until false; }");
    let repeats = named(&model, "w");
    assert_eq!(model.kind(repeats), ElementKind::WhileLoopActionUsage);
    assert_eq!(model.owner(named(&model, "wb")), Some(repeats));
    assert_eq!(of_kind(&model, ElementKind::WhileLoopActionUsage).len(), 1);
}

/// `StatePerformActionUsage : PerformActionUsage =
/// PerformActionUsageDeclaration ActionBody` and
/// `TransitionPerformActionUsage` the same, with
/// `PerformActionUsageDeclaration = ( OwnedReferenceSubsetting ... |
/// 'action' UsageDeclaration ) ValuePart?`. `States.sysmlx` in the
/// standard library has `entryAction`, `doAction` and `exitAction` of
/// `StateAction` as `PerformActionUsage`s, owned through a
/// `StateSubactionMembership` and not composite.
#[test]
fn a_subaction_declared_with_action_is_performed() {
    let model = built(
        "state def S {\n\
         \tentry action e;\n\
         \tdo action d;\n\
         \texit action x;\n\
         \tstate s1; state s2;\n\
         \ttransition t first s1 do action w then s2;\n\
         }\n",
    );
    for (name, role) in [
        ("e", Some(Role::Entry)),
        ("d", Some(Role::Do)),
        ("x", Some(Role::Exit)),
        ("w", None),
    ] {
        let subaction = named(&model, name);
        assert_eq!(
            model.kind(subaction),
            ElementKind::PerformActionUsage,
            "{name}"
        );
        assert_eq!(model.member_role(subaction), role, "{name}");
        assert!(!model.flag(subaction, "isComposite"), "{name}");
    }
    assert_eq!(
        membership_kind(&model, named(&model, "e")),
        ElementKind::StateSubactionMembership
    );
    assert_eq!(
        membership_kind(&model, named(&model, "w")),
        ElementKind::TransitionFeatureMembership
    );
    // `EmptyActionUsage : ActionUsage`: an `entry;` performs nothing
    let model = built("state def S { entry; }");
    assert_eq!(of_kind(&model, ElementKind::ActionUsage).len(), 1);
    assert!(of_kind(&model, ElementKind::PerformActionUsage).is_empty());
    // and an action declared with no such word before it is an action
    let model = built("state def S { action plain; }");
    assert_eq!(model.kind(named(&model, "plain")), ElementKind::ActionUsage);
}

/// `VariantUsageElement` lists `BindingConnectorAsUsage` and
/// `SuccessionAsUsage` beside the usages a kind keyword declares.
#[test]
fn a_variant_may_be_a_binding() {
    let model = built("part def V { part a; part b; variant bind a = b; }");
    let [binding] = of_kind(&model, ElementKind::BindingConnectorAsUsage)[..] else {
        panic!("one binding");
    };
    assert_eq!(model.member_role(binding), Some(Role::Variant));
    assert_eq!(model.owner(binding), Some(named(&model, "V")));
    // nothing stands beside it for the `variant` itself
    assert_eq!(model.owned(named(&model, "V")).len(), 3);
}

/// `TargetSuccession = ownedRelationship += SourceEndMember 'then'
/// ownedRelationship += ConnectorEndMember`: the `[1]` before the `then`
/// counts the end the succession runs from, and says nothing of how many
/// successions there are.
#[test]
fn a_multiplicity_before_then_is_not_the_successions() {
    let model = built("action def A { action a; action b; first a; [1] then b; }");
    let [succession] = of_kind(&model, ElementKind::SuccessionAsUsage)[..] else {
        panic!("one succession");
    };
    // `SourceEnd : ReferenceUsage = ( ownedRelationship += OwnedMultiplicity
    // )?` -- the range is the source end's. The builder holds it under
    // the succession, built from the clause, until name resolution makes
    // the end that takes it; it is never the succession's own.
    assert_eq!(owns(&model, succession, ElementKind::MultiplicityRange), 1);
    assert_eq!(model.maybe(succession, "multiplicity"), None);
}

/// `BasicFeaturePrefix = ... ( isComposite ?= 'composite' | isPortion ?=
/// 'portion' )? ...`: a KerML feature is composite where it says so,
/// whatever owns it and whichever way it is directed. That a directed
/// feature or one with no featuring type is referential is SysML's rule
/// of a `Usage`.
#[test]
fn a_kerml_feature_is_composite_where_it_says_so() {
    let model = built_kerml(
        "composite feature p1;\n\
         feature p2;\n\
         class C {\n\
         \tin composite feature q4;\n\
         \tcomposite feature q1;\n\
         \tin feature q2;\n\
         }\n",
    );
    for (name, composite) in [
        ("p1", true),
        ("p2", false),
        ("q4", true),
        ("q1", true),
        ("q2", false),
    ] {
        assert_eq!(
            model.flag(named(&model, name), "isComposite"),
            composite,
            "{name}"
        );
    }
    // SysML's rule is SysML's still: a directed part is referential
    let model = built("part def P { in part q; part r; }");
    assert!(!model.flag(named(&model, "q"), "isComposite"));
    assert!(model.flag(named(&model, "r"), "isComposite"));
}

/// `FeatureValue = ( '=' | isInitial ?= ':=' | ... )`: an initial value
/// sets nothing on the KerML feature it is given to, which may vary only
/// where it says `var`.
#[test]
fn an_initial_value_does_not_make_a_kerml_feature_variable() {
    let model = built_kerml("class C { feature f8 := 2; var feature f9 := 3; }");
    let initial = |name: &str| {
        let feature = named(&model, name);
        let value = model.owned(feature)[0];
        assert_eq!(model.kind(value), ElementKind::FeatureValue);
        (
            model.flag(value, "isInitial"),
            model.flag(feature, "isVariable"),
        )
    };
    assert_eq!(initial("f8"), (true, false));
    assert_eq!(initial("f9"), (true, true));
}

/// `MetadataUsage = ... ( '@' | 'metadata' ) MetadataUsageDeclaration`:
/// the usage `@m : M;` declares is the one `metadata m : M;` declares.
#[test]
fn an_at_sign_with_a_name_declares_a_metadata_usage() {
    let model = built("part x { @m3 : M; metadata m4 : M; @<s> m5 : M; }");
    for name in ["m3", "m4", "m5"] {
        assert_eq!(
            model.kind(named(&model, name)),
            ElementKind::MetadataUsage,
            "{name}"
        );
    }
    assert_eq!(
        model.maybe(named(&model, "m5"), "declaredShortName"),
        Some(&Value::String("s".to_string()))
    );
    let model = built_kerml("class C { @mm : M; }");
    assert_eq!(
        model.kind(named(&model, "mm")),
        ElementKind::MetadataFeature
    );
}

/// KerML 8.2.3.3.2, note 1: a body closed on a line of its own ends in
/// the line terminator before its `*/`, and one closed on the line it
/// is written on keeps the space before it -- what the `body` of every
/// `Documentation` in the standard library's interchange files holds.
#[test]
fn a_comment_says_what_the_specification_leaves_of_its_text() {
    let model = built(
        "part def P {\n\
         \tdoc\n\
         \t/*\n\
         \t * The transitions of this state\n\
         \t *   that are state transitions.\n\
         \t */\n\
         \tcomment /* said */\n\
         }\n",
    );
    let body = |kind: ElementKind| {
        let [comment] = of_kind(&model, kind)[..] else {
            panic!("one {kind:?}");
        };
        model
            .maybe(comment, "body")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    assert_eq!(
        body(ElementKind::Documentation).as_deref(),
        Some("The transitions of this state\n  that are state transitions.\n")
    );
    assert_eq!(body(ElementKind::Comment).as_deref(), Some("said "));
}
