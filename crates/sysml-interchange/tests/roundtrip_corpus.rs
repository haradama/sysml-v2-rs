//! JSON round-trip over the whole standard library, resolved first so the
//! reified typings and specializations -- and the derived properties
//! computed from them -- are exercised at full scale. Skipped when the
//! corpus submodule is not checked out.

use std::path::Path;

#[test]
fn library_round_trips_through_json() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sysml-stdlib/library");
    if !root.exists() {
        eprintln!("skipping: {} not checked out", root.display());
        return;
    }
    let files = sysml_semantics::model_files(&root);

    let mut ws = sysml_semantics::Workspace::new();
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap();
        ws.add_file(path.to_string_lossy(), &text);
    }
    ws.resolve_all();
    // the strict pipeline: the implied specializations become part of the
    // model before it is serialized
    let implied = ws.materialize_implied();
    assert!(implied > 1_000, "hardly anything was implied: {implied}");
    let model = ws.model();
    assert!(model.len() > 10_000);

    // As text, which is two gigabytes: built whole as a `serde_json::Value`
    // it is fifteen, and there would be two of them to compare.
    let extras = sysml_interchange::Extras::default();
    let mut text = Vec::new();
    sysml_interchange::write_json(model, &extras, &mut text).unwrap();
    let (rebuilt, _roots, read) = sysml_interchange::read_json(&text).unwrap();
    assert_eq!(rebuilt.len(), model.len());

    let objects: Vec<&serde_json::value::RawValue> = serde_json::from_slice(&text).unwrap();
    assert_eq!(read, objects.len());
    assert!(objects.len() > model.len(), "no memberships were written");

    let mut again = Vec::with_capacity(text.len());
    sysml_interchange::write_json(&rebuilt, &extras, &mut again).unwrap();
    let rewritten: Vec<&serde_json::value::RawValue> = serde_json::from_slice(&again).unwrap();
    assert_eq!(rewritten.len(), objects.len());

    let threads = std::thread::available_parallelism().map_or(1, |it| it.get());
    let share = objects.len().div_ceil(threads);
    let mut ids = std::collections::HashSet::new();
    std::thread::scope(|scope| {
        let shares: Vec<_> = objects
            .chunks(share)
            .zip(rewritten.chunks(share))
            .map(|(first, second)| {
                scope.spawn(move || -> Vec<String> {
                    first
                        .iter()
                        .zip(second)
                        .map(|(first, second)| strict(first, second))
                        .collect()
                })
            })
            .collect();
        for share in shares {
            let share = share.join();
            ids.extend(share.unwrap_or_else(|why| std::panic::resume_unwind(why)));
        }
    });
    // no UUID collisions -- among the elements and among the memberships
    // synthesized between them alike
    assert_eq!(ids.len(), objects.len(), "duplicate element UUIDs");
}

/// The `@id` of one object, whose shape is what the standard asks.
///
/// Every object carries every property its metaclass declares that a model
/// stores (KerML 10.4.5), and every derived one but those this crate has
/// no derivation for (Table 13 note 4) -- which are named, and are never
/// written at all.
///
/// `rewritten` is the same object written again, once read back.
fn strict(
    written: &serde_json::value::RawValue,
    rewritten: &serde_json::value::RawValue,
) -> String {
    let object: serde_json::Value = serde_json::from_str(written.get()).unwrap();
    // in whatever order its properties come, which JSON does not hold to
    if written.get() != rewritten.get() {
        let again: serde_json::Value = serde_json::from_str(rewritten.get()).unwrap();
        assert_eq!(again, object, "read back as it was written");
    }
    let kind = sysml_model::ElementKind::from_name(object["@type"].as_str().unwrap()).unwrap();
    let mut declared: std::collections::BTreeSet<&str> = std::iter::once(kind)
        .chain(kind.ancestors().iter().copied())
        .flat_map(|k| k.own_features())
        .map(|meta| meta.name)
        .collect();
    declared.insert("@type");
    declared.insert("@id");
    let written: std::collections::BTreeSet<&str> = object
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert!(
        written.is_subset(&declared),
        "a {} carries {:?}",
        kind.name(),
        written.difference(&declared).collect::<Vec<_>>()
    );
    for name in declared.difference(&written).copied() {
        let derived = kind.feature(name).is_some_and(|meta| meta.derived);
        // whether an invocation is model-level evaluable is not said
        // where what it invokes did not resolve
        let unsaid = name == "isModelLevelEvaluable";
        assert!(
            derived && (sysml_interchange::UNDERIVED.contains(&name) || unsaid),
            "a {} leaves out {name}",
            kind.name()
        );
    }
    object["@id"].as_str().unwrap().to_string()
}

/// What a declaration writes as its own relationship's -- a chain under
/// the subsetting that names it, a conjugated port's typing -- is written
/// and read back as the relationship's, and as nothing the declaring
/// feature owns.
#[test]
fn a_chain_and_a_conjugated_port_typing_round_trip_as_written() {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file(
        "m.sysml",
        "package P {\n\
         \tport def PD { out attribute x; }\n\
         \tpart def A { port pt : ~PD; }\n\
         \tpart f : A;\n\
         \tref sub :> f.pt;\n\
         }\n",
    );
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    let json = sysml_interchange::to_json(ws.model());
    let objects = json.as_array().unwrap();
    let by_id = |id: &serde_json::Value| {
        objects
            .iter()
            .find(|it| it["@id"] == id["@id"])
            .expect("a reference to an element the document holds")
    };
    let named = |name: &str| {
        objects
            .iter()
            .find(|it| it["declaredName"] == name)
            .unwrap_or_else(|| panic!("`{name}` is written"))
    };

    // `sub` owns its subsetting and nothing else: no feature named `pt`
    let sub = named("sub");
    assert_eq!(sub["ownedFeature"], serde_json::json!([]));
    let subsetting = objects
        .iter()
        .find(|it| it["@type"] == "Subsetting" && it["owningRelatedElement"]["@id"] == sub["@id"])
        .expect("`sub` subsets the chain");
    let related = subsetting["ownedRelatedElement"].as_array().unwrap();
    assert_eq!(related.len(), 1, "the chain is the subsetting's own");
    assert_eq!(related[0], subsetting["subsettedFeature"]);
    let chain = by_id(&related[0]);
    assert_eq!(chain["owningRelationship"]["@id"], subsetting["@id"]);
    assert_eq!(
        chain["ownedFeatureChaining"].as_array().map(Vec::len),
        Some(2),
        "a chaining for each step"
    );
    assert_eq!(chain["chainingFeature"][0]["@id"], named("f")["@id"]);
    assert_eq!(chain["chainingFeature"][1]["@id"], named("pt")["@id"]);

    // and `pt` is typed by the conjugate through a typing of its own kind
    let pt = named("pt");
    let typing = objects
        .iter()
        .find(|it| it["@type"] == "ConjugatedPortTyping")
        .expect("`~PD` is a conjugated port typing");
    assert_eq!(typing["typedFeature"]["@id"], pt["@id"]);
    assert_eq!(typing["conjugatedPortDefinition"], typing["type"]);
    assert_eq!(pt["ownedTyping"][0]["@id"], typing["@id"]);
    assert!(
        pt["type"]
            .as_array()
            .unwrap()
            .iter()
            .any(|it| it["@id"] == typing["type"]["@id"]),
        "`pt` is of the type it is typed by"
    );

    let (rebuilt, _roots) = sysml_interchange::from_json(&json).unwrap();
    assert_eq!(sysml_interchange::to_json(&rebuilt), json);
}

/// A connector end written as a dotted name is a chain of its own:
/// `chainingFeature` is derived from the `FeatureChaining`s the end owns,
/// so a document that says `connect a.x to b;` relates `a.x` writes those
/// relationships, and reads back the same. Written with the steps alone and
/// no chaining, a reader that derives `chainingFeature` as the standard
/// does found the end chained through nothing.
#[test]
fn an_end_written_as_a_dotted_name_round_trips_its_chainings() {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file(
        "m.sysml",
        "part def A {\n\
         \tpart a { port x; attribute m; action s; }\n\
         \tpart b;\n\
         \tattribute w { attribute h; }\n\
         \tconnection connect a.x to b;\n\
         \tbind w.h = a.m;\n\
         \taction z { first a.s then b; }\n\
         }\n",
    );
    ws.resolve_all();
    // and a second pass takes the chainings it made rather than making more
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    let json = sysml_interchange::to_json(ws.model());
    let objects = json.as_array().unwrap();
    let chained: Vec<&serde_json::Value> = objects
        .iter()
        .filter(|it| {
            it["@type"] == "Feature"
                && it["chainingFeature"]
                    .as_array()
                    .is_some_and(|c| !c.is_empty())
        })
        .collect();
    let mut steps: Vec<(&str, &str)> = Vec::new();
    for end in &chained {
        // which the end refers to: `OwnedReferenceSubsetting =
        // ... | ownedRelatedElement += OwnedFeatureChain`
        let refers = objects
            .iter()
            .find(|it| it["referencedFeature"]["@id"] == end["@id"])
            .expect("an end refers to it");
        assert_eq!(refers["@type"], "ReferenceSubsetting");
        let referring = objects
            .iter()
            .find(|it| it["@id"] == refers["referencingFeature"]["@id"])
            .unwrap();
        assert_eq!(referring["isEnd"], true);
        let chainings = end["ownedFeatureChaining"].as_array().unwrap();
        assert_eq!(
            chainings.len(),
            end["chainingFeature"].as_array().unwrap().len(),
            "a chaining for each step"
        );
        for (chaining, step) in chainings
            .iter()
            .zip(end["chainingFeature"].as_array().unwrap())
        {
            let chaining = objects
                .iter()
                .find(|it| it["@id"] == chaining["@id"])
                .expect("the chaining is written");
            assert_eq!(chaining["@type"], "FeatureChaining");
            assert_eq!(chaining["featureChained"]["@id"], end["@id"]);
            assert_eq!(chaining["owningRelatedElement"]["@id"], end["@id"]);
            assert_eq!(&chaining["chainingFeature"], step);
        }
        let first = objects
            .iter()
            .find(|it| it["@id"] == end["chainingFeature"][0]["@id"])
            .unwrap();
        let last = objects
            .iter()
            .find(|it| it["@id"] == end["chainingFeature"][1]["@id"])
            .unwrap();
        steps.push((
            first["declaredName"].as_str().unwrap(),
            last["declaredName"].as_str().unwrap(),
        ));
    }
    steps.sort();
    assert_eq!(steps, [("a", "m"), ("a", "s"), ("a", "x"), ("w", "h")]);

    let (rebuilt, _roots) = sysml_interchange::from_json(&json).unwrap();
    assert_eq!(sysml_interchange::to_json(&rebuilt), json);
}

/// `1e-24` read from the text of a document is the number it was written
/// as, and not the one beside it.
#[test]
fn a_real_number_is_read_as_it_was_written() {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file(
        "m.sysml",
        "package P { attribute a = 1E-24; attribute b = 1.66053906660e-27; }",
    );
    ws.resolve_all();
    let extras = sysml_interchange::Extras::default();
    let mut text = Vec::new();
    sysml_interchange::write_json(ws.model(), &extras, &mut text).unwrap();
    let (model, _roots, _) = sysml_interchange::read_json(&text).unwrap();
    let reals: Vec<f64> = model
        .ids()
        .filter_map(|id| match model.maybe(id, "value")? {
            sysml_model::Value::Real(it) => Some(*it),
            _ => None,
        })
        .collect();
    assert_eq!(reals, [1E-24, 1.66053906660e-27]);
}
