//! How operators group, where the grammar says more than their
//! precedence.

/// `2 ** 3 ** 2` is `2 ** (3 ** 2)`: the grammar's note on the
/// exponentiation operators makes them the ones that associate to the
/// right, where every other binary operator associates to the left.
#[test]
fn exponentiation_associates_to_the_right() {
    use sysml_syntax::SyntaxKind;
    let nested_on = |text: &str| -> Vec<bool> {
        let parsed = sysml_syntax::parse(text);
        assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
        let outer = parsed
            .syntax()
            .descendants()
            .find(|node| node.kind() == SyntaxKind::BINARY_EXPR)
            .expect("a binary expression");
        // whether the left and the right operand are themselves binary
        outer
            .children()
            .map(|operand| operand.kind() == SyntaxKind::BINARY_EXPR)
            .collect()
    };
    assert_eq!(nested_on("attribute x = 2 ** 3 ** 2;"), [false, true]);
    assert_eq!(nested_on("attribute x = 2 ^ 3 ^ 2;"), [false, true]);
    assert_eq!(nested_on("attribute x = 2 - 3 - 2;"), [true, false]);
}
