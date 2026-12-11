//! Which namespace a name is read in, where two would answer.
//!
//! Every one of these once resolved, to the wrong element: the corpus
//! never writes two candidates for one name, so nothing there tells a
//! resolver that looks in the wrong place from one that does not.

use sysml_semantics::Workspace;

/// `files` loaded in order, every name looked up.
fn resolved(files: &[&str]) -> Workspace {
    let mut ws = Workspace::default();
    for (at, text) in files.iter().enumerate() {
        ws.add_file(format!("{at}.kerml"), text);
    }
    ws.resolve_all();
    ws
}

/// What the name last written before `marker` in the last file reached,
/// as the path of names down to it.
fn reached(files: &[&str], written: &str) -> String {
    let ws = resolved(files);
    let file = files.len() - 1;
    let at = files[file].rfind(written).expect("the text writes it");
    let reference = ws
        .references()
        .iter()
        .find(|it| it.file == file && usize::from(it.range.start()) == at)
        .unwrap_or_else(|| panic!("`{written}` reached nothing: {:?}", ws.unresolved()));
    let model = ws.model();
    let mut path: Vec<&str> = std::iter::successors(Some(reference.target), |&it| model.owner(it))
        .filter_map(|it| model.name(it))
        .collect();
    path.reverse();
    path.join("::")
}

/// The names nothing answers to, as written.
fn missing(files: &[&str]) -> Vec<String> {
    let ws = resolved(files);
    ws.unresolved().iter().map(|it| it.name.clone()).collect()
}

/// KerML 8.2.3.5.2: what an end is typed by is read in what declares the
/// end, and not in what the end beside it is typed by.
#[test]
fn an_end_is_not_typed_by_what_the_other_end_has() {
    let text = "package P {
    class A { class B; }
    class B;
    assoc C { end feature a : A; end feature b : B ; }
}";
    assert_eq!(reached(&[text], "B ;"), "P::B");
}

/// "If the Specialization is a ReferenceSubsetting, and its
/// referencingFeature is an end Feature whose owningType is a Connector,
/// then the local Namespace is the owningNamespace of the Connector."
#[test]
fn an_end_refers_to_what_is_declared_where_its_connector_is() {
    let text = "package P {
    class U { feature x; }
    class Q {
        feature x : U;
        feature y;
        connector c { end feature e1 : U references x ; end feature e2 references y; }
    }
}";
    assert_eq!(reached(&[text], "x ;"), "P::Q::x");
}

/// KerML 8.2.3.5.1: a redefinition is read in what the type owning it
/// specializes, so a feature cannot redefine one declared beside it.
#[test]
fn a_redefinition_is_read_in_the_general_type() {
    let text = "package P {
    class Base { feature x; }
    class E :> Base { feature x; feature y :>> x ; }
}";
    assert_eq!(reached(&[text], "x ;"), "P::Base::x");
    let text = "package P {
    class Base { feature x; }
    class E :> Base { feature z :>> x; feature y :>> z; }
}";
    assert_eq!(missing(&[text]), ["z"]);
}

/// "The global Namespace for a root Namespace includes all the visible
/// Memberships of all other root Namespaces": what a file imports
/// privately at its top, or keeps to itself there, is nobody else's.
#[test]
fn a_file_keeps_its_own_private_imports() {
    let lib = "package L { class X; }";
    let importing = "private import L::*; private package Hid { class H; } class Shown;";
    let other = "package B { feature a : X; feature b : Hid::H; feature c : Shown; }";
    assert_eq!(missing(&[lib, importing, other]), ["X", "Hid::H"]);
    let public = "public import L::*;";
    assert_eq!(missing(&[lib, public, other]), ["Hid::H", "Shown"]);
}

/// Whichever file was loaded first, a name means what its own file
/// imports.
#[test]
fn a_file_reads_its_own_imports_first() {
    let libs = "package L1 { class X; } package L2 { class X; }";
    let one = "private import L1::*; package PA { feature a : X; }";
    let two = "private import L2::*; package PB { feature a : X; }";
    assert_eq!(reached(&[libs, one, two], "X;"), "L2::X");
    assert_eq!(reached(&[libs, two, one], "X;"), "L1::X");
}

/// KerML 8.4.4.14: what is imported is what every condition is true of,
/// the value an annotation gives a feature among them.
#[test]
fn a_filter_reads_what_the_annotation_says() {
    let model = |filter: &str| {
        format!(
            "package T {{
    metadata def S {{ attribute m; attribute n = 2; }}
    package L {{
        part def X {{ @S {{ m = false; }} }}
        part def Y {{ @S {{ m = true; n = 3; }} }}
        part def W;
    }}
    package U {{ private import L::*[{filter}]; part x : X; part y : Y; part w : W; }}
}}"
        )
    };
    for (filter, misses) in [
        ("@S", &["W"][..]),
        ("@S and S::m", &["X", "W"]),
        ("S::m", &["X", "W"]),
        ("(as S).m", &["X", "W"]),
        ("not S::m", &["Y"]),
        ("S::n == 2", &["Y", "W"]),
        ("S::n != 3", &["Y"]),
        ("S::n > 2", &["X", "W"]),
        ("(S::n <= 2)", &["Y", "W"]),
    ] {
        let mut ws = Workspace::default();
        ws.add_file("m.sysml", model(filter).as_str());
        ws.resolve_all();
        let names: Vec<&str> = ws.unresolved().iter().map(|it| it.name.as_str()).collect();
        assert_eq!(names, misses, "{filter}");
    }
}

/// "if the resulting Element does not have the proper type for its
/// context, then the qualified name has no resolution" -- and what an
/// expression refers to is a feature.
#[test]
fn a_definition_is_no_value() {
    for (text, reported) in [
        ("package P { part def D; attribute a = D; }", 1),
        ("package P { part def D; attribute a = 1 + D; }", 1),
        ("package P { part def D; part d : D; attribute a = d; }", 0),
        (
            "package P { part def D; part d : D; attribute a = d istype D; }",
            0,
        ),
        ("package P { part def D; attribute a = D.metadata; }", 0),
        (
            "package P { enum def E { enum x; } attribute a : E = E::x; }",
            0,
        ),
    ] {
        let mut ws = Workspace::default();
        ws.add_file("m.sysml", text);
        ws.resolve_all();
        let wrong = ws
            .unresolved()
            .iter()
            .filter(|it| it.wrong_kind.is_some())
            .count();
        assert_eq!(wrong, reported, "{text}: {:?}", ws.unresolved());
    }
}

/// `referencedFeature=[Feature|QualifiedName]`, and the same of every
/// other place that refers to a feature: a definition there is no more
/// what the name means than it is in `part x :> D;`.
#[test]
fn what_is_referred_to_as_a_feature_is_one() {
    for written in [
        "part car { perform D; }",
        "part car { exhibit D; }",
        "part car { event D; }",
        "part car { assert D; }",
        "part car { satisfy D; }",
        "part car { satisfy requirement r : R by D; }",
        "part car { connect D to p; }",
        "part car { connect p to Pkg; }",
        "part car { allocate p to D; }",
        "part car { bind p = D; }",
        "part car { flow from p.q to D; }",
        "part car { message from D to p; }",
        "requirement r { require D; }",
        "requirement r { assume D; }",
        "requirement r { frame D; }",
        "view v { render D; }",
        "use case u { include D; }",
        "verification v { objective { verify D; } }",
        "variation part v { variant D; }",
        "action a { action b; first D then b; }",
        "action a { first D; }",
        "action a { action b; if D then b; }",
        "action a { send p to D; }",
        "action a { send D to p; }",
        "action a { accept x : D via D; }",
        "action a { for i in D { } }",
        "action a { assign D := 1; }",
        "action a { while not D { } }",
        "state s { state t; transition first D then t; }",
        "state s { state t; transition first t then D; }",
        "state s { entry D; }",
        "calc c { D }",
        "part x[D];",
        "attribute x = -D;",
        "attribute x = if D ? 1 else 2;",
        "attribute x = (p, D);",
        "attribute x = D.?{ in y; true };",
        "part x : Pkg;",
        "#Pkg part x;",
        "@Pkg;",
        "action a { accept x : Pkg; }",
    ] {
        let text = format!(
            "package P {{ package Pkg; part def D; requirement def R; part p {{ out item q; }} {written} }}"
        );
        assert_eq!(wrong_kinds("m.sysml", &text), 1, "{written}");
    }
    // a type asked about, cast to or read the metadata of is no feature,
    // and `self` is what it is written in
    for written in [
        "attribute x = p istype D;",
        "attribute x = (p as D);",
        "attribute x = D.metadata;",
        "attribute x = (p, p).{ in y; y };",
        "attribute x = -self;",
        "action a { send p to self; }",
        "satisfy requirement r : R by p;",
    ] {
        let text = format!(
            "package P {{ part def D; requirement def R; part p; part o {{ {written} }} }}"
        );
        assert_eq!(wrong_kinds("m.sysml", &text), 0, "{written}");
    }
}

/// And the same of what KerML relates: a feature where the abstract
/// syntax has one, a classifier or a type where it has that.
#[test]
fn what_a_relationship_relates_is_what_it_is_declared_to() {
    for written in [
        "connector c from K to f;",
        "succession s first K then f;",
        "binding b of f = K;",
        "flow w from K to f;",
        "subset f :> K;",
        "subset K :> f;",
        "redefinition f :>> K;",
        "inverse f of K;",
        "feature x inverse of K;",
        "typing f : Pkg;",
        "typing K : K;",
        "feature x ~ Pkg;",
        "conjugate K ~ Pkg;",
        "disjoint K from Pkg;",
        "class x disjoint from Pkg;",
        "feature x featured by Pkg;",
        "featuring x of f by Pkg;",
        "subtype K :> Pkg;",
        "subclassifier K :> f;",
        "class x unions Pkg;",
        "class x intersects Pkg;",
        "class x differences Pkg;",
        "feature x chains f.K;",
        "type x specializes Pkg;",
    ] {
        let text =
            format!("package P {{ package Pkg; class K; feature f {{ class K; }} {written} }}");
        assert_eq!(wrong_kinds("m.kerml", &text), 1, "{written}");
    }
    for written in [
        "subtype K :> f;",
        "type x specializes f;",
        "typing f : K;",
        "disjoint K from f;",
        "class x unions K, f;",
    ] {
        let text = format!("package P {{ class K; feature f; {written} }}");
        assert_eq!(wrong_kinds("m.kerml", &text), 0, "{written}");
    }
}

/// The names in `text` that reach something, and the wrong kind of it.
fn wrong_kinds(file: &str, text: &str) -> usize {
    let mut ws = Workspace::default();
    ws.add_file(file, text);
    ws.resolve_all();
    let missing = ws.unresolved();
    assert!(
        missing.iter().all(|it| it.wrong_kind.is_some()),
        "{text}: {missing:?}"
    );
    missing.len()
}

/// `ConnectorEnd` owns a reference subsetting of the chain it is written
/// as, so what the connector relates is that chain.
#[test]
fn a_connector_relates_the_path_its_end_is_written_as() {
    use sysml_model::ElementKind;
    let mut ws = Workspace::default();
    ws.add_file(
        "m.sysml",
        "package P { part def X { port r; } part p : X; part q : X; connection c connect p.r to q.r; }",
    );
    ws.resolve_all();
    let model = ws.model();
    let connection = model
        .ids()
        .find(|&id| model.kind(id) == ElementKind::ConnectionUsage)
        .unwrap();
    let chains: Vec<Vec<&str>> = model
        .owned(connection)
        .iter()
        .filter(|&&end| model.flag(end, "isEnd"))
        .map(|&end| {
            sysml_model::end_reaches(model, end)
                .into_iter()
                .filter_map(|step| model.name(step))
                .collect()
        })
        .collect();
    assert_eq!(chains, [["p", "r"], ["q", "r"]]);
}

/// Of two inherited features of one name, the one that redefines the
/// other -- whichever was declared first, and however far that had got
/// when the name was asked for.
#[test]
fn the_redefining_feature_is_inherited_whichever_way_the_file_is_written() {
    let types = [
        "class A specializes R;",
        "class B specializes R { feature redefines x; }",
        "class R { feature x; }",
        "class D specializes A, B { feature y subsets x ; }",
    ];
    for turn in 0..types.len() {
        let mut order = types;
        order.rotate_left(turn);
        let text = format!("package P {{ {} }}", order.join(" "));
        assert_eq!(reached(&[&text], "x ;"), "P::B", "{text}");
    }
}

/// `Type::removeRedefinedFeatures`: a type does not inherit what it
/// redefines, so under the name that had there is nothing.
#[test]
fn a_type_does_not_inherit_what_it_redefines() {
    let text = "package P {
    class Base { feature x; }
    class D specializes Base { feature x2 redefines x; }
    class E specializes D { feature z subsets x2 ; }
    feature e : D;
    feature f subsets e.x;
    feature g subsets e.x2;
}";
    assert_eq!(missing(&[text]), ["e.x"]);
}

/// "If the Feature has no declaredName or declaredShortName, then its
/// effective names are those of its namingFeature" -- both of them, and
/// whichever of them the redefinition was written with.
#[test]
fn an_unnamed_redefinition_answers_to_each_name_of_what_it_redefines() {
    for written in ["x", "s", "al"] {
        let text = format!(
            "package P {{
    class B {{ feature <s> x; alias al for x; }}
    class D specializes B {{ feature redefines {written} {{ feature inner; }} }}
    feature d : D;
    feature e subsets d.x.inner;
    feature f subsets d.s.inner;
}}"
        );
        assert_eq!(missing(&[&text]), [""; 0], "redefines {written}");
    }
}

/// What an end holds is a feature of the end and not of the connector.
#[test]
fn what_an_end_holds_is_no_member_of_its_association() {
    let text = "package P {
    class I;
    assoc A { end feature e { feature inner : I; } end feature g; }
    feature w subsets A::inner;
    feature v subsets A::e::inner;
}";
    assert_eq!(missing(&[text]), ["A::inner"]);
}

/// `checkFeatureEndRedefinition`: an end stands for the end at its
/// position above, and has what that has.
#[test]
fn an_end_has_what_the_end_it_redefines_has() {
    let text = "package P {
    assoc A { end feature e { feature inner; } end feature g; }
    assoc B specializes A { end feature f { feature redefines inner ; } end feature h; }
}";
    assert_eq!(reached(&[text], "inner ;"), "P::A::e::inner");
}

/// Each import filters by what it says, whatever the one before it
/// turned away.
#[test]
fn two_filtered_imports_of_one_namespace_each_bring_in_their_own() {
    let text = "package P {
    package Lib {
        metaclass MA; metaclass MB;
        class X { @MA; }
        class Y { @MB; }
        class Z;
    }
    package V {
        private import Lib::*[@Lib::MA];
        private import Lib::*[@Lib::MB];
        feature x : X;
        feature y : Y;
        feature z : Z;
    }
    package W {
        private import Lib::*[@Lib::MA];
        private import Lib::*;
        feature z : Y;
    }
}";
    assert_eq!(missing(&[text]), ["Z"]);
}

/// `Namespace::visibleMemberships` of a recursive import takes the
/// visible memberships of each namespace below, the ones it imports
/// publicly among them.
#[test]
fn a_recursive_import_reaches_what_a_nested_package_re_exports() {
    let text = "package P {
    package O { class X; class H; }
    package Lib {
        package Sub { public import O::X; }
        package Hid { private import O::H; }
    }
    package U { private import Lib::**; feature x : X; feature h : H; }
}";
    assert_eq!(missing(&[text]), ["H"]);
}

/// A membership import imports the membership, which an alias's two
/// names both are.
#[test]
fn an_alias_is_imported_under_both_its_names() {
    let text = "package P {
    package Lib { class X; alias <s> N for X; }
    package U { private import Lib::N; feature a : N; feature b : s; feature c : X; }
}";
    assert_eq!(missing(&[text]), ["X"]);
}

/// `event q;` and `perform q;` written twice name one `q` twice, and
/// neither is the other's.
#[test]
fn two_usages_of_one_reference_do_not_refer_to_each_other() {
    for (kind, word) in [("occurrence", "event"), ("action", "perform")] {
        let text = format!("package P {{ {kind} q; part def R {{ {word} q; {word} q; }} }}");
        let mut ws = Workspace::default();
        ws.add_file("m.sysml", &text);
        ws.resolve_all();
        let model = ws.model();
        for reference in ws.references() {
            let owner = model.owner(reference.target).and_then(|it| model.name(it));
            assert_eq!(owner, Some("P"), "{word}");
        }
        assert_eq!(ws.references().len(), 2, "{word}");
    }
}

/// The value of a feature is read beside the feature -- as the
/// reference implementation reads it -- and what the document says it
/// refers to is what was read.
#[test]
fn a_value_is_not_read_in_what_its_feature_is_typed_by() {
    let text = "package P {
    attribute def A { attribute v; attribute w; }
    attribute v;
    attribute a : A = v + w;
}";
    let mut ws = Workspace::default();
    ws.add_file("m.sysml", text);
    ws.resolve_all();
    let missing: Vec<&str> = ws.unresolved().iter().map(|it| it.name.as_str()).collect();
    assert_eq!(missing, ["w"]);
    let model = ws.model();
    let referents: Vec<String> = model
        .ids()
        .filter(|&it| model.kind(it) == sysml_model::ElementKind::FeatureReferenceExpression)
        .filter_map(|it| model.maybe(it, "referent")?.as_id())
        .filter_map(|it| model.owner(it).and_then(|it| model.name(it)))
        .map(String::from)
        .collect();
    assert_eq!(referents, ["P"]);
}

/// `InstantiatedTypeReference = [QualifiedName]`: what an arrow invokes
/// may be named by a path, and is what the path ends in.
#[test]
fn what_an_arrow_invokes_is_named_by_a_path() {
    let text = "package P {
    feature s;
    package N { function 'a G' { in x; return z; } }
    feature f = s->N::'a G'();
    feature g = s->N::Missing();
}";
    let mut ws = Workspace::default();
    ws.add_file("m.kerml", text);
    ws.resolve_all();
    let missing: Vec<&str> = ws.unresolved().iter().map(|it| it.name.as_str()).collect();
    assert_eq!(missing, ["N::Missing"]);
    let model = ws.model();
    let invoked: Vec<&str> = model
        .ids()
        .filter(|&it| model.kind(it) == sysml_model::ElementKind::InvocationExpression)
        .flat_map(|it| model.owned(it).to_vec())
        .filter(|&it| model.kind(it) == sysml_model::ElementKind::Membership)
        .filter_map(|it| model.maybe(it, "memberElement")?.as_id())
        .filter_map(|it| model.name(it))
        .collect();
    assert_eq!(invoked, ["a G"]);
}
