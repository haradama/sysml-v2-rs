//! What a document is made of, what its elements are called, and what it
//! works out: KerML clause 10 (model interchange), 9.1 (the UUIDs of the
//! standard libraries) and the `derive...` constraints of the metamodel.
//!
//! No library is loaded here, so everything asked is what a model says of
//! itself. What needs the library to answer -- `mayTimeVary`, which asks
//! whether the owning type specializes `Occurrences::Occurrence` -- is
//! asked from the command line's tests, which have one.

use serde_json::{json, Value as Json};
use sysml_interchange::{from_json, from_json_identified, to_json, to_json_with, Extras};

/// A workspace of the files given, resolved.
fn workspace(files: &[(&str, &str)]) -> sysml_semantics::Workspace {
    let mut ws = sysml_semantics::Workspace::new();
    for (name, text) in files {
        ws.add_file(*name, text);
    }
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    ws
}

fn exported(text: &str) -> Vec<Json> {
    let ws = workspace(&[("m.sysml", text)]);
    to_json(ws.model()).as_array().unwrap().clone()
}

fn named<'a>(objects: &'a [Json], name: &str) -> &'a Json {
    objects
        .iter()
        .find(|it| it["declaredName"] == name)
        .unwrap_or_else(|| panic!("`{name}` is written"))
}

fn of_type<'a>(objects: &'a [Json], kind: &str) -> &'a Json {
    objects
        .iter()
        .find(|it| it["@type"] == kind)
        .unwrap_or_else(|| panic!("a {kind} is written"))
}

fn id(object: &Json) -> Json {
    json!({ "@id": object["@id"] })
}

/// "A model interchange file contains ... a single root namespace and all
/// the elements in the ownership tree root in that namespace" (KerML
/// 10.2). Two files are two root namespaces: each is written as a
/// `Namespace` of its own that owns what its file declared and nothing
/// else, and every element is in the tree of exactly one.
#[test]
fn each_file_is_a_root_namespace_owning_only_what_it_declared() {
    let ws = workspace(&[
        ("a.sysml", "package A { part def X; }\n"),
        ("b.sysml", "package B { part x : A::X; }\n"),
    ]);
    let extras = Extras {
        documents: (0..ws.file_count())
            .map(|file| ws.file_roots(file).to_vec())
            .collect(),
        ..Extras::default()
    };
    let json = to_json_with(ws.model(), &extras);
    let objects = json.as_array().unwrap();
    let roots: Vec<&Json> = objects
        .iter()
        .filter(|it| it["@type"] == "Namespace")
        .collect();
    assert_eq!(roots.len(), 2);
    assert_ne!(roots[0]["@id"], roots[1]["@id"]);
    for (root, package) in roots.iter().zip(["A", "B"]) {
        assert_eq!(root["ownedMember"], json!([id(named(objects, package))]));
        assert_eq!(root["ownedRelationship"].as_array().unwrap().len(), 1);
        assert_eq!(named(objects, package)["owningNamespace"], id(root));
        assert_eq!(root["owner"], Json::Null);
    }
    // nothing is named that is not carried
    let carried: std::collections::HashSet<&str> = objects
        .iter()
        .map(|it| it["@id"].as_str().unwrap())
        .collect();
    for root in &roots {
        for owned in root["ownedRelationship"].as_array().unwrap() {
            assert!(carried.contains(owned["@id"].as_str().unwrap()));
        }
    }

    // and it reads back as two root namespaces, which write the same
    let (rebuilt, read) = from_json(&json).unwrap();
    assert_eq!(read.len(), 2);
    assert_eq!(to_json(&rebuilt), json);
}

/// A root namespace nothing of whose tree is written is not written: the
/// library a model was resolved against is other root namespaces, and a
/// document of the model is no document of them. One element and what is
/// under it, with everything around it left out, is still written.
#[test]
fn a_root_namespace_left_out_leaves_no_trace() {
    let ws = workspace(&[
        ("lib.sysml", "package Lib { part def X; }\n"),
        ("m.sysml", "package M { part x : Lib::X; }\n"),
    ]);
    let model = ws.model();
    let mut extras = Extras {
        documents: (0..ws.file_count())
            .map(|file| ws.file_roots(file).to_vec())
            .collect(),
        ..Extras::default()
    };
    for &root in ws.file_roots(0) {
        extras.omitted.insert(root);
        extras.omitted.extend(model.descendants(root));
    }
    let json = to_json_with(model, &extras);
    let objects = json.as_array().unwrap();
    let roots: Vec<&Json> = objects
        .iter()
        .filter(|it| it["@type"] == "Namespace")
        .collect();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0]["ownedMember"], json!([id(named(objects, "M"))]));
    assert!(objects.iter().all(|it| it["declaredName"] != "Lib"));

    let x = model.ids().find(|&it| model.name(it) == Some("x")).unwrap();
    let kept: std::collections::HashSet<_> = model.descendants(x).into_iter().chain([x]).collect();
    extras.omitted = model.ids().filter(|it| !kept.contains(it)).collect();
    let json = to_json_with(model, &extras);
    let objects = json.as_array().unwrap();
    assert_eq!(objects[0]["declaredName"], "x");
    assert!(objects.iter().all(|it| it["@type"] != "Namespace"));
}

/// KerML 9.1: the top-level package of a standard library model has the
/// version 5 UUID of its URL in the URL name space, and what it holds the
/// version 5 UUID of its `path()` in the package's. These are the ones
/// `ScalarValues.kermlx` of the release carries for the package, the
/// membership that owns it, `ScalarValue`, and the membership of that.
#[test]
fn a_standard_library_package_has_the_ids_the_standard_gives_it() {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file(
        "ScalarValues.kerml",
        "standard library package ScalarValues {\n\tabstract datatype ScalarValue;\n}\n",
    );
    ws.resolve_all();
    let json = to_json(ws.model());
    let objects = json.as_array().unwrap();
    let package = named(objects, "ScalarValues");
    assert_eq!(package["@id"], "40bb440c-5036-58e1-8675-5afccb8b8f1d");
    assert_eq!(package["elementId"], package["@id"]);
    assert_eq!(
        package["owningMembership"]["@id"],
        "1cecd337-acef-524c-847a-1f3e7a2e65e9"
    );
    let value = named(objects, "ScalarValue");
    assert_eq!(value["@id"], "02bb7571-101a-5e2f-8d15-d5d58dd03ea1");
    assert_eq!(
        value["owningMembership"]["@id"],
        "6dd9c745-d7a8-5a13-95cd-6699db79d69d"
    );
    assert_eq!(
        sysml_interchange::standard_library_uuid("ScalarValues").to_string(),
        "40bb440c-5036-58e1-8675-5afccb8b8f1d"
    );
    // a package of SysML's libraries is named under SysML's URL
    assert_eq!(
        sysml_interchange::standard_library_uuid("Parts").to_string(),
        "6890ef7c-3613-5738-88c2-483f356d3ee5"
    );
    // and a library package that is not the standard's keeps this
    // crate's own scheme: nobody gave it a URL
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file("l.kerml", "library package ScalarValues;\n");
    ws.resolve_all();
    let json = to_json(ws.model());
    let own = named(json.as_array().unwrap(), "ScalarValues");
    assert_ne!(own["@id"], "40bb440c-5036-58e1-8675-5afccb8b8f1d");
}

/// `ownedRelationship` is ordered, and [`Extras::order`] says the order
/// the text had: every list derived from ownership follows it.
#[test]
fn what_an_element_owns_is_written_in_the_order_given() {
    let ws = workspace(&[(
        "m.kerml",
        "package P {\n\tclassifier A;\n\tclassifier B specializes A { feature f; }\n}\n",
    )]);
    let model = ws.model();
    let b = model.ids().find(|&it| model.name(it) == Some("B")).unwrap();
    // as the model holds it: the body, then what resolution reified
    let held: Vec<&str> = model
        .owned(b)
        .iter()
        .map(|&it| model.kind(it).name())
        .collect();
    assert_eq!(held, ["Feature", "Subclassification"]);
    let mut order = model.owned(b).to_vec();
    order.reverse();
    let extras = Extras {
        order: [(b, order)].into_iter().collect(),
        ..Extras::default()
    };
    let json = to_json_with(model, &extras);
    let objects = json.as_array().unwrap();
    let written: Vec<&str> = named(objects, "B")["ownedRelationship"]
        .as_array()
        .unwrap()
        .iter()
        .map(|owned| {
            objects.iter().find(|it| it["@id"] == owned["@id"]).unwrap()["@type"]
                .as_str()
                .unwrap()
        })
        .collect();
    assert_eq!(written, ["Subclassification", "FeatureMembership"]);
}

/// `deriveUsage...` and `deriveDefinition...`: a usage's `definition` is
/// its types and each `...Definition` those of one metaclass; what it
/// owns as usages is `nestedUsage`, sorted again by metaclass; and a
/// usage typed only through what it subsets has that type
/// (`deriveFeatureType`).
#[test]
fn a_usage_says_what_defines_it_and_a_definition_what_it_owns() {
    let objects = exported(
        "package P {\n\
         \tpart def V { attribute m; port p; part w : V; }\n\
         \tpart v : V { part inner : V; }\n\
         \tpart v2 :> v;\n\
         }\n",
    );
    let def = named(&objects, "V");
    let (m, p, w) = (
        named(&objects, "m"),
        named(&objects, "p"),
        named(&objects, "w"),
    );
    assert_eq!(def["ownedUsage"], json!([id(m), id(p), id(w)]));
    assert_eq!(def["ownedAttribute"], json!([id(m)]));
    assert_eq!(def["ownedPort"], json!([id(p)]));
    assert_eq!(def["ownedPart"], json!([id(w)]));
    assert_eq!(def["ownedItem"], json!([id(w)]));
    assert_eq!(def["usage"], def["ownedUsage"]);
    assert_eq!(w["owningDefinition"], id(def));
    assert_eq!(w["owningUsage"], Json::Null);

    let v = named(&objects, "v");
    let inner = named(&objects, "inner");
    for property in [
        "definition",
        "partDefinition",
        "itemDefinition",
        "occurrenceDefinition",
    ] {
        assert_eq!(v[property], json!([id(def)]), "{property}");
    }
    assert_eq!(v["nestedUsage"], json!([id(inner)]));
    assert_eq!(v["nestedPart"], json!([id(inner)]));
    assert_eq!(v["nestedAttribute"], json!([]));
    assert_eq!(inner["owningUsage"], id(v));
    assert_eq!(inner["owningDefinition"], Json::Null);
    assert_eq!(v["featureTarget"], id(v));

    let v2 = named(&objects, "v2");
    assert_eq!(v2["type"], json!([id(def)]));
    assert_eq!(v2["partDefinition"], json!([id(def)]));
}

/// `deriveConnector...`: the ends, what each refers to, and the first and
/// the rest of those as source and targets -- which `source`, `target`
/// and `relatedElement` are other names for. An end knows the type it is
/// an end of.
#[test]
fn a_connector_says_what_it_connects() {
    let objects = exported(
        "package P {\n\
         \tpart def V;\n\
         \tconnection def CD { end a : V; end b : V; }\n\
         \tpart u1 : V;\n\
         \tpart u2 : V;\n\
         \tconnection c : CD connect u1 to u2;\n\
         }\n",
    );
    let (c, cd) = (named(&objects, "c"), named(&objects, "CD"));
    let (u1, u2) = (named(&objects, "u1"), named(&objects, "u2"));
    let ends = c["connectorEnd"].as_array().unwrap();
    assert_eq!(ends.len(), 2);
    assert_eq!(c["ownedEndFeature"], c["connectorEnd"]);
    assert_eq!(c["relatedFeature"], json!([id(u1), id(u2)]));
    assert_eq!(c["sourceFeature"], id(u1));
    assert_eq!(c["targetFeature"], json!([id(u2)]));
    assert_eq!(c["source"], json!([id(u1)]));
    assert_eq!(c["target"], json!([id(u2)]));
    assert_eq!(c["relatedElement"], json!([id(u1), id(u2)]));
    assert_eq!(c["association"], json!([id(cd)]));
    assert_eq!(c["connectionDefinition"], json!([id(cd)]));
    let end = objects
        .iter()
        .find(|it| it["@id"] == ends[0]["@id"])
        .unwrap();
    assert_eq!(end["endOwningType"], id(c));
    // the multiplicity of an end is a member of it and no feature of it
    assert_eq!(end["ownedFeature"], json!([]));

    let v = named(&objects, "V");
    assert_eq!(cd["connectionEnd"].as_array().unwrap().len(), 2);
    assert_eq!(cd["relatedType"], json!([id(v), id(v)]));
    assert_eq!(cd["sourceType"], id(v));
    assert_eq!(cd["targetType"], json!([id(v)]));
    assert_eq!(named(&objects, "a")["endOwningType"], id(cd));
}

/// `deriveMultiplicityRangeLowerBound`, `...UpperBound` and `...Bound`:
/// one owned expression is the upper bound and the only bound; two are
/// the lower and the upper.
#[test]
fn a_multiplicity_range_says_its_bounds() {
    let objects = exported("package P {\n\tpart one [1];\n\tpart some [0..2];\n}\n");
    let range_of = |name: &str| {
        let multiplicity = &named(&objects, name)["multiplicity"];
        objects
            .iter()
            .find(|it| it["@id"] == multiplicity["@id"])
            .unwrap()
    };
    let one = range_of("one");
    assert_eq!(one["lowerBound"], Json::Null);
    assert_eq!(one["bound"], json!([one["upperBound"]]));
    assert!(one["upperBound"].is_object());
    let some = range_of("some");
    assert!(some["lowerBound"].is_object() && some["upperBound"].is_object());
    assert_ne!(some["lowerBound"], some["upperBound"]);
    assert_eq!(
        some["bound"],
        json!([some["lowerBound"], some["upperBound"]])
    );
}

/// `deriveRequirementUsage...` and `deriveCaseUsage...`: the parameters a
/// requirement holds through each kind of membership, and its constraints
/// by the kind theirs says. `referencedConstraint` of a constraint
/// written in place is that constraint.
#[test]
fn a_requirement_says_its_subject_its_actors_and_its_constraints() {
    let objects = exported(
        "package P {\n\
         \tpart def B;\n\
         \tconcern def C;\n\
         \trequirement def RD {\n\
         \t\tdoc /* what is required */\n\
         \t\tsubject s : B;\n\
         \t\tactor ac : B;\n\
         \t\tstakeholder sh : B;\n\
         \t\tassume constraint asm { true }\n\
         \t\trequire constraint req { true }\n\
         \t\tframe concern fc : C;\n\
         \t}\n\
         }\n",
    );
    let rd = named(&objects, "RD");
    assert_eq!(rd["subjectParameter"], id(named(&objects, "s")));
    assert_eq!(rd["actorParameter"], json!([id(named(&objects, "ac"))]));
    assert_eq!(
        rd["stakeholderParameter"],
        json!([id(named(&objects, "sh"))])
    );
    assert_eq!(rd["assumedConstraint"], json!([id(named(&objects, "asm"))]));
    let (req, fc) = (named(&objects, "req"), named(&objects, "fc"));
    assert_eq!(rd["requiredConstraint"], json!([id(req), id(fc)]));
    assert_eq!(rd["framedConcern"], json!([id(fc)]));
    assert_eq!(rd["text"], json!(["what is required "]));
    let membership = objects
        .iter()
        .find(|it| it["@id"] == req["owningMembership"]["@id"])
        .unwrap();
    assert_eq!(membership["@type"], "RequirementConstraintMembership");
    assert_eq!(membership["referencedConstraint"], id(req));
    assert_eq!(
        of_type(&objects, "Documentation")["documentedElement"],
        id(rd)
    );
}

/// `deriveStateUsage...` and `deriveTransitionUsage...`: the entry, do
/// and exit actions by the kind of the membership each is held through,
/// and a transition's succession, what it leaves and what it reaches.
#[test]
fn a_state_says_its_actions_and_a_transition_where_it_goes() {
    let objects = exported(
        "package P {\n\
         \tattribute def Sig;\n\
         \tstate def SD {\n\
         \t\tentry action e1;\n\
         \t\tdo action d1;\n\
         \t\texit action x1;\n\
         \t\tstate S1;\n\
         \t\tstate S2;\n\
         \t\ttransition t1 first S1 accept Sig then S2;\n\
         \t}\n\
         }\n",
    );
    let sd = named(&objects, "SD");
    assert_eq!(sd["entryAction"], id(named(&objects, "e1")));
    assert_eq!(sd["doAction"], id(named(&objects, "d1")));
    assert_eq!(sd["exitAction"], id(named(&objects, "x1")));
    let (s1, s2) = (named(&objects, "S1"), named(&objects, "S2"));
    assert_eq!(sd["ownedState"], json!([id(s1), id(s2)]));
    let t1 = named(&objects, "t1");
    assert_eq!(t1["source"], id(s1));
    assert_eq!(t1["target"], id(s2));
    assert_eq!(
        t1["succession"]["@id"],
        of_type(&objects, "SuccessionAsUsage")["@id"]
    );
    assert_eq!(t1["triggerAction"].as_array().unwrap().len(), 1);
    let accept = of_type(&objects, "AcceptActionUsage");
    assert!(accept["payloadParameter"].is_object());
}

/// `deriveExpressionResult`, `deriveInvocationExpressionArgument`, and
/// `modelLevelEvaluable()`: an operator's arguments are the values of its
/// parameters, its result the parameter its return membership holds, and
/// a literal is always model-level evaluable.
#[test]
fn an_expression_says_its_arguments_and_its_result() {
    let objects = exported("package P {\n\tattribute x = 1;\n\tattribute k = x + 2;\n}\n");
    let plus = of_type(&objects, "OperatorExpression");
    let arguments = plus["argument"].as_array().unwrap();
    assert_eq!(arguments.len(), 2);
    let kinds: Vec<&str> = arguments
        .iter()
        .map(|argument| {
            objects
                .iter()
                .find(|it| it["@id"] == argument["@id"])
                .unwrap()["@type"]
                .as_str()
                .unwrap()
        })
        .collect();
    assert_eq!(kinds, ["FeatureReferenceExpression", "LiteralInteger"]);
    let result = objects
        .iter()
        .find(|it| it["@id"] == plus["result"]["@id"])
        .expect("the result is one of its parameters");
    assert_eq!(result["owningMembership"]["@id"], {
        let membership = objects
            .iter()
            .find(|it| it["@type"] == "ReturnParameterMembership" && it["owningType"] == id(plus))
            .unwrap();
        membership["@id"].clone()
    });
    let literal = of_type(&objects, "LiteralInteger");
    assert_eq!(literal["isModelLevelEvaluable"], true);
    let reference = of_type(&objects, "FeatureReferenceExpression");
    assert_eq!(reference["referent"], id(named(&objects, "x")));
    // the library that says what `+` invokes is not here, so whether the
    // invocation is model-level evaluable is not said -- and is not
    // written as though it had been
    assert_eq!(plus["instantiatedType"], Json::Null);
    assert!(plus.get("isModelLevelEvaluable").is_none());
}

/// The variants of an enumeration are its `enumeratedValue`s, and a port
/// definition and its conjugate name each other.
#[test]
fn an_enumeration_says_its_values_and_a_port_definition_its_conjugate() {
    let objects = exported("package P {\n\tenum def Color { red; green; }\n\tport def PD;\n}\n");
    let color = named(&objects, "Color");
    let (red, green) = (named(&objects, "red"), named(&objects, "green"));
    assert_eq!(color["enumeratedValue"], json!([id(red), id(green)]));
    assert_eq!(color["variant"], color["enumeratedValue"]);
    assert_eq!(color["variantMembership"].as_array().unwrap().len(), 2);

    let pd = named(&objects, "PD");
    let conjugate = of_type(&objects, "ConjugatedPortDefinition");
    assert_eq!(pd["conjugatedPortDefinition"], id(conjugate));
    assert_eq!(conjugate["originalPortDefinition"], id(pd));
    assert_eq!(conjugate["name"], "~PD");
    assert_eq!(conjugate["isConjugated"], true);
    assert_eq!(
        conjugate["ownedPortConjugator"]["@id"],
        of_type(&objects, "PortConjugation")["@id"]
    );
}

/// A derived property is written where it is derived and left out where
/// it is not (KerML 10.3, Table 13 note 4) -- never at an empty default.
/// What is left out is named, and nothing a model stores ever is.
#[test]
fn what_is_not_derived_is_left_out_rather_than_defaulted() {
    let objects =
        exported("package P {\n\tpart a;\n\tpart b;\n\tconnection c connect a to b;\n}\n");
    // at package level nothing features `a` or `b`, so nothing features
    // both: the answer is that there is none, and that is written
    let c = named(&objects, "c");
    assert_eq!(c["defaultFeaturingType"], Json::Null);
    assert!(c.get("defaultFeaturingType").is_some());
    for object in &objects {
        let kind = sysml_model::ElementKind::from_name(object["@type"].as_str().unwrap()).unwrap();
        let stored = std::iter::once(kind)
            .chain(kind.ancestors().iter().copied())
            .flat_map(|it| it.own_features())
            .filter(|meta| !meta.derived);
        for meta in stored {
            assert!(
                object.get(meta.name).is_some(),
                "a {} leaves out {}",
                kind.name(),
                meta.name
            );
        }
    }
}

fn ids_of(objects: &[Json], property: &Json) -> Vec<String> {
    property
        .as_array()
        .unwrap_or_else(|| panic!("a list: {property}"))
        .iter()
        .map(|reference| {
            let object = objects
                .iter()
                .find(|it| it["@id"] == reference["@id"])
                .unwrap();
            object["declaredName"].as_str().unwrap_or("?").to_string()
        })
        .collect()
}

/// `supertypes()` of a conjugated type is its original type alone, and
/// `directionOf(f)` turns a direction round on the way through a
/// conjugation: what `PD` takes in, `~PD` and a port typed by it give out.
/// The closure followed specializations only, so `~PD` had no features and
/// `port q : ~PD` no inputs or outputs at all.
#[test]
fn a_conjugated_port_definition_has_the_features_of_its_original_turned_round() {
    let objects = exported(
        "package P {\n\
         \tport def PD { in i1; out o1; inout io1; attribute a1; }\n\
         \tpart def A { port p : PD; port q : ~PD; }\n\
         }\n",
    );
    let names = |object: &Json, property: &str| ids_of(&objects, &object[property]);
    let original = named(&objects, "PD");
    assert_eq!(names(original, "input"), ["i1", "io1"]);
    assert_eq!(names(original, "output"), ["o1", "io1"]);

    let conjugated = of_type(&objects, "ConjugatedPortDefinition");
    assert_eq!(conjugated["isConjugated"], true);
    assert_eq!(conjugated["originalPortDefinition"], id(original));
    assert_eq!(
        names(conjugated, "inheritedFeature"),
        ["i1", "o1", "io1", "a1"]
    );
    assert_eq!(names(conjugated, "feature"), ["i1", "o1", "io1", "a1"]);
    assert_eq!(names(conjugated, "input"), ["o1", "io1"]);
    assert_eq!(names(conjugated, "output"), ["i1", "io1"]);
    assert_eq!(names(conjugated, "directedFeature"), ["i1", "o1", "io1"]);
    assert_eq!(names(conjugated, "directedUsage"), ["i1", "o1", "io1"]);
    assert!(conjugated["ownedFeature"].as_array().unwrap().is_empty());

    // a port is typed by one or the other, and sees it as that one does
    let p = named(&objects, "p");
    assert_eq!(names(p, "input"), ["i1", "io1"]);
    assert_eq!(names(p, "output"), ["o1", "io1"]);
    let q = named(&objects, "q");
    assert_eq!(names(q, "input"), ["o1", "io1"]);
    assert_eq!(names(q, "output"), ["i1", "io1"]);
    assert_eq!(names(q, "inheritedFeature"), ["i1", "o1", "io1", "a1"]);
}

/// A `conjugates` written in KerML is the same conjugation: twice over,
/// a direction is what it was.
#[test]
fn a_conjugation_of_a_conjugation_gives_the_direction_back() {
    let ws = workspace(&[(
        "m.kerml",
        "package P {\n\
         \tclass C { in feature i; out feature o; }\n\
         \tclass D conjugates C;\n\
         \tclass E conjugates D;\n\
         \tclass F specializes D;\n\
         }\n",
    )]);
    let objects = to_json(ws.model()).as_array().unwrap().clone();
    let names = |name: &str, property: &str| ids_of(&objects, &named(&objects, name)[property]);
    assert_eq!(names("C", "input"), ["i"]);
    assert_eq!(names("D", "input"), ["o"]);
    assert_eq!(names("D", "output"), ["i"]);
    assert_eq!(names("E", "input"), ["i"]);
    assert_eq!(names("E", "output"), ["o"]);
    // and a specialization of a conjugated type sees what that one sees
    assert_eq!(names("F", "input"), ["o"]);
}

/// `verifiedRequirement` of a membership is its `referencedConstraint`:
/// the requirement its owned one refers to through a reference
/// subsetting, or the owned one itself. Of a verification case it is
/// those of its objective's memberships, a requirement declared in place
/// among them -- which was left out, the case verifying only what a
/// `verify` named.
#[test]
fn what_is_verified_is_what_each_verify_refers_to_or_declares() {
    let objects = exported(
        "package P {\n\
         \trequirement def R;\n\
         \trequirement r : R;\n\
         \tverification def V {\n\
         \t\tobjective { verify r; verify requirement own : R; }\n\
         \t}\n\
         }\n",
    );
    let r = named(&objects, "r");
    let own = named(&objects, "own");
    let case = named(&objects, "V");
    assert_eq!(case["verifiedRequirement"], json!([id(r), id(own)]));

    let memberships: Vec<&Json> = objects
        .iter()
        .filter(|it| it["@type"] == "RequirementVerificationMembership")
        .collect();
    assert_eq!(memberships.len(), 2);
    // `verify r;` owns a requirement that refers to `r`, and is not `r`
    let referring = memberships[0];
    assert_ne!(referring["ownedRequirement"], id(r));
    assert_eq!(referring["verifiedRequirement"], id(r));
    assert_eq!(referring["referencedConstraint"], id(r));
    let owned = objects
        .iter()
        .find(|it| it["@id"] == referring["ownedRequirement"]["@id"])
        .unwrap();
    let subsetting = objects
        .iter()
        .find(|it| it["@id"] == owned["ownedReferenceSubsetting"]["@id"])
        .unwrap();
    assert_eq!(subsetting["referencedFeature"], id(r));
    // and the one declared in place is the one verified
    assert_eq!(memberships[1]["ownedRequirement"], id(own));
    assert_eq!(memberships[1]["verifiedRequirement"], id(own));
}

/// `satisfiedRequirement` redefines `assertedConstraint`: "if
/// referencedFeatureTarget() = null then self". A satisfaction that
/// declares its requirement satisfies that one, and not the definition
/// it is typed by -- which is no `RequirementUsage` at all.
#[test]
fn a_satisfaction_that_declares_its_requirement_satisfies_itself() {
    let objects = exported(
        "package P {\n\
         \trequirement def R;\n\
         \trequirement r : R;\n\
         \tpart v;\n\
         \tsatisfy r by v;\n\
         \tsatisfy requirement declared : R by v;\n\
         }\n",
    );
    let r = named(&objects, "r");
    let declared = named(&objects, "declared");
    assert_eq!(declared["satisfiedRequirement"], id(declared));
    assert_eq!(declared["assertedConstraint"], id(declared));
    let referring = objects
        .iter()
        .find(|it| it["@type"] == "SatisfyRequirementUsage" && it["declaredName"].is_null())
        .unwrap();
    assert_eq!(referring["satisfiedRequirement"], id(r));
    assert_eq!(referring["assertedConstraint"], id(r));
}

/// "`elementId` ... must not change during the lifetime of the Element"
/// (KerML 8.3.2.1.2). A document of another tool names its elements and
/// its memberships as that tool chose; read and written again, each is
/// named as it was, and so is every reference to it. They were all made
/// again from where each element stands.
#[test]
fn a_document_read_is_written_back_under_the_ids_it_came_with() {
    let foreign = json!([
        { "@type": "Namespace", "@id": "11111111-1111-4111-8111-000000000001",
          "ownedRelationship": [{ "@id": "11111111-1111-4111-8111-000000000002" }] },
        { "@type": "OwningMembership", "@id": "11111111-1111-4111-8111-000000000002",
          "ownedRelatedElement": [{ "@id": "11111111-1111-4111-8111-000000000003" }] },
        { "@type": "Package", "@id": "11111111-1111-4111-8111-000000000003",
          "declaredName": "P",
          "ownedRelationship": [
              { "@id": "11111111-1111-4111-8111-000000000004" },
              { "@id": "11111111-1111-4111-8111-000000000006" },
          ] },
        { "@type": "OwningMembership", "@id": "11111111-1111-4111-8111-000000000004",
          "ownedRelatedElement": [{ "@id": "11111111-1111-4111-8111-000000000005" }] },
        { "@type": "PartDefinition", "@id": "11111111-1111-4111-8111-000000000005",
          "declaredName": "A" },
        { "@type": "OwningMembership", "@id": "11111111-1111-4111-8111-000000000006",
          "ownedRelatedElement": [{ "@id": "11111111-1111-4111-8111-000000000007" }] },
        { "@type": "PartDefinition", "@id": "11111111-1111-4111-8111-000000000007",
          "declaredName": "B",
          "ownedRelationship": [{ "@id": "11111111-1111-4111-8111-000000000008" }] },
        { "@type": "Subclassification", "@id": "11111111-1111-4111-8111-000000000008",
          "superclassifier": { "@id": "11111111-1111-4111-8111-000000000005" },
          "subclassifier": { "@id": "11111111-1111-4111-8111-000000000007" } },
    ]);
    let given: Vec<&str> = foreign
        .as_array()
        .unwrap()
        .iter()
        .map(|it| it["@id"].as_str().unwrap())
        .collect();

    let (model, _, extras) = from_json_identified(&foreign).unwrap();
    let written = to_json_with(&model, &extras);
    let written = written.as_array().unwrap();
    let mut ids: Vec<&str> = written
        .iter()
        .map(|it| it["@id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, given);
    for object in written {
        assert_eq!(object["elementId"], object["@id"]);
    }
    let b = named(written, "B");
    assert_eq!(b["@id"], "11111111-1111-4111-8111-000000000007");
    assert_eq!(
        b["owningMembership"]["@id"],
        "11111111-1111-4111-8111-000000000006"
    );
    assert_eq!(
        b["ownedSubclassification"][0]["@id"],
        "11111111-1111-4111-8111-000000000008"
    );
    let specialization = of_type(written, "Subclassification");
    assert_eq!(
        specialization["superclassifier"]["@id"],
        "11111111-1111-4111-8111-000000000005"
    );

    // without what `from_json_identified` hands back, the elements still
    // keep theirs: the model holds an element's and not a membership's
    let (model, _) = from_json(&foreign).unwrap();
    let written = to_json(&model);
    let written = written.as_array().unwrap();
    for kept in ["01", "03", "05", "07", "08"] {
        let wanted = format!("11111111-1111-4111-8111-0000000000{kept}");
        assert!(
            written.iter().any(|it| it["@id"] == wanted.as_str()),
            "{wanted}"
        );
    }
    // and a document this crate wrote comes back the same either way: a
    // membership is named from the element it owns
    let ws = workspace(&[("m.sysml", "package P { part def A; part a : A; }\n")]);
    let first = to_json(ws.model());
    let (model, _) = from_json(&first).unwrap();
    assert_eq!(to_json(&model), first);

    // an `@id` that is no UUID cannot be an `elementId`, and such an
    // element is identified as one built here is
    let (model, roots) = from_json(&json!([{ "@type": "Package", "@id": "p" }])).unwrap();
    assert_eq!(model.maybe(roots[0], "elementId"), None);
}

/// `deriveConnectorDefaultFeaturingType`: the nearest type that features
/// every feature a connector relates. In a definition that is the
/// definition; between features of a usage's parts, the usage -- the
/// nearest, and not the definition that features the usage as well.
#[test]
fn a_connector_is_featured_by_default_by_the_nearest_type_featuring_all_it_relates() {
    let objects = exported(
        "package P {\n\
         \tpart def A {\n\
         \t\tpart x;\n\
         \t\tpart y;\n\
         \t\tconnection c connect x to y;\n\
         \t\tpart inner {\n\
         \t\t\tpart u;\n\
         \t\t\tpart w;\n\
         \t\t\tconnection d connect u to w;\n\
         \t\t}\n\
         \t}\n\
         }\n",
    );
    assert_eq!(
        named(&objects, "c")["defaultFeaturingType"],
        id(named(&objects, "A"))
    );
    assert_eq!(
        named(&objects, "d")["defaultFeaturingType"],
        id(named(&objects, "inner"))
    );
}

/// `member = membership.memberElement` and `ownedMember =
/// ownedMembership->selectByKind(OwningMembership).ownedMemberElement`:
/// what an alias is for is a member and not owned, and a value is a
/// member through the feature value that owns it, as a filter's condition
/// is through the membership it is written in.
#[test]
fn a_member_is_what_any_membership_holds() {
    let objects = exported(
        "package P {\n\
         \tpackage Q { part def A; }\n\
         \talias B for Q::A;\n\
         \tattribute x = 3;\n\
         \tattribute y = x;\n\
         \tfilter true;\n\
         }\n",
    );
    let holds = |of: &Json, what: &Json| of.as_array().unwrap().contains(&id(what));
    let p = named(&objects, "P");
    let a = named(&objects, "A");
    assert!(holds(&p["member"], a), "{}", p["member"]);
    assert!(!holds(&p["ownedMember"], a));
    let condition = of_type(&objects, "LiteralBoolean");
    assert!(holds(&p["ownedMember"], condition));
    assert!(holds(&p["member"], condition));
    let value = of_type(&objects, "LiteralInteger");
    assert!(holds(&named(&objects, "x")["ownedMember"], value));
    // and what an expression refers to is a member of the expression
    let refers = of_type(&objects, "FeatureReferenceExpression");
    assert!(holds(&refers["member"], named(&objects, "x")));
    // each of them once
    let members = p["member"].as_array().unwrap();
    let mut seen = std::collections::HashSet::new();
    assert!(members.iter().all(|it| seen.insert(it.to_string())));
}

/// `nestedUsage = ownedFeature->selectByKind(Usage)`: a variant, a literal
/// of an enumeration and a metadata annotation are usages a type owns and
/// no features of it.
#[test]
fn a_usage_that_is_no_feature_is_no_owned_usage() {
    let objects = exported(
        "package P {\n\
         \tmetadata def M;\n\
         \tenum def E { enum red; }\n\
         \tvariation part def V { variant part v1; part w; }\n\
         \tpart p { @M; part sub; }\n\
         }\n",
    );
    assert_eq!(named(&objects, "E")["ownedUsage"], json!([]));
    assert_eq!(
        named(&objects, "V")["ownedUsage"],
        json!([id(named(&objects, "w"))])
    );
    assert_eq!(
        named(&objects, "p")["nestedUsage"],
        json!([id(named(&objects, "sub"))])
    );
}

/// `reqId` redefines `declaredShortName`, and a document that says only
/// the one says the other.
#[test]
fn a_requirement_is_identified_by_its_short_name() {
    let objects = exported(
        "package P { requirement def <'R1'> RD; requirement <'R2'> rq : RD; requirement none; }\n",
    );
    assert_eq!(named(&objects, "RD")["reqId"], "R1");
    assert_eq!(named(&objects, "rq")["reqId"], "R2");
    assert_eq!(named(&objects, "none")["reqId"], Json::Null);
    let (model, roots) =
        from_json(&json!([{ "@type": "RequirementDefinition", "@id": "r", "reqId": "R9" }]))
            .unwrap();
    assert_eq!(
        model
            .maybe(roots[0], "declaredShortName")
            .and_then(|it| it.as_str()),
        Some("R9")
    );
}

/// `AliasMember : Membership = MemberPrefix 'alias' ( '<' memberShortName
/// = NAME '>' )? ( memberName = NAME )? 'for' ...`: the names are what the
/// membership calls what it is for, it has none of its own, and it is as
/// visible as it was written -- here, and through a document and back.
#[test]
fn an_alias_is_a_membership_with_the_visibility_and_the_names_it_was_written_with() {
    let ws = workspace(&[(
        "m.sysml",
        "package P { part def A; private alias <a> B for A; alias <c> for A; }\n",
    )]);
    let first = to_json(ws.model());
    let (model, _) = from_json(&first).unwrap();
    for document in [first, to_json(&model)] {
        let said: Vec<[Json; 5]> = document
            .as_array()
            .unwrap()
            .iter()
            .filter(|it| it["@type"] == "Membership")
            .map(|it| {
                [
                    "visibility",
                    "memberShortName",
                    "memberName",
                    "declaredShortName",
                    "declaredName",
                ]
                .map(|of| it[of].clone())
            })
            .collect();
        assert_eq!(
            said,
            [
                [
                    json!("private"),
                    json!("a"),
                    json!("B"),
                    Json::Null,
                    Json::Null
                ],
                [
                    json!("public"),
                    json!("c"),
                    Json::Null,
                    Json::Null,
                    Json::Null
                ],
            ]
        );
    }
}

/// What an alias is for is never the comment in its body, where the name
/// it gives finds nothing.
#[test]
fn an_alias_of_nothing_is_not_for_its_own_documentation() {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file(
        "m.sysml",
        "package P { alias B for Nope { doc /* d */ } }\n",
    );
    ws.resolve_all();
    let objects = to_json(ws.model()).as_array().unwrap().clone();
    let alias = of_type(&objects, "Membership");
    assert_eq!(alias["memberElement"], Json::Null);
    let doc = of_type(&objects, "Documentation");
    // `RelationshipBody = '{' ( ownedRelationship += OwnedAnnotation )* '}'`
    let annotation = of_type(&objects, "Annotation");
    assert_eq!(alias["ownedRelationship"], json!([id(annotation)]));
    assert_eq!(annotation["ownedRelatedElement"], json!([id(doc)]));
    assert_eq!(annotation["annotatedElement"]["@id"], alias["@id"]);
    assert_eq!(alias["ownedRelatedElement"], json!([]));
}
