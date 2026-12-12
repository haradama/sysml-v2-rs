//! Structural checks of a drawing against the model it came from, run over
//! the vendored SysML-v2-Release corpus.
//!
//! The other corpus tests ask whether the model is right. These ask whether
//! the picture is faithful to it: that every box stands for an element in
//! scope, that no element is drawn twice or lost, that every line ends on a
//! box, and that the specializations the model holds are exactly the ones
//! drawn.
//!
//! Skipped when the submodule is not checked out.

use std::collections::HashSet;

use sysml_corpus::{kerml_examples, sysml_examples};
use sysml_diagram::{definition_diagram, interconnection_diagram, Diagram, Relation, Shape};
use sysml_model::{ElementId, ElementKind, Model, Role, Value};
use sysml_semantics::Workspace;

fn loaded(path: &std::path::Path) -> Workspace {
    let mut ws = Workspace::new();
    ws.add_file(
        path.to_string_lossy(),
        &std::fs::read_to_string(path).unwrap(),
    );
    ws.resolve_all();
    ws
}

/// A name the way the notation writes one: bare where it is a basic
/// name, in single quotes where it is not.
fn spelled(name: &str) -> String {
    let mut letters = name.chars();
    let basic = letters
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && letters.all(|ch| ch.is_alphanumeric() || ch == '_');
    match basic {
        true => name.to_string(),
        false => format!("'{}'", name.replace('\\', "\\\\").replace('\'', "\\'")),
    }
}

/// The `Identification` a name compartment begins with: `<short> name`,
/// either half alone where that is all there is, and nothing for an
/// element that answers to no name.
/// The name a box is labelled with: the effective name, or for a usage
/// named after nothing, what it refers to -- `assert mc { ... }` is drawn
/// as the `mc` it asserts, though the specification names it nothing.
fn shown_name(model: &Model, id: ElementId) -> Option<&str> {
    model.effective_name(id).or_else(|| {
        let referenced = model.owned(id).iter().find_map(|&rel| {
            (model.kind(rel) == sysml_model::ElementKind::ReferenceSubsetting
                && !model.flag(rel, "isImplied"))
            .then(|| model.referenced_feature(rel))
            .flatten()
        })?;
        model.effective_name(referenced)
    })
}

fn identification(model: &Model, id: ElementId) -> String {
    let short = model
        .maybe(id, "declaredShortName")
        .and_then(Value::as_str)
        .map(|short| format!("<{}>", spelled(short)));
    let name = shown_name(model, id).map(spelled);
    match (short, name) {
        (Some(short), Some(name)) if model.name(id).is_some() => format!("{short} {name}"),
        (Some(short), _) => short,
        (None, Some(name)) => name,
        (None, None) => String::new(),
    }
}

/// Properties every drawing must have, whatever it is a drawing of.
fn check_shape(diagram: &Diagram, model: &Model, where_: &str) {
    let mut drawn = HashSet::new();
    for node in &diagram.nodes {
        assert!(
            drawn.insert(node.id),
            "{where_}: {:?} is drawn twice",
            node.id
        );
        match node.shape {
            // a box says what it stands for, and says the same thing
            // the model does: the name first, then the type it was
            // declared with and how many of it there are, if either
            Shape::Box => {
                let name = identification(model, node.id);
                // `if c { ... }` is a node whether or not it was given a
                // name, and the keyword above it says what it is; every
                // other box has to name what it stands for
                // -- and so is a step of a flow written without one, `then
                // assign ...`, `then send ...`, `then action { ... }` --
                // but nothing that has a name may be drawn without it
                let may_be_nameless = shown_name(model, node.id).is_none();
                assert!(
                    !node.name.is_empty() || may_be_nameless,
                    "{where_}: a box with no name"
                );
                // -- and then `«parallel»` for a parallel state, the
                // `ordered`/`nonunique` that follow a multiplicity, what
                // it says it references, or what else it answers to
                // -- after the `^` of what the view holds because a
                // supertype or a definition declares it, and before the
                // value a feature drawn as a node keeps
                let written = node.name.strip_prefix('^').unwrap_or(&node.name);
                // an `entry`, `do` or `exit` action written in place has
                // no name, and its node says what was declared instead:
                // `assign t := 1`
                let in_place = may_be_nameless
                    && matches!(
                        model.member_role(node.id),
                        Some(Role::Entry | Role::Do | Role::Exit)
                    );
                let said = in_place
                    || written.strip_prefix(&name).is_some_and(|rest| {
                        rest.is_empty()
                        || rest.starts_with(" :")
                        // a nameless step is all type: `then action : A;`
                        || (name.is_empty() && rest.starts_with(": "))
                        || rest.starts_with('[')
                        || [
                            " \u{ab}parallel\u{bb}",
                            " ordered",
                            " nonunique",
                            " references ",
                            " \u{ab}alias\u{bb} ",
                            " = ",
                            " := ",
                            " default ",
                        ]
                        .iter()
                        .any(|after| rest.starts_with(after))
                    });
                assert!(
                    said,
                    "{where_}: box `{}` does not name {:?}",
                    node.name, node.id
                );
            }
            // only the start marker is allowed to carry no label, and only
            // a succession can put one there -- or the `start` every action
            // inherits, which is what one leaves from
            Shape::Initial => {
                assert!(node.name.is_empty(), "{where_}: a marker with a name");
                assert!(
                    model.kind(node.id) == ElementKind::SuccessionAsUsage
                        || model.name(node.id) == Some("start"),
                    "{where_}: a start marker that is neither a succession nor `start`"
                );
            }
            // and the end marker is the `done` every action inherits
            Shape::Final => {
                assert!(node.name.is_empty(), "{where_}: a marker with a name");
                assert_eq!(model.name(node.id), Some("done"), "{where_}");
            }
            // the dot three or more ends meet at, named -- when it is
            // named at all -- by the connection itself; a dependency's
            // goes on to name the ends that are off the canvas, `from ...`
            // and `to ...`, which is all that is said of them
            Shape::ConnectionDot => {
                let name = model.effective_name(node.id).unwrap_or_default();
                let rest = node.name.strip_prefix(name).map(str::trim_start);
                assert!(
                    rest.is_some_and(|rest| rest.is_empty()
                        || (model.kind(node.id) == ElementKind::Dependency
                            && (rest.starts_with("from ") || rest.starts_with("to ")))),
                    "{where_}: a connection dot `{}` that is not named by its connection",
                    node.name
                );
            }
            // a package nothing drawn is in, under the name its tab says
            Shape::Package => {
                assert!(model.kind(node.id).is_a(ElementKind::Package), "{where_}");
                assert_eq!(model.name(node.id), Some(&*node.name), "{where_}");
            }
            // a note carries what a comment, a `doc` or a `rep` says or
            // what a metadata usage was declared as, and nothing else has
            // one
            Shape::Note => {
                assert!(
                    matches!(
                        model.kind(node.id),
                        ElementKind::Comment
                            | ElementKind::Documentation
                            | ElementKind::TextualRepresentation
                            | ElementKind::MetadataUsage
                    ),
                    "{where_}: a {:?} drawn as a note",
                    model.kind(node.id)
                );
                assert!(!node.name.is_empty(), "{where_}: a note saying nothing");
            }
            // a control node is drawn as its glyph rather than a box, and
            // only a control node is: the shape has to say what the model
            // says the element is
            Shape::Bar | Shape::Diamond | Shape::Cross => {
                let kind = model.kind(node.id);
                let expected = match node.shape {
                    Shape::Bar => [ElementKind::ForkNode, ElementKind::JoinNode],
                    Shape::Diamond => [ElementKind::MergeNode, ElementKind::DecisionNode],
                    _ => [
                        ElementKind::TerminateActionUsage,
                        ElementKind::TerminateActionUsage,
                    ],
                };
                assert!(
                    expected.contains(&kind),
                    "{where_}: {:?} drawn as {:?}",
                    kind,
                    node.shape
                );
            }
        }
    }
    for edge in &diagram.edges {
        assert!(
            edge.from < diagram.nodes.len() && edge.to < diagram.nodes.len(),
            "{where_}: an edge leaves the diagram"
        );
        // A membership may land back on the box it left -- `part
        // subparts : Assembly;` inside `Assembly`, and `portion
        // focusedState : Camera` inside `Camera`, where a portion of a
        // thing really is typed by the thing -- and so may a transition:
        // `state Wait; accept rs then Wait;` handles the event and stays.
        // Nothing else may: a specialization of itself or a connection to
        // itself is a model saying nothing -- unless it runs from a part
        // drawn inside the box to the box's own border, as `bind o = x.p;`
        // does.
        for (end, inside) in [(edge.from, &edge.inside.0), (edge.to, &edge.inside.1)] {
            assert!(
                inside
                    .as_ref()
                    .is_none_or(|it| it.child < diagram.nodes[end].children.len()),
                "{where_}: an edge ends in a part that is not drawn"
            );
        }
        if edge.from == edge.to && edge.inside == (None, None) {
            assert!(
                matches!(
                    edge.relation,
                    Relation::Composition
                        | Relation::Reference
                        | Relation::Portion
                        | Relation::Transition
                ),
                "{where_}: a {:?} onto itself",
                edge.relation
            );
        }
    }
}

/// The specializations the model holds between two drawn definitions --
/// worked out from the model rather than from the drawing code.
fn expected_specializations(model: &Model, drawn: &[ElementId]) -> Vec<(ElementId, ElementId)> {
    let mut out = Vec::new();
    for &subtype in drawn {
        for &relationship in model.owned(subtype) {
            if model.kind(relationship) != ElementKind::Subclassification {
                continue;
            }
            let Some(Value::Ref(supertype)) = model.maybe(relationship, "superclassifier") else {
                continue;
            };
            // `part def F :> A, A;` says one thing twice, and is one arrow
            if drawn.contains(supertype) && !out.contains(&(subtype, *supertype)) {
                out.push((subtype, *supertype));
            }
        }
    }
    out
}

#[test]
fn definition_diagrams_are_faithful_to_their_models() {
    let Some(root) = sysml_examples() else { return };
    let mut files = sysml_semantics::model_files(&root);
    if let Some(kerml) = kerml_examples() {
        files.extend(sysml_semantics::model_files(&kerml));
    }
    files.sort();
    assert!(files.len() > 100, "the corpus looks truncated");

    for path in &files {
        let ws = loaded(path);
        let model = ws.model();
        let diagram = definition_diagram(model, &[ws.root()]);
        let where_ = path.file_name().unwrap().to_string_lossy().to_string();
        check_shape(&diagram, model, &where_);

        // every box is a named classifier of this file or a usage drawn
        // beside them, and nothing else is -- a note stands for the
        // comment or metadata it holds, a dot for the n-ary dependency or
        // connection its links meet at, and a folder for an empty package
        // something is said of
        let boxes: Vec<ElementId> = diagram
            .nodes
            .iter()
            .filter(|node| {
                !matches!(
                    node.shape,
                    Shape::Note | Shape::ConnectionDot | Shape::Package
                )
            })
            .map(|node| node.id)
            .collect();
        let (drawn, usages): (Vec<ElementId>, Vec<ElementId>) = boxes
            .iter()
            .partition(|&&id| model.kind(id).is_a(ElementKind::Classifier));
        // the definitions come first, so an edge's index into the boxes
        // is its index into them
        assert_eq!(
            boxes[..drawn.len()],
            drawn[..],
            "{where_}: a usage is drawn before a definition"
        );
        // A usage with a box is one a package holds, or one a type owns
        // where that type has a box itself: `composite-feature-membership`
        // runs from a type node to a usage node, and a usage whose owner
        // is not drawn has nothing to be joined to.
        for &id in &usages {
            assert!(
                model.kind(id).is_a(ElementKind::Usage) || model.kind(id).is_a(ElementKind::Step),
                "{where_}: {id:?} is neither a classifier nor a usage"
            );
            let owner = model.owner(id).expect("a usage is owned");
            assert!(
                !model.kind(owner).is_a(ElementKind::Type) || boxes.contains(&owner),
                "{where_}: {id:?} is drawn and the type that owns it is not"
            );
        }
        // and no diamond or portion marker ends on a definition: each
        // ends on the feature, which is joined to what defines it
        for edge in &diagram.edges {
            if matches!(
                edge.relation,
                Relation::Composition | Relation::Reference | Relation::Portion
            ) {
                let reached = diagram.nodes[edge.to].id;
                assert!(
                    !model.kind(reached).is_a(ElementKind::Classifier),
                    "{where_}: a {:?} ends on the definition {reached:?}",
                    edge.relation
                );
            }
        }
        // and every part a package holds by name is one of them
        for id in model.descendants(ws.root()) {
            let kind = model.kind(id);
            let held_by_a_package = model
                .owner(id)
                .is_some_and(|owner| !model.kind(owner).is_a(ElementKind::Type));
            if kind == ElementKind::PartUsage && held_by_a_package && model.name(id).is_some() {
                assert!(usages.contains(&id), "{where_}: part {id:?} has no box");
            }
        }
        let definitions: Vec<ElementId> = model
            .descendants(ws.root())
            .into_iter()
            // named, or short-named only (`part def <S>;` is a definition
            // like any other); and not the conjugate `~PD` every port
            // definition implies, which nobody declared
            .filter(|&id| {
                model.kind(id).is_a(ElementKind::Classifier)
                    && model.kind(id) != ElementKind::ConjugatedPortDefinition
                    && (model.name(id).is_some() || model.effective_short_name(id).is_some())
            })
            .collect();
        assert_eq!(
            drawn, definitions,
            "{where_}: the boxes are not the model's"
        );

        // and the specializations drawn are exactly the ones it holds
        let expected = expected_specializations(model, &drawn);
        let actual: Vec<(ElementId, ElementId)> = diagram
            .edges
            .iter()
            .filter(|edge| edge.relation == Relation::Specialization)
            .map(|edge| (drawn[edge.from], drawn[edge.to]))
            .collect();
        assert_eq!(actual, expected, "{where_}: specializations do not match");
    }
}

/// Whether `sub` reaches `sup` through what the model reified, so that
/// an inherited member can be told from a stray one: the
/// specializations, and the type a usage was declared with, since
/// `part v : Vehicle` is assembled from whatever a `Vehicle` is.
fn specializes(model: &Model, sub: ElementId, sup: ElementId) -> bool {
    let mut queue = vec![sub];
    let mut visited = std::collections::HashSet::new();
    while let Some(current) = queue.pop() {
        if !visited.insert(current) {
            continue;
        }
        if current == sup {
            return true;
        }
        // every type: `in ref y : A, B;` is assembled from both
        queue.extend(model.types_of(current));
        for &rel in model.owned(current) {
            if model.kind(rel) != sysml_model::ElementKind::Subclassification {
                continue;
            }
            if let Some(sysml_model::Value::Ref(target)) = model.maybe(rel, "superclassifier") {
                queue.push(*target);
            }
        }
    }
    false
}

#[test]
fn interconnection_diagrams_only_draw_what_is_in_scope() {
    let Some(root) = sysml_examples() else { return };
    let files = sysml_semantics::model_files(&root);

    let mut drawn_any = 0usize;
    for path in &files {
        let ws = loaded(path);
        let model = ws.model();
        let owners: Vec<ElementId> = ws
            .named_elements()
            .map(|(id, _)| id)
            .filter(|&id| !model.owned(id).is_empty())
            .collect();
        for owner in owners {
            let diagram = interconnection_diagram(model, owner);
            if diagram.nodes.is_empty() {
                continue;
            }
            drawn_any += 1;
            let where_ = format!(
                "{}::{}",
                path.file_name().unwrap().to_string_lossy(),
                model.name(owner).unwrap_or_default()
            );
            check_shape(&diagram, model, &where_);

            // an internal view shows what the element is assembled
            // from: what it holds, and what it inherits from what it
            // specializes -- and nothing from anywhere else. The
            // element itself stands for the boundary the rest is drawn
            // inside, where it is assembled from nothing and all there
            // is to show is what sits on that boundary.
            let drawn: HashSet<ElementId> = diagram.nodes.iter().map(|node| node.id).collect();
            for node in &diagram.nodes {
                let holder = model.owner(node.id).expect("a drawn member has an owner");
                // a note is written in the element or in one of the
                // members it is drawn beside
                let beside = node.shape == Shape::Note && drawn.contains(&holder);
                assert!(
                    node.id == owner
                        || holder == owner
                        || beside
                        || specializes(model, owner, holder),
                    "{where_}: `{}` is neither its own nor inherited",
                    node.name
                );
            }
        }
    }
    assert!(drawn_any > 50, "hardly anything was drawn: {drawn_any}");
}
