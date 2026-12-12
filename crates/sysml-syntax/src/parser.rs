//! Hand-written recursive-descent parser producing a rowan green tree.
//!
//! The parser is error-tolerant: it never panics on bad input and always
//! produces a tree whose text is exactly the input, plus diagnostics.
//!
//! The grammar intentionally over-approximates KerML/SysML v2: declarations,
//! statements and expressions share a tolerant "element tail" loop, so many
//! construct families parse through common machinery. The trade-off is
//! tolerance over rejection — some invalid models parse without errors.
//! Conformance is validated against the official SysML-v2-Release corpus
//! (see `sysml corpus` and the corpus regression tests).

use rowan::{Checkpoint, GreenNode, GreenNodeBuilder};

use crate::lexer::Token;
use crate::{Diagnostic, SyntaxKind, SyntaxKind::*, SyntaxNode};

/// Result of parsing: a green tree plus diagnostics.
#[derive(Debug, Clone)]
pub struct Parse {
    green: GreenNode,
    errors: Vec<Diagnostic>,
    dialect: crate::Dialect,
}

impl Parse {
    /// The tree itself, from its root.
    ///
    /// Lossless whatever the input was: its text is the text that was
    /// parsed, byte for byte, trivia and all.
    pub fn syntax(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    /// Which notation this was read as.
    ///
    /// The two share a syntax tree but not a set of metaclasses: what
    /// SysML writes as a usage with no kind keyword is a
    /// `ReferenceUsage`, and KerML has no such thing.
    pub fn dialect(&self) -> crate::Dialect {
        self.dialect
    }

    /// What the lexer and the parser had to say about the text, in the
    /// order they said it. Parsing never fails, so this is how a caller
    /// finds out that something was wrong.
    pub fn errors(&self) -> &[Diagnostic] {
        &self.errors
    }

    /// Whether they had nothing to say.
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

/// Parse a whole source file as SysML (see [`parse_dialect`]).
pub fn parse(text: &str) -> Parse {
    parse_dialect(text, crate::Dialect::SysML)
}

/// Parse a whole `.sysml` / `.kerml` source file in the given dialect.
pub fn parse_dialect(text: &str, dialect: crate::Dialect) -> Parse {
    let (tokens, lex_errors) = crate::lexer::lex_dialect(text, dialect);
    let mut parser = Parser {
        text,
        tokens,
        pos: 0,
        builder: GreenNodeBuilder::new(),
        errors: lex_errors,
        depth: 0,
        gave_up: false,
        plain_target: false,
        carries_payload: false,
        declaring_end: false,
        in_metadata_body: false,
        opens_metadata_body: false,
        declaring_effect: false,
        tagged_member: false,
        stops_at_then: false,
        handed_body: false,
        connector_ends: false,
        in_params: 0,
        named: false,
        guard: false,
        dialect,
        clauses: Clauses::Any,
        is_state: false,
        opens_on_ends: false,
        lists_ends_after: false,
        opens_body: BodyOf::Other,
        within: BodyOf::Package,
        in_loop: false,
        ended_a_loop: false,
    };
    parser.source_file();
    let green = parser.builder.finish();
    let mut errors = parser.errors;
    // What the tolerant tail took as one more keyword of a usage, where
    // the word stood for its name: said in the order of the text.
    for found in crate::reserved::as_usage_names(&SyntaxNode::new_root(green.clone())) {
        let at = errors
            .iter()
            .rposition(|said| said.range.start() <= found.range.start())
            .map_or(0, |last| last + 1);
        errors.insert(at, found);
    }
    Parse {
        green,
        errors,
        dialect,
    }
}

/// How much nesting the parser will build structure for.
///
/// Both the recursion and the tree it builds are bounded by this: a
/// thousand open braces would otherwise take the process down with a stack
/// overflow, which is not something a caller can catch, and even a tree
/// built without recursion overflows when it is *dropped*. The corpus
/// nests about a dozen deep, so the limit is only ever reached by input
/// nobody wrote by hand.
const MAX_DEPTH: usize = 512;

/// Whether what leads a statement lets a kind keyword follow in its tail:
/// `then action b`, `return part x`, `end x [1] feature y`. Anywhere else
/// a kind keyword starts the next declaration.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Licence {
    /// Only after one of the words that declares part-way through.
    No,
    /// Straight away, and on through the words that may stand before the
    /// kind keyword.
    Next,
    /// Anywhere in the tail.
    Throughout,
    /// Anywhere, and what is declared is the end a cross feature was
    /// written in front of: `end x : T feature y;`.
    Crossing,
}

struct Parser<'t> {
    text: &'t str,
    tokens: Vec<Token>,
    /// Index into `tokens`, pointing at the next not-yet-consumed token
    /// (trivia included).
    pos: usize,
    builder: GreenNodeBuilder<'static>,
    errors: Vec<Diagnostic>,
    /// How much of [`MAX_DEPTH`] the tree under construction has spent.
    depth: usize,
    /// Set once the limit is reached; from then on the parser reports
    /// nothing further and the rest of the file is flat.
    gave_up: bool,
    /// While reading what a `perform`/`include`/`satisfy` adapts, a `[`
    /// opens the usage's multiplicity rather than an index into the
    /// thing being adapted: `include 'add fuel'[0..*]` includes it zero
    /// or more times.
    plain_target: bool,
    /// While reading a `flow`, `succession flow` or `message`, what
    /// follows `of` is the payload -- even when an `=` comes after it.
    /// KerML's `binding ab of a = b` writes the same shape and means a
    /// connector end, so which statement it is decides which it means.
    carries_payload: bool,
    /// Inside the body of a metadata usage, where a bare `x = 1;` is
    /// what `:>> x = 1;` says: `MetadataBodyUsage = 'ref'? (':>>' |
    /// 'redefines')? OwnedRedefinition ...`. The name is the feature of
    /// the metadata definition being given a value, not a new one.
    in_metadata_body: bool,
    /// The body the element being read opens, if it opens one, is such
    /// a body.
    opens_metadata_body: bool,
    /// The declaration about to be read is the action a transition's `do`
    /// writes, which a `then` may follow straight after its name.
    declaring_effect: bool,
    /// The declaration about to be read is an `end`'s, whose name a
    /// `#keyword` may follow: it is the cross feature's.
    declaring_end: bool,
    /// The member being read opened with a `#keyword`, before the
    /// declaration's own modifiers, which must come before it.
    tagged_member: bool,
    /// The declaration being read is such an effect, which ends where the
    /// transition's `then` begins.
    stops_at_then: bool,
    /// While reading the ends an n-ary connector lists.
    connector_ends: bool,
    /// How many parameter lists enclose the token being read, a body
    /// inside one starting again from none.
    in_params: u32,
    /// The declaration whose tail is about to be read has a name, which
    /// a reference or a value may not follow without a word between.
    named: bool,
    /// The expression about to be read is a transition's guard, the one
    /// place an `if` stands without the `?` of a conditional expression:
    /// `accept S if ready then on`.
    guard: bool,
    /// The declaration about to be read is the body an `if` or a `while`
    /// is handed, `if c action t { } else ...`, whose `else` is the
    /// node's own and not this declaration's.
    handed_body: bool,
    /// Which notation is being read: KerML has none of SysML's
    /// statements, though it reserves some of the words they begin with.
    dialect: crate::Dialect,
    /// What the declaration whose tail is about to be read may say of
    /// itself between its name and its body.
    clauses: Clauses,
    /// That declaration is a state, the one thing that is `parallel`.
    is_state: bool,
    /// The declaration whose tail is about to be read may open on the first
    /// of the things it relates: `flow a.b to c.d`, `succession a then b`,
    /// `transition a then b`.
    opens_on_ends: bool,
    /// That declaration is KerML's connector, whose ends may follow all of
    /// it: `NaryConnectorDeclaration = FeatureDeclaration? '('
    /// ConnectorEndMember ...`, as in `connector : T ([1] a, b);`.
    lists_ends_after: bool,
    /// What the body about to be opened is the body of.
    opens_body: BodyOf,
    /// What the members being read are members of.
    within: BodyOf,
    /// The statement whose tail is being read is a loop: it has said
    /// `while` or `loop`.
    in_loop: bool,
    /// The member read last was such a loop and ended with its body,
    /// which is the one place an `until` may follow.
    ended_a_loop: bool,
}

/// What may stand between the name of a declaration and its body.
///
/// A usage takes the whole of `FeatureSpecializationPart`, a value and
/// whatever its statement goes on to; the others are held to less, and
/// said to be where they write more.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Clauses {
    /// A usage, or a statement: anything the tail reads.
    #[default]
    Any,
    /// `DefinitionDeclaration = Identification SubclassificationPart?`
    Definition,
    /// KerML's `ClassifierDeclaration` and `TypeDeclaration`: a
    /// multiplicity, what it specializes or conjugates, and the
    /// `TypeRelationshipPart`s.
    Classifier,
    /// `PackageDeclaration = ( 'package' | 'namespace' ) Identification`
    Package,
    /// An import or an alias, which says nothing after what it names.
    Relationship,
    /// `MetadataUsage = ... MetadataUsageDeclaration ( 'about' ... )?
    /// MetadataBody`, its one typing being the declaration.
    Metadata,
    /// A usage whose kind is all it is -- `PartUsage =
    /// OccurrenceUsagePrefix 'part' Usage` -- and not the opening of a
    /// statement, as `action` is of an `ActionNode` and `connection` of a
    /// `ConnectorPart`.
    Usage,
}

impl Clauses {
    /// Whether `kind` begins a statement, where this kind of declaration
    /// goes on to none -- so that it is the next member, and this one was
    /// left without its `;`. The tail takes such a word for one of the
    /// declaration's own, and `part def A` before a line `perform b;` was
    /// one definition that performed nothing.
    fn ends_before(self, kind: SyntaxKind) -> bool {
        self != Clauses::Any
            && matches!(
                kind,
                VIA_KW
                    | THEN_KW
                    | ELSE_KW
                    | FIRST_KW
                    | DO_KW
                    | ENTRY_KW
                    | EXIT_KW
                    | ACCEPT_KW
                    | SEND_KW
                    | ASSIGN_KW
                    | TERMINATE_KW
                    | CONNECT_KW
                    | BIND_KW
                    | ALLOCATE_KW
                    | IF_KW
                    | WHILE_KW
                    | UNTIL_KW
                    | LOOP_KW
                    | FOR_KW
                    | MERGE_KW
                    | DECIDE_KW
                    | FORK_KW
                    | JOIN_KW
                    | PERFORM_KW
                    | EXHIBIT_KW
                    | EVENT_KW
                    | INCLUDE_KW
                    | SATISFY_KW
                    | ASSERT_KW
                    | ASSUME_KW
                    | REQUIRE_KW
                    | VERIFY_KW
                    | FRAME_KW
                    | MESSAGE_KW
                    | TRANSITION_KW
                    | IMPORT_KW
                    | ALIAS_KW
                    | DOC_KW
                    | COMMENT_KW
                    | REP_KW
                    | FILTER_KW
                    | EXPOSE_KW
                    | DEPENDENCY_KW
                    | PACKAGE_KW
                    | SUBJECT_KW
                    | ACTOR_KW
                    | STAKEHOLDER_KW
                    | OBJECTIVE_KW
                    | RETURN_KW
            )
    }

    /// What is wrong with a clause that opens with `kind`, where this
    /// kind of declaration has no such clause.
    fn forbids(self, kind: SyntaxKind) -> Option<&'static str> {
        let of_a_feature = matches!(
            kind,
            COLON
                | TYPED_KW
                | DEFINED_KW
                | SUBSETS_KW
                | CROSSES_KW
                | FAT_ARROW
                | COLON_GT_GT
                | REDEFINES_KW
                | COLON_COLON_GT
                | REFERENCES_KW
                | EQ
                | COLON_EQ
                | DEFAULT_KW
                | ORDERED_KW
                | NONUNIQUE_KW
                | CHAINS_KW
                | INVERSE_KW
                | FEATURED_KW
        );
        match self {
            Clauses::Any => None,
            // `part x to y;`: the words that join what a statement relates
            Clauses::Usage if matches!(kind, OF_KW | FROM_KW | TO_KW | BY_KW) => {
                Some("nothing is joined to a declaration of this kind: expected `;` or `{`")
            }
            Clauses::Definition
                if of_a_feature || matches!(kind, L_BRACKET | OF_KW | FROM_KW | TO_KW) =>
            {
                Some("this is said of a usage: a definition has a name and what it specializes, with `:>` or `specializes`")
            }
            Clauses::Definition if matches!(kind, TILDE) => {
                Some("no definition is conjugated: a port usage is, where it is typed, with `: ~P`")
            }
            Clauses::Metadata
                if (of_a_feature && !matches!(kind, COLON | TYPED_KW | DEFINED_KW))
                    || matches!(kind, L_BRACKET | COLON_GT) =>
            {
                Some("a metadata usage says what it is of and what it is about, and nothing more")
            }
            Clauses::Relationship
                if !matches!(kind, SEMICOLON | L_BRACE | R_BRACE | EOF)
                    && !matches!(kind, IDENT | UNRESTRICTED_NAME)
                    && !kind.is_def_kind_kw()
                    && !kind.is_modifier_kw()
                    && !kind.is_visibility_kw()
                    && !Clauses::Relationship.ends_before(kind) =>
            {
                Some("nothing is said after what this names: expected `;` or `{`")
            }
            Clauses::Classifier if of_a_feature => {
                Some("this is said of a feature: a classifier has a name, a multiplicity and the types it is related to")
            }
            Clauses::Package
                if of_a_feature
                    || matches!(
                        kind,
                        L_BRACKET
                            | COLON_GT
                            | SPECIALIZES_KW
                            | UNIONS_KW
                            | INTERSECTS_KW
                            | DIFFERENCES_KW
                            | DISJOINT_KW
                            | CONJUGATES_KW
                            | TILDE
                    ) =>
            {
                Some("a package has a name and a body, and nothing is said of it between them")
            }
            _ => None,
        }
    }
}

/// What a body is the body of, as far as what may be written in it goes.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum BodyOf {
    /// A package, or the file itself: `PackageBodyElement`
    Package,
    /// A view definition or usage: `ViewDefinitionBodyItem`, `ViewBodyItem`
    View,
    /// A part, an item, an attribute or a port: `DefinitionBodyItem`,
    /// which lists none of what an action or a state does
    Structure,
    #[default]
    Other,
}

impl Parser<'_> {
    // --- cursor primitives -------------------------------------------------

    /// Kind of the n-th upcoming non-trivia token (`EOF` past the end).
    fn nth(&self, n: usize) -> SyntaxKind {
        self.tokens[self.pos..]
            .iter()
            .filter(|t| !t.kind.is_trivia())
            .nth(n)
            .map_or(EOF, |t| t.kind)
    }

    fn current(&self) -> SyntaxKind {
        self.nth(0)
    }

    /// Is the n-th upcoming non-trivia token a name spelled `word`?
    fn nth_is_word(&self, n: usize, word: &str) -> bool {
        self.tokens[self.pos..]
            .iter()
            .filter(|t| !t.kind.is_trivia())
            .nth(n)
            .is_some_and(|t| t.kind == IDENT && &self.text[t.range.clone()] == word)
    }

    fn at(&self, kind: SyntaxKind) -> bool {
        self.current() == kind
    }

    /// Byte range of the current non-trivia token (empty range at EOF).
    fn current_range(&self) -> std::ops::Range<usize> {
        self.tokens[self.pos..]
            .iter()
            .find(|t| !t.kind.is_trivia())
            .map_or(self.text.len()..self.text.len(), |t| t.range.clone())
    }

    fn token_into_builder(&mut self) {
        let token = self.tokens[self.pos].clone();
        if matches!(token.kind, STRING | UNRESTRICTED_NAME) {
            self.unknown_escapes(&token.range);
        }
        self.builder
            .token(token.kind.into(), &self.text[token.range]);
        self.pos += 1;
    }

    /// Say which escapes of the string or the quoted name at `range` are
    /// none: `ESCAPE_SEQUENCE = '\f' | '\n' | '\t' | '\r' | '\v'` as the
    /// grammar file prints it, and `\'`, `\"`, `\b` and `\\` besides,
    /// which the table its note refers to lists and without which no
    /// quote could stand inside what it delimits. A backslash before
    /// anything else -- `"a\qb"`, `'a\x41b'` -- was read as the character
    /// after it, and nothing was said.
    fn unknown_escapes(&mut self, range: &std::ops::Range<usize>) {
        let text = self.text;
        let mut written = text[range.clone()].char_indices();
        while let Some((at, ch)) = written.next() {
            let escapes = (ch == '\\').then(|| written.next()).flatten();
            let Some((_, escaped)) = escapes else {
                continue;
            };
            if !matches!(
                escaped,
                '\'' | '"' | '\\' | 'b' | 'f' | 'n' | 'r' | 't' | 'v'
            ) {
                let from = range.start + at;
                self.error_at(
                    &(from..from + 1 + escaped.len_utf8()),
                    format!("`\\{escaped}` is no escape sequence: a backslash is followed by one of `b`, `f`, `n`, `r`, `t`, `v`, a quote or another backslash"),
                );
            }
        }
    }

    /// The kind of the token read last, trivia aside (`EOF` before the
    /// first).
    fn previous(&self) -> SyntaxKind {
        self.tokens[..self.pos]
            .iter()
            .rev()
            .find(|t| !t.kind.is_trivia())
            .map_or(EOF, |t| t.kind)
    }

    /// Where the first `.` of this statement is written, outside any
    /// parentheses and before any of `stops`: the mark of a feature
    /// chain, where the grammar takes a `[QualifiedName]` and no chain.
    fn chained(&self, stops: &[SyntaxKind]) -> Option<std::ops::Range<usize>> {
        let mut depth = 0usize;
        for token in self.tokens[self.pos..]
            .iter()
            .filter(|t| !t.kind.is_trivia())
        {
            match token.kind {
                L_PAREN => depth += 1,
                R_PAREN => depth = depth.saturating_sub(1),
                SEMICOLON | L_BRACE | R_BRACE if depth == 0 => return None,
                found if depth == 0 && stops.contains(&found) => return None,
                DOT if depth == 0 => return Some(token.range.clone()),
                _ => {}
            }
        }
        None
    }

    /// Say where the prefixes of a declaration stand out of the order
    /// the grammar gives them, or beside one they exclude.
    ///
    /// SysML: `RefPrefix = ( direction = FeatureDirection )? ( isDerived
    /// ?= 'derived' )? ( isAbstract ?= 'abstract' | isVariation ?=
    /// 'variation' )? ( isConstant ?= 'constant' )?`, `BasicUsagePrefix =
    /// RefPrefix ( isReference ?= 'ref' )?` and `OccurrenceUsagePrefix =
    /// BasicUsagePrefix ( isIndividual ?= 'individual' )? ( portionKind =
    /// PortionKind ... )? UsageExtensionKeyword*`; a definition has
    /// `BasicDefinitionPrefix = isAbstract ?= 'abstract' | isVariation ?=
    /// 'variation'` and then `individual`. KerML: `BasicFeaturePrefix = (
    /// direction = FeatureDirection )? ( isDerived ?= 'derived' )? (
    /// isAbstract ?= 'abstract' )? ( isComposite ?= 'composite' |
    /// isPortion ?= 'portion' )? ( isVariable ?= 'var' | isConstant ?=
    /// 'const' ... )?`. Each is a sequence of options, so every prefix
    /// has one place, and the `|` in it gives two words one place
    /// between them. `member` and `variant` belong to the membership --
    /// `TypeFeatureMember = MemberPrefix 'member' ...`, `VariantUsageMember
    /// = MemberPrefix 'variant' ...` -- and stand before them all.
    ///
    /// An `end` is another alternative altogether: `UnextendedUsagePrefix
    /// = EndUsagePrefix | BasicUsagePrefix` with `EndUsagePrefix = isEnd
    /// ?= 'end' ...`, and KerML's `EndFeaturePrefix = ( isConstant ?=
    /// 'const' ... )? isEnd ?= 'end'`. What follows it is the end's cross
    /// feature or its own declaration, and is not held to this order.
    /// Whether a prefix read after `end`, with nothing more before the
    /// kind keyword, is a cross feature of its own: SysML's
    /// `BasicUsagePrefix`, as `OwnedCrossFeature = BasicUsagePrefix
    /// UsageDeclaration` declares nothing more. What is said of an
    /// occurrence -- `individual`, `snapshot` -- is the end's own. KerML's
    /// `OwnedCrossFeature = BasicFeaturePrefix FeatureDeclaration` has a
    /// declaration, and `end const feature e;` says the end is constant.
    fn crosses(&self, prefix: SyntaxKind) -> bool {
        match self.dialect {
            crate::Dialect::KerML => false,
            crate::Dialect::SysML => matches!(
                prefix,
                IN_KW
                    | OUT_KW
                    | INOUT_KW
                    | DERIVED_KW
                    | ABSTRACT_KW
                    | VARIATION_KW
                    | CONSTANT_KW
                    | REF_KW
            ),
        }
    }

    fn prefixes_in_order(&mut self, prefixes: &[(SyntaxKind, std::ops::Range<usize>)]) {
        let place = |kind: SyntaxKind| match kind {
            MEMBER_KW | VARIANT_KW => 0,
            IN_KW | OUT_KW | INOUT_KW => 1,
            DERIVED_KW => 2,
            ABSTRACT_KW | VARIATION_KW => 3,
            COMPOSITE_KW | PORTION_KW => 4,
            CONSTANT_KW | VAR_KW | CONST_KW => 5,
            REF_KW => 6,
            INDIVIDUAL_KW => 7,
            _ => 8,
        };
        let text = self.text;
        // `TypeFeatureMember = MemberPrefix 'member' ownedRelatedElement
        // += FeatureElement`: the word is the membership's, before all
        // that is the feature's own
        let prefixes = match prefixes {
            [(MEMBER_KW, _), own @ ..] => own,
            all => all,
        };
        if let Some(end) = prefixes.iter().position(|(kind, _)| *kind == END_KW) {
            let constant =
                self.dialect == crate::Dialect::KerML && end == 1 && prefixes[0].0 == CONST_KW;
            if end > 0 && !constant {
                let (_, range) = &prefixes[0];
                let word = &text[range.clone()];
                let allowed = match self.dialect {
                    crate::Dialect::KerML => "only `const` stands before it",
                    crate::Dialect::SysML => "it is the first of its prefixes",
                };
                self.error_at(
                    range,
                    format!("`{word}` is not said before `end`: {allowed}"),
                );
            }
            return;
        }
        let mut last: Option<(SyntaxKind, &str)> = None;
        for (kind, range) in prefixes {
            let word = &text[range.clone()];
            if let Some((before, said)) = last {
                // a word said twice, and a second direction, are
                // reported where they are read
                if before == *kind || (place(before) == 1 && place(*kind) == 1) {
                    continue;
                }
                if place(*kind) == place(before) {
                    self.error_at(
                        range,
                        format!("`{word}` is not said beside `{said}`: a declaration is one or the other"),
                    );
                    continue;
                }
                if place(*kind) < place(before) {
                    self.error_at(
                        range,
                        format!("`{word}` stands before `{said}`, not after it"),
                    );
                    continue;
                }
            }
            last = Some((*kind, word));
        }
    }

    fn flush_trivia(&mut self) {
        while self
            .tokens
            .get(self.pos)
            .is_some_and(|t| t.kind.is_trivia())
        {
            self.token_into_builder();
        }
    }

    /// Consume the current non-trivia token (attaching preceding trivia to
    /// the currently open node). No-op at EOF.
    fn bump(&mut self) {
        self.flush_trivia();
        if self.pos < self.tokens.len() {
            self.token_into_builder();
        }
    }

    fn eat(&mut self, kind: SyntaxKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: SyntaxKind) {
        if !self.eat(kind) {
            self.error(format!("expected {kind:?}, found {:?}", self.current()));
        }
    }

    fn error(&mut self, message: impl Into<String>) {
        // Once the depth limit has been reported there is nothing left to
        // say: every enclosing construct is about to find its body missing
        // and would report the same thing again.
        if self.gave_up {
            return;
        }
        let range = self.current_range();
        self.errors.push(Diagnostic::new(&range, message));
    }

    /// [`Self::error`], about text already read.
    fn error_at(&mut self, range: &std::ops::Range<usize>, message: impl Into<String>) {
        if !self.gave_up {
            self.errors.push(Diagnostic::new(range, message));
        }
    }

    /// The text of the current token.
    fn word(&self) -> String {
        self.text[self.current_range()].to_string()
    }

    /// Whether a kind keyword, or a `ref`, is still to come in the
    /// statement's head, before its value or body.
    fn kind_ahead(&self) -> bool {
        let mut tokens = self.tokens[self.pos..]
            .iter()
            .filter(|t| !t.kind.is_trivia());
        let found = tokens.try_fold(0usize, |depth, token| match token.kind {
            L_PAREN | L_BRACKET => Ok(depth + 1),
            R_PAREN | R_BRACKET => Ok(depth.saturating_sub(1)),
            SEMICOLON | L_BRACE | R_BRACE | EQ | COLON_EQ | DEFAULT_KW if depth == 0 => Err(false),
            // `end ref a bind b = c;`: the word of a connector is its kind
            found
                if depth == 0
                    && (found == REF_KW
                        || found.is_def_kind_kw()
                        || self.dialect == crate::Dialect::SysML
                            && matches!(found, BIND_KW | CONNECT_KW | ALLOCATE_KW | FIRST_KW)) =>
            {
                Err(true)
            }
            _ => Ok(depth),
        });
        // what runs to the end of the text has no head that ends
        found.err().unwrap_or(false)
    }

    fn statement_has(&self, kind: SyntaxKind) -> bool {
        let mut depth = 0usize;
        for token in self.tokens[self.pos..]
            .iter()
            .filter(|t| !t.kind.is_trivia())
        {
            match token.kind {
                L_PAREN => depth += 1,
                R_PAREN => depth = depth.saturating_sub(1),
                SEMICOLON | L_BRACE | R_BRACE if depth == 0 => return false,
                found if found == kind && depth == 0 => return true,
                _ => {}
            }
        }
        false
    }

    /// Claim one more level of nesting, or give up.
    ///
    /// Giving up means swallowing the rest of the file as loose tokens in
    /// whatever node is open: the text is still reproduced exactly, no
    /// deeper node is built, and every enclosing loop sees EOF and unwinds.
    fn deepen(&mut self) -> bool {
        if self.gave_up {
            return false;
        }
        if self.depth < MAX_DEPTH {
            self.depth += 1;
            return true;
        }
        self.error(format!("nested more than {MAX_DEPTH} deep"));
        self.gave_up = true;
        while self.pos < self.tokens.len() {
            self.token_into_builder();
        }
        false
    }

    // --- node primitives ---------------------------------------------------

    fn start_node(&mut self, kind: SyntaxKind) {
        self.flush_trivia();
        self.builder.start_node(kind.into());
    }

    fn checkpoint(&mut self) -> Checkpoint {
        self.flush_trivia();
        self.builder.checkpoint()
    }

    fn start_node_at(&mut self, checkpoint: Checkpoint, kind: SyntaxKind) {
        self.builder.start_node_at(checkpoint, kind.into());
    }

    fn finish_node(&mut self) {
        self.builder.finish_node();
    }

    /// Wrap the current token in an `ERROR` node and report `message`.
    fn error_and_bump(&mut self, message: impl Into<String>) {
        self.error(message);
        self.start_node(ERROR);
        self.bump();
        self.finish_node();
    }

    // --- token classes -----------------------------------------------------

    fn at_name(&self) -> bool {
        matches!(self.current(), IDENT | UNRESTRICTED_NAME)
    }

    fn nth_is_name(&self, n: usize) -> bool {
        matches!(self.nth(n), IDENT | UNRESTRICTED_NAME)
    }

    /// Whether a qualified name starts `n` tokens on: a name, or the
    /// `$::` of `QualifiedName = ( '$' '::' )? ( Name '::' )* Name` that
    /// roots it at the global namespace. Where only a reference can stand
    /// -- after `@`, `#`, or `metadata` with no name of its own -- a test
    /// for a name alone turned `@$::P::code` away.
    fn nth_starts_qualified(&self, n: usize) -> bool {
        self.nth_is_name(n) || (self.nth(n) == DOLLAR && self.nth(n + 1) == COLON_COLON)
    }

    /// A bare name that the next token confirms to be a declaration
    /// (`level = 3;`, `x : T;`, enum values `red;`).
    fn at_anonymous_usage(&self) -> bool {
        self.at_anonymous_usage_from(0)
    }

    /// [`Self::at_anonymous_usage`], `n` tokens on: past the `<a>` of
    /// `<a> b : T;`, which `Identification = ( '<' declaredShortName '>'
    /// )? declaredName?` lets a kind-less usage open with as well.
    ///
    /// `ordered` and `nonunique` alone are a `MultiplicityPart`, which is
    /// a `FeatureSpecializationPart` of its own: `x ordered;`.
    fn at_anonymous_usage_from(&self, n: usize) -> bool {
        self.nth_is_name(n)
            && (self.nth(n + 1).specializes_a_feature()
                || matches!(
                    self.nth(n + 1),
                    EQ | COLON_EQ
                        | SEMICOLON
                        | L_BRACE
                        | L_BRACKET
                        | DEFAULT_KW
                        | ORDERED_KW
                        | NONUNIQUE_KW
                ))
    }

    /// Does `(` open a parameter list (rather than an expression)?
    fn at_param_list(&self) -> bool {
        let k1 = self.nth(1);
        k1.is_modifier_kw()
            || k1.is_def_kind_kw()
            || k1 == L_BRACKET // `([1] myCart, [0..1] products)`
            || (matches!(k1, IDENT | UNRESTRICTED_NAME)
                && (self.nth(2).specializes_a_feature() || matches!(self.nth(2), COLON_EQ | DEFAULT_KW)))
    }

    /// Whether the `(` here opens the ends an n-ary connector lists, where
    /// its first end alone does not say so: `connect (a, x ::> b, c)` and
    /// `allocate (a, [1] b, c)` -- `NaryConnectorPart = '(' ConnectorEndMember
    /// ',' ConnectorEndMember ( ',' ConnectorEndMember )* ')'`, any of which
    /// may write its multiplicity or its name. Told by the first end, a
    /// list that began with a plain one was read as an expression, and the
    /// `::>` or the `[` further in was an error.
    fn lists_connector_ends(&self) -> bool {
        let mut depth = 0usize;
        let mut starts = false;
        for token in self.tokens[self.pos..]
            .iter()
            .filter(|t| !t.kind.is_trivia())
        {
            match token.kind {
                L_PAREN => {
                    depth += 1;
                    starts = depth == 1;
                    continue;
                }
                R_PAREN => {
                    depth -= 1;
                    if depth == 0 {
                        return false;
                    }
                }
                COMMA if depth == 1 => {
                    starts = true;
                    continue;
                }
                L_BRACKET if depth == 1 && starts => return true,
                COLON_COLON_GT | REFERENCES_KW if depth == 1 => return true,
                SEMICOLON | L_BRACE | R_BRACE => return false,
                _ => {}
            }
            starts = false;
        }
        false
    }

    /// Whether the name here, with a multiplicity after it, is one a
    /// payload declares: `s [1] : S` and `sig [1] after 10` are --
    /// `Identification PayloadFeatureSpecializationPart` with
    /// `MultiplicityPart FeatureSpecialization+`, or a `TriggerValuePart`
    /// after it -- and `S [1]` alone is the type of a payload with no name.
    fn counted_name_is_declared(&self) -> bool {
        let mut tokens = self.tokens[self.pos..]
            .iter()
            .filter(|t| !t.kind.is_trivia())
            .skip_while(|t| !matches!(t.kind, R_BRACKET | SEMICOLON | L_BRACE | R_BRACE));
        tokens.next().is_some_and(|t| t.kind == R_BRACKET)
            && tokens.next().is_some_and(|t| {
                t.kind.specializes_a_feature()
                    || matches!(
                        t.kind,
                        WHEN_KW | AT_KW | AFTER_KW | EQ | COLON_EQ | DEFAULT_KW
                    )
            })
    }

    /// The type an `accept` written with no payload name waits for.
    ///
    /// The name after `accept` is that type unless what follows it
    /// declares it as the payload's name.
    fn opt_accepted_type(&mut self) {
        let names_the_payload = matches!(
            self.nth(1),
            COLON
                | TYPED_KW
                | DEFINED_KW
                | COLON_GT
                | SPECIALIZES_KW
                | SUBSETS_KW
                | CROSSES_KW | FAT_ARROW
                | COLON_GT_GT
                | REDEFINES_KW
                | COLON_COLON_GT
                | REFERENCES_KW
                | EQ
                | COLON_EQ
                | DEFAULT_KW
                // `accept sig after 10[s]` names the payload a trigger
                // gives a value: `Identification ... TriggerValuePart`
                | WHEN_KW
                | AT_KW
                | AFTER_KW
        ) || (self.nth(1) == L_BRACKET && self.counted_name_is_declared());
        // `accept <s> sig : Sig;` -- an `Identification` has both names
        if self.at(LT) {
            self.opt_short_name();
            self.opt_name();
            return;
        }
        // `accept [1] S;` counts the payload before it types it:
        // `PayloadFeature = ... | ownedRelationship += OwnedMultiplicity
        // ownedRelationship += OwnedFeatureTyping`
        if self.at(L_BRACKET) {
            self.multiplicity();
            if self.nth_starts_qualified(0) && !self.nth(1).specializes_a_feature() {
                self.start_node(TYPING);
                self.type_ref();
                self.finish_node();
            }
            return;
        }
        // `accept b.c;` types it by a chain: `OwnedFeatureTyping = type =
        // [QualifiedName] | type = OwnedFeatureChain`
        if self.nth_starts_qualified(0) && !names_the_payload {
            self.start_node(TYPING);
            self.type_ref();
            self.finish_node();
            // `accept S [1];` -- `ownedRelationship += OwnedFeatureTyping (
            // ownedRelationship += OwnedMultiplicity )?`
            if self.at(L_BRACKET) {
                self.multiplicity();
            }
        } else {
            // `accept s : Sig` declares the payload `s`: `PayloadFeature =
            // Identification PayloadFeatureSpecializationPart ...`. Read as
            // a reference, it was a name that resolved to nothing standing
            // where the payload's name belongs.
            self.opt_name();
        }
    }

    fn at_expr_start(&self) -> bool {
        matches!(
            self.current(),
            IDENT
                | UNRESTRICTED_NAME
                | DECIMAL
                | REAL
                | STRING
                | TRUE_KW
                | FALSE_KW
                | NULL_KW
                // `ExtentExpression = 'all' TypeResultMember`
                | ALL_KW
                | L_PAREN
                | MINUS
                | PLUS
                | TILDE
                | NOT_KW
                | IF_KW
                | AT
                | STAR
                | DOLLAR
                | NEW_KW
                // `ClassificationExpression = ( ownedRelationship +=
                // ArgumentMember )? ( ClassificationTestOperator ... |
                // CastOperator ... )`: the operand may be left out, and
                // `= istype B` asks it of the feature being given a value
                | AS_KW
                | ISTYPE_KW
                | HASTYPE_KW
                | META_KW
        )
    }

    // --- grammar: file and members -----------------------------------------

    fn source_file(&mut self) {
        self.builder.start_node(SOURCE_FILE.into());
        while !self.at(EOF) {
            self.member();
        }
        self.flush_trivia();
        self.finish_node();
    }

    /// One member of a namespace/definition body (or of the root namespace).
    fn member(&mut self) {
        let outer = self.depth;
        if self.deepen() {
            self.member_inner();
        }
        self.depth = outer;
    }

    fn member_inner(&mut self) {
        let cp = self.checkpoint();
        // a member that ended without a body opened none
        self.opens_body = BodyOf::Other;
        let after_loop = std::mem::take(&mut self.ended_a_loop);
        // what the member before this one ended with, or the `{` of the
        // body this one is first in
        let follows = self.previous();
        let mut seen_visibility = false;
        self.tagged_member = false;
        // visibility and `#name` user-defined-keyword prefixes, in any order
        loop {
            if self.at(HASH) && self.nth_starts_qualified(1) {
                self.opt_prefix_metadata();
                self.tagged_member = true;
            } else if self.current().is_visibility_kw() {
                if seen_visibility {
                    self.error_and_bump("a member has one visibility, and it is already given");
                    continue;
                }
                seen_visibility = true;
                self.bump();
            } else {
                break;
            }
        }
        // `abstract connect a to b;`, `ref perform z;`, `individual if c {
        // ... }`: a statement keeps its prefix -- `ConnectionUsage =
        // OccurrenceUsagePrefix ( ... | 'connect' ConnectorPart )`,
        // `PerformActionUsage = OccurrenceUsagePrefix 'perform' ...`,
        // `ActionNodePrefix = OccurrenceUsagePrefix ...`. Read as the
        // modifiers of a kind-less usage, the statement word after them
        // was a loose token: no connector was built, and what it named
        // was never looked up.
        let prefixes = self.statement_prefixes();
        let mut written = Vec::new();
        for _ in 0..prefixes {
            written.push((self.current(), self.current_range()));
            self.bump();
        }
        self.prefixes_in_order(&written);
        if prefixes > 0 && self.at(HASH) {
            self.opt_prefix_metadata();
            self.tagged_member = true;
        }
        for (prefix, range) in &written {
            let word = &self.text[range.clone()];
            match self.current() {
                // `BindingConnectorAsUsage = UsagePrefix ( 'binding'
                // UsageDeclaration )? 'bind' ...` and `SuccessionAsUsage =
                // UsagePrefix ( 'succession' UsageDeclaration )? 'first'
                // ...`: a `UsagePrefix`, which has no `individual` and no
                // portion kind as an `OccurrenceUsagePrefix` has
                BIND_KW | FIRST_KW
                    if matches!(prefix, INDIVIDUAL_KW | SNAPSHOT_KW | TIMESLICE_KW) =>
                {
                    self.error_at(
                        range,
                        format!("`{word}` is said of an occurrence, and this is none"),
                    );
                }
                // `ControlNodePrefix = RefPrefix ( isIndividual ?=
                // 'individual' )? ( portionKind = PortionKind ... )?
                // UsageExtensionKeyword*`: a `RefPrefix`, the one prefix
                // without `ref`, since `MergeNode = ControlNodePrefix
                // isComposite ?= 'merge' ...` makes the node composite
                MERGE_KW | DECIDE_KW | FORK_KW | JOIN_KW if *prefix == REF_KW => {
                    self.error_at(
                        range,
                        "`ref` is not said of a control node, which is composite",
                    );
                }
                _ => {}
            }
        }
        // KerML reserves `first`, `then`, `else` and `for` for its own
        // clauses -- `succession first a then b;`, `if c ? a else b` --
        // and has none of the statements SysML begins with them:
        // `NamespaceBodyElement` and `TypeBodyElement` list no such member.
        // Read as SysML's, `behavior B { first s1 then s2; }` built a
        // `SuccessionAsUsage` in a KerML model without a word.
        if self.dialect == crate::Dialect::KerML
            && matches!(self.current(), FIRST_KW | THEN_KW | ELSE_KW | FOR_KW)
        {
            let word = self.word();
            self.error(format!(
                "`{word}` begins a statement of SysML: no member of a KerML body begins with it"
            ));
        }
        // `DefaultTargetSuccession = 'else' ownedRelationship +=
        // TransitionSuccessionMember` is an `ActionTargetSuccessionMember`,
        // and `ActionBodyItem` lists those only after the node they lead
        // out of: `... ownedRelationship += ActionBehaviorMember (
        // ownedRelationship += ActionTargetSuccessionMember )*`. The `else`
        // of an `if` is read with its `if`. So no `else` is the first
        // member of a body, and none is a member of a package.
        if self.at(ELSE_KW)
            && self.dialect == crate::Dialect::SysML
            && (self.within == BodyOf::Package || matches!(follows, L_BRACE | EOF))
        {
            self.error("an `else` follows the `if` or the action it is the other way out of, and there is none here");
        }
        // `ActionBodyItem` and `StateBodyItem` list what an action and a
        // state do, and `DefinitionBodyItem` none of it, save the `first
        // ... then ...` any body orders its occurrences by. What a
        // constraint says as well -- where a control node, a transition or
        // an `exit` belongs -- is left to it.
        if self.dialect == crate::Dialect::SysML
            && self.within == BodyOf::Structure
            && matches!(
                self.current(),
                SEND_KW | ASSIGN_KW | TERMINATE_KW | WHILE_KW | LOOP_KW | FOR_KW
            )
        {
            let word = self.word();
            self.error(format!(
                "`{word}` is done by an action, and this is the body of none"
            ));
        }
        // `WhileLoopNode = ActionNodePrefix ( 'while' ... | 'loop' ... )
        // ownedRelationship += ActionBodyParameterMember ( 'until'
        // ownedRelationship += ExpressionParameterMember ';' )?`: an
        // `until` closes the loop whose body it comes straight after, and
        // is no statement anywhere else
        if self.at(UNTIL_KW) && !after_loop {
            self.error("an `until` closes the loop whose body it follows, and no loop ends here");
        }
        // `Feature = ( FeaturePrefix ( 'feature' | ownedRelationship +=
        // PrefixMetadataMember ) FeatureDeclaration? | ( EndFeaturePrefix |
        // BasicFeaturePrefix ) FeatureDeclaration ) ValuePart? TypeBody`:
        // with no `feature` before it a KerML feature has a declaration,
        // and a `FeatureDeclaration` opens with a name or with what the
        // feature specializes. `feature x = 1 { } := 2;` read its `:= 2;`
        // as a second, nameless feature. (SysML's `Usage =
        // UsageDeclaration UsageCompletion` may leave the whole
        // declaration out, and `= 2;` alone is a reference usage there.)
        if self.dialect == crate::Dialect::KerML && matches!(self.current(), EQ | COLON_EQ) {
            self.error(
                "a feature is declared before it is given a value: no member begins with its value",
            );
        }
        match self.current() {
            PACKAGE_KW | LIBRARY_KW | STANDARD_KW | NAMESPACE_KW => self.package(cp),
            IMPORT_KW => {
                // `Import = visibility = VisibilityIndicator 'import' ...`
                // in both notations: an import says who it is for, and
                // the published models all do
                if !seen_visibility {
                    self.error("an import says who may see what it brings in: expected `private`, `public` or `protected` before `import`");
                }
                self.import(cp, IMPORT)
            }
            EXPOSE_KW => self.import(cp, EXPOSE),
            ALIAS_KW => self.alias(cp),
            DOC_KW => self.documentation(cp),
            COMMENT_KW => self.comment_elem(cp),
            COMMENT_BODY => {
                // a bare `/* ... */` is a comment element about its owner
                self.start_node_at(cp, COMMENT_ELEM);
                self.bump();
                self.finish_node();
            }
            REP_KW | LANGUAGE_KW => self.rep(cp),
            FILTER_KW => self.filter_member(cp),
            AT | AT_AT => self.metadata_annotation(cp),
            DEPENDENCY_KW => self.lead_stmt(cp, DEPENDENCY),
            CONNECT_KW | BIND_KW | ALLOCATE_KW => self.lead_stmt(cp, CONNECTOR_STMT),
            // `[1] then b;`: the succession says how many of what comes
            // before it run into `b` -- `TargetSuccession =
            // ownedRelationship += SourceEndMember 'then' ownedRelationship
            // += ConnectorEndMember`, with `SourceEnd = (
            // ownedRelationship += OwnedMultiplicity )?`
            L_BRACKET if self.counts_the_source_of_a_then() => {
                self.start_node_at(cp, CONTROL_STMT);
                self.multiplicity();
                self.element_tail_from(EOF);
                self.finish_node();
            }
            IF_KW => self.if_member(cp),
            FIRST_KW | THEN_KW | ELSE_KW | WHILE_KW | UNTIL_KW | FOR_KW | LOOP_KW | MERGE_KW
            | DECIDE_KW | FORK_KW | JOIN_KW | SEND_KW | ACCEPT_KW | ASSIGN_KW | TERMINATE_KW
            | DO_KW | ENTRY_KW | EXIT_KW => self.lead_stmt(cp, CONTROL_STMT),
            TRANSITION_KW => self.transition(cp, follows),
            SPECIALIZATION_KW | SUBCLASSIFIER_KW | SUBTYPE_KW | SUBSET_KW | REDEFINITION_KW
            | CONJUGATION_KW | DISJOINING_KW | DISJOINT_KW | INVERTING_KW | INVERSE_KW
            | FEATURING_KW | TYPING_KW => self.lead_stmt(cp, RELATION_STMT),
            // `conjugate A ~ B;` -- `Conjugation = ( 'conjugation'
            // Identification )? 'conjugate' ...`, the way `subtype A :> B;`
            // goes without its `specialization`
            CONJUGATE_KW => self.lead_stmt(cp, RELATION_STMT),
            // `render asElementTable { ... }` renders by the rendering it
            // names, the way `perform` performs by the action it names;
            // `render rendering r1 : R` declares one instead.
            PERFORM_KW | EXHIBIT_KW | EVENT_KW | INCLUDE_KW | SATISFY_KW | ASSERT_KW
            | ASSUME_KW | REQUIRE_KW | VERIFY_KW | FRAME_KW | RENDER_KW => self.adapter_usage(cp),
            NOT_KW
                if matches!(
                    self.nth(1),
                    PERFORM_KW
                        | EXHIBIT_KW
                        | EVENT_KW
                        | INCLUDE_KW
                        | SATISFY_KW
                        | ASSERT_KW
                        | ASSUME_KW
                        | REQUIRE_KW
                        | VERIFY_KW
                        | FRAME_KW
                ) =>
            {
                self.adapter_usage(cp)
            }
            // `#service def X { ... }` — definition with only user keywords
            DEF_KW => self.definition_or_usage(cp),
            // `#m;`: the keyword may be all a usage says of itself --
            // `ExtendedUsage = UnextendedUsagePrefix UsageExtensionKeyword+
            // Usage`, and nothing in `Usage` has to be written
            SEMICOLON | L_BRACE if self.tagged_member => self.definition_or_usage(cp),
            // bare `locale "en_US" /* ... */` comment element
            LOCALE_KW => {
                self.start_node_at(cp, COMMENT_ELEM);
                self.bump();
                self.expect(STRING);
                self.expect(COMMENT_BODY);
                self.finish_node();
            }
            SUBJECT_KW | ACTOR_KW | STAKEHOLDER_KW | OBJECTIVE_KW | RETURN_KW | VARIANT_KW
            | DEFAULT_KW => self.kw_usage(cp),
            // a message carries a payload, and only `definition_or_usage`
            // knows that, so `message m of x = v` must go the same way
            // `abstract message m of x = v` already does
            MESSAGE_KW => self.definition_or_usage(cp),
            // `ref b = P;` in a metadata body gives `b` its value as `b = P;`
            // does: `MetadataBodyUsage = 'ref'? ( ':>>' | 'redefines' )?
            // ownedRelationship += OwnedRedefinition ...`
            REF_KW if self.in_metadata_body && self.at_anonymous_usage_from(1) => {
                self.start_node_at(cp, USAGE);
                self.bump();
                self.start_node(REDEFINITION);
                self.type_ref();
                self.finish_node();
                self.usage_tail();
                self.finish_node();
            }
            k if k.is_modifier_kw() || k.is_def_kind_kw() => self.definition_or_usage(cp),
            // `:>> quantity = isq.L;` — a kind-less usage starting with a
            // feature specialization
            COLON_GT | COLON_GT_GT | COLON_COLON_GT | SPECIALIZES_KW | SUBSETS_KW
            | REDEFINES_KW | REFERENCES_KW | CROSSES_KW | FAT_ARROW | EQ | COLON_EQ => {
                self.start_node_at(cp, USAGE);
                self.usage_tail();
                self.finish_node();
            }
            // `x = 1;` in a metadata body gives a feature of the metadata
            // definition its value, as `:>> x = 1;` would
            _ if self.in_metadata_body && self.at_anonymous_usage() => {
                self.start_node_at(cp, USAGE);
                self.start_node(REDEFINITION);
                self.type_ref();
                self.finish_node();
                self.usage_tail();
                self.finish_node();
            }
            // `<r> red;` in an enumeration, `<a> b : T;` -- a kind-less
            // usage with a short name: `EnumeratedValue = 'enum'? Usage`
            LT if self.nth_is_name(1)
                && self.nth(2) == GT
                && (self.at_anonymous_usage_from(3)
                    || self.nth(3).specializes_a_feature()
                    || matches!(
                        self.nth(3),
                        SEMICOLON | L_BRACE | L_BRACKET | EQ | COLON_EQ | DEFAULT_KW
                    )) =>
            {
                self.start_node_at(cp, USAGE);
                self.opt_short_name();
                self.opt_name();
                self.element_tail();
                self.finish_node();
            }
            // `level = 3;` / `x : T;` — a kind-less (anonymous) usage
            _ if self.at_anonymous_usage() => {
                self.start_node_at(cp, USAGE);
                self.opt_name();
                self.element_tail();
                self.finish_node();
            }
            _ if self.at_expr_start() => {
                // `ResultExpressionMember` is of a `CalculationBody`, of
                // KerML's `FunctionBody` and of a case's: what a package
                // holds has no result
                if self.within == BodyOf::Package {
                    self.error("expected a member (definition, usage, package, import, ...): an expression is the result of what calculates, and a package has none");
                }
                self.start_node_at(cp, EXPR_STMT);
                self.expression();
                self.end_expression_statement();
                self.finish_node();
            }
            _ => self.error_and_bump(format!(
                "expected a member (definition, usage, package, import, ...), found {:?}",
                self.current()
            )),
        }
    }

    /// Whether the `[` here opens the multiplicity a `then` follows.
    fn counts_the_source_of_a_then(&self) -> bool {
        let mut tokens = self.tokens[self.pos..]
            .iter()
            .filter(|t| !t.kind.is_trivia())
            .skip_while(|t| !matches!(t.kind, R_BRACKET | SEMICOLON | L_BRACE | R_BRACE));
        tokens.next().is_some_and(|t| t.kind == R_BRACKET)
            && tokens.next().is_some_and(|t| t.kind == THEN_KW)
    }

    /// Whether the prefix keywords here lead a usage that adapts another:
    /// `perform`, `include` and the rest after them.
    fn adapts_after_prefixes(&self) -> bool {
        let mut at = 0;
        while self.nth(at).is_modifier_kw() {
            at += 1;
        }
        matches!(
            self.nth(at),
            PERFORM_KW
                | EXHIBIT_KW
                | EVENT_KW
                | INCLUDE_KW
                | SATISFY_KW
                | ASSERT_KW
                | ASSUME_KW
                | REQUIRE_KW
                | VERIFY_KW
                | FRAME_KW
        )
    }

    /// Whether the prefix keywords here lead a declaration: a kind
    /// keyword after them, or the name a kind-less usage declares.
    fn declares_after_prefixes(&self) -> bool {
        let mut at = 0;
        while self.nth(at).is_modifier_kw() {
            at += 1;
        }
        // `then abstract #M viewpoint v;`: the metadata in front of what
        // is declared comes after its other prefixes
        self.nth(at).is_def_kind_kw() || self.nth_is_name(at) || self.nth(at) == HASH
    }

    /// How many prefix keywords lead a statement here, where the word
    /// after them is one a statement begins with and not a kind keyword:
    /// none where they lead a declaration, which reads its own.
    fn statement_prefixes(&self) -> usize {
        let prefix = |kind: SyntaxKind| {
            matches!(
                kind,
                ABSTRACT_KW
                    | VARIATION_KW
                    | DERIVED_KW
                    | INDIVIDUAL_KW
                    | CONSTANT_KW
                    | REF_KW
                    | IN_KW
                    | OUT_KW
                    | INOUT_KW
                    | SNAPSHOT_KW
                    | TIMESLICE_KW
                    | END_KW
            )
        };
        let mut count = 0;
        while prefix(self.nth(count)) {
            count += 1;
        }
        if count == 0 {
            return 0;
        }
        // `abstract #M bind a = b;`: `UsagePrefix = UnextendedUsagePrefix
        // UsageExtensionKeyword*`, so a user's keywords come after these
        let mut at = count;
        while self.nth(at) == HASH && self.nth_starts_qualified(at + 1) {
            at += 2;
            while matches!(self.nth(at), COLON_COLON | DOT) {
                at += 2;
            }
        }
        let after = self.nth(at + 1);
        let names = self.nth_is_name(at + 1);
        let leads = match self.nth(at) {
            CONNECT_KW | ALLOCATE_KW => names || matches!(after, L_PAREN | L_BRACKET),
            BIND_KW | FIRST_KW => names || after == L_BRACKET,
            IF_KW | WHILE_KW => true,
            FOR_KW => names,
            MERGE_KW | DECIDE_KW | FORK_KW | JOIN_KW => {
                names || matches!(after, SEMICOLON | L_BRACE)
            }
            // `variation perform action a;` and `in event occurrence e;`
            // declare what they adapt, and a declaration reads its own
            // prefixes; it is the reference form that is a statement
            PERFORM_KW | EXHIBIT_KW | EVENT_KW | INCLUDE_KW | SATISFY_KW | ASSERT_KW
            | ASSUME_KW | REQUIRE_KW | VERIFY_KW | FRAME_KW => {
                // `ref assert not constraint c { ... }`: no declaration
                // has a `not`
                after == NOT_KW || names
            }
            _ => false,
        };
        match leads {
            true => count,
            false => 0,
        }
    }

    /// `standard? library? (package | namespace) Name? Body`
    fn package(&mut self, cp: Checkpoint) {
        self.start_node_at(cp, PACKAGE);
        // `LibraryPackage = ( isStandard ?= 'standard' ) 'library' ...`:
        // only a library is standard
        if self.eat(STANDARD_KW) && self.at(PACKAGE_KW) {
            self.error("expected `library` after `standard`: only a library package is standard");
        }
        // `standard library #M package L;`: `LibraryPackage = 'standard'?
        // 'library' ( ownedRelationship += PrefixMetadataMember )*
        // PackageDeclaration PackageBody`
        if self.eat(LIBRARY_KW) {
            self.opt_prefix_metadata();
        }
        // a `namespace` is no package: `NamespaceBodyElement` has no
        // `ElementFilterMember`
        let packaged = self.at(PACKAGE_KW);
        if !self.eat(PACKAGE_KW) && !self.eat(NAMESPACE_KW) {
            self.error(format!("expected `package`, found {:?}", self.current()));
        }
        self.opt_short_name();
        self.named = self.at_name();
        // `package for { }`, `package 1;`: the name may be left out, and
        // what stands in its place was taken for a word of the tail
        if self.current().is_keyword() && matches!(self.nth(1), SEMICOLON | L_BRACE) {
            self.keyword_as_name();
            self.named = true;
        } else if !self.named && self.at_expr_start() {
            self.no_name();
        } else {
            self.opt_name();
        }
        self.clauses = Clauses::Package;
        self.opens_body = match packaged {
            true => BodyOf::Package,
            false => BodyOf::Other,
        };
        self.element_tail();
        self.finish_node();
    }

    /// `import all? A::B(::* | ::**)? [filter]* Body`
    fn import(&mut self, cp: Checkpoint, node: SyntaxKind) {
        self.start_node_at(cp, node);
        self.bump();
        self.eat(ALL_KW);
        self.qualified_name(true);
        while self.at(L_BRACKET) {
            self.start_node(FILTER);
            self.bump();
            if !self.at(R_BRACKET) {
                self.expression();
            }
            self.expect(R_BRACKET);
            self.finish_node();
        }
        // `import SI::mm mm;` imports one name, and nothing follows it
        self.relationship_body();
        self.finish_node();
    }

    /// `alias <s>? Name for A::B ;`
    fn alias(&mut self, cp: Checkpoint) {
        self.start_node_at(cp, ALIAS);
        self.bump();
        self.opt_short_name();
        self.opt_name();
        self.expect(FOR_KW);
        // `AliasMember = MemberPrefix 'alias' ... 'for' memberElement =
        // [QualifiedName] RelationshipBody`: a qualified name, where
        // `alias A for b.c;` wrote a feature chain
        if let Some(dot) = self.chained(&[]) {
            self.error_at(
                &dot,
                "expected a qualified name: what an alias stands for is no feature chain",
            );
        }
        self.qualified_name_chain();
        self.relationship_body();
        self.finish_node();
    }

    /// The body an import or an alias ends with, which is all that
    /// follows what it names: `RelationshipBody = ';' | '{'
    /// RelationshipOwnedElement* '}'`.
    fn relationship_body(&mut self) {
        self.named = true;
        self.clauses = Clauses::Relationship;
        self.element_tail();
    }

    /// `doc Name? (locale "...")? /* ... */`
    fn documentation(&mut self, cp: Checkpoint) {
        self.start_node_at(cp, DOCUMENTATION);
        self.bump();
        self.opt_short_name();
        self.opt_name();
        if self.eat(LOCALE_KW) {
            self.expect(STRING);
        }
        self.expect(COMMENT_BODY);
        self.finish_node();
    }

    /// `comment Name? (about A, B)? (locale "...")? /* ... */`
    fn comment_elem(&mut self, cp: Checkpoint) {
        self.start_node_at(cp, COMMENT_ELEM);
        self.bump();
        self.opt_short_name();
        self.opt_name();
        if self.at(ABOUT_KW) {
            self.about_part();
        }
        if self.eat(LOCALE_KW) {
            self.expect(STRING);
        }
        self.expect(COMMENT_BODY);
        self.finish_node();
    }

    fn about_part(&mut self) {
        self.start_node(ABOUT);
        self.bump();
        self.type_ref();
        while self.eat(COMMA) {
            self.type_ref();
        }
        self.finish_node();
    }

    /// `rep Name? language "lang" /* ... */` (or bare `language "lang" /* */`)
    fn rep(&mut self, cp: Checkpoint) {
        self.start_node_at(cp, REP);
        if self.eat(REP_KW) {
            self.opt_short_name();
            self.opt_name();
            self.expect(LANGUAGE_KW);
        } else {
            self.bump(); // `language`
        }
        self.expect(STRING);
        self.expect(COMMENT_BODY);
        self.finish_node();
    }

    /// `filter expr ;`
    fn filter_member(&mut self, cp: Checkpoint) {
        // `ElementFilterMember` is a `PackageBodyElement` and, in SysML, a
        // member of a view's body; no other body lists it
        if matches!(self.within, BodyOf::Other | BodyOf::Structure) {
            self.error("a `filter` is a member of a package or of a view, and of nothing else");
        }
        self.start_node_at(cp, FILTER);
        self.bump();
        self.expression();
        self.expect(SEMICOLON);
        self.finish_node();
    }

    /// `@M about x; | @M { ... } | @@M ...`
    fn metadata_annotation(&mut self, cp: Checkpoint) {
        // `@m : M;` and `@<s> m : M;` declare the usage they write:
        // `MetadataUsage = UsageExtensionKeyword* ( '@' | 'metadata' )
        // MetadataUsageDeclaration ...`, and `MetadataUsageDeclaration = (
        // Identification ( ':' | 'typed' 'by' ) )? ownedRelationship +=
        // OwnedFeatureTyping`. The `@` says what `metadata` says, so the
        // declaration is read as that one is. Read as the annotation's
        // type, `m` was a name that resolved to nothing.
        let short = self.nth(1) == LT && self.nth_is_name(2) && self.nth(3) == GT;
        let at = if short { 4 } else { 1 };
        // SysML reserves no `typed`, so it comes as a name
        let typed = |n: usize| {
            matches!(self.nth(n), COLON | TYPED_KW)
                || (self.nth(n) == DEFINED_KW && self.nth(n + 1) == BY_KW)
                || (self.nth_is_word(n, "typed") && self.nth(n + 1) == BY_KW)
        };
        // and `@ : M;` declares one with no name, `Identification` being
        // either of its names or none
        if self.at(AT) && ((self.nth_is_name(at) && typed(at + 1)) || typed(at)) {
            self.start_node_at(cp, USAGE);
            self.bump();
            self.opt_short_name();
            self.opt_typing_name();
            self.named = true;
            self.metadata_tail();
            self.finish_node();
            return;
        }
        self.start_node_at(cp, METADATA_ANNOTATION);
        self.bump();
        if self.nth_starts_qualified(0) {
            self.qualified_name_chain();
            self.named = true;
        } else {
            self.error("expected the metadata definition the annotation is of");
        }
        self.metadata_tail();
        self.finish_node();
    }

    /// `connect a to b;`, `first a then b;`, `specialization s subtype ...`
    fn lead_stmt(&mut self, cp: Checkpoint, node: SyntaxKind) {
        self.start_node_at(cp, node);
        let led = self.current();
        self.bump();
        if self.at(led) {
            self.error_and_bump("this is written twice");
        }
        if matches!(led, ENTRY_KW | DO_KW | EXIT_KW) {
            self.acts(led);
        }
        self.names_no_chain(led);
        // `then;`, `connect;`, `accept;`: the word leads what it is about
        if matches!(
            led,
            THEN_KW | FIRST_KW | CONNECT_KW | BIND_KW | ALLOCATE_KW | ACCEPT_KW
        ) && matches!(self.current(), SEMICOLON | L_BRACE | R_BRACE | EOF)
        {
            let word = &self.text[self.tokens[self.pos - 1].range.clone()];
            self.error(format!("expected what follows `{word}`"));
        } else {
            // `connect a;`, `bind a;`, `dependency a;`: each relates two
            // sides -- `BinaryConnectorPart = ConnectorEndMember 'to'
            // ConnectorEndMember`, `'bind' ConnectorEndMember '='
            // ConnectorEndMember`, `Dependency = ... client ( ',' client )*
            // 'to' supplier ...` -- and one side alone is no statement
            let wants: Option<(&[SyntaxKind], &str)> = match led {
                CONNECT_KW | ALLOCATE_KW if !self.at(L_PAREN) => Some((&[TO_KW], "to")),
                DEPENDENCY_KW => Some((&[TO_KW], "to")),
                BIND_KW => Some((&[EQ], "=")),
                // and KerML's own: `subset a subsets b;`, `inverse a of
                // b;`, `disjoint a from b;`
                SUBTYPE_KW | SUBCLASSIFIER_KW => Some((&[COLON_GT, SPECIALIZES_KW], "specializes")),
                SUBSET_KW => Some((&[COLON_GT, SUBSETS_KW], "subsets")),
                REDEFINITION_KW => Some((&[COLON_GT_GT, REDEFINES_KW], "redefines")),
                TYPING_KW => Some((&[COLON, TYPED_KW], "typed by")),
                CONJUGATE_KW => Some((&[TILDE, CONJUGATES_KW], "conjugates")),
                DISJOINT_KW => Some((&[FROM_KW], "from")),
                INVERSE_KW => Some((&[OF_KW], "of")),
                FEATURING_KW => Some((&[BY_KW], "by")),
                _ => None,
            };
            if let Some((joints, spelled)) = wants {
                if !joints.iter().any(|joint| self.statement_has(*joint)) {
                    self.error(format!(
                        "expected `{spelled}` in this statement: it relates one side to another"
                    ));
                }
            }
        }
        self.opt_statement_name(led);
        if matches!(
            led,
            CONNECT_KW | BIND_KW | ALLOCATE_KW | DEPENDENCY_KW | FIRST_KW
        ) && !self.at(FROM_KW)
        {
            self.reserved_operand();
        }
        self.element_tail_from(led);
        self.finish_node();
    }

    /// Say that what follows `entry`, `do` or `exit` is nothing a state
    /// does there.
    ///
    /// `EntryActionMember = MemberPrefix kind = 'entry' ownedRelatedElement
    /// += StateActionUsage`, and `do` and `exit` alike, with
    /// `StateActionUsage = EmptyActionUsage ';' | StatePerformActionUsage |
    /// StateAcceptActionUsage | StateSendActionUsage |
    /// StateAssignmentActionUsage`: nothing and a `;`, the action
    /// performed -- `PerformActionUsageDeclaration = (
    /// OwnedReferenceSubsetting FeatureSpecializationPart? | 'action'
    /// UsageDeclaration ) ValuePart?`, a name or `action` -- or an
    /// `accept`, a `send` or an `assign`. The `do` of a transition is
    /// the same, `EffectBehaviorUsage = EmptyActionUsage |
    /// TransitionPerformActionUsage | ...`, with its `then` where the
    /// `;` would be. `entry state s;` and `do part p;` declared a state
    /// and a part in its place.
    ///
    /// `perform` is let through, though the declaration has no such
    /// word: `do perform p` is read as the action it names.
    fn acts(&mut self, led: SyntaxKind) {
        if self.at_name()
            || matches!(
                self.current(),
                SEMICOLON
                    | DOLLAR
                    | ACTION_KW
                    | ACCEPT_KW
                    | SEND_KW
                    | ASSIGN_KW
                    | PERFORM_KW
                    // a statement still being written says so itself
                    | R_BRACE
                    | EOF
            )
            || (led == DO_KW && self.at(THEN_KW))
        {
            return;
        }
        let word = match led {
            ENTRY_KW => "entry",
            EXIT_KW => "exit",
            _ => "do",
        };
        self.error(format!(
            "`{word}` is followed by the action it performs, by an `accept`, a `send` or an `assign`, or by nothing but `;`"
        ));
    }

    /// Say where a relationship written as a statement names what it
    /// relates with a feature chain, and the grammar has a qualified
    /// name: `Subclassification = ... 'subclassifier' subclassifier =
    /// [QualifiedName] SPECIALIZES superclassifier = [QualifiedName]`,
    /// `FeatureTyping = ... 'typing' typedFeature = [QualifiedName]
    /// TYPED_BY GeneralType`, `TypeFeaturing = 'featuring' (
    /// Identification 'of' )? featureOfType = [QualifiedName] 'by'
    /// featuringType = [QualifiedName]` and `Dependency = ... client +=
    /// [QualifiedName] ( ',' client += [QualifiedName] )* 'to' supplier +=
    /// [QualifiedName] ...`.
    ///
    /// The others may chain -- `SpecificType` and `GeneralType` are each
    /// `[QualifiedName] | OwnedFeatureChain`, and `Conjugation`,
    /// `Disjoining` and `FeatureInverting` write `FeatureChain` beside the
    /// name -- so `subset a.b subsets c.d;` stands, and so does what a
    /// `typing` is typed by.
    fn names_no_chain(&mut self, led: SyntaxKind) {
        let relates = match led {
            SPECIALIZATION_KW if self.statement_has(SUBCLASSIFIER_KW) => SUBCLASSIFIER_KW,
            SPECIALIZATION_KW if self.statement_has(TYPING_KW) => TYPING_KW,
            _ => led,
        };
        let (stops, what): (&[SyntaxKind], &str) = match relates {
            SUBCLASSIFIER_KW => (&[], "a classifier is no feature chain"),
            TYPING_KW => (
                &[COLON, TYPED_KW],
                "the feature a `typing` types is no feature chain",
            ),
            FEATURING_KW => (&[], "what `featuring` relates is no feature chain"),
            DEPENDENCY_KW => (&[], "what a dependency relates is no feature chain"),
            _ => return,
        };
        if let Some(dot) = self.chained(stops) {
            self.error_at(&dot, format!("expected a qualified name: {what}"));
        }
    }

    /// The name a relationship written as a statement of its own declares:
    /// `specialization Gen subtype A specializes B;`, `dependency Use from
    /// A to B;`. It is there only where the keyword that introduces what
    /// is related follows it -- `specialization subtype A ...` names
    /// nothing -- and read as a reference, it was a name that resolved to
    /// nothing and a relationship with no name.
    fn opt_statement_name(&mut self, led: SyntaxKind) {
        let relates = |kind: SyntaxKind| match led {
            SPECIALIZATION_KW => matches!(
                kind,
                SUBTYPE_KW | SUBCLASSIFIER_KW | SUBSET_KW | REDEFINITION_KW | TYPING_KW
            ),
            CONJUGATION_KW => kind == CONJUGATE_KW,
            DISJOINING_KW => kind == DISJOINT_KW,
            INVERTING_KW => kind == INVERSE_KW,
            FEATURING_KW => kind == OF_KW,
            DEPENDENCY_KW => kind == FROM_KW,
            _ => false,
        };
        if led == FOR_KW {
            // `for i in xs` and `for n : T in xs` declare the loop
            // variable: `ForVariableDeclarationMember = UsageDeclaration`
            // -- and `for <k> kk in xs`, a declaration having both names:
            // `UsageDeclaration = Identification FeatureSpecializationPart?`
            let short = self.at(LT) && self.nth_is_name(1) && self.nth(2) == GT;
            let at = if short { 3 } else { 0 };
            let names = self.nth_is_name(at)
                && (self.nth(at + 1).specializes_a_feature()
                    || matches!(self.nth(at + 1), IN_KW | L_BRACKET));
            if short && (names || self.nth(at) == IN_KW || self.nth(at).specializes_a_feature()) {
                self.opt_short_name();
                self.named = true;
            }
            if names {
                self.opt_name();
                self.named = true;
            }
            return;
        }
        self.opt_short_name();
        if self.at_name() && (relates(self.nth(1)) || led.is_control_node_kw()) {
            self.opt_name();
            self.named = true;
        }
    }

    /// `merge m;`, `then fork F { ... }`: the name after a control node's
    /// keyword is the one it declares -- `MergeNode = ControlNodePrefix
    /// 'merge' UsageDeclaration ActionBody` -- however the statement goes
    /// on.
    fn control_node(&mut self) -> bool {
        self.bump();
        self.opt_short_name();
        let named = self.at_name();
        self.opt_name();
        named
    }

    /// `transition <shortName>? Name? first a then b;`
    ///
    /// `TransitionUsage = 'transition' ( UsageDeclaration 'first' )? ...`
    /// puts the declaration before `first`, so a transition that reads its
    /// own name as a reference is a transition nothing can name -- the same
    /// trap `connection k connect a to b` sets.
    ///
    /// `follows` is what the member before it ended with, or the `{` of
    /// the body it is first in.
    fn transition(&mut self, cp: Checkpoint, follows: SyntaxKind) {
        self.start_node_at(cp, CONTROL_STMT);
        self.bump();
        // `TransitionUsage = 'transition' ( UsageDeclaration 'first' )?
        // ownedRelationship += FeatureChainMember ...  'then'
        // ownedRelationship += TransitionSuccessionMember ActionBody`
        // names the state it leaves before it says how. `transition if g
        // then a;` names none and is `TargetTransitionUsage = ... (
        // 'transition' ( 'accept' ... )? ( 'if' ... )? ( 'do' ... )? | ...
        // )? 'then' ...`, which leaves the state it is written after:
        // `StateBodyItem = ... ownedRelationship += BehaviorUsageMember (
        // ownedRelationship += TargetTransitionUsageMember )*`. First in a
        // body, or in a package, there is none to leave.
        let unnamed = match self.current() {
            THEN_KW | ACCEPT_KW | IF_KW | DO_KW => {
                self.within == BodyOf::Package || matches!(follows, L_BRACE | EOF)
            }
            kind => matches!(kind, SEMICOLON | L_BRACE),
        };
        if unnamed {
            self.error("expected the state the transition leaves: `transition` is followed by its source, or by its name and `first`");
        }
        self.opt_short_name();
        self.opt_decl_name();
        self.opens_on_ends = true;
        self.element_tail();
        self.finish_node();
    }

    /// `perform action a ...`, `assert not constraint ...`, `event x.y;`, ...
    fn adapter_usage(&mut self, cp: Checkpoint) {
        self.start_node_at(cp, USAGE);
        self.eat(NOT_KW); // `not satisfy r1 by p;`
        let led = self.current();
        let word = self.word();
        self.bump();
        if self.at(led) {
            self.error_and_bump("this is written twice");
        }
        self.eat(NOT_KW);
        // `assert not satisfy requirement r : R by p;`: the satisfaction
        // is what is asserted, and what follows `satisfy` is read as it
        // is with no `assert` before it -- `SatisfyRequirementUsage =
        // OccurrenceUsagePrefix 'assert' ( isNegated ?= 'not' )? 'satisfy'
        // ( OwnedReferenceSubsetting FeatureSpecializationPart? |
        // 'requirement' UsageDeclaration ) ...`
        if led == ASSERT_KW {
            self.eat(SATISFY_KW);
        }
        let before_keywords = self.pos;
        self.opt_prefix_metadata(); // `assume #goal constraint c;`
                                    // `assume #M c;` declares `c` as `assume #M constraint c;` does:
                                    // `RequirementConstraintUsage = ... | ( UsageExtensionKeyword*
                                    // 'constraint' | UsageExtensionKeyword+ ) ConstraintUsageDeclaration
                                    // ...`, and the same of `frame`, `verify` and `render`. Read as
                                    // what the usage refers to, the name it declared was lost.
        let extends = [ASSUME_KW, REQUIRE_KW, FRAME_KW, VERIFY_KW, RENDER_KW].contains(&led);
        let extended = self.pos != before_keywords && extends && (self.at_name() || self.at(LT));
        if extended {
            self.opt_short_name();
            let before = self.pos;
            self.opt_name();
            if self.at(L_PAREN) {
                self.param_list();
            }
            self.named = self.pos != before;
        } else if self.current().is_def_kind_kw() {
            let stateful = self.at(STATE_KW);
            self.def_kind_keywords();
            self.is_state = stateful;
            self.opt_short_name();
            // after a kind keyword the name is always the one declared --
            // `ActionUsageDeclaration`, `'requirement' UsageDeclaration` --
            // so whatever follows it says nothing about that: checked
            // against the tokens a declaration is known to go on with,
            // `exhibit state s parallel { ... }` lost its name to a
            // reference that resolved to nothing
            let before = self.pos;
            self.opt_name();
            if self.at(L_PAREN) {
                self.param_list();
            }
            self.named = self.pos != before;
        } else if self.at_expr_start() {
            self.plain_target = true;
            self.reference();
            self.plain_target = false;
            self.named = true;
            // `ExhibitStateUsage = OccurrenceUsagePrefix 'exhibit' (
            // OwnedReferenceSubsetting FeatureSpecializationPart? |
            // 'state' UsageDeclaration ) ValuePart? StateUsageBody`: the
            // state it names has the body of one it declares
            self.is_state = led == EXHIBIT_KW;
        } else {
            // `perform;` performs nothing: every one of these words
            // leads either the usage it names -- `ownedRelationship +=
            // OwnedReferenceSubsetting` -- or the one it declares
            self.error(format!(
                "expected what `{word}` names, or the usage it declares"
            ));
        }
        self.element_tail();
        self.finish_node();
    }

    /// A word the grammar puts before the user-defined keywords, written
    /// after one: `#E variation part`, `#E variant part`.
    fn word_after_tag(&mut self) {
        let word = &self.text[self.current_range()];
        let message = format!("`{word}` comes before a user-defined keyword: write it first");
        self.error(message);
    }

    /// `subject x : T;`, `return x;`, `variant part v;`, `render asTree;`
    fn kw_usage(&mut self, cp: Checkpoint) {
        self.start_node_at(cp, USAGE);
        if std::mem::take(&mut self.tagged_member) {
            self.word_after_tag();
        }
        let led = self.current();
        self.bump();
        // `variant w;` names a usage the model already has: `VariantReference
        // = OwnedReferenceSubsetting FeatureSpecialization* UsageBody`, and
        // only a kind keyword -- `variant part w;` -- declares one. Read as a
        // declaration, it made a second `w` that refers to nothing.
        // `return ref q;`, `variant individual i;`: the prefixes are the
        // declaration's own -- `ReturnParameterMember = MemberPrefix?
        // 'return' ownedRelatedElement += UsageElement`,
        // `VariantUsageMember = MemberPrefix? 'variant' ownedVariantUsage
        // = VariantUsageElement` -- as a kind keyword after the word
        // already is. Left to this statement, the name after them was a
        // reference, and what was declared had none.
        // `variant message m;` too: a message is read there alone
        // And a connector, which reads its ends as no other declaration
        // does: `return end binding all y of a = y references b;`
        let connects = |kind: SyntaxKind| {
            matches!(
                kind,
                BINDING_KW
                    | CONNECTOR_KW
                    | SUCCESSION_KW
                    | FLOW_KW
                    | CONNECTION_KW
                    | INTERFACE_KW
                    | ALLOCATION_KW
            )
        };
        let mut at = 0;
        while self.nth(at).is_modifier_kw() {
            at += 1;
        }
        if matches!(led, RETURN_KW | VARIANT_KW)
            && (self.at(MESSAGE_KW)
                || connects(self.nth(at))
                || (self.current().is_modifier_kw()
                    && !matches!(self.current(), END_KW | VARIANT_KW | MEMBER_KW)
                    && self.declares_after_prefixes()))
        {
            let nested = self.checkpoint();
            self.definition_or_usage(nested);
            self.finish_node();
            return;
        }
        // `variant bind w = v;` is a binding that is a variant, and so
        // with the other connectors a `VariantUsageElement` may be
        if led == VARIANT_KW
            && matches!(
                self.current(),
                BIND_KW | CONNECT_KW | ALLOCATE_KW | FIRST_KW
            )
        {
            let nested = self.checkpoint();
            let node = match self.current() {
                FIRST_KW => CONTROL_STMT,
                _ => CONNECTOR_STMT,
            };
            self.lead_stmt(nested, node);
            self.finish_node();
            return;
        }
        // `variant assert not constraint c { ... }`
        if led == VARIANT_KW && self.at(ASSERT_KW) && self.nth(1) == NOT_KW {
            let nested = self.checkpoint();
            self.adapter_usage(nested);
            self.finish_node();
            return;
        }
        if led == VARIANT_KW && self.at_name() {
            self.plain_target = true;
            self.reference();
            self.plain_target = false;
            self.named = true;
            self.element_tail();
            self.finish_node();
            return;
        }
        // `ActorUsage : PartUsage = 'actor' UsageExtensionKeyword* Usage`,
        // and the same shape for `subject`, `stakeholder`, `objective`,
        // `return` and `variant`: the keyword comes first and the
        // user-defined keywords the model declares come after it, so
        // `actor #safetyEngineer a;` is a member of a requirement.
        let tagged = self.at(HASH);
        self.opt_prefix_metadata();
        // `VariantUsageElement` is a full usage, so the kind comes before the
        // name: `variant part <'PC-2'> radar;`
        if matches!(led, RETURN_KW | VARIANT_KW) {
            while self.current().is_modifier_kw() {
                if tagged {
                    self.word_after_tag();
                }
                self.bump();
            }
            // `return end #M x;`: `FeaturePrefix = ( EndFeaturePrefix ...
            // ) PrefixMetadataMember*`, the metadata after the prefixes
            self.opt_prefix_metadata();
            if self.current().is_def_kind_kw() {
                self.def_kind_keywords();
                self.opt_prefix_metadata();
            }
        }
        self.opt_short_name();
        let before = self.pos;
        // a kind keyword here is the usage's kind: `return part : Engine;`
        if self.current().is_keyword()
            && !self.current().is_def_kind_kw()
            && self.keyword_declared()
        {
            self.keyword_as_name();
        } else {
            self.opt_decl_name();
        }
        self.named = self.pos != before;
        // `subject a-b;`, `actor x.y;`
        if !self.named
            && self.at_name()
            && (matches!(self.nth(1), COLON_COLON | DOT | ARROW)
                || binary_bp(self.nth(1)).is_some())
        {
            self.no_name();
        }
        // `return part x;`, `variant part v;`: the keyword leads a
        // declaration its kind keyword comes after
        self.element_tail_licensed(led, Licence::Next);
        self.finish_node();
    }

    /// Bump a definition/usage kind keyword sequence (`part`, `use case`,
    /// `assoc struct`, `succession flow`, ...).
    fn def_kind_keywords(&mut self) {
        while self.current().is_def_kind_kw() {
            let k = self.current();
            self.carries_payload |= matches!(k, FLOW_KW | MESSAGE_KW);
            self.bump();
            // `'use' 'case'`: there is no usage or definition called `use`
            if k == USE_KW && !self.eat(CASE_KW) {
                self.error("expected `case` after `use`");
            }
            if self.at(k) {
                self.error_and_bump("this is already said of the declaration");
            }
            if !matches!(k, ASSOC_KW | SUCCESSION_KW) {
                break;
            }
        }
    }

    /// Definitions and usages share modifiers and kind keywords; `def` (or a
    /// KerML classifier kind) decides definition vs usage.
    fn opt_prefix_metadata(&mut self) {
        while self.at(HASH) && self.nth_starts_qualified(1) {
            self.start_node(PREFIX_METADATA);
            self.bump();
            self.qualified_name_chain();
            self.finish_node();
        }
    }

    /// A declaration may lead straight into another one -- `end x feature y
    /// : T` -- so this recurses through `element_tail` without ever passing
    /// through `member`, and needs its own share of the depth budget.
    fn definition_or_usage(&mut self, cp: Checkpoint) {
        let outer = self.depth;
        if self.deepen() {
            self.definition_or_usage_inner(cp);
        }
        self.depth = outer;
    }

    fn definition_or_usage_inner(&mut self, cp: Checkpoint) {
        let effect = std::mem::take(&mut self.declaring_effect);
        let handed = std::mem::take(&mut self.handed_body);
        let mut ended = false;
        let mut prefixed = false;
        let mut written: Vec<SyntaxKind> = Vec::new();
        let mut prefixes: Vec<(SyntaxKind, std::ops::Range<usize>)> = Vec::new();
        let mut tagged = std::mem::take(&mut self.tagged_member);
        // Where the cross feature an `end` carries stops, once one of its
        // own prefixes has been read after the `end`
        let mut crossed: Option<Checkpoint> = None;
        // and where the last `ref` after it stood, which with no kind
        // after it is the kind: `end constant ref r;` is `ReferenceUsage =
        // EndUsagePrefix 'ref' Usage`, its cross feature `constant`
        let mut referred: Option<(Checkpoint, Option<Checkpoint>)> = None;
        loop {
            if self.current().is_modifier_kw() {
                let here = self.current();
                prefixes.push((here, self.current_range()));
                // `UsagePrefix = UnextendedUsagePrefix UsageExtensionKeyword*`, and
                // KerML's `FeaturePrefix` puts its `PrefixMetadataMember`s last too
                if tagged {
                    self.word_after_tag();
                }
                ended |= here == END_KW;
                prefixed = true;
                let direction = |k: SyntaxKind| matches!(k, IN_KW | OUT_KW | INOUT_KW);
                if written.contains(&here) {
                    self.error_and_bump("this is already said of the declaration");
                    continue;
                }
                if direction(here) && written.iter().any(|&k| direction(k)) {
                    self.error_and_bump("a feature has one direction, and it is already given");
                    continue;
                }
                written.push(here);
                if ended && here == REF_KW && self.dialect == crate::Dialect::SysML {
                    referred = Some((self.checkpoint(), crossed));
                }
                self.bump();
                if ended && self.crosses(here) {
                    crossed = Some(self.checkpoint());
                }
            } else if self.at(HASH) && self.nth_starts_qualified(1) {
                tagged = true;
                self.opt_prefix_metadata();
            } else {
                break;
            }
        }
        // `end abstract flow f ...`, `end in var all y expr e;`: what
        // stands between the `end` and the kind keyword is the cross
        // feature -- `FeaturePrefix = ( EndFeaturePrefix ( ownedRelationship
        // += OwnedCrossFeatureMember )? | BasicFeaturePrefix ) ...` and
        // `OwnedCrossFeature = BasicFeaturePrefix FeatureDeclaration` --
        // and not the end's, which may be none of derived, abstract,
        // composite or a portion. Where it is only prefixes, the kind
        // follows them here; with a declaration, the tail reads it.
        let kind_follows = self.current().is_def_kind_kw() || self.at(MESSAGE_KW);
        let split = match referred {
            _ if kind_follows => crossed,
            // the `ref` was the last prefix, and some went before it
            Some((at, Some(_))) if !self.current().is_modifier_kw() && !self.kind_ahead() => {
                Some(at)
            }
            _ => None,
        };
        if let Some(at) = split {
            self.start_node_at(cp, USAGE);
            self.declaring_effect = effect;
            self.handed_body = handed;
            self.definition_or_usage(at);
            self.finish_node();
            return;
        }
        // `abstract message messages : M ...` — message declarations after
        // modifiers behave like a usage kind
        self.carries_payload = self.at(MESSAGE_KW);
        let carries = self.carries_payload;
        if self.eat(MESSAGE_KW) && self.at(MESSAGE_KW) {
            self.error_and_bump("this is already said of the declaration");
        }
        let is_classifier = matches!(
            self.current(),
            TYPE_KW
                | CLASSIFIER_KW
                | CLASS_KW
                | DATATYPE_KW
                | STRUCT_KW
                | ASSOC_KW
                | BEHAVIOR_KW
                | FUNCTION_KW
                | PREDICATE_KW
                | INTERACTION_KW
                | METACLASS_KW
        );
        // `MetadataUsageDeclaration = ( Identification ( ':' | 'typed'
        // 'by' ) )? OwnedFeatureTyping` -- what follows the keyword is
        // the metadata definition, not a name, unless a name is spelled
        // out in front of it. `metadata Classified { ... }` says what
        // `@Classified { ... }` says.
        let is_metadata = self.at(METADATA_KW);
        let is_connector = self.at(CONNECTOR_KW);
        let kinded = self.current().is_def_kind_kw();
        let kind_kw = self.current();
        // `succession flow` is one kind, and an occurrence's
        let flows = kind_kw == SUCCESSION_KW && self.nth(1) == FLOW_KW;
        self.def_kind_keywords();
        let node = if self.at(DEF_KW) || is_classifier {
            DEFINITION
        } else {
            USAGE
        };
        self.start_node_at(cp, node);
        self.prefixes_in_order(&prefixes);
        // `AttributeUsage = UsagePrefix 'attribute' Usage`, and the same
        // `UsagePrefix` before `enum`, before `( 'binding' UsageDeclaration
        // )? 'bind'` and before `( 'succession' UsageDeclaration )? 'first'`;
        // `MetadataUsage = UsageExtensionKeyword* ( '@' | 'metadata' ) ...`
        // has less still. `individual` and the portion kinds are of
        // `OccurrenceUsagePrefix = BasicUsagePrefix ( isIndividual ?=
        // 'individual' )? ( portionKind = PortionKind ... )? ...`, which
        // every other kind of usage opens with -- and with no kind at
        // all they are a usage of their own, `IndividualUsage` or
        // `PortionUsage`.
        if node == USAGE
            && !flows
            && matches!(
                kind_kw,
                ATTRIBUTE_KW | ENUM_KW | BINDING_KW | SUCCESSION_KW | METADATA_KW
            )
        {
            for (prefix, range) in &prefixes {
                if matches!(prefix, INDIVIDUAL_KW | SNAPSHOT_KW | TIMESLICE_KW) {
                    let word = &self.text[range.clone()];
                    self.error_at(
                        range,
                        format!("`{word}` is said of an occurrence, and this is none"),
                    );
                }
            }
        }
        if node == DEFINITION {
            // `BasicDefinitionPrefix = isAbstract ?= 'abstract' | isVariation
            // ?= 'variation'`, with `individual` besides where the
            // definition is of occurrences (`OccurrenceDefinitionPrefix`,
            // and `individual def Wheel_1 :> Wheel;` with no kind at all);
            // `EnumerationDefinition = DefinitionExtensionKeyword* 'enum'
            // 'def'` has none, and KerML's `TypePrefix` only `abstract`.
            // Every other prefix is a usage's -- `in part def A;`, `ref
            // derived constant end part def A;` -- and was read and
            // dropped, or kept as a flag no definition has.
            for (prefix, range) in &prefixes {
                let allowed = match kind_kw {
                    ENUM_KW => false,
                    _ if is_classifier => *prefix == ABSTRACT_KW,
                    METADATA_KW => *prefix == ABSTRACT_KW,
                    ATTRIBUTE_KW | PORT_KW => matches!(prefix, ABSTRACT_KW | VARIATION_KW),
                    _ => matches!(prefix, ABSTRACT_KW | VARIATION_KW | INDIVIDUAL_KW),
                };
                if !allowed {
                    let word = &self.text[range.clone()];
                    self.error_at(
                        range,
                        format!("`{word}` is not said of this definition: a prefix like it belongs to a usage"),
                    );
                }
            }
        }
        // `ExtendedDefinition = BasicDefinitionPrefix?
        // DefinitionExtensionKeyword+ 'def' Definition` and
        // `IndividualDefinition = BasicDefinitionPrefix? 'individual' ...
        // 'def' Definition` are the two that name no kind of their own
        if kind_kw == DEF_KW
            && !tagged
            && prefixes.iter().all(|(prefix, _)| *prefix != INDIVIDUAL_KW)
        {
            self.error("a definition says what kind it is of: expected `part`, `action` or another kind before `def`");
        }
        if self.at(DEF_KW) && (carries || matches!(kind_kw, BINDING_KW | SUCCESSION_KW)) {
            self.error("there is no definition of this kind: it is a usage");
        }
        self.eat(DEF_KW);
        // `struct all Curve` -- KerML's sufficiency marker, which SysML
        // reserves the word for and has no use of here: `part def all;` was
        // a definition with no name
        if self.dialect == crate::Dialect::KerML {
            self.eat(ALL_KW);
        }
        // `inv false x { ... }` negates the invariant: `Invariant =
        // FeaturePrefix 'inv' ( 'true' | isNegated ?= 'false' )?
        // FeatureDeclaration? ...`, before the name it declares
        if kind_kw == INV_KW && matches!(self.current(), TRUE_KW | FALSE_KW) {
            self.bump();
            // `inv true all i`: `FeatureDeclaration = ( isSufficient ?=
            // 'all' )? ...` comes after it
            self.eat(ALL_KW);
        }
        self.opt_prefix_metadata();
        self.opt_short_name();
        let before = self.pos;
        // what a nameless definition may go straight on to:
        // `DefinitionDeclaration = Identification? SubclassificationPart?`,
        // and KerML's `TypeRelationshipPart`s after it
        let relates = matches!(
            self.current(),
            SPECIALIZES_KW
                | CONJUGATES_KW
                | DISJOINT_KW
                | UNIONS_KW
                | INTERSECTS_KW
                | DIFFERENCES_KW
        ) && (self.nth_starts_qualified(1) || self.nth(1) == FROM_KW);
        if node == DEFINITION {
            // `def` has been read, and a definition's name is the only
            // thing that belongs after it
            // `state def parallel { ... }`: `StateDefBody = ';' | (
            // isParallel ?= 'parallel' )? '{' ...`
            let parallel = kind_kw == STATE_KW && self.at(PARALLEL_KW) && self.nth(1) == L_BRACE;
            if self.current().is_keyword() && !relates && !parallel {
                self.keyword_as_name();
            } else {
                self.opt_name();
            }
        } else if is_metadata {
            self.opt_typing_name();
        } else {
            // usages: only take a name the next token confirms, so that
            // `flow p1.torque to p2.torque;` keeps `p1.torque` an expression
            // `end <s> attribute :>> b;` -- after the cross feature, the
            // kind of the end
            if self.current().is_keyword()
                && !(ended && !kinded && self.current().is_def_kind_kw())
                && self.keyword_declared()
            {
                self.keyword_as_name();
            } else if !(self.carries_payload && self.ends_with_no_from(0)
                // `connector d ::> x to a;`: with no `from`, the name is
                // that of the first end
                // and `binding x ::> a = b;`, `succession x ::> a then b;`
                // likewise
                || matches!(self.nth(1), COLON_COLON_GT | REFERENCES_KW)
                    && match kind_kw {
                        CONNECTOR_KW => self.statement_has(TO_KW) && !self.statement_has(FROM_KW),
                        _ if self.dialect == crate::Dialect::SysML => false,
                        BINDING_KW => self.statement_has(EQ) && !self.statement_has(OF_KW),
                        SUCCESSION_KW => {
                            self.statement_has(THEN_KW) && !self.statement_has(FIRST_KW)
                        }
                        _ => false,
                    })
            {
                self.declaring_effect = effect;
                self.declaring_end = ended;
                self.opt_decl_name();
                self.declaring_effect = false;
                self.declaring_end = false;
            }
        }
        // `MultiplicitySubset = 'multiplicity' Identification Subsets
        // TypeBody` and `MultiplicityRange = 'multiplicity' Identification
        // MultiplicityBounds TypeBody`: no prefix, and between the name
        // and the body the bounds or the one multiplicity subsetted --
        // `Subsets = SUBSETS ownedRelationship += OwnedSubsetting` -- and
        // nothing more. `multiplicity m;`, `multiplicity m : T;` and
        // `multiplicity m [1] :> n;` each read as a feature would.
        if kind_kw == MULTIPLICITY_KW && node == USAGE {
            for (_, range) in &prefixes {
                let word = &self.text[range.clone()];
                self.error_at(
                    range,
                    format!(
                        "`{word}` is not said of a multiplicity, which is declared with no prefix"
                    ),
                );
            }
            if !self.declares_a_multiplicity() {
                self.error("a multiplicity gives its bounds or the one multiplicity it subsets, and nothing else: `multiplicity m [1];`, `multiplicity m subsets n;`");
            }
        }
        // Only what connects may open on the features it connects --
        // `flow a.b to c.d`, `succession a then b`, `binding x = y`;
        // anything else has a name there or nothing, and `part 123;` or
        // `part x :: A;` read as a usage with a stray expression after it
        let connects = matches!(
            kind_kw,
            FLOW_KW
                | SUCCESSION_KW
                | BINDING_KW
                | CONNECTOR_KW
                | CONNECTION_KW
                | INTERFACE_KW
                | ALLOCATION_KW
        );
        // Some words that start an expression also belong straight after
        // the kind keyword of a nameless declaration: `action if c { }`
        // (`ActionNodeUsageDeclaration = 'action' UsageDeclaration?`
        // before an `IfNode`), `inv false { ... }` (`'inv' ( 'true' |
        // 'false' )?`) and `type ~ A;` (`ConjugationPart`). A name the
        // next token did not confirm is only wrong here when a path goes
        // on from it; `part x` still being typed has its own error.
        let belongs = match self.current() {
            IF_KW | TILDE => true,
            IDENT | UNRESTRICTED_NAME => {
                !matches!(
                    self.nth(1),
                    // `part x-y;` is a name of no kind
                    COLON_COLON | DOT | DOT_QUESTION | ARROW | HASH | QUESTION
                ) && binary_bp(self.nth(1)).is_none()
            }
            _ => false,
        };
        if self.pos == before
            && !is_metadata
            // `ref x-y;` is one with no kind, and `abstract message a to
            // b` opens on its ends
            && (kind_kw.is_def_kind_kw()
                || node == DEFINITION
                || (prefixed && !carries && self.at_name()))
            && !connects
            && self.at_expr_start()
            && !self.at(L_PAREN)
            && !belongs
        {
            self.no_name();
        }
        // `feature by;`, `part of;`, `feature for;`: a reserved word where
        // only a name or a clause of the declaration can stand. The tail
        // takes such words as the joints of a statement, so the feature
        // came out with no name and nothing was said -- and `feature
        // for;` came out a `ForLoopActionUsage`. An action is left out:
        // `action for i in xs { }` is a node named by nothing, and
        // what connects opens on its ends.
        if self.pos == before
            && node == USAGE
            && kinded
            && !connects
            && !is_metadata
            && kind_kw != ACTION_KW
            && !ended
            && matches!(
                self.current(),
                BY_KW
                    | ELSE_KW
                    | FIRST_KW
                    | FOR_KW
                    | FROM_KW
                    | LANGUAGE_KW
                    | OF_KW
                    | THEN_KW
                    | TO_KW
                    | SUBTYPE_KW
                    | SUBSET_KW
                    | TYPING_KW
                    | REDEFINITION_KW
                    | SPECIALIZATION_KW
                    | SUBCLASSIFIER_KW
            )
        {
            self.keyword_as_name();
        }
        let unnamed = self.pos == before && self.at(L_BRACKET);
        // `end [*] ref cause : Situation;` writes a cross multiplicity
        // between the `end` and the declaration of the end, as `end [1]
        // part x : T;` does: `EndUsagePrefix = 'end'
        // OwnedCrossMultiplicityMember? ...`. With no kind keyword after
        // it the declaration went on as the end's own, and its name was
        // read as a reference to nothing.
        if ended && !kinded && node == USAGE && unnamed {
            self.multiplicity();
            // only the run of prefixes straight up to the name: `end [1] in
            // ordered part bead` names its end after a kind keyword, which
            // reads the way it always has
            let mut ahead = 0;
            while self.nth(ahead).is_modifier_kw() {
                ahead += 1;
            }
            if ahead > 0 && self.nth_is_name(ahead) {
                let nested = self.checkpoint();
                self.definition_or_usage(nested);
                self.finish_node();
                return;
            }
            self.opt_decl_name();
        }
        // and so does SysML's `interface (a.p, b.p);`
        let lists_ends = is_connector || kind_kw == INTERFACE_KW && node == USAGE;
        if self.at(L_PAREN) && lists_ends {
            // KerML's `connector c (a, b, c);` lists the ends it connects
            self.connector_ends();
        } else if self.at(L_PAREN) {
            self.param_list();
        }
        let stops = std::mem::replace(&mut self.stops_at_then, effect);
        self.named = self.pos != before;
        self.handed_body = handed;
        self.clauses = match node {
            DEFINITION if is_classifier => Clauses::Classifier,
            DEFINITION => Clauses::Definition,
            _ if matches!(
                kind_kw,
                PART_KW
                    | ATTRIBUTE_KW
                    | ITEM_KW
                    | PORT_KW
                    | ENUM_KW
                    | OCCURRENCE_KW
                    | STATE_KW
                    | CALC_KW
                    | CONSTRAINT_KW
                    | REQUIREMENT_KW
                    | CONCERN_KW
                    | CASE_KW
                    | ANALYSIS_KW
                    | VERIFICATION_KW
                    | USE_KW
                    | VIEW_KW
                    | VIEWPOINT_KW
                    | RENDERING_KW
                    | FEATURE_KW
                    | STEP_KW
                    | EXPR_KW
                    | BOOL_KW
                    | INV_KW
            ) =>
            {
                Clauses::Usage
            }
            _ => Clauses::Any,
        };
        self.is_state = kind_kw == STATE_KW;
        self.opens_on_ends = connects || carries;
        self.lists_ends_after = is_connector;
        self.opens_body = match kind_kw {
            VIEW_KW => BodyOf::View,
            PART_KW | ITEM_KW | ATTRIBUTE_KW | PORT_KW => BodyOf::Structure,
            _ => BodyOf::Other,
        };
        if is_metadata && node == USAGE {
            self.metadata_tail();
        } else if ended && !kinded {
            // `end x [1..*] feature y : T;` goes on to declare the end's
            // feature, which is what lets a kind keyword follow
            self.element_tail_licensed(EOF, Licence::Crossing);
        } else if ended {
            self.element_tail_licensed(EOF, Licence::Throughout);
        } else if prefixed && !kinded {
            // `in event occurrence e;`, `variation perform action a;`:
            // the modifiers lead a declaration their kind keyword comes
            // after, by way of the word that adapts it
            self.element_tail_licensed(EOF, Licence::Next);
        } else {
            self.element_tail();
        }
        self.stops_at_then = stops;
        self.carries_payload = false;
        self.finish_node();
    }

    /// Whether a flow or a message, `n` tokens on, opens on the first of its
    /// ends and not on a name: `flow a to b`, `message a.e to b.f`.
    ///
    /// `FlowDeclaration = UsageDeclaration ValuePart? ( 'of' ... )? ( 'from'
    /// FlowEndMember 'to' FlowEndMember )? | FlowEndMember 'to'
    /// FlowEndMember`, and `MessageDeclaration` the same: what is declared
    /// stands only in front of a `from`, so a name with a `to` after it is
    /// an end. Read as the name, it left the flow with one end.
    fn ends_with_no_from(&self, n: usize) -> bool {
        let mut at = match self.nth(n) {
            DOLLAR => n + 2,
            _ => n,
        };
        while self.nth_is_name(at) && matches!(self.nth(at + 1), COLON_COLON | DOT) {
            at += 2;
        }
        self.nth_is_name(at) && self.nth(at + 1) == TO_KW
    }

    /// Say that what is written where a declaration has its name is none.
    fn no_name(&mut self) {
        let word = &self.text[self.current_range()];
        let message = if self.at_name() && matches!(self.nth(1), COLON_COLON | DOT) {
            format!("expected the name it declares: `{word}` goes on into a path, and a declared name is one name")
        } else if self.at_name() {
            let joint = self.tokens[self.pos..]
                .iter()
                .filter(|t| !t.kind.is_trivia())
                .nth(1)
                .map_or("", |t| &self.text[t.range.clone()]);
            format!("expected the name it declares: `{word}` is followed by `{joint}`, and a name with that in it is written in single quotes")
        } else {
            format!("expected the name it declares, found `{word}`")
        };
        self.error(message);
    }

    /// Whether what follows the name of a `multiplicity` is all its
    /// declaration may be: `[ ... ]` or `subsets` and one feature, and
    /// then the body.
    fn declares_a_multiplicity(&self) -> bool {
        let mut kinds = self.tokens[self.pos..]
            .iter()
            .filter(|t| !t.kind.is_trivia())
            .map(|t| t.kind)
            .peekable();
        let is_name = |kind: Option<SyntaxKind>| matches!(kind, Some(IDENT | UNRESTRICTED_NAME));
        match kinds.next() {
            Some(L_BRACKET) => {
                if !kinds.any(|kind| kind == R_BRACKET) {
                    return false;
                }
            }
            Some(COLON_GT | SUBSETS_KW) => {
                if kinds.peek() == Some(&DOLLAR) {
                    kinds.next();
                    if kinds.next() != Some(COLON_COLON) {
                        return false;
                    }
                }
                if !is_name(kinds.next()) {
                    return false;
                }
                while matches!(kinds.peek(), Some(COLON_COLON | DOT)) {
                    kinds.next();
                    if !is_name(kinds.next()) {
                        return false;
                    }
                }
            }
            _ => return false,
        }
        matches!(kinds.next(), Some(SEMICOLON | L_BRACE))
    }

    /// Everything after the lead-in of a declaration or statement, up to and
    /// including the body (`;` or `{ ... }`). Tolerant by design: feature
    /// specializations, multiplicities, values, statement continuation
    /// keywords and expressions may appear in any order.
    fn element_tail(&mut self) {
        self.element_tail_from(EOF);
    }

    /// [`element_tail`], told which keyword the statement's lead-in
    /// consumed. Only a flow keyword matters: a nameless declaration
    /// written after `then` is the action the succession runs into,
    /// where the same shape after `do` is the statement's own body.
    fn element_tail_from(&mut self, led: SyntaxKind) {
        let licence = match led {
            // `for i in xs { ... }`: the `in` is the statement's own
            FOR_KW => Licence::Throughout,
            _ => Licence::No,
        };
        self.element_tail_licensed(led, licence);
    }

    /// [`element_tail_from`], told whether what leads the statement lets
    /// a kind keyword follow.
    ///
    /// Whether the statement was a loop that ended with its body is kept
    /// for the member after it, an `until` being read as one.
    fn element_tail_licensed(&mut self, led: SyntaxKind, licence: Licence) {
        let around = std::mem::replace(&mut self.in_loop, matches!(led, WHILE_KW | LOOP_KW));
        self.element_tail_read(led, licence);
        // `then action aLoop while c { ... }` is a loop declared by the
        // statement it ends, and has said so already
        self.ended_a_loop = (self.in_loop || self.ended_a_loop) && self.previous() == R_BRACE;
        self.in_loop = around;
    }

    fn element_tail_read(&mut self, led: SyntaxKind, licence: Licence) {
        // What the last turn of the loop dispatched on, starting from
        // the lead-in, so `then action { ... }` reads alike whether the
        // `then` opened the statement or came part-way through it.
        let mut previous = led;
        let handed = std::mem::take(&mut self.handed_body);
        let clauses = std::mem::take(&mut self.clauses);
        let is_state = std::mem::take(&mut self.is_state);
        let opens_on_ends = std::mem::take(&mut self.opens_on_ends);
        let lists_ends_after = std::mem::take(&mut self.lists_ends_after);
        // and that they have been: what comes after is no second list
        let mut ended_ends = false;
        // whether the statement sends, whose `to` and `via` are handed
        // expressions: `send x via p to q.r#(1)`
        let mut sends = led == SEND_KW;
        let mut assigns = led == ASSIGN_KW;
        // whether a `bind` has come: `end bind a = d ::> b;` binds as `bind
        // a = d ::> b;` does, whatever stands before the word
        let mut binds = led == BIND_KW;
        // whether a transition has come to what it does on the way
        let mut effects = false;
        // `if c action t { }` and `while c action b { }` hand the node its
        // body as a declaration: `ActionBodyParameter = ( 'action'
        // UsageDeclaration? )? '{' ActionBodyItem* '}'`, once, after what
        // the node asks
        let mut hands = matches!(led, IF_KW | WHILE_KW);
        if led == ACCEPT_KW {
            let before = self.pos;
            self.opt_accepted_type();
            self.named |= self.pos != before;
        }
        // Whether a kind keyword may come next. Only a few words declare
        // something part-way through a statement -- `then action b`, `do
        // action D`, `end x [1] feature y` -- with any modifiers between
        // (`then event occurrence e`). Anywhere else a kind keyword is the
        // next declaration, and this one was left without its `;`: `part
        // def A` then `part a : A;` on the next line read as one
        // declaration owning the other, with no error, and the formatter
        // then joined the two lines into one.
        let opens = |kind: SyntaxKind| {
            matches!(
                kind,
                THEN_KW | ELSE_KW | FIRST_KW | DO_KW | ENTRY_KW | EXIT_KW | LOOP_KW
            )
        };
        // and what may stand between that word and the kind keyword
        let keeps = |kind: SyntaxKind| {
            kind.is_def_kind_kw()
                || kind.is_modifier_kw()
                || kind.is_visibility_kw()
                // `then [1] occurrence c;`: the multiplicity of the end
                // the succession runs from stands between the `then` and
                // what it declares -- `SourceEnd = ( ownedRelationship +=
                // OwnedMultiplicity )?`
                || kind == L_BRACKET
                || matches!(
                    kind,
                    PERFORM_KW
                        | EXHIBIT_KW
                        | EVENT_KW
                        | INCLUDE_KW
                        | SATISFY_KW
                        | ASSERT_KW
                        | ASSUME_KW
                        | REQUIRE_KW
                        | VERIFY_KW
                        | FRAME_KW
                )
        };
        let crossing = licence == Licence::Crossing;
        let mut throughout = matches!(licence, Licence::Throughout | Licence::Crossing);
        let mut licensed = licence != Licence::No || opens(led);
        // Whether what was read last ends an operand -- a name, a type, a
        // value, a multiplicity -- that another may not follow until some
        // word joins them: `part x y;`, `part x : A B;`, `part x = 1 2;`
        // and `part x [1] [2];` say nothing a model can mean.
        let mut operand = std::mem::take(&mut self.named);
        let mut counted = false;
        let mut multiplied = false;
        // What a declaration says once: its value and each of `ordered`
        // and `nonunique`. A word that joins a second
        // operand -- `connect a to b`, `first a then b` -- starts afresh.
        let mut given: Vec<SyntaxKind> = Vec::new();
        // Whether the declaration has said what it specializes,
        // conjugates or is otherwise related to.
        let mut related = false;
        loop {
            let here = self.current();
            binds |= here == BIND_KW;
            self.in_loop |= matches!(here, WHILE_KW | LOOP_KW);
            // `ClassifierDeclaration = ( isSufficient ?= 'all' )?
            // Identification ( ownedRelationship += OwnedMultiplicity )? (
            // SuperclassingPart | ConjugationPart )? TypeRelationshipPart*`,
            // and `TypeDeclaration` the same: the multiplicity comes
            // straight after the name. `class C :> D [1];` wrote it where
            // a feature writes its own.
            if here == L_BRACKET && related && clauses == Clauses::Classifier {
                self.error("the multiplicity of a classifier stands before what it specializes, not after it");
            }
            related |= here.specializes_a_feature()
                || matches!(
                    here,
                    SPECIALIZES_KW
                        | CONJUGATES_KW
                        | TILDE
                        | DISJOINT_KW
                        | UNIONS_KW
                        | INTERSECTS_KW
                        | DIFFERENCES_KW
                );
            // `SubclassificationPart = SPECIALIZES ownedRelationship +=
            // OwnedSubclassification ( ',' ... )*` with
            // `OwnedSubclassification = superClassifier = [QualifiedName]`:
            // a definition specializes definitions, and `part def A :>
            // b.c;` named a feature chain
            if clauses == Clauses::Definition && matches!(here, COLON_GT | SPECIALIZES_KW) {
                if let Some(dot) = self.chained(&[]) {
                    self.error_at(
                        &dot,
                        "expected a qualified name: what a definition specializes is no feature chain",
                    );
                }
            }
            // no keyword of a statement is written twice in a row, and
            // no comma: `send send x`, `via via p`, `a, , b`
            // -- save the words that each lead an operand of their own:
            // `redefines a redefines b`, `unions A unions B`
            let leads_operand = matches!(
                here,
                TYPED_KW
                    | DEFINED_KW
                    | SPECIALIZES_KW
                    | SUBSETS_KW
                    | CROSSES_KW
                    | FAT_ARROW
                    | REDEFINES_KW
                    | REFERENCES_KW
                    | CHAINS_KW
                    | UNIONS_KW
                    | INTERSECTS_KW
                    | DIFFERENCES_KW
                    | DISJOINT_KW
                    | INVERSE_KW
                    | FEATURED_KW
                    | CONJUGATES_KW
                    | ABOUT_KW
            );
            if here == previous && !leads_operand && (here.is_keyword() || here == COMMA) {
                self.error_and_bump("this is written twice");
                continue;
            }
            let once = match here {
                // not its typing: `feature f : A : B;` is typed by both,
                // `FeatureSpecialization+` being any of `Typings`,
                // `Subsettings`, ... in any number
                EQ | COLON_EQ | DEFAULT_KW => Some(EQ),
                ORDERED_KW | NONUNIQUE_KW => Some(here),
                _ => None,
            };
            if let Some(once) = once {
                if given.contains(&once) {
                    self.error(match once {
                        EQ => "the declaration is already given a value",
                        _ => "this is already said of the declaration",
                    });
                }
                given.push(once);
            } else if matches!(
                here,
                OF_KW | FROM_KW | TO_KW | VIA_KW | THEN_KW | ELSE_KW | FIRST_KW | DO_KW | BY_KW
                    | ACCEPT_KW | SEND_KW | ASSIGN_KW | CONNECT_KW | BIND_KW | ALLOCATE_KW
                    | FOR_KW | AT_KW | AFTER_KW | WHEN_KW | IF_KW | COMMA | L_PAREN
                    // KerML may type a feature again after another of
                    // its relationships: `feature x1 subsets g typed by
                    // A subsets f typed by B`
                    | COLON_GT | SPECIALIZES_KW | SUBSETS_KW | CROSSES_KW | FAT_ARROW | COLON_GT_GT
                    | REDEFINES_KW | COLON_COLON_GT | REFERENCES_KW
            ) {
                given.clear();
            }
            // each thing a statement relates has a count of its own:
            // `connect [1] a to [1] b`, `binding [1] a = [1] b`
            multiplied &= !matches!(
                here,
                OF_KW
                    | FROM_KW
                    | TO_KW
                    | VIA_KW
                    | THEN_KW
                    | ELSE_KW
                    | FIRST_KW
                    | DO_KW
                    | BY_KW
                    | ACCEPT_KW
                    | SEND_KW
                    | ASSIGN_KW
                    | CONNECT_KW
                    | BIND_KW
                    | ALLOCATE_KW
                    | FOR_KW
                    | COMMA
                    | L_PAREN
                    | EQ
                    | COLON_EQ
                    | DEFAULT_KW
            );
            let was_operand = std::mem::replace(
                &mut operand,
                matches!(
                    here,
                    COLON
                        | TYPED_KW
                        | DEFINED_KW
                        | COLON_GT
                        | SPECIALIZES_KW
                        | SUBSETS_KW
                        | CROSSES_KW
                        | FAT_ARROW
                        | COLON_GT_GT
                        | REDEFINES_KW
                        | COLON_COLON_GT
                        | REFERENCES_KW
                        | EQ
                        | COLON_EQ
                        | DEFAULT_KW
                        | CHAINS_KW
                        | UNIONS_KW
                        | INTERSECTS_KW
                        | DIFFERENCES_KW
                        | DISJOINT_KW
                        | INVERSE_KW
                        | FEATURED_KW
                        | CONJUGATES_KW
                        | CONJUGATE_KW
                        | TILDE
                        | ABOUT_KW
                ),
            );
            if let Some(message) = clauses.forbids(here) {
                self.error(message);
            }
            // `MultiplicityPart = OwnedMultiplicity | OwnedMultiplicity? (
            // isOrdered ?= 'ordered' ... )`: the bounds come first
            if here == L_BRACKET && (given.contains(&ORDERED_KW) || given.contains(&NONUNIQUE_KW)) {
                self.error(
                    "a multiplicity stands before `ordered` and `nonunique`, not after them",
                );
            }
            // `part def A` and `perform b;` on the next line: the word is
            // the next member's, as a kind keyword is -- save where it stands for the name: `part accept;` is one
            // declaration, and the word is said to be reserved
            let for_a_name = previous == EOF && !was_operand && !self.nth_is_name(1);
            if clauses.ends_before(here) && !for_a_name && !(here == THEN_KW && self.stops_at_then)
            {
                let word = self.word();
                self.error(format!(
                    "expected `;` or `{{` before `{word}`: the declaration before it is not ended"
                ));
                return;
            }
            let was_counted = std::mem::replace(&mut counted, here == L_BRACKET);
            let after_flow = matches!(previous, THEN_KW | ELSE_KW | FIRST_KW);
            let after_connect = matches!(previous, CONNECT_KW | ALLOCATE_KW);
            let after_do = previous == DO_KW;
            let acts = matches!(previous, ENTRY_KW | DO_KW | EXIT_KW);
            // whether an operand read now is the name of something this
            // statement relates, and no value
            let refers = match previous {
                OF_KW | FROM_KW | BY_KW | FIRST_KW | THEN_KW | ELSE_KW | CONNECT_KW | BIND_KW
                | ALLOCATE_KW | DEPENDENCY_KW | ENTRY_KW | DO_KW | EXIT_KW | SUBTYPE_KW
                | SUBCLASSIFIER_KW | SUBSET_KW | REDEFINITION_KW | TYPING_KW | FEATURING_KW => true,
                TO_KW => !sends,
                COMMA => led == DEPENDENCY_KW,
                EOF => opens_on_ends,
                _ => false,
            };
            sends |= here == SEND_KW;
            // `AssignmentNodeDeclaration = ... 'assign'
            // AssignmentTargetMember FeatureChainMember ':='
            // NodeParameterMember`
            if assigns && matches!(here, EQ | DEFAULT_KW) {
                self.error("an assignment is written with `:=`");
            }
            assigns = here == ASSIGN_KW || (assigns && here != COLON_EQ);
            previous = here;
            let may_declare = throughout || licensed;
            licensed = opens(here) || (licensed && keeps(here));
            match here {
                // `do action D then S2;` -- the `then` is the transition's
                THEN_KW if self.stops_at_then => return,
                SEMICOLON => {
                    self.start_node(BODY);
                    self.bump();
                    self.finish_node();
                    return;
                }
                L_BRACE => {
                    self.body();
                    // `if c { ... } else { ... }` carries on past its
                    // first body; nothing else in the language does --
                    // and a body handed to an `if` leaves its `else` to it
                    if self.at(ELSE_KW) && !handed {
                        // `else if d { ... }` hands the branch an `if` of
                        // its own -- `ActionBodyParameterMember |
                        // IfNodeParameterMember` -- and read on in this
                        // statement its condition was a loose expression
                        // and its body a second `else`
                        if self.nth(1) == IF_KW {
                            self.bump(); // `else`
                            let cp = self.checkpoint();
                            self.if_member(cp);
                            return;
                        }
                        continue;
                    }
                    // `do send s to p { ... } then b;`: the body is of what
                    // the transition does -- `TransitionSendActionUsage =
                    // SendNodeDeclaration ( '{' ActionBodyItem* '}' )?`
                    if effects && self.at(THEN_KW) {
                        effects = false;
                        operand = false;
                        continue;
                    }
                    return;
                }
                EOF | R_BRACE => {
                    self.error("expected `;` or `{`");
                    return;
                }
                COLON | TYPED_KW | DEFINED_KW => self.typing_part(),
                COLON_GT | SPECIALIZES_KW | SUBSETS_KW | CROSSES_KW | FAT_ARROW => {
                    self.relationship_part(SUBSETTING)
                }
                COLON_GT_GT | REDEFINES_KW => self.relationship_part(REDEFINITION),
                COLON_COLON_GT | REFERENCES_KW => self.relationship_part(REFERENCES),
                CHAINS_KW | UNIONS_KW | INTERSECTS_KW | DIFFERENCES_KW | DISJOINT_KW
                | INVERSE_KW | FEATURED_KW | CONJUGATES_KW | CONJUGATE_KW | TILDE => self
                    .kerml_relation_part(matches!(
                        led,
                        DISJOINING_KW | INVERTING_KW | FEATURING_KW
                    )),
                // `FeatureSpecializationPart = FeatureSpecialization+
                // MultiplicityPart? FeatureSpecialization* | MultiplicityPart
                // FeatureSpecialization*`: one, on either side of what it
                // specializes, as in `part x [1] : T [2];` it is not
                L_BRACKET if was_counted || multiplied => {
                    self.error("a multiplicity is already given");
                    self.multiplicity();
                }
                L_BRACKET => {
                    multiplied = true;
                    self.multiplicity();
                }
                // `bind a = e ::> b;`: the end after the `=` names itself
                EQ if (opens_on_ends || binds)
                    && self.nth_is_name(1)
                    && matches!(self.nth(2), COLON_COLON_GT | REFERENCES_KW) =>
                {
                    self.bump();
                    operand = false;
                }
                EQ | COLON_EQ | DEFAULT_KW => self.value_part(),
                ABOUT_KW => self.about_part(),
                // `( cause1 ::> causer1, ... )` is a parameter list;
                // `for n in (1, 2, 3)` is an expression
                // `connect ([1] w.a, [1] w.b, [2] w.c)` lists the ends
                L_PAREN
                    if after_connect && (self.at_param_list() || self.lists_connector_ends()) =>
                {
                    self.connector_ends()
                }
                L_PAREN if lists_ends_after && !ended_ends => {
                    ended_ends = true;
                    self.connector_ends()
                }
                L_PAREN if self.at_param_list() => self.param_list(),
                L_PAREN => self.expression(),
                // statement continuation keywords and misc glue
                // `flow f of Fuel from a to b` carries a payload; KerML's
                // `binding b of a = c` names a connector end with the same
                // keyword, and the `=` after it is what tells them apart
                // KerML also writes `binding instant[n] of [0..1] a = ...`,
                // where what follows `of` is a multiplicity rather than the
                // payload's type
                // and `binding b of x ::> a = c;` an end that names itself
                // `inverting i inverse a of b;` and `featuring f of g by T;`
                // relate the feature after `of`, and carry no payload
                OF_KW
                    if (self.nth_starts_qualified(1)
                        && (self.carries_payload
                            || !matches!(self.nth(2), COLON_COLON_GT | REFERENCES_KW))
                        || (self.carries_payload
                            && (matches!(self.nth(1), L_BRACKET | LT)
                                || self.nth(1).specializes_a_feature())))
                        && !matches!(led, INVERTING_KW | INVERSE_KW | FEATURING_KW) =>
                {
                    self.payload_part();
                    operand = true;
                }
                // `accept S;` waits for an `S`: `PayloadFeature = ... |
                // OwnedFeatureTyping OwnedMultiplicity?`. A lone name is the
                // type, since naming the payload takes the `:` (or a value)
                // that `accept s : S` writes after it. Read as a name, the
                // payload was called `S` and typed by nothing.
                ACCEPT_KW => {
                    self.bump();
                    let before = self.pos;
                    self.opt_accepted_type();
                    operand = self.pos != before;
                }
                // `end x bind a = b;`: the `x` is the cross feature of an
                // end that is a binding -- `BindingConnectorAsUsage =
                // UsagePrefix ( 'binding' UsageDeclaration )? 'bind' ...`,
                // where `UsagePrefix` may be `'end' OwnedCrossFeatureMember`
                // -- and so of the other connectors written by their word
                BIND_KW | CONNECT_KW | ALLOCATE_KW | FIRST_KW
                    if crossing && self.dialect == crate::Dialect::SysML =>
                {
                    let nested = self.checkpoint();
                    let node = match here {
                        FIRST_KW => CONTROL_STMT,
                        _ => CONNECTOR_STMT,
                    };
                    self.lead_stmt(nested, node);
                    return;
                }
                // `first a then;`, `flow a to;`, `connection c connect;`:
                // each of these words is there to have something follow
                // it, and a statement that stopped at one related one
                // thing or none
                OF_KW | FROM_KW | TO_KW | VIA_KW | THEN_KW | FIRST_KW | BY_KW | CONNECT_KW
                | BIND_KW | ALLOCATE_KW => {
                    let word = self.word();
                    self.bump();
                    if matches!(self.current(), SEMICOLON | L_BRACE | R_BRACE | EOF) {
                        self.error(format!("expected what follows `{word}`"));
                    } else if !(matches!(here, VIA_KW | THEN_KW) || (here == TO_KW && sends))
                        && self.reserved_operand()
                    {
                        operand = true;
                    }
                }
                // `StateUsage = ... 'state' ... ( isParallel ?= 'parallel'
                // )? StateUsageBody`, and `StateDefinition` the same: only
                // a state is
                PARALLEL_KW => {
                    if !is_state {
                        self.error("`parallel` is said of a state, and this is none");
                    }
                    self.bump();
                }
                // the `do` of a transition, held to what `entry` and
                // `exit` are: `EffectBehaviorMember = 'do' ...
                // ownedRelatedElement += EffectBehaviorUsage`
                DO_KW => {
                    self.bump();
                    self.acts(DO_KW);
                    effects = true;
                }
                ELSE_KW | AT_KW | AFTER_KW | WHEN_KW | UNTIL_KW | ASSIGN_KW | SEND_KW
                | TERMINATE_KW | LOOP_KW | ORDERED_KW | NONUNIQUE_KW | SUBTYPE_KW | SUBSET_KW
                | REDEFINITION_KW | TYPING_KW | SPECIALIZATION_KW | SUBCLASSIFIER_KW
                | LANGUAGE_KW => self.bump(),
                // `dependency a, b to c, d;` lists its clients and its
                // suppliers; every other list is read by the clause that
                // holds it, so a comma that reaches here follows the
                // last thing a statement may name -- `private import A,
                // Q;`, `alias X for A::B, A::C;` -- and what came after
                // it went unread without a word
                COMMA if led == DEPENDENCY_KW => self.bump(),
                COMMA => self.error_and_bump(
                    "unexpected `,`: what is written here is one thing, and no list",
                ),
                // `feature x = a ? b else c;`: `ConditionalExpression = 'if'
                // ArgumentMember '?' ArgumentExpressionMember 'else'
                // ArgumentExpressionMember`, and without the `if` the two
                // branches were dropped and `x` was given `a`
                QUESTION => self.error_and_bump(
                    "unexpected `?`: a conditional expression is written `if c ? a else b`",
                ),
                // `action w while c action b { }`: a loop named before what
                // it asks is handed its body like one that is not --
                // `WhileLoopNode = ActionNodePrefix ( 'while'
                // ExpressionParameterMember | 'loop' ) ActionBodyParameterMember`
                WHILE_KW => {
                    self.bump();
                    hands = true;
                }
                k if k.is_control_node_kw() => operand = self.control_node(),
                // `action f for i in xs { ... }` declares its loop variable
                // as the statement form does
                FOR_KW => {
                    self.bump();
                    self.opt_statement_name(FOR_KW);
                    // the loop variable is this tail's operand, and left
                    // in the flag it would be taken by the first member
                    // of the body: `action f for i in xs { first a then
                    // b; }` read `a` as following a name
                    operand = std::mem::take(&mut self.named);
                    // `for i : T in xs`: the `in` is the loop's own
                    throughout = true;
                }
                // `then timeslice bob { ... }` declares the portion the
                // flow runs into, and the name after the portion kind is
                // its own, as it is when no `then` leads
                TIMESLICE_KW | SNAPSHOT_KW if after_flow => {
                    // `then snapshot part b;`: a kind after the portion
                    // keyword makes that the prefix of a usage of its own,
                    // `PartUsage = OccurrenceUsagePrefix 'part' Usage` with
                    // `OccurrenceUsagePrefix = ... ( portionKind =
                    // PortionKind )? UsageExtensionKeyword*`. Read as the
                    // portion itself, it was one with no name beside a
                    // `part b` that was no snapshot.
                    if self.nth(1).is_def_kind_kw() || self.nth(1) == HASH {
                        let nested = self.checkpoint();
                        self.definition_or_usage(nested);
                        return;
                    }
                    self.bump();
                    let before = self.pos;
                    self.opt_decl_name();
                    operand = self.pos != before;
                }
                // `then message m of T` declares the message the flow
                // runs into, before what it carries
                // -- and `then message a.b to c.d` one that declares no name
                MESSAGE_KW if after_flow && self.ends_with_no_from(1) => {
                    let nested = self.checkpoint();
                    self.definition_or_usage(nested);
                    return;
                }
                MESSAGE_KW => {
                    self.bump();
                    let before = self.pos;
                    self.opt_decl_name();
                    operand = self.pos != before;
                }
                // `then event o.e[1];`, `then perform body;`, `then include
                // u { ... }`: the step the flow runs into, declared the way
                // the same words declare it as a member -- `then action a`
                // already is. Read as loose words of the statement, what
                // the step adapts was never looked up, and `then perform
                // nope;` passed.
                PERFORM_KW | EXHIBIT_KW | EVENT_KW | INCLUDE_KW | SATISFY_KW | ASSERT_KW
                | ASSUME_KW | REQUIRE_KW | VERIFY_KW | FRAME_KW => {
                    if after_flow {
                        let nested = self.checkpoint();
                        self.adapter_usage(nested);
                        return;
                    }
                    self.bump();
                }
                // `then private part u;`: the visibility is of the member
                // the statement declares -- `ActionNodeMember = MemberPrefix
                // ownedRelatedElement += ActionNode`, and the succession a
                // `then` writes has none to give
                k if k.is_visibility_kw()
                    && after_flow
                    && (self.nth(1).is_def_kind_kw() || self.nth(1).is_modifier_kw()) =>
                {
                    let nested = self.checkpoint();
                    self.bump();
                    self.definition_or_usage(nested);
                    return;
                }
                k if k.is_visibility_kw() => {
                    self.error_and_bump("a visibility stands before the member it is of")
                }
                // `connect [1] lugNutPort ::> wheel.lugNutPort to ...` — a
                // named connector end; parse just the name and its
                // reference so `to`/`from` stay with the enclosing statement
                _ if self.at_name() && matches!(self.nth(1), COLON_COLON_GT | REFERENCES_KW) => {
                    if was_operand {
                        self.error("a connector end names itself before what it references, and nothing joins it to what comes before");
                    }
                    self.start_node(USAGE);
                    self.opt_name();
                    self.relationship_part(REFERENCES);
                    self.finish_node();
                    operand = true;
                }
                // `end [0..1] #M feature x : X;` — a prefix metadata
                // annotation may follow the multiplicity, since
                // `FeaturePrefix` puts the `PrefixMetadataMember`s after
                // the cross feature an `end` may carry. What it
                // annotates is the feature the declaration goes on to
                // name, so it opens the nested declaration rather than
                // being read as part of the one already open.
                HASH if self.nth_starts_qualified(1) && may_declare => {
                    let nested = self.checkpoint();
                    self.definition_or_usage(nested);
                    return;
                }
                // `end x [1..*] feature y : T redefines z;` — a nested
                // feature declaration ends the enclosing element, and so
                // does the nameless `then action { ... }`, which declares
                // the action the succession runs into
                // `end <a> a ref;`: the `ref` is the kind of the end
                REF_KW if crossing => {
                    let nested = self.checkpoint();
                    self.definition_or_usage(nested);
                    return;
                }
                k if may_declare
                    && k.is_def_kind_kw()
                    && (crossing
                        || self.nth_is_name(1)
                        || (after_flow && matches!(self.nth(1), L_BRACE | LT))
                        // `end a succession flow f from x to y;`
                        || (k == SUCCESSION_KW && self.nth(1) == FLOW_KW)
                        // `accept s do action { ... } then b;`: the
                        // action a transition performs
                        || (after_do && led != DO_KW && k == ACTION_KW && self.nth(1) == L_BRACE)
                        // `end a step all b`: KerML's `isSufficient ?=
                        // 'all'` opens a declaration
                        || self.nth(1) == ALL_KW
                        // `entry action : Act;`: `'action' UsageDeclaration`,
                        // whose name is as optional as any usage's. Read as
                        // clauses of the statement, its type was dropped.
                        || (acts
                            && k == ACTION_KW
                            && (matches!(self.nth(1), COLON | TYPED_KW | DEFINED_KW | L_BRACKET)
                                || self.nth(1).specializes_a_feature()))) =>
                {
                    let nested = self.checkpoint();
                    self.declaring_effect = after_do;
                    self.definition_or_usage(nested);
                    if after_do && self.at(THEN_KW) {
                        continue;
                    }
                    return;
                }
                ACTION_KW
                    if hands && was_operand && (self.nth_is_name(1) || self.nth(1) == L_BRACE) =>
                {
                    hands = false;
                    let nested = self.checkpoint();
                    self.handed_body = true;
                    self.definition_or_usage(nested);
                    // the `until` after a loop's body closes it as a
                    // statement of its own, as after `loop action b { }`
                    if self.at(ELSE_KW) {
                        continue;
                    }
                    return;
                }
                // `then ref part q;`, `then abstract part r;`, `then
                // individual d;`: the prefixes are the declaration's own --
                // `( SourceSuccessionMember )? OccurrenceUsageMember`, and
                // the succession before it has none. Left to this
                // statement, `ref` and `abstract` were said of the
                // succession, and a usage with no kind keyword after them
                // was not declared at all.
                // `then in individual include u;`: the prefixes of the step
                // the flow runs into, before the word that adapts it
                k if after_flow && k.is_modifier_kw() && self.adapts_after_prefixes() => {
                    let nested = self.checkpoint();
                    while self.current().is_modifier_kw() {
                        self.bump();
                    }
                    self.adapter_usage(nested);
                    return;
                }
                k if after_flow
                    && k.is_modifier_kw()
                    && !matches!(k, SNAPSHOT_KW | TIMESLICE_KW | END_KW | VARIANT_KW)
                    && self.declares_after_prefixes() =>
                {
                    let nested = self.checkpoint();
                    self.definition_or_usage(nested);
                    return;
                }
                k if may_declare && (k.is_def_kind_kw() || k.is_modifier_kw()) => self.bump(),
                // the next declaration, where this one should have ended:
                // said here, and left for the body to read as its own
                k if k.is_def_kind_kw() || k.is_modifier_kw() => {
                    let word = self.tokens[self.pos..]
                        .iter()
                        .find(|t| !t.kind.is_trivia())
                        .map_or("", |t| &self.text[t.range.clone()]);
                    self.error(format!(
                        "expected `;` or `{{` before `{word}`: the declaration before it is not ended"
                    ));
                    return;
                }
                // `if` guards a transition: `accept S if ready then on`
                _ if self.at_expr_start() && was_operand && !matches!(here, L_PAREN | IF_KW) => {
                    let word = self.tokens[self.pos..]
                        .iter()
                        .find(|t| !t.kind.is_trivia())
                        .map_or("", |t| &self.text[t.range.clone()]);
                    self.error(format!(
                        "unexpected `{word}`: nothing joins it to what comes before"
                    ));
                    self.expression();
                    operand = true;
                }
                _ if self.at_expr_start() => {
                    self.guard = here == IF_KW;
                    // `action i if c action t { } else action e { }`: an
                    // `if` named before what it asks is handed its
                    // branches as one that leads the statement is --
                    // `IfNode = ActionNodePrefix 'if'
                    // ExpressionParameterMember ActionBodyParameterMember`
                    hands |= here == IF_KW;
                    match refers && here != IF_KW {
                        true => self.reference(),
                        false => self.expression(),
                    }
                    operand = true;
                }
                _ => self.error_and_bump(format!(
                    "unexpected token {:?} in declaration",
                    self.current()
                )),
            }
        }
    }

    /// `if c then a else b;` and `if c { ... } else { ... }` are one action
    /// usage -- `IfNode : IfActionUsage = ... 'if' ExpressionParameterMember
    /// ActionBodyParameterMember ( 'else' ActionBodyParameterMember )?` --
    /// while `if c ? t else f` is the conditional expression.
    ///
    /// The `?` is what tells them apart and it only turns up after the
    /// condition, so the node is wrapped once the condition has been read.
    fn if_member(&mut self, cp: Checkpoint) {
        self.bump(); // `if`
        self.expression();
        if self.at(QUESTION) {
            self.bump();
            self.expression();
            if self.eat(ELSE_KW) {
                self.expression();
            } else {
                self.error("expected `else`: a conditional expression gives both values");
            }
            self.start_node_at(cp, COND_EXPR);
            self.finish_node();
            self.start_node_at(cp, EXPR_STMT);
            self.end_expression_statement();
            self.finish_node();
            return;
        }
        if self.dialect == crate::Dialect::KerML {
            self.error("expected `?`: KerML has the conditional expression `if c ? a else b`, and no `if` statement");
        }
        self.start_node_at(cp, CONTROL_STMT);
        // `if f f.image then shoot;`: the condition is one expression
        self.named = true;
        self.element_tail_from(IF_KW);
        self.finish_node();
    }

    /// What ends an expression written as a member: a `;`, or the end
    /// of the body it is the result of. Anything else -- `speed speed :
    /// T;`, `{ a.b b.c < 1 }`, `xs->forAll forAll { ... }` -- runs two
    /// members together.
    fn end_expression_statement(&mut self) {
        if self.eat(SEMICOLON) || matches!(self.current(), R_BRACE | EOF) {
            return;
        }
        if self.at(L_BRACE) {
            // read as a body all the same, so what it holds is not
            // taken for members of the one around it
            self.error("an expression has no body: expected `;`");
            self.body();
            return;
        }
        self.error("expected `;` after the expression");
    }

    /// `{ member* }`
    fn body(&mut self) {
        self.start_node(BODY);
        self.bump();
        let outer = self.in_metadata_body;
        self.in_metadata_body = std::mem::take(&mut self.opens_metadata_body);
        let stops = std::mem::take(&mut self.stops_at_then);
        let params = std::mem::take(&mut self.in_params);
        let opened = std::mem::take(&mut self.opens_body);
        let around = std::mem::replace(&mut self.within, opened);
        while !matches!(self.current(), R_BRACE | EOF) {
            self.member();
        }
        // a loop that ends a body is not what the body's owner ends with
        self.ended_a_loop = false;
        self.within = around;
        self.in_params = params;
        self.stops_at_then = stops;
        self.in_metadata_body = outer;
        self.expect(R_BRACE);
        self.finish_node();
    }

    /// The rest of a kind-less usage, whose body is a metadata body when
    /// it is itself written in one.
    fn usage_tail(&mut self) {
        if self.in_metadata_body {
            self.metadata_tail();
        } else {
            self.element_tail();
        }
    }

    /// Read the rest of an element whose body, if it has one, is the body
    /// of a metadata usage.
    fn metadata_tail(&mut self) {
        self.opens_metadata_body = true;
        // a usage in a metadata body, which ends as this does, says more
        if self.clauses == Clauses::Any && !self.in_metadata_body {
            self.clauses = Clauses::Metadata;
        }
        self.element_tail();
        self.opens_metadata_body = false;
    }

    /// A comma continues a type-reference list only when what follows looks
    /// like another plain reference — `(in x : X, out y : Y)` must leave
    /// the comma to the parameter list. Outside a parameter list nothing
    /// but the list can own it: `part t : A, B :> h, k;` is typed by both
    /// and subsets both, `FeatureSpecialization+` being clauses that each
    /// hold a list, and read as ending at the comma the declaration lost
    /// `B` and said nothing.
    ///
    /// A value may follow the last of them: `attribute <H> henry :
    /// PermeanceUnit, InductanceUnit = Wb/A` types the attribute by two
    /// units and then says what it is. Read as a declaration the comma
    /// belonged to, `henry` was typed by the first alone.
    fn continues_ref_list(&self) -> bool {
        let declares = matches!(
            self.nth(2),
            COLON | COLON_GT | COLON_GT_GT | COLON_COLON_GT | COLON_EQ | DEFAULT_KW
        );
        self.at(COMMA)
            && (self.nth_starts_qualified(1) || self.nth(1) == TILDE)
            // only the symbols: `subsets step, usage subsets M::items`
            // continues the list and then opens another clause, which a
            // keyword here would have read as a declaration of `usage`
            && (self.in_params == 0 || !declares)
    }

    /// `: T, U` / `typed by T` / `defined by T`
    fn typing_part(&mut self) {
        self.start_node(TYPING);
        if self.eat(TYPED_KW) || self.eat(DEFINED_KW) {
            self.expect(BY_KW);
        } else {
            self.bump(); // `:`
        }
        self.type_ref();
        while self.continues_ref_list() {
            self.bump();
            self.type_ref();
        }
        self.finish_node();
    }

    /// `(:> | specializes | subsets | crosses | :>> | redefines | ::> | references) T, U`
    fn relationship_part(&mut self, kind: SyntaxKind) {
        self.start_node(kind);
        self.bump();
        self.type_ref();
        // `References = REFERENCES OwnedReferenceSubsetting` names one
        // feature and no list: in `connect (a ::> w.a, b references w.b)`
        // the comma ends the connector end, and taken as a second target
        // it swallowed the next end's name
        while kind != REFERENCES && self.continues_ref_list() {
            self.bump();
            self.type_ref();
        }
        self.finish_node();
    }

    /// `of Fuel` / `of fuelCommand : FuelCommand` -- what a flow, a
    /// succession flow or a message carries.
    ///
    /// The payload may be written either way: `PayloadFeature =
    /// Identification PayloadFeatureSpecializationPart ValuePart? | ...
    /// ownedRelationship += OwnedFeatureTyping ...`, so a bare name after
    /// `of` is the payload's *type* unless what follows declares it.
    ///
    /// KerML writes `binding ab of a = b` with the same keyword, where
    /// what follows `of` is a connector end; the `=` after it is what
    /// tells the two apart, so the node is only wrapped once that is known.
    fn payload_part(&mut self) {
        let cp = self.checkpoint();
        self.bump(); // `of`
                     // `of CallGiveItems[1]` is the shorthand with a multiplicity on
                     // it, not a payload named `CallGiveItems`: a declaration must say
                     // what the payload specializes -- or, in a flow, give it a value,
                     // which is `PayloadFeature = Identification ValuePart`.
                     // `of <s> p : T` and `of : T`: `PayloadFeature = Identification?
                     // PayloadFeatureSpecializationPart ValuePart? | ...`
        let short = self.at(LT);
        let declared = short
            || self.current().specializes_a_feature()
            || self.nth(1).specializes_a_feature()
            || (self.carries_payload && matches!(self.nth(1), EQ | COLON_EQ | DEFAULT_KW));
        if self.at(L_BRACKET) {
            // `flow f of [1] Fuel from a to b` counts the payload before
            // it types it: `PayloadFeature = ... | ownedRelationship +=
            // OwnedMultiplicity ownedRelationship += OwnedFeatureTyping`
            self.multiplicity();
            if self.nth_starts_qualified(0) {
                self.start_node(TYPING);
                self.type_ref();
                self.finish_node();
            }
            // and `of [1] :> a = b` specializes it, and gives it a value:
            // `PayloadFeatureSpecializationPart = ... | MultiplicityPart
            // FeatureSpecialization+`, then `ValuePart?`
            else if matches!(
                self.current(),
                COLON_GT
                    | SPECIALIZES_KW
                    | SUBSETS_KW
                    | CROSSES_KW
                    | FAT_ARROW
                    | COLON_GT_GT
                    | REDEFINES_KW
                    | COLON_COLON_GT
                    | REFERENCES_KW
            ) {
                self.payload_specialization();
            }
        } else if declared {
            self.opt_short_name();
            self.opt_name();
            self.payload_specialization();
        } else {
            let typing = self.checkpoint();
            self.type_ref();
            if self.at(EQ) && !self.carries_payload {
                return; // a KerML connector end, not a payload
            }
            self.start_node_at(typing, TYPING);
            self.finish_node();
            // `flow f of CallGiveItems[1]` -- the multiplicity counts the
            // payload, not the flow
            if self.at(L_BRACKET) {
                self.multiplicity();
            }
        }
        self.start_node_at(cp, PAYLOAD);
        self.finish_node();
    }

    /// What a payload says of itself after its name or its multiplicity:
    /// its typings, specializations, multiplicity and value.
    fn payload_specialization(&mut self) {
        loop {
            match self.current() {
                COLON | TYPED_KW | DEFINED_KW => self.typing_part(),
                COLON_GT | SPECIALIZES_KW | SUBSETS_KW | CROSSES_KW | FAT_ARROW => {
                    self.relationship_part(SUBSETTING)
                }
                COLON_GT_GT | REDEFINES_KW => self.relationship_part(REDEFINITION),
                COLON_COLON_GT | REFERENCES_KW => self.relationship_part(REFERENCES),
                L_BRACKET => self.multiplicity(),
                EQ | COLON_EQ | DEFAULT_KW => self.value_part(),
                _ => break,
            }
        }
    }

    /// KerML: `chains a.b`, `disjoint from T`, `inverse of f`, `featured by T`,
    /// `unions T`, `conjugates T` and its spelling `~ T`, ...
    /// `stated` where it is what a statement of its own says -- `disjoining
    /// d disjoint A from B;` -- whose `from` comes after what it is of.
    fn kerml_relation_part(&mut self, stated: bool) {
        self.start_node(RELATION);
        let lead = self.current();
        self.bump();
        let joint = match lead {
            DISJOINT_KW => Some((FROM_KW, "from")),
            INVERSE_KW => Some((OF_KW, "of")),
            FEATURED_KW => Some((BY_KW, "by")),
            _ => None,
        };
        if let Some((joint, spelled)) = joint {
            if !self.eat(joint) && !stated {
                self.error(format!("expected `{spelled}`"));
            }
        }
        // `~ ~ A` says nothing `A` does not: the type it conjugates is
        // named once
        if matches!(lead, CONJUGATES_KW | CONJUGATE_KW | TILDE) && self.at(TILDE) {
            self.error_and_bump("this is written twice");
        }
        self.type_ref();
        while self.continues_ref_list() {
            self.bump();
            self.type_ref();
        }
        self.finish_node();
    }

    /// `[ ... ]` — the contents are kept as loose tokens without
    /// further structure.
    fn multiplicity(&mut self) {
        self.start_node(MULTIPLICITY);
        // `MultiplicityExpressionMember : OwningMembership =
        // ownedRelatedElement += ( LiteralExpression |
        // FeatureReferenceExpression )`, once or either side of one `..`:
        // a bound is a literal or the name of a feature, and `[1+1]`,
        // `[-1]`, `[f()]` and `[1..2..3]` are none
        if !self.bounds_are_plain() {
            self.error("a multiplicity bound is a literal or the name of a feature, alone or either side of one `..`");
        }
        self.bump();
        if self.at(R_BRACKET) {
            self.error("expected the bound of the multiplicity");
        }
        // `[n * 2]` and `[1..count]` bound by expressions, whose names
        // are references like any other: read as tokens, a name in a
        // bound was never looked up, and one that names nothing passed
        // as a bound nobody could read. `0..*` is one range expression,
        // and `*` alone is the literal it is anywhere else.
        if self.at_expr_start() {
            self.expr_bp(0);
        }
        if !matches!(
            self.current(),
            R_BRACKET | SEMICOLON | L_BRACE | R_BRACE | EOF
        ) {
            // `[2 2]`, `[ [*]`: a multiplicity is one bound or one range
            self.error("expected `]`: a multiplicity is one bound or one range");
            while !matches!(
                self.current(),
                R_BRACKET | SEMICOLON | L_BRACE | R_BRACE | EOF
            ) {
                self.bump();
            }
        }
        self.expect(R_BRACKET);
        self.finish_node();
    }

    /// Whether what the `[` here opens is written with nothing but
    /// literals, names and at most one `..`.
    fn bounds_are_plain(&self) -> bool {
        let mut ranges = 0;
        for token in self.tokens[self.pos..]
            .iter()
            .filter(|t| !t.kind.is_trivia())
            .skip(1)
        {
            match token.kind {
                R_BRACKET | SEMICOLON | L_BRACE | R_BRACE => break,
                DOT_DOT => ranges += 1,
                DECIMAL | REAL | STRING | TRUE_KW | FALSE_KW | NULL_KW | STAR | IDENT
                | UNRESTRICTED_NAME | COLON_COLON | DOLLAR => {}
                _ => return false,
            }
        }
        ranges <= 1
    }

    /// `= expr` / `:= expr` / `default (= | :=)? expr`
    fn value_part(&mut self) {
        self.start_node(VALUE);
        if self.eat(DEFAULT_KW) {
            let _ = self.eat(EQ) || self.eat(COLON_EQ);
        } else {
            self.bump(); // `=` or `:=`
        }
        if self.at_expr_start() || self.at(L_BRACE) {
            self.expression();
        } else if !self.at(L_BRACKET) {
            // KerML's `binding [1] a = [1] b` gives the other end its
            // multiplicity first
            self.error("expected the value it is given");
        }
        self.finish_node();
    }

    /// `( param, param )` where each param is a lightweight usage.
    fn param_list(&mut self) {
        self.start_node(PARAM_LIST);
        self.bump();
        self.in_params += 1;
        while !matches!(self.current(), R_PAREN | EOF) {
            if self.at(COMMA) {
                self.error_and_bump("expected a parameter before the `,`");
                continue;
            }
            self.param();
            if !self.eat(COMMA) {
                break;
            }
        }
        self.in_params -= 1;
        self.expect(R_PAREN);
        self.finish_node();
    }

    /// `( end, end, ... )`: what an n-ary connector connects.
    ///
    /// Read as a parameter list, with one difference: an end names a
    /// feature it references, and declares a name of its own only with
    /// `references` -- `ConnectorEnd = OwnedCrossMultiplicityMember? (
    /// NAME REFERENCES )? OwnedReferenceSubsetting`. Read as a parameter,
    /// `connector c (a, b, cc);` declared three features beside its ends.
    fn connector_ends(&mut self) {
        self.connector_ends = true;
        self.param_list();
        self.connector_ends = false;
    }

    fn param(&mut self) {
        self.start_node(USAGE);
        while self.current().is_modifier_kw() {
            self.bump();
        }
        if self.current().is_def_kind_kw() {
            self.def_kind_keywords();
        }
        if self.at(L_BRACKET) {
            // `[1] myCart` — multiplicity before the parameter name
            self.multiplicity();
        }
        // `connect ([1] w.a, [1] w.b)`: a connector end may write the
        // feature it references as a chain, and a chain is never the name
        // of a declaration -- `ConnectorEnd = OwnedCrossMultiplicityMember?
        // ( NAME REFERENCES )? OwnedReferenceSubsetting`
        let referenced = matches!(self.nth(1), DOT | COLON_COLON)
            || (self.connector_ends && !matches!(self.nth(1), COLON_COLON_GT | REFERENCES_KW));
        if self.at_name() && referenced {
            self.start_node(REFERENCES);
            self.type_ref();
            self.finish_node();
            self.finish_node();
            return;
        }
        self.opt_short_name();
        self.opt_name();
        loop {
            match self.current() {
                COLON | TYPED_KW | DEFINED_KW => self.typing_part(),
                COLON_GT | SPECIALIZES_KW | SUBSETS_KW => self.relationship_part(SUBSETTING),
                COLON_GT_GT | REDEFINES_KW => self.relationship_part(REDEFINITION),
                COLON_COLON_GT | REFERENCES_KW => self.relationship_part(REFERENCES),
                L_BRACKET => self.multiplicity(),
                EQ | COLON_EQ | DEFAULT_KW => self.value_part(),
                ORDERED_KW | NONUNIQUE_KW => self.bump(),
                _ => break,
            }
        }
        self.finish_node();
    }

    // --- names -------------------------------------------------------------

    fn opt_name(&mut self) {
        if self.at_name() {
            self.start_node(NAME);
            self.bump();
            self.finish_node();
        }
    }

    /// A reserved word written where a definition's name belongs.
    ///
    /// Both notations reserve their keywords, and a name that collides
    /// with one is written in single quotes: `part def 'frame';`. Bare,
    /// the keyword would fall through to [`Self::element_tail`], which
    /// sweeps up loose keywords -- so the definition would come out with
    /// no name at all, and nothing would be said, because nothing asked
    /// for one.
    ///
    /// Only after `def` (or a KerML classifier keyword), where a name is
    /// the one thing that belongs. A usage's name is not so certain:
    /// `return part : Engine;` is a return parameter that is a part, and
    /// `succession first [0..1] a then b;` opens the succession's own
    /// clause -- in both the keyword is doing its own job in the very
    /// position a name would take, and the official corpus writes both.
    ///
    /// The word is taken as the name it was written as, so the rest of
    /// the declaration still reads as one, and the message says how to
    /// spell it.
    fn keyword_as_name(&mut self) {
        let word = &self.text[self.current_range()];
        let message = format!("`{word}` is reserved; write `'{word}'` to use it as a name");
        self.error(message);
        self.start_node(NAME);
        self.bump();
        self.finish_node();
    }

    /// Whether a keyword where a usage's name belongs was meant as one: the
    /// token after it is one that only follows a declared name. Not `[`,
    /// `(` or `{`, which open a usage's own clause after its keyword --
    /// `succession first [0..1] a then b;`, `connection connect (a, b);`.
    ///
    /// Nor a word the language writes there itself: `attribute ordered :
    /// T;`, `attribute default = 3;`, `feature all = a.b;`, `inv true;`,
    /// `action accept : Signal;`, `action terminate;`.
    fn keyword_declared(&self) -> bool {
        !matches!(
            self.current(),
            ORDERED_KW
                | NONUNIQUE_KW
                | DEFAULT_KW
                | ALL_KW
                | TRUE_KW
                | FALSE_KW
                | PARALLEL_KW
                | ACCEPT_KW
                | SEND_KW
                | LOOP_KW
                | TERMINATE_KW
        ) && matches!(
            self.nth(1),
            COLON
                | COLON_GT
                | COLON_GT_GT
                | COLON_COLON_GT
                | EQ
                | COLON_EQ
                | SEMICOLON
                | TYPED_KW
                | DEFINED_KW
                | SUBSETS_KW
                | REDEFINES_KW
                | REFERENCES_KW
                | SPECIALIZES_KW
        )
    }

    /// A name is only consumed when the following token confirms this is a
    /// declaration (used for `return x;` vs `return x * 2;`).
    /// The name of a metadata usage, which only a `:`, a `typed by` or a
    /// `defined by` after it makes one. Without one the name is the
    /// metadata definition the usage is typed by, and the typing that
    /// says so is built around it here -- `metadata Classified { ... }`
    /// reads as `metadata : Classified { ... }`, and so does `metadata
    /// $::P::Classified { ... }`, whose `$::` no name can begin.
    ///
    /// `defined by` is SysML's `DEFINED_BY = ':' | 'defined' 'by'`, the
    /// spelling of the `:` everywhere else a usage is typed; read as
    /// typings, `metadata m defined by M;` had two and no name.
    fn opt_typing_name(&mut self) {
        if self.at(DOLLAR) && self.nth(1) == COLON_COLON {
            self.start_node(TYPING);
            self.type_ref();
            self.finish_node();
            return;
        }
        if !self.at_name() {
            return;
        }
        if matches!(self.nth(1), COLON | TYPED_KW)
            || (self.nth(1) == DEFINED_KW && self.nth(2) == BY_KW)
        {
            self.opt_name();
            return;
        }
        // `MetadataUsageDeclaration = ( Identification ( ':' | 'typed' 'by'
        // ) )? ...` writes `typed by` here though SysML reserves no
        // `typed`, so it comes as a name
        if self.nth_is_word(1, "typed") && self.nth(2) == BY_KW {
            self.opt_name();
            self.start_node(TYPING);
            self.bump(); // `typed`
            self.bump(); // `by`
            self.type_ref();
            self.finish_node();
            return;
        }
        self.start_node(TYPING);
        self.type_ref();
        self.finish_node();
    }

    fn opt_decl_name(&mut self) {
        if self.at_name()
            && matches!(
                self.nth(1),
                COLON
                    | COLON_GT
                    | COLON_GT_GT
                    | COLON_COLON_GT
                    | L_BRACKET
                    | L_PAREN
                    | EQ
                    | COLON_EQ
                    | SEMICOLON
                    | L_BRACE
                    | DEFAULT_KW
                    | ORDERED_KW
                    | NONUNIQUE_KW
                    | OF_KW
                    | FROM_KW
                    | TO_KW
                    | VIA_KW
                    | SPECIALIZES_KW
                    | SUBSETS_KW
                    | REDEFINES_KW
                    | REFERENCES_KW
                    | CROSSES_KW | FAT_ARROW
                    | TYPED_KW
                    | DEFINED_KW
                    // the KerML relations, which follow a declared name
                    // exactly as `chains` does -- leaving one out reads
                    // the name as a reference and the declaration loses
                    // its name entirely
                    | CHAINS_KW
                    | UNIONS_KW
                    | INTERSECTS_KW
                    | DIFFERENCES_KW
                    | DISJOINT_KW
                    | INVERSE_KW
                    | FEATURED_KW
                    | CONJUGATES_KW
                    | CONJUGATE_KW
                    // `ConjugationPart = ( 'conjugates' | '~' ) ...`:
                    // `feature g ~ B::f;` conjugates the same way, and
                    // read as an expression it declared no `g` at all
                    | TILDE
                    // `connection k connect a to b;` -- the same trap: a
                    // named connector whose name is read as a reference
                    // is a connector nothing can name
                    | CONNECT_KW
                    | BIND_KW
                    | ALLOCATE_KW
                    // `succession s first a then b;` and `transition t
                    // first a then b;` declare themselves before `first`
                    | FIRST_KW
                    // `action aa accept S;`, `state s parallel { ... }`,
                    // `action stop terminate;`, `action a assign x := 1;`:
                    // an action node or a state written with its own name
                    // in front of what it does. Read as a reference, the
                    // action had no name at all.
                    | ACCEPT_KW
                    | SEND_KW
                    | TERMINATE_KW
                    | ASSIGN_KW
                    | PARALLEL_KW
                    // `then action aLoop while i > 0 { ... }`: a loop
                    // node, and an `if`, named before what it asks
                    | WHILE_KW
                    | LOOP_KW
                    | FOR_KW
                    | IF_KW
            )
            // `accept s do action D then S2;` declares the effect `D` of
            // the transition, which goes on to its target; anywhere
            // else `succession a then b` makes `a` where the flow starts
            || self.at_name() && self.declaring_effect && self.nth(1) == THEN_KW
            // `end a #K connect x to y;`: the cross feature of an end,
            // and then the user-defined keywords of the end itself
            // `end u feature z : T;` names it `u`
            || self.at_name()
                && self.declaring_end
                && (matches!(self.nth(1), HASH | REF_KW) || self.nth(1).is_def_kind_kw())
        {
            self.opt_name();
        }
    }

    /// `<shortName>`
    fn opt_short_name(&mut self) {
        if self.at(LT) {
            self.start_node(SHORT_NAME);
            self.bump();
            // `'<' NAME '>'`: one name, as `< <'3'>` is not
            if self.at_name() {
                self.bump();
            } else {
                self.error(format!("expected a short name, found {:?}", self.current()));
            }
            if !matches!(self.current(), GT | SEMICOLON | L_BRACE | R_BRACE | EOF) {
                self.error("expected `>`: a short name is one name");
                while !matches!(self.current(), GT | SEMICOLON | L_BRACE | R_BRACE | EOF) {
                    self.bump();
                }
            }
            self.expect(GT);
            self.finish_node();
        }
    }

    /// A (possibly conjugated `~`) reference to a type or feature chain.
    fn type_ref(&mut self) {
        self.start_node(TYPE_REF);
        self.eat(TILDE);
        if self.at_name() || self.at(DOLLAR) {
            self.qualified_name_chain();
        } else {
            self.error(format!("expected a name, found {:?}", self.current()));
        }
        self.finish_node();
    }

    /// `A::B::C`, optionally ending in `::*` / `::**` (imports).
    ///
    /// `QualifiedName = ('$' '::')? (NAME '::')* NAME`: a leading `$` is the
    /// global root, and an import may start there like anything else.
    fn qualified_name(&mut self, allow_wildcards: bool) {
        self.start_node(QUALIFIED_NAME);
        if self.at_name() || self.at(DOLLAR) {
            self.root_or_name();
        } else if allow_wildcards && matches!(self.current(), STAR | STAR_STAR) {
            // `import *;` imports the members of nothing: the `*` comes
            // after the namespace whose members it stands for
            self.error("expected the name of what is imported before the `*`");
            self.bump();
        } else {
            self.error(format!("expected a name, found {:?}", self.current()));
        }
        // `NamespaceImport = ... importedNamespace = [QualifiedName] '::'
        // '*' ( '::' isRecursive ?= '**' )?` and `MembershipImport = ...
        // ( '::' isRecursive ?= '**' )?`: after `*` only `::**`, and after
        // `**` nothing
        let mut last = EOF;
        while self.at(COLON_COLON) {
            let ends = match last {
                STAR_STAR => true,
                STAR => self.nth(1) != STAR_STAR,
                _ => false,
            };
            if ends {
                self.error(
                    "nothing follows the `*` of an import but `::**`, and nothing follows that",
                );
            }
            self.bump();
            last = self.current();
            match self.current() {
                IDENT | UNRESTRICTED_NAME => self.bump(),
                STAR | STAR_STAR if allow_wildcards => self.bump(),
                _ => {
                    self.error(format!(
                        "expected a name after `::`, found {:?}",
                        self.current()
                    ));
                    break;
                }
            }
        }
        self.finish_node();
    }

    /// The first segment of a qualified name: a name, or the `$` that
    /// roots it -- `QualifiedName = ( '$' '::' )? ( NAME '::' )* NAME`,
    /// where the `$` is there only to have a name follow it. Alone, `$`
    /// read as a reference to the root namespace itself, and `feature x
    /// : $;` was typed by it.
    fn root_or_name(&mut self) {
        if self.at(DOLLAR) && !(self.nth(1) == COLON_COLON && self.nth_is_name(2)) {
            self.error(
                "`$` is the root namespace, and names nothing without a `::` and a name after it",
            );
        }
        self.bump();
    }

    /// `A::B.c.d` — qualified name that may continue as a feature chain
    /// (`$::A::B` roots at the global namespace).
    fn qualified_name_chain(&mut self) {
        self.start_node(QUALIFIED_NAME);
        if self.at_name() || self.at(DOLLAR) {
            self.root_or_name();
        } else {
            self.error(format!("expected a name, found {:?}", self.current()));
        }
        while matches!(self.current(), COLON_COLON | DOT) && self.nth_is_name(1) {
            self.bump();
            self.bump();
        }
        self.finish_node();
    }

    /// An operand that refers to a feature: what a `perform` or an `entry`
    /// performs, what a `connect` or a `first` runs from.
    ///
    /// Each is an `OwnedReferenceSubsetting = referencedFeature =
    /// [QualifiedName] | referencedFeature = OwnedFeatureChain`, or the
    /// `FeatureChainMember` that comes to the same, and no expression.
    /// `perform a-b;` was read as one and performed nothing, with not a
    /// word said -- where the name meant was `'a-b'`.
    fn reference(&mut self) {
        let before = self.errors.len();
        let from = self.pos;
        let start = self.current_range().start;
        self.expression();
        let read = || {
            self.tokens[from..self.pos]
                .iter()
                .filter(|t| !t.kind.is_trivia())
        };
        // what is wrong with the expression itself has been said
        if self.errors.len() > before
            || read().all(|t| {
                matches!(
                    t.kind,
                    IDENT | UNRESTRICTED_NAME | COLON_COLON | DOT | DOLLAR
                )
            })
        {
            return;
        }
        let end = read().next_back().map_or(start, |t| t.range.end);
        let written = &self.text[start..end];
        let message = match written.contains('\n') {
            true => "expected a name: what is written here is an expression".to_string(),
            false => format!("expected a name: `{written}` is an expression"),
        };
        self.error_at(&(start..end), message);
    }

    /// A reserved word where a statement names what it relates: `connect
    /// accept to b;`, `dependency a to if;`. The tail would take it for a
    /// word of the statement, which then related one thing or none.
    fn reserved_operand(&mut self) -> bool {
        let here = self.current();
        // a declaration or a visibility is the next member, and is said to be
        let found = here.is_keyword()
            && !here.is_def_kind_kw()
            && !here.is_modifier_kw()
            && !here.is_visibility_kw();
        if found {
            let word = self.word();
            self.error_and_bump(format!(
                "`{word}` is reserved; write `'{word}'` to use it as a name"
            ));
        }
        found
    }

    // --- expressions (Pratt) ----------------------------------------------

    fn expression(&mut self) {
        self.expr_bp(0);
    }

    fn expr_bp(&mut self, min_bp: u8) {
        let outer = self.depth;
        if self.deepen() {
            self.expr_bp_inner(min_bp);
        }
        self.depth = outer;
    }

    fn expr_bp_inner(&mut self, min_bp: u8) {
        let cp = self.checkpoint();
        match self.current() {
            NOT_KW | MINUS | PLUS | TILDE | ALL_KW => {
                let all = self.at(ALL_KW);
                self.start_node(UNARY_EXPR);
                self.bump();
                // `ExtentExpression = 'all' TypeResultMember`: a type
                if all && !self.nth_starts_qualified(0) {
                    self.error(format!(
                        "expected the type `all` gives the extent of, found {:?}",
                        self.current()
                    ));
                }
                self.expr_bp(13);
                self.finish_node();
            }
            AT | AT_AT => {
                self.start_node(UNARY_EXPR);
                self.bump();
                if self.nth_starts_qualified(0) {
                    self.qualified_name_chain();
                } else {
                    self.error("expected the type it tests for");
                }
                self.finish_node();
            }
            // `(as Safety)` — classification with elided subject
            AS_KW | ISTYPE_KW | HASTYPE_KW | META_KW => {
                self.start_node(UNARY_EXPR);
                self.bump();
                self.type_ref();
                self.finish_node();
            }
            // `new Translation(args)` — constructor expression
            NEW_KW => {
                self.start_node(UNARY_EXPR);
                self.bump();
                if self.nth_starts_qualified(0) {
                    self.qualified_name_chain();
                    // `ConstructorExpression = 'new' ownedRelationship +=
                    // InstantiatedTypeMember ownedRelationship +=
                    // ConstructorResultMember`, the result being
                    // `ConstructorResult : Feature = ArgumentList`: the
                    // parentheses are written even around nothing. `new
                    // A` alone was read as an operator named `new`.
                    if !self.at(L_PAREN) {
                        self.error("expected `(`: `new` is handed the arguments of what it makes, `new A()` where there are none");
                    }
                } else {
                    self.error("expected a type name after `new`");
                }
                self.finish_node();
            }
            IF_KW => {
                // `if c ? t else f` (a lone `if c` is left open for
                // transition guards: `accept x if c then s`)
                let guard = std::mem::take(&mut self.guard);
                self.start_node(COND_EXPR);
                self.bump();
                self.expr_bp(0);
                if self.eat(QUESTION) {
                    self.expr_bp(0);
                    if self.eat(ELSE_KW) {
                        self.expr_bp(0);
                    } else {
                        self.error("expected `else`: a conditional expression gives both values");
                    }
                } else if !guard {
                    self.error("expected `?`: a conditional expression says what it gives");
                }
                self.finish_node();
            }
            DECIMAL | REAL | STRING | TRUE_KW | FALSE_KW | NULL_KW | STAR => {
                // a literal the model has no value for is said to be one:
                // read on in silence, `9223372036854775808` was an
                // expression of no kind and `1.0E400` an infinity
                let written = &self.text[self.current_range()];
                match self.current() {
                    DECIMAL if written.parse::<i64>().is_err() => {
                        self.error("the integer is larger than this implementation holds")
                    }
                    REAL if written.parse::<f64>().is_ok_and(f64::is_infinite) => {
                        self.error("the real number is larger than this implementation holds")
                    }
                    _ => {}
                }
                self.start_node(LITERAL);
                self.bump();
                self.finish_node();
            }
            // `$` is the global root, so `$::A::b` is a reference like any
            // other and reads its `::` segments the same way
            IDENT | UNRESTRICTED_NAME | DOLLAR => {
                self.start_node(NAME_REF);
                self.root_or_name();
                while self.at(COLON_COLON) && self.nth_is_name(1) {
                    self.bump();
                    self.bump();
                }
                self.finish_node();
            }
            L_PAREN => {
                self.start_node(PAREN_EXPR);
                self.bump();
                if !self.at(R_PAREN) {
                    self.expr_bp(0);
                    while self.eat(COMMA) {
                        if self.at(R_PAREN) {
                            break;
                        }
                        self.expr_bp(0);
                    }
                }
                self.expect(R_PAREN);
                self.finish_node();
            }
            // `{ true }` — an expression body (e.g. parameter defaults)
            L_BRACE => self.body_expr(),
            _ => {
                self.error(format!(
                    "expected an expression, found {:?}",
                    self.current()
                ));
                return;
            }
        }
        // Each postfix and each binary operator wraps everything read so
        // far in a new node, so `a.a.a...` and `1 + 1 + 1 ...` grow the tree
        // one level per operator without ever recursing. Dropping such a
        // tree is what overflows, so the loop spends the budget too.
        while self.deepen() {
            match self.current() {
                DOT | DOT_QUESTION if self.nth_is_name(1) => {
                    self.start_node_at(cp, PATH_EXPR);
                    // each step is a qualified name, `a.P::b`:
                    // `FeatureChainMember = FeatureReferenceMember | ...`
                    // with `memberElement = [QualifiedName]`
                    let qualifies = self.at(DOT);
                    self.bump();
                    self.bump();
                    while qualifies && self.at(COLON_COLON) && self.nth_is_name(1) {
                        self.bump();
                        self.bump();
                    }
                    self.finish_node();
                    continue;
                }
                // `MetadataAccessExpression = ElementReferenceMember
                // '.' 'metadata'` — what a metadata access is written
                // as, and `metadata` is a keyword rather than a name
                DOT if self.nth(1) == METADATA_KW => {
                    self.start_node_at(cp, METADATA_ACCESS_EXPR);
                    self.bump();
                    self.bump();
                    self.finish_node();
                    continue;
                }
                // `list.?{in p; cond}` — filtering with a body expression
                DOT | DOT_QUESTION if self.nth(1) == L_BRACE => {
                    self.start_node_at(cp, PATH_EXPR);
                    self.bump();
                    self.body_expr();
                    self.finish_node();
                    continue;
                }
                ARROW => {
                    self.start_node_at(cp, ARROW_EXPR);
                    self.bump();
                    // `xs->P::F(1)`: `InstantiatedTypeMember : Membership =
                    // memberElement = [QualifiedName]`
                    // and `xs->q.f(1)`: `InstantiatedTypeMember = ... |
                    // OwnedFeatureChainMember`
                    let invoked = self.nth_starts_qualified(0);
                    if invoked {
                        self.root_or_name();
                        while matches!(self.current(), COLON_COLON | DOT) && self.nth_is_name(1) {
                            self.bump();
                            self.bump();
                        }
                    } else {
                        self.error("expected a function name after `->`");
                    }
                    // `FunctionOperationExpression = ... '->'
                    // ownedRelationship += InstantiatedTypeMember (
                    // ownedRelationship += BodyArgumentMember |
                    // ownedRelationship += FunctionReferenceArgumentMember |
                    // ArgumentList ) ...`: one of the three is always
                    // there, and `xs->size` alone invokes nothing
                    if invoked
                        && !matches!(self.current(), L_PAREN | L_BRACE)
                        && !self.nth_starts_qualified(0)
                    {
                        self.error("expected what the function after `->` is handed: its arguments, a body or a function");
                    }
                    match self.current() {
                        L_PAREN => self.arg_list(),
                        L_BRACE => self.body_expr(),
                        // `xs->reduce max` and `xs->reduce '+'` hand over the
                        // function they name: `FunctionReferenceExpression =
                        // FunctionReferenceMember`, a reference like any
                        // other. Left outside the expression, `max` was
                        // looked up by nothing.
                        _ if invoked && self.nth_starts_qualified(0) => {
                            self.start_node(NAME_REF);
                            self.root_or_name();
                            while self.at(COLON_COLON) && self.nth_is_name(1) {
                                self.bump();
                                self.bump();
                            }
                            self.finish_node();
                            // `xs->size size()`: one of the three, not two
                            if matches!(self.current(), L_PAREN | L_BRACE) {
                                self.error("`->` takes its arguments, a body or a function, and only one of them");
                            }
                        }
                        _ => {}
                    }
                    self.finish_node();
                    continue;
                }
                L_PAREN => {
                    self.start_node_at(cp, CALL_EXPR);
                    self.arg_list();
                    self.finish_node();
                    continue;
                }
                L_BRACKET if !self.plain_target => {
                    self.start_node_at(cp, INDEX_EXPR);
                    self.bump();
                    if !self.at(R_BRACKET) {
                        self.expr_bp(0);
                        // `SequenceExpressionList = OwnedExpression ','? |
                        // ...`: the last comma may have nothing after it
                        while self.eat(COMMA) && !self.at(R_BRACKET) {
                            self.expr_bp(0);
                        }
                    }
                    self.expect(R_BRACKET);
                    self.finish_node();
                    continue;
                }
                HASH if self.nth(1) == L_PAREN => {
                    self.start_node_at(cp, INDEX_EXPR);
                    self.bump();
                    self.arg_list();
                    self.finish_node();
                    continue;
                }
                _ => {}
            }
            let Some((lbp, type_rhs)) = binary_bp(self.current()) else {
                break;
            };
            if lbp < min_bp {
                break;
            }
            // `2 ** 3 ** 2` is `2 ** (3 ** 2)`: exponentiation is the one
            // binary operator that associates to the right
            let rightward = matches!(self.current(), STAR_STAR | CARET);
            self.start_node_at(cp, BINARY_EXPR);
            self.bump();
            if type_rhs {
                if self.nth_starts_qualified(0) || self.at(TILDE) {
                    self.type_ref();
                } else if matches!(
                    self.current(),
                    ISTYPE_KW | HASTYPE_KW | AS_KW | META_KW | AT | AT_AT
                ) {
                    self.error_and_bump("this is written twice");
                    self.expr_bp(13);
                } else {
                    self.expr_bp(13);
                }
            } else {
                // `a * * (b)`: `*` stands for a bound only in a range
                if self.at(STAR) && lbp >= 10 {
                    self.error("expected an operand, found `*`");
                }
                self.expr_bp(if rightward { lbp } else { lbp + 1 });
            }
            self.finish_node();
        }
    }

    /// `( expr, name = expr, ... )`
    fn arg_list(&mut self) {
        // `IndexExpression`'s `'#' '(' ownedRelationship +=
        // SequenceExpressionListMember ')'` is a sequence, which may end
        // on a comma: `SequenceExpressionList = OwnedExpression ','? | ...`
        let sequence = self.previous() == HASH;
        self.start_node(ARG_LIST);
        self.bump();
        // `ArgumentList = '(' ( PositionalArgumentList | NamedArgumentList
        // )? ')'`: one or the other. `F(a = 1, 2)` hands `2` to no
        // parameter that can be told, and it was dropped without a word.
        let mut named = None;
        while !matches!(self.current(), R_PAREN | EOF) {
            let parameter = self.names_a_parameter();
            let names = parameter || self.at(REDEFINES_KW);
            if *named.get_or_insert(names) != names && self.at_expr_start() | names {
                self.error("the arguments of an invocation are all named or all positional");
            }
            if parameter {
                self.start_node(NAME_REF);
                while !self.at(EQ) {
                    self.bump();
                }
                self.finish_node();
                self.bump();
                self.expr_bp(0);
            } else if self.eat(REDEFINES_KW) {
                self.opt_name();
                if self.eat(EQ) {
                    self.expr_bp(0);
                }
            } else if self.at_expr_start() {
                self.expr_bp(0);
            } else {
                self.error_and_bump("expected an argument");
            }
            if !self.eat(COMMA) {
                break;
            }
            // `PositionalArgumentList = ownedRelationship += ArgumentMember
            // ( ',' ownedRelationship += ArgumentMember )*`, and the named
            // list alike: a comma is between two arguments
            if self.at(R_PAREN) && !sequence {
                self.error("expected an argument after the `,`: an argument list ends with its last argument");
            }
        }
        self.expect(R_PAREN);
        self.finish_node();
    }

    /// Whether an argument names the parameter it is for: `x = 1`, and `F::x
    /// = 1`, since `ParameterRedefinition : Redefinition = redefinedFeature =
    /// [QualifiedName]`.
    fn names_a_parameter(&self) -> bool {
        if !self.nth_starts_qualified(0) {
            return false;
        }
        let mut at = if self.at(DOLLAR) { 3 } else { 1 };
        while self.nth(at) == COLON_COLON && self.nth_is_name(at + 1) {
            at += 2;
        }
        self.nth(at) == EQ
    }

    /// `{ ... }` used as an expression body (after `->collect` etc.)
    fn body_expr(&mut self) {
        self.start_node(BODY_EXPR);
        self.bump();
        let around = std::mem::replace(&mut self.within, BodyOf::Other);
        while !matches!(self.current(), R_BRACE | EOF) {
            self.member();
        }
        self.ended_a_loop = false;
        self.within = around;
        self.expect(R_BRACE);
        self.finish_node();
    }
}

/// Left binding power of a binary operator; `true` marks operators whose
/// right operand is a type reference (`istype`, `as`, ...).
fn binary_bp(kind: SyntaxKind) -> Option<(u8, bool)> {
    let bp = match kind {
        QUESTION_QUESTION => (1, false),
        IMPLIES_KW => (2, false),
        OR_KW | PIPE => (3, false),
        XOR_KW => (4, false),
        AND_KW | AMP => (5, false),
        EQ_EQ | NOT_EQ | EQ_EQ_EQ | NOT_EQ_EQ => (6, false),
        // `ClassificationTestOperator = 'istype' | 'hastype' | '@'` and
        // `MetaClassificationTestOperator = '@@'`: left out, `xs @ T` read
        // as `xs` with a stray annotation after it, and `T` went unread
        ISTYPE_KW | HASTYPE_KW | AS_KW | META_KW | AT | AT_AT => (7, true),
        LT | GT | LT_EQ | GT_EQ => (8, false),
        DOT_DOT => (9, false),
        PLUS | MINUS => (10, false),
        STAR | SLASH | PERCENT => (11, false),
        STAR_STAR | CARET => (12, false),
        _ => return None,
    };
    Some(bp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_ok(text: &str) -> Parse {
        let parse = parse(text);
        assert_eq!(parse.errors(), &[], "unexpected errors for:\n{text}");
        assert_eq!(parse.syntax().text().to_string(), text, "lossless violated");
        parse
    }

    /// A declaration left without its `;` is an error where the next one
    /// begins, and the next one is a declaration of its own. It is not
    /// read as owned by the one before it with no error at all, which
    /// would let `fmt --write` join the two lines into one.
    #[test]
    fn a_declaration_without_its_semicolon_is_an_error() {
        for text in [
            "part def A\npart a : A;\n",
            "package P\npart x;\n",
            "part x\npart y;\n",
            "attribute a = 1\nattribute b = 2;\n",
            "part def A :> B\npart c;\n",
            "part def A\nabstract part c;\n",
            "part def A\nprivate part c;\n",
            "part def A\nref part c;\n",
            "port def A\nport p;\n",
            "enum def E\nenum a;\n",
            "part def A part;\n",
            "part def A abstract ref in out;\n",
        ] {
            let parse = parse(text);
            let said: Vec<&str> = parse
                .errors()
                .iter()
                .map(|it| it.message.as_str())
                .collect();
            let unended = said
                .iter()
                .any(|it| it.contains("the declaration before it is not ended"));
            assert!(unended, "{text:?}: {said:?}");
            assert_eq!(parse.syntax().text().to_string(), text, "lossless violated");
        }
        // a keyword before `;` is the name the declaration was given, so
        // this is one declaration that says `part` twice and is named
        // after a reserved word, not two
        let said: Vec<String> = parse("part part part;\n")
            .errors()
            .iter()
            .map(|it| it.message.clone())
            .collect();
        assert_eq!(
            said,
            [
                "this is already said of the declaration",
                "`part` is reserved; write `'part'` to use it as a name"
            ]
        );
        // the next declaration is a sibling, not a member
        let parse = parse("part def A\npart a : A;\n");
        let top: Vec<SyntaxKind> = parse.syntax().children().map(|it| it.kind()).collect();
        assert_eq!(top, [DEFINITION, USAGE]);
        let parse = parse_dialect("classifier A\nfeature a : A;\n", crate::Dialect::KerML);
        assert!(!parse.errors().is_empty());

        // and every place the language does declare part-way through a
        // statement still does
        for text in [
            "action a { then action b; }",
            "action a { first start; then action b; then done; }",
            "action a { then event occurrence e; }",
            "action a { then private action w { } }",
            "state def S { entry action e; do action d; exit action x; }",
            "state def S { state s1; accept T do action D then s1; }",
            // `feature` is a kind keyword of KerML alone: SysML names
            // the kind of an owned cross feature's end with its own
            "connection def C { end x [1] part y : T; end [0..1] item z : T; }",
            "action a { in event occurrence e; }",
            "action a { variation perform action p { variant action q; } }",
            "calc def C { return part :>> r : T; return attribute v : T; }",
            "part def V { variation part p : T { variant part a; } }",
            "action a { loop action b { } until c; }",
            "action a { for i in xs { } }",
            "action a { for n : T in (1, 2) { } }",
            "action a { then for t in 1..3 { action f; } }",
            "action a { action aFor for u : T in 1..3 { action g; } }",
        ] {
            check_ok(text);
        }
    }

    /// What a declaration says once is an error said twice, and two
    /// operands with nothing between them say nothing a model can mean.
    #[test]
    fn a_declaration_says_each_thing_once_and_joins_what_it_lists() {
        for (text, wanted) in [
            ("private private part x;", "one visibility"),
            ("abstract abstract part def A;", "already said"),
            ("in out part x;", "one direction"),
            ("part x ordered ordered;", "written twice"),
            ("part x ordered [1] ordered;", "already said"),
            ("part x = 1 = 2;", "already given a value"),
            ("part x = ;", "expected the value"),
            ("part x [1] [2];", "a multiplicity is already given"),
            ("part x y z;", "unexpected `y`"),
            ("part def A B;", "unexpected `B`"),
            ("part x : A B;", "unexpected `B`"),
            ("part x = 1 2;", "unexpected `2`"),
            ("part x \"s\";", "unexpected `\"s\"`"),
            ("part def A private;", "stands before the member"),
            ("attribute x = if c ? 1;", "expected `else`"),
            ("if c ? 1;", "expected `else`"),
            ("action a { accept S via via p; }", "written twice"),
            ("part def A :> B, , C;", "written twice"),
            ("attribute attribute x;", "already said"),
        ] {
            let parse = parse(text);
            let said: Vec<&str> = parse
                .errors()
                .iter()
                .map(|it| it.message.as_str())
                .collect();
            assert!(
                said.iter().any(|it| it.contains(wanted)),
                "{text:?}: {said:?}"
            );
            assert_eq!(parse.syntax().text().to_string(), text, "lossless violated");
        }
        // and what the language does write twice, or back to back, still reads
        for text in [
            "part x : A, B :> c, d [1] ordered nonunique = 1;",
            // typed twice over: `FeatureSpecialization+` repeats `Typings`
            "part x : A : B;",
            "action a { accept S if ready then b; }",
            "action a { first x if g then b; }",
            "connection c connect [1] a to [1] b;",
            "attribute x = if c ? 1 else 2;",
            "action a { action b : B (x, y); }",
            "action a { then private action w { } }",
        ] {
            check_ok(text);
        }
        for text in [
            "feature x1 subsets g typed by A subsets f typed by B;",
            "binding [1] a.b = [1] c;",
            "assoc A { end x [1] feature y : T; }",
            "classifier F unions A unions B;",
            "feature f redefines a redefines b;",
        ] {
            let parse = parse_dialect(text, crate::Dialect::KerML);
            assert!(parse.ok(), "{text:?}: {:?}", parse.errors());
        }
    }

    /// What a declaration names, imports, references or relates is one
    /// thing, and what follows it is joined to it by a word -- wherever
    /// the statement starts, not only after a kind keyword.
    #[test]
    fn what_a_member_names_is_one_thing_and_says_where_it_ends() {
        for (text, wanted) in [
            ("part x :: A;", "a declared name is one name"),
            ("part 123;", "expected the name it declares"),
            ("part x-y;", "expected the name it declares"),
            ("attribute a+b : A;", "expected the name it declares"),
            ("part def 123;", "expected the name it declares"),
            ("package P P { }", "unexpected `P`"),
            ("private import SI::mm mm;", "unexpected `mm`"),
            ("private import Views::* *;", "unexpected `*`"),
            ("alias T for A::B B;", "unexpected `B`"),
            ("part x { @M M { } }", "unexpected `M`"),
            ("part x { @ { } }", "expected the metadata definition"),
            ("metadata def M M :> N;", "unexpected `M`"),
            ("part x { metadata M M; }", "unexpected `M`"),
            ("part x { perform perform a; }", "written twice"),
            ("part x { event event a.b; }", "written twice"),
            ("part x { perform a.b b; }", "unexpected `b`"),
            ("part x { variant v v; }", "unexpected `v`"),
            ("part x { message message m; }", "already said"),
            ("flow f of F F from a to b;", "unexpected `F`"),
            ("action a { join j j; }", "unexpected `j`"),
            ("action a { first s then merge m m; }", "unexpected `m`"),
            ("action a { accept s S S; }", "unexpected `S`"),
            ("action a { if f f.g then b; }", "unexpected `f`"),
            ("action a { then if if c < 1 { } }", "expected `?`"),
            ("speed speed : V;", "expected `;`"),
            ("constraint c { a.b b.c < 1 }", "expected `;`"),
            ("constraint c { if a ? b else c c }", "expected `;`"),
            ("calc c { xs->forAll forAll { } }", "only one of them"),
            ("calc c { xs->size size() }", "only one of them"),
            (
                "part wheel[2 2];",
                "a multiplicity is one bound or one range",
            ),
            (
                "part c : C[ [*];",
                "a multiplicity is one bound or one range",
            ),
            ("part def < <'3'> T;", "expected a short name"),
            ("part def <a b> T;", "a short name is one name"),
            ("attribute x = a meta meta T;", "written twice"),
            ("attribute x = (a as as T);", "written twice"),
            ("attribute x = all all T;", "expected the type `all`"),
            ("attribute x = a * * (b);", "expected an operand"),
            ("filter @ @Safety;", "expected the type it tests for"),
            ("action a (x : X, , y : Y);", "expected a parameter"),
            ("connection c connect a ::> b.c c to d;", "unexpected `c`"),
            ("connection c connect a a ::> b.c to d;", "nothing joins it"),
            ("part x { ref #M n #N z; }", "unexpected token HASH"),
        ] {
            let parse = parse(text);
            let said: Vec<&str> = parse
                .errors()
                .iter()
                .map(|it| it.message.as_str())
                .collect();
            assert!(
                said.iter().any(|it| it.contains(wanted)),
                "{text:?}: {said:?}"
            );
            assert_eq!(parse.syntax().text().to_string(), text, "lossless violated");
        }
        for (text, wanted) in [
            ("classifier C unions A A, B;", "unexpected `A`"),
            ("classifier D disjoint from C C;", "unexpected `C`"),
            ("feature f chains a.b b;", "unexpected `b`"),
            ("feature g ~ ~ B::f;", "written twice"),
            ("type C4 conjugates ~ C1;", "written twice"),
            ("disjoint disjoint a from b;", "written twice"),
            ("inverse inverse g of f;", "written twice"),
            ("feature x featured by T T;", "unexpected `T`"),
            ("comment about a a /* c */", "expected COMMENT_BODY"),
        ] {
            let parse = parse_dialect(text, crate::Dialect::KerML);
            let said: Vec<&str> = parse
                .errors()
                .iter()
                .map(|it| it.message.as_str())
                .collect();
            assert!(
                said.iter().any(|it| it.contains(wanted)),
                "{text:?}: {said:?}"
            );
        }
        // and what the language does write in those places still reads
        for text in [
            "package P { }",
            "private import Views::*;",
            "part def <'1.1'> T;",
            "part x { @M { a = 1; } metadata m : M; metadata M about x; }",
            "part x { perform a.b; event a.b[1]; variant v; }",
            "flow of F from a.b to c.d;",
            "flow f of F[1] from a to b;",
            "succession a then b;",
            "action a { join j; first s then merge m; accept S; accept s : S via p; }",
            "action a { accept S if ready then b; if c then d; }",
            "constraint c { a.b < 1 }",
            "constraint c { a; b }",
            "constraint c { if a ? b else c }",
            "calc c { xs->forAll { in x; x > 0 } and xs->reduce max }",
            "part wheel[2..*] ordered;",
            "attribute x = (a as T) meta T;",
            "attribute x = - - 1 * 2;",
            "attribute x = not not a;",
            "attribute x = all T;",
            "attribute x = [*];",
            "filter @Safety;",
            "action a (x : X, y : Y);",
            "connection c connect a ::> b.c to [1] d ::> e;",
            "part x { end #cause cause ::> a; }",
        ] {
            let parse = parse(text);
            assert!(parse.ok(), "{text:?}: {:?}", parse.errors());
        }
        for text in [
            "classifier C unions A, B;",
            "classifier D disjoint from C;",
            "feature f chains a.b = 1;",
            "feature g ~ B::f;",
            "type C4 conjugates C1;",
            "disjoint a from b;",
            "feature x featured by T;",
        ] {
            let parse = parse_dialect(text, crate::Dialect::KerML);
            assert!(parse.ok(), "{text:?}: {:?}", parse.errors());
        }
    }

    /// Every name written where the grammar declares one comes out as a
    /// `NAME`, and every name it refers to as a reference, wherever the
    /// statement goes on to.
    #[test]
    fn a_name_is_declared_where_the_grammar_declares_one() {
        let declared = |text: &str| -> Vec<String> {
            let parse = check_ok(text);
            parse
                .syntax()
                .descendants()
                .filter(|it| it.kind() == NAME)
                .map(|it| it.text().to_string())
                .collect()
        };
        for (text, names) in [
            ("accept s : S;", &["s"][..]),
            ("accept sig after 10;", &["sig"]),
            ("accept S;", &[]),
            ("merge m;", &["m"]),
            ("then fork <f> F { }", &["F"]),
            ("for i in xs { }", &["i"]),
            ("for n : T in xs { }", &["n"]),
            ("then timeslice bob { }", &["bob"]),
            ("then snapshot s[1];", &["s"]),
            ("then message m of T;", &["m"]),
            ("action aa accept S;", &["aa"]),
            ("action s2 send x via p;", &["s2"]),
            ("action stop terminate;", &["stop"]),
            ("action a1 assign x := 1;", &["a1"]),
            ("state s parallel { }", &["s"]),
            ("then action aLoop while c { }", &["aLoop"]),
            ("action l loop { }", &["l"]),
            ("action f for i in xs { }", &["f", "i"]),
            ("action i if c { }", &["i"]),
            ("end [*] ref cause : T;", &["cause"]),
            ("end [1] in ordered part bead : T;", &["bead"]),
            ("end [1] x : T;", &["x"]),
            ("accept s : S do action D then S2;", &["s", "D"]),
            ("succession a then b;", &[]),
            ("then event o.e[1];", &[]),
            ("then perform p;", &[]),
            ("accept S do perform p then s2;", &[]),
        ] {
            assert_eq!(declared(text), names, "{text}");
        }
        // `do action D then S2;` -- the transition goes on to `S2`, which
        // the action it declares on the way does not take for its own
        let parse = check_ok("accept s : S do action D then S2;");
        let statement = parse.syntax().first_child().expect("one statement");
        let target = statement
            .children()
            .filter(|it| it.kind() == NAME_REF)
            .map(|it| it.text().to_string())
            .collect::<Vec<_>>();
        assert_eq!(target, ["S2"]);
        // `then event o.e[1];` is the event the flow runs into, which
        // adapts `o.e` once
        let parse = check_ok("then event o.e[1];");
        let event = parse
            .syntax()
            .descendants()
            .find(|it| it.kind() == USAGE)
            .expect("the event is declared");
        assert!(event.children().any(|it| it.kind() == MULTIPLICITY));
    }

    #[test]
    fn minimal_definition() {
        let parse = check_ok("part def Vehicle;");
        let tree = format!("{:#?}", parse.syntax());
        let expected = r#"SOURCE_FILE@0..17
  DEFINITION@0..17
    PART_KW@0..4 "part"
    WHITESPACE@4..5 " "
    DEF_KW@5..8 "def"
    WHITESPACE@8..9 " "
    NAME@9..16
      IDENT@9..16 "Vehicle"
    BODY@16..17
      SEMICOLON@16..17 ";"
"#;
        assert_eq!(tree, expected);
    }

    #[test]
    fn package_with_members() {
        check_ok(
            "package VehicleModel {\n    private import ScalarValues::*;\n    part def Vehicle {\n        attribute mass : Real = 1200.0;\n        part wheels : Wheel[4];\n    }\n}\n",
        );
    }

    #[test]
    fn specialization_and_redefinition() {
        check_ok("abstract part def PowerSource;");
        check_ok("part def Engine :> PowerSource, Producer { port fuelIn : FuelPort; }");
        check_ok("part e :>> engine { attribute :>> mass = 90.0; }");
        check_ok("part def Engine specializes PowerSource;");
        check_ok("ref part best subsets vehicles;");
    }

    #[test]
    fn docs_comments_aliases() {
        check_ok("package P { doc /* documented */ alias V for Q::Vehicle; }");
        check_ok("comment about Vehicle, Engine /* both of them */");
        check_ok("package P { // note\n //* block note */ part def X; }");
        check_ok("package P { /* bare comment */ }");
    }

    #[test]
    fn imports() {
        check_ok("private import A;");
        check_ok("public import A::B::C;");
        check_ok("private import all Q::*;");
        check_ok("protected import Q::**;");
        check_ok("private import Q::'quoted name';");
        check_ok("private import Q::* [@Safety];");
    }

    /// `QualifiedName = ('$' '::')? (NAME '::')* NAME`: the global root is
    /// a qualified name's first segment wherever a qualified name may go.
    #[test]
    fn the_global_root_starts_a_name_in_every_position() {
        check_ok("private import $::Objects::*;");
        check_ok("private import all $::A::B;");
        check_ok("alias O for $::Objects::Object;");
        check_ok_kerml("class E :> $::Objects::Object;");
        check_ok("attribute a = $::A::b;");
        check_ok("attribute b = $::A::b + 1;");
        // and it is a reference, not a literal
        let parse = check_ok("attribute a = $::A::b;");
        assert!(format!("{:#?}", parse.syntax()).contains("NAME_REF"));
    }

    /// A statement that reads its own name as a reference is a statement
    /// nothing can name -- and a reference to something that is not there.
    #[test]
    fn a_succession_and_a_transition_declare_their_names() {
        for text in [
            "succession s first a then b;",
            "transition t first a then b;",
            "transition <t1> t first a then b;",
        ] {
            let parse = check_ok(text);
            let tree = format!("{:#?}", parse.syntax());
            assert!(
                tree.contains("NAME@"),
                "{text} has no declared name:\n{tree}"
            );
        }
        // a nameless one still reads `a` as where it starts
        let tree = format!("{:#?}", check_ok("succession first a then b;").syntax());
        assert!(!tree.contains("NAME@"), "{tree}");
    }

    /// Every error-recovery arm keeps the full text and reports something.
    #[test]
    fn error_paths_recover() {
        for text in [
            "standard;",                 // `standard` without `package`
            "part x",                    // missing body at EOF
            "part x % ;",                // junk token in a declaration
            "part x : ;",                // missing type name
            "import *;",                 // wildcard head
            "import A::%;",              // junk after `::`
            "alias a for ;",             // missing alias target
            "attribute a = new ;",       // `new` without type
            "attribute b = (1, 2, );",   // trailing comma sequence
            "attribute c = x-> ;",       // arrow without function name
            "attribute d = a[1, 2];",    // multi-index
            "attribute e = x istype 5;", // classification with non-name
            "attribute f = f(%%);",      // broken argument
            "attribute g = f(redefines x = 1);",
            "attribute h = f(y = 2);",
            "calc sum(in x);", // usage with parameter list
            "action def A (part p : P, q :> r, s :>> t, u ::> v, w[2], k = 1 ordered);",
            "doc",                     // missing comment body
            "part p { @ }",            // annotation without name
            "#;",                      // stray hash
            "part x =",                // value at EOF
            "part y [1",               // unterminated multiplicity
            "part def <s",             // unterminated short name
            "perform action f(in x);", // adapter with parameter list
            "import ;",                // import without a target
            "attribute i = a[];",      // empty index
        ] {
            let parse = parse(text);
            assert_eq!(parse.syntax().text().to_string(), text, "lossless: {text}");
        }
    }

    /// Nesting past the limit must not take the process down: the recursion
    /// would overflow the stack while parsing, and where the tree is built by
    /// a loop instead it would overflow again when rowan dropped it.
    #[test]
    fn nesting_past_the_limit_is_reported_once_and_left_flat() {
        for text in [
            format!("part def A {{{}", "part b {".repeat(20_000)),
            format!("attribute x = {};", "(".repeat(50_000)),
            format!("attribute x = a{};", ".a".repeat(20_000)),
            format!("attribute x = 1{};", " + 1".repeat(20_000)),
            format!("attribute x = f{};", "(1)".repeat(20_000)),
        ] {
            let parse = parse(&text);
            assert_eq!(parse.syntax().text().to_string(), text, "lossless");
            let deep: Vec<_> = parse
                .errors()
                .iter()
                .filter(|e| e.message.contains("nested more than"))
                .collect();
            assert_eq!(deep.len(), 1, "for {}...", &text[..20]);
            // and nothing is said after it
            assert_eq!(parse.errors().last(), deep.first().copied());
            // the tree is shallow enough to walk -- and to drop
            let deepest = parse
                .syntax()
                .descendants()
                .map(|node| node.ancestors().count())
                .max()
                .unwrap();
            assert!(deepest <= MAX_DEPTH + 8, "{deepest} levels");
        }
    }

    /// `part a0 part a1 part a2 ... ;` must not nest each declaration in
    /// the one before it until the depth limit gives up. Each is a
    /// declaration of its own that is missing its `;`, so nothing nests.
    #[test]
    fn declarations_run_together_are_siblings_not_a_nest() {
        let text = (0..20_000).fold(String::new(), |text, n| text + &format!("part a{n} ")) + ";";
        let parse = parse(&text);
        assert_eq!(parse.syntax().text().to_string(), text, "lossless");
        assert!(parse
            .errors()
            .iter()
            .all(|e| !e.message.contains("nested more than")));
        assert_eq!(
            parse
                .errors()
                .iter()
                .filter(|e| e.message.contains("not ended"))
                .count(),
            19_999
        );
        assert_eq!(parse.syntax().children().count(), 20_000);
    }

    /// A definition named after a reserved word must not lose its name,
    /// as `element_tail` sweeping the keyword up would, silently, because
    /// nothing asked for a name. The word is kept -- as the name it
    /// was written as, so an editor can still find and rename it -- and
    /// the message says how to spell it.
    #[test]
    fn a_reserved_word_where_a_definition_is_named() {
        for (text, word) in [
            ("part def frame;", "frame"),
            ("part def action;", "action"),
            // a word the modifier loop would otherwise have taken
            ("part def end;", "end"),
        ] {
            let parse = parse(text);
            assert_eq!(parse.syntax().text().to_string(), text, "lossless: {text}");
            let said: Vec<&str> = parse.errors().iter().map(|e| e.message.as_str()).collect();
            assert_eq!(
                said,
                [format!(
                    "`{word}` is reserved; write `'{word}'` to use it as a name"
                )],
                "for {text}"
            );
            // kept, so the name is still there to resolve and to rename
            let tree = format!("{:#?}", parse.syntax());
            assert!(tree.contains("NAME@"), "no name node for {text}:\n{tree}");
        }
    }

    /// A usage named after a reserved word loses its name the same way,
    /// and worse: `inout item frame : L;` read `frame` as the start of a
    /// framed concern, so the port came out with an anonymous concern and
    /// no item, and nothing was said. Where the token after the word
    /// confirms a declaration (`:`, `;`, a specialization), the word was
    /// meant as the name.
    #[test]
    fn a_reserved_word_where_a_usage_is_named() {
        for (text, word) in [
            ("item def L; port def P { inout item frame : L; }", "frame"),
            ("part def Q { part frame; }", "frame"),
            ("part def Q { attribute action :> x; }", "action"),
            ("part def Q { part end = y; }", "end"),
            ("part def V { variant part frame; }", "frame"),
            ("requirement r { subject frame : Q; }", "frame"),
        ] {
            let parse = parse(text);
            assert_eq!(parse.syntax().text().to_string(), text, "lossless: {text}");
            let said: Vec<&str> = parse.errors().iter().map(|e| e.message.as_str()).collect();
            assert_eq!(
                said,
                [format!(
                    "`{word}` is reserved; write `'{word}'` to use it as a name"
                )],
                "for {text}"
            );
        }
        check_ok("item def L; port def P { inout item 'frame' : L; }");
    }

    /// `UsagePrefix = UnextendedUsagePrefix UsageExtensionKeyword*`, and
    /// KerML's `FeaturePrefix` ends in its `PrefixMetadataMember`s the same
    /// way: a user-defined keyword comes after `variation`, `abstract`,
    /// `ref`, the direction and the rest, never before them.
    #[test]
    fn a_modifier_after_a_user_defined_keyword() {
        for (text, word) in [
            (
                "metadata def E; part def K; #E variation part km : K;",
                "variation",
            ),
            (
                "metadata def E; part def Q { #E abstract part p; }",
                "abstract",
            ),
            ("metadata def E; port def P { #E in item x; }", "in"),
            (
                "metadata def E; part def V { #E variant part w; }",
                "variant",
            ),
            (
                "metadata def E; part def V { variant #E abstract part w; }",
                "abstract",
            ),
        ] {
            let parse = parse(text);
            assert_eq!(parse.syntax().text().to_string(), text, "lossless: {text}");
            let said: Vec<&str> = parse.errors().iter().map(|e| e.message.as_str()).collect();
            assert_eq!(
                said,
                [format!(
                    "`{word}` comes before a user-defined keyword: write it first"
                )],
                "for {text}"
            );
        }
        check_ok("metadata def E; part def K; variation #E part km : K;");
        check_ok("metadata def E; part def V { variant #E part w; }");
        check_ok("metadata def E; port def P { in #E item x; }");
    }

    /// And the same words where they are doing their own job in the very
    /// position a name would take: `part` here is the parameter's kind,
    /// and `first` opens the succession's own clause. Both are written
    /// in the official corpus, which is why the check above is only
    /// where a definition is named and not wherever a name may stand.
    #[test]
    fn a_keyword_in_a_name_s_place_that_is_not_a_name() {
        check_ok("calc def C { in part : Engine; return part : Engine; }");
        check_ok("action def A { succession first [0..1] a then [1] b; }");
        // and a name that only needed quoting is taken as written
        check_ok("part def 'frame';");
    }

    /// A usage named after a reserved word, which the tail took as one
    /// more keyword of the declaration: the usage came out with no name,
    /// or as another kind of element, and nothing was said. The reference
    /// implementation refuses every one of these ("no viable alternative
    /// at input"); the word goes in quotes.
    #[test]
    fn a_reserved_word_before_what_follows_a_usages_name() {
        for (member, word) in [
            ("ref action join : A;", "join"),
            ("action fork : A;", "fork"),
            ("ref action merge : A;", "merge"),
            ("action decide : A;", "decide"),
            ("action perform : A;", "perform"),
            ("ref action send : A;", "send"),
            ("action terminate : A;", "terminate"),
            ("action loop : A;", "loop"),
            ("attribute to : Integer;", "to"),
            ("attribute accept : Integer;", "accept"),
            ("ref part join : T;", "join"),
            ("ref join : T;", "join"),
            ("exhibit state join : S;", "join"),
            ("perform action join : A;", "join"),
            ("event occurrence join : T;", "join"),
            ("part first : T;", "first"),
            ("attribute when [0..1];", "when"),
            ("attribute until :> base;", "until"),
            ("attribute to = 1;", "to"),
            ("state while;", "while"),
        ] {
            let text = format!("part def P {{ {member} }}");
            let parse = parse(&text);
            assert_eq!(parse.syntax().text().to_string(), text, "lossless: {text}");
            let said: Vec<&str> = parse.errors().iter().map(|e| e.message.as_str()).collect();
            assert_eq!(
                said,
                [format!(
                    "`{word}` is reserved; write `'{word}'` to use it as a name"
                )],
                "for {text}"
            );
            let at = parse.errors()[0].range;
            assert_eq!(&text[at], word, "said at the word, for {text}");
        }
        for (text, word) in [
            ("action def B { in to : T; }", "to"),
            ("calc def C { return join : T; }", "join"),
        ] {
            let said: Vec<String> = parse(text)
                .errors()
                .iter()
                .map(|e| e.message.clone())
                .collect();
            assert_eq!(
                said,
                [format!(
                    "`{word}` is reserved; write `'{word}'` to use it as a name"
                )],
                "for {text}"
            );
        }
        // in quotes each is the name
        check_ok("part def P { ref action 'join' : A; attribute 'to' : Integer; }");
    }

    /// The same words where the language writes them straight after the
    /// keywords of a usage with no name: as the node an action declares,
    /// a state's parallel regions, how a feature is ordered, its default,
    /// what a succession or a result says first. The reference
    /// implementation accepts each of these.
    #[test]
    fn a_keyword_after_a_usage_s_keywords_that_is_its_own() {
        check_ok("action def B { action accept : Sig; }");
        check_ok("action def B { action terminate; }");
        check_ok("action def B { action loop { } }");
        check_ok("action def B { first start; then merge; }");
        check_ok("action def B { then join; }");
        check_ok("state def S { state parallel { } }");
        check_ok("part def P { attribute ordered : Integer; }");
        check_ok("part def P { attribute default = 3; }");
        check_ok("calc def C { return part : Engine; return attribute : Real; }");
        check_ok("action def B { succession first [0..1] a then [1] b; }");
        // KerML's sufficiency marker on a feature without a name
        let kerml = parse_dialect("feature a; feature all = a;", crate::Dialect::KerML);
        assert!(kerml.ok(), "{:?}", kerml.errors());
    }

    #[test]
    fn error_recovery_keeps_text_and_reports() {
        let text = "part def { \n junk %% tokens \n part def Ok;";
        let parse = parse(text);
        assert!(!parse.errors().is_empty());
        assert_eq!(parse.syntax().text().to_string(), text);
    }

    #[test]
    fn directions_on_usages() {
        check_ok("port def P { in item x : X; out item y : Y; inout ref part z; }");
    }

    #[test]
    fn expressions() {
        check_ok("attribute a = 1 + 2 * 3;");
        check_ok("attribute b = (x >= 0) and not (y < z);");
        check_ok("attribute c = if x > 0 ? x else -x;");
        check_ok("attribute d = vals->select {in v; v > 0}->size();");
        check_ok("attribute e = 10 [SI::kg];");
        check_ok("attribute f = seq#(1);");
        check_ok("attribute g = a.b.c ** 2;");
        check_ok("attribute h = x istype Vehicle;");
        check_ok("constraint c { mass <= maxMass }");
    }

    #[test]
    fn calc_and_constraint_defs() {
        check_ok("calc def Force { in mass : Real; in acc : Real; mass * acc }");
        check_ok("constraint def MaxMass { actual <= allowed }");
        // a definition is not typed and takes no parameter list:
        // `DefinitionDeclaration = Identification SubclassificationPart?`
        assert!(!parse("calc def Sum(a : Real, b : Real) : Real { a + b }").ok());
        check_ok(
            "requirement def R { subject v : Vehicle; require constraint { v.mass < 100.0 } }",
        );
    }

    #[test]
    fn states_and_actions() {
        check_ok("state def S { entry; then idle; state idle; transition first idle accept sig then busy; state busy; }");
        check_ok("action def A (in x : X, out y : Y) { first start; then s1; action s1; send x to y via p; }");
        check_ok("part p { perform action a { assign x := x + 1; } exhibit state s parallel { } }");
    }

    /// What a message carries is the same thing whether or not a modifier
    /// came first; only the route through the parser differed.
    #[test]
    fn a_message_carries_a_payload_however_it_is_written() {
        let from_the_keyword = |text: &str| {
            let tree = format!("{:#?}", check_ok(text).syntax());
            let kinds: Vec<String> = tree
                .lines()
                .map(|line| line.trim().split('@').next().unwrap().to_string())
                .collect();
            let at = kinds.iter().position(|kind| kind == "MESSAGE_KW").unwrap();
            kinds[at..].to_vec()
        };
        assert_eq!(
            from_the_keyword("message m of x = v from a to b;"),
            from_the_keyword("abstract message m of x = v from a to b;")
        );
        check_ok("message messages : M;");
    }

    #[test]
    fn connections_and_flows() {
        check_ok("part p { connect w.hub to axle; bind a = b; flow of Fuel from tank.fuelOut to eng.fuelIn; }");
        check_ok("part p { message m of Sig from a to b; allocate x to y; }");
        check_ok("interface def I { end p1 : P; end p2 : ~P; }");
    }

    fn check_ok_kerml(text: &str) -> Parse {
        let parse = parse_dialect(text, crate::Dialect::KerML);
        assert_eq!(parse.errors(), &[], "unexpected errors for:\n{text}");
        assert_eq!(parse.syntax().text().to_string(), text, "lossless violated");
        parse
    }

    #[test]
    fn kerml_declarations() {
        check_ok_kerml("classifier Vehicle :> Thing { feature mass : Real; }");
        check_ok_kerml("datatype Real :> ScalarValue;");
        check_ok_kerml("function Plus { in a : Real; in b : Real; return : Real; }");
        check_ok_kerml("assoc struct Owns { end owner : Person; end owned : Thing; }");
        check_ok_kerml("feature f : T chains a.b;");
        check_ok_kerml("classifier A disjoint from B unions C, D;");
        check_ok_kerml("specialization s subtype A specializes B;");
        // SysML-only keywords are plain names in KerML
        check_ok_kerml("feature frame : Frame { feature entry : E; }");
    }

    #[test]
    fn metadata_and_extensions() {
        check_ok("@Safety;");
        check_ok("metadata def Safety { attribute level : Integer; }");
        check_ok("part p { @Safety { level = 3; } }");
        check_ok("#command action doIt;");
        check_ok("filter @Safety;");
    }

    #[test]
    fn short_names_and_quantities() {
        check_ok("attribute def <kg> Kilogram :> MassUnit;");
        check_ok("attribute <A> ampere : Ampere;");
    }

    #[test]
    fn requirements_and_cases() {
        check_ok("requirement r { subject s : System; assume constraint { s.ok } }");
        check_ok("use case def Drive { objective { doc /* drive */ } actor driver : Person; }");
        check_ok("analysis def Fuel { subject v : Vehicle; return fuelEconomy : Real; }");
        check_ok("verification def V { objective verifyMass { verify massReq; } }");
        check_ok("satisfy requirement massReq by vehicle;");
    }

    /// The loop variable of `action f for i in xs` is that declaration's
    /// own; it once leaked into the first member of the body, which then
    /// read its first operand as following a name.
    #[test]
    fn a_loop_variable_stays_with_its_loop() {
        check_ok("action f for i in xs { first a then b; }");
        check_ok("action f for i in xs { send S() to b; }");
        check_ok("action f for i in xs { assign x := 1; }");
        check_ok("action f for i in xs { bind a = b; }");
        check_ok("action f for i in xs { connect a to b; }");
    }

    /// `else if d { ... }` is an `if` of its own, handed to the first as
    /// its else branch, and not a loose `if d` followed by a second `else`.
    #[test]
    fn an_else_if_is_an_if_of_its_own() {
        let text = "action def A { if c { action x; } else if d { action y; } else { action z; } }";
        check_ok(text);
        let tree = parse(text).syntax();
        let ifs = tree
            .descendants()
            .filter(|node| node.kind() == CONTROL_STMT)
            .collect::<Vec<_>>();
        assert_eq!(ifs.len(), 2);
        assert_eq!(ifs[1].parent().as_ref(), Some(&ifs[0]));
        assert!(!ifs[0].children().any(|it| it.kind() == COND_EXPR));
        // the inner `if` has both of the bodies after its condition
        assert_eq!(ifs[1].children().filter(|it| it.kind() == BODY).count(), 2);
        check_ok("action def A { if c { action x; } else if d { action y; } }");
        check_ok("action def A { if a { } else if b { } else if c { } else { } }");
    }

    /// What may follow the kind keyword of a nameless declaration besides
    /// a name, and how many errors a name that is not one earns.
    #[test]
    fn a_nameless_declaration_may_go_on_without_a_name() {
        check_ok("action a { action if c { } }");
        check_ok_kerml("class C { inv false { y > 0 } }");
        check_ok_kerml("class C { inv true { y > 0 } }");
        check_ok_kerml("type ~ A;");
        check_ok_kerml("feature ~ B::f;");
        let count = |text: &str| parse(text).errors().len();
        // a declaration still being typed has one error, not two
        assert_eq!(count("part x"), 1);
        assert_eq!(count("part x y;"), 1);
        assert_eq!(count("attribute x 1;"), 1);
        // and what is no name is still said to be none
        assert_eq!(count("part 123;"), 1);
        assert_eq!(count("part x :: A;"), 1);
        assert!(parse("part x :: A;").errors()[0]
            .message
            .contains("expected the name it declares"));
    }

    /// Forms the grammar writes that were refused as errors.
    #[test]
    fn what_the_grammar_writes_is_read() {
        // `ActionBodyParameter = ( 'action' UsageDeclaration? )? '{' ... '}'`
        // straight after what an `if` or a `while` asks
        let branches = check_ok("action def A { if c action t { } else action e { } action z; }");
        let statement = branches
            .syntax()
            .descendants()
            .find(|it| it.kind() == CONTROL_STMT)
            .unwrap();
        // both bodies are the `if`'s, and what follows is beside it
        assert_eq!(
            statement
                .children()
                .map(|it| it.kind())
                .filter(|&it| it == USAGE)
                .count(),
            2
        );
        assert!(!statement.text().to_string().contains('z'));
        check_ok("action def A { if c action { } }");
        let loop_ = check_ok("action def A { while c action b { } until d; action z; }");
        let statements: Vec<String> = loop_
            .syntax()
            .descendants()
            .filter(|it| it.kind() == CONTROL_STMT)
            .map(|it| it.text().to_string())
            .collect();
        // the `until` closes the loop as it does after `loop action b { }`
        assert_eq!(statements, ["while c action b { }", "until d;"]);
        // `EnumeratedValue = 'enum'? Usage`, and `Identification` may open
        // with a short name
        check_ok("enum def Color { <r> red; }");
        check_ok("part def P { <a> b : T; }");
        // a `MultiplicityPart` alone is a `FeatureSpecializationPart`
        check_ok("part def P { x ordered; y nonunique : T; }");
        // `DefinitionDeclaration = Identification? SubclassificationPart?`
        check_ok("part def specializes X;");
        assert_eq!(parse("part def specializes;").errors().len(), 1);
        // `MetadataUsageDeclaration = ( Identification ( ':' | 'typed'
        // 'by' ) )? ...`, though SysML reserves no `typed`
        let metadata = check_ok("part def P { metadata m typed by M; }");
        let usage = metadata
            .syntax()
            .descendants()
            .filter(|it| it.kind() == USAGE)
            .last()
            .unwrap();
        let kinds: Vec<SyntaxKind> = usage.children().map(|it| it.kind()).collect();
        assert_eq!(kinds, [NAME, TYPING, BODY]);
        // `Invariant = ... 'inv' ( 'true' | isNegated ?= 'false' )?
        // FeatureDeclaration? ...`
        check_ok_kerml("class C { inv true x { y } }");
        check_ok_kerml("class C { inv false x { false } }");
        // `Conjugation = ( 'conjugation' Identification )? 'conjugate' ...`
        check_ok_kerml("class A; class B; conjugate A ~ B;");
    }

    /// The last usage in `text`, by the kinds of its children.
    /// `TypedBy = ':' FeatureType ( ',' FeatureType )*`, and what follows a
    /// list may be another specialization written with a symbol. `ref m :
    /// MessageTransfer, MessageAction :>> trigger` is the standard library's
    /// own: the second type was left a stray name and the feature was typed
    /// by the first alone.
    #[test]
    fn a_list_followed_by_a_specialization_keeps_every_name() {
        for (text, kind) in [
            ("part x : A, B :>> y;", TYPING),
            ("part x : A, B :> y;", TYPING),
            ("part x : A, B ::> y;", TYPING),
            ("part x :> a, b :>> y;", SUBSETTING),
            ("part x :>> a, b :> y;", REDEFINITION),
        ] {
            let parse = check_ok(text);
            let list = parse
                .syntax()
                .descendants()
                .find(|it| it.kind() == kind)
                .unwrap();
            let names = list.children().filter(|it| it.kind() == TYPE_REF).count();
            assert_eq!(names, 2, "{text}");
        }
        // and in a parameter list a name with a type of its own starts the
        // next parameter
        let parse = check_ok("calc def a(x : X, y : Y) { }");
        let typing = parse
            .syntax()
            .descendants()
            .find(|it| it.kind() == TYPING)
            .unwrap();
        assert_eq!(
            typing.children().filter(|it| it.kind() == TYPE_REF).count(),
            1
        );
    }

    fn last_usage_shape(parse: &Parse) -> Vec<SyntaxKind> {
        let usage = parse
            .syntax()
            .descendants()
            .filter(|it| it.kind() == USAGE)
            .last()
            .unwrap();
        usage.children().map(|it| it.kind()).collect()
    }

    /// `QualifiedName = ( '$' '::' )? ( Name '::' )* Name`, and every
    /// place a metadata definition is named takes a `QualifiedName`. The
    /// tests for one there asked for a name, so `@$::P::code { }` was
    /// turned away, `#$::P::code part y;` read as a stray `#` before an
    /// expression, and `metadata $::P::code { }` left the reference
    /// standing as an expression rather than the usage's type. An
    /// importer would otherwise have to write `metadata code_ : $::P::code`
    /// to get round it, instead of `@$::P::code`.
    #[test]
    fn a_metadata_definition_may_be_named_from_the_global_root() {
        let annotation = check_ok("part x { @$::P::code { } }");
        let reference = annotation
            .syntax()
            .descendants()
            .find(|it| it.kind() == METADATA_ANNOTATION)
            .and_then(|it| it.children().find(|it| it.kind() == QUALIFIED_NAME))
            .map(|it| it.text().to_string());
        assert_eq!(reference.as_deref(), Some("$::P::code"));
        check_ok("part x { @@$::P::code; }");

        let usage = check_ok("part x { metadata $::P::code { } }");
        assert_eq!(last_usage_shape(&usage), [TYPING, BODY]);
        let named = check_ok("part x { metadata c : $::P::code; }");
        assert_eq!(last_usage_shape(&named), [NAME, TYPING, BODY]);

        let prefixed = check_ok("part x { #$::P::code part y; }");
        assert!(prefixed
            .syntax()
            .descendants()
            .any(|it| it.kind() == PREFIX_METADATA && it.text() == "#$::P::code"));
        check_ok("#$::P::code part def D;");
        check_ok_kerml("#$::P::code class C;");
        check_ok_kerml("class C { @$::P::code; }");
        // a `$` that roots nothing is still no metadata definition
        assert!(!parse("part x { @$ { } }").errors().is_empty());
    }

    /// `metadata m defined by M;` names `m`: `DEFINED_BY = ':' | 'defined'
    /// 'by'` is how SysML spells the `:` of a typing, and a metadata usage
    /// is typed like any other. Only `:` and `typed by` were taken to
    /// mark the name, so this read as two typings, by `m` and by `M`, of
    /// a usage with no name at all.
    #[test]
    fn a_metadata_usage_defined_by_its_definition_is_named() {
        for text in [
            "part def P { metadata m defined by M; }",
            "part def P { metadata m typed by M; }",
            "part def P { metadata m : M; }",
        ] {
            assert_eq!(
                last_usage_shape(&check_ok(text)),
                [NAME, TYPING, BODY],
                "{text}"
            );
        }
        // `@` opens the same declaration; its name stands where the
        // definition does when there is no typing, and every spelling of
        // the typing follows it alike
        for text in [
            "part def P { @m defined by M; }",
            "part def P { @m typed by M; }",
            "part def P { @m : M; }",
        ] {
            assert_eq!(
                last_usage_shape(&check_ok(text)),
                [NAME, TYPING, BODY],
                "{text}"
            );
        }
        // and with nothing after it the name is still the definition
        assert_eq!(
            last_usage_shape(&check_ok("part def P { metadata M; }")),
            [TYPING, BODY]
        );
    }
}
