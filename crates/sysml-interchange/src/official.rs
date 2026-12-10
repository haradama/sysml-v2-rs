//! The UUIDs of KerML 9.1 against the ones the standard publishes.
//!
//! "The elementIds constructed as given above shall be normative across
//! all forms of interchange of the library models", and the official
//! serialization of the libraries (`sysml.library.xmi.implied` in the
//! release) carries them: 405 465 elements in 94 files. Each file is read
//! here as the model it spells -- XMI is the same abstract syntax, with
//! ownership written as nesting -- and every element's UUID is worked out
//! again from where it stands in that model. Nothing of the UUID written
//! in the file is kept by the reading, so what comes out the same was
//! derived.
//!
//! The serialization with implied relationships is the one read, because
//! a name is part of the path: a result parameter nobody named is called
//! `result` by a redefinition nobody wrote.
//!
//! Skipped when the release is not checked out.

use super::*;

/// One element of an XML document: its tag, its attributes and what is
/// nested in it.
struct Xml {
    tag: String,
    attributes: Vec<(String, String)>,
    children: Vec<Xml>,
}

impl Xml {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// `&lt;` and its kin, and `&#xA;`.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let end = rest[at..].find(';').expect("an entity ends") + at;
        let entity = &rest[at + 1..end];
        match entity {
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "amp" => out.push('&'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => {
                let code = match entity.strip_prefix("#x") {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => entity.trim_start_matches('#').parse(),
                };
                out.push(char::from_u32(code.expect("a character reference")).unwrap());
            }
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The document element of a file of XMI as the release writes it: tags,
/// attributes and nesting, with no text between.
fn parse_xml(text: &str) -> Xml {
    let bytes = text.as_bytes();
    let mut open: Vec<Xml> = Vec::new();
    let mut at = 0;
    loop {
        at += text[at..].find('<').expect("a document element");
        if bytes[at + 1] == b'?' {
            at += text[at..].find("?>").unwrap() + 2;
            continue;
        }
        if bytes[at + 1] == b'/' {
            at += text[at..].find('>').unwrap() + 1;
            let done = open.pop().unwrap();
            match open.last_mut() {
                Some(parent) => parent.children.push(done),
                None => return done,
            }
            continue;
        }
        let name_end = at
            + text[at..]
                .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                .unwrap();
        let mut element = Xml {
            tag: text[at + 1..name_end].to_string(),
            attributes: Vec::new(),
            children: Vec::new(),
        };
        at = name_end;
        let closed = loop {
            at += text[at..].len() - text[at..].trim_start().len();
            if text[at..].starts_with("/>") {
                at += 2;
                break true;
            }
            if bytes[at] == b'>' {
                at += 1;
                break false;
            }
            let equals = at + text[at..].find('=').unwrap();
            let quote = bytes[equals + 1] as char;
            let end = equals + 2 + text[equals + 2..].find(quote).unwrap();
            element.attributes.push((
                text[at..equals].to_string(),
                unescaped(&text[equals + 2..end]),
            ));
            at = end + 1;
        };
        if !closed {
            open.push(element);
            continue;
        }
        match open.last_mut() {
            Some(parent) => parent.children.push(element),
            None => return element,
        }
    }
}

/// One element of XMI and everything nested in it, as the objects of a
/// document: an attribute by the type its property has, a reference
/// nested as `<superclassifier href="file#id"/>` by the id it names, and
/// ownership -- `ownedRelationship`, `ownedRelatedElement` -- by nesting.
fn objects_of(xml: &Xml, out: &mut Vec<Json>) -> String {
    let type_name = xml
        .attribute("xsi:type")
        .unwrap_or(&xml.tag)
        .rsplit(':')
        .next()
        .unwrap();
    let kind = ElementKind::from_name(type_name).expect("a metaclass");
    let id = xml.attribute("xmi:id").expect("an id").to_string();
    let mut object = Map::new();
    object.insert("@type".into(), type_name.into());
    object.insert("@id".into(), id.clone().into());
    let reference = |id: &str| json!({ "@id": id });
    for (name, value) in &xml.attributes {
        let Some(meta) = kind.feature(name).filter(|_| name != "elementId") else {
            continue;
        };
        let written = match meta.ty {
            FeatureType::Data(PrimitiveType::Boolean) => Json::from(value == "true"),
            FeatureType::Data(PrimitiveType::Integer | PrimitiveType::UnlimitedNatural) => {
                Json::from(value.parse::<i64>().unwrap())
            }
            FeatureType::Data(PrimitiveType::Real) => Json::from(value.parse::<f64>().unwrap()),
            FeatureType::Data(PrimitiveType::String) | FeatureType::Enumeration(_) => {
                Json::from(value.as_str())
            }
            FeatureType::Class(_) if meta.many => {
                Json::Array(value.split_whitespace().map(reference).collect())
            }
            FeatureType::Class(_) => reference(value),
        };
        object.insert(name.clone(), written);
    }
    let at = out.len();
    out.push(Json::Null);
    for child in &xml.children {
        let name = child.tag.as_str();
        if matches!(name, "ownedRelationship" | "ownedRelatedElement") {
            let owned = objects_of(child, out);
            let list = object.entry(name).or_insert_with(|| json!([]));
            list.as_array_mut().unwrap().push(reference(&owned));
            continue;
        }
        let meta = kind.feature(name).expect("a property");
        let href = child.attribute("href").expect("a reference");
        let named = reference(href.rsplit('#').next().unwrap());
        match meta.many {
            true => {
                let list = object.entry(name).or_insert_with(|| json!([]));
                list.as_array_mut().unwrap().push(named);
            }
            false => {
                object.insert(name.into(), named);
            }
        }
    }
    out[at] = Json::Object(object);
    id
}

#[test]
fn the_ids_of_the_official_library_serialization_are_reproduced() {
    let release = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/sysml-v2-release/sysml.library.xmi.implied");
    if !release.exists() {
        eprintln!("skipping: {} not checked out", release.display());
        return;
    }
    let mut files = Vec::new();
    let mut pending = vec![release];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => pending.push(path),
                false => files.push(path),
            }
        }
    }
    files.sort();
    assert_eq!(files.len(), 94, "the library models of the release");

    // every file at once: a library model refers into the others
    let mut objects = Vec::new();
    let mut of_file: Vec<(String, std::ops::Range<usize>)> = Vec::new();
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap();
        let from = objects.len();
        objects_of(&parse_xml(&text), &mut objects);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        of_file.push((name, from..objects.len()));
    }
    assert!(objects.len() > 400_000, "{}", objects.len());

    let built: Vec<Element<'_>> = objects.iter().map(Element::Built).collect();
    let (model, roots, read) = read_elements(&built).unwrap();
    let named = read.named;
    assert_eq!(roots.len(), 94, "a root namespace for each");
    let Identities {
        uuids,
        bridges,
        library,
        ..
    } = identities_of(&model, &Extras::default(), true);

    // what each object of the files is in the model: an element, or the
    // membership standing between an element and its owner
    let derived = |object: &Json| -> Option<Uuid> {
        let id = object["@id"].as_str().unwrap();
        match named.get(id) {
            Some(element) => uuids.get(element).copied(),
            None => {
                let member = object["ownedRelatedElement"][0]["@id"].as_str()?;
                bridges.get(named.get(member)?).copied()
            }
        }
    };
    let mut all = 0usize;
    for (name, range) in &of_file {
        // the root namespace is in no library package, and 9.1 says
        // nothing of it; the membership that owns the package is made as
        // the package's members are
        let in_package = &objects[range.clone()][1..];
        let other: Vec<&str> = in_package
            .iter()
            .filter(|object| {
                derived(object).map(|uuid| uuid.to_string()).as_deref() != object["@id"].as_str()
            })
            .map(|object| object["@id"].as_str().unwrap())
            .take(5)
            .collect();
        assert!(other.is_empty(), "{name}: {other:?} are derived otherwise");
        all += in_package.len();
    }
    // every one of them, in every file
    assert_eq!(all, objects.len() - 94);

    // and every element of a library package is a library element
    let packaged = objects
        .iter()
        .filter(|object| object["@type"] == "LibraryPackage")
        .count();
    assert_eq!(packaged, 94);
    assert!(library.len() > 300_000, "{}", library.len());
}
