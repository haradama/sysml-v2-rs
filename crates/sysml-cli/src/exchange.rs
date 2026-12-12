//! What `sysml export`, `sysml import` and the MCP tools beside them share:
//! a resolved workspace said the way the interchange crate needs it said,
//! and a document read against the library it refers to.
//!
//! The interchange crate serializes a model and knows nothing of files or
//! of name resolution; the workspace knows both. What passes between them
//! is gathered here once, so that the command line and the MCP server mean
//! the same thing by a document.

use std::collections::HashMap;

use sysml_interchange::Extras;
use sysml_model::{ElementId, ElementKind, Value};
use sysml_semantics::Workspace;

/// What only the resolver knows about the model in `ws`: what each import
/// brings in, which file each top-level declaration was written in, where
/// in the text each relationship was written, and which elements came in
/// as library models -- the files `library` says yes to.
///
/// One root namespace for each file, which is what a file of the notation
/// is and what KerML 10.2 has a model interchange file hold: "a single
/// root namespace and all the elements in the ownership tree root in that
/// namespace". The library's files are told apart like any other, so a
/// document that includes the library holds a root namespace for each of
/// its models, as its official serialization does.
pub fn extras(ws: &mut Workspace, library: impl Fn(usize) -> bool) -> Extras {
    let mut extras = Extras::default();
    let ids: Vec<ElementId> = ws.model().ids().collect();
    for &id in &ids {
        let imported = ws.imported_members(id);
        if !imported.is_empty() {
            extras.imported.insert(id, imported);
        }
        // and the part of that a specializing type inherits: what the
        // public and protected imports bring in, and not the private ones
        let inheritable = ws.inheritable_imported_members(id);
        if !inheritable.is_empty() {
            extras.inheritable_imported.insert(id, inheritable);
        }
        // an import of an alias imports the alias, not what it stands for
        if let Some(target) = ws.imported_alias(id).or_else(|| ws.import_of(id)) {
            extras.import_targets.insert(id, target);
        }
    }
    for file in 0..ws.file_count() {
        let roots = ws.file_roots(file);
        extras.documents.push(roots.to_vec());
        if library(file) {
            for &root in roots {
                extras.library.insert(root);
                extras.library.extend(ws.model().descendants(root));
            }
        }
    }
    extras.order = written_order(ws, &ids);
    extras
}

/// Where a child sorts among its siblings: after what was written if it
/// is implied, after what has syntax if it has none of its own, then by
/// where it was written, what a declaration says of itself before its
/// value, and last by where the model holds it.
type Place = (bool, u8, u32, u8, usize);

/// Owner -> what it owns in the order the text wrote it, for every owner
/// the model holds in another order.
///
/// `ownedRelationship` is ordered and the grammar fixes the order: the
/// typing, the multiplicity and the subsettings of `actions : Action [0..*]
/// :> x { doc ... }` come as they are written and before the body. The
/// builder makes the multiplicity and the body, and the resolver adds each
/// specialization once its name resolves, so the model holds those last.
///
/// A declaration is placed by where its syntax starts and a reified
/// relationship by where the name it resolved was written. What has no
/// place of its own stays behind whatever it followed, and an implied
/// relationship goes after everything written -- which is where the
/// official serialization of the library has every one of them.
fn written_order(ws: &Workspace, ids: &[ElementId]) -> HashMap<ElementId, Vec<ElementId>> {
    let model = ws.model();
    // where each name an element wrote was written, by what it reached
    let mut named: HashMap<(ElementId, ElementId), Vec<u32>> = HashMap::new();
    // -- but not of a namespace a qualified name passes through: the `a`
    // of `event a::b::c crosses a` is where `c` is written, not `a`
    for reference in ws.references().iter().filter(|it| !ws.qualifies(it)) {
        named
            .entry((reference.from, reference.target))
            .or_default()
            .push(reference.range.start().into());
    }
    for places in named.values_mut() {
        places.sort_unstable();
    }
    let mut out = HashMap::new();
    for &owner in ids {
        let children = model.owned(owner);
        if children.len() < 2 {
            continue;
        }
        let mut taken: HashMap<(ElementId, ElementId), usize> = HashMap::new();
        let expression = model.kind(owner).is_a(ElementKind::Expression);
        let invocation = model.kind(owner).is_a(ElementKind::InstantiationExpression);
        // where the last thing placed was written, and the last of what a
        // declaration says before its body
        let (mut last, mut last_said) = (0u32, 0u32);
        // and the last relationship among those the heading says, which
        // name resolution makes in the order written
        let mut last_related = 0u32;
        let mut keyed: Vec<(Place, ElementId)> = Vec::with_capacity(children.len());
        let mut values: Vec<usize> = Vec::new();
        // where the step of a chain before this one was written
        let mut step = 0u32;
        for (index, &child) in children.iter().enumerate() {
            let kind = model.kind(child);
            let implied = model.flag(child, "isImplied");
            // What a declaration says of itself before its body opens. One
            // of these with no place of its own -- a chain it redefines,
            // which no single name wrote -- stays with the others rather
            // than behind the body the builder made first.
            let said = [
                ElementKind::Specialization,
                ElementKind::Conjugation,
                ElementKind::Disjoining,
                ElementKind::Unioning,
                ElementKind::Intersecting,
                ElementKind::Differencing,
                ElementKind::FeatureChaining,
                ElementKind::FeatureInverting,
                ElementKind::TypeFeaturing,
            ]
            .iter()
            .any(|&heading| kind.is_a(heading));
            let written = ws
                .element_ranges(child)
                .map(|(whole, _)| whole.start().into());
            let place = match written {
                Some(place) => Some(place),
                // the builder makes a multiplicity from the clause that
                // writes it and keeps no syntax for it
                None if kind.is_a(ElementKind::Multiplicity) => multiplicity_clause(ws, owner)
                    // and one nothing wrote, the 1..1 a usage or an end is
                    // by default, comes after all that was written
                    .or_else(|| {
                        (kind == ElementKind::Multiplicity
                            && model.kind(owner).is_a(ElementKind::Usage))
                        .then_some(u32::MAX)
                    }),
                // an argument stands where the expression has it, the first
                // before the second: what is inside may have no syntax of
                // its own, or be a sequence that opens before the first
                None if invocation
                    && (model.direction(child).is_some() || kind == ElementKind::Membership) =>
                {
                    None
                }
                None => related_to(model, child)
                    .and_then(|target| {
                        let key = (owner, target);
                        let places = named.get(&key)?;
                        let nth = taken.entry(key).or_default();
                        // the clauses of a heading are in the model in
                        // the order written, and a name the same target
                        // has earlier -- a step of `~ a.b`, which the
                        // chain owns -- is no place of one after them
                        // -- nor is it the place of an end, which the
                        // grammar writes after all of the heading: the
                        // `c` of `connector ~ c.b featured by f from x to c`
                        let end = model.flag(child, "isEnd");
                        let skip = match (said || end) && !implied {
                            true => places[(*nth).min(places.len())..]
                                .iter()
                                .take_while(|&&place| place < last_related)
                                .count(),
                            false => 0,
                        };
                        *nth += skip;
                        let place = places.get(*nth).copied();
                        *nth += 1;
                        place
                    })
                    // and a relationship that owns what it relates is
                    // written where that is: the `= 1` of a feature value
                    .or_else(|| first_written(ws, child)),
            };
            // The last name of `N::f.a` is recorded as the whole of it,
            // which starts before `f` does; the model has the steps of a
            // chain in order
            let place = match kind {
                ElementKind::FeatureChaining => {
                    step = step.max(place.unwrap_or(0));
                    Some(step)
                }
                _ => place,
            };
            // `= 1` comes after all of that and before the body, and a
            // literal keeps no syntax to say where
            // -- and so does what `satisfy r by s { ... }` satisfies it by
            let value = kind.is_a(ElementKind::FeatureValue)
                || written.is_none()
                    && model.member_role(child) == Some(sysml_model::Role::Subject);
            if value && place.is_none() {
                values.push(keyed.len());
            }
            let place = match place {
                Some(place) if !implied => {
                    last = place;
                    // -- not the default that comes after all of it
                    if said || kind.is_a(ElementKind::Multiplicity) && place != u32::MAX {
                        last_said = last_said.max(place);
                    }
                    // a statement in the body is written there, with
                    // syntax of its own, and says nothing of the heading
                    if said && written.is_none() {
                        last_related = last_related.max(place);
                    }
                    place
                }
                _ if said => last_said,
                _ => last,
            };
            let rank = match () {
                // an end's follows what it reaches, with no place of its own
                () if said || kind == ElementKind::MultiplicityRange => 0,
                () if value => 1,
                () => 2,
            };
            // An expression's result is a parameter nobody wrote, and the
            // text kept of it is a member nobody wrote either: both come
            // after everything that was.
            let unwritten = match () {
                () if written.is_some() || !expression => 0,
                () if model.member_role(child) == Some(sysml_model::Role::Return) => 1,
                () if kind == ElementKind::TextualRepresentation => 2,
                () => 0,
            };
            keyed.push(((implied, unwritten, place, rank, index), child));
        }
        for at in values {
            keyed[at].0 .2 = last_said;
        }
        keyed.sort_by_key(|(key, _)| *key);
        let mut order: Vec<ElementId> = keyed.into_iter().map(|(_, child)| child).collect();
        // What a connector runs between is in the model in the order it was
        // written -- `connectorEnd->at(1)` is the one it runs from -- and
        // one with no place found for it, as `b` of `flow b to a.p { ... }`
        // has none, would otherwise have come after the other. And what an
        // `if` or a loop is handed is told apart by its order alone: the
        // empty braces of `#M action w while c { }` are written nowhere,
        // and before the condition they make it the `until` of a `loop`.
        let handed = sysml_model::structured_node(model.kind(owner));
        let runs = |it: &ElementId| match handed {
            true => model.direction(*it).is_some() && !model.flag(*it, "isImplied"),
            false => sysml_model::relates_through(model, *it),
        };
        let mut ends = children.iter().copied().filter(runs);
        for slot in order.iter_mut().filter(|slot| runs(slot)) {
            *slot = ends.next().expect("as many as were sorted");
        }
        as_the_grammar_has_it(model, owner, &mut order);
        if order != children {
            out.insert(owner, order);
        }
    }
    out
}

/// Put what the notation does not write in so many words, or writes where
/// another order would be read off it, where its production has it.
fn as_the_grammar_has_it(model: &sysml_model::Model, owner: ElementId, order: &mut Vec<ElementId>) {
    let kind = model.kind(owner);
    let to = |order: &mut Vec<ElementId>, it: ElementId, at: usize| {
        order.retain(|&other| other != it);
        order.insert(at.min(order.len()), it);
    };
    // `FlowDeclaration = FeatureDeclaration ValuePart? ... ( 'from' ...
    // 'to' ... )?`: the value of a flow before what it runs between, where
    // a name in the value or the heading gave an end an earlier place
    if kind.is_a(ElementKind::Connector) {
        let first_end = order.iter().position(|&it| model.flag(it, "isEnd"));
        let value = order
            .iter()
            .position(|&it| model.kind(it).is_a(ElementKind::FeatureValue));
        if let (Some(end), Some(at)) = (first_end, value) {
            if at > end {
                let value = order[at];
                to(order, value, end);
            }
        }
    }
    // `ConnectorEnd : Feature = ( ownedRelationship +=
    // OwnedCrossMultiplicityMember )? ( declaredName = NAME REFERENCES )?
    // ownedRelationship += OwnedReferenceSubsetting`, and `end [1] item a :
    // A` the same: the cross feature before what the end says of itself
    if model.flag(owner, "isEnd") {
        if let Some(cross) = sysml_model::owned_cross_feature(model, owner) {
            if order.contains(&cross) && !model.flag(cross, "isImplied") {
                to(order, cross, 0);
            }
        }
        // and the multiplicity of one that an end has unwritten after what
        // it reaches: name resolution gives it there to an end that is a
        // name, and the builder before it to one that is a declaration, so
        // `connect (d ::> b, b)` and `connect d ::> b to b` held the second
        // end's two in two orders
        let counted = order
            .iter()
            .copied()
            .find(|&it| model.kind(it) == ElementKind::Multiplicity);
        let reached = order.iter().position(|&it| {
            model.kind(it) == ElementKind::ReferenceSubsetting && !model.flag(it, "isImplied")
        });
        if let (Some(it), Some(at)) = (counted, reached) {
            let at = match order.iter().position(|&other| other == it) {
                Some(was) if was < at => at,
                _ => at + 1,
            };
            to(order, it, at);
        }
    }
    // `PortDefinition = DefinitionPrefix 'port' 'def' Definition
    // ownedRelationship += ConjugatedPortDefinitionMember`
    let conjugated = order
        .iter()
        .copied()
        .find(|&it| model.kind(it) == ElementKind::ConjugatedPortDefinition);
    if let Some(it) = conjugated {
        // what is implied still follows what is written
        let at = order
            .iter()
            .filter(|&&other| other != it && !model.flag(other, "isImplied"))
            .count();
        to(order, it, at);
    }
    // `AssignmentNodeDeclaration = ... 'assign' ownedRelationship +=
    // AssignmentTargetMember ownedRelationship += FeatureChainMember ':='
    // ownedRelationship += NodeParameterMember`
    if kind == ElementKind::AssignmentActionUsage {
        let assigned = order
            .iter()
            .copied()
            .find(|&it| model.kind(it) == ElementKind::Membership);
        let target = order
            .iter()
            .position(|&it| model.kind(it) == ElementKind::ReferenceUsage);
        if let (Some(it), Some(at)) = (assigned, target) {
            to(order, it, at + 1);
        }
    }
}

/// Where the first thing under `elem` that has syntax of its own starts.
fn first_written(ws: &Workspace, elem: ElementId) -> Option<u32> {
    let model = ws.model();
    let mut under: Vec<ElementId> = model.owned(elem).iter().rev().copied().collect();
    while let Some(at) = under.pop() {
        if let Some((whole, _)) = ws.element_ranges(at) {
            return Some(whole.start().into());
        }
        under.extend(model.owned(at).iter().rev());
    }
    None
}

/// Where the `[..]` of a declaration is written.
fn multiplicity_clause(ws: &Workspace, declared: ElementId) -> Option<u32> {
    let file = ws.element_file(declared)?;
    let (whole, _) = ws.element_ranges(declared)?;
    let covering = ws.file_parse(file).syntax().covering_element(whole);
    // the smallest node written there, or the ones it is all there is of
    let declaration = covering
        .ancestors()
        .find(|node| node.text_range() == whole)?;
    declaration
        .children()
        .find(|part| part.kind() == sysml_syntax::SyntaxKind::MULTIPLICITY)
        .map(|clause| clause.text_range().start().into())
}

/// The element a relationship relates its owner to, under the name its
/// metaclass gives that end, or that the end of a connector reaches.
fn related_to(model: &sysml_model::Model, relationship: ElementId) -> Option<ElementId> {
    // the end of a connector that only names what it reaches: in `connect
    // x ::> a to b` the second is where `b` is, and not behind whatever
    // the model holds before it
    if sysml_model::relates_through(model, relationship) {
        let says = |of: ElementId, kind: ElementKind, what: &str| {
            let said = model
                .owned(of)
                .iter()
                .find(|&&it| model.kind(it) == kind && !model.flag(it, "isImplied"))?;
            model.maybe(*said, what)?.as_id()
        };
        // what a flow runs to is named by what flows, the last step of
        // the path to it: `flow from b to a.p` names no path to `b`
        let flows = || {
            let mut owned = model.owned(relationship).iter();
            owned.find_map(|&it| says(it, ElementKind::Redefinition, "redefinedFeature"))
        };
        let reached = match model.kind(relationship) {
            ElementKind::FlowEnd => flows(),
            _ => None,
        }
        .or_else(|| {
            says(
                relationship,
                ElementKind::ReferenceSubsetting,
                "referencedFeature",
            )
        })?;
        return Some(
            model
                .chaining_feature(reached)
                .last()
                .copied()
                .unwrap_or(reached),
        );
    }
    if !model.kind(relationship).is_a(ElementKind::Relationship) {
        return None;
    }
    [
        "superclassifier",
        "conjugatedPortDefinition",
        "type",
        "redefinedFeature",
        "referencedFeature",
        "crossedFeature",
        "subsettedFeature",
        "general",
        "originalType",
        "disjoiningType",
        "featuringType",
        "invertingFeature",
        "differencingType",
        "unioningType",
        "intersectingType",
        "chainingFeature",
        "memberElement",
    ]
    .iter()
    .find_map(|end| match model.maybe(relationship, end) {
        Some(Value::Ref(target)) => Some(*target),
        _ => None,
    })
}

/// A document read back.
pub struct Document {
    /// What it holds.
    pub model: sysml_model::Model,
    /// What nothing in it owns, short of what stands in for the library.
    pub roots: Vec<ElementId>,
    /// How many objects the document held.
    pub objects: usize,
    /// The elements that stand for library elements it names and does not
    /// carry, each with the library's name for it.
    pub outside: HashMap<ElementId, String>,
    /// The library's names for those the model refers to, rather than
    /// only owns through the namespace at the top of the document.
    pub library: Vec<String>,
}

/// How many library elements a document may name without carrying before
/// it is read as the model server's business rather than this one's.
const STOOD_IN: usize = 10_000;

/// Every `@id` the standard library in `ws` publishes, and what it names:
/// an element, or the membership that owns one, which a reference to
/// stands for the element it owns.
///
/// `ws` is the library resolved and with what it implies written in, as
/// `sysml export` writes it: what is implied is part of what names an
/// element, and the UUIDs KerML 9.1 makes normative are over names.
pub fn published(ws: &mut Workspace) -> HashMap<String, ElementId> {
    let extras = extras(ws, |_| true);
    let (uuids, bridges) = sysml_interchange::published_uuids(ws.model(), &extras);
    bridges
        .into_iter()
        .chain(uuids)
        .map(|(elem, uuid)| (uuid.to_string(), elem))
        .collect()
}

/// A document read into a model, with what it refers to in the library
/// and does not carry stood in for.
///
/// A document written without the library names every library element
/// its model specializes, and every definition specializes one; a page of
/// a model server's elements names its neighbours the same way. That is
/// what KerML 10.3 has a project do -- "every element referenced in a
/// model interchange file ... shall either also be contained in a model
/// interchange file in that project interchange file, or in one of the
/// projects referenced" -- and the standard libraries are the project
/// every model uses. Their elements have the `@id`s KerML 9.1 makes
/// normative, so each one `library` knows is read as an element standing
/// for that library element -- named where it is used, declared nowhere --
/// whichever tool wrote the document, and only an `@id` nothing answers to
/// is refused.
///
/// `published` is [`published`] of that library. Working it out resolves
/// the whole library, and a document that stands on its own needs none of
/// it: read first with `None`, which refuses a reference the document does
/// not carry, and again with the UUIDs only then.
///
/// # Errors
///
/// Whatever [`sysml_interchange::read_json`] refuses, and
/// [`sysml_interchange::ImportError::UnknownReference`] for an `@id` that
/// neither the document nor the library declares.
pub fn read_document(
    bytes: &[u8],
    library: &Workspace,
    published: Option<&HashMap<String, ElementId>>,
) -> Result<Document, sysml_interchange::ImportError> {
    use serde_json::{json, Value as Json};
    use sysml_interchange::ImportError;
    let published = match (sysml_interchange::read_json(bytes), published) {
        (Ok((model, roots, objects)), _) => {
            return Ok(Document {
                model,
                roots,
                objects,
                outside: HashMap::default(),
                library: Vec::new(),
            })
        }
        (Err(ImportError::UnknownReference(_)), Some(published)) => published,
        (Err(why), _) => return Err(why),
    };
    let mut document: Vec<Json> =
        serde_json::from_slice(bytes).map_err(|why| ImportError::NotJson(why.to_string()))?;
    let objects = document.len();
    let declared: std::collections::HashSet<String> = document
        .iter()
        .filter_map(|object| object["@id"].as_str().map(str::to_string))
        .collect();
    // The references a reader resolves: what each element says it owns,
    // and the properties its metaclass stores. A derived one is not read
    // back, and the library's are in every list of inherited members in
    // great numbers.
    let mut wanted: Vec<String> = Vec::new();
    // and of those, the ones the model names rather than owns
    let mut named: std::collections::HashSet<String> = std::collections::HashSet::new();
    for object in &document {
        let kind = object["@type"].as_str().and_then(ElementKind::from_name);
        for (key, value) in object.as_object().into_iter().flatten() {
            let owns = matches!(
                key.as_str(),
                "ownedElement" | "ownedRelatedElement" | "ownedRelationship"
            );
            let read = owns
                || kind
                    .and_then(|kind| kind.feature(key))
                    .is_some_and(|meta| !meta.derived);
            if !read {
                continue;
            }
            let referred = match value {
                Json::Array(all) => all.iter().collect(),
                one => vec![one],
            };
            for id in referred.iter().filter_map(|it| it["@id"].as_str()) {
                if !declared.contains(id) {
                    wanted.push(id.to_string());
                    if !owns {
                        named.insert(id.to_string());
                    }
                }
            }
        }
    }
    let mut outside: HashMap<String, ElementId> = HashMap::default();
    let base = library.model();
    let stand_in =
        |document: &mut Vec<Json>, outside: &mut HashMap<String, ElementId>, id: &str| -> bool {
            if outside.contains_key(id) {
                return true;
            }
            let Some(&elem) = published.get(id) else {
                return false;
            };
            document.push(json!({
                "@type": base.kind(elem).name(),
                "@id": id,
                "declaredName": id,
            }));
            outside.insert(id.to_string(), elem);
            true
        };
    for id in &wanted {
        stand_in(&mut document, &mut outside, id);
    }
    // and whatever the reader turns out to resolve besides, one at a
    // time: the handful of derived properties it does read back
    let (model, roots) = loop {
        match sysml_interchange::from_json(&Json::Array(document.clone())) {
            Ok(read) => break read,
            Err(ImportError::UnknownReference(id))
                if outside.len() < STOOD_IN && stand_in(&mut document, &mut outside, &id) =>
            {
                named.insert(id);
            }
            Err(why) => return Err(why),
        }
    };
    let mut names: Vec<String> = Vec::new();
    let outside: HashMap<ElementId, String> = model
        .ids()
        .filter_map(|id| {
            let uuid = model.name(id)?;
            let stood_for = *outside.get(uuid)?;
            let name = library.qualified_name_written(stood_for);
            if named.contains(uuid) {
                names.push(name.clone());
            }
            Some((id, name))
        })
        .collect();
    names.sort();
    names.dedup();
    // what stands for a library element answers to the library's name for
    // it from here on: a drawing that shows what a definition specializes
    // labels it `Parts::Part`, not the UUID it was looked up by
    let mut model = model;
    for (&id, name) in &outside {
        model.set(id, "declaredName", sysml_model::Value::String(name.clone()));
    }
    Ok(Document {
        library: names,
        roots: roots
            .into_iter()
            .filter(|root| !outside.contains_key(root))
            .collect(),
        model,
        objects,
        outside,
    })
}
