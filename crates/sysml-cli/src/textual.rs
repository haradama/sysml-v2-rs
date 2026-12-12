//! A model read from interchange JSON, written back out as the textual
//! notation.
//!
//! A document of the standard's JSON is an array of objects with UUIDs for
//! names, and what a reader wants to know of one is what a person would
//! have written: `part def Truck :> Vehicle { part :>> wheels[6]; }`. This
//! writes what a model holds the way the notation says it -- packages,
//! imports (filtered ones too), aliases, comments, definitions and usages
//! with their typings, specializations, subsettings, redefinitions,
//! multiplicities and values; connections, bindings, flows, messages,
//! successions, allocations and interfaces by the ends they connect, and
//! `then b;` where a succession follows the step before it; transitions
//! with their triggers, guards and effects; the action statements
//! (`accept`, `send`, `assign`, `if`, `while`, `loop`, `for`, the control
//! nodes, `terminate`); `perform`, `exhibit`, `include`, `satisfy`,
//! `assert`, events and the roles that refer to what plays them;
//! metadata, dependencies, filters and exposures; KerML's connectors and
//! its unions, intersections, differences, disjoinings, featurings and
//! inversions; and expressions -- and says of anything else that it was
//! not written, rather than guessing at it, since a wrong guess reads as a
//! model that says something it does not.
//!
//! An expression is written as the text it was written as where the
//! document keeps that (a `TextualRepresentation` in `sysml`, which is what
//! `sysml export` attaches to every one), and otherwise from what it is:
//! the operator and its arguments, what it invokes, what it refers to.
//! The text is preferred because it is exact: `v.m` and the feature `m`
//! it comes to are not the same thing, and a model that has resolved the
//! one may hold only the other.
//!
//! Every name it refers to something by is the name that would find it
//! from where it is written: the name alone where an import brings it in,
//! the path down from the nearest namespace around it that holds it --
//! which is how a private member is reached at all -- and the whole path,
//! from `$::` where something nearer answers to its first name, where
//! neither will do.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use sysml_model::{ElementId, ElementKind as K, Model, Role, Value, Vis};

/// One of the things a declaration says of itself before its body, as
/// the notation groups them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Said {
    /// `: T`
    Typed,
    /// `:> S`
    Specialized,
    /// `:>> R`
    Redefined,
    /// `::> F`
    Referenced,
    /// `crosses a.b`
    Crossed,
    /// `[m]`, with `ordered` and `nonunique` after it
    Counted,
    /// `~ T`
    Conjugated,
    /// `unions A, B` and the like, by the words it is written with: KerML
    /// has them after everything a type specializes
    Related(&'static str),
}

/// What came of writing a model out.
pub struct Written {
    /// The notation.
    pub sysml: String,
    /// Whether that is KerML rather than SysML: a model of classes and
    /// features is written in the dialect those keywords are in.
    pub kerml: bool,
    /// Each element that was left out, as its metaclass and the name of
    /// the element it is in.
    pub unwritten: Vec<(String, String)>,
}

/// Write `roots` and everything under them.
///
/// `outside` holds the elements that stand for something the document
/// only refers to, each with the name it is to be written as: they are
/// named where they are used and declared nowhere.
pub fn write(model: &Model, roots: &[ElementId], outside: &HashMap<ElementId, String>) -> Written {
    write_with(model, roots, outside, true)
}

/// [`write`], with `kept_text` saying whether an expression is written as
/// the text the document kept of it, where it kept one. Without, every
/// expression is written from what it is, as one from a document that
/// keeps no text is: an expression's text and its structure can be told
/// apart only by asking for each.
pub fn write_with(
    model: &Model,
    roots: &[ElementId],
    outside: &HashMap<ElementId, String>,
    kept_text: bool,
) -> Written {
    let mut writer = Writer {
        model,
        outside,
        named_by: chains_of_names(model),
        out: String::new(),
        unwritten: Vec::new(),
        kerml: false,
        structural: !kept_text,
        scope: None,
        borrower: std::cell::Cell::new(None),
        done: HashSet::new(),
        unnamed: HashSet::new(),
        importing: false,
    };
    for &root in roots {
        if outside.contains_key(&root) {
            continue;
        }
        // the namespace a workspace hangs its files off has no name and is
        // no declaration: what it holds is the top level of the text
        if model.kind(root) == K::Namespace && model.name(root).is_none() {
            writer.members(root, 0, &[]);
        } else {
            writer.member(root, 0);
        }
    }
    Written {
        sysml: writer.out,
        kerml: writer.kerml,
        unwritten: writer.unwritten,
    }
}

struct Writer<'m> {
    model: &'m Model,
    outside: &'m HashMap<ElementId, String>,
    /// The chains that stand for a name with dots in it, rather than
    /// being declared.
    named_by: HashSet<ElementId>,
    out: String,
    unwritten: Vec<(String, String)>,
    kerml: bool,
    /// Write every expression from what it is, never from the text it
    /// kept: what a document from another tool gets.
    structural: bool,
    /// The namespace the name being written is written in, which is what
    /// it is looked up from: the owner of the declaration being written.
    scope: Option<ElementId>,
    /// The element whose one reference is being named. It answers to
    /// the name of what it refers to -- `verify r;` is an `r` -- and is
    /// not found by the name it is itself asking for, so it does not
    /// stand between the reference and what is referred to.
    borrower: std::cell::Cell<Option<ElementId>>,
    /// What has been written already, as part of something before it:
    /// `then action b;` declares `b` and the succession to it at once.
    done: HashSet<ElementId>,
    /// Elements whose name the model gave them rather than the text: the
    /// `effect` of a transition and the `trigger` it accepts, which a
    /// model is built with and a declaration of that name is not.
    unnamed: HashSet<ElementId>,
    /// Whether what is being written is an import, whose name is looked up
    /// without the imports beside it: `import ScalarValues::Real;` is not
    /// `import Real;` for being in a package that imports it.
    importing: bool,
}

/// How a connector is written: the keyword its declaration takes, and the
/// clause that names its ends, with what stands between two of them.
struct Connects {
    /// `connection`, `binding`, ... -- written only where the connector
    /// has a declaration of its own: a name, a type, a multiplicity.
    keyword: &'static str,
    /// `connect`, `bind`, `first`, `allocate`, `from` ...
    lead: &'static str,
    /// `to`, `=`, `then`
    between: &'static str,
    /// Whether the clause may stand without the keyword in front of it:
    /// `connect a to b;` but not `from a to b;`.
    alone: bool,
}

impl Writer<'_> {
    /// Every member of `owner` that is a declaration of its own, one after
    /// another, but those in `skip`, which whatever owns them has said
    /// already. Relationships are said by the declaration they belong to.
    fn members(&mut self, owner: ElementId, depth: usize, skip: &[ElementId]) {
        for child in self.body_of(owner, skip) {
            self.member(child, depth);
        }
    }

    /// The members [`members`](Self::members) would write.
    fn body_of(&self, owner: ElementId, skip: &[ElementId]) -> Vec<ElementId> {
        self.model
            .owned(owner)
            .iter()
            .flat_map(|&child| {
                // `RelationshipBody = '{' ( ownedRelationship +=
                // OwnedAnnotation )* '}'`: the documentation an annotation
                // owns is written in the body of what it annotates
                let annotates = self.model.kind(child) == K::Annotation;
                let held = self.model.owned(child).iter().copied();
                let held: Vec<ElementId> = held
                    .filter(|&it| annotates && self.model.kind(it).is_a(K::AnnotatingElement))
                    .collect();
                match held.is_empty() {
                    true => vec![child],
                    false => held,
                }
            })
            .filter(|&child| {
                !self.outside.contains_key(&child)
                    && !self.said_in_the_header(child)
                    && !skip.contains(&child)
                    && !self.done.contains(&child)
            })
            .collect()
    }

    /// Whether a multiplicity range is the one its owner's heading writes
    /// in brackets, rather than a member of its own: `class M [1..3];`
    /// counts `M`, and `class M { multiplicity mm [1..3]; }` declares `mm`
    /// in it. Only a type has a heading to count it in (`TypeDeclaration
    /// = 'type' 'all'? Identification OwnedMultiplicity? ...`).
    fn counts(&self, range: ElementId) -> bool {
        let model = self.model;
        model.name(range).is_none()
            && model.maybe(range, "declaredShortName").is_none()
            && model
                .owner(range)
                .is_some_and(|owner| model.kind(owner).is_a(K::Type))
    }

    /// Whether `child` is said by the declaration that owns it, or is
    /// nothing the text says at all.
    fn said_in_the_header(&self, child: ElementId) -> bool {
        let model = self.model;
        let kind = model.kind(child);
        // what the toolchain implied, the reader of the text implies again
        if model.flag(child, "isImplied") {
            return true;
        }
        // `:> B` is said by the type it is about; a relationship declared
        // in a namespace, `specialization subtype A specializes B;`, is a
        // member of its own
        if let Some((source, _, _, _)) = relates(kind) {
            return match model.maybe(child, source) {
                Some(Value::Ref(source)) => Some(*source) == model.owner(child),
                // one that leaves its source to its owner is its owner's,
                // where the owner is something that specializes: a package
                // has no heading to say it in -- `PackageDeclaration =
                // 'package' Identification`
                _ => model
                    .owner(child)
                    .is_some_and(|owner| model.kind(owner).is_a(K::Type)),
            };
        }
        // the chain of features a name with dots in it stands for
        if self.named_by.contains(&child) {
            return true;
        }
        // what a transition leaves is said by its `first`
        if kind == K::Membership
            && model
                .owner(child)
                .is_some_and(|owner| model.kind(owner) == K::TransitionUsage)
        {
            return true;
        }
        // the multiplicity an end has without the text writing one: no
        // name and no bounds, and one thing by what it subsets. An
        // individual definition's is the same, and its keyword writes it:
        // `( isIndividual ?= 'individual' ownedRelationship +=
        // EmptyMultiplicityMember )?`. And so is the 1..1 a usage is by
        // default (SysML 7.6.3), which reading the text back declares
        // again.
        if kind == K::Multiplicity
            && model.name(child).is_none()
            && model.owner(child).is_some_and(|owner| {
                model.flag(owner, "isEnd")
                    || model.kind(owner).is_a(K::Usage)
                    || (model.flag(owner, "isIndividual")
                        && model.kind(owner).is_a(K::OccurrenceDefinition))
            })
        {
            return true;
        }
        // `multiplicity m [1..3];` declares a range of its own: the one a
        // heading says has no name, and is a type's -- a package has none
        // to say it in
        if kind == K::MultiplicityRange {
            return self.counts(child);
        }
        matches!(
            kind,
            K::FeatureTyping
                | K::ConjugatedPortTyping
                | K::Subclassification
                | K::Subsetting
                | K::Redefinition
                | K::ReferenceSubsetting
                | K::Specialization
                | K::Conjugation
                | K::CrossSubsetting
                | K::Unioning
                | K::Intersecting
                | K::Differencing
                | K::FeatureInverting
                | K::TypeFeaturing
                | K::FeatureValue
                | K::FeatureChaining
                // what a comment or metadata is about is said by it
                | K::Annotation
                // `~P` is declared by `port def P` without a word
                | K::ConjugatedPortDefinition
                | K::PortConjugation
        )
    }

    fn member(&mut self, elem: ElementId, depth: usize) {
        if !self.done.insert(elem) {
            return;
        }
        let saved = std::mem::replace(&mut self.scope, self.model.owner(elem));
        self.member_in_scope(elem, depth);
        self.scope = saved;
    }

    fn member_in_scope(&mut self, elem: ElementId, depth: usize) {
        let model = self.model;
        let kind = model.kind(elem);
        let indent = "    ".repeat(depth);
        // `specialization Gen subtype A specializes B;`, `disjoint A
        // from B;` -- a relationship between two things neither of
        // which is where it is written
        if let Some((source, target, declared, words)) = relates(kind) {
            let named = |prop: &str| match model.maybe(elem, prop) {
                Some(Value::Ref(it)) => self.feature_ref(*it),
                _ => None,
            };
            match (named(source), named(target)) {
                (Some(one), Some(other)) => {
                    let mut line = format!("{indent}{}", self.prefix(elem));
                    let (before, between) = words;
                    let called = self.called(elem).join(" ");
                    let _ = match (called.as_str(), kind) {
                        ("", _) => write!(line, "{before} {one} {between} {other}"),
                        // `featuring F of y by C;` names it in the
                        // middle of the one word
                        (_, K::TypeFeaturing) => {
                            write!(line, "featuring {called} of {one} by {other}")
                        }
                        _ => write!(line, "{declared} {called} {before} {one} {between} {other}"),
                    };
                    self.finish(line, elem, depth, &[]);
                }
                _ => self.leave_out(elem, &indent),
            }
            return;
        }
        match kind {
            K::Documentation | K::Comment => {
                let body = model
                    .maybe(elem, "body")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    // a body cannot hold the end of the comment it is in
                    .replace("*/", "* /");
                let mut line = format!("{indent}{}", self.prefix(elem));
                line.push_str(match kind {
                    K::Documentation => "doc",
                    _ => "comment",
                });
                if let Some(short) = model
                    .maybe(elem, "declaredShortName")
                    .and_then(Value::as_str)
                {
                    let _ = write!(line, " <{}>", sysml_syntax::quote(short));
                }
                if let Some(name) = model.name(elem) {
                    let _ = write!(line, " {}", sysml_syntax::quote(name));
                }
                let locale = model.maybe(elem, "locale").and_then(Value::as_str);
                // `comment about A` -- what it annotates, where that is not
                // what it is in
                let about = self.about(elem);
                if kind == K::Comment && !about.is_empty() {
                    match about
                        .iter()
                        .map(|&it| self.name_of(it))
                        .collect::<Option<Vec<_>>>()
                    {
                        Some(named) => {
                            let _ = write!(line, " about {}", named.join(", "));
                        }
                        None => {
                            self.leave_out(elem, &indent);
                            return;
                        }
                    }
                }
                if let Some(locale) = locale {
                    let _ = write!(line, " locale {}", string(locale));
                }
                let _ = writeln!(self.out, "{line} {}", comment(&body, &indent));
                return;
            }
            K::TextualRepresentation => {
                let language = model
                    .maybe(elem, "language")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let body = model
                    .maybe(elem, "body")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .replace("*/", "* /");
                let mut line = format!("{indent}{}rep", self.prefix(elem));
                if let Some(short) = model
                    .maybe(elem, "declaredShortName")
                    .and_then(Value::as_str)
                {
                    let _ = write!(line, " <{}>", sysml_syntax::quote(short));
                }
                if let Some(name) = model.name(elem) {
                    let _ = write!(line, " {}", sysml_syntax::quote(name));
                }
                let _ = writeln!(
                    self.out,
                    "{line} language {} {}",
                    string(language),
                    comment(&body, &indent)
                );
                return;
            }
            K::NamespaceImport | K::MembershipImport => {
                self.import(elem, depth, "import");
                return;
            }
            K::NamespaceExpose | K::MembershipExpose => {
                self.import(elem, depth, "expose");
                return;
            }
            K::ElementFilterMembership => {
                let condition = match model.maybe(elem, "condition") {
                    Some(Value::Ref(condition)) => Some(*condition),
                    _ => model.owned(elem).first().copied(),
                };
                match condition.and_then(|it| self.expr(it)) {
                    Some(said) => {
                        let _ = writeln!(self.out, "{indent}{}filter {said};", self.prefix(elem));
                    }
                    None => self.leave_out(elem, &indent),
                }
                return;
            }
            K::Dependency => {
                self.dependency(elem, &indent);
                return;
            }
            // `first start;` -- the step an action begins with, named. A
            // membership anywhere but in an action, or one of a short
            // name alone, is an alias
            K::Membership if self.begins(elem) => {
                let step = model.maybe(elem, "memberElement").and_then(Value::as_id);
                match step.and_then(|step| self.feature_ref(step)) {
                    Some(first) => {
                        let prefix = self.prefix(elem);
                        let _ = writeln!(self.out, "{indent}{prefix}first {first};");
                    }
                    None => self.leave_out(elem, &indent),
                }
                return;
            }
            // `AliasMember : Membership = MemberPrefix 'alias' ( '<'
            // memberShortName = NAME '>' )? ( memberName = NAME )? 'for'
            // memberElement = [QualifiedName] RelationshipBody` -- either
            // name may go unsaid
            K::Membership => {
                let target = match model.maybe(elem, "memberElement") {
                    Some(Value::Ref(target)) => self.name_of(*target),
                    _ => None,
                };
                let Some(target) = target else {
                    self.leave_out(elem, &indent);
                    return;
                };
                let mut line = format!("{indent}{}alias", self.prefix(elem));
                let (short, name) = self.alias_names(elem);
                if let Some(short) = short {
                    let _ = write!(line, " <{}>", sysml_syntax::quote(short));
                }
                if let Some(name) = name {
                    let _ = write!(line, " {}", sysml_syntax::quote(name));
                }
                let _ = write!(line, " for {target}");
                self.finish(line, elem, depth, &[]);
                return;
            }
            K::Multiplicity | K::MultiplicityRange => {
                if !self.multiplicity_member(elem, depth) {
                    self.leave_out(elem, &indent);
                }
                return;
            }
            _ => {}
        }
        // the trailing expression of a body is written as itself, last
        if model.member_role(elem) == Some(Role::Result) && kind.is_a(K::Expression) {
            match self.expr(elem) {
                Some(said) => {
                    let prefix = self.prefix(elem);
                    let _ = writeln!(self.out, "{indent}{prefix}{said}");
                }
                None => self.leave_out(elem, &indent),
            }
            return;
        }
        if kind == K::SuccessionAsUsage && self.then(elem, depth) {
            return;
        }
        if kind == K::TransitionUsage && self.transition_after(elem, depth) {
            return;
        }
        if let Some(connects) = connects(kind) {
            if self.connector(elem, depth, &connects) {
                return;
            }
        }
        let before = self.out.len();
        let written = match kind {
            K::TransitionUsage => self.transition(elem, depth),
            K::AcceptActionUsage => self.accept(elem, depth),
            K::SendActionUsage => self.send(elem, depth),
            K::AssignmentActionUsage => self.assign(elem, depth),
            K::IfActionUsage => self.if_action(elem, depth, false),
            K::WhileLoopActionUsage => self.while_loop(elem, depth),
            K::ForLoopActionUsage => self.for_loop(elem, depth),
            K::TerminateActionUsage => self.terminate(elem, depth),
            K::SatisfyRequirementUsage => self.satisfy(elem, depth),
            K::MetadataUsage | K::MetadataFeature => self.metadata(elem, depth),
            _ => match keyword(kind) {
                Some(keyword) => {
                    self.declaration(elem, depth, keyword);
                    true
                }
                None => false,
            },
        };
        if !written {
            // what was written of it before the part that could not be
            self.out.truncate(before);
            self.leave_out(elem, &indent);
        }
    }

    /// The short name and the name an alias gives what it is for. The
    /// standard keeps them as the `memberShortName` and the `memberName`
    /// of the membership, and a model built from the notation as what the
    /// membership itself is called.
    fn alias_names(&self, alias: ElementId) -> (Option<&str>, Option<&str>) {
        let said = |names: [&str; 2]| {
            names
                .into_iter()
                .find_map(|name| self.model.maybe(alias, name).and_then(Value::as_str))
        };
        (
            said(["memberShortName", "declaredShortName"]),
            said(["memberName", "declaredName"]),
        )
    }

    /// Whether a membership is `first a;`, the step an action begins with
    /// (`InitialNodeMember`), rather than an alias: it stands in an action
    /// and gives what it names no name.
    fn begins(&self, membership: ElementId) -> bool {
        let model = self.model;
        // and a step is a feature: `alias for Foo;` names a type
        let step = match model.maybe(membership, "memberElement") {
            Some(Value::Ref(step)) => model.kind(*step).is_a(K::Feature),
            _ => false,
        };
        step && self.alias_names(membership) == (None, None)
            && model.owner(membership).is_some_and(|owner| {
                let kind = model.kind(owner);
                // KerML has no such statement: its one is an alias
                kind.is_a(K::ActionDefinition) || kind.is_a(K::ActionUsage)
            })
    }

    /// `multiplicity m [1..3];` and `multiplicity m subsets n;`, KerML's
    /// multiplicities declared as members, or `false` for one that says
    /// neither its bounds nor what it subsets.
    fn multiplicity_member(&mut self, elem: ElementId, depth: usize) -> bool {
        let model = self.model;
        let mut line = format!("{}{}multiplicity", "    ".repeat(depth), self.prefix(elem));
        if let Some(short) = model
            .maybe(elem, "declaredShortName")
            .and_then(Value::as_str)
        {
            let _ = write!(line, " <{}>", sysml_syntax::quote(short));
        }
        if let Some(name) = model.name(elem) {
            let _ = write!(line, " {}", sysml_syntax::quote(name));
        }
        let mut skip = Vec::new();
        if model.kind(elem) == K::MultiplicityRange {
            let Some(bounds) = self.multiplicity(elem) else {
                return false;
            };
            let _ = write!(line, " {bounds}");
            skip = model
                .owned(elem)
                .iter()
                .copied()
                .filter(|&it| model.kind(it).is_a(K::Expression))
                .collect();
        } else {
            let mut subsets = String::new();
            self.header(elem, &mut subsets, false);
            if subsets.is_empty() {
                return false;
            }
            line.push_str(&subsets);
        }
        self.kerml = true;
        self.finish(line, elem, depth, &skip);
        true
    }

    /// `keyword name : T :> S [m] = v { ... }`, with what goes in front of
    /// it -- visibility, role, direction and the flags.
    fn declaration(&mut self, elem: ElementId, depth: usize, keyword: &str) {
        let model = self.model;
        let kind = model.kind(elem);
        let indent = "    ".repeat(depth);
        if kerml_only(kind) {
            self.kerml = true;
        }
        let mut words: Vec<String> = Vec::new();
        let prefix = self.prefix(elem);
        if !prefix.is_empty() {
            words.push(prefix.trim_end().to_string());
        }
        // `member feature f;` -- a feature a type owns without its being a
        // feature of it, which SysML has no word for
        if self.owned_but_not_featured(elem) {
            if kind.is_a(K::Usage) {
                self.leave_out(elem, &indent);
                return;
            }
            words.push("member".to_string());
        }
        let role = model.member_role(elem);
        let said = match role {
            Some(Role::Subject) => "subject",
            Some(Role::Actor) => "actor",
            Some(Role::Stakeholder) => "stakeholder",
            Some(Role::Objective) => "objective",
            Some(Role::Return) => "return",
            // the literals of an enumeration are its variants, and are
            // written as nothing more than literals
            Some(Role::Variant) if self.in_enumeration(elem) => "",
            Some(Role::Variant) => "variant",
            Some(Role::Entry) => "entry",
            Some(Role::Do) => "do",
            Some(Role::Exit) => "exit",
            Some(Role::Assume) => "assume",
            Some(Role::Require) => "require",
            Some(Role::Frame) => "frame",
            Some(Role::Verify) => "verify",
            Some(Role::Render) => "render",
            Some(Role::Result) | None => "",
        };
        if !said.is_empty() {
            words.push(said.to_string());
        }
        // a parameter's role says its direction, and the notation will not
        // have it said twice
        let parameter = matches!(
            role,
            Some(Role::Subject | Role::Actor | Role::Stakeholder | Role::Return | Role::Objective)
        );
        let direction = model.direction(elem).filter(|_| !parameter);
        // an enumeration is a variation of its literals, and says so by
        // being one: `enum def` writes neither word
        // a message is an abstract flow, and says so by its keyword
        let message = self.message(elem);
        let keyword = if message { "message" } else { keyword };
        let in_role = matches!(role, Some(Role::Entry | Role::Do | Role::Exit))
            // `do action e` on a transition the same way
            || sysml_model::transition_role(model, elem) == Some("effect");
        // `entry action warmUp { }` declares the action it performs: the
        // word that says where it stands is the performance, and `perform`
        // is not written beside it (`EntryActionMember`, `ActionUsage`
        // inside `StateActionUsage`)
        let keyword = match kind {
            K::PerformActionUsage if in_role => "action",
            // `inv false { ... }` -- `'inv' ( 'true' | isNegated ?= 'false' )?`
            K::Invariant if model.flag(elem, "isNegated") => "inv false",
            K::LibraryPackage if model.flag(elem, "isStandard") => "standard library package",
            _ => keyword,
        };
        let kerml = !kind.is_a(K::Usage) && !kind.is_a(K::Definition);
        let (before, prefixed) = self.before_the_keyword(elem, !parameter);
        let tagged = before.last().is_some_and(|it| it.starts_with('#'));
        // `def X;` says no kind, where the metadata that would is not to
        // be named
        if kind == K::Definition && !tagged {
            self.leave_out(elem, &indent);
            return;
        }
        words.extend(before);
        let mut prefixed = prefixed;
        // `render asTreeDiagram;`, `verify r;`, `require c;` -- a role
        // that refers to what plays it, rather than declaring it
        let refers = matches!(
            role,
            Some(Role::Render | Role::Verify | Role::Frame | Role::Require | Role::Assume)
        ) && self.declared(elem).is_none()
            && model.maybe(elem, "declaredShortName").is_none();
        // `verify r;` held only as what the case verifies: the requirement
        // usage refers to nothing, and saying `verify requirement;` of it
        // would say the case verifies a requirement of its own
        let verified = match (role, refers) {
            (Some(Role::Verify), true) if self.only_referenced(elem).is_none() => {
                self.verified_here(elem)
            }
            _ => None,
        };
        match verified {
            Some(Some(target)) => {
                words.push(target);
                let line = format!("{indent}{}", words.join(" "));
                self.finish(line, elem, depth, &prefixed);
                return;
            }
            Some(None) => {
                self.leave_out(elem, &indent);
                return;
            }
            None => {}
        }
        if let Some(target) = refers.then(|| self.only_referenced(elem)).flatten() {
            words.push(target);
            let mut line = words.join(" ");
            self.header(elem, &mut line, true);
            let line = format!("{indent}{}", line.trim_start());
            self.finish(line, elem, depth, &prefixed);
            return;
        }
        // `perform x;` -- a performance, exhibition, inclusion or event of
        // no name of its own is written as the one thing it refers to
        let shorthand = performs(kind).and_then(|word| {
            let anonymous =
                self.declared(elem).is_none() && model.maybe(elem, "declaredShortName").is_none();
            anonymous
                .then(|| self.only_referenced(elem))
                .flatten()
                .map(|target| (word, target))
        });
        if let Some((word, target)) = shorthand {
            match kind == K::AssertConstraintUsage && model.flag(elem, "isNegated") {
                true => words.push(format!("{word} not {target}")),
                // `do senseTemperature;` performs what it names
                false if in_role && kind == K::PerformActionUsage => words.push(target),
                false => words.push(format!("{word} {target}")),
            }
            let mut line = format!("{indent}{}", words.join(" "));
            self.header(elem, &mut line, true);
            self.finish(line, elem, depth, &prefixed);
            return;
        }
        if kind == K::AssertConstraintUsage && model.flag(elem, "isNegated") {
            words.push("assert not constraint".to_string());
        } else if kind == K::OccurrenceUsage && self.portion(elem).is_some() {
            // `timeslice t;` is an occurrence of no other word, and
            // `snapshot part p;` a part
        } else if kind == K::ReferenceUsage
            && (direction.is_some() || parameter || tagged)
            // `end derived ref #M x;`: after the cross feature of an end the
            // word says where the end's own declaration begins, before the
            // metadata of the end
            && !sysml_model::owned_cross_feature(model, elem).is_some_and(|it| prefixed.contains(&it))
        {
        } else if kind == K::ReferenceUsage && tagged {
            let at = words
                .iter()
                .position(|it| it.starts_with('#'))
                .unwrap_or(words.len());
            words.insert(at, "ref".to_string());
            // `in x : T;` -- a parameter is a reference, and the word
            // that would say so is not written; nor is it between the
            // metadata in front of a usage and what it declares, `#M x;`
        } else if kind == K::ReferenceUsage
            && self.declared(elem).is_none()
            && self.redefines(elem)
            && !self.typed_first(elem)
        {
            // `:>> m = 2;` is a reference of no keyword -- unless its type
            // is said first, `ref : Real :>> m;`, since `: Real` begins
            // nothing
        } else {
            // a role written alone stands for a reference: `subject v :
            // V;`, but `return attribute r : R;` says what it is
            // `ActorUsage : PartUsage = 'actor' UsageExtensionKeyword*
            // Usage`, the same of a stakeholder, and an objective is a
            // requirement with no more said: the role is the keyword
            // (a usage of no kind of its own has none to say)
            let role_says = matches!(
                (role, kind),
                (Some(Role::Actor | Role::Stakeholder), K::PartUsage)
                    | (Some(Role::Objective), K::RequirementUsage)
            );
            words.extend((!role_says && !keyword.is_empty()).then(|| keyword.to_string()));
        }
        // `class all C;` -- a type whose every instance is one; SysML writes
        // no such word, and a definition it implies one of says nothing
        if model.flag(elem, "isSufficient") && kerml {
            words.push("all".to_string());
        }
        if let Some(short) = model
            .maybe(elem, "declaredShortName")
            .and_then(Value::as_str)
        {
            words.push(format!("<{}>", sysml_syntax::quote(short)));
        }
        if let Some(name) = self.declared(elem) {
            words.push(sysml_syntax::quote(name));
        }
        // `entry;` -- an entry action that is nothing more
        if matches!(role, Some(Role::Entry | Role::Do | Role::Exit))
            && kind == K::ActionUsage
            && self.declared(elem).is_none()
            && self.body_of(elem, &[]).is_empty()
        {
            let mut header = String::new();
            self.header(elem, &mut header, false);
            if header.is_empty() {
                let _ = writeln!(self.out, "{indent}{prefix}{said};");
                return;
            }
        }
        let mut line = words.join(" ");
        self.header(elem, &mut line, false);
        // `message m of T;` -- a flow with no ends to name still says what
        // it carries
        if let Some(&carried) = model
            .owned(elem)
            .iter()
            .find(|&&it| model.kind(it) == K::PayloadFeature)
        {
            if let Some(payload) = self.payload(carried) {
                let _ = write!(line, " of {payload}");
                prefixed.push(carried);
            }
        }
        let line = format!("{indent}{}", line.trim_start());
        // `state s parallel { ... }` -- the word stands before the body,
        // which it then has to have
        if model.flag(elem, "isParallel") {
            let _ = writeln!(self.out, "{line} parallel {{");
            self.members(elem, depth + 1, &prefixed);
            let _ = writeln!(self.out, "{indent}}}");
            return;
        }
        self.finish(line, elem, depth, &prefixed);
    }

    /// Whether the first thing a declaration says of itself is its type.
    fn typed_first(&self, elem: ElementId) -> bool {
        let model = self.model;
        let said = model.owned(elem).iter().copied().find(|&it| {
            !model.flag(it, "isImplied")
                && (model.kind(it).is_a(K::Specialization) || model.kind(it) == K::Conjugation)
        });
        said.is_some_and(|it| model.kind(it).is_a(K::FeatureTyping))
    }

    /// Whether a type owns a feature without its being a feature of it.
    fn owned_but_not_featured(&self, elem: ElementId) -> bool {
        let model = self.model;
        model.owning_member(elem)
            && model.kind(elem).is_a(K::Feature)
            && model
                .owner(elem)
                .is_some_and(|owner| model.kind(owner).is_a(K::Type))
            && !model.flag(elem, "isEnd")
    }

    /// The words in front of the keyword of a definition, a usage or a
    /// feature, in the order each notation takes them, and what it owns
    /// that they say: KerML's `const end feature b;` and `in derived var
    /// feature v;`, SysML's `derived constant ref individual snapshot #M
    /// part p;` and `end [1] item a;`. `directed` is whether the notation
    /// has its direction said.
    fn before_the_keyword(
        &mut self,
        elem: ElementId,
        directed: bool,
    ) -> (Vec<String>, Vec<ElementId>) {
        let model = self.model;
        let kind = model.kind(elem);
        let flag = |name: &str| model.flag(elem, name);
        let mut words: Vec<String> = Vec::new();
        let mut said = Vec::new();
        let end = flag("isEnd");
        let direction = model.direction(elem).filter(|_| directed);
        words.extend(direction.filter(|_| !end).map(str::to_string));
        // an enumeration is a variation of its literals, and a message an
        // abstract flow: their keywords say so
        let quiet = kind == K::EnumerationDefinition;
        let abstract_unsaid = quiet || self.message(elem);
        let mut modifiers: Vec<&str> = Vec::new();
        match (kind.is_a(K::Usage) || kind.is_a(K::Definition), end) {
            (false, true) => {
                modifiers.extend(flag("isConstant").then_some("const"));
                modifiers.push("end");
            }
            (false, false) => {
                modifiers.extend(flag("isDerived").then_some("derived"));
                modifiers.extend(flag("isAbstract").then_some("abstract"));
                let part = [("isComposite", "composite"), ("isPortion", "portion")];
                let varies = [("isConstant", "const"), ("isVariable", "var")];
                for one_of in [part, varies] {
                    modifiers.extend(one_of.iter().find(|it| flag(it.0)).map(|it| it.1));
                }
            }
            // "A Usage parsed with isEnd = true for which mayTimeVary =
            // true must also have isConstant set to true, even though this
            // is not explicitly notated": an end that is constant is one
            // the notation leaves it unsaid of -- but for one of nothing
            // that varies, which says so itself
            (true, _) => {
                let varies_in = model
                    .owner(elem)
                    .is_some_and(|it| model.kind(it).is_a(K::Type));
                let unsaid = end && (varies_in || self.cross_feature(elem).is_some());
                modifiers.extend(end.then_some("end"));
                modifiers.extend(flag("isDerived").then_some("derived"));
                // `abstract` goes without saying of a variation
                let varies = flag("isVariation") && !quiet;
                modifiers.extend(varies.then_some("variation"));
                let is_abstract = flag("isAbstract") && !flag("isVariation");
                modifiers.extend((is_abstract && !abstract_unsaid).then_some("abstract"));
                modifiers.extend((flag("isConstant") && !unsaid).then_some("constant"));
            }
        }
        words.extend(modifiers.iter().map(|it| it.to_string()));
        words.extend(direction.filter(|_| end).map(str::to_string));
        // `end [1] port p;` -- the cross feature of an end, after `end`
        if let Some((feature, declared)) = self.cross_feature(elem).filter(|_| end) {
            words.push(declared);
            said.push(feature);
        }
        // a usage of a kind that composes, held by reference, says so
        if self.referential(elem) && !end {
            words.push("ref".to_string());
        }
        if flag("isIndividual") {
            words.push("individual".to_string());
        }
        words.extend(self.portion(elem).map(str::to_string));
        // `#service def X;` -- a definition or usage of no kind of its own,
        // or an `if` or a loop, whose braces are not its own body, is
        // written with the metadata that says what it is in front
        let (tagged, tags) = self.prefix_metadata(
            elem,
            matches!(kind, K::Definition | K::Usage) || sysml_model::structured_node(kind),
        );
        words.extend(tagged);
        said.extend(tags);
        (words, said)
    }

    /// Whether a flow is a message: one handed the events it runs between,
    /// or one that runs between nothing and is abstract -- and not for
    /// being a variation, which is abstract too. `abstract flow from a to
    /// b;` has ends, as a flow does.
    fn message(&self, elem: ElementId) -> bool {
        let model = self.model;
        if model.kind(elem) != K::FlowUsage {
            return false;
        }
        let members = model.owned(elem);
        members
            .iter()
            .any(|&it| sysml_model::message_event(model, it))
            || model.flag(elem, "isAbstract")
                && !model.flag(elem, "isVariation")
                && !members.iter().any(|&it| model.flag(it, "isEnd"))
    }

    /// `snapshot` or `timeslice`, of a usage that is one.
    fn portion(&self, elem: ElementId) -> Option<&str> {
        let model = self.model;
        model
            .maybe(elem, "portionKind")
            .and_then(Value::as_str)
            .filter(|_| model.flag(elem, "isPortion"))
    }

    /// The metadata a declaration is written with in front, `#M`, and the
    /// elements that says.
    ///
    /// Metadata of no name, no body and nothing it is `about` is one model
    /// written either way -- `#M part p;` or `part p { @M; }` -- but for
    /// where it stands among what the declaration owns: in front, it is
    /// owned ahead of the typing and the specializations, and in the body
    /// after them. So it is written in front where it is held ahead of
    /// anything the heading says, and `always` for a definition or usage
    /// of no kind of its own, which is nothing without it.
    fn prefix_metadata(&mut self, elem: ElementId, always: bool) -> (Vec<String>, Vec<ElementId>) {
        let model = self.model;
        let owned = model.owned(elem);
        let annotates =
            |it: ElementId| matches!(model.kind(it), K::MetadataUsage | K::MetadataFeature);
        let mut words = Vec::new();
        let mut said = Vec::new();
        for (at, &child) in owned.iter().enumerate() {
            if !annotates(child)
                || model.name(child).is_some()
                || !self.body_of(child, &[]).is_empty()
                || !self.about(child).is_empty()
            {
                continue;
            }
            // what `about` says is owned after the body, wherever it is
            // written
            let before_the_heading = owned[at + 1..].iter().any(|&later| {
                !model.flag(later, "isImplied")
                    && !annotates(later)
                    && model.kind(later) != K::Annotation
                    && (self.said_in_the_header(later)
                        // `#M flow of T;`: what a flow carries is said
                        // after its keyword
                        || model.kind(later) == K::PayloadFeature
                        || model.kind(elem).is_a(K::Type)
                            && sysml_model::relates_through(model, later))
            });
            if !always && !before_the_heading {
                continue;
            }
            let typed = model.owned(child).iter().find_map(|&rel| {
                match (model.kind(rel), model.maybe(rel, "type")) {
                    (K::FeatureTyping, Some(Value::Ref(ty))) => Some(*ty),
                    _ => None,
                }
            });
            // the metadata is a member of what it annotates, and its
            // type is found from there: `#X feature f { doc X /* */ }`
            // finds the `doc`
            let saved = self.scope.replace(elem);
            let named = typed.and_then(|ty| self.typed_by(ty));
            self.scope = saved;
            if let Some(named) = named {
                words.push(format!("#{named}"));
                said.push(child);
            }
        }
        (words, said)
    }

    /// End a declaration: with `;` where nothing more is said of it, and
    /// otherwise with its members in braces.
    fn finish(&mut self, line: String, elem: ElementId, depth: usize, skip: &[ElementId]) {
        let indent = "    ".repeat(depth);
        if self.body_of(elem, skip).is_empty() {
            let _ = writeln!(self.out, "{};", line.trim_end());
            return;
        }
        let _ = writeln!(self.out, "{} {{", line.trim_end());
        self.members(elem, depth + 1, skip);
        let _ = writeln!(self.out, "{indent}}}");
    }

    /// What a typing names: a type, or the chain of features that is one.
    fn typed_by(&self, ty: ElementId) -> Option<String> {
        match self.chain(ty).is_empty() {
            true => self.type_name(ty),
            false => self.feature_ref(ty),
        }
    }

    /// The short name an element declares.
    fn short_name(&self, elem: ElementId) -> Option<&str> {
        self.model
            .maybe(elem, "declaredShortName")
            .and_then(Value::as_str)
    }

    /// The name an element declares, as the text would write it.
    fn declared(&self, elem: ElementId) -> Option<&str> {
        match self.unnamed.contains(&elem) {
            true => None,
            false => self.model.name(elem),
        }
    }

    /// Visibility, as the words in front of a member.
    fn prefix(&self, elem: ElementId) -> String {
        match self.visibility(elem) {
            "" => String::new(),
            said => format!("{said} "),
        }
    }

    /// Whether a usage of a kind that is composite unless it says otherwise
    /// is held by reference: `ref part driver : Person;`. The defaults are
    /// the ones a model is built with: a port is a reference but within a
    /// port, an attribute and an event always are, and nothing within a
    /// value is part of it.
    fn referential(&self, elem: ElementId) -> bool {
        let model = self.model;
        let kind = model.kind(elem);
        if !kind.is_a(K::Usage)
            || model.flag(elem, "isComposite")
            || model.direction(elem).is_some()
            || model.member_role(elem).is_some()
            // a transition's effect is said after its `do`
            || sysml_model::transition_role(model, elem).is_some()
            // `then b;` runs to what it runs to without a word
            || kind.is_a(K::BindingConnectorAsUsage)
            || kind.is_a(K::SuccessionAsUsage) && !kind.is_a(K::FlowUsage)
        {
            return false;
        }
        let Some(owner) = model.owner(elem) else {
            return false;
        };
        let owning = model.kind(owner);
        // a usage at the top of a package has nothing to be part of
        if !owning.is_a(K::Type) {
            return false;
        }
        composite_by_default(kind, owning)
    }

    /// Whether `elem` is a literal of an enumeration.
    fn in_enumeration(&self, elem: ElementId) -> bool {
        self.model.kind(elem) == K::EnumerationUsage
            && self
                .model
                .owner(elem)
                .is_some_and(|owner| self.model.kind(owner) == K::EnumerationDefinition)
    }

    /// Whether a declaration redefines something it says.
    fn redefines(&self, elem: ElementId) -> bool {
        self.model.owned(elem).iter().any(|&rel| {
            self.model.kind(rel) == K::Redefinition && !self.model.flag(rel, "isImplied")
        })
    }

    /// What a `verify` that itself refers to nothing verifies, where the
    /// verification case it is in says what it verifies: the requirement
    /// at the same place among those, `Some(None)` where the two do not
    /// pair off, and `None` where the case verifies nothing -- a
    /// requirement declared in place.
    fn verified_here(&self, elem: ElementId) -> Option<Option<String>> {
        let model = self.model;
        let case = std::iter::successors(model.owner(elem), |&at| model.owner(at)).find(|&at| {
            matches!(
                model.kind(at),
                K::VerificationCaseDefinition | K::VerificationCaseUsage
            )
        })?;
        let verified = match model.maybe(case, "verifiedRequirement") {
            Some(Value::RefList(verified)) if !verified.is_empty() => verified,
            _ => return None,
        };
        let verifying: Vec<ElementId> = model
            .descendants(case)
            .into_iter()
            .filter(|&it| model.member_role(it) == Some(Role::Verify))
            .collect();
        let at = verifying.iter().position(|&it| it == elem)?;
        if verifying.len() != verified.len() {
            return Some(None);
        }
        // a requirement declared in place is the one verified
        // (`referencedConstraint` is the owned constraint where it refers
        // to none), and is written as the declaration it is
        if verified[at] == elem {
            return None;
        }
        Some(self.feature_ref(verified[at]))
    }

    /// What a declaration that says nothing but one reference refers to:
    /// `perform takePicture;` and the like.
    fn only_referenced(&self, elem: ElementId) -> Option<String> {
        let model = self.model;
        let mut found = None;
        for &rel in model.owned(elem) {
            if model.flag(rel, "isImplied") || model.kind(rel) != K::ReferenceSubsetting {
                continue;
            }
            if found.is_some() {
                return None;
            }
            found = match model.maybe(rel, "referencedFeature") {
                Some(Value::Ref(target)) => {
                    let before = self.borrower.replace(Some(elem));
                    let named = self.feature_ref(*target);
                    self.borrower.set(before);
                    Some(named?)
                }
                _ => None,
            };
        }
        found
    }

    /// What a declaration says between its name and its body: `: T`,
    /// `:> S`, `:>> R`, `::> F`, `[m]` and `= v`, in the order the
    /// notation puts them. `referenced_said` leaves out the `::>` a
    /// shorthand has said already.
    fn header(&mut self, elem: ElementId, line: &mut String, referenced_said: bool) {
        let model = self.model;
        // what is said of the declaration before its body, in the order
        // the model holds it: `x : T [1] :> y` and `x :> y : T [1]` are
        // one model in two orders of `ownedRelationship`, and written back
        // in an order of this writer's own they would be read back as a
        // third
        let mut said: Vec<(Said, Vec<String>)> = Vec::new();
        let say =
            |said: &mut Vec<(Said, Vec<String>)>, part: Said, name: String| match said.last_mut() {
                Some((last, names)) if *last == part => names.push(name),
                _ => said.push((part, vec![name])),
            };
        let mut chains = 0;
        let mut missed_a_step = false;
        let mut multiplicity = None;
        let mut value = None;
        for &rel in model.owned(elem) {
            if model.flag(rel, "isImplied") {
                continue;
            }
            // `specialization subclassifier B :> A;` written in a package
            // is a statement the package owns and says nothing of the
            // package: what a heading says is what the declaration itself
            // is the source of
            if let Some((source, _, _, _)) = relates(model.kind(rel)) {
                match model.maybe(rel, source) {
                    Some(Value::Ref(stated)) if *stated != elem => continue,
                    None if !model.kind(elem).is_a(K::Type) => continue,
                    _ => {}
                }
            }
            let target = |prop: &str| match model.maybe(rel, prop) {
                Some(Value::Ref(target)) => Some(*target),
                _ => None,
            };
            let told = said.iter().map(|(_, names)| names.len()).sum::<usize>();
            match model.kind(rel) {
                K::FeatureTyping | K::ConjugatedPortTyping => {
                    if let Some(name) = target("type").and_then(|t| self.typed_by(t)) {
                        say(&mut said, Said::Typed, name);
                    }
                }
                K::Subclassification => {
                    if let Some(name) = target("superclassifier").and_then(|t| self.name_of(t)) {
                        say(&mut said, Said::Specialized, name);
                    }
                }
                K::Specialization => {
                    if let Some(name) = target("general").and_then(|t| self.feature_ref(t)) {
                        say(&mut said, Said::Specialized, name);
                    }
                }
                K::Conjugation => {
                    if let Some(name) = target("originalType").and_then(|t| self.feature_ref(t)) {
                        say(&mut said, Said::Conjugated, name);
                    }
                }
                K::CrossSubsetting => {
                    if let Some(name) = target("crossedFeature").and_then(|t| self.feature_ref(t)) {
                        say(&mut said, Said::Crossed, name);
                    }
                }
                K::Unioning
                | K::Intersecting
                | K::Differencing
                | K::FeatureInverting
                | K::TypeFeaturing
                | K::Disjoining => {
                    let (word, prop) = match model.kind(rel) {
                        K::Unioning => ("unions", "unioningType"),
                        K::Intersecting => ("intersects", "intersectingType"),
                        K::Differencing => ("differences", "differencingType"),
                        K::FeatureInverting => ("inverse of", "invertingFeature"),
                        K::TypeFeaturing => ("featured by", "featuringType"),
                        _ => ("disjoint from", "disjoiningType"),
                    };
                    if let Some(name) = target(prop).and_then(|t| self.feature_ref(t)) {
                        say(&mut said, Said::Related(word), name);
                    }
                }
                // `feature bf chains b.f;` -- a declared feature that is a
                // chain, which its first step says the whole of
                //
                // and `chains b inverse of b chains a` says the steps in
                // two clauses, which the model holds in that order
                K::FeatureChaining => {
                    let steps = self.chain(elem);
                    let name = steps.get(chains).and_then(|&step| match chains {
                        0 => self.name_of(step),
                        _ => self
                            .simple_name(step)
                            .map(|name| sysml_syntax::quote(&name)),
                    });
                    chains += 1;
                    // a chain with a step that cannot be named is said to
                    // be missing once, and none of it is written
                    if missed_a_step {
                        continue;
                    }
                    let Some(name) = name else {
                        missed_a_step = true;
                        let missing = self.missing("FeatureChaining", elem);
                        said.retain(|(part, _)| *part != Said::Related("chains"));
                        said.push((Said::Related("chains"), vec![missing]));
                        continue;
                    };
                    match said.last_mut() {
                        Some((Said::Related("chains"), names)) if chains > 1 => {
                            if let Some(last) = names.last_mut() {
                                last.push('.');
                                last.push_str(&name);
                            }
                        }
                        _ => said.push((Said::Related("chains"), vec![name])),
                    }
                }
                K::Subsetting => {
                    if let Some(name) = target("subsettedFeature").and_then(|t| self.feature_ref(t))
                    {
                        say(&mut said, Said::Specialized, name);
                    }
                }
                K::Redefinition => {
                    if let Some(name) = target("redefinedFeature").and_then(|t| self.feature_ref(t))
                    {
                        say(&mut said, Said::Redefined, name);
                    }
                }
                K::ReferenceSubsetting if !referenced_said => {
                    if let Some(name) =
                        target("referencedFeature").and_then(|t| self.feature_ref(t))
                    {
                        say(&mut said, Said::Referenced, name);
                    }
                }
                K::MultiplicityRange if self.counts(rel) => {
                    let written = self
                        .multiplicity(rel)
                        .unwrap_or_else(|| self.missing("multiplicity", rel));
                    if multiplicity.is_none() {
                        say(&mut said, Said::Counted, written.clone());
                    }
                    multiplicity = Some(written);
                }
                K::FeatureValue => {
                    // `value` is derived -- it redefines the membership's
                    // `ownedMemberElement` -- and a document of stored
                    // properties alone says it only as what the feature
                    // value owns
                    let held = target("value").or_else(|| model.owned(rel).first().copied());
                    let said = held.and_then(|v| self.expr(v));
                    match said {
                        Some(said) => {
                            let how = match (
                                model.flag(rel, "isDefault"),
                                model.flag(rel, "isInitial"),
                            ) {
                                (true, true) => "default :=",
                                (true, false) => "default =",
                                (false, true) => ":=",
                                (false, false) => "=",
                            };
                            value = Some(format!("{how} {said}"));
                        }
                        None => value = Some(self.missing("expression", elem)),
                    }
                }
                _ => {}
            }
            // and what it is related to with no name to say it by
            let kind = model.kind(rel);
            let heads = kind == K::FeatureTyping
                || kind == K::Conjugation
                || kind.is_a(K::Specialization)
                    && !(kind == K::ReferenceSubsetting && referenced_said)
                || matches!(
                    kind,
                    K::Unioning
                        | K::Intersecting
                        | K::Differencing
                        | K::FeatureInverting
                        | K::Disjoining
                );
            if heads && told == said.iter().map(|(_, names)| names.len()).sum::<usize>() {
                let left = (kind.name().to_string(), self.where_is(elem));
                if self.unwritten.last() != Some(&left) {
                    self.unwritten.push(left);
                }
            }
        }
        // `class A [1] specializes B` -- a type that is no feature is
        // counted before anything else is said of it
        if !model.kind(elem).is_a(K::Feature) {
            if let Some(at) = said.iter().position(|(part, _)| *part == Said::Counted) {
                let counted = said.remove(at);
                said.insert(0, counted);
            }
        }
        // what it is related by comes after what it specializes
        said.sort_by_key(|(part, _)| matches!(part, Said::Related(_)));
        let mut ordering = String::new();
        if model.flag(elem, "isOrdered") {
            ordering.push_str(" ordered");
        }
        if model.maybe(elem, "isUnique") == Some(&Value::Bool(false)) {
            ordering.push_str(" nonunique");
        }
        // the words go with the count, `[0..*] ordered nonunique`, and
        // where nothing is counted after what it specializes
        let mut ordering = Some(ordering);
        for (part, names) in said {
            if matches!(part, Said::Related(_)) {
                line.push_str(&ordering.take().unwrap_or_default());
            }
            let lead = match part {
                Said::Typed => " : ",
                Said::Specialized => " :> ",
                Said::Redefined => " :>> ",
                Said::Referenced => " ::> ",
                Said::Crossed => " crosses ",
                Said::Counted => " ",
                Said::Conjugated => " ~ ",
                Said::Related(_) => " ",
            };
            line.push_str(lead);
            if let Said::Related(word) = part {
                // what could not be written says so instead
                if !names[0].starts_with("//*") {
                    let _ = write!(line, "{word} ");
                }
            }
            // each of these takes one, and no list
            let between = match part {
                Said::Referenced | Said::Crossed | Said::Conjugated => lead,
                _ => ", ",
            };
            line.push_str(&names.join(between));
            if part == Said::Counted {
                line.push_str(&ordering.take().unwrap_or_default());
            }
        }
        line.push_str(&ordering.unwrap_or_default());
        if let Some(value) = value {
            let _ = write!(line, " {value}");
        }
    }

    /// The declaration of a connector by the ends it connects, or `false`
    /// where it has no ends to say -- a connection definition's usage
    /// written as a plain declaration.
    fn connector(&mut self, elem: ElementId, depth: usize, connects: &Connects) -> bool {
        let model = self.model;
        let kind = model.kind(elem);
        let ends: Vec<ElementId> = model
            .owned(elem)
            .iter()
            .copied()
            // the two events of a message are written where a flow
            // writes its ends: `message m of T from a to b;`
            .filter(|&it| sysml_model::relates_through(model, it) && !model.flag(it, "isImplied"))
            // an end declared in the body, `connector a to b { end
            // succession s; }` or `bind b = a { end y; }`, is written there
            // with the other members
            .filter(|&it| !model.end_member(it))
            .collect();
        // an end that says more than what it reaches -- `end :>> end1 ::>
        // d1;` -- is declared in the body, and so is every end of a SysML
        // one with more than two that names any, unless each has the
        // multiplicity a list gives it; KerML writes one that names itself
        // in the list as anywhere, `ConnectorEnd = ... ( declaredName =
        // NAME REFERENCES )? ownedReferenceSubsetting`
        let named = ends.iter().any(|&end| model.name(end).is_some());
        let listed = kerml_only(kind)
            || ends.iter().all(|&end| {
                let mut owned = model.owned(end).iter();
                owned.any(|&it| model.kind(it) == K::Multiplicity)
            });
        if ends.len() < 2
            || (named && ends.len() > 2 && !listed)
            || ends.iter().any(|&end| self.declares_more(end))
        {
            return false;
        }
        let Some(said) = ends
            .iter()
            .map(|&end| self.end(end))
            .collect::<Option<Vec<String>>>()
        else {
            return false;
        };
        let indent = "    ".repeat(depth);
        let mut skip = ends.clone();
        // the payload of a flow is said as `of T`
        let mut payload = None;
        if let Some(&carried) = model
            .owned(elem)
            .iter()
            .find(|&&it| model.kind(it) == K::PayloadFeature)
        {
            skip.push(carried);
            payload = self.payload(carried);
        }
        let message = self.message(elem);
        let mut line = format!("{indent}{}", self.prefix(elem));
        line.push_str(match self.owned_but_not_featured(elem) {
            true => "member ",
            false => "",
        });
        if model.member_role(elem) == Some(Role::Variant) {
            line.push_str("variant ");
        }
        // `return binding of a = b;`: the result of a function, whose
        // role says its direction
        let returned = model.member_role(elem) == Some(Role::Return);
        if returned {
            line.push_str("return ");
        }
        // what stands before any usage or feature stands before a
        // connector: `var connector vc from a to b;`
        let (words, said_before) = self.before_the_keyword(elem, !returned);
        for word in words {
            line.push_str(&word);
            line.push(' ');
        }
        // `end derived x binding bind a = b;`: after the cross feature of an
        // end, the word says where the connector's own declaration begins
        let crossed = sysml_model::owned_cross_feature(model, elem)
            .is_some_and(|cross| said_before.contains(&cross));
        skip.extend(said_before);
        // `connector all a to b;` -- KerML's alone
        let mut head = String::new();
        if model.flag(elem, "isSufficient") && kerml_only(kind) {
            head.push_str(" all");
        }
        if let Some(short) = self.short_name(elem) {
            let _ = write!(head, " <{}>", sysml_syntax::quote(short));
        }
        if let Some(name) = model.name(elem) {
            let _ = write!(head, " {}", sysml_syntax::quote(name));
        }
        self.header(elem, &mut head, false);
        if kerml_only(kind) {
            self.kerml = true;
        }
        let clause = match said.as_slice() {
            [one, other] => format!("{} {one} {} {other}", connects.lead, connects.between),
            many => format!("{} ({})", connects.lead, many.join(", ")),
        };
        let clause = clause.trim_start().to_string();
        let clause = match &payload {
            Some(payload) => format!("of {payload} {clause}"),
            None => clause,
        };
        let keyword = match message {
            true => "message",
            false => connects.keyword,
        };
        // `connect a to b;` says all there is of a connector of no name,
        // type or payload; anything more is said in its declaration
        if kerml_only(kind) {
            // KerML writes the keyword always, and the word before the
            // ends only after a declaration: `connector a to b;` but
            // `connector c : T from a to b;`, `binding x of a = b;`
            let ends = match said.as_slice() {
                [one, other] => format!("{one} {} {other}", connects.between),
                many => format!("({})", many.join(", ")),
            };
            let declared = !head.trim().is_empty() || payload.is_some();
            let lead = match (kind, declared, said.len()) {
                (K::Succession, _, 2) => "first ",
                (K::Flow | K::SuccessionFlow, _, 2) => "from ",
                (K::Connector, true, 2) => "from ",
                (K::BindingConnector, true, _) => "of ",
                _ => "",
            };
            let carried = payload
                .as_ref()
                .map(|it| format!(" of {it}"))
                .unwrap_or_default();
            let _ = write!(line, "{keyword}{head}{carried} {lead}{ends}");
        } else if head.trim().is_empty()
            && payload.is_none()
            && connects.alone
            && !message
            && !crossed
        {
            line.push_str(&clause);
        } else {
            let _ = write!(line, "{keyword}{head} {clause}");
        }
        self.finish(line, elem, depth, &skip);
        true
    }

    /// The cross feature an end owns, and how it is written after the
    /// `end`: `[1]`, or `inCart : Cart [0..1]` -- `OwnedCrossFeature :
    /// Feature = BasicFeaturePrefix FeatureDeclaration`. One with members
    /// of its own has nowhere there to write them.
    fn cross_feature(&mut self, end: ElementId) -> Option<(ElementId, String)> {
        let model = self.model;
        let cross = sysml_model::owned_cross_feature(model, end)
            .filter(|&it| !model.flag(it, "isImplied") && self.chain(it).is_empty())
            // what is written in the end's body, as a variant is, is there
            .filter(|&it| model.member_role(it).is_none())
            .filter(|&it| self.body_of(it, &[]).is_empty())
            // and so is a member of any other kind: `OwnedCrossFeature :
            // Feature = BasicFeaturePrefix FeatureDeclaration` declares a
            // feature, and SysML's a reference, with no word of a kind --
            // but for the one that only counts, which `end [1..*] port p`
            // makes of the end's kind
            .filter(|&it| {
                let owned = model.owned(it);
                let said = owned.iter().filter(|&&rel| !model.flag(rel, "isImplied"));
                matches!(model.kind(it), K::Feature | K::ReferenceUsage)
                    || model.name(it).is_none()
                        && model.kind(it) == model.kind(end)
                        && said.clone().count() > 0
                        && said
                            .into_iter()
                            .all(|&rel| model.kind(rel) == K::MultiplicityRange)
            })?;
        let (mut words, _) = self.before_the_keyword(cross, true);
        // `end all x feature y;`: `FeatureDeclaration = ( isSufficient
        // ?= 'all' )? ...`
        if model.flag(cross, "isSufficient") && !model.kind(cross).is_a(K::Usage) {
            words.push("all".to_string());
        }
        let mut said = words.join(" ");
        if let Some(short) = self.short_name(cross) {
            let _ = write!(said, " <{}>", sysml_syntax::quote(short));
        }
        if let Some(name) = model.name(cross) {
            let _ = write!(said, " {}", sysml_syntax::quote(name));
        }
        self.header(cross, &mut said, false);
        // `end ref part p;` -- a cross feature of nothing more is a
        // reference, which is all there is to say of it
        let said = match said.trim() {
            "" if model.kind(cross).is_a(K::Usage) => "ref",
            said => said,
        };
        (!said.is_empty()).then(|| (cross, said.to_string()))
    }

    /// The cross feature an end owns, and how it is written in front of
    /// it: `[1]`, or `inCart [0..1]`.
    fn cross_multiplicity(&mut self, end: ElementId) -> Option<(ElementId, String)> {
        let model = self.model;
        let cross = sysml_model::owned_cross_feature(model, end)
            .filter(|&it| !model.flag(it, "isImplied") && self.chain(it).is_empty())?;
        let range = model
            .owned(cross)
            .iter()
            .copied()
            .find(|&it| model.kind(it) == K::MultiplicityRange)?;
        let multiplicity = self.multiplicity(range)?;
        Some(match model.name(cross) {
            Some(name) => (
                cross,
                format!("{} {multiplicity}", sysml_syntax::quote(name)),
            ),
            None => (cross, multiplicity),
        })
    }

    /// Whether a connector end says more than the clause can: what it
    /// redefines, subsets or is typed by, or members of its own.
    fn declares_more(&self, end: ElementId) -> bool {
        let model = self.model;
        model.owned(end).iter().any(|&child| {
            !model.flag(child, "isImplied")
                && (matches!(
                    model.kind(child),
                    K::Redefinition | K::Subsetting | K::FeatureTyping | K::FeatureValue
                ) || (!self.said_in_the_header(child)
                    && !matches!(model.kind(child), K::Feature | K::ReferenceUsage)))
        })
    }

    /// One end of a connector, as the clause names it: `a`, `a.b.c`,
    /// `[0..*] g ::> p2`.
    fn end(&mut self, end: ElementId) -> Option<String> {
        let model = self.model;
        let mut said = String::new();
        let mut target = None;
        let mut nested = None;
        // the cross multiplicity written in front of an end
        let cross = self.cross_multiplicity(end);
        if let Some((_, multiplicity)) = &cross {
            let _ = write!(said, "{multiplicity} ");
        }
        for &child in model.owned(end) {
            // what an end refers to is written whether or not the text
            // it came from wrote it: the source of `then b;` is implied
            // there, and named here
            let implied =
                model.flag(child, "isImplied") && model.kind(child) != K::ReferenceSubsetting;
            if implied || cross.as_ref().is_some_and(|(it, _)| *it == child) {
                continue;
            }
            match model.kind(child) {
                K::ReferenceSubsetting => {
                    target = match model.maybe(child, "referencedFeature") {
                        Some(Value::Ref(target)) => Some(*target),
                        _ => None,
                    };
                }
                // what a flow end reaches in what it names: `from a.x`
                K::ReferenceUsage => {
                    nested = model.owned(child).iter().find_map(|&rel| {
                        match (model.kind(rel), model.maybe(rel, "redefinedFeature")) {
                            (K::Redefinition, Some(Value::Ref(feature))) => Some(*feature),
                            _ => None,
                        }
                    });
                    nested?;
                }
                // KerML's `flow a.y to b.x1;` holds it as a plain feature
                // of the end, which redefines what flows
                K::Feature if !model.owning_member(child) && self.redefines(child) => {
                    nested = model
                        .owned(child)
                        .iter()
                        .filter(|&&rel| {
                            model.kind(rel) == K::Redefinition && !model.flag(rel, "isImplied")
                        })
                        .find_map(|&rel| model.maybe(rel, "redefinedFeature")?.as_id());
                    nested?;
                }
                K::Feature
                | K::MultiplicityRange
                // the multiplicity an end has unwritten
                | K::Multiplicity
                | K::FeatureChaining
                | K::Redefinition
                | K::Subsetting
                | K::FeatureTyping => {}
                _ => return None,
            }
        }
        if let Some(name) = model.name(end) {
            let _ = write!(said, "{} ::> ", sysml_syntax::quote(name));
        }
        let named = match (target, nested) {
            (Some(target), Some(nested)) => format!(
                "{}.{}",
                self.feature_ref(target)?,
                sysml_syntax::quote(&self.simple_name(nested)?)
            ),
            (Some(target), None) => self.feature_ref(target)?,
            // `from a.b.x` -- the end is the chain to what holds `x`
            (None, Some(nested)) if !self.chain(end).is_empty() => format!(
                "{}.{}",
                self.chained(end)?,
                sysml_syntax::quote(&self.simple_name(nested)?)
            ),
            (None, Some(nested)) => self.feature_ref(nested)?,
            (None, None) => self.chained(end)?,
        };
        said.push_str(&named);
        Some(said)
    }

    /// The payload a flow carries: `T`, `p : T`, or what its value is.
    fn payload(&mut self, carried: ElementId) -> Option<String> {
        let mut line = String::new();
        line.push_str(&self.called(carried).join(" "));
        self.header(carried, &mut line, false);
        let line = line.trim();
        // `of T` and `of p : T`, but `: T` alone is no payload
        let line = line.strip_prefix(": ").unwrap_or(line);
        // and `of [1] T`: `OwnedMultiplicity OwnedFeatureTyping`, where
        // `of [1] : T` types the flow
        if let Some((bounds, typed)) = line
            .strip_prefix('[')
            .and_then(|rest| rest.split_once("] : "))
        {
            return Some(format!("[{bounds}] {typed}"));
        }
        (!line.is_empty()).then(|| line.to_string())
    }

    /// What a comment or metadata says it is about, where that is not what
    /// it is in: the `Annotation`s it owns, or the elements it names.
    fn about(&self, elem: ElementId) -> Vec<ElementId> {
        let model = self.model;
        let mut about: Vec<ElementId> = model
            .owned(elem)
            .iter()
            .filter(|&&it| model.kind(it) == K::Annotation && !model.flag(it, "isImplied"))
            .filter_map(|&it| match model.maybe(it, "annotatedElement") {
                Some(Value::Ref(target)) => Some(*target),
                _ => None,
            })
            .collect();
        if about.is_empty() {
            about = match model.maybe(elem, "annotatedElement") {
                Some(Value::RefList(all)) => all.clone(),
                Some(Value::Ref(one)) => vec![*one],
                _ => Vec::new(),
            };
        }
        let owner = model.owner(elem);
        match about.as_slice() {
            [one] if Some(*one) == owner => Vec::new(),
            _ => about,
        }
    }

    /// What a succession written `then b;` runs from: the nearest member of
    /// the same body before it that one can follow -- a step, an
    /// occurrence, what a `first` names, or where the connector before it
    /// went -- passing over the successions and transitions between, as
    /// the notation reads it.
    fn step_before(&self, succession: ElementId) -> Option<ElementId> {
        let model = self.model;
        let owner = model.owner(succession)?;
        let members = model.owned(owner);
        let at = members.iter().position(|&it| it == succession)?;
        for &member in members[..at].iter().rev() {
            let kind = model.kind(member);
            if model.flag(member, "isImplied")
                || kind.is_a(K::SuccessionAsUsage)
                || kind.is_a(K::TransitionUsage)
            {
                continue;
            }
            if kind.is_a(K::ConnectorAsUsage) {
                return model.related_feature(member).last().copied();
            }
            // the value `ref x := a { then b; }` gives is no step
            if kind.is_a(K::FeatureValue) {
                continue;
            }
            if kind.is_a(K::Membership) {
                if let Some(Value::Ref(named)) = model.maybe(member, "memberElement") {
                    return Some(*named);
                }
                continue;
            }
            if kind.is_a(K::Step) || kind.is_a(K::OccurrenceUsage) {
                return Some(member);
            }
        }
        None
    }

    /// The two things a succession relates, by the ends it owns, where
    /// each end is just the feature it reaches.
    fn ends_of(&self, succession: ElementId) -> Option<(ElementId, ElementId)> {
        let model = self.model;
        let ends: Vec<ElementId> = model
            .owned(succession)
            .iter()
            .copied()
            .filter(|&it| model.flag(it, "isEnd") && !model.flag(it, "isImplied"))
            .collect();
        let reached = |end: ElementId| -> Option<ElementId> {
            if model.name(end).is_some() {
                return None;
            }
            let mut found = None;
            for &child in model.owned(end) {
                // what an end refers to is read whether or not the text
                // it came from wrote it: the source of `then b;`
                if model.flag(child, "isImplied") && model.kind(child) != K::ReferenceSubsetting {
                    continue;
                }
                match (model.kind(child), model.maybe(child, "referencedFeature")) {
                    // a chain is reached through, and is no one thing
                    (K::ReferenceSubsetting, Some(Value::Ref(target)))
                        if model.owner(*target) == Some(child) =>
                    {
                        return None;
                    }
                    (K::ReferenceSubsetting, Some(Value::Ref(target))) => found = Some(*target),
                    (K::MultiplicityRange | K::Multiplicity, _) => {}
                    _ => return None,
                }
            }
            found
        };
        match ends.as_slice() {
            [source, target] => Some((reached(*source)?, reached(*target)?)),
            _ => None,
        }
    }

    /// What a succession runs to from an end that refers to nothing:
    /// `then b;` with no step before it.
    fn runs_from_nothing(&self, succession: ElementId) -> Option<ElementId> {
        let model = self.model;
        let ends: Vec<ElementId> = model
            .owned(succession)
            .iter()
            .copied()
            .filter(|&it| model.flag(it, "isEnd") && !model.flag(it, "isImplied"))
            .collect();
        let [source, target] = ends.as_slice() else {
            return None;
        };
        let empty = model.name(*source).is_none()
            && model.owned(*source).iter().all(|&it| {
                matches!(model.kind(it), K::MultiplicityRange | K::Multiplicity)
                    || (model.flag(it, "isImplied") && model.kind(it) != K::ReferenceSubsetting)
            });
        if !empty || model.name(*target).is_some() {
            return None;
        }
        model
            .owned(*target)
            .iter()
            .filter(|&&it| model.kind(it) == K::ReferenceSubsetting)
            .find_map(|&it| {
                let to = model.maybe(it, "referencedFeature")?.as_id()?;
                (model.owner(to) != Some(it)).then_some(to)
            })
    }

    /// Whether a declaration says nothing of its own: no name, no type, no
    /// multiplicity, nothing in its body but `skip`.
    fn says_nothing(&mut self, elem: ElementId, skip: &[ElementId]) -> bool {
        let model = self.model;
        if model.name(elem).is_some()
            || model.maybe(elem, "declaredShortName").is_some()
            || !self.body_of(elem, skip).is_empty()
        {
            return false;
        }
        let mut header = String::new();
        let before = self.unwritten.len();
        self.header(elem, &mut header, false);
        self.unwritten.truncate(before);
        header.is_empty()
    }

    /// `then b;` for a succession from the step before it, and `then
    /// action b;` where what it runs to is declared right after it.
    fn then(&mut self, elem: ElementId, depth: usize) -> bool {
        let model = self.model;
        let Some((source, target)) = self
            .ends_of(elem)
            .map(|(source, target)| (Some(source), target))
            .or_else(|| self.runs_from_nothing(elem).map(|target| (None, target)))
        else {
            return false;
        };
        let ends: Vec<ElementId> = model
            .owned(elem)
            .iter()
            .copied()
            .filter(|&it| model.flag(it, "isEnd"))
            .collect();
        if self.step_before(elem) != source || !self.says_nothing(elem, &ends) {
            return false;
        }
        // `end first a then b;` has a word that a bare `then` has no
        // place for
        if !self.before_the_keyword(elem, true).0.is_empty() {
            return false;
        }
        let indent = "    ".repeat(depth);
        let prefix = self.prefix(elem);
        // `SourceEnd = ( ownedRelationship += OwnedMultiplicity )?`: how
        // many of the step before it run on, where that is not the one an
        // end is of anyway
        let counted = model
            .owned(ends[0])
            .iter()
            .copied()
            .find(|&it| model.kind(it) == K::MultiplicityRange && !model.flag(it, "isImplied"))
            .and_then(|range| self.multiplicity(range))
            .filter(|written| written != "[1]");
        // what it runs to, declared next, is declared in it
        let next = model.owner(elem).and_then(|owner| {
            let members = model.owned(owner);
            let at = members.iter().position(|&it| it == elem)?;
            members[at + 1..]
                .iter()
                .copied()
                .find(|&it| !self.outside.contains_key(&it) && !self.said_in_the_header(it))
        });
        let declares = next == Some(target)
            && model.kind(target).is_a(K::OccurrenceUsage)
            // a message is declared after it as anything is: `then message
            // m;`, where `then flow ...` runs to no step
            && (!model.kind(target).is_a(K::ConnectorAsUsage) || self.message(target))
            && model.member_role(target).is_none()
            // `then b;` names what it runs to, and `then state b;` refers
            // to it without a word -- which a document of another tool
            // need not say, and an action is what is declared in one
            && (model.kind(target) == K::ActionUsage || model.owned(ends[1]).iter().any(|&it| {
                model.kind(it) == K::ReferenceSubsetting && model.flag(it, "isImplied")
            })
                // one with no name of its own cannot be named after it
                || model.name(target).is_none());
        if declares {
            let saved = std::mem::take(&mut self.out);
            self.member(target, depth);
            let written = std::mem::replace(&mut self.out, saved);
            let counted = counted.map_or(String::new(), |it| format!("{it} "));
            let written = written.trim_start();
            // `then [2] action b;`: after the word, as `SourceSuccession`
            let _ = write!(self.out, "{indent}{prefix}then {counted}{written}");
            return true;
        }
        // a `then b;` after a state is a transition, and what it follows
        // the `entry` with is the one succession there
        let one = !self.in_a_state(elem)
            || source.is_some_and(|it| model.member_role(it) == Some(Role::Entry));
        let Some(named) = self.feature_ref(target).filter(|_| one) else {
            return false;
        };
        // `[2] then b;`: before it, as `TargetSuccession` has it, where
        // what follows the word counts the end it runs to
        let counted = counted.map_or(String::new(), |it| format!("{it} "));
        let _ = writeln!(self.out, "{indent}{prefix}{counted}then {named};");
        true
    }

    /// A transition from the step before it, written as the notation
    /// writes one there: `if g then b;` and `else c;` after a decision,
    /// `accept s then b;` after a state.
    fn transition_after(&mut self, elem: ElementId, depth: usize) -> bool {
        let model = self.model;
        if model.name(elem).is_some() || model.maybe(elem, "declaredShortName").is_some() {
            return false;
        }
        let owned = model.owned(elem).to_vec();
        let Some(&succession) = owned
            .iter()
            .find(|&&it| model.kind(it) == K::SuccessionAsUsage)
        else {
            return false;
        };
        let Some((source, target)) = self.ends_of(succession) else {
            return false;
        };
        // one that says what it runs from is not one that leaves it unsaid
        let stated = owned.iter().any(|&it| model.kind(it) == K::Membership);
        if stated || self.step_before(elem) != Some(source) {
            return false;
        }
        let refs = |prop: &str| -> Vec<ElementId> {
            match model.maybe(elem, prop) {
                Some(Value::RefList(all)) => all.clone(),
                Some(Value::Ref(one)) => vec![*one],
                _ => Vec::new(),
            }
        };
        let (triggers, guards, effects) = (
            refs("triggerAction"),
            refs("guardExpression"),
            refs("effectAction"),
        );
        let skip: Vec<ElementId> = owned
            .iter()
            .copied()
            .filter(|&it| {
                it == succession
                    || triggers.contains(&it)
                    || guards.contains(&it)
                    || effects.contains(&it)
                    || model.direction(it).is_some()
            })
            .collect();
        let in_state = self.in_a_state(elem);
        let bare = self.says_nothing(elem, &skip);
        let Some(target) = self.feature_ref(target).filter(|_| bare) else {
            return false;
        };
        let mut said = Vec::new();
        if let Some(&trigger) = triggers.first() {
            match self.trigger(trigger).filter(|_| in_state) {
                Some(trigger) => said.push(format!("accept {trigger}")),
                None => return false,
            }
        }
        if let Some(&guard) = guards.first() {
            match self.expr(guard) {
                Some(guard) => said.push(format!("if {guard}")),
                None => return false,
            }
        }
        if let Some(&effect) = effects.first() {
            match self.inline(effect).filter(|_| in_state) {
                Some(effect) => said.push(format!("do {effect}")),
                None => return false,
            }
        }
        let indent = "    ".repeat(depth);
        let prefix = self.prefix(elem);
        // in an action a transition with no guard is the `else` of a
        // decision; in a state, one with nothing to say is a `then`
        if !in_state && said.is_empty() {
            said.push("else".to_string());
        } else {
            said.push("then".to_string());
        }
        let said = said.join(" ");
        let _ = writeln!(self.out, "{indent}{prefix}{said} {target};");
        true
    }

    /// `transition t first a accept s : Sig if g do action e then b;`, or
    /// in an action, `succession first a if g then b;`.
    fn transition(&mut self, elem: ElementId, depth: usize) -> bool {
        let model = self.model;
        let indent = "    ".repeat(depth);
        let owned = model.owned(elem).to_vec();
        let Some(&succession) = owned
            .iter()
            .find(|&&it| model.kind(it) == K::SuccessionAsUsage)
        else {
            return false;
        };
        let ends: Vec<ElementId> = model
            .owned(succession)
            .iter()
            .copied()
            .filter(|&it| model.flag(it, "isEnd"))
            .collect();
        let [source, target] = ends.as_slice() else {
            return false;
        };
        let (Some(source), Some(target)) = (self.end(*source), self.end(*target)) else {
            return false;
        };
        let refs = |prop: &str| -> Vec<ElementId> {
            match model.maybe(elem, prop) {
                Some(Value::RefList(all)) => all.clone(),
                Some(Value::Ref(one)) => vec![*one],
                _ => Vec::new(),
            }
        };
        let triggers = refs("triggerAction");
        let guards = refs("guardExpression");
        let effects = refs("effectAction");
        let in_state = self.in_a_state(elem);
        let mut line = format!("{indent}{}", self.prefix(elem));
        line.push_str(if in_state { "transition" } else { "succession" });
        for name in self.called(elem) {
            line.push(' ');
            line.push_str(&name);
        }
        // `transition t : T :> u first a then b;`
        self.header(elem, &mut line, false);
        let _ = write!(line, " first {source}");
        if let Some(&trigger) = triggers.first() {
            let Some(said) = self.trigger(trigger).filter(|_| in_state) else {
                return false;
            };
            let _ = write!(line, " accept {said}");
        }
        if let Some(&guard) = guards.first() {
            let Some(said) = self.expr(guard) else {
                return false;
            };
            let _ = write!(line, " if {said}");
        }
        if let Some(&effect) = effects.first() {
            let Some(said) = self.inline(effect).filter(|_| in_state) else {
                return false;
            };
            let _ = write!(line, " do {said}");
        }
        let _ = write!(line, " then {target}");
        // the parameters a transition is given are no member it declares
        let skip: Vec<ElementId> = owned
            .iter()
            .copied()
            .filter(|&it| {
                it == succession
                    || triggers.contains(&it)
                    || guards.contains(&it)
                    || effects.contains(&it)
                    || model.direction(it).is_some()
            })
            .collect();
        self.finish(line, elem, depth, &skip);
        true
    }

    /// Whether an element is a member of a state's body.
    fn in_a_state(&self, elem: ElementId) -> bool {
        self.model.owner(elem).is_some_and(|owner| {
            matches!(
                self.model.kind(owner),
                K::StateDefinition | K::StateUsage | K::ExhibitStateUsage
            )
        })
    }

    /// The names a declaration gives, as they are written: `<s> name`.
    fn called(&self, elem: ElementId) -> Vec<String> {
        let short = self.short_name(elem);
        let short = short.map(|it| format!("<{}>", sysml_syntax::quote(it)));
        let name = self.model.name(elem).map(sysml_syntax::quote);
        short.into_iter().chain(name).collect()
    }

    /// What a transition or an accept action waits for: `Sig`, `s : Sig`,
    /// `at t`, `after 5 [s]`, `when x > 1`, with `via p` where it names
    /// what it receives through.
    fn trigger(&mut self, accept: ElementId) -> Option<String> {
        let model = self.model;
        let parameters = self.parameters(accept);
        let payload = *parameters.first()?;
        let mut said = String::new();
        // `accept at t` -- the payload's value is the change or time it
        // waits for
        match self.value_of(payload) {
            Some(value) if model.kind(value) == K::TriggerInvocationExpression => {
                let how = model
                    .maybe(value, "kind")
                    .and_then(Value::as_str)
                    .unwrap_or("when");
                let argument = self.arguments(value).into_iter().next()?;
                // `accept sig after 10 [s]` names the payload it waits on
                for name in self.called(payload) {
                    said.push_str(&name);
                    said.push(' ');
                }
                let _ = write!(said, "{how} {}", self.expr(argument)?);
            }
            Some(_) => return None,
            None => {
                let mut line = self.called(payload).join(" ");
                self.header(payload, &mut line, false);
                let line = line.trim();
                // `accept Sig` types an unnamed payload
                said.push_str(line.strip_prefix(": ").unwrap_or(line));
                if said.is_empty() {
                    return None;
                }
            }
        }
        let receiver = parameters.get(1).and_then(|&it| self.value_of(it));
        said.push_str(&match receiver {
            Some(value) => format!(" via {}", self.expr(value)?),
            None => String::new(),
        });
        Some(said)
    }

    /// An action written in line, as the effect of a transition is: the
    /// declaration without its `;`.
    fn inline(&mut self, elem: ElementId) -> Option<String> {
        if self.model.name(elem) == Some("effect") {
            self.unnamed.insert(elem);
        }
        let saved = std::mem::take(&mut self.out);
        let before = self.unwritten.len();
        self.member(elem, 0);
        let written = std::mem::replace(&mut self.out, saved);
        if self.unwritten.len() > before || written.contains("not written: ") {
            self.unwritten.truncate(before);
            return None;
        }
        let written = written.trim_end();
        Some(written.strip_suffix(';').unwrap_or(written).to_string())
    }

    /// The words an action statement starts with: `action a ` where it is
    /// named, nothing where it is not -- and what it owns that they say,
    /// which is `said`.
    fn action_head(&mut self, elem: ElementId, said: &mut Vec<ElementId>) -> String {
        let model = self.model;
        let mut head = self.prefix(elem);
        // `entry assign x := 1;` -- the role a state's action plays
        match model.member_role(elem) {
            Some(Role::Entry) => head.push_str("entry "),
            Some(Role::Do) => head.push_str("do "),
            Some(Role::Exit) => head.push_str("exit "),
            _ => {}
        }
        let (words, tags) = self.before_the_keyword(elem, true);
        for word in words {
            head.push_str(&word);
            head.push(' ');
        }
        said.extend(tags);
        head.push_str(&self.clause_head(elem));
        head
    }

    /// The parameters an action statement is handed, in order.
    fn parameters(&self, elem: ElementId) -> Vec<ElementId> {
        let model = self.model;
        model
            .owned(elem)
            .iter()
            .copied()
            .filter(|&it| model.direction(it).is_some() && !model.flag(it, "isImplied"))
            .collect()
    }

    /// `accept s : Sig via p;`
    fn accept(&mut self, elem: ElementId, depth: usize) -> bool {
        let indent = "    ".repeat(depth);
        let Some(said) = self.trigger(elem) else {
            return false;
        };
        // the payload and what it is received through; any other
        // parameter is declared in its body
        let mut skip: Vec<ElementId> = self.parameters(elem).into_iter().take(2).collect();
        let head = self.action_head(elem, &mut skip);
        let line = format!("{indent}{head}accept {said}");
        self.finish(line, elem, depth, &skip);
        true
    }

    /// `send x via p to q;`
    fn send(&mut self, elem: ElementId, depth: usize) -> bool {
        let indent = "    ".repeat(depth);
        // a parameter that redefines one is declared in the body: `send {
        // in :>> payload = s; }`
        let parameters: Vec<ElementId> = self
            .parameters(elem)
            .into_iter()
            .take_while(|&it| !self.redefines(it) && self.model.name(it).is_none())
            .collect();
        let mut said = Vec::new();
        for (at, &parameter) in parameters.iter().enumerate() {
            let Some(value) = self.value_of(parameter) else {
                continue;
            };
            let Some(written) = self.expr(value) else {
                return false;
            };
            said.push(match at {
                0 => written,
                1 => format!("via {written}"),
                _ => format!("to {written}"),
            });
        }
        if said.is_empty() && self.body_of(elem, &parameters).is_empty() {
            return false;
        }
        let mut skip: Vec<ElementId> = parameters.into_iter().take(3).collect();
        let head = self.action_head(elem, &mut skip);
        let line = format!("{indent}{head}send {}", said.join(" "));
        self.finish(line, elem, depth, &skip);
        true
    }

    /// `assign x := v;`
    fn assign(&mut self, elem: ElementId, depth: usize) -> bool {
        let model = self.model;
        let indent = "    ".repeat(depth);
        let parameters = self.parameters(elem);
        let assigned = model
            .owned(elem)
            .iter()
            .copied()
            .find(|&it| model.kind(it) == K::Membership && !model.flag(it, "isImplied"));
        let Some(assigned) = assigned else {
            return false;
        };
        let Some(Value::Ref(feature)) = model.maybe(assigned, "memberElement") else {
            return false;
        };
        let feature = *feature;
        // `assign a.b := v` reaches `b` through what the first parameter
        // comes to
        let target = match parameters.first().and_then(|&it| self.value_of(it)) {
            Some(through) => match (self.expr(through), self.simple_name(feature)) {
                (Some(through), Some(name)) => format!("{through}.{}", sysml_syntax::quote(&name)),
                _ => return false,
            },
            None => match self.feature_ref(feature) {
                Some(named) => named,
                None => return false,
            },
        };
        let Some(value) = parameters
            .get(1)
            .and_then(|&it| self.value_of(it))
            .and_then(|it| self.expr(it))
        else {
            return false;
        };
        let mut skip: Vec<ElementId> = parameters.into_iter().take(2).collect();
        skip.push(assigned);
        let head = self.action_head(elem, &mut skip);
        let line = format!("{indent}{head}assign {target} := {value}");
        self.finish(line, elem, depth, &skip);
        true
    }

    /// What a clause of a statement says before its braces, and a statement
    /// before the word it is written with: `action charging : Charge `
    /// where the action it is has a name or a type of its own.
    fn clause_head(&mut self, clause: ElementId) -> String {
        let mut head = String::new();
        if let Some(short) = self.short_name(clause) {
            let _ = write!(head, "<{}> ", sysml_syntax::quote(short));
        }
        if let Some(name) = self.declared(clause) {
            head.push_str(&sysml_syntax::quote(name));
        }
        self.header(clause, &mut head, false);
        match head.trim() {
            "" => String::new(),
            said => format!("action {said} "),
        }
    }

    /// What an `if` in an else says before the keyword: `else #M action n
    /// if c { ... }`. The `in` it is handed by goes without saying.
    fn chained_head(&mut self, elem: ElementId) -> String {
        let (words, _) = self.before_the_keyword(elem, false);
        let mut head = String::new();
        for word in words.iter().filter(|&it| it != "ref") {
            head.push_str(word);
            head.push(' ');
        }
        head.push_str(&self.clause_head(elem));
        head
    }

    /// `if c { ... } else { ... }`, and `else if` for an if in an else.
    fn if_action(&mut self, elem: ElementId, depth: usize, chained: bool) -> bool {
        let model = self.model;
        let indent = "    ".repeat(depth);
        let parameters = self.parameters(elem);
        let [condition, then, rest @ ..] = parameters.as_slice() else {
            return false;
        };
        let Some(condition) = self.expr(*condition) else {
            return false;
        };
        let head = match chained {
            true => self.chained_head(elem),
            false => format!("{indent}{}", self.action_head(elem, &mut Vec::new())),
        };
        let named = self.clause_head(*then);
        let _ = writeln!(self.out, "{head}if {condition} {named}{{");
        self.members(*then, depth + 1, &[]);
        match rest.first() {
            Some(&otherwise) if model.kind(otherwise) == K::IfActionUsage => {
                let _ = write!(self.out, "{indent}}} else ");
                return self.if_action(otherwise, depth, true);
            }
            Some(&otherwise) => {
                let named = self.clause_head(otherwise);
                let _ = writeln!(self.out, "{indent}}} else {named}{{");
                self.members(otherwise, depth + 1, &[]);
            }
            None => {}
        }
        let _ = writeln!(self.out, "{indent}}}");
        true
    }

    /// `while c { ... } until d;`, and `loop { ... }` where there is no
    /// condition to hold to.
    fn while_loop(&mut self, elem: ElementId, depth: usize) -> bool {
        let model = self.model;
        let indent = "    ".repeat(depth);
        let parameters = self.parameters(elem);
        let mut condition = None;
        let mut body = None;
        let mut until = None;
        for &parameter in &parameters {
            let kind = model.kind(parameter);
            match (kind.is_a(K::Expression), kind.is_a(K::ActionUsage), body) {
                (true, _, None) => condition = Some(parameter),
                // `loop` holds to nothing: the condition it is handed is
                // a parameter with no value
                (false, false, None) => {
                    if let Some(value) = self.value_of(parameter) {
                        condition = Some(value);
                    }
                }
                (false, true, None) => body = Some(parameter),
                (true, _, Some(_)) => until = Some(parameter),
                (false, _, Some(_)) => return false,
            }
        }
        let Some(body) = body else {
            return false;
        };
        let head = format!("{indent}{}", self.action_head(elem, &mut Vec::new()));
        let named = self.clause_head(body);
        let opening = match condition.map(|it| self.expr(it)) {
            Some(Some(said)) => format!("{head}while {said} {named}{{"),
            Some(None) => return false,
            None => format!("{head}loop {named}{{"),
        };
        let until = match until.map(|it| self.expr(it)) {
            Some(None) => return false,
            Some(Some(said)) => Some(said),
            None => None,
        };
        let _ = writeln!(self.out, "{opening}");
        self.members(body, depth + 1, &[]);
        match until {
            Some(until) => {
                let _ = writeln!(self.out, "{indent}}} until {until};");
            }
            None => {
                let _ = writeln!(self.out, "{indent}}}");
            }
        }
        true
    }

    /// `for i : T in xs { ... }`
    fn for_loop(&mut self, elem: ElementId, depth: usize) -> bool {
        let model = self.model;
        let indent = "    ".repeat(depth);
        let variable = model.owned(elem).iter().copied().find(|&it| {
            model.kind(it) == K::ReferenceUsage
                && model.direction(it).is_none()
                && !model.flag(it, "isImplied")
        });
        let parameters = self.parameters(elem);
        let (Some(variable), [sequence, body]) = (variable, parameters.as_slice()) else {
            return false;
        };
        // the value the parameter has, or the expression where a document
        // has that for the parameter itself
        let sequence = self.value_of(*sequence).unwrap_or(*sequence);
        let Some(sequence) = self.expr(sequence) else {
            return false;
        };
        let mut declared = model
            .name(variable)
            .map(sysml_syntax::quote)
            .unwrap_or_default();
        self.header(variable, &mut declared, false);
        let named = self.clause_head(*body);
        let head = self.action_head(elem, &mut Vec::new());
        let _ = writeln!(
            self.out,
            "{indent}{head}for {} in {sequence} {named}{{",
            declared.trim()
        );
        self.members(*body, depth + 1, &[]);
        let _ = writeln!(self.out, "{indent}}}");
        true
    }

    /// `terminate;` and `terminate x;`
    fn terminate(&mut self, elem: ElementId, depth: usize) -> bool {
        let indent = "    ".repeat(depth);
        let parameters = self.parameters(elem);
        let what = match parameters.first().and_then(|&it| self.value_of(it)) {
            Some(value) => match self.expr(value) {
                Some(said) => format!(" {said}"),
                None => return false,
            },
            None => String::new(),
        };
        let mut skip: Vec<ElementId> = parameters.into_iter().take(1).collect();
        let head = self.action_head(elem, &mut skip);
        let line = format!("{indent}{head}terminate{what}");
        self.finish(line, elem, depth, &skip);
        true
    }

    /// `satisfy r by x;`, and `not satisfy` for one that is negated.
    fn satisfy(&mut self, elem: ElementId, depth: usize) -> bool {
        let model = self.model;
        let indent = "    ".repeat(depth);
        let target = |prop: &str| match model.maybe(elem, prop) {
            Some(Value::Ref(target)) => Some(*target),
            _ => None,
        };
        let mut line = format!("{indent}{}", self.prefix(elem));
        let (words, tags) = self.before_the_keyword(elem, true);
        for word in words {
            line.push_str(&word);
            line.push(' ');
        }
        if model.flag(elem, "isNegated") {
            line.push_str("not ");
        }
        // the requirement satisfied is the one it refers to, or one it
        // declares: `satisfy requirement r : R by x;`
        match self.declared(elem) {
            Some(name) => {
                let _ = write!(line, "satisfy requirement {}", sysml_syntax::quote(name));
                self.header(elem, &mut line, false);
            }
            // one that declares a requirement of no name satisfies
            // itself, and is written by what it declares
            None if target("satisfiedRequirement") == Some(elem) => {
                // ... where it declares anything: one that says nothing
                // of itself may as well have named a requirement that
                // was not there, and is not guessed at
                let mut declared = String::new();
                self.header(elem, &mut declared, false);
                if declared.trim().is_empty() {
                    return false;
                }
                let _ = write!(line, "satisfy requirement{declared}");
            }
            None => {
                let Some(requirement) =
                    target("satisfiedRequirement").and_then(|it| self.feature_ref(it))
                else {
                    return false;
                };
                let _ = write!(line, "satisfy {requirement}");
                let mut rest = String::new();
                self.header(elem, &mut rest, true);
                line.push_str(&rest);
            }
        }
        // the satisfying feature is the subject's value, written after
        // `by`; the subject itself is said by that
        let skip: Vec<ElementId> = model
            .owned(elem)
            .iter()
            .copied()
            .filter(|&child| model.member_role(child) == Some(Role::Subject))
            .chain(tags)
            .collect();
        if let Some(by) = target("satisfyingFeature").and_then(|it| self.feature_ref(it)) {
            let _ = write!(line, " by {by}");
        }
        self.finish(line, elem, depth, &skip);
        true
    }

    /// `@M;`, `@M { x = 1; }`, `metadata m : M about a;`.
    fn metadata(&mut self, elem: ElementId, depth: usize) -> bool {
        let model = self.model;
        let indent = "    ".repeat(depth);
        let typed: Vec<String> = model
            .owned(elem)
            .iter()
            .filter(|&&rel| model.kind(rel) == K::FeatureTyping && !model.flag(rel, "isImplied"))
            .filter_map(|&rel| match model.maybe(rel, "type") {
                Some(Value::Ref(ty)) => self.typed_by(*ty),
                _ => None,
            })
            .collect();
        let [ty] = typed.as_slice() else {
            return false;
        };
        let about: Vec<String> = match self
            .about(elem)
            .iter()
            .map(|&it| self.name_of(it))
            .collect()
        {
            Some(named) => named,
            None => return false,
        };
        let mut line = format!("{indent}{}", self.prefix(elem));
        // `#Security metadata Classified;` -- metadata on metadata
        let (tagged, prefixed) = self.prefix_metadata(elem, false);
        for word in tagged {
            let _ = write!(line, "{word} ");
        }
        let short = self
            .short_name(elem)
            .map(|it| format!("<{}>", sysml_syntax::quote(it)));
        let called: Vec<String> = short
            .into_iter()
            .chain(model.name(elem).map(sysml_syntax::quote))
            .collect();
        match called.is_empty() {
            false => {
                let _ = write!(line, "metadata {} : {ty}", called.join(" "));
            }
            true if about.is_empty() => {
                let _ = write!(line, "@{ty}");
            }
            true => {
                let _ = write!(line, "metadata {ty}");
            }
        }
        if !about.is_empty() {
            let _ = write!(line, " about {}", about.join(", "));
        }
        self.finish(line, elem, depth, &prefixed);
        true
    }

    /// `dependency d from a to b, c;`
    fn dependency(&mut self, elem: ElementId, indent: &str) {
        let model = self.model;
        let names = |prop: &str| -> Option<Vec<String>> {
            match model.maybe(elem, prop) {
                Some(Value::RefList(all)) => all.iter().map(|&it| self.name_of(it)).collect(),
                Some(Value::Ref(one)) => Some(vec![self.name_of(*one)?]),
                _ => None,
            }
        };
        let (Some(clients), Some(suppliers)) = (names("client"), names("supplier")) else {
            self.leave_out(elem, indent);
            return;
        };
        let mut line = format!("{indent}{}dependency", self.prefix(elem));
        if let Some(short) = self.short_name(elem) {
            let _ = write!(line, " <{}>", sysml_syntax::quote(short));
        }
        if let Some(name) = model.name(elem) {
            let _ = write!(line, " {}", sysml_syntax::quote(name));
        }
        if !line.ends_with("dependency") {
            line.push_str(" from");
        }
        let line = format!("{line} {} to {}", clients.join(", "), suppliers.join(", "));
        self.finish(line, elem, indent.len() / 4, &[]);
    }

    /// `import P::*;`, `import P::x::**;`, `import P::**[@Safety];`, and
    /// the same of `expose`.
    fn import(&mut self, elem: ElementId, depth: usize, word: &str) {
        let model = self.model;
        let indent = &"    ".repeat(depth);
        // an exposure keeps the text it names what it exposes by, which is
        // exact where the model is not: `v::**` and `v::*::**` are one
        // import in it
        let kept = match word {
            "expose" => self.kept_text(elem),
            _ => None,
        };
        let filtered = self.filtered(elem);
        let target = match kept {
            Some(kept) => self.imported_as(elem, Some(kept)),
            None => self.imported_as(elem, None),
        };
        let Some(target) = target else {
            self.leave_out(elem, indent);
            return;
        };
        // an exposure is always private, and says nothing of it
        let visibility = match (word, model.member_visibility(elem)) {
            ("expose", _) => "",
            (_, Some(Vis::Public)) => "public ",
            (_, Some(Vis::Protected)) => "protected ",
            (_, Some(Vis::Private)) => "private ",
            (_, None) => "",
        };
        let every = match model.flag(elem, "isImportAll") && word == "import" {
            true => "all ",
            false => "",
        };
        let line = format!("{indent}{visibility}{word} {every}{target}");
        // what the import holds besides -- a `doc` -- is said in its body;
        // the text kept of it, and the package a filter makes, are not
        let skip: Vec<ElementId> = model
            .owned(elem)
            .iter()
            .copied()
            .filter(|&it| model.kind(it) == K::TextualRepresentation || Some(it) == filtered)
            .collect();
        self.finish(line, elem, depth, &skip);
    }

    /// The package of no name a filtered import imports from, where it is
    /// one: it holds the import written and the conditions in brackets.
    fn filtered(&self, import: ElementId) -> Option<ElementId> {
        let model = self.model;
        let target = member_target(model, import)?;
        (model.kind(target) == K::Package
            && model.name(target).is_none()
            && model.owner(target) == Some(import))
        .then_some(target)
    }

    /// What an import names, with the `::*`, `::**` and the filters in
    /// brackets it is written with.
    fn imported(&mut self, import: ElementId) -> Option<String> {
        self.imported_as(import, None)
    }

    /// [`imported`](Self::imported), with what is imported from written
    /// as `kept` where the document kept the text of it.
    fn imported_as(&mut self, import: ElementId, kept: Option<String>) -> Option<String> {
        let model = self.model;
        if let Some(package) = self.filtered(import) {
            let inner =
                model.owned(package).iter().copied().find(|&it| {
                    matches!(model.kind(it), K::NamespaceImport | K::MembershipImport)
                })?;
            let mut said = match kept {
                Some(kept) => kept,
                None => self.imported(inner)?,
            };
            for &member in model.owned(package) {
                if model.kind(member) != K::ElementFilterMembership {
                    continue;
                }
                let condition = match model.maybe(member, "condition") {
                    Some(Value::Ref(condition)) => Some(*condition),
                    _ => model.owned(member).first().copied(),
                }?;
                let _ = write!(said, "[{}]", self.expr(condition)?);
            }
            return Some(said);
        }
        if let Some(kept) = kept {
            return Some(kept);
        }
        self.importing = true;
        let target = member_target(model, import).and_then(|it| self.name_of(it));
        self.importing = false;
        let all = matches!(model.kind(import), K::NamespaceImport | K::NamespaceExpose);
        let tail = match (all, model.flag(import, "isRecursive")) {
            (true, true) => "::*::**",
            (true, false) => "::*",
            (false, true) => "::**",
            (false, false) => "",
        };
        Some(format!("{}{tail}", target?))
    }

    /// `[n]`, `[l..u]` or `[*]` from the bounds a multiplicity holds.
    fn multiplicity(&mut self, range: ElementId) -> Option<String> {
        let model = self.model;
        let bound = |prop: &str| match model.maybe(range, prop) {
            Some(Value::Ref(bound)) => Some(*bound),
            _ => None,
        };
        let mut bounds: Vec<ElementId> = match (bound("lowerBound"), bound("upperBound")) {
            (Some(lower), Some(upper)) if lower != upper => vec![lower, upper],
            (_, Some(upper)) => vec![upper],
            _ => Vec::new(),
        };
        if bounds.is_empty() {
            bounds = match model.maybe(range, "bound") {
                Some(Value::RefList(bounds)) if !bounds.is_empty() => bounds.clone(),
                _ => model
                    .owned(range)
                    .iter()
                    .copied()
                    .filter(|&b| model.kind(b).is_a(K::Expression))
                    .collect(),
            };
        }
        let written: Option<Vec<String>> = bounds.iter().map(|&b| self.expr(b)).collect();
        match written.as_deref() {
            Some([one]) => Some(format!("[{one}]")),
            Some([lower, upper]) => Some(format!("[{lower}..{upper}]")),
            _ => None,
        }
    }

    /// Say that something a declaration holds is not in its heading: in
    /// the list, and as a note where it would have stood. A heading has no
    /// line of its own to put `// not written` on, and what is dropped
    /// without a word reads as a model that never held it.
    fn missing(&mut self, what: &str, within: ElementId) -> String {
        self.unwritten
            .push((what.to_string(), self.where_is(within)));
        format!("//* not written: {what} */")
    }

    /// The value a feature is given, where it is given one.
    fn value_of(&self, feature: ElementId) -> Option<ElementId> {
        let model = self.model;
        model.owned(feature).iter().find_map(|&rel| {
            match (model.kind(rel), model.maybe(rel, "value")) {
                (K::FeatureValue, Some(Value::Ref(value))) => Some(*value),
                // derived, and so not in a document of stored properties:
                // the value is what the feature value owns
                (K::FeatureValue, _) => model.owned(rel).first().copied(),
                _ => None,
            }
        })
    }

    /// The text an expression was written as, where the document kept it.
    fn kept_text(&self, expr: ElementId) -> Option<String> {
        let model = self.model;
        model.owned(expr).iter().find_map(|&child| {
            if model.kind(child) != K::TextualRepresentation {
                return None;
            }
            let language = model.maybe(child, "language").and_then(Value::as_str)?;
            if !language.eq_ignore_ascii_case("sysml") && !language.eq_ignore_ascii_case("kerml") {
                return None;
            }
            let body = model.maybe(child, "body").and_then(Value::as_str)?.trim();
            (!body.is_empty()).then(|| body.to_string())
        })
    }

    /// An expression as the notation writes it.
    fn expr(&self, expr: ElementId) -> Option<String> {
        if !self.structural {
            if let Some(text) = self.kept_text(expr) {
                return Some(text);
            }
        }
        self.structure(expr)
    }

    /// The arguments an invocation is handed: the values of its own
    /// features, in order -- the result it comes to is no argument, and
    /// neither is the type `x as T` names.
    fn arguments(&self, expr: ElementId) -> Vec<ElementId> {
        self.handed(expr)
            .into_iter()
            .map(|(_, value)| value)
            .collect()
    }

    /// Each argument's value, with the parameter it is for where that has
    /// to be said: where the argument names it -- `NamedArgument : Feature
    /// = ownedRelationship += ParameterRedefinition '=' ownedRelationship
    /// += ArgumentValue` -- or where the redefinitions, marked implied,
    /// are not of the parameters the order would have them be.
    fn handed(&self, expr: ElementId) -> Vec<(Option<ElementId>, ElementId)> {
        let model = self.model;
        let mut written = Vec::new();
        let mut implied = Vec::new();
        for &it in model.owned(expr) {
            if !model.kind(it).is_a(K::Feature)
                || matches!(model.member_role(it), Some(Role::Return | Role::Result))
            {
                continue;
            }
            let Some(value) = self.value_of(it) else {
                continue;
            };
            let mut parameter = None;
            for &rel in model.owned(it) {
                if let (K::Redefinition, Some(Value::Ref(redefined))) =
                    (model.kind(rel), model.maybe(rel, "redefinedFeature"))
                {
                    let said = !model.flag(rel, "isImplied");
                    parameter = Some((*redefined, said));
                    if said {
                        break;
                    }
                }
            }
            written.push((parameter.filter(|&(_, said)| said).map(|(it, _)| it), value));
            implied.push(parameter.map(|(it, _)| it));
        }
        if written.iter().all(|(named, _)| named.is_none()) {
            // every one of them redefines a parameter, and not the one
            // that stands where it does
            let all: Option<Vec<ElementId>> = implied.iter().copied().collect();
            if let Some(all) = all.filter(|all| self.out_of_order(all)) {
                for ((named, _), parameter) in written.iter_mut().zip(all) {
                    *named = Some(parameter);
                }
            }
        }
        written
    }

    /// Whether the parameters arguments stand for, in the order of the
    /// arguments, are other than the first of the one function or type
    /// that declares them. Nothing can be told of those of something the
    /// document only refers to.
    fn out_of_order(&self, parameters: &[ElementId]) -> bool {
        let model = self.model;
        let Some(owner) = parameters.first().and_then(|&it| model.owner(it)) else {
            return false;
        };
        if self.outside.contains_key(&owner) {
            return false;
        }
        let takes = model.owned(owner).iter().copied().filter(|&it| {
            model.kind(it).is_a(K::Feature)
                && model.member_role(it).is_none()
                && (!model.kind(owner).is_a(K::Behavior)
                    || matches!(model.direction(it), Some("in" | "inout")))
        });
        !takes.take(parameters.len()).eq(parameters.iter().copied())
    }

    /// `named(a, b)`, or `named(x = a, y = b)` where the arguments name
    /// the parameters they are for. An argument list is one or the other
    /// (`'(' ( PositionalArgumentList | NamedArgumentList )? ')'`), so one
    /// whose first argument alone goes unnamed is, where `arrow` allows
    /// one, the `a->f(x = b)` that makes such a list, and any other
    /// mixture is not written.
    fn invoked_with(&self, named: &str, holder: ElementId, arrow: bool) -> Option<String> {
        let mut said: Vec<(Option<String>, String)> = Vec::new();
        for (parameter, value) in self.handed(holder) {
            let parameter = match parameter {
                Some(parameter) => Some(sysml_syntax::quote(&self.simple_name(parameter)?)),
                None => None,
            };
            said.push((parameter, self.expr(value)?));
        }
        let list = |said: &[(Option<String>, String)]| -> String {
            said.iter()
                .map(|(parameter, value)| match parameter {
                    Some(parameter) => format!("{parameter} = {value}"),
                    None => value.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let unnamed = said.iter().filter(|(name, _)| name.is_none()).count();
        if unnamed == 0 || unnamed == said.len() {
            return Some(format!("{named}({})", list(&said)));
        }
        match said.split_first() {
            Some(((None, first), rest)) if arrow && unnamed == 1 => {
                Some(format!("({first})->{named}({})", list(rest)))
            }
            _ => None,
        }
    }

    /// The elements an expression names rather than is handed: what it
    /// invokes, the type it classifies by, the feature a chain goes to.
    fn named_in(&self, expr: ElementId) -> Vec<ElementId> {
        let model = self.model;
        model
            .owned(expr)
            .iter()
            .filter(|&&it| model.kind(it) == K::Membership && !model.flag(it, "isImplied"))
            .filter_map(|&it| match model.maybe(it, "memberElement") {
                Some(Value::Ref(named)) => Some(*named),
                _ => None,
            })
            .collect()
    }

    /// The type a classification names: `x istype T` owns a parameter
    /// typed by it, and `x as T` a result that is (`TypeReferenceMember :
    /// ParameterMembership = ownedMemberFeature = TypeReference`,
    /// `TypeResultMember`, `TypeReference : Feature = ownedRelationship +=
    /// ReferenceTyping`). A model built from the notation names it outright.
    fn classified_by(&self, expr: ElementId) -> Option<ElementId> {
        let model = self.model;
        let outright = self.named_in(expr).first().copied();
        outright.or_else(|| {
            model
                .owned(expr)
                .iter()
                .copied()
                .filter(|&it| model.kind(it).is_a(K::Feature) && self.value_of(it).is_none())
                .find_map(|it| {
                    model.owned(it).iter().find_map(|&rel| {
                        match (model.kind(rel), model.maybe(rel, "type")) {
                            (K::FeatureTyping, Some(Value::Ref(ty)))
                                if !model.flag(rel, "isImplied") =>
                            {
                                Some(*ty)
                            }
                            _ => None,
                        }
                    })
                })
        })
    }

    /// An expression written from what it is, for a document that does
    /// not keep its text. Every operation is parenthesised: the notation's
    /// precedence is not something to get wrong, and parentheses add
    /// nothing to the model.
    fn structure(&self, expr: ElementId) -> Option<String> {
        let model = self.model;
        if let Some(literal) = self.literal(expr) {
            return Some(literal);
        }
        // `-1` is a minus over a literal, and is written as the number
        // it is rather than as the operation, parenthesised
        if model.kind(expr) == K::OperatorExpression {
            match sysml_model::literal_of(model, expr) {
                Some(sysml_model::Literal::Int(int)) => return Some(int.to_string()),
                Some(sysml_model::Literal::Real(real)) => return Some(format!("{real:?}")),
                _ => {}
            }
        }
        let arguments = || -> Option<Vec<String>> {
            self.arguments(expr)
                .into_iter()
                .map(|it| self.expr(it))
                .collect()
        };
        match model.kind(expr) {
            K::NullExpression => Some("null".to_string()),
            K::FeatureReferenceExpression => {
                let referent = match model.maybe(expr, "referent") {
                    Some(Value::Ref(referent)) => Some(*referent),
                    _ => self.named_in(expr).first().copied(),
                };
                // `accept when x > 1` refers to the expression it holds
                let Some(referent) = referent else {
                    let held = model.owned(expr).iter().copied().find(|&it| {
                        model.kind(it).is_a(K::Expression)
                            && model.member_role(it) != Some(Role::Return)
                    })?;
                    return self.expr(held);
                };
                // a parameter of the body an expression is in is named as
                // it is declared, and has no qualified name to be named by
                let local = model.owner(referent).is_some_and(|owner| {
                    model.kind(owner) == K::Expression && model.direction(referent).is_some()
                });
                match local {
                    true => model.name(referent).map(sysml_syntax::quote),
                    false => self.feature_ref(referent),
                }
            }
            K::InvocationExpression => {
                // `OwnedFeatureChainMember`: the chain it invokes
                let chain = model.owned(expr).iter().copied().find(|&it| {
                    model.kind(it) == K::Feature
                        && model.owning_member(it)
                        && !self.chain(it).is_empty()
                });
                let named = match (chain, self.named_in(expr).first()) {
                    (Some(chain), _) => self.feature_ref(chain)?,
                    (None, invoked) => self.name_of(*invoked?)?,
                };
                // `xs->select { in x; ... }` and `xs->reduce '+'`: a body
                // and a function are written after an arrow, with no
                // list of arguments around them
                if let [from, body] = self.arguments(expr)[..] {
                    let a_body = model.kind(body) == K::FeatureReferenceExpression
                        && model
                            .owned(body)
                            .iter()
                            .any(|&it| model.kind(it) == K::Expression);
                    if a_body {
                        return Some(format!(
                            "({})->{named} {}",
                            self.expr(from)?,
                            self.expr(body)?
                        ));
                    }
                }
                self.invoked_with(&named, expr, true)
            }
            K::ConstructorExpression => {
                let invoked = self.named_in(expr).first().copied()?;
                let named = self.name_of(invoked)?;
                let result = model
                    .owned(expr)
                    .iter()
                    .copied()
                    .find(|&it| model.member_role(it) == Some(Role::Return))?;
                Some(format!("new {}", self.invoked_with(&named, result, false)?))
            }
            K::MetadataAccessExpression => {
                let of = self.named_in(expr).first().copied()?;
                Some(format!("{}.metadata", self.name_of(of)?))
            }
            K::FeatureChainExpression => {
                let [from]: [String; 1] = arguments()?.try_into().ok()?;
                // the one feature it names, or each step of the chain it
                // owns: `FeatureChainMember : Membership =
                // FeatureReferenceMember | OwnedFeatureChainMember`
                let to: Vec<ElementId> = match self.named_in(expr).last().copied() {
                    Some(named) => vec![named],
                    None => model
                        .owned(expr)
                        .iter()
                        .copied()
                        .find(|&it| model.kind(it) == K::Feature && model.owning_member(it))
                        .map(|it| self.chain(it))?,
                };
                // a name needs no parentheses to be chained from: `x.u.v`
                let named = self
                    .arguments(expr)
                    .first()
                    .is_some_and(|&it| model.kind(it) == K::FeatureReferenceExpression);
                let mut said = match named {
                    true => from,
                    false => format!("({from})"),
                };
                for step in to {
                    let _ = write!(said, ".{}", sysml_syntax::quote(&self.simple_name(step)?));
                }
                Some(said)
            }
            K::SelectExpression | K::CollectExpression => {
                let [from, body]: [String; 2] = arguments()?.try_into().ok()?;
                // `xs->select { ... }` is an invocation of the function
                let word = match model.kind(expr) {
                    K::SelectExpression => ".?",
                    _ => ".",
                };
                Some(format!("({from}){word}{body}"))
            }
            K::IndexExpression => {
                let [from, index]: [String; 2] = arguments()?.try_into().ok()?;
                Some(format!("({from})#({index})"))
            }
            K::OperatorExpression => {
                let operator = model.maybe(expr, "operator").and_then(Value::as_str)?;
                let classifies = matches!(
                    operator,
                    "as" | "meta" | "istype" | "hastype" | "@" | "@@" | "all"
                );
                if classifies {
                    let ty = self.name_of(self.classified_by(expr)?)?;
                    // `w meta T` is of the element `w` names, and what it
                    // is handed is what reads that element's metadata:
                    // `MetadataArgument : Feature = ownedRelationship +=
                    // MetadataValue`, whose value is a `MetadataReference`
                    let handed: Vec<String> = self
                        .arguments(expr)
                        .into_iter()
                        .map(|it| match model.kind(it) {
                            K::MetadataAccessExpression if matches!(operator, "meta" | "@@") => {
                                self.name_of(*self.named_in(it).first()?)
                            }
                            _ => self.expr(it),
                        })
                        .collect::<Option<_>>()?;
                    return match handed.as_slice() {
                        [] => Some(format!("{operator}{}{ty}", spacer(operator))),
                        [of] => Some(format!("({of} {operator} {ty})")),
                        _ => None,
                    };
                }
                let handed = arguments()?;
                match (operator, handed.as_slice()) {
                    ("if", [condition, then, otherwise]) => {
                        Some(format!("(if {condition} ? {then} else {otherwise})"))
                    }
                    // `(a, b, c)` nests to the right, and is written flat
                    (",", [first, rest]) => {
                        let rest = rest
                            .strip_prefix('(')
                            .and_then(|it| it.strip_suffix(')'))
                            .filter(|it| it.contains(','))
                            .unwrap_or(rest);
                        Some(format!("({first}, {rest})"))
                    }
                    ("[", [value, unit]) => Some(format!("({value} [{unit}])")),
                    ("#", [from, index]) => Some(format!("({from})#({index})")),
                    (_, [one]) => Some(format!("({operator}{}{one})", spacer(operator))),
                    (_, [left, right]) => Some(format!("({left} {operator} {right})")),
                    _ => None,
                }
            }
            K::TriggerInvocationExpression => {
                let how = model.maybe(expr, "kind").and_then(Value::as_str)?;
                let [what]: [String; 1] = arguments()?.try_into().ok()?;
                Some(format!("{how} {what}"))
            }
            // a body: the parameters it declares, and the expression it
            // comes to
            K::Expression => {
                // `xs->reduce '+'`: `FunctionReference : Expression =
                // ownedRelationship += ReferenceTyping`
                let function = model.owned(expr).iter().find_map(|&rel| {
                    match (model.kind(rel), model.maybe(rel, "type")) {
                        (K::FeatureTyping, Some(Value::Ref(function)))
                            if !model.flag(rel, "isImplied") =>
                        {
                            Some(*function)
                        }
                        _ => None,
                    }
                });
                if let Some(function) = function {
                    return self.name_of(function);
                }
                let result = model.owned(expr).iter().copied().find(|&it| {
                    model.member_role(it) == Some(Role::Result)
                        && model.kind(it).is_a(K::Expression)
                })?;
                let declared: Vec<ElementId> = model
                    .owned(expr)
                    .iter()
                    .copied()
                    .filter(|&it| {
                        model.kind(it).is_a(K::Feature)
                            && model.direction(it) == Some("in")
                            && model.name(it).is_some()
                    })
                    .collect();
                let came_to = self.expr(result)?;
                let mut said = String::from("{ ");
                for parameter in declared {
                    let _ = write!(said, "in {}; ", sysml_syntax::quote(model.name(parameter)?));
                }
                let _ = write!(said, "{came_to} }}");
                Some(said)
            }
            _ => None,
        }
    }

    /// A literal as the notation writes it, or nothing for an expression
    /// that is not one.
    fn literal(&self, expr: ElementId) -> Option<String> {
        let model = self.model;
        // asked only of a literal that has a value: `*` has none, and
        // asking it for one is asking for a property it does not have
        let value = model.maybe(expr, "value");
        match (model.kind(expr), value) {
            (K::LiteralInfinity, _) => Some("*".to_string()),
            (K::LiteralInteger, Some(Value::Int(n))) => Some(n.to_string()),
            (K::LiteralRational, Some(Value::Real(r))) => Some(format!("{r:?}")),
            (K::LiteralBoolean, Some(Value::Bool(b))) => Some(b.to_string()),
            (K::LiteralString, Some(Value::String(s))) => Some(string(s)),
            _ => None,
        }
    }

    /// The name a type is written by where something is typed by it: a
    /// conjugated port definition is its port definition, conjugated.
    fn type_name(&self, ty: ElementId) -> Option<String> {
        if self.model.kind(ty) == K::ConjugatedPortDefinition {
            let original = self.model.owner(ty)?;
            return Some(format!("~{}", self.name_of(original)?));
        }
        self.name_of(ty)
    }

    /// The features a feature is the chain of, where it is one.
    fn chain(&self, feature: ElementId) -> Vec<ElementId> {
        self.model.chaining_feature(feature).to_vec()
    }

    /// `a.b.c` for a feature that is the chain of `a`, `b` and `c`.
    fn chained(&self, feature: ElementId) -> Option<String> {
        let chain = self.chain(feature);
        let (first, rest) = chain.split_first()?;
        let mut said = self.name_of(*first)?;
        for &link in rest {
            said.push('.');
            said.push_str(&sysml_syntax::quote(&self.simple_name(link)?));
        }
        Some(said)
    }

    /// The name a feature is referred to by: its qualified name, or the
    /// chain of names it is.
    fn feature_ref(&self, feature: ElementId) -> Option<String> {
        if !self.outside.contains_key(&feature)
            && self.model.name(feature).is_none()
            && !self.chain(feature).is_empty()
        {
            return self.chained(feature);
        }
        self.name_of(feature)
    }

    /// The name `elem` is referred to by from where it is being written:
    /// the name `outside` gives it, or its path down from the nearest
    /// namespace around the scope that holds it -- `Automobile` within
    /// the package that declares it, where `'Package Example'::Automobile`
    /// would not reach a private one -- taken from further out wherever a
    /// nearer declaration of the same name would be found first. Nothing
    /// where a step on the way down has no name.
    fn name_of(&self, elem: ElementId) -> Option<String> {
        let model = self.model;
        let mut around: Vec<ElementId> = Vec::new();
        let mut at = self.scope;
        while let Some(e) = at {
            around.push(e);
            at = model.owner(e);
        }
        // the name alone, where an import around the scope brings it in
        // and nothing nearer answers to it: what `private import
        // ScalarValues::*;` is written for, and the only way to a private
        // member a view exposes
        if let Some(name) = self.simple_name(elem).filter(|_| !self.importing) {
            for &nearer in &around {
                if self.declares(nearer, &name, elem) {
                    break;
                }
                if self.imports(nearer, elem) {
                    return Some(sysml_syntax::quote(&name));
                }
            }
        }
        if let Some(named) = self.outside.get(&elem) {
            // the library's own name, unless something nearer answers to
            // its first segment: `$::Views::asTreeDiagram` past a package
            // of the model's own called `Views`
            let first = sysml_syntax::split_qualified(named).into_iter().next()?;
            let shadowed = around
                .iter()
                .any(|&nearer| self.declares(nearer, &first, elem));
            return Some(match shadowed {
                true => format!("$::{named}"),
                false => named.clone(),
            });
        }
        let path = self.path(elem);
        // the nearest namespace around the scope that holds `elem`, and
        // the names down from it
        for (depth, &outer) in around.iter().enumerate() {
            let Some(from) = path.iter().position(|(e, _)| *e == outer) else {
                continue;
            };
            let below = &path[from + 1..];
            // the scope is `elem` itself or inside it: it is named from
            // further out
            let Some((first_at, Some(first))) = below.first() else {
                continue;
            };
            let Some(names) = below
                .iter()
                .map(|(_, name)| name.as_deref())
                .collect::<Option<Vec<&str>>>()
            else {
                continue;
            };
            // what stands inside a feature redefining one of the library's
            // inherits the library's under the same name
            let borrowed = model
                .naming_element(*first_at)
                .is_some_and(|it| self.outside.contains_key(&it));
            if borrowed && around[..depth].contains(first_at) {
                continue;
            }
            // a nearer declaration of the first name would be found first
            let shadowed = around[..depth]
                .iter()
                .any(|&nearer| self.declares(nearer, first, *first_at));
            if shadowed {
                continue;
            }
            return Some(sysml_syntax::quote_qualified(names));
        }
        // from the top, where every step is named
        let names: Vec<&str> = path
            .iter()
            .skip_while(|(e, name)| name.is_none() && model.owner(*e).is_none())
            .map(|(_, name)| name.as_deref())
            .collect::<Option<Vec<&str>>>()?;
        let first = names.first()?;
        let shadowed = around.iter().any(|&nearer| {
            path.iter()
                .find(|(_, name)| name.as_deref() == Some(*first))
                .is_some_and(|&(top, _)| self.declares(nearer, first, top))
        });
        let said = sysml_syntax::quote_qualified(names);
        Some(match shadowed {
            true => format!("$::{said}"),
            false => said,
        })
    }

    /// Whether `namespace` imports `elem` by its name: an import of the
    /// namespace it is in, or of it.
    fn imports(&self, namespace: ElementId, elem: ElementId) -> bool {
        let model = self.model;
        let owner_name = |of: ElementId| -> Option<String> {
            // a stand-in for the library has no owner here, and is in the
            // namespace its name says
            let named = self.outside.get(&of)?;
            let mut segments = sysml_syntax::split_qualified(named);
            segments.pop();
            Some(sysml_syntax::quote_qualified(
                segments.iter().map(String::as_str),
            ))
        };
        model.owned(namespace).iter().any(|&member| {
            if model.flag(member, "isImplied") {
                return false;
            }
            match (model.kind(member), member_target(model, member)) {
                (K::NamespaceImport | K::NamespaceExpose, Some(imported)) => {
                    model.owner(elem) == Some(imported)
                        || (self.outside.contains_key(&elem)
                            && self.outside.get(&imported).is_some()
                            && owner_name(elem).as_ref() == self.outside.get(&imported))
                }
                (K::MembershipImport | K::MembershipExpose, Some(imported)) => imported == elem,
                _ => false,
            }
        })
    }

    /// `elem` and every namespace it is in, from the top down, each with
    /// the name it answers to, where it answers to one.
    fn path(&self, elem: ElementId) -> Vec<(ElementId, Option<String>)> {
        let model = self.model;
        let mut path = Vec::new();
        let mut at = Some(elem);
        while let Some(e) = at {
            path.push((e, self.simple_name(e)));
            at = model.owner(e);
        }
        path.reverse();
        path
    }

    /// The one name an element answers to: its effective name, or, where
    /// that is borrowed from something the document only refers to, the
    /// last segment of the name that stands for it. A stand-in for the
    /// library is named by its `@id`, and a redefinition that borrows its
    /// name was named by that.
    fn simple_name(&self, elem: ElementId) -> Option<String> {
        let model = self.model;
        let naming = model.naming_element(elem).unwrap_or(elem);
        if let Some(named) = self
            .outside
            .get(&naming)
            .or_else(|| self.outside.get(&elem))
        {
            return sysml_syntax::split_qualified(named).pop();
        }
        model
            .effective_name(elem)
            // `doc <a> /* ... */` answers to its short name alone
            .or_else(|| model.effective_short_name(elem))
            .map(str::to_string)
    }

    /// Whether `namespace` holds something other than `but` that answers
    /// to `name`: a member of its own, one it inherits from a type it
    /// specializes, or one an import of it brings in.
    fn declares(&self, namespace: ElementId, name: &str, but: ElementId) -> bool {
        let mut seen = HashSet::new();
        self.declares_within(namespace, name, but, &mut seen, 0)
    }

    fn declares_within(
        &self,
        namespace: ElementId,
        name: &str,
        but: ElementId,
        seen: &mut HashSet<ElementId>,
        depth: usize,
    ) -> bool {
        let model = self.model;
        if depth > 8 || !seen.insert(namespace) {
            return false;
        }
        // a chain is what its last step is: `connector ~ c.b featured by
        // x` inherits what `b` has
        if let Some(&last) = model.chaining_feature(namespace).last() {
            if self.declares_within(last, name, but, seen, depth + 1) {
                return true;
            }
        }
        for &member in model.owned(namespace) {
            if member == but || Some(member) == self.borrower.get() {
                continue;
            }
            let answers = model.effective_name(member) == Some(name)
                || model.maybe(member, "memberName").and_then(Value::as_str) == Some(name)
                || model
                    .maybe(member, "declaredShortName")
                    .and_then(Value::as_str)
                    == Some(name);
            if answers && !model.flag(member, "isImplied") {
                return true;
            }
            // `redefinition b redefines a;` stands in a package, and
            // relates `b`: the package inherits nothing by it
            let specific = match model.kind(member) {
                K::FeatureTyping => model.maybe(member, "typedFeature"),
                K::Subclassification => model.maybe(member, "subclassifier"),
                K::Specialization => model.maybe(member, "specific"),
                K::Conjugation => model.maybe(member, "conjugatedType"),
                K::Subsetting | K::ReferenceSubsetting => model.maybe(member, "subsettingFeature"),
                K::Redefinition => model.maybe(member, "redefiningFeature"),
                _ => None,
            };
            if matches!(specific, Some(Value::Ref(it)) if *it != namespace) {
                continue;
            }
            let general = match model.kind(member) {
                K::FeatureTyping => model.maybe(member, "type"),
                K::Subclassification => model.maybe(member, "superclassifier"),
                K::Specialization => model.maybe(member, "general"),
                K::Conjugation => model.maybe(member, "originalType"),
                K::Subsetting | K::ReferenceSubsetting => model.maybe(member, "subsettedFeature"),
                K::Redefinition => model.maybe(member, "redefinedFeature"),
                K::NamespaceImport => model.maybe(member, "importedNamespace"),
                K::MembershipImport => {
                    if let Some(Value::Ref(imported)) = model.maybe(member, "importedMembership") {
                        if *imported != but && model.effective_name(*imported) == Some(name) {
                            return true;
                        }
                    }
                    None
                }
                _ => None,
            };
            if let Some(Value::Ref(general)) = general {
                if !self.outside.contains_key(general)
                    && self.declares_within(*general, name, but, seen, depth + 1)
                {
                    return true;
                }
            }
        }
        false
    }

    fn visibility(&self, elem: ElementId) -> &'static str {
        match self.model.member_visibility(elem) {
            Some(Vis::Private) => "private",
            Some(Vis::Protected) => "protected",
            _ => "",
        }
    }

    /// An element this does not write: said in the text where it would
    /// have been, so a reader sees the gap, and listed.
    fn leave_out(&mut self, elem: ElementId, indent: &str) {
        let kind = self.model.kind(elem).name();
        let _ = writeln!(self.out, "{indent}// not written: {kind}");
        self.unwritten.push((kind.to_string(), self.where_is(elem)));
    }

    /// The element something left out was in, by name.
    fn where_is(&self, elem: ElementId) -> String {
        let mut at = Some(elem);
        while let Some(e) = at {
            if let Some(name) = self.name_of(e) {
                return name;
            }
            at = self.model.owner(e);
        }
        "the top level".to_string()
    }
}

/// The unnamed chains a relationship reaches: `a.b` in `:> a.b`, or in
/// the ends of a connector. A chain nothing reaches is a declaration,
/// `feature chains a.b;`.
fn chains_of_names(model: &Model) -> HashSet<ElementId> {
    let chain = |it: &ElementId| {
        model.kind(*it) == K::Feature
            && model.name(*it).is_none()
            && !model.chaining_feature(*it).is_empty()
    };
    // SysML declares no feature that is not a usage, and an expression
    // that names one nothing at all: `first a.b` in a transition owns its
    // chain outright
    let only_named = model.ids().filter(|&it| {
        model.owner(it).is_some_and(|owner| {
            let kind = model.kind(owner);
            [
                K::Usage,
                K::Definition,
                K::InstantiationExpression,
                K::FeatureReferenceExpression,
            ]
            .iter()
            .any(|&it| kind.is_a(it))
        })
    });
    let reached = model
        .ids()
        .filter(|&it| {
            let kind = model.kind(it);
            kind.is_a(K::Relationship) && !kind.is_a(K::Type)
        })
        .flat_map(|relation| {
            let owner = model.owner(relation);
            model
                .props(relation)
                .flat_map(|(_, value)| match value {
                    Value::Ref(one) => vec![*one],
                    Value::RefList(all) => all.clone(),
                    _ => Vec::new(),
                })
                // its own steps and what features it say nothing of it
                .filter(move |&reached| Some(reached) != owner)
        });
    only_named.chain(reached).filter(chain).collect()
}

/// What a relationship of this metaclass relates, as the properties that
/// name its two sides, and how a declaration of one is written: the word
/// that names it, and the words before the one side and between the two.
#[allow(clippy::type_complexity)]
fn relates(
    kind: K,
) -> Option<(
    &'static str,
    &'static str,
    &'static str,
    (&'static str, &'static str),
)> {
    Some(match kind {
        K::Subclassification => (
            "subclassifier",
            "superclassifier",
            "specialization",
            ("subclassifier", "specializes"),
        ),
        K::Specialization => (
            "specific",
            "general",
            "specialization",
            ("subtype", "specializes"),
        ),
        K::FeatureTyping => (
            "typedFeature",
            "type",
            "specialization",
            ("typing", "typed by"),
        ),
        K::Subsetting => (
            "subsettingFeature",
            "subsettedFeature",
            "specialization",
            ("subset", "subsets"),
        ),
        K::Redefinition => (
            "redefiningFeature",
            "redefinedFeature",
            "specialization",
            ("redefinition", "redefines"),
        ),
        K::Conjugation => (
            "conjugatedType",
            "originalType",
            "conjugation",
            ("conjugate", "conjugates"),
        ),
        K::Disjoining => (
            "typeDisjoined",
            "disjoiningType",
            "disjoining",
            ("disjoint", "from"),
        ),
        K::FeatureInverting => (
            "featureInverted",
            "invertingFeature",
            "inverting",
            ("inverse", "of"),
        ),
        K::TypeFeaturing => (
            "featureOfType",
            "featuringType",
            "featuring",
            ("featuring", "by"),
        ),
        _ => return None,
    })
}

/// What an import or exposure brings in: the namespace whose members it
/// imports, or the one membership.
fn member_target(model: &Model, import: ElementId) -> Option<ElementId> {
    let prop = match model.kind(import) {
        K::NamespaceImport | K::NamespaceExpose => "importedNamespace",
        _ => "importedMembership",
    };
    match model.maybe(import, prop) {
        Some(Value::Ref(target)) => Some(*target),
        _ => None,
    }
}

/// Whether a usage of `kind` owned by a type of kind `owning` is composite
/// where it does not say: what `sysml_model`'s builder decides of one.
fn composite_by_default(kind: K, owning: K) -> bool {
    if kind == K::ReferenceUsage
        || kind.is_a(K::AttributeUsage)
        || kind.is_a(K::EventOccurrenceUsage)
        || !kind.is_a(K::Usage)
        || owning.is_a(K::DataType)
        || owning.is_a(K::AttributeUsage)
    {
        return false;
    }
    if owning.is_a(K::PortDefinition) || owning.is_a(K::PortUsage) {
        return !kind.is_a(K::SuccessionAsUsage) && !kind.is_a(K::BindingConnectorAsUsage);
    }
    !kind.is_a(K::PortUsage)
}

/// A comment's body between `/*` and `*/`, written so that what KerML
/// 8.2.3.3.2 leaves of it is the body again, to the character: each line
/// after the first down a margin of `*`, which is taken off with one
/// space after it and leaves the line's own indentation; the `*/` on a
/// line of its own where the body ends in a line terminator, and hard
/// against the last character where it does not -- `/* said */` is `said `
/// with its space, and `/* said*/` is `said`.
fn comment(body: &str, indent: &str) -> String {
    let lines: Vec<&str> = body.split('\n').collect();
    let (first, rest) = lines.split_first().unwrap_or((&"", &[]));
    if rest.is_empty() && first.trim().is_empty() {
        return "/* */".to_string();
    }
    // a first line that is empty or begins with white space is not said
    // beside the `/*`, where both are dropped; it goes under it
    let beside = !first.is_empty() && !first.starts_with([' ', '\t', '\u{c}']);
    let mut said = String::from("/*");
    let under: &[&str] = match beside {
        true => {
            let _ = write!(said, " {first}");
            rest
        }
        false => &lines,
    };
    let last = under.len().wrapping_sub(1);
    for (at, line) in under.iter().enumerate() {
        match (at == last, line.is_empty()) {
            // the body ends in a line terminator
            (true, true) => {
                let _ = write!(said, "\n{indent} ");
            }
            (_, true) => {
                let _ = write!(said, "\n{indent} *");
            }
            (_, false) => {
                let _ = write!(said, "\n{indent} * {line}");
            }
        }
    }
    said.push_str("*/");
    said
}

/// A string literal: quoted, with what would end it escaped, and what a
/// string cannot hold as it is -- `STRING_CHARACTER` is "any printable
/// character other than backslash or \"" -- written as KerML's Table 4
/// writes it.
fn string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\\' | '"' => out.extend(['\\', ch]),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// What goes between a prefix operator and its operand: nothing after a
/// symbol, a space after a word.
fn spacer(operator: &str) -> &'static str {
    match operator.chars().all(|c| c.is_ascii_alphabetic()) {
        true => " ",
        false => "",
    }
}

/// How a connector of this metaclass is written, where it is one.
fn connects(kind: K) -> Option<Connects> {
    let (keyword, lead, between, alone) = match kind {
        K::ConnectionUsage => ("connection", "connect", "to", true),
        K::InterfaceUsage => ("interface", "connect", "to", false),
        K::AllocationUsage => ("allocation", "allocate", "to", true),
        K::BindingConnectorAsUsage => ("binding", "bind", "=", true),
        K::SuccessionAsUsage => ("succession", "first", "then", true),
        K::FlowUsage => ("flow", "from", "to", false),
        K::SuccessionFlowUsage => ("succession flow", "from", "to", false),
        K::Connector => ("connector", "from", "to", false),
        K::BindingConnector => ("binding", "", "=", false),
        K::Succession => ("succession", "first", "then", false),
        K::Flow => ("flow", "from", "to", false),
        K::SuccessionFlow => ("succession flow", "from", "to", false),
        _ => return None,
    };
    Some(Connects {
        keyword,
        lead,
        between,
        alone,
    })
}

/// The word a performance, exhibition, inclusion, event or assertion of
/// something declared elsewhere is written with.
fn performs(kind: K) -> Option<&'static str> {
    Some(match kind {
        K::PerformActionUsage => "perform",
        K::ExhibitStateUsage => "exhibit",
        K::IncludeUseCaseUsage => "include",
        K::EventOccurrenceUsage => "event",
        K::AssertConstraintUsage => "assert",
        _ => return None,
    })
}

/// The keyword a declaration of this metaclass is written with, for the
/// metaclasses written as `keyword name : T :> S [m] { ... }` -- and
/// nothing for the rest, whose notation is a construct of its own.
fn keyword(kind: K) -> Option<&'static str> {
    Some(match kind {
        K::Package => "package",
        K::LibraryPackage => "library package",
        K::Namespace => "namespace",
        K::AttributeDefinition => "attribute def",
        K::AttributeUsage => "attribute",
        K::EnumerationDefinition => "enum def",
        K::EnumerationUsage => "enum",
        K::OccurrenceDefinition => "occurrence def",
        K::OccurrenceUsage => "occurrence",
        K::EventOccurrenceUsage => "event occurrence",
        K::ItemDefinition => "item def",
        K::ItemUsage => "item",
        K::PartDefinition => "part def",
        K::PartUsage => "part",
        K::PortDefinition => "port def",
        K::PortUsage => "port",
        K::ReferenceUsage => "ref",
        K::ConnectionDefinition => "connection def",
        K::ConnectionUsage => "connection",
        K::InterfaceDefinition => "interface def",
        K::InterfaceUsage => "interface",
        K::AllocationDefinition => "allocation def",
        K::AllocationUsage => "allocation",
        K::FlowDefinition => "flow def",
        K::FlowUsage => "flow",
        K::SuccessionFlowUsage => "succession flow",
        K::ActionDefinition => "action def",
        K::ActionUsage => "action",
        K::PerformActionUsage => "perform action",
        K::DecisionNode => "decide",
        K::MergeNode => "merge",
        K::ForkNode => "fork",
        K::JoinNode => "join",
        K::StateDefinition => "state def",
        K::StateUsage => "state",
        K::ExhibitStateUsage => "exhibit state",
        K::ConstraintDefinition => "constraint def",
        K::ConstraintUsage => "constraint",
        K::AssertConstraintUsage => "assert constraint",
        K::RequirementDefinition => "requirement def",
        K::RequirementUsage => "requirement",
        K::ConcernDefinition => "concern def",
        K::ConcernUsage => "concern",
        K::CalculationDefinition => "calc def",
        K::CalculationUsage => "calc",
        K::CaseDefinition => "case def",
        K::CaseUsage => "case",
        K::AnalysisCaseDefinition => "analysis def",
        K::AnalysisCaseUsage => "analysis",
        K::VerificationCaseDefinition => "verification def",
        K::VerificationCaseUsage => "verification",
        K::UseCaseDefinition => "use case def",
        K::UseCaseUsage => "use case",
        K::IncludeUseCaseUsage => "include use case",
        K::ViewDefinition => "view def",
        K::ViewUsage => "view",
        K::ViewpointDefinition => "viewpoint def",
        K::ViewpointUsage => "viewpoint",
        K::RenderingDefinition => "rendering def",
        K::RenderingUsage => "rendering",
        K::MetadataDefinition => "metadata def",
        // what a user's keyword declares: `#service def X;`
        K::Definition => "def",
        K::Type => "type",
        K::Classifier => "classifier",
        K::Class => "class",
        K::DataType => "datatype",
        K::Structure => "struct",
        K::Association => "assoc",
        K::AssociationStructure => "assoc struct",
        K::Behavior => "behavior",
        K::Function => "function",
        K::Predicate => "predicate",
        K::Interaction => "interaction",
        K::Metaclass => "metaclass",
        K::Feature => "feature",
        K::Step => "step",
        K::Expression => "expr",
        K::Connector => "connector",
        K::BindingConnector => "binding",
        K::Succession => "succession",
        K::Flow => "flow",
        K::SuccessionFlow => "succession flow",
        K::BooleanExpression => "bool",
        K::Invariant => "inv",
        _ => return None,
    })
}

/// Whether a metaclass is written only in KerML.
fn kerml_only(kind: K) -> bool {
    matches!(
        kind,
        K::Type
            | K::Classifier
            | K::Class
            | K::DataType
            | K::Structure
            | K::Association
            | K::AssociationStructure
            | K::Behavior
            | K::Function
            | K::Predicate
            | K::Interaction
            | K::Metaclass
            | K::Feature
            | K::Step
            | K::Namespace
            | K::Connector
            | K::BindingConnector
            | K::Succession
            | K::Flow
            | K::SuccessionFlow
            | K::BooleanExpression
            | K::Invariant
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text`, resolved without a library, exported and read back the way
    /// `import_json` reads a document, and written -- from the text each
    /// expression kept, or from what it is.
    fn written(text: &str, kept_text: bool) -> Written {
        let mut ws = sysml_semantics::Workspace::new();
        ws.add_file("m.sysml", text);
        ws.resolve_all();
        // what an import imports is the resolver's, and is handed to the
        // export as `sysml export` hands it
        let mut extras = sysml_interchange::Extras::default();
        let ids: Vec<ElementId> = ws.model().ids().collect();
        for id in ids {
            if let Some(target) = ws.imported_alias(id).or_else(|| ws.import_of(id)) {
                extras.import_targets.insert(id, target);
            }
        }
        let document = sysml_interchange::to_json_with(ws.model(), &extras).to_string();
        let (model, roots, _) = sysml_interchange::read_json(document.as_bytes()).unwrap();
        write_with(&model, &roots, &HashMap::new(), kept_text)
    }

    #[test]
    fn an_expression_is_written_from_what_it_is_where_no_text_was_kept() {
        let text = "package P {\n\
                    \tcalc def Sq { in x; x * x }\n\
                    \tattribute a = 1 + 2 * 3;\n\
                    \tattribute b = -a;\n\
                    \tattribute c = if a > 0 ? a else 0;\n\
                    \tattribute d = Sq(a);\n\
                    \tattribute e = (1, 2, 3);\n\
                    \tattribute f = \"say \\\"so\\\"\";\n\
                    \tattribute g = null;\n\
                    }\n";
        let from_structure = written(text, false);
        let sysml = &from_structure.sysml;
        for said in [
            "x * x",
            "attribute a = (1 + (2 * 3));",
            "attribute b = (-a);",
            "attribute c = (if (a > 0) ? a else 0);",
            "attribute d = Sq(a);",
            "attribute e = (1, 2, 3);",
            "attribute f = \"say \\\"so\\\"\";",
            "attribute g = null;",
        ] {
            assert!(sysml.contains(said), "no `{said}` in\n{sysml}");
        }
        assert!(
            from_structure.unwritten.is_empty(),
            "{:?}",
            from_structure.unwritten
        );
        // and the text kept, where it was
        let kept = written(text, true).sysml;
        assert!(kept.contains("attribute a = 1 + 2 * 3;"), "{kept}");
        assert!(
            kept.contains("attribute c = if a > 0 ? a else 0;"),
            "{kept}"
        );
    }

    /// A name is written the way it is found from where it stands: what an
    /// import brings in by itself, a private member from inside the
    /// namespace that holds it, and from `$::` where something nearer
    /// answers to the name it starts with.
    #[test]
    fn a_name_is_written_the_way_it_is_found_from_where_it_stands() {
        let text = "package Lib { part def Wheel; }\n\
                    package P {\n\
                    \tprivate import Lib::*;\n\
                    \tprivate part def Hidden;\n\
                    \tpart w : Wheel;\n\
                    \tpart h : Hidden;\n\
                    \tpart def Q {\n\
                    \t\tpart def Lib;\n\
                    \t\tpart def Wheel;\n\
                    \t\tpart x : $::Lib::Wheel;\n\
                    \t\tpart y : Wheel;\n\
                    \t}\n\
                    }\n";
        let sysml = written(text, true).sysml;
        assert!(sysml.contains("part w : Wheel;"), "{sysml}");
        assert!(sysml.contains("part h : Hidden;"), "{sysml}");
        // past a `Lib` and a `Wheel` of `Q`'s own
        assert!(sysml.contains("part x : $::Lib::Wheel;"), "{sysml}");
        assert!(sysml.contains("part y : Wheel;"), "{sysml}");
        // an import names what it imports in full
        assert!(sysml.contains("private import Lib::*;"), "{sysml}");
    }
}
