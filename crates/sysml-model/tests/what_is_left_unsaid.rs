//! Statements that leave out a part of what they might say.

use sysml_model::{build_model, ElementKind, Value};
use sysml_syntax::{parse, parse_dialect, Dialect};

/// `for in xs { }` declares no variable, and none is made up.
#[test]
fn a_loop_that_names_no_variable_declares_none() {
    let (model, _) = build_model(&parse("action def A { for in xs { } }"));
    let mut loops = model
        .ids()
        .filter(|&it| model.kind(it) == ElementKind::ForLoopActionUsage);
    let node = loops.next().expect("the loop is built");
    assert!(model.owned(node).iter().all(|&it| model.name(it).is_none()));
}

/// The text kept beside an expression, and of an import's filter, is in
/// the language the file is in.
#[test]
fn kept_text_is_in_the_files_own_language() {
    let text = "package P { import A::*[@M]; feature f = a + 1; comment c /* said */ \
                rep r language \"ocl\" /* x */ rep s language \"sysml\" /* y */ }";
    for (dialect, language) in [(Dialect::KerML, "kerml"), (Dialect::SysML, "sysml")] {
        let (model, _) = build_model(&parse_dialect(text, dialect));
        let mut said: Vec<&str> = model
            .ids()
            .filter(|&it| model.kind(it) == ElementKind::TextualRepresentation)
            .filter_map(|it| model.maybe(it, "language").and_then(Value::as_str))
            .collect();
        said.sort_unstable();
        said.dedup();
        // (one a model declares is in the language it says it is)
        let mut wanted = vec![language, "ocl", "sysml"];
        wanted.sort_unstable();
        wanted.dedup();
        assert_eq!(said, wanted);
    }
}
