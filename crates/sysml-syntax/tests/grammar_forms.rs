//! Text the two grammars write that this parser once refused or read as
//! something else, and text they have no production for that it once
//! read without a word.
//!
//! The published corpus writes neither kind, which is how both went
//! unnoticed: the first is the less common alternative of a production
//! the corpus uses the common one of, and the second is what nobody
//! publishes.

use sysml_syntax::{parse, parse_dialect, Dialect, Parse, SyntaxKind, SyntaxNode};

fn reads(text: &str) -> Parse {
    reads_as(text, Dialect::SysML)
}

fn reads_kerml(text: &str) -> Parse {
    reads_as(text, Dialect::KerML)
}

fn reads_as(text: &str, dialect: Dialect) -> Parse {
    let parsed = parse_dialect(text, dialect);
    assert!(parsed.ok(), "{text:?}: {:?}", parsed.errors());
    assert_eq!(
        parsed.syntax().text().to_string(),
        text,
        "lossless violated"
    );
    parsed
}

/// The text is reported, with `wanted` in what is said of it, and the
/// tree still holds every byte of it.
fn says(text: &str, dialect: Dialect, wanted: &str) {
    let parsed = parse_dialect(text, dialect);
    let said: Vec<&str> = parsed
        .errors()
        .iter()
        .map(|it| it.message.as_str())
        .collect();
    assert!(
        said.iter().any(|it| it.contains(wanted)),
        "{text:?}: {said:?}"
    );
    assert_eq!(
        parsed.syntax().text().to_string(),
        text,
        "lossless violated"
    );
}

fn nodes(parsed: &Parse, kind: SyntaxKind) -> Vec<SyntaxNode> {
    parsed
        .syntax()
        .descendants()
        .filter(|it| it.kind() == kind)
        .collect()
}

/// The names a text declares, in the order it declares them.
fn declared(parsed: &Parse) -> Vec<String> {
    nodes(parsed, SyntaxKind::NAME)
        .iter()
        .map(|it| it.text().to_string())
        .collect()
}

/// The kinds of the nodes straight under the first node of `kind`.
fn shape(parsed: &Parse, kind: SyntaxKind) -> Vec<SyntaxKind> {
    nodes(parsed, kind)
        .first()
        .unwrap_or_else(|| panic!("no {kind:?}"))
        .children()
        .map(|it| it.kind())
        .collect()
}

/// `NaryConnectorPart = '(' ConnectorEndMember ',' ConnectorEndMember ( ','
/// ConnectorEndMember )* ')'`, each end a `ConnectorEnd = (
/// OwnedCrossMultiplicityMember )? ( declaredName = NAME REFERENCES )?
/// OwnedReferenceSubsetting`: any end may be counted or named, not only
/// the first.
#[test]
fn any_end_of_an_nary_connector_may_be_counted_or_named() {
    for text in [
        "part def P { connect (a, x ::> b, c); }",
        "part def P { allocate (a, [1] b, c); }",
        "part def P { interface i connect (a, [1] b, c); }",
        "part def P { connect (a, x references b, c); }",
    ] {
        let parsed = reads(text);
        let ends = nodes(&parsed, SyntaxKind::PARAM_LIST);
        assert_eq!(ends.len(), 1, "{text}");
        assert_eq!(ends[0].children().count(), 3, "{text}");
    }
    // and a list of plain ends is the list it always was
    reads("part def P { connect (a, b, c); }");
}

/// `SourceEnd : ReferenceUsage = ( ownedRelationship += OwnedMultiplicity
/// )?`: a succession counts the end it runs from, before the `then` of
/// a `TargetSuccession` and after the `then` of a `SourceSuccessionMember`.
#[test]
fn a_succession_counts_the_end_it_runs_from() {
    let parsed = reads("part def P { occurrence a; then [1] occurrence c; }");
    assert_eq!(declared(&parsed), ["P", "a", "c"]);
    let parsed = reads("action def A { action a; then [0..1] action b; }");
    assert_eq!(declared(&parsed), ["A", "a", "b"]);
    let parsed = reads("action def A { action a; action b; first a; [1] then b; }");
    assert_eq!(
        shape(&parsed, SyntaxKind::CONTROL_STMT),
        [SyntaxKind::NAME_REF, SyntaxKind::BODY]
    );
    let counted = nodes(&parsed, SyntaxKind::CONTROL_STMT)
        .into_iter()
        .find(|it| {
            it.children()
                .any(|part| part.kind() == SyntaxKind::MULTIPLICITY)
        })
        .expect("the `[1] then b;` statement");
    assert_eq!(counted.text().to_string(), "[1] then b;");
}

/// `IfNode = ActionNodePrefix 'if' ExpressionParameterMember
/// ActionBodyParameterMember ( 'else' ... )?` and `WhileLoopNode` the
/// same, with `ActionNodePrefix = OccurrenceUsagePrefix
/// ActionNodeUsageDeclaration?`: a node named before what it asks is
/// handed its body as a declaration like one that is not.
#[test]
fn a_node_named_before_what_it_asks_is_handed_a_declared_body() {
    let parsed = reads("action def A { action i2 if true action t1 { } else action e1 { } }");
    assert_eq!(declared(&parsed), ["A", "i2", "t1", "e1"]);
    reads("action def A { action if true action { } }");
    let parsed = reads("action def A { action w while true action wb { } until false; }");
    assert_eq!(declared(&parsed), ["A", "w", "wb"]);
}

/// `SatisfyRequirementUsage = OccurrenceUsagePrefix 'assert' ( isNegated
/// ?= 'not' )? 'satisfy' ( OwnedReferenceSubsetting ... | 'requirement'
/// UsageDeclaration ) ...`: what follows `satisfy` is read as it is with
/// no `assert` before it.
#[test]
fn an_asserted_satisfaction_may_declare_its_requirement() {
    for text in [
        "part def P { assert satisfy requirement rr : r by z; }",
        "part def P { assert not satisfy requirement rr : r by z; }",
    ] {
        assert_eq!(declared(&reads(text)), ["P", "rr"], "{text}");
    }
    assert_eq!(
        declared(&reads("part def P { assert satisfy r by z; }")),
        ["P"]
    );
}

/// `ForVariableDeclaration : ReferenceUsage = UsageDeclaration`, whose
/// `Identification` is a short name, a name or both.
#[test]
fn a_loop_variable_is_declared_with_either_name_or_both() {
    let parsed = reads("action def A { for <k> kk in (1, 2) { } }");
    assert_eq!(declared(&parsed), ["A", "kk"]);
    assert_eq!(nodes(&parsed, SyntaxKind::SHORT_NAME).len(), 1);
    reads("action def A { for <k> in (1, 2) { } }");
    reads("action def A { action l for <k> kk : T in (1, 2) { } }");
}

/// `MetadataUsage = UsageExtensionKeyword* ( '@' | 'metadata' )
/// MetadataUsageDeclaration ...` and KerML's `MetadataFeature` the same:
/// after `@` stands the declaration that stands after `metadata`, an
/// `Identification` and a typing.
#[test]
fn an_at_sign_declares_what_the_metadata_keyword_declares() {
    for text in [
        "part x { @m3 : M; }",
        "part x { @ m2 : M; }",
        "part x { @<s> m5 : M; }",
        "part x { @m typed by M; }",
        "part x { @m defined by M; }",
    ] {
        let parsed = reads(text);
        assert_eq!(declared(&parsed).len(), 2, "{text}");
        assert!(
            nodes(&parsed, SyntaxKind::METADATA_ANNOTATION).is_empty(),
            "{text}"
        );
    }
    // a short name alone is an `Identification` too
    let parsed = reads("part x { @<q> : M; }");
    assert_eq!(nodes(&parsed, SyntaxKind::SHORT_NAME).len(), 1);
    reads_kerml("class C { @<m> mm : M; }");
    reads_kerml("class C { @<m> : M; }");
    // and with no typing after it, the name is the definition still
    let parsed = reads("part x { @M; }");
    assert_eq!(nodes(&parsed, SyntaxKind::METADATA_ANNOTATION).len(), 1);
}

/// `PayloadFeature = Identification? PayloadFeatureSpecializationPart
/// ValuePart? | ownedRelationship += OwnedFeatureTyping ( ownedRelationship
/// += OwnedMultiplicity )? | ownedRelationship += OwnedMultiplicity
/// ownedRelationship += OwnedFeatureTyping`.
#[test]
fn a_payload_is_counted_before_its_type_or_after_it() {
    use SyntaxKind::*;
    // typed and then counted: no name
    let parsed = reads("action def A { accept S [1]; }");
    assert_eq!(declared(&parsed), ["A"]);
    assert_eq!(shape(&parsed, CONTROL_STMT), [TYPING, MULTIPLICITY, BODY]);
    // counted and then typed
    let parsed = reads("action def A { accept [1] S; }");
    assert_eq!(declared(&parsed), ["A"]);
    assert_eq!(shape(&parsed, CONTROL_STMT), [MULTIPLICITY, TYPING, BODY]);
    // named, counted and then typed: `MultiplicityPart FeatureSpecialization+`
    let parsed = reads("action def A { accept s [1] : S; }");
    assert_eq!(declared(&parsed), ["A", "s"]);
    let parsed = reads("action def A { accept s : S [1] = 3; }");
    assert_eq!(declared(&parsed), ["A", "s"]);
    // the same of what a flow or a message carries
    for text in [
        "part def P { flow f of [1] I from a to b; }",
        "part def P { message m of [1] I from a to b; }",
    ] {
        let parsed = reads(text);
        assert_eq!(shape(&parsed, PAYLOAD), [MULTIPLICITY, TYPING], "{text}");
    }
    let parsed = reads("part def P { flow f of I [2] from a to b; }");
    assert_eq!(shape(&parsed, PAYLOAD), [TYPING, MULTIPLICITY]);
}

/// `ReturnParameterMember = MemberPrefix? 'return' ownedRelatedElement +=
/// UsageElement` and `VariantUsageMember = MemberPrefix? 'variant'
/// ownedVariantUsage = VariantUsageElement`: what follows the word is a
/// usage with its own prefixes, and the name after them is its name.
#[test]
fn a_name_after_a_role_word_and_a_prefix_is_declared() {
    for (text, name) in [
        ("calc def E { return ref q; }", "q"),
        ("calc def E { return in x; }", "x"),
        ("calc def E { return abstract y; }", "y"),
        ("part def V { variant ref d; }", "d"),
        ("part def V { variant individual i; }", "i"),
        ("part def V { variant snapshot s; }", "s"),
        // `( UsageExtensionKeyword* 'constraint' | UsageExtensionKeyword+ )
        // ConstraintUsageDeclaration`: a user-defined keyword alone makes
        // what follows a declaration
        ("requirement def R { assume #M ac; }", "ac"),
        ("requirement def R { require #M rc; }", "rc"),
        ("requirement def R { frame #M cn; }", "cn"),
        ("requirement def R { verify #M v3; }", "v3"),
    ] {
        let parsed = reads(text);
        assert_eq!(
            declared(&parsed).last().map(String::as_str),
            Some(name),
            "{text}"
        );
    }
    // without one, the name is what the usage refers to
    assert_eq!(declared(&reads("requirement def R { assume ac; }")), ["R"]);
    assert_eq!(declared(&reads("part def V { variant w; }")), ["V"]);
    // `variant bind a = b;` is a binding that is a variant
    let parsed = reads("part def V { variant bind a = b; }");
    assert_eq!(nodes(&parsed, SyntaxKind::CONNECTOR_STMT).len(), 1);
}

/// `MetadataBodyUsage : ReferenceUsage = 'ref'? ( ':>>' | 'redefines' )?
/// ownedRelationship += OwnedRedefinition ...`: with or without the
/// `ref`, the name is the feature being given a value.
#[test]
fn a_metadata_body_redefines_the_feature_it_names_after_ref() {
    for text in [
        "part x { metadata M { ref b = P; } }",
        "part x { metadata M { b = P; } }",
        "part x { metadata M { ref :>> b = P; } }",
        "part x { @M { ref b = P; } }",
    ] {
        let parsed = reads(text);
        assert_eq!(declared(&parsed), ["x"], "{text}");
        assert_eq!(nodes(&parsed, SyntaxKind::REDEFINITION).len(), 1, "{text}");
    }
    // outside one, `ref b = P;` declares `b`
    assert_eq!(declared(&reads("part x { ref b = P; }")), ["x", "b"]);
}

/// `ActionNodeMember : FeatureMembership = MemberPrefix ownedRelatedElement
/// += ActionNode`, after an optional `SourceSuccessionMember`: the
/// visibility written after `then` is the declared member's.
#[test]
fn a_visibility_after_then_is_of_the_member_it_declares() {
    let parsed = reads("part def P { occurrence a; then private part u; }");
    let declares = nodes(&parsed, SyntaxKind::USAGE)
        .into_iter()
        .find(|it| it.text().to_string().ends_with("part u;"))
        .expect("`part u` is declared");
    assert_eq!(declares.text().to_string(), "private part u;");
}

/// Forms of KerML the grammar writes and the parser refused.
#[test]
fn kerml_forms_the_grammar_writes() {
    // `FeatureSpecialization+`, any of which may be `Typings`
    reads_kerml("feature f : A : B;");
    reads("part x : A : B;");
    // `InstantiatedTypeMember : Membership = memberElement = [QualifiedName]`
    reads_kerml("feature y = seq->P::F(1);");
    // `ClassificationExpression = ( ownedRelationship += ArgumentMember )?
    // ( ClassificationTestOperator ... | CastOperator ... )`
    for text in [
        "feature x = istype B;",
        "feature x = hastype B;",
        "feature x = as B;",
        "feature x = @ B;",
    ] {
        reads_kerml(text);
    }
    // `LibraryPackage = 'standard'? 'library' ( ownedRelationship +=
    // PrefixMetadataMember )* PackageDeclaration PackageBody`
    let parsed = reads_kerml("standard library #M package L;");
    assert_eq!(nodes(&parsed, SyntaxKind::PREFIX_METADATA).len(), 1);
    reads("library #M package L;");
}

/// What follows the last thing a statement may say is said to be there,
/// not dropped.
#[test]
fn what_a_statement_has_no_place_for_is_reported() {
    for (text, wanted) in [
        (
            "feature x1 = a ? b else c;",
            "a conditional expression is written",
        ),
        ("feature y = F(a = 1, 2);", "all named or all positional"),
        ("feature y = F(1, a = 2);", "all named or all positional"),
        ("private import A, Q;", "unexpected `,`"),
        ("alias AA for A::B, A::C;", "unexpected `,`"),
        ("class C { @A::B, A::C; }", "unexpected `,`"),
        ("feature f22 all;", "unexpected `all`"),
        // `QualifiedName = ( '$' '::' )? ( NAME '::' )* NAME`
        ("feature x = $;", "`$` is the root namespace"),
        ("feature x : $;", "`$` is the root namespace"),
        ("private import $;", "`$` is the root namespace"),
        ("private import $::*;", "`$` is the root namespace"),
        (
            "feature big = 9223372036854775808;",
            "larger than this implementation holds",
        ),
        (
            "feature r = 1.0E400;",
            "larger than this implementation holds",
        ),
    ] {
        says(text, Dialect::KerML, wanted);
    }
    for text in [
        "feature z = F(1, 2) + F(a = 1, b = 2) + F();",
        "dependency a, b to c, d;",
        "connector all from a to b;",
        "feature all g;",
        "feature ok = $::A::b;",
        "private import $::A::*;",
        "feature most = 9223372036854775807;",
        "feature r = 1.0E300;",
        "feature c = if a ? b else c;",
    ] {
        reads_kerml(text);
    }
}

/// `Import = visibility = VisibilityIndicator 'import' ...` in both
/// grammars, and what may follow the name: `'::' '*' ( '::' '**' )?` for
/// a namespace, `( '::' '**' )?` for a membership.
#[test]
fn an_import_says_who_it_is_for_and_ends_where_the_grammar_ends_it() {
    for dialect in [Dialect::SysML, Dialect::KerML] {
        says(
            "import Q::*;",
            dialect,
            "expected `private`, `public` or `protected`",
        );
        says("package P { import Q; }", dialect, "before `import`");
        for (text, wanted) in [
            ("private import Q::*::*;", "nothing follows the `*`"),
            ("private import A::**::*;", "nothing follows the `*`"),
            ("private import A::*::**::**;", "nothing follows the `*`"),
            ("private import *;", "expected the name of what is imported"),
            (
                "private import **;",
                "expected the name of what is imported",
            ),
        ] {
            says(text, dialect, wanted);
        }
        for text in [
            "private import Q;",
            "public import Q::*;",
            "protected import Q::**;",
            "private import all Q::*::**;",
            "private import Q::*[@M];",
        ] {
            reads_as(text, dialect);
        }
    }
    // `Expose = 'expose' ...` writes none: it is always protected
    reads("view v { expose Q::*; }");
}

/// `Definition = DefinitionDeclaration DefinitionBody`, with
/// `DefinitionDeclaration = Identification SubclassificationPart?` and
/// `BasicDefinitionPrefix = 'abstract' | 'variation'`: what a usage
/// says of itself besides, a definition does not.
#[test]
fn a_definition_takes_no_clause_or_prefix_of_a_usage() {
    let of_a_usage = "this is said of a usage";
    for (text, wanted) in [
        ("part def A = 1;", of_a_usage),
        ("part def A [1];", of_a_usage),
        ("part def A : B;", of_a_usage),
        ("part def A :>> B;", of_a_usage),
        ("part def A subsets B;", of_a_usage),
        ("part def A ordered;", of_a_usage),
        ("flow def A of B from c to d;", of_a_usage),
        ("in part def A;", "`in` is not said of this definition"),
        ("ref part def A;", "`ref` is not said of this definition"),
        (
            "derived constant end part def A;",
            "`end` is not said of this definition",
        ),
        ("timeslice part def T;", "`timeslice` is not said"),
        // `DefinitionPrefix` has no `individual`; an occurrence's has
        ("individual attribute def K;", "`individual` is not said"),
        ("individual port def PD;", "`individual` is not said"),
        // `EnumerationDefinition = DefinitionExtensionKeyword* 'enum' 'def'`
        ("abstract enum def E;", "`abstract` is not said"),
        ("variation enum def F;", "`variation` is not said"),
        ("use def U;", "expected `case` after `use`"),
        ("use u;", "expected `case` after `use`"),
        ("package P :> Q;", "a package has a name and a body"),
        ("package R = 1;", "a package has a name and a body"),
        ("package S [1];", "a package has a name and a body"),
    ] {
        says(text, Dialect::SysML, wanted);
    }
    for text in [
        "abstract part def A :> B, C;",
        "variation part def A specializes B;",
        "individual part def I;",
        "individual def Wheel_1 :> Wheel;",
        "abstract individual occurrence def O;",
        "#M def D :> E;",
        "abstract #M port def PD;",
        "enum def E :> F { a; b; }",
        "use case def U; use case u : U;",
        "package P { }",
    ] {
        reads(text);
    }
}

/// KerML's `ClassifierDeclaration` has a multiplicity, a superclassing or
/// conjugation part and the `TypeRelationshipPart`s; the clauses of a
/// `FeatureDeclaration` are a feature's.
#[test]
fn a_classifier_takes_no_clause_of_a_feature() {
    let of_a_feature = "this is said of a feature";
    for (text, wanted) in [
        ("datatype D1 : E;", of_a_feature),
        ("class C7 chains g.b;", of_a_feature),
        ("class C8 inverse of f;", of_a_feature),
        ("class C9 featured by E;", of_a_feature),
        ("class C10 ordered nonunique;", of_a_feature),
        ("class C11 = 1;", of_a_feature),
        ("class C6 => E;", of_a_feature),
        ("class C5 :>> E;", of_a_feature),
        // `TypePrefix = ( isAbstract ?= 'abstract' )? PrefixMetadataMember*`
        (
            "composite class Y;",
            "`composite` is not said of this definition",
        ),
        ("member class D;", "`member` is not said of this definition"),
    ] {
        says(text, Dialect::KerML, wanted);
    }
    for text in [
        "abstract class X;",
        "class C12 [1] :> A;",
        "class C specializes A, B;",
        "type T unions A, B disjoint from C;",
        "classifier K conjugates L;",
        "datatype N :> V, A intersects V, A;",
        "struct all S :> T;",
        "#M class Tagged;",
    ] {
        reads_kerml(text);
    }
}

/// What a body lists as its members is what may be written in it, and a
/// statement says both of the things it relates.
#[test]
fn a_member_stands_where_its_body_lists_it_and_a_statement_is_finished() {
    for (text, wanted) in [
        // `ElementFilterMember` is in `PackageBodyElement` and in a view's
        // body, and in no other
        (
            "part def P { filter true; }",
            "a `filter` is a member of a package or of a view",
        ),
        (
            "action def A { filter @M; }",
            "a `filter` is a member of a package or of a view",
        ),
        // `isParallel ?= 'parallel'` is in `StateDefinition` and `StateUsage`
        ("action def A parallel { }", "`parallel` is said of a state"),
        ("part p parallel { }", "`parallel` is said of a state"),
        ("part def P { perform; }", "expected what `perform` names"),
        ("part def P { exhibit; }", "expected what `exhibit` names"),
        ("part def P { include; }", "expected what `include` names"),
        ("part def P { event; }", "expected what `event` names"),
        ("part def P { assert; }", "expected what `assert` names"),
        ("part def P { satisfy; }", "expected what `satisfy` names"),
        (
            "part def P { connect a; }",
            "expected `to` in this statement",
        ),
        (
            "part def P { allocate a; }",
            "expected `to` in this statement",
        ),
        ("part def P { bind a; }", "expected `=` in this statement"),
        (
            "part def P { dependency a; }",
            "expected `to` in this statement",
        ),
        (
            "part def P { dependency from a; }",
            "expected `to` in this statement",
        ),
        (
            "part def P { first a then; }",
            "expected what follows `then`",
        ),
        ("part def P { then; }", "expected what follows `then`"),
        ("part def P { flow a to; }", "expected what follows `to`"),
        (
            "part def P { connection c connect; }",
            "expected what follows `connect`",
        ),
        ("action def A { accept; }", "expected what follows `accept`"),
        // `MultiplicityPart = OwnedMultiplicity | OwnedMultiplicity? (
        // isOrdered ?= 'ordered' ... )`
        (
            "part x ordered [1];",
            "a multiplicity stands before `ordered`",
        ),
        // `MultiplicityExpressionMember = ( LiteralExpression |
        // FeatureReferenceExpression )`
        (
            "part x [1 + 1];",
            "a multiplicity bound is a literal or the name of a feature",
        ),
        (
            "part x [(1)];",
            "a multiplicity bound is a literal or the name of a feature",
        ),
        (
            "part x [-1];",
            "a multiplicity bound is a literal or the name of a feature",
        ),
        (
            "part x [f()];",
            "a multiplicity bound is a literal or the name of a feature",
        ),
        (
            "part x [1..2..3];",
            "a multiplicity bound is a literal or the name of a feature",
        ),
    ] {
        says(text, Dialect::SysML, wanted);
    }
    for text in [
        "filter @M;",
        "package K { filter @M; }",
        "view def V { filter @M; }",
        "view v : V { filter @M; }",
        "state s parallel { }",
        "state def S parallel { }",
        "part q { exhibit state e parallel { } }",
        "part def P { perform a.b; exhibit s; include u; event e; assert c; satisfy r by z; }",
        "part def P { connect a to b; allocate a to b; bind a = b; connect (a, b, c); }",
        "part def P { dependency a to b; dependency d from a, b to c; }",
        "state def S { entry; do; exit; state a; then a; }",
        "action def A { send; terminate; }",
        "part x [1] ordered nonunique;",
        "part x [0..*]; part y [n]; part z [1..P::n]; part w [*];",
    ] {
        reads(text);
    }
    says(
        "namespace N { filter true; }",
        Dialect::KerML,
        "a `filter` is a member of a package",
    );
    says(
        "class K { filter true; }",
        Dialect::KerML,
        "a `filter` is a member of a package",
    );
    reads_kerml("package K { filter true; }");
}

/// KerML reserves `first`, `then`, `else`, `for` and `if` for clauses of
/// its own and has none of the statements SysML begins with them; and a
/// reserved word is no feature's name in either notation.
#[test]
fn kerml_has_no_statement_of_sysml_and_a_reserved_word_is_no_name() {
    let of_sysml = "begins a statement of SysML";
    for (text, wanted) in [
        (
            "behavior B { step s1; step s2; first s1 then s2; }",
            of_sysml,
        ),
        ("behavior B { step s1; then step s3; }", of_sysml),
        ("behavior B { for i in (1, 2) { } }", of_sysml),
        ("behavior B { if true { } }", "no `if` statement"),
        ("feature for;", "`for` is reserved"),
        ("feature by;", "`by` is reserved"),
        ("feature else;", "`else` is reserved"),
        ("feature first;", "`first` is reserved"),
        ("feature from;", "`from` is reserved"),
        ("feature language;", "`language` is reserved"),
        ("feature of;", "`of` is reserved"),
        ("feature then;", "`then` is reserved"),
        ("feature to;", "`to` is reserved"),
        ("feature subtype;", "`subtype` is reserved"),
    ] {
        says(text, Dialect::KerML, wanted);
    }
    for text in [
        "behavior B { step s1; step s2; succession first s1 then s2; }",
        "function f { in x; if x ? 1 else 2 }",
        "feature 'for'; feature 'by';",
        // a word SysML reserves and KerML does not is a name in KerML
        "feature accept; feature perform; feature part;",
        "succession first a then b; flow of T from a to b; binding of a = b;",
    ] {
        reads_kerml(text);
    }
    says("part by;", Dialect::SysML, "`by` is reserved");
    says("attribute for;", Dialect::SysML, "`for` is reserved");
    // and SysML's own statements are SysML still
    reads("action def A { action a; action b; first a then b; for i in (1, 2) { } if true { } }");
    reads("action def A { action for i in (1, 2) { } }");
    // what is reported is built all the same: the tree keeps the
    // definition and what its body declares
    let reported = parse("part def A = 1 { part x; }");
    assert!(!reported.ok());
    assert_eq!(nodes(&reported, SyntaxKind::DEFINITION).len(), 1);
    assert_eq!(declared(&reported), ["A", "x"]);
}

/// `RefPrefix = ( direction = FeatureDirection )? ( isDerived ?= 'derived'
/// )? ( isAbstract ?= 'abstract' | isVariation ?= 'variation' )? (
/// isConstant ?= 'constant' )?`, then `ref`, then `individual` and the
/// portion kind of an `OccurrenceUsagePrefix`; KerML's `BasicFeaturePrefix`
/// the same way with `composite | portion` and `var | const`. A sequence
/// of options gives every prefix one place, and the two sides of a `|`
/// one place between them.
#[test]
fn a_prefix_stands_in_its_place_and_beside_none_it_excludes() {
    for (text, wanted) in [
        (
            "abstract variation part p;",
            "`variation` is not said beside `abstract`",
        ),
        (
            "variation abstract part def A;",
            "`abstract` is not said beside `variation`",
        ),
        (
            "snapshot timeslice part p;",
            "`timeslice` is not said beside `snapshot`",
        ),
        (
            "ref abstract part p;",
            "`abstract` stands before `ref`, not after it",
        ),
        (
            "abstract in part p;",
            "`in` stands before `abstract`, not after it",
        ),
        (
            "constant derived attribute z;",
            "`derived` stands before `constant`",
        ),
        ("individual ref part p;", "`ref` stands before `individual`"),
        (
            "part def P { ref in x; }",
            "`in` stands before `ref`, not after it",
        ),
        (
            "part def P { ref abstract connect a to b; }",
            "`abstract` stands before `ref`",
        ),
        (
            "calc def C { return ref in q; }",
            "`in` stands before `ref`",
        ),
        (
            "derived derived attribute x;",
            "already said of the declaration",
        ),
        (
            "abstract end part x;",
            "`abstract` is not said before `end`",
        ),
        (
            "action def A { ref merge m; }",
            "`ref` is not said of a control node",
        ),
    ] {
        says(text, Dialect::SysML, wanted);
    }
    for (text, wanted) in [
        (
            "composite portion feature f;",
            "`portion` is not said beside `composite`",
        ),
        ("var const feature f;", "`const` is not said beside `var`"),
        (
            "composite in feature f;",
            "`in` stands before `composite`, not after it",
        ),
        (
            "abstract derived feature f;",
            "`derived` stands before `abstract`",
        ),
        (
            "var composite feature f;",
            "`composite` stands before `var`",
        ),
        (
            "class C { abstract member feature f; }",
            "`member` stands before `abstract`",
        ),
        (
            "assoc A { in end feature f; }",
            "`in` is not said before `end`: only `const` stands before it",
        ),
    ] {
        says(text, Dialect::KerML, wanted);
    }
    for text in [
        "abstract part p; variation part q; abstract part def A; variation part def B;",
        "in derived abstract constant ref part p;",
        "inout derived variation ref individual snapshot part q;",
        "abstract ref individual timeslice item i;",
        "abstract individual part def A;",
        "part def P { end part e; end ref r; end [1] part x : T; }",
        "part def P { abstract ref connect a to b; individual merge m; }",
        "calc def C { return in ref q; }",
    ] {
        reads(text);
    }
    for text in [
        "in derived abstract composite var feature f;",
        "out portion const feature g;",
        "assoc A { const end feature e; end feature h; }",
        "class C { member feature m; private member feature n; }",
    ] {
        reads_kerml(text);
    }
}

/// `AttributeUsage = UsagePrefix 'attribute' Usage`, and `enum`, `bind`
/// and `first` open on a `UsagePrefix` too; `individual`, `snapshot` and
/// `timeslice` are of `OccurrenceUsagePrefix`, which the other kinds of
/// usage open on -- and with no kind at all they are an `IndividualUsage`
/// or a `PortionUsage` of their own.
#[test]
fn individual_and_the_portion_kinds_are_said_of_occurrences() {
    let of_an_occurrence = "is said of an occurrence, and this is none";
    for text in [
        "individual attribute a;",
        "snapshot attribute a;",
        "ref timeslice attribute a;",
        "enum def E { individual enum e; }",
        "part def P { individual binding b bind x = y; }",
        "part def P { snapshot succession s first x then y; }",
        "part def P { individual bind x = y; }",
        "part def P { timeslice first x then y; }",
        "part def P { individual metadata m : M; }",
    ] {
        says(text, Dialect::SysML, of_an_occurrence);
    }
    for text in [
        "abstract attribute a; ref attribute b; derived constant attribute c;",
        "individual part p; snapshot occurrence s; timeslice item i;",
        // an `IndividualUsage` and a `PortionUsage` have no kind keyword
        "ref individual x; timeslice t; individual snapshot s;",
        "part def P { ref binding b bind x = y; abstract bind x = y; }",
        "part def P { ref succession s first x then y; abstract first x then y; }",
        // `SuccessionFlowUsage = OccurrenceUsagePrefix 'succession' 'flow' ...`
        "part def P { individual succession flow f from a to b; }",
        "part def P { individual connect a to b; individual port q; }",
    ] {
        reads(text);
    }
}

/// `StateActionUsage = EmptyActionUsage ';' | StatePerformActionUsage |
/// StateAcceptActionUsage | StateSendActionUsage |
/// StateAssignmentActionUsage` is all that follows `entry`, `do` and
/// `exit`, and `TransitionUsage = 'transition' ( UsageDeclaration 'first'
/// )? ownedRelationship += FeatureChainMember ...` names the state it
/// leaves.
#[test]
fn a_state_acts_with_an_action_and_a_transition_leaves_a_state() {
    for (text, wanted) in [
        (
            "state def S { entry state s; }",
            "`entry` is followed by the action it performs",
        ),
        (
            "state def S { do part p; }",
            "`do` is followed by the action it performs",
        ),
        (
            "state def S { exit { } }",
            "`exit` is followed by the action it performs",
        ),
        (
            "state def S { entry abstract action a; }",
            "`entry` is followed by the action it performs",
        ),
        (
            "state def S { state a; accept T do part p then a; }",
            "`do` is followed by the action it performs",
        ),
        // first in its body, there is no state for it to be written after
        (
            "state def S { transition then a; state a; }",
            "expected the state the transition leaves",
        ),
        (
            "state def S { transition accept T then a; state a; }",
            "expected the state the transition leaves",
        ),
        (
            "transition if g then a;",
            "expected the state the transition leaves",
        ),
        (
            "state def S { transition; }",
            "expected the state the transition leaves",
        ),
    ] {
        says(text, Dialect::SysML, wanted);
    }
    for text in [
        "state def S { entry; do; exit; }",
        "state def S { entry a; do a.b; exit a { in x = 1; } }",
        "state def S { entry action e; do action d { } exit action x : X; }",
        "state def S { entry accept T; do send x to y; exit assign x := 1; }",
        "state def S { state a; accept T do then a; accept T do action D then a; }",
        "state def S { state a; accept T do b then a; accept T do send x to y then a; }",
        // `TargetTransitionUsage = ... ( 'transition' ( ...
        // TriggerActionMember )? ( GuardExpressionMember )? (
        // EffectBehaviorMember )? | ... )? 'then' ...` leaves the state
        // it is written after
        "state def S { state a; transition then a; }",
        "state def S { state a; transition accept T if g do h then a; }",
        "state def S { state a; transition if g then a; transition do h then a; }",
        "state def S { state a; state b; transition a then b; }",
        "state def S { state a; state b; transition t first a then b; }",
        "state def S { state a; state b; transition first a accept T if g do x then b; }",
    ] {
        reads(text);
    }
}

/// `DefaultTargetSuccession = 'else' ...` is listed after the node it
/// leads out of, and `WhileLoopNode = ... ActionBodyParameterMember (
/// 'until' ownedRelationship += ExpressionParameterMember ';' )?` puts
/// its `until` straight after the loop's body.
#[test]
fn an_else_and_an_until_follow_what_they_are_the_end_of() {
    let no_if = "an `else` follows the `if` or the action";
    let no_loop = "an `until` closes the loop whose body it follows";
    for (text, wanted) in [
        ("else a;", no_if),
        ("package P { part a; else a; }", no_if),
        ("action def A { else a; }", no_if),
        ("until true;", no_loop),
        ("action def A { action a; until true; }", no_loop),
        ("action def A { loop { } action a; until c; }", no_loop),
        ("action def A { action b { loop { } } until c; }", no_loop),
        ("action def A { if c { } until d; }", no_loop),
        ("action def A { for i in xs { } until d; }", no_loop),
    ] {
        says(text, Dialect::SysML, wanted);
    }
    for text in [
        "action def A { action a; action b; decide; if c then a; else b; }",
        "action def A { if c { } else { } if c action t { } else action e { } }",
        "action def A { loop { } until c; while c { } until d; }",
        "action def A { loop action b { } until c; while c action b { } until d; }",
        "action def A { action l loop { } until c; then while c { } until d; }",
        "action def A { then action aLoop while i > 0 { assign i := i - 1; } until b; }",
        "action def A { loop { loop { } until c; } until d; }",
    ] {
        reads(text);
    }
}

/// `Feature = ( FeaturePrefix ( 'feature' | ... ) FeatureDeclaration? | (
/// EndFeaturePrefix | BasicFeaturePrefix ) FeatureDeclaration ) ValuePart?
/// TypeBody`: without `feature` a KerML feature is declared before it is
/// given a value, so nothing after a body is a second value. SysML's
/// `Usage = UsageDeclaration UsageCompletion` may leave the declaration
/// empty, and `:= 2;` after a body is a usage of its own there.
#[test]
fn a_value_begins_no_member_of_kerml() {
    let no_member = "no member begins with its value";
    says("feature x = 1 { } := 2;", Dialect::KerML, no_member);
    says("class C { = 1; }", Dialect::KerML, no_member);
    reads_kerml("feature x = 1; feature y := 2 { } class C { feature :>> z = 3; :>> w = 4; }");
    let two = reads("attribute x = 1 { } := 2;");
    assert_eq!(nodes(&two, SyntaxKind::USAGE).len(), 2);
}

/// `MultiplicitySubset = 'multiplicity' Identification Subsets TypeBody`
/// and `MultiplicityRange = 'multiplicity' Identification
/// MultiplicityBounds TypeBody`; `ClassifierDeclaration = ... Identification
/// ( ownedRelationship += OwnedMultiplicity )? ( SuperclassingPart |
/// ConjugationPart )? TypeRelationshipPart*`.
#[test]
fn a_multiplicity_is_bounds_or_a_subset_and_a_classifier_counts_first() {
    let nothing_else = "a multiplicity gives its bounds or the one multiplicity it subsets";
    for (text, wanted) in [
        ("multiplicity m;", nothing_else),
        ("multiplicity m : T;", nothing_else),
        ("multiplicity m [1] :> n;", nothing_else),
        ("multiplicity m subsets a, b;", nothing_else),
        ("multiplicity m specializes n;", nothing_else),
        ("multiplicity m = 1;", nothing_else),
        (
            "abstract multiplicity m [1];",
            "`abstract` is not said of a multiplicity",
        ),
        (
            "class C :> D [1];",
            "the multiplicity of a classifier stands before what it specializes",
        ),
        (
            "type T :> A disjoint from B [0..1];",
            "the multiplicity of a classifier stands before what it specializes",
        ),
    ] {
        says(text, Dialect::KerML, wanted);
    }
    for text in [
        "multiplicity m [1]; multiplicity n subsets m; multiplicity <o> p :> A::m { }",
        "multiplicity [0..*]; multiplicity q :> a.b;",
        "multiplicity exactlyOne [1..1] { doc /* one */ }",
        "class C [1] :> D; type T [1] :> A disjoint from B; assoc A [0..1];",
        // a feature counts where it likes
        "feature f :> g [1]; feature h [1] :> g;",
    ] {
        reads_kerml(text);
    }
}

/// `ConstructorResult : Feature = ArgumentList` after `new`;
/// `FunctionOperationExpression = ... '->' InstantiatedTypeMember (
/// BodyArgumentMember | FunctionReferenceArgumentMember | ArgumentList )`;
/// `PositionalArgumentList = ArgumentMember ( ',' ArgumentMember )*`.
#[test]
fn an_invocation_is_handed_its_arguments_and_ends_with_the_last() {
    for (text, wanted) in [
        ("attribute x = new A;", "expected `(`: `new` is handed"),
        (
            "attribute x = new P::A + 1;",
            "expected `(`: `new` is handed",
        ),
        (
            "attribute x = xs->size;",
            "expected what the function after `->` is handed",
        ),
        (
            "attribute x = xs->size + 1;",
            "expected what the function after `->` is handed",
        ),
        ("attribute x = f(1,);", "expected an argument after the `,`"),
        (
            "attribute x = f(a = 1, b = 2,);",
            "expected an argument after the `,`",
        ),
        (
            "attribute x = xs->f(1,);",
            "expected an argument after the `,`",
        ),
        (
            "attribute x = new A(1,);",
            "expected an argument after the `,`",
        ),
    ] {
        says(text, Dialect::SysML, wanted);
        says(
            &text.replace("attribute", "feature"),
            Dialect::KerML,
            wanted,
        );
    }
    for text in [
        "attribute x = new A(); attribute y = new P::A(1); attribute z = new A(a = 1);",
        "attribute x = xs->size(); attribute y = xs->f { in v; v }; attribute z = xs->reduce max;",
        "attribute x = f(); attribute y = f(1, 2); attribute z = f(a = 1, b = 2);",
        // `SequenceExpressionList = OwnedExpression ','? | ...`: a
        // sequence may end on its comma, an index being one
        "attribute x = (1, 2,); attribute y = xs#(1,);",
    ] {
        reads(text);
        reads_kerml(&text.replace("attribute", "feature"));
    }
}

/// `Subclassification`, the typed feature of a `FeatureTyping`,
/// `TypeFeaturing`, `Dependency`, `AliasMember` and SysML's
/// `OwnedSubclassification` each take a `[QualifiedName]`; `SpecificType`
/// and `GeneralType` are `[QualifiedName] | OwnedFeatureChain`, and
/// `Conjugation`, `Disjoining` and `FeatureInverting` write `FeatureChain`
/// beside the name.
#[test]
fn a_feature_chain_stands_only_where_the_grammar_writes_one() {
    let qualified = "expected a qualified name";
    for text in [
        "subclassifier a.b :> B;",
        "subclassifier A :> b.c;",
        "specialization s subclassifier a.b specializes C;",
        "typing a.b : T;",
        "specialization t typing a.b typed by T;",
        "featuring a.b by T;",
        "featuring f by a.b;",
        "featuring ff of a.b by T;",
        "dependency a.b to c;",
        "dependency d from a to b, c.d;",
        "alias X for a.b;",
    ] {
        says(text, Dialect::KerML, qualified);
    }
    for text in [
        "dependency a.b to c;",
        "dependency d from a to b.c;",
        "alias X for a.b;",
        "part def A :> b.c;",
        "part def A specializes B, c.d;",
    ] {
        says(text, Dialect::SysML, qualified);
    }
    for text in [
        "subclassifier A :> B; specialization s subclassifier A::B specializes C;",
        "typing f : T; typing f typed by a.b; specialization t typing f : a.b;",
        "featuring f by T; featuring ff of f by T::U;",
        "dependency a to b; dependency d from A::a, b to c::d;",
        "alias X for A::b;",
        "subtype a.b :> c.d; specialization s subset a.b subsets c.d;",
        "redefinition a.b redefines c.d; conjugate a.b ~ c.d;",
        "disjoint a.b from c.d; inverse a.b of c.d; type T :> a.b;",
    ] {
        reads_kerml(text);
    }
    for text in [
        "dependency a to b; dependency d from A::a, b to c::d;",
        "alias X for A::b;",
        "part def A :> B::C, D; part a :> b.c; part d : A = b.c;",
    ] {
        reads(text);
    }
}

/// `ESCAPE_SEQUENCE = '\f' | '\n' | '\t' | '\r' | '\v'` as the grammar file
/// prints it, with the quotes, the backspace and the backslash of the
/// table its note refers to; a backslash before anything else escapes
/// nothing.
#[test]
fn a_backslash_escapes_only_what_the_lexical_grammar_lists() {
    let no_escape = "is no escape sequence";
    for text in [
        r#"attribute x = "a\qb";"#,
        r#"attribute x = "a\x41b";"#,
        r#"attribute x = "\$";"#,
        r#"part 'a\qb';"#,
        r#"part def 'a\ b';"#,
        r#"private import P::'a\0';"#,
    ] {
        says(text, Dialect::SysML, no_escape);
    }
    says(
        r#"feature 'a\qb';"#,
        Dialect::KerML,
        "`\\q` is no escape sequence",
    );
    says(
        r#"feature x = "\d";"#,
        Dialect::KerML,
        "`\\d` is no escape sequence",
    );
    // one error for each, and at the escape
    let twice = parse(r#"attribute x = "\q\n\z";"#);
    let at: Vec<String> = twice
        .errors()
        .iter()
        .map(|it| twice.syntax().text().slice(it.range).to_string())
        .collect();
    assert_eq!(at, [r"\q", r"\z"], "{:?}", twice.errors());
    for text in [
        r#"attribute x = "a\"b\\c\n\t\r\b\f\v";"#,
        r#"part 'it\'s'; part def 'a\\b'; part 'tab\there';"#,
        r#"attribute x = "no escape at all";"#,
    ] {
        reads(text);
        reads_kerml(
            &text
                .replace("attribute", "feature")
                .replace("part def", "class")
                .replace("part", "feature"),
        );
    }
}

/// `ExhibitStateUsage = OccurrenceUsagePrefix 'exhibit' (
/// OwnedReferenceSubsetting FeatureSpecializationPart? | 'state'
/// UsageDeclaration ) ValuePart? StateUsageBody`: the state it names has
/// the body of a state, as the one it declares has.
#[test]
fn an_exhibited_state_may_be_parallel() {
    reads("part p { exhibit s parallel { state a; } }");
    reads("part p { exhibit a.s :> t parallel { } exhibit state u parallel { } }");
    says(
        "part p { perform s parallel { } }",
        Dialect::SysML,
        "`parallel` is said of a state",
    );
}

/// `PartUsage = OccurrenceUsagePrefix 'part' Usage`, whose prefix may say
/// which portion of an occurrence the part is.
#[test]
fn a_portion_after_then_is_the_prefix_of_the_usage_after_it() {
    let parsed = reads("part p { then snapshot part b; }");
    let usages = nodes(&parsed, SyntaxKind::USAGE);
    let b = usages.last().expect("the part");
    let words: Vec<SyntaxKind> = b
        .children_with_tokens()
        .map(|it| it.kind())
        .filter(|it| !it.is_trivia())
        .collect();
    assert_eq!(
        words,
        [
            SyntaxKind::SNAPSHOT_KW,
            SyntaxKind::PART_KW,
            SyntaxKind::NAME,
            SyntaxKind::BODY
        ]
    );
    reads("part p { then timeslice #m action c; then snapshot e; then timeslice f[1]; }");
}

/// Every place an expression writes `[QualifiedName]` takes one rooted at
/// `$`, and a step of a chain and a named argument take one that is
/// qualified.
#[test]
fn an_expression_writes_a_qualified_name_wherever_the_grammar_does() {
    for text in [
        "attribute c = a.P::b;",
        "attribute c = a.P::b.Q::R::c + 1;",
        "bind a.P::b = d;",
        "action z { assign a.P::b := 1; }",
        "attribute c = F(F::x = 1);",
        "attribute c = F($::P::F::x = 1, F::y = 2);",
        "part c = new $::P::T();",
        "attribute c = a->$::P::f();",
        "attribute c = a->f $::P::g;",
        "attribute c = a->f.g();",
        "attribute c = all $::P::T;",
        "attribute c = a istype $::P::T;",
        "attribute c = a @ $::P::T and (@ $::P::T) and (as $::P::T) == 1;",
    ] {
        reads(text);
        reads_kerml(
            &text
                .replace("attribute", "feature")
                .replace("part", "feature")
                .replace("bind a.P::b", "binding x of a.P::b")
                .replace("action z { assign a.P::b := 1; }", "feature;"),
        );
    }
    let parsed = reads("attribute c = a.P::b;");
    assert!(nodes(&parsed, SyntaxKind::PATH_EXPR)[0]
        .text()
        .to_string()
        .ends_with("P::b"));
    says(
        "attribute c = F(F::x = 1, 2);",
        Dialect::SysML,
        "all named or all positional",
    );
}

/// `PayloadFeature = Identification? PayloadFeatureSpecializationPart
/// ValuePart? | ...`, in a flow, a message and an `accept`.
#[test]
fn a_payload_is_identified_as_anything_else_is() {
    for text in [
        "flow of <s> p : T from a.x to b.y;",
        "flow f of <s> : T from a.x to b.y;",
        "flow f of : T from a.x to b.y;",
        "message of <s> p : T;",
        "action a { accept <s> p : T; }",
    ] {
        let parsed = reads(text);
        assert_eq!(
            nodes(&parsed, SyntaxKind::SHORT_NAME).len(),
            usize::from(text.contains('<')),
            "{text}"
        );
    }
}

/// `ExtendedUsage = UnextendedUsagePrefix UsageExtensionKeyword+ Usage`,
/// and a `Usage` may say nothing.
#[test]
fn a_user_defined_keyword_may_be_all_a_usage_says() {
    let parsed = reads("part q { #m; #m { part x; } private #m #n; }");
    assert_eq!(nodes(&parsed, SyntaxKind::PREFIX_METADATA).len(), 4);
    assert_eq!(nodes(&parsed, SyntaxKind::USAGE).len(), 5);
    // with nothing after it, it is still being written
    says("part q { #m }", Dialect::SysML, "expected a member");
}

/// Where a name is declared or referred to, an expression is neither, and
/// a reserved word is no name. Each of these lost what it said: the
/// element came out with no name, or relating nothing.
#[test]
fn an_expression_or_a_reserved_word_is_no_name() {
    for (text, wanted) in [
        ("attribute x and y;", "expected the name it declares"),
        ("action x-y { }", "expected the name it declares"),
        ("part x == y;", "expected the name it declares"),
        ("part x->y;", "expected the name it declares"),
        ("ref x-y;", "expected the name it declares"),
        (
            "requirement r { subject a-b; }",
            "expected the name it declares",
        ),
        ("package 1;", "expected the name it declares, found `1`"),
        ("package true;", "`true` is reserved"),
        ("package for { }", "`for` is reserved"),
        ("part def all;", "`all` is reserved"),
        ("dependency a-b to c;", "`a-b` is an expression"),
        ("dependency a to b, c+d;", "`c+d` is an expression"),
        ("dependency accept to b;", "`accept` is reserved"),
        ("dependency a to if;", "`if` is reserved"),
        ("part p { satisfy r by b+c; }", "`b+c` is an expression"),
        ("part p { satisfy true by x; }", "`true` is an expression"),
        ("part p { perform d-e; }", "`d-e` is an expression"),
        ("part p { perform f(x); }", "`f(x)` is an expression"),
        ("part p { variant a-b; }", "`a-b` is an expression"),
        ("state s { entry d+e; }", "`d+e` is an expression"),
        (
            "state s { state a; accept T do b+c then a; }",
            "`b+c` is an expression",
        ),
        (
            "state s { state a; transition a-b then a; }",
            "`a-b` is an expression",
        ),
        ("action a { first b-c then d; }", "`b-c` is an expression"),
        ("action a { first b then c-d; }", "`c-d` is an expression"),
        ("connect a-b to c;", "`a-b` is an expression"),
        ("connect a to b-c;", "`b-c` is an expression"),
        ("connect accept to b;", "`accept` is reserved"),
        ("connect a to if;", "`if` is reserved"),
        ("flow a-b to c;", "`a-b` is an expression"),
        ("flow f from a to b-c;", "`b-c` is an expression"),
        ("interface a+b to c;", "`a+b` is an expression"),
    ] {
        says(text, Dialect::SysML, wanted);
    }
    for (text, wanted) in [
        ("subset a-b subsets c;", "`a-b` is an expression"),
        ("succession a-b then c;", "`a-b` is an expression"),
        ("connector c from a to b-c;", "`b-c` is an expression"),
    ] {
        says(text, Dialect::KerML, wanted);
    }
    // what a statement is handed, as against what it relates, is any
    // expression
    for text in [
        "action a { send x + 1 via p.q to f(y); then send x to b-c; }",
        "action a { terminate x; while a-b > 0 { } if a-b > 0 { } for i in a+b { } }",
        "action a { accept s after x + 1; accept when a-b > 0 via p; }",
        "state s { state a; accept T if a-b > 0 do send x to b-c then a; }",
        "connect [1] a.b to [1] $::c::d;",
        "connect (a, b.c);",
        "succession all a then b;",
        "part p { perform a.b[1]; event x; satisfy r by b.c; render $::r; }",
        "part x = y - z;",
    ] {
        if text.starts_with("succession all") {
            reads_kerml(text);
        } else {
            reads(text);
        }
    }
}

/// A declaration left without its `;` is said to be where a statement
/// follows it, as where a declaration does, and the statement is read.
#[test]
fn a_statement_ends_no_declaration_before_it() {
    for (text, kind) in [
        ("part def A\nperform b;", SyntaxKind::USAGE),
        ("part x\nconnect a to b;", SyntaxKind::CONNECTOR_STMT),
        ("part x : X\nperform b;", SyntaxKind::USAGE),
        ("package P\nimport A::*;", SyntaxKind::IMPORT),
        ("state s\naccept T then s;", SyntaxKind::CONTROL_STMT),
        ("attribute a = 1\nfirst a then b;", SyntaxKind::CONTROL_STMT),
    ] {
        says(
            text,
            Dialect::SysML,
            "the declaration before it is not ended",
        );
        let last = parse(text).syntax().children().last().expect("a member");
        assert_eq!(last.kind(), kind, "{text}");
    }
    for text in ["part x to y;", "attribute x : T of y;", "state s from a;"] {
        says(text, Dialect::SysML, "nothing is joined to a declaration");
    }
    // `part accept;` is one declaration all the same
    says("part accept;", Dialect::SysML, "`accept` is reserved");
}

/// What the grammar writes once, or with another word.
#[test]
fn a_declaration_is_counted_once_and_a_definition_is_of_a_kind() {
    for text in ["part x [1] : T [2];", "part x [1] :> y, z [2] = 3;"] {
        says(text, Dialect::SysML, "a multiplicity is already given");
    }
    says(
        "feature f [1] : A [2];",
        Dialect::KerML,
        "a multiplicity is already given",
    );
    says("def E;", Dialect::SysML, "what kind it is of");
    says("abstract def E;", Dialect::SysML, "what kind it is of");
    says("standard package P;", Dialect::SysML, "expected `library`");
    says("action a { assign x = 1; }", Dialect::SysML, "with `:=`");
    for text in [
        "#m def E; individual def F; abstract #m def G;",
        "standard library package P; library package Q;",
        "action a { assign x := 1; action b assign x := a == 1; }",
        "connect [1] a to [2] b; connection c [3] connect [1] a to [2] b;",
        "action a { first [1] b then [2] c; }",
        "part x : T [2] :> y;",
    ] {
        reads(text);
    }
    reads_kerml("binding [1] a = [1] b; feature f [1] : A; connector c [1] from [1] a to [2] b;");
}

/// `MessageDeclaration = UsageDeclaration ... ( 'from' MessageEventMember
/// 'to' MessageEventMember )? | MessageEventMember 'to'
/// MessageEventMember`, and `FlowDeclaration` the same: with no `from`,
/// what stands before the `to` is an end and no name.
#[test]
fn what_a_flow_or_a_message_runs_from_is_not_its_name() {
    for text in [
        "message a to b;",
        "abstract message a.e to b.f;",
        "flow a to b;",
        "flow $::P::a.x to b;",
        "succession flow a to b;",
        "action x { action a; then message a to b.f; then flow a to b; }",
    ] {
        let parsed = reads(text);
        let names = declared(&parsed);
        assert!(!names.contains(&"b".to_string()), "{text}: {names:?}");
        assert_eq!(
            names.len(),
            2 * usize::from(text.starts_with("action")),
            "{text}: {names:?}"
        );
    }
    for text in [
        "message m from a to b;",
        "flow m of T from a to b;",
        "message m;",
    ] {
        assert_eq!(declared(&reads(text)), ["m"], "{text}");
    }
    says(
        "message a-b to c;",
        Dialect::SysML,
        "`a-b` is an expression",
    );
}

/// Productions of the grammar that are seldom written, each read whole.
#[test]
fn the_seldom_written_forms_are_read() {
    for text in [
        "part p { #M <x> = 1; }",
        "part p { variant message <y>; }",
        "part p { variant assert not constraint c { true } }",
        "part p { ref assert not constraint c { true } }",
        "part p { constant assert not satisfy r; }",
        "state def parallel { state a; }",
        "attribute a = x[1, 2,];",
        "part p { @ : M; #K @ : M; }",
        "connection def C { end a #M connect x to y; }",
        "action def A { accept <s> sig : S; }",
        "state def S { transition first a accept <s> sig : S then b; }",
    ] {
        reads(text);
    }
    for text in [
        "type T { end a step all <x> s { } }",
        "type T { end a succession all { } }",
        "type T { end a binding all of x = y; }",
        "type T { end a feature all default = 1; }",
        "type T { end a succession flow all from x to y; }",
        "inv true all i { true }",
        "inv true all { true }",
        "binding of [1] x = y;",
        "binding all of [1] x = y;",
        "type T { member const end feature x; }",
    ] {
        reads_kerml(text);
    }
}

/// And what neither grammar has, each once read without a word.
#[test]
fn what_no_production_writes_is_reported() {
    for (text, wanted) in [
        ("alias x for A until;", "expected `;`"),
        ("alias x for A = 1;", "nothing is said after"),
        ("private import A::b [1] : c;", "nothing is said after"),
        ("part def ~ P;", "no definition is conjugated"),
        ("binding def B;", "no definition of this kind"),
        ("message port def C;", "no definition of this kind"),
        (
            "part def A { end protected part b; }",
            "visibility stands before",
        ),
        ("package { x }", "an expression is the result of"),
        ("part p { @M ordered; }", "a metadata usage says"),
        ("part x[];", "expected the bound"),
        ("part p { send x to y; }", "done by an action"),
        ("item i { loop { } }", "done by an action"),
    ] {
        says(text, Dialect::SysML, wanted);
    }
    for (text, wanted) in [
        ("feature x inverse a;", "expected `of`"),
        ("feature x featured a;", "expected `by`"),
        ("class x disjoint a;", "expected `from`"),
        ("subset a;", "expected `subsets`"),
        ("subtype a;", "expected `specializes`"),
        ("redefinition a;", "expected `redefines`"),
        ("typing a;", "expected `typed by`"),
        ("conjugate a;", "expected `conjugates`"),
        ("inverse a;", "expected `of`"),
        ("disjoint a;", "expected `from`"),
        ("featuring a;", "expected `by`"),
    ] {
        says(text, Dialect::KerML, wanted);
    }
}

/// A list goes on at a name that starts at the root.
#[test]
fn a_list_goes_on_at_the_root() {
    for text in ["enum a :> A, $::B, $::C::D;", "part p : A, $::B;"] {
        let parse = parse(text);
        assert!(parse.ok(), "{text}: {:?}", parse.errors());
    }
}
