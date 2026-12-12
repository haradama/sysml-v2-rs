//! A reserved word written where a usage declares its name.
//!
//! Both notations reserve their keywords, and a name spelled like one is
//! written in single quotes: `ref action 'join' : A;`. The parser says so
//! where a definition is named ([`crate::parser`], `keyword_as_name`),
//! where the name is the one thing that belongs after `def`. A usage's
//! name is optional, and a keyword in its place may be doing its own job
//! -- `return part : Engine;`, `state parallel { }`, `action accept :
//! Signal;`, `succession first [0..1] a then b;` -- so the parser's tail
//! takes any keyword after the keywords of a declaration as one more of
//! them. Where the word was meant as the name, the usage came out with no
//! name at all, and for some words as another kind of element
//! (`attribute accept : Integer;` as an accept action), and nothing was
//! said. The standard's grammar has no such reading: `UsageDeclaration =
//! Identification FeatureSpecializationPart?`, and a reserved keyword is
//! no `NAME` (KerML 8.2.2.3, 8.2.2.6; SysML 8.2.2.1.2).
//!
//! So the finished tree is read once more: a usage without a name whose
//! keywords run straight into what follows a name -- a typing, a
//! multiplicity, a specialization, a value or the body -- and whose last
//! keyword is reserved and no keyword the language writes after the one
//! before it ([`continues_a_declaration`]), had that word as its name.

use crate::{Diagnostic, SyntaxElement, SyntaxKind, SyntaxKind::*, SyntaxNode, SyntaxToken};

/// The error for every such word under `root`, in the order of the text.
pub(crate) fn as_usage_names(root: &SyntaxNode) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for usage in root.descendants().filter(|node| node.kind() == USAGE) {
        if usage.children().any(|child| child.kind() == NAME) {
            continue;
        }
        let parts: Vec<SyntaxElement> = usage
            .children_with_tokens()
            .filter(|part| !part.kind().is_trivia())
            .collect();
        // The keywords the declaration begins with: the last of them is
        // where a name would stand.
        let keywords: Vec<&SyntaxToken> = parts
            .iter()
            .map_while(|part| part.as_token().filter(|token| token.kind().is_keyword()))
            .collect();
        let [.., before, word] = keywords.as_slice() else {
            continue;
        };
        let Some(next) = parts
            .get(keywords.len())
            .and_then(SyntaxElement::as_node)
            .map(SyntaxNode::kind)
            .filter(|next| {
                matches!(
                    next,
                    TYPING | MULTIPLICITY | SUBSETTING | REDEFINITION | REFERENCES | VALUE | BODY
                )
            })
        else {
            continue;
        };
        // `ordered` and `nonunique` without a name come before the
        // specializations, and a multiplicity before them (`[1] ordered`):
        // one written after them says the word was the name.
        let multiplicity_after = parts
            .iter()
            .skip(keywords.len())
            .any(|part| part.kind() == MULTIPLICITY);
        if (word.kind().is_sysml_keyword() || word.kind().is_kerml_keyword())
            && !continues_a_declaration(before.kind(), word.kind(), next, multiplicity_after)
        {
            let text = word.text();
            found.push(Diagnostic {
                range: word.text_range(),
                message: format!("`{text}` is reserved; write `'{text}'` to use it as a name"),
            });
        }
    }
    found
}

/// Whether a keyword directly after another keyword of a declaration, with
/// `next` after it, is the language's own, and no word standing where the
/// name belongs.
fn continues_a_declaration(
    before: SyntaxKind,
    word: SyntaxKind,
    next: SyntaxKind,
    multiplicity_after: bool,
) -> bool {
    // What says how a feature is ordered, or gives its value, may stand
    // where no name was given: `attribute ordered : T;`, `attribute
    // default = 3;`. `FeatureSpecializationPart = MultiplicityPart
    // FeatureSpecialization+ | ...` puts no multiplicity after the
    // specializations once `ordered` came first (`attribute ordered :
    // T [1];` is a name written wrongly), and `FeatureValue = 'default'
    // ( '=' | ':=' )? OwnedExpression` goes on with a value.
    if matches!(word, ORDERED_KW | NONUNIQUE_KW) {
        return !multiplicity_after;
    }
    // KerML's sufficiency marker before what a feature declares:
    // `FeatureDeclaration = ( isSufficient ?= 'all' )? ...`, so `feature
    // all = a.b;` is a feature without a name.
    if word == ALL_KW
        && matches!(
            before,
            FEATURE_KW
                | STEP_KW
                | EXPR_KW
                | BOOL_KW
                | INV_KW
                | TRUE_KW
                | FALSE_KW
                | CONNECTOR_KW
                | BINDING_KW
                | FLOW_KW
                // `end all :> b inv x;` and `derived all :> b;`: the
                // prefixes and then the declaration, `( EndFeaturePrefix |
                // BasicFeaturePrefix ) FeatureDeclaration`
                | END_KW
                | IN_KW
                | OUT_KW
                | INOUT_KW
                | DERIVED_KW
                | ABSTRACT_KW
                | COMPOSITE_KW
                | PORTION_KW
                | VAR_KW
                | CONST_KW
        )
    {
        return true;
    }
    // `binding of [1] a = b;`: `BindingConnectorDeclaration = ... | (
    // isSufficient ?= 'all' )? ( 'of' ConnectorEndMember '='
    // ConnectorEndMember )?`, an end opening with its multiplicity
    if word == OF_KW && matches!(before, BINDING_KW | ALL_KW) {
        return true;
    }
    // `succession all first [1] a then b;`: `( isSufficient ?= 'all' )? (
    // 'first'? ConnectorEndMember 'then' ConnectorEndMember )?`
    if word == FIRST_KW && before == ALL_KW {
        return true;
    }
    // and the word that opens the ends, before the cross multiplicity of
    // the first: `interface connect [1] a to b;`, `binding bind [1] a = b;`,
    // `succession first [1] a then b;`, `allocation allocate [1] a to b;`
    if matches!(
        (before, word),
        (INTERFACE_KW | CONNECTION_KW, CONNECT_KW)
            | (BINDING_KW, BIND_KW)
            | (SUCCESSION_KW, FIRST_KW)
            | (ALLOCATION_KW, ALLOCATE_KW)
    ) {
        return true;
    }
    // `inv true { ... }`, `inv false { ... }`: KerML's `'inv' ( 'true' |
    // isNegated ?= 'false' )?` before the declaration.
    if before == INV_KW {
        return matches!(word, TRUE_KW | FALSE_KW);
    }
    // After the keyword of a kind of thing that only declares, nothing but
    // the declaration follows; a state alone may say that its regions are
    // parallel (`StateUsageBody = ( isParallel ?= 'parallel' )? '{' ...`).
    let only_declares = matches!(
        before,
        ATTRIBUTE_KW
            | PART_KW
            | ITEM_KW
            | PORT_KW
            | ENUM_KW
            | OCCURRENCE_KW
            | CONSTRAINT_KW
            | REQUIREMENT_KW
            | CONCERN_KW
            | CALC_KW
            | CASE_KW
            | VIEW_KW
            | VIEWPOINT_KW
            | RENDERING_KW
            | SUBJECT_KW
            | ACTOR_KW
            | STAKEHOLDER_KW
            | OBJECTIVE_KW
            | STATE_KW
    );
    if only_declares {
        return before == STATE_KW && word == PARALLEL_KW;
    }
    // A keyword that says what kind of thing is declared, or how,
    // continues every other beginning: `in item : T`, `ref part : T`,
    // `return attribute : T`, `exhibit state : S`, `event occurrence : T`.
    if word.is_def_kind_kw() || word.is_modifier_kw() {
        return true;
    }
    // A direction is followed by nothing else, and neither is the `return`
    // of a result (`return part : Engine;`).
    if matches!(before, IN_KW | OUT_KW | INOUT_KW | RETURN_KW) {
        return false;
    }
    // `action` comes before the nodes of an action that are declared as
    // actions -- `ActionNodeUsageDeclaration = 'action' UsageDeclaration?`
    // before an accept, send, assignment, if, loop or terminate node. A
    // control node (`merge`, `decide`, `join`, `fork`) has no such
    // declaration (`ControlNodePrefix` has no `action`), and `perform`
    // begins a usage of its own: `ref action join : A;` is an action
    // named `join`, written wrongly. Of the nodes, only an accept takes
    // what follows a name -- its payload, `action accept : Signal;` --
    // and a send, a loop and a terminate their body (`action terminate;`,
    // `action loop { }`); an assignment, an `if`, a `while` and a `for`
    // go on with an expression or a name, so a type, a value or a body
    // straight after the word says that the word was the name.
    let node_declared_as_an_action = match word {
        ACCEPT_KW => true,
        SEND_KW | LOOP_KW | TERMINATE_KW => next == BODY,
        _ => false,
    };
    if before == ACTION_KW {
        return node_declared_as_an_action;
    }
    // A succession names what comes first: `succession first [0..1] a
    // then b;`, `succession all [*] a then [*] b;`.
    if before == SUCCESSION_KW {
        return matches!(word, FIRST_KW | ALL_KW);
    }
    if matches!(before, REF_KW | END_KW) {
        return false;
    }
    // The nodes and usages that begin a usage of their own after `then`,
    // `do`, `entry`, `exit` or a prefix: `then merge;`, `entry action a;`,
    // `then event occurrence e;`.
    let leads = matches!(
        word,
        PERFORM_KW
            | SUBJECT_KW
            | ACTOR_KW
            | STAKEHOLDER_KW
            | OBJECTIVE_KW
            | RETURN_KW
            | EVENT_KW
            | MESSAGE_KW
            | EXHIBIT_KW
            | INCLUDE_KW
            | ASSERT_KW
            | ASSUME_KW
            | REQUIRE_KW
            | SATISFY_KW
            | VERIFY_KW
            | FRAME_KW
            | ENTRY_KW
            | EXIT_KW
            | DO_KW
            | NOT_KW
    );
    node_declared_as_an_action || word.is_control_node_kw() || leads
}
