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
        ws.add_file(format!("{at}.kerml"), *text);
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
