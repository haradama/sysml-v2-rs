//! Spellings at the edge of the grammar: what is declined says so, and
//! what is unusual and allowed is read.

use sysml_syntax::{parse, parse_dialect, Dialect};

fn errors(text: &str) -> Vec<String> {
    let parse = parse(text);
    assert_eq!(parse.syntax().text().to_string(), text);
    let said = parse.errors().iter();
    said.map(|it| it.message.clone()).collect()
}

#[track_caller]
fn reserved(text: &str, word: &str) {
    let said = errors(text);
    let wanted = format!("`{word}` is reserved; write `'{word}'` to use it as a name");
    assert!(said.contains(&wanted), "{text}: {said:?}");
}

/// A keyword where a name belongs is said to be one, whatever keyword
/// leads the declaration.
#[test]
fn a_reserved_word_is_no_name_after_any_keyword() {
    reserved("action def A { in accept : T; }", "accept");
    reserved("action def A { return accept : T; }", "accept");
    reserved("part def P { ref accept : T; }", "accept");
    reserved("connection def C { end accept : T; }", "accept");
    reserved("part def P { abstract send : T; }", "send");
    reserved("part def P { abstract first : T; }", "first");
    // and `abstract accept : T;` is an accept action
    assert_eq!(errors("action def P { abstract accept : T; }"), [""; 0]);
}

/// A statement behind a prefix is the statement it is.
#[test]
fn a_statement_keeps_its_keyword_behind_a_prefix() {
    for text in [
        "action a { ref for i in (1, 2) { } }",
        "action a { accept <s> x : T; }",
        "variation action def A { variant first a then b; }",
        "requirement r { require #g c(x); }",
    ] {
        assert_eq!(errors(text), [""; 0], "{text}");
    }
}

/// Parentheses hide what is inside them from what a statement is asked
/// to hold.
#[test]
fn what_is_in_parentheses_is_not_the_statements_own() {
    let wants = "expected `=` in this statement: it relates one side to another";
    assert!(errors("part p { bind (a = b); }").contains(&wants.to_string()));
    let chain = "expected a qualified name: what an alias stands for is no feature chain";
    assert!(!errors("alias A for B (c.d);").contains(&chain.to_string()));
    assert!(errors("alias A for B.c;").contains(&chain.to_string()));
}

/// What follows `multiplicity` declares one only where it is whole.
#[test]
fn a_multiplicity_cut_short_is_an_error() {
    for text in [
        "class A { multiplicity [1",
        "class A { multiplicity :> $ b; }",
        "class A { multiplicity :> ; }",
        "class A { multiplicity :> b::; }",
    ] {
        let parse = parse_dialect(text, Dialect::KerML);
        assert!(!parse.errors().is_empty(), "{text}");
        assert_eq!(parse.syntax().text().to_string(), text);
    }
    let whole = "class A { multiplicity :> $::B::c; }";
    let parse = parse_dialect(whole, Dialect::KerML);
    assert!(parse.errors().is_empty(), "{:?}", parse.errors());
}

/// A backslash the file ends at escapes nothing, and is no panic.
#[test]
fn a_file_that_ends_in_a_backslash_is_read() {
    assert!(!errors("attribute a = 'x\\").is_empty());
    assert!(!errors("attribute a = \"x\\").is_empty());
}
