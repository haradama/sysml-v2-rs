//! Lexer, parser and lossless syntax tree for the SysML v2 / KerML textual
//! notation.
//!
//! The design follows rust-analyzer: a [`logos`]-based lexer feeds a
//! hand-written recursive-descent parser that builds a lossless
//! [`rowan`]-based concrete syntax tree (CST). Typed AST views over the CST
//! live in [`ast`]. Parsing never fails — bad input yields a tree that still
//! reproduces the source text exactly, plus [`Diagnostic`]s.
//!
//! ```
//! let parse = sysml_syntax::parse("part def Vehicle { attribute mass : Real; }");
//! assert!(parse.ok());
//!
//! use sysml_syntax::ast::{self, AstNode};
//! let file = ast::SourceFile::cast(parse.syntax()).unwrap();
//! let def = file.members().find_map(|m| match m {
//!     ast::Member::Definition(d) => Some(d),
//!     _ => None,
//! }).unwrap();
//! assert_eq!(def.name().unwrap().text(), "Vehicle");
//! ```

pub mod ast;
pub mod fmt;
mod kind;
mod lexer;
mod parser;
mod reserved;

pub use ast::{chain_base, is_name_chain};
pub use kind::{
    Reserved, SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken, SysMLLanguage, KEYWORDS,
};
pub use lexer::{lex, lex_dialect, Token};
pub use parser::{parse, parse_dialect, Parse};
pub use rowan::{TextRange, TextSize, TokenAtOffset};

/// The two textual notations sharing this syntax tree. Keywords of one
/// dialect are ordinary identifiers in the other (`frame` is a name in
/// KerML; `step` is a name in SysML).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Dialect {
    /// `.sysml` files
    #[default]
    SysML,
    /// `.kerml` files
    KerML,
}

impl Dialect {
    /// Pick a dialect from a file extension (defaults to SysML).
    pub fn from_extension(ext: &str) -> Dialect {
        if ext.eq_ignore_ascii_case("kerml") {
            Dialect::KerML
        } else {
            Dialect::SysML
        }
    }

    /// Pick a dialect from a file name or path, by its extension.
    ///
    /// The one place the rule lives: the formatter, the workspace and the
    /// corpus tests all use it, so that all of them ignore the case of
    /// the extension alike.
    pub fn from_path(path: impl AsRef<std::path::Path>) -> Dialect {
        path.as_ref()
            .extension()
            .and_then(|ext| ext.to_str())
            .map_or(Dialect::SysML, Dialect::from_extension)
    }

    /// Whether this dialect reads that kind as a keyword.
    ///
    /// The two disagree: `frame` is a name in KerML and a keyword in
    /// SysML, `step` the other way round.
    pub fn is_keyword(self, kind: SyntaxKind) -> bool {
        match self {
            Dialect::SysML => kind.is_sysml_keyword(),
            Dialect::KerML => kind.is_kerml_keyword(),
        }
    }
}

/// The name a name token denotes.
///
/// A basic name is itself. An unrestricted name is what stands between
/// its quotes with the escapes inside resolved, so `'it\'s'` is the
/// four characters `it's` and not six -- KerML says the escape sequences
/// "shall be replaced" by what they stand for. The syntax tree, the
/// model builder and the resolver each kept a copy of the quote
/// stripping that left the backslash in, and the three agreed with each
/// other only because none of them resolved anything.
pub fn unquote(text: &str) -> String {
    unquote_with(text, '\'')
}

/// What a comment says: the body the token writes, processed the way
/// KerML 8.2.3.3.2 says it shall be before it is the `body` of a
/// `Comment` or a `Documentation`.
///
/// - the initial `/*` and the final `*/` are removed;
/// - so is any white space straight after the `/*`, up to and including
///   the first line terminator;
/// - and on each line after that, the white space it begins with, then
///   one `*` if that is what is left first, then one space after it.
///
/// Nothing else is taken off: a body closed on a line of its own ends in
/// the line terminator before the `*/`, and `/* said */` says `said `
/// with the space before its `*/`, which is what the standard library's
/// own interchange files hold. Since every line loses the white space it
/// begins with, the same paragraph one level further in is the same
/// paragraph, which is what lets the formatter move a comment without
/// changing the model.
///
/// Takes the token's own text, delimiters and all. Line terminators come
/// out as `\n` whichever of the three the source wrote.
pub fn comment_text(raw: &str) -> String {
    // each end on its own: a file being typed into holds a comment that
    // has been opened and not yet closed, and what it says so far is
    // still what it says
    let text = raw.strip_prefix("/*").unwrap_or(raw);
    let text = text.strip_suffix("*/").unwrap_or(text);
    let blank = is_blank;
    let mut lines = every_line_of(text).into_iter();
    let mut said: Vec<&str> = Vec::new();
    match lines.next().map(|first| first.trim_start_matches(blank)) {
        // nothing but white space up to the first line terminator, which
        // goes with it -- unless the body ends there, with no terminator
        Some("") => {}
        Some(first) => said.push(first),
        None => {}
    }
    for line in lines {
        let rest = line.trim_start_matches(blank);
        let rest = rest.strip_prefix('*').unwrap_or(rest);
        said.push(rest.strip_prefix(' ').unwrap_or(rest));
    }
    said.join("\n")
}

/// The white space a line of a comment body may begin with and not say:
/// the lexical one, a space, a tab or a form feed. A NBSP or a U+3000 is
/// a character of the body like any other.
pub(crate) fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{c}')
}

/// The lines of `text`, broken at `\r\n`, a lone `\r` and `\n` alike,
/// with the one after the last terminator kept even when it is empty:
/// whether a body ends in a line terminator is part of what it says.
fn every_line_of(text: &str) -> Vec<&str> {
    let mut lines = lines_of(text);
    if text.is_empty() || text.ends_with(['\n', '\r']) {
        lines.push("");
    }
    lines
}

/// The whitespace every one of `lines` begins with.
///
/// What they share, character by character, and not the length of the
/// shortest indent: a tab under four spaces shares nothing with them,
/// and the shortest indent measured in bytes cut a U+3000 or a NBSP in
/// half. Being a prefix of every line is what lets each reader strip it
/// the same way.
/// The lines of `text`, broken at `\r\n`, a lone `\r` and `\n` alike.
///
/// `str::lines` breaks only at `\n`, so a comment written with old Mac
/// line endings read as one long line, and its interior was neither
/// re-indented nor taken off its margin.
pub(crate) fn lines_of(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\n' => {
                lines.push(&text[start..at]);
                start = at + 1;
            }
            b'\r' => {
                lines.push(&text[start..at]);
                if bytes.get(at + 1) == Some(&b'\n') {
                    at += 1;
                }
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

pub(crate) fn shared_indent(lines: &[&str]) -> String {
    let mut lines = lines
        .iter()
        .map(|line| &line[..line.len() - line.trim_start_matches(is_blank).len()]);
    let Some(first) = lines.next() else {
        return String::new();
    };
    let shared = lines.fold(first, |shared, indent| {
        let common = shared
            .char_indices()
            .zip(indent.chars())
            .find(|((_, a), b)| a != b)
            .map_or(shared.len().min(indent.len()), |((at, _), _)| at);
        &shared[..common]
    });
    shared.to_string()
}

/// A name the way the notation has to write it: as it is when it is a
/// basic name, quoted when it is not -- a keyword included, since `part`
/// written plainly reads back as the keyword rather than as a name.
/// Inside the quotes a backslash and a quote are escaped again, undoing
/// what [`unquote`] did when the name was read.
pub fn quote(name: &str) -> String {
    let basic = !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && SyntaxKind::from_keyword(name).is_none();
    if basic {
        return name.to_string();
    }
    let mut out = String::with_capacity(name.len() + 2);
    out.push('\'');
    for ch in name.chars() {
        match ch {
            '\\' | '\'' => {
                out.push('\\');
                out.push(ch);
            }
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('\'');
    out
}

/// A qualified name the way the notation has to write it, each segment
/// quoted where it needs to be: `'My Pkg'::'Wheel Unit'`. Joined plainly,
/// `My Pkg::Wheel Unit` does not parse, and `A::'B::C'` reads as the same
/// three segments as `A::B::C`.
pub fn quote_qualified<'a>(segments: impl IntoIterator<Item = &'a str>) -> String {
    segments
        .into_iter()
        .map(quote)
        .collect::<Vec<_>>()
        .join("::")
}

/// The names a qualified name is made of, as they are and not as they
/// were written: `'My Pkg'::'B::C'` is `My Pkg` and `B::C`. A `::` inside
/// quotes is part of the name, and splitting the text at every one read
/// `A::'B::C'` as three names.
pub fn split_qualified(text: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut chars = text.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        match ch {
            '\\' if quoted => {
                chars.next();
            }
            '\'' => quoted = !quoted,
            ':' if !quoted && chars.peek().is_some_and(|&(_, next)| next == ':') => {
                segments.push(unquote(&text[start..at]));
                chars.next();
                start = at + 2;
            }
            _ => {}
        }
    }
    segments.push(unquote(&text[start..]));
    segments
}

/// The text a string literal denotes.
///
/// The same rule as [`unquote`], with double quotes: `"say \"hi\""` is
/// the eight characters `say "hi"`. Stripping the quotes by trimming
/// them off eats the escaped one at the end besides.
pub fn unquote_string(text: &str) -> String {
    unquote_with(text, '"')
}

fn unquote_with(text: &str, quote: char) -> String {
    let Some(inner) = text
        .strip_prefix(quote)
        .and_then(|inner| inner.strip_suffix(quote))
    else {
        return text.to_string();
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            // `\'`, `\"`, `\\`: the character itself
            Some(other) => out.push(other),
            // the lexer never ends a name on a lone backslash; a caller
            // handing over arbitrary text gets it back as written
            None => out.push('\\'),
        }
    }
    out
}

/// A parse or lex error with its byte range in the source text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Where in the source text it is about.
    pub range: TextRange,
    /// What is wrong, said in one sentence.
    pub message: String,
}

impl Diagnostic {
    pub(crate) fn new(range: &std::ops::Range<usize>, message: impl Into<String>) -> Self {
        Diagnostic {
            range: TextRange::new(
                TextSize::from(range.start as u32),
                TextSize::from(range.end as u32),
            ),
            message: message.into(),
        }
    }
}

/// Where a byte offset falls, counting lines and columns from one and
/// measuring the column in characters.
///
/// The command line prints this and the MCP server puts it in its
/// answers; a copy in each would differ in whether it counts
/// from zero. A language server needs a different measure -- the
/// protocol counts a column in UTF-16 code units -- and keeps its own.
///
/// The column is characters because that is what the command line's text
/// report counts: counted in bytes, `--format json` and the terminal gave
/// the same finding different columns on any line with a wide character
/// before it.
///
/// An offset handed in from elsewhere -- a diagnostic that has been
/// clipped -- need not land on a character boundary, and slicing the text
/// at one that does not is a panic; one inside a character is placed at
/// that character.
pub fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let prefix = &text[..offset];
    let line = prefix.matches('\n').count() + 1;
    let start = prefix.rfind('\n').map_or(0, |at| at + 1);
    (line, prefix[start..].chars().count() + 1)
}

#[cfg(test)]
mod line_col_tests {
    #[test]
    fn a_byte_offset_is_a_line_and_a_column_counting_from_one() {
        let text = "ab\ncd\n";
        assert_eq!(super::line_col(text, 0), (1, 1));
        assert_eq!(super::line_col(text, 2), (1, 3));
        assert_eq!(super::line_col(text, 3), (2, 1));
        // past the end is the end
        assert_eq!(super::line_col(text, 99), (3, 1));
    }

    #[test]
    fn a_column_counts_characters_not_bytes() {
        assert_eq!(super::line_col("あb", 3), (1, 2));
        assert_eq!(super::line_col("a\né😀名x", 11), (2, 4));
    }

    #[test]
    fn an_offset_inside_a_character_is_placed_at_that_character() {
        assert_eq!(super::line_col("あい", 1), (1, 1));
        assert_eq!(super::line_col("a\nあい", 6), (2, 2));
    }
}

#[cfg(test)]
mod comment_tests {
    use super::comment_text;

    /// KerML 8.2.3.3.2, note 1, line by line.
    #[test]
    fn a_body_is_processed_the_way_the_specification_says() {
        // "Remove the initial /* and final */ characters. Remove any
        // white space immediately after the initial /*, up to and
        // including the first line terminator (if any)."
        assert_eq!(comment_text("/* said */"), "said ");
        assert_eq!(comment_text("/*said*/"), "said");
        assert_eq!(comment_text("/* \t\n said */"), "said ");
        // "On each subsequent line of the text: strip initial white
        // space other than line terminators. Then, if the first
        // remaining character is "*", remove it. Then, if the first
        // remaining character is now a space, remove it."
        assert_eq!(
            comment_text(
                "/*\n * line one\n *   indented\n *no space\n     bare line\n ** two stars\n */"
            ),
            "line one\n  indented\nno space\nbare line\n* two stars\n"
        );
    }

    /// A body closed on a line of its own ends in the line terminator
    /// before its `*/`, as the bodies in the standard library's own
    /// interchange files do: `body="The transitions of this state that
    /// are state transitions.&#xA;"`.
    #[test]
    fn a_body_closed_on_its_own_line_ends_in_a_line_terminator() {
        assert_eq!(
            comment_text("/*\n * first\n * second\n */"),
            "first\nsecond\n"
        );
        assert_eq!(comment_text("/*\n * first\n * second */"), "first\nsecond ");
        assert_eq!(
            comment_text("/*\n * first\n *\n * second\n */"),
            "first\n\nsecond\n"
        );
    }

    /// Every line loses the white space it begins with, so the same
    /// paragraph drawn at another indentation is the same paragraph.
    #[test]
    fn a_margin_is_not_what_the_comment_says() {
        let close = "/*\n * first\n * second\n */";
        let far = "/*\n         * first\n         * second\n         */";
        assert_eq!(comment_text(far), comment_text(close));
        // and so does one drawn with no `*` down it: what is indented
        // inside it is indented by white space the rule takes off
        assert_eq!(
            comment_text("/*\n    first\n      indented\n    last\n*/"),
            "first\nindented\nlast\n"
        );
    }

    /// The first line stands after the `/*` and is not one of the lines
    /// "subsequent" to it: its `*` is what it says.
    #[test]
    fn what_follows_the_opening_delimiter_keeps_its_star() {
        assert_eq!(comment_text("/* first\n * second */"), "first\nsecond ");
        assert_eq!(comment_text("/** first\n * second */"), "* first\nsecond ");
        assert_eq!(comment_text("/* * first */"), "* first ");
    }

    /// White space is the lexical one -- a space, a tab, a form feed --
    /// and a NBSP or a U+3000 at the head of a line is part of the body.
    #[test]
    fn only_lexical_white_space_is_stripped() {
        assert_eq!(
            comment_text("/* first\n\u{3000}wide\n \t\u{c}two */"),
            "first\n\u{3000}wide\ntwo "
        );
        assert_eq!(comment_text("/* x\n\u{a0} A */"), "x\n\u{a0} A ");
    }

    #[test]
    fn nothing_at_all_and_a_body_not_yet_closed() {
        assert_eq!(comment_text("/**/"), "");
        assert_eq!(comment_text("/*  */"), "");
        assert_eq!(comment_text("/*\n*/"), "");
        // an unterminated body is what a half-written file holds
        assert_eq!(comment_text("/* open"), "open");
    }

    /// The three line terminators read alike, and come out as `\n`.
    #[test]
    fn a_line_ends_at_any_of_the_three_terminators() {
        let written = "/*\r\n * first\r\n * second\r\n */";
        assert_eq!(comment_text(written), "first\nsecond\n");
        assert_eq!(
            comment_text("/*\r * first\r * second\r */"),
            "first\nsecond\n"
        );
    }
}

#[cfg(test)]
mod name_tests {
    use super::{unquote, Dialect};

    #[test]
    fn an_unrestricted_name_is_what_its_quotes_hold_with_escapes_resolved() {
        assert_eq!(unquote("plain"), "plain");
        assert_eq!(unquote("'two words'"), "two words");
        assert_eq!(unquote("'it\\'s'"), "it's");
        assert_eq!(unquote("'a\\\\b'"), "a\\b");
        assert_eq!(unquote("'tab\\there'"), "tab\there");
        assert_eq!(unquote("'\\b\\f\\n\\r'"), "\u{8}\u{c}\n\r");
        // an escape the language does not define stands for its character
        assert_eq!(unquote("'\\q'"), "q");
        // text that is not a name token comes back as it was
        assert_eq!(unquote("'unterminated"), "'unterminated");
        assert_eq!(unquote("'ends in a backslash\\'"), "ends in a backslash\\");
    }

    #[test]
    fn a_dialect_is_read_off_the_extension_whatever_its_case() {
        assert_eq!(Dialect::from_path("Model.kerml"), Dialect::KerML);
        assert_eq!(Dialect::from_path("Model.KERML"), Dialect::KerML);
        assert_eq!(Dialect::from_path("dir.kerml/Model.sysml"), Dialect::SysML);
        assert_eq!(Dialect::from_path("noext"), Dialect::SysML);
        assert_eq!(
            Dialect::from_path(std::path::Path::new("/tmp/x.kerml")),
            Dialect::KerML
        );
    }
}

#[cfg(test)]
mod quoting_tests {
    use super::*;

    #[test]
    fn a_qualified_name_is_written_so_it_reads_back_as_the_same_names() {
        for segments in [
            vec!["A", "B", "C"],
            vec!["A", "B::C"],
            vec!["My Pkg", "Wheel Unit"],
            vec!["it's", "part", "2nd"],
            vec!["a\\b"],
        ] {
            let written = quote_qualified(segments.iter().copied());
            assert_eq!(split_qualified(&written), segments, "{written}");
        }
        assert_eq!(quote_qualified(["My Pkg", "x"]), "'My Pkg'::x");
        // a name that needs no quotes is asked for as it is either way
        assert_eq!(split_qualified("A::'B'::C"), ["A", "B", "C"]);
    }
}
