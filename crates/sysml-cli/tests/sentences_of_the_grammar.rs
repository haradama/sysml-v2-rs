//! Sentences made from the published grammar, each through all it may go
//! through: read, written out as an interchange document, written back
//! from that as notation, and read again -- as the same model.
//!
//! The corpus is what people write, and what people write is the common
//! alternative of each production. These were drawn from the grammar
//! itself (`bnf/*.kebnf` of the release), choosing the alternatives used
//! least so far, so each of the seldom-written ones is here somewhere.
//! The names in them are mostly of nothing: what is asked is the shape
//! of the model, and whether the words survive. Those kept are the ones
//! the toolchain took through whole, so a line that fails is a thing it
//! could once do.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;
use sysml_syntax::Dialect;

/// Properties worked out from others, which say nothing of their own.
const DERIVED: [&str; 10] = [
    "@id",
    "elementId",
    "ownedMemberElementId",
    "memberElementId",
    "qualifiedName",
    "ownedMemberElement",
    "memberName",
    "memberShortName",
    "owningNamespace",
    "owner",
];

/// What the names in the sentences are of.
const SYSML: &str = "\
part def Foo { part Bar : Foo; part 'two words' : Foo; part a : Foo; part b : Foo; part x : Foo; }\n\
part a : Foo { part b : Foo { part c : Foo; } }\n\
part b : Foo;\n\n";

/// What the names in the sentences are of.
const KERML: &str = "\
class Foo { feature Bar : Foo; feature 'two words' : Foo; feature a : Foo; feature b : Foo; feature x : Foo; }\n\
feature a : Foo { feature b : Foo { feature c : Foo; } }\n\
feature b : Foo;\n\n";

fn document(file: &str, text: &str) -> Vec<Value> {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file(file, text);
    ws.resolve_all();
    let extras = sysml_cli::exchange::extras(&mut ws, |_| false);
    serde_json::from_value(sysml_interchange::to_json_with(ws.model(), &extras)).unwrap()
}

/// What a document says, an element at a time and each where it is owned:
/// its metaclass, what it states, and where what it refers to is owned.
fn said(document: &[Value]) -> BTreeMap<Vec<usize>, Vec<String>> {
    let by_id: HashMap<&str, &Value> = document
        .iter()
        .map(|it| (it["@id"].as_str().unwrap(), it))
        .collect();
    let owned = |it: &Value| -> Vec<String> {
        ["ownedRelationship", "ownedRelatedElement"]
            .iter()
            .filter_map(|key| it[key].as_array())
            .flatten()
            .filter_map(|it| it["@id"].as_str().map(str::to_string))
            .collect()
    };
    let held: std::collections::HashSet<String> = document.iter().flat_map(owned).collect();
    let mut at: HashMap<String, Vec<usize>> = HashMap::new();
    let mut next: Vec<(String, Vec<usize>)> = document
        .iter()
        .filter_map(|it| it["@id"].as_str())
        .filter(|id| !held.contains(*id))
        .enumerate()
        .map(|(n, id)| (id.to_string(), vec![n]))
        .collect();
    while let Some((id, path)) = next.pop() {
        let Some(it) = by_id.get(id.as_str()) else {
            continue;
        };
        for (n, child) in owned(it).into_iter().enumerate() {
            next.push((child, [path.as_slice(), &[n]].concat()));
        }
        at.insert(id, path);
    }
    at.iter()
        .map(|(id, path)| {
            let it = by_id[id.as_str()].as_object().unwrap();
            let mut said: Vec<String> = it
                .iter()
                .filter(|(key, _)| !DERIVED.contains(&key.as_str()))
                // the text of a model is laid out anew
                .filter(|(key, _)| !(*key == "body" && it["@type"] == "TextualRepresentation"))
                .filter_map(|(key, value)| match value {
                    Value::Array(_) => None,
                    Value::Object(refers) => {
                        let to = refers["@id"].as_str().and_then(|id| at.get(id));
                        Some(format!("{key} {to:?}"))
                    }
                    plain => Some(format!("{key} {plain}")),
                })
                .collect();
            said.sort();
            (path.clone(), said)
        })
        .collect()
}

/// What went wrong on the way, where anything did.
fn lost(file: &str, text: &str) -> Option<String> {
    let dialect = Dialect::from_path(file);
    let parsed = sysml_syntax::parse_dialect(text, dialect);
    if !parsed.ok() {
        return Some(format!("is refused: {:?}", parsed.errors()));
    }
    let before = document(file, text);
    let bytes = serde_json::to_vec(&before).unwrap();
    let read = sysml_interchange::read_json(&bytes);
    let Ok((model, roots, _)) = read else {
        return Some(format!("is no document: {:?}", read.err()));
    };
    let back = sysml_cli::textual::write(&model, &roots, &HashMap::new());
    if !back.unwritten.is_empty() {
        return Some(format!("is not all written: {:?}", back.unwritten));
    }
    let again = sysml_syntax::parse_dialect(&back.sysml, dialect);
    if !again.ok() {
        return Some(format!(
            "comes back as\n{}\n{:?}",
            back.sysml,
            again.errors()
        ));
    }
    let (before, after) = (said(&before), said(&document(file, &back.sysml)));
    let differs = before
        .iter()
        .find(|(path, said)| after.get(*path) != Some(said))
        .map(|(path, said)| (said, after.get(path)));
    (differs.is_some() || before.len() != after.len())
        .then(|| format!("comes back as another model:\n{}\n{differs:?}", back.sysml))
}

fn all_kept(file: &str, names: &str, sentences: &str) {
    let failed: Vec<String> = sentences
        .lines()
        .filter_map(|text| {
            lost(file, &format!("{names}{text}")).map(|why| format!("{text}\n  {why}"))
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{} of {} sentences:\n{}",
        failed.len(),
        sentences.lines().count(),
        failed.join("\n\n")
    );
}

#[test]
fn of_sysml() {
    all_kept("m.sysml", SYSML, include_str!("sentences/sysml.txt"));
}

#[test]
fn of_kerml() {
    all_kept("m.kerml", KERML, include_str!("sentences/kerml.txt"));
}
