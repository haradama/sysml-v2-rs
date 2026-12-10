//! The expression a piece of text is, as the grammar writes it.
//!
//! Each of these built a tree that said something close to the text and
//! not the text: a negative literal where the grammar has none, one
//! reference where a chain is written, an expression standing around the
//! one that was written. What reads the number, the name or the text
//! back asks the helpers beside the model, which are held here too.

use sysml_model::{
    build_model, declared_value, expression_text, literal_of, membership_kind,
    result_expression_text, Declared, ElementId, ElementKind, Literal, Model, Role, Value,
};
use sysml_syntax::{parse, parse_dialect, Dialect};

fn built(source: &str) -> Model {
    let parsed = parse(source);
    assert!(parsed.ok(), "{source:?}: {:?}", parsed.errors());
    build_model(&parsed).0
}

fn named(model: &Model, name: &str) -> ElementId {
    model
        .ids()
        .find(|&id| model.name(id) == Some(name))
        .unwrap_or_else(|| panic!("nothing is called `{name}`"))
}

fn of_kind(model: &Model, kind: ElementKind) -> Vec<ElementId> {
    model.ids().filter(|&id| model.kind(id) == kind).collect()
}

/// The expression a feature's `= value` holds.
fn value_of(model: &Model, feature: ElementId) -> ElementId {
    model
        .owned(feature)
        .iter()
        .filter(|&&it| model.kind(it) == ElementKind::FeatureValue)
        .find_map(|&it| model.maybe(it, "value")?.as_id())
        .expect("a value")
}

/// The metaclasses of what `owner` owns, text kept beside an expression
/// left out.
fn owned_kinds(model: &Model, owner: ElementId) -> Vec<ElementKind> {
    model
        .owned(owner)
        .iter()
        .map(|&it| model.kind(it))
        .filter(|&kind| kind != ElementKind::TextualRepresentation)
        .collect()
}

/// "DECIMAL_VALUE does not include a sign, because negating a literal is
/// an operator": `UnaryOperatorExpression : OperatorExpression = operator
/// = UnaryOperator ownedRelationship += ArgumentMember`.
#[test]
fn a_minus_before_a_number_is_an_operator_over_it() {
    let model = built("part def M { attribute a = -2; attribute b = -2.5; attribute c = 2; }");
    for (name, wanted) in [("a", Literal::Int(-2)), ("b", Literal::Real(-2.5))] {
        let value = value_of(&model, named(&model, name));
        assert_eq!(model.kind(value), ElementKind::OperatorExpression);
        assert_eq!(
            model.maybe(value, "operator"),
            Some(&Value::String("-".to_string()))
        );
        // one argument, which is the literal with no sign
        let arguments: Vec<ElementId> = model
            .owned(value)
            .iter()
            .copied()
            .filter(|&it| model.maybe(it, "direction") == Some(&Value::EnumLit("in")))
            .collect();
        let [argument] = arguments[..] else {
            panic!("one argument");
        };
        let literal = value_of(&model, argument);
        assert!(model.kind(literal).is_a(ElementKind::LiteralExpression));
        assert_ne!(literal_of(&model, literal), Some(wanted.clone()));
        // and a reader that wants the number has it
        assert_eq!(literal_of(&model, value), Some(wanted.clone()));
        assert_eq!(
            declared_value(&model, named(&model, name)),
            Some(Declared::Literal(wanted))
        );
    }
    assert_eq!(
        declared_value(&model, named(&model, "c")),
        Some(Declared::Literal(Literal::Int(2)))
    );
    // no literal the grammar cannot write is anywhere in the model
    for id in model.ids() {
        match model.maybe(id, "value") {
            Some(Value::Int(int)) => assert!(*int >= 0),
            Some(Value::Real(real)) => assert!(*real >= 0.0),
            _ => {}
        }
    }
}

/// `-x`, `-(1 + 2)` and `- -2` are no numbers, or not that simply.
#[test]
fn only_a_minus_over_a_number_reads_as_one() {
    let model = built(
        "part def M { attribute x; attribute a = -x; attribute b = +2; attribute c = - -2; }",
    );
    assert_eq!(
        literal_of(&model, value_of(&model, named(&model, "a"))),
        None
    );
    assert_eq!(
        literal_of(&model, value_of(&model, named(&model, "b"))),
        None
    );
    assert_eq!(
        literal_of(&model, value_of(&model, named(&model, "c"))),
        Some(Literal::Int(2))
    );
    assert_eq!(
        declared_value(&model, named(&model, "a")),
        Some(Declared::Text("-x".to_string()))
    );
}

/// `FeatureChainExpression = ownedRelationship +=
/// NonFeatureChainPrimaryArgumentMember '.' ownedRelationship +=
/// FeatureChainMember`, with `FeatureChainMember : Membership =
/// FeatureReferenceMember | OwnedFeatureChainMember`.
#[test]
fn a_dotted_name_chains_from_its_first_name() {
    let model = built(
        "part def T { ref part u : T; attribute v; }
         part x : T;
         attribute one = x.u;
         attribute two = x.u.v;
         attribute plain = x;",
    );
    // `x` alone is a reference to a feature
    let plain = value_of(&model, named(&model, "plain"));
    assert_eq!(model.kind(plain), ElementKind::FeatureReferenceExpression);

    for (name, member) in [
        ("one", ElementKind::Membership),
        ("two", ElementKind::Feature),
    ] {
        let chain = value_of(&model, named(&model, name));
        assert_eq!(model.kind(chain), ElementKind::FeatureChainExpression);
        assert_eq!(
            model.maybe(chain, "operator"),
            Some(&Value::String(".".to_string()))
        );
        // what it chains from, what it chains to, and what it comes to
        assert_eq!(
            owned_kinds(&model, chain),
            [ElementKind::Feature, member, ElementKind::Feature]
        );
        let [from, to, result] = model.owned(chain)[..3] else {
            panic!("three members");
        };
        assert_eq!(
            membership_kind(&model, from),
            ElementKind::ParameterMembership
        );
        assert_eq!(
            model.kind(value_of(&model, from)),
            ElementKind::FeatureReferenceExpression
        );
        assert_eq!(model.member_role(result), Some(Role::Return));
        // one name after the dot is referred to; several are a chain the
        // expression owns as a member and not as a feature
        if member == ElementKind::Feature {
            assert_eq!(membership_kind(&model, to), ElementKind::OwningMembership);
        }
        assert_eq!(
            expression_text(&model, chain).as_deref(),
            Some(if name == "one" { "x.u" } else { "x.u.v" })
        );
    }
    assert_eq!(
        of_kind(&model, ElementKind::FeatureChainExpression).len(),
        2
    );
}

/// `(x).u.v` is one chain expression off the parenthesised one, not a
/// chain expression for every dot.
#[test]
fn a_chain_off_an_expression_is_one_expression() {
    let model = built(
        "part def T { ref part u : T; attribute v; }
         part x : T;
         attribute a = (x).u.v;
         attribute b = f(x).u;",
    );
    assert_eq!(
        of_kind(&model, ElementKind::FeatureChainExpression).len(),
        2
    );
    let a = value_of(&model, named(&model, "a"));
    assert_eq!(
        owned_kinds(&model, a),
        [
            ElementKind::Feature,
            ElementKind::Feature,
            ElementKind::Feature
        ]
    );
    let b = value_of(&model, named(&model, "b"));
    assert_eq!(
        owned_kinds(&model, b),
        [
            ElementKind::Feature,
            ElementKind::Membership,
            ElementKind::Feature
        ]
    );
    assert_eq!(
        model.kind(value_of(&model, model.owned(b)[0])),
        ElementKind::InvocationExpression
    );
}

/// `xs.{in x; x}` is a collect and `xs.?{in x; x}` a select, and neither
/// is a chain.
#[test]
fn a_step_into_a_body_is_no_chain() {
    let model = built("part def M { attribute xs; attribute a = xs.{in x; x}; }");
    assert!(of_kind(&model, ElementKind::FeatureChainExpression).is_empty());
    assert_eq!(of_kind(&model, ElementKind::CollectExpression).len(), 1);
}

/// `ResultExpressionMember : ResultExpressionMembership = MemberPrefix
/// ownedRelatedElement += OwnedExpression`.
#[test]
fn a_result_is_owned_through_one_membership() {
    for (body, kind, text) in [
        ("in q; q + 1", ElementKind::OperatorExpression, "q + 1"),
        ("in q; q", ElementKind::FeatureReferenceExpression, "q"),
        ("in q; q.r", ElementKind::FeatureChainExpression, "q.r"),
        ("in q; f(q)", ElementKind::InvocationExpression, "f(q)"),
        // parentheses build nothing, and are kept in the text
        ("in q; (q + 1)", ElementKind::OperatorExpression, "(q + 1)"),
        ("(true)", ElementKind::LiteralBoolean, "(true)"),
        ("true", ElementKind::LiteralBoolean, "true"),
        ("\"s\"", ElementKind::LiteralString, "\"s\""),
    ] {
        let model = built(&format!("calc def C {{ {body} }}"));
        let calc = named(&model, "C");
        let results: Vec<ElementId> = model
            .ids()
            .filter(|&id| model.member_role(id) == Some(Role::Result))
            .collect();
        let [result] = results[..] else {
            panic!("{body}: one result, not {}", results.len());
        };
        assert_eq!(model.kind(result), kind, "{body}");
        assert_eq!(model.owner(result), Some(calc), "{body}");
        assert_eq!(
            membership_kind(&model, result),
            ElementKind::ResultExpressionMembership
        );
        assert_eq!(
            result_expression_text(&model, calc).as_deref(),
            Some(text),
            "{body}"
        );
    }
}

/// The same of a function body KerML writes, and of a body expression:
/// `{ in x; x > 0 }` comes to the comparison, which it owns.
#[test]
fn a_body_comes_to_the_expression_it_ends_with() {
    let parsed = parse_dialect("function F { in a; a }", Dialect::KerML);
    assert!(parsed.ok());
    let model = build_model(&parsed).0;
    let function = named(&model, "F");
    let result = *model.owned(function).last().unwrap();
    assert_eq!(model.kind(result), ElementKind::FeatureReferenceExpression);
    assert_eq!(model.member_role(result), Some(Role::Result));

    let model = built("part def M { attribute xs; attribute a = xs->select { in x; x > 0 }; }");
    let body = model
        .ids()
        .find(|&id| model.kind(id) == ElementKind::Expression)
        .expect("the body");
    let result = *model
        .owned(body)
        .iter()
        .find(|&&it| model.member_role(it) == Some(Role::Result))
        .expect("what the body comes to");
    assert_eq!(model.kind(result), ElementKind::OperatorExpression);
}

/// `ExpressionParameterMember : ParameterMembership = ownedRelatedElement
/// += OwnedExpression`: what an `if` or a loop asks is handed to it as the
/// expression written.
#[test]
fn a_condition_is_the_parameter_itself() {
    let model = built(
        "action def A {
            attribute n;
            if n > 1 { }
            while n { } until true;
            for i in (1, 2) { }
         }",
    );
    let asked = |node: ElementKind| -> Vec<(ElementKind, Option<String>)> {
        let node = of_kind(&model, node)[0];
        model
            .owned(node)
            .iter()
            .copied()
            .filter(|&it| model.kind(it).is_a(ElementKind::Expression))
            .map(|it| {
                assert_eq!(model.maybe(it, "direction"), Some(&Value::EnumLit("in")));
                assert_eq!(
                    membership_kind(&model, it),
                    ElementKind::ParameterMembership
                );
                (model.kind(it), expression_text(&model, it))
            })
            .collect()
    };
    assert_eq!(
        asked(ElementKind::IfActionUsage),
        [(ElementKind::OperatorExpression, Some("n > 1".to_string()))]
    );
    assert_eq!(
        asked(ElementKind::WhileLoopActionUsage),
        [
            (
                ElementKind::FeatureReferenceExpression,
                Some("n".to_string())
            ),
            (ElementKind::LiteralBoolean, Some("true".to_string())),
        ]
    );
    assert_eq!(
        asked(ElementKind::ForLoopActionUsage),
        [(ElementKind::OperatorExpression, Some("(1, 2)".to_string()))]
    );
    // nothing is the result of an expression that only stands around it
    assert!(model
        .ids()
        .all(|id| model.member_role(id) != Some(Role::Result)));
    assert!(of_kind(&model, ElementKind::Expression).is_empty());
}

/// `GuardExpressionMember : TransitionFeatureMembership = 'if' { kind =
/// 'guard' } ownedRelatedElement += OwnedExpression`, in a state and in
/// an action body alike.
#[test]
fn a_guard_is_the_expression_written() {
    let model = built(
        "state def S {
            attribute n;
            state a; state b;
            transition first a if n > 0 then b;
            transition first b if n then a;
         }
         action def A {
            attribute ok;
            action a; action b;
            first a;
            if ok then b;
         }",
    );
    let guards: Vec<(ElementKind, Option<String>)> = of_kind(&model, ElementKind::TransitionUsage)
        .into_iter()
        .map(|transition| {
            let guard = model
                .maybe(transition, "guardExpression")
                .and_then(Value::as_ids)
                .expect("a guard")[0];
            assert_eq!(model.owner(guard), Some(transition));
            assert_eq!(
                membership_kind(&model, guard),
                ElementKind::TransitionFeatureMembership
            );
            assert_eq!(sysml_model::transition_role(&model, guard), Some("guard"));
            (model.kind(guard), expression_text(&model, guard))
        })
        .collect();
    assert_eq!(
        guards,
        [
            (ElementKind::OperatorExpression, Some("n > 0".to_string())),
            (
                ElementKind::FeatureReferenceExpression,
                Some("n".to_string())
            ),
            (
                ElementKind::FeatureReferenceExpression,
                Some("ok".to_string())
            ),
        ]
    );
    assert!(of_kind(&model, ElementKind::Expression).is_empty());
}

/// `:=` says the value is an initial one and nothing of the feature:
/// `FeatureValue = ... | isInitial ?= ':=' ...`. Whether a usage may vary
/// is derived (`deriveUsageMayTimeVary`), so nothing is held for it.
#[test]
fn an_initial_value_makes_nothing_variable() {
    let model =
        built("part def P { attribute a := 1; attribute b = 1; constant attribute c = 1; }");
    for name in ["a", "b"] {
        assert_eq!(model.maybe(named(&model, name), "isVariable"), None);
    }
    let initial = model.owned(named(&model, "a"))[0];
    assert_eq!(model.maybe(initial, "isInitial"), Some(&Value::Bool(true)));
    // `constant` is another matter: `isConstant ?= 'constant'`, and a
    // constant feature is a variable one whose value does not change
    assert!(model.flag(named(&model, "c"), "isVariable"));
}

/// `ref part r : Car;` in a package and `part c : Car;` beside it are
/// both referential, and the model says which of them wrote `ref`.
#[test]
fn what_wrote_ref_is_known() {
    let model = built(
        "part def Car;
         ref part r : Car;
         part c : Car;
         part def Garage { ref part parked : Car; part owned : Car; in ref item x; ref y; }",
    );
    for (name, wrote) in [
        ("r", true),
        ("c", false),
        ("parked", true),
        ("owned", false),
        ("x", true),
        ("y", true),
        ("Car", false),
    ] {
        assert_eq!(model.written_ref(named(&model, name)), wrote, "{name}");
    }
    // both are referential, which is why the keyword cannot be read back
    for name in ["r", "c"] {
        assert_eq!(
            model.maybe(named(&model, name), "isComposite"),
            Some(&Value::Bool(false))
        );
    }
    // and it is no property of the element: nothing a document is
    // written from holds it
    for name in ["r", "parked"] {
        assert!(model
            .props(named(&model, name))
            .all(|(property, _)| !property.to_lowercase().contains("ref")));
    }
}
