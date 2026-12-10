//! Names the grammar declares where this parser once read a reference,
//! and clauses it gives to one element that were once built on another:
//! each of them parsed, and the name either resolved to nothing or was
//! never looked up at all.

use sysml_model::{ElementId, ElementKind, Role, Vis};
use sysml_semantics::Workspace;

fn resolved(name: &str, text: &str) -> Workspace {
    let mut ws = Workspace::default();
    let file = ws.add_file(name, text);
    assert!(
        ws.file_parse(file).ok(),
        "{:?}",
        ws.file_parse(file).errors()
    );
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    ws
}

fn named(ws: &Workspace, name: &str) -> ElementId {
    ws.named_elements()
        .find(|(_, declared)| *declared == name)
        .map(|(id, _)| id)
        .unwrap_or_else(|| panic!("nothing is called `{name}`"))
}

/// How many of `kind` the element owns.
fn owns(ws: &Workspace, element: ElementId, kind: ElementKind) -> usize {
    let model = ws.model();
    model
        .owned(element)
        .iter()
        .filter(|&&child| model.kind(child) == kind)
        .count()
}

/// `MetadataUsageDeclaration = ( Identification ( ':' | 'typed' 'by' ) )?
/// ownedRelationship += OwnedFeatureTyping` after `@` as after
/// `metadata`: the name is declared and the definition after it types
/// the usage. Read as the definition, `m3` resolved to nothing.
#[test]
fn an_at_sign_names_the_usage_and_types_it() {
    let ws = resolved(
        "m.sysml",
        "package P {\n\
         \tmetadata def M;\n\
         \tpart x { @m3 : M; @ m2 : M; @<s> m5 : M; @m6 typed by M; }\n\
         }\n",
    );
    let definition = named(&ws, "M");
    for name in ["m3", "m2", "m5", "m6"] {
        let usage = named(&ws, name);
        assert_eq!(ws.model().kind(usage), ElementKind::MetadataUsage, "{name}");
        let typed: Vec<ElementId> = ws
            .model()
            .owned(usage)
            .iter()
            .filter(|&&it| ws.model().kind(it) == ElementKind::FeatureTyping)
            .filter_map(|&it| ws.model().maybe(it, "type")?.as_id())
            .collect();
        assert_eq!(typed, [definition], "{name}");
    }
    let ws = resolved(
        "m.kerml",
        "package K { metaclass M; class C { @<m> mm : M; } }\n",
    );
    assert_eq!(owns(&ws, named(&ws, "mm"), ElementKind::FeatureTyping), 1);
}

/// `( UsageExtensionKeyword* 'constraint' | UsageExtensionKeyword+ )
/// ConstraintUsageDeclaration`: with a user-defined keyword before it,
/// the name after `assume`, `require`, `frame` or `verify` is declared,
/// and nothing of that name need exist.
#[test]
fn a_user_keyword_after_a_requirement_word_declares_what_follows() {
    let ws = resolved(
        "m.sysml",
        "package P {\n\
         \tmetadata def M;\n\
         \trequirement def R {\n\
         \t\tassume #M ac;\n\
         \t\tframe #M cn;\n\
         \t\tverify #M v3;\n\
         \t}\n\
         }\n",
    );
    for (name, kind, role) in [
        ("ac", ElementKind::ConstraintUsage, Role::Assume),
        ("cn", ElementKind::ConcernUsage, Role::Frame),
        ("v3", ElementKind::RequirementUsage, Role::Verify),
    ] {
        let declared = named(&ws, name);
        assert_eq!(ws.model().kind(declared), kind, "{name}");
        assert_eq!(ws.model().member_role(declared), Some(role), "{name}");
        // the keyword annotates what was declared
        assert_eq!(owns(&ws, declared, ElementKind::MetadataUsage), 1, "{name}");
    }
}

/// `ReturnParameterMember = MemberPrefix? 'return' ownedRelatedElement +=
/// UsageElement` and `VariantUsageMember` the same: the usage after the
/// word keeps its prefixes and its name.
#[test]
fn a_prefixed_usage_after_return_or_variant_keeps_its_name() {
    let ws = resolved(
        "m.sysml",
        "package P {\n\
         \tcalc def E { return ref q; }\n\
         \tcalc def G { return abstract y; }\n\
         \tpart def V {\n\
         \t\tvariation part p {\n\
         \t\t\tvariant ref d;\n\
         \t\t\tvariant individual i;\n\
         \t\t\tvariant snapshot s;\n\
         \t\t}\n\
         \t}\n\
         }\n",
    );
    for name in ["q", "y"] {
        assert_eq!(
            ws.model().member_role(named(&ws, name)),
            Some(Role::Return),
            "{name}"
        );
    }
    assert!(ws.model().flag(named(&ws, "y"), "isAbstract"));
    for name in ["d", "i", "s"] {
        assert_eq!(
            ws.model().member_role(named(&ws, name)),
            Some(Role::Variant),
            "{name}"
        );
    }
    assert!(ws.model().flag(named(&ws, "i"), "isIndividual"));
    assert_eq!(
        ws.model()
            .owned(named(&ws, "p"))
            .iter()
            .filter(|&&it| ws.model().member_role(it) == Some(Role::Variant))
            .count(),
        3
    );
}

/// `MetadataBodyUsage : ReferenceUsage = 'ref'? ( ':>>' | 'redefines' )?
/// ownedRelationship += OwnedRedefinition ...`: `ref b = P;` in a
/// metadata body redefines the `b` of the metadata definition. Read as a
/// declaration, it made a second `b` that redefined nothing.
#[test]
fn ref_in_a_metadata_body_redefines_the_feature_it_names() {
    let ws = resolved(
        "m.sysml",
        "package Q {\n\
         \tmetadata def M { ref b; }\n\
         \tpart P;\n\
         \tpart x { metadata M { ref b = P; } }\n\
         }\n",
    );
    let declared = named(&ws, "b");
    let redefining: Vec<ElementId> = ws
        .model()
        .ids()
        .filter(|&it| ws.model().kind(it) == ElementKind::Redefinition)
        .filter(|&it| {
            ws.model()
                .maybe(it, "redefinedFeature")
                .and_then(|v| v.as_id())
                == Some(declared)
        })
        .collect();
    assert_eq!(redefining.len(), 1);
    // and there is one `b`, the definition's
    assert_eq!(
        ws.named_elements().filter(|(_, name)| *name == "b").count(),
        1
    );
}

/// `ActionNodeMember : FeatureMembership = MemberPrefix ownedRelatedElement
/// += ActionNode`: `then private part u;` declares a private `u`, and
/// the succession the `then` writes says nothing of who may see it.
#[test]
fn a_visibility_after_then_is_the_declared_members() {
    let ws = resolved(
        "m.sysml",
        "package Q { part def P { occurrence a; then private part u; } }\n",
    );
    let model = ws.model();
    assert_eq!(model.member_visibility(named(&ws, "u")), Some(Vis::Private));
    let successions: Vec<ElementId> = model
        .owned(named(&ws, "P"))
        .iter()
        .copied()
        .filter(|&it| model.kind(it) == ElementKind::SuccessionAsUsage)
        .collect();
    assert_eq!(successions.len(), 1);
    assert_eq!(model.member_visibility(successions[0]), None);
}

/// `FeatureSpecialization+`: a feature typed twice over is typed by both.
#[test]
fn a_feature_typed_in_two_clauses_is_typed_by_both() {
    let ws = resolved(
        "m.kerml",
        "package K { class A; class B; feature f : A : B; }\n",
    );
    assert_eq!(owns(&ws, named(&ws, "f"), ElementKind::FeatureTyping), 2);
    let ws = resolved(
        "m.sysml",
        "package S { part def A; part def B; part x : A : B; }\n",
    );
    assert_eq!(owns(&ws, named(&ws, "x"), ElementKind::FeatureTyping), 2);
}

/// `PayloadFeature = ... | ownedRelationship += OwnedMultiplicity
/// ownedRelationship += OwnedFeatureTyping`: what is written after the
/// multiplicity is the payload's type, and is looked up as one.
#[test]
fn a_payload_counted_before_its_type_is_typed_by_it() {
    let ws = resolved(
        "m.sysml",
        "package Q {\n\
         \titem def S;\n\
         \taction def A { action first1 accept [1] S; action then1 accept S [1]; }\n\
         \tpart def P {\n\
         \t\tpart a; part b;\n\
         \t\tflow f4 of [1] S from a to b;\n\
         \t}\n\
         }\n",
    );
    let model = ws.model();
    let item = named(&ws, "S");
    let typed_by = |feature: ElementId| -> Vec<ElementId> {
        model
            .owned(feature)
            .iter()
            .filter(|&&it| model.kind(it) == ElementKind::FeatureTyping)
            .filter_map(|&it| model.maybe(it, "type")?.as_id())
            .collect()
    };
    for name in ["first1", "then1"] {
        let payload = model.owned(named(&ws, name))[0];
        assert_eq!(typed_by(payload), [item], "{name}");
        assert_eq!(
            owns(&ws, payload, ElementKind::MultiplicityRange),
            1,
            "{name}"
        );
    }
    let flow = named(&ws, "f4");
    let [payload] = model
        .owned(flow)
        .iter()
        .copied()
        .filter(|&it| model.kind(it) == ElementKind::PayloadFeature)
        .collect::<Vec<_>>()[..]
    else {
        panic!("one payload");
    };
    assert_eq!(typed_by(payload), [item]);
    assert_eq!(owns(&ws, payload, ElementKind::MultiplicityRange), 1);
    assert_eq!(owns(&ws, flow, ElementKind::MultiplicityRange), 0);
}

/// `SatisfyRequirementUsage = ... 'assert' ( isNegated ?= 'not' )?
/// 'satisfy' ( ... | 'requirement' UsageDeclaration ) ...`
#[test]
fn an_asserted_satisfaction_declares_the_requirement_it_names() {
    let ws = resolved(
        "m.sysml",
        "package Q {\n\
         \trequirement def R;\n\
         \tpart def P {\n\
         \t\tpart z;\n\
         \t\tassert satisfy requirement rr : R by z;\n\
         \t\tassert not satisfy requirement rn : R by z;\n\
         \t}\n\
         }\n",
    );
    let model = ws.model();
    for (name, negated) in [("rr", false), ("rn", true)] {
        let satisfied = named(&ws, name);
        assert_eq!(
            model.kind(satisfied),
            ElementKind::SatisfyRequirementUsage,
            "{name}"
        );
        assert_eq!(model.flag(satisfied, "isNegated"), negated, "{name}");
        assert_eq!(
            owns(&ws, satisfied, ElementKind::FeatureTyping),
            1,
            "{name}"
        );
    }
}

/// `LibraryPackage = 'standard'? 'library' ( ownedRelationship +=
/// PrefixMetadataMember )* PackageDeclaration PackageBody`: the keyword
/// annotates the package it is written in.
#[test]
fn a_library_package_takes_its_user_keywords_after_library() {
    let ws = resolved(
        "m.kerml",
        "package Q { metaclass M; }\nstandard library #Q::M package L;\n",
    );
    let library = named(&ws, "L");
    assert_eq!(ws.model().kind(library), ElementKind::LibraryPackage);
    assert!(ws.model().flag(library, "isStandard"));
    assert_eq!(owns(&ws, library, ElementKind::MetadataFeature), 1);
}

/// Every end an n-ary connector lists is an end of it, whichever of
/// them is counted or named.
#[test]
fn every_end_of_an_nary_connector_is_built() {
    let ws = resolved(
        "m.sysml",
        "package Q {\n\
         \tpart def P {\n\
         \t\tpart a; part b; part c;\n\
         \t\tconnection k connect (a, x ::> b, c);\n\
         \t\tallocation l allocate (a, [1] b, c);\n\
         \t}\n\
         }\n",
    );
    for name in ["k", "l"] {
        let connector = named(&ws, name);
        let ends = ws
            .model()
            .owned(connector)
            .iter()
            .filter(|&&end| ws.model().flag(end, "isEnd"))
            .count();
        assert_eq!(ends, 3, "{name}");
    }
    assert!(ws.model().flag(named(&ws, "x"), "isEnd"));
}
