//! Working a written name out to the element it names.
//!
//! A name is looked up from where it was written, outward: the members of
//! the enclosing namespace, then what it inherits, then what it imports,
//! then the namespace that owns it, and so on to the root. Visibility
//! narrows what each step may answer with, and a qualified name walks that
//! whole search once per segment.
//!
//! What a lookup *finds* is here; what is then done with it is in `reify`.

use std::collections::{HashMap, HashSet};

use sysml_model::{ElementId, ElementKind, Value, Vis};
use sysml_syntax::{SyntaxKind, SyntaxNode, TextRange};

use crate::syntax::*;
use crate::{reaches, Access, Reference, ResolveStats, Unresolved, Workspace, MAX_INHERITANCE};

/// Where one lookup has been.
#[derive(Default)]
struct Been {
    /// The namespaces searched, each with the way it was searched in.
    seen: HashSet<(ElementId, Access, bool)>,
    /// What a search found and the filter of the import that asked for it
    /// turned away. The search is not made twice, and another import of
    /// the same namespace -- `import Lib::*[@A]; import Lib::*[@B];` --
    /// filters by something else.
    turned_away: HashMap<(ElementId, Access, bool), ElementId>,
}

/// How far a lookup may reach past a namespace's own members.
///
/// These four travelled as loose arguments through a chain of three
/// methods, two of them adjacent booleans: `lookup_guarded(sup, name,
/// sub_access, true, false, exclude, guard)` said which was which only
/// in the reader's memory, and swapping them typechecks. Carried as one
/// thing and named where each is built, they cannot be.
#[derive(Clone, Copy)]
pub(crate) struct Reach {
    /// Which members the search may see. A private member answers a
    /// name written inside the namespace and not one written outside.
    access: Access,
    /// Whether what the namespace inherits is searched.
    inherited: bool,
    /// A member the answer must not be -- the declaration whose own
    /// clause is being resolved, which would otherwise answer itself.
    exclude: Option<ElementId>,
}

impl Reach {
    /// Everything a name written in a namespace may reach: what the
    /// namespace has, what it inherits and what it imports.
    pub(crate) fn all(access: Access) -> Reach {
        Reach {
            access,
            inherited: true,
            exclude: None,
        }
    }

    /// ... but never this member.
    pub(crate) fn excluding(self, exclude: Option<ElementId>) -> Reach {
        Reach { exclude, ..self }
    }

    /// ... and the inherited members only where `inherited`.
    pub(crate) fn inheriting(self, inherited: bool) -> Reach {
        Reach { inherited, ..self }
    }

    /// ... and seeing only what `access` allows. The walk narrows this
    /// as it climbs: a private member of a supertype answers a name
    /// written in the subtype, and a private member of what that
    /// supertype imports does not.
    pub(crate) fn narrowed_to(self, access: Access) -> Reach {
        Reach { access, ..self }
    }
}

impl Workspace {
    /// The element a whole name answers to, read from the root.
    ///
    /// Visibility has no part in it: this is the index a tool searches, not a
    /// name a model wrote, and `Vault::Sealed` names the same element whether
    /// or not the file asking could have written it.
    /// [`resolve_from`](Self::resolve_from) is the other question.
    ///
    /// `Namespace::resolveGlobal` is one of the four the metamodel writes as
    /// prose rather than OCL. The last segment names the candidates and the
    /// whole name picks one out. The answers are kept, and so is which
    /// elements declare which name ([`declaring`](Self::declaring)): found by
    /// a scan of every name in the workspace, each new name asked for cost
    /// one, and resolving the standard library asks for some dozens.
    ///
    /// The candidates are gathered rather than searched for: ranking them the
    /// way [`search_names`](Self::search_names) does is work for a person
    /// choosing between near misses, and taking only the best few first
    /// would let enough elements called `x` push `SomePackage::x`
    /// out of its own answer.
    pub fn named_globally(&mut self, qualified: &str) -> Option<ElementId> {
        if let Some(&found) = self.globals.get(qualified) {
            return found;
        }
        // compared name by name, so that `'My Pkg'::x` is asked for the
        // way it is written and `A::'B::C'` is not `A::B::C`
        let wanted = sysml_syntax::split_qualified(qualified);
        let declared = wanted.last().cloned().unwrap_or_default();
        let candidates = self.declaring(&declared);
        let found = candidates.into_iter().find(|&it| {
            let mut segments = Vec::new();
            let mut current = Some(it);
            while let Some(e) = current.filter(|&e| e != self.root) {
                segments.push(self.model.name(e).unwrap_or("?"));
                current = self.model.owner(e);
            }
            segments.reverse();
            segments == wanted
        });
        self.globals.insert(qualified.to_string(), found);
        found
    }
    /// The elements that declare `name`, in the order the model holds
    /// them: what [`named_elements`](Self::named_elements) filtered by the
    /// name gives.
    ///
    /// An index, entered as the model grows, so only the elements made
    /// since the last question are read. An element is named as it is
    /// made, except the end of a connector, which resolution makes and
    /// then names: that goes through
    /// [`name_element`](Self::name_element), which enters it.
    pub(crate) fn declaring(&mut self, name: &str) -> Vec<ElementId> {
        let (entered, by_name) = &mut self.declared;
        for id in self.model.ids().skip(*entered) {
            if let Some(declared) = self.model.name(id) {
                by_name.entry(declared.to_string()).or_default().push(id);
            }
        }
        *entered = self.model.len();
        by_name.get(name).cloned().unwrap_or_default()
    }
    /// Resolve a qualified name starting from the scope that contains
    /// `elem`. `elem` itself is excluded from name matches: a feature's own
    /// (effective) name must not shadow the inherited feature it redefines.
    pub fn resolve_from(&mut self, elem: ElementId, segments: &[String]) -> Option<ElementId> {
        self.resolve_written(elem, segments, true, None)
    }
    /// As `resolve_from`, of a name that stands where the grammar has a
    /// feature: what is performed, connected or bound. `perform Brake;`
    /// of a definition names nothing, as `part x :> Brake;` does.
    pub(crate) fn resolve_feature(
        &mut self,
        elem: ElementId,
        segments: &[String],
    ) -> Option<ElementId> {
        self.resolve_written(elem, segments, true, Some(ElementKind::Feature))
    }
    /// As `resolve_from`, saying whether the declaration the name is
    /// written on may answer with itself.
    pub(crate) fn resolve_written(
        &mut self,
        elem: ElementId,
        segments: &[String],
        may_name_itself: bool,
        expected: Option<ElementKind>,
    ) -> Option<ElementId> {
        if segments.is_empty() {
            return None;
        }
        self.depth += 1;
        // Kept for the whole walk and put back afterwards: an import
        // resolving its own path is a reference of its own, written
        // where the import is rather than where the name that woke it
        // was.
        let outer = std::mem::replace(&mut self.origin, elem);
        let exclude = Some(elem);
        let found = self.resolve_segments(elem, segments, exclude).or_else(|| {
            // The declaration is kept out of the first walk so it cannot answer for
            // itself -- but that is about where the walk *ends*, and the name may
            // pass through the declaration on the way: `classifier C specializes
            // C::D { classifier D; }` reaches a member of its own, and the first
            // segment of that path is the name being declared. So the walk is made
            // again with the declaration allowed to answer, and what it landed on
            // decides.
            let hit = self.resolve_segments(elem, segments, None)?;
            if hit != elem {
                return Some(hit);
            }
            // A self-reference (`part p4 :> p4;`) is a legal name where
            // the language allows one. But a feature with no name of its
            // own answers to the name of what it redefines, and that is
            // the very thing being looked up here. Letting it match
            // itself would make the answer its own premise: `attribute
            // :>> nothingHere;` would resolve, and a model naming
            // something that exists nowhere would be reported as sound.
            let names_itself = self.model.name(elem) == segments.last().map(String::as_str);
            (may_name_itself && names_itself).then_some(hit)
        });
        // "The metaclass of the memberElement must conform to the
        // expected metaclass in the context of the name resolution ...
        // if the resulting Element does not have the proper type for
        // its context, then the qualified name has no resolution"
        // (KerML 8.2.3.5.1). `feature aa subsets non;` names nothing
        // when `non` is a classifier, however plainly the name is
        // there: what a feature subsets is a feature.
        let mismatch = found
            .zip(expected)
            .filter(|&(hit, kind)| !self.model.kind(hit).is_a(kind));
        let found =
            found.filter(|&hit| expected.is_none_or(|kind| self.model.kind(hit).is_a(kind)));
        self.depth -= 1;
        // an outermost lookup's, for the miss recorded after it: the
        // lookups made on the way, for imports and the like, are not
        if self.depth == 0 {
            self.wrong_kind = mismatch;
        }
        self.origin = outer;
        if found.is_none() {
            self.misses += 1;
            // A walk that found nothing named nothing. The segments a
            // walk started from inside this one recorded are not this
            // one's, and left behind they are handed to whatever
            // reference is recorded next -- which is how a rename comes
            // to rewrite a token the name never touched.
            self.chain.clear();
        }
        self.forget_provisional();
        found
    }
    /// Where an import's path was written, and what each part of it names. The
    /// wildcard at the end names nothing.
    ///
    /// An import that names nothing is a finding like any other: `import
    /// Vehicles::*;` where the package is spelled `Vehicle` brings in nothing,
    /// and every name the file expected then fails somewhere else -- or, in a
    /// file that only re-exports, goes quietly missing. Saying so at the
    /// import is saying it once, where the typo is.
    pub(crate) fn record_import(
        &mut self,
        import: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let (mut segments, mut at) = node
            .children()
            .find(|c| c.kind() == SyntaxKind::QUALIFIED_NAME)
            .map(|qname| (name_segments(&qname), segment_ranges(&qname)))
            .unwrap_or_default();
        while matches!(segments.last().map(String::as_str), Some("*" | "**")) {
            segments.pop();
            at.pop();
        }
        let (Some(first), Some(last), false) =
            (at.first().copied(), at.last().copied(), segments.is_empty())
        else {
            return;
        };
        let file = self.file_of(import);
        match self.resolve_from(import, &segments) {
            Some(target) => {
                stats.resolved += 1;
                self.record(import, file, last, last, &at, target);
            }
            None => {
                let whole = TextRange::new(first.start(), last.end());
                self.record_miss(file, whole, &segments, stats);
            }
        }
    }
    /// Resolve what an alias names, put it on the membership, and say
    /// where it was written -- renaming the element has to reach the
    /// alias too.
    pub(crate) fn record_alias(
        &mut self,
        alias: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let file = self.file_of(alias);
        // An alias writes exactly one name -- the parser puts one there
        // even where the text does not, empty rather than missing.
        for qname in node
            .children()
            .filter(|c| c.kind() == SyntaxKind::QUALIFIED_NAME)
        {
            let at = segment_ranges(&qname);
            let range = qname.text_range();
            match self.resolve_alias(alias) {
                Some(target) => {
                    stats.resolved += 1;
                    self.try_set(alias, "memberElement", Value::Ref(target));
                    // An alias used before it is reached here was worked
                    // out then, and what its name goes through was walked
                    // then; walked again, for the parts of the name are
                    // written here and mean what they mean.
                    self.resolve_from(alias, &name_segments(&qname));
                    self.record(alias, file, range, last_name_range(&qname), &at, target);
                }
                None => self.record_miss(file, range, &name_segments(&qname), stats),
            }
        }
    }
    /// Say that a name resolved to nothing, and count it.
    pub(crate) fn record_miss(
        &mut self,
        file: usize,
        range: TextRange,
        segments: &[String],
        stats: &mut ResolveStats,
    ) {
        stats.unresolved += 1;
        let wrong_kind = self.wrong_kind.take();
        let within = self.stopped.take();
        // Read from the smallest node holding the name rather than the
        // whole file: rendering the file per miss made a file of many
        // unresolved names cost the square of its length.
        let written = self
            .files
            .get(file)
            .map(|it| it.parse.syntax())
            // what is not in the file has nothing written there to read
            .filter(|root| root.text_range().contains_range(range))
            .and_then(|root| {
                let cover = root.covering_element(range);
                let node = match cover.as_node() {
                    Some(node) => node.clone(),
                    None => cover.parent()?,
                };
                let start = node.text_range().start();
                node.text()
                    .to_string()
                    .get(usize::from(range.start() - start)..usize::from(range.end() - start))
                    .map(str::to_string)
            });
        let name = written
            .and_then(|written| spelled_as_written(segments, &written))
            .unwrap_or_else(|| Self::spell(segments));
        self.unresolved.push(Unresolved {
            file,
            range,
            name,
            wrong_kind,
            within,
        });
    }
    /// Record a resolved reference, and with it every earlier segment of
    /// the qualified name that got there. `Classes::A` names the package
    /// as well as the class, and an editor renaming the package has to
    /// be told where it was named -- otherwise it rewrites the
    /// declaration and leaves the mentions of it behind.
    pub(crate) fn record(
        &mut self,
        from: ElementId,
        file: usize,
        range: TextRange,
        name_range: TextRange,
        at: &[TextRange],
        target: ElementId,
    ) {
        // the walk that reached `target`, and no other: a lookup that
        // walks no qualified name leaves the last one's steps behind, and
        // paired with these ranges they made `approved` in `(as A::T)
        // .approved` a mention of `A`
        let walked = std::mem::take(&mut self.chain);
        let walked = match walked.last() == Some(&target) {
            true => walked,
            false => Vec::new(),
        };
        self.references.push(Reference {
            file,
            range,
            name_range,
            target,
            from,
        });
        // the last segment is the reference just recorded
        let earlier = walked.len().saturating_sub(1);
        for (&range, &element) in at.iter().zip(walked.iter()).take(earlier) {
            self.references.push(Reference {
                file,
                range,
                name_range: range,
                target: element,
                from,
            });
        }
    }
    fn resolve_segments(
        &mut self,
        elem: ElementId,
        segments: &[String],
        exclude: Option<ElementId>,
    ) -> Option<ElementId> {
        let (mut current, rest) = if segments[0].is_empty() {
            (self.root, &segments[1..])
        } else {
            let first = self.resolve_first_segment(elem, &segments[0], exclude);
            self.stopped = None;
            (first?, &segments[1..])
        };
        // Kept per segment, and only handed over once the whole name has
        // resolved: a walk that gives up halfway named nothing, and one
        // started from inside this one (an import resolving its own
        // path) must not be mistaken for it.
        let mut walked = vec![current];
        for (at, seg) in rest.iter().enumerate() {
            let reach = Reach::all(Access::External).excluding(exclude);
            let Some(next) = self.lookup(current, seg, reach) else {
                self.stopped = (at + 1 == rest.len()).then_some(current);
                return None;
            };
            current = next;
            walked.push(current);
        }
        self.chain = walked;
        Some(current)
    }
    /// A name read from inside `elem`, which is where a relationship
    /// written in its declaration sits.
    pub(crate) fn resolve_inside(
        &mut self,
        elem: ElementId,
        segments: &[String],
    ) -> Option<ElementId> {
        let first = segments.first().filter(|it| !it.is_empty())?;
        let mut current = self.lookup(elem, first, Reach::all(Access::Internal))?;
        for seg in &segments[1..] {
            current = self.lookup(current, seg, Reach::all(Access::External))?;
        }
        Some(current)
    }
    fn resolve_first_segment(
        &mut self,
        elem: ElementId,
        name: &str,
        exclude: Option<ElementId>,
    ) -> Option<ElementId> {
        // "The qualified name specifies the redefinedFeature of a
        // Redefinition with an owningFeature that has an owningType. In
        // this case, the basic name resolution processes is repeated
        // with the general Type of each ownedSpecialization of the
        // owningType considered in turn as the local Namespace" (KerML
        // 8.2.3.5.1): what stands beside the feature is nothing it
        // could redefine.
        if self.redefining == Some(elem) {
            if let Some(owner) = self
                .model
                .owner(elem)
                .filter(|&it| self.model.kind(it).is_a(ElementKind::Type))
            {
                return self.resolve_redefined(owner, name, exclude);
            }
        }
        let mut scope = self.first_scope(elem);
        while let Some(ns) = scope {
            // a relationship that is no namespace has no members: what
            // `import a::**[f] { step a; }` holds besides is no name the
            // filter package's `a::**` could mean
            let kind = self.model.kind(ns);
            let namespace =
                !kind.is_a(ElementKind::Relationship) || kind.is_a(ElementKind::Namespace);
            if let Some(hit) = namespace
                .then(|| self.lookup(ns, name, Reach::all(Access::Internal).excluding(exclude)))
                .flatten()
            {
                return Some(hit);
            }
            scope = self.model.owner(ns);
        }
        None
    }
    /// Where a name written on `elem` is first looked for: what `elem` is
    /// written in, or `elem` itself where the name is read inside it.
    pub(crate) fn first_scope(&self, elem: ElementId) -> Option<ElementId> {
        match self.read_inside == Some(elem) {
            true => Some(elem),
            false => self.model.owner(elem),
        }
    }
    /// The name a redefinition is written with, in each general type of
    /// the type owning the redefining feature, and then in what that type
    /// is written in. The standard says only the first; its own library
    /// writes `:>> causes` of a `causes` declared beside the type, and
    /// the reference implementation reads it so.
    fn resolve_redefined(
        &mut self,
        owner: ElementId,
        name: &str,
        exclude: Option<ElementId>,
    ) -> Option<ElementId> {
        let generals = self.supertypes_of(owner);
        let mut hits = Vec::new();
        for general in generals {
            let reach = Reach::all(Access::Inherited).excluding(exclude);
            if let Some(hit) = self.lookup(general, name, reach) {
                if !hits.contains(&hit) {
                    hits.push(hit);
                }
            }
        }
        if let Some(hit) = self.most_refined(&hits) {
            return Some(hit);
        }
        let mut scope = self.model.owner(owner);
        while let Some(ns) = scope {
            let reach = Reach::all(Access::Internal).excluding(exclude);
            if let Some(hit) = self.lookup(ns, name, reach) {
                return Some(hit);
            }
            scope = self.model.owner(ns);
        }
        None
    }
    /// Resolve the name one relationship clause of a declaration writes,
    /// in the namespace the standard reads that relationship from.
    pub(crate) fn resolve_clause(
        &mut self,
        elem: ElementId,
        part: SyntaxKind,
        segments: &[String],
        may_name_itself: bool,
        expected: Option<ElementKind>,
    ) -> Option<ElementId> {
        match part {
            // `connector :HappensDuring from [1] shorterOccurrence
            // references thisOccurrence` -- "if the Specialization is a
            // ReferenceSubsetting, and its referencingFeature is an end
            // Feature whose owningType is a Connector, then the local
            // Namespace is the owningNamespace of the Connector" (KerML
            // 8.2.3.5.2), as `connect a to b` names what it names. Read
            // from the end, the `thisOccurrence` the connector's type
            // reaches came first and hid the one declared beside it.
            SyntaxKind::REFERENCES if self.model.flag(elem, "isEnd") => {
                let connector = self
                    .model
                    .owner(elem)
                    .filter(|&it| self.model.kind(it).is_a(ElementKind::Connector));
                self.resolve_written(
                    connector.unwrap_or(elem),
                    segments,
                    may_name_itself,
                    expected,
                )
            }
            SyntaxKind::REDEFINITION => {
                let outer = self.redefining.replace(elem);
                let found = self.resolve_written(elem, segments, may_name_itself, expected);
                self.redefining = outer;
                if found.is_some() || segments.len() == 1 {
                    return found;
                }
                // `:>> Base::x` where `Base` is imported beside the type
                // rather than beside what it specializes: the path says
                // which feature is meant wherever it is read from, and
                // the reference implementation reads it from here.
                self.resolve_written(elem, segments, may_name_itself, expected)
            }
            _ => self.resolve_written(elem, segments, may_name_itself, expected),
        }
    }
    /// Look up `name` as a member of `ns`.
    pub(crate) fn lookup(&mut self, ns: ElementId, name: &str, reach: Reach) -> Option<ElementId> {
        let mut guard = Been::default();
        self.lookup_guarded(ns, name, reach, &mut guard)
    }

    /// The guard is kept per namespace *and* per way of searching it: a
    /// subtype's walk meets its supertype first through the inheritance,
    /// seeing what a subtype may, and an `import all A::*` of the same
    /// supertype later asks for more. Keyed on the namespace alone, the
    /// second search was refused as a cycle and the name went unfound.
    fn lookup_guarded(
        &mut self,
        ns: ElementId,
        name: &str,
        reach: Reach,
        guard: &mut Been,
    ) -> Option<ElementId> {
        let key = (ns, reach.access, reach.inherited);
        if !guard.seen.insert(key) {
            return guard.turned_away.get(&key).copied();
        }
        // An alias was set aside for being too deep to work out here, and
        // everything until the outermost alias takes it up again is held
        // back and asked again afterwards. Searching on would only pay for
        // answers that are thrown away: a failed lookup goes on to the
        // namespace's imports, the scopes around it and a second walk, and
        // over a long chain of aliases that is a scan of the whole
        // namespace per link.
        if self.deferred_alias.is_some() {
            self.blocked += 1;
            return None;
        }
        // A namespace inherits from a namespace that inherits from a
        // namespace: the walk goes as deep as the model specializes,
        // and a model can specialize deeper than a stack goes. Past
        // this the walk stops and the name is reported unresolved,
        // which is a finding a reader can act on rather than a crash.
        if self.walking >= MAX_INHERITANCE {
            return None;
        }
        self.walking += 1;
        let found = self.lookup_walk(ns, name, reach, guard);
        self.walking -= 1;
        found
    }

    fn lookup_walk(
        &mut self,
        ns: ElementId,
        name: &str,
        reach: Reach,
        guard: &mut Been,
    ) -> Option<ElementId> {
        // Direct members and aliases, in the order they are written.
        let mut candidates = self.members_named(ns, name);
        // The root stands for every file's root namespace at once, and a
        // name reaches another file's only through what is visible of
        // it: "the global Namespace for a root Namespace includes all
        // the visible Memberships of all other root Namespaces" (KerML
        // 8.2.3.5.2). What the file declares or imports itself is the
        // local resolution, and comes first.
        let at_root = ns == self.root;
        let here = self.file_of(self.origin);
        if at_root {
            // Two files may declare a root package of the same name --
            // a model's own `Requirements` and the standard library's.
            // Which one is meant is settled by where the name was
            // written rather than by the order the files were loaded:
            // the library resolves within the library, a model within
            // its own files. `findings` reports the collision.
            let side = self.in_library(self.origin);
            candidates.sort_by_key(|&member| {
                (
                    self.file_of(member) != here,
                    self.in_library(member) != side,
                )
            });
            candidates.retain(|&member| {
                self.file_of(member) == here || self.visibility(member) == Vis::Public
            });
        }
        for child in candidates {
            if Some(child) == reach.exclude
                || !self.visible(child, reach.access)
                || self.refers_to_the_same(child, self.origin)
            {
                continue;
            }
            // an import is a member of the namespace but answers to no
            // name of its own, so the index never files one
            if self.model.kind(child) == ElementKind::Membership {
                if let Some(target) = self.resolve_alias(child) {
                    return Some(target);
                }
            } else {
                return Some(child);
            }
        }
        // the alias just asked for was set aside, and with it whatever
        // this walk would find: see `lookup_guarded`
        if self.deferred_alias.is_some() {
            return None;
        }
        // inherited members through specializations/typings. Private members
        // are not inherited; through an external path only public ones are
        // accessible.
        if reach.inherited {
            let sub_access = match reach.access {
                Access::Internal | Access::Inherited => Access::Inherited,
                Access::External => Access::External,
            };
            // Two supertypes may both answer to the name, and one of
            // their answers may be a refinement of the other's --
            // `classifier C specializes A, B` where `B` redefines
            // `A::f`. The refinement is the member, whichever order the
            // supertypes happen to be written in, so the answer is the
            // candidate no other candidate specializes.
            let mut hits = Vec::new();
            for sup in self.supertypes_of(ns) {
                if let Some(hit) =
                    self.lookup_guarded(sup, name, reach.narrowed_to(sub_access), guard)
                {
                    if !hits.contains(&hit) {
                        hits.push(hit);
                    }
                }
            }
            let hits = self.not_redefined(ns, hits, reach);
            if let Some(most) = self.most_refined(&hits) {
                return Some(most);
            }
        }
        // imported members: all imports apply inside the namespace itself,
        // only `public import`s re-export, and a subtype inherits what a
        // supertype imports unless it imported it privately
        // -- what a supertype imports publicly or protectedly is inherited
        // with the rest of what it has: `inheritableMemberships` takes its
        // `nonPrivateMemberships`, imported ones included
        for import in self.imports_of(ns) {
            let access = match reach.access {
                Access::Internal if at_root && self.file_of(import) != here => Access::External,
                access => access,
            };
            let shown = match access {
                Access::Internal => true,
                Access::Inherited => self.visibility(import) != Vis::Private,
                Access::External => self.visibility(import) == Vis::Public,
            };
            if !shown {
                continue;
            }
            let Some(imp) = self.import_target(import) else {
                continue;
            };
            // `import all` overrides target-side visibility
            let target_access = if imp.all {
                Access::Internal
            } else {
                Access::External
            };
            if imp.scope.brings_the_member() {
                // `import A::B;` makes the member visible under
                // the name the import wrote, and where that is
                // the member's own its short name answers too.
                // Where it is an alias's -- `import A::Alias;`
                // -- the member's own name was not imported,
                // and offering it as well would let a name the
                // importing file never wrote resolve. The alias's
                // other name was: what is imported is the membership,
                // `alias <s> N for X;`, with both.
                let wrote = imp.leaf.as_deref();
                let by_its_own_name =
                    wrote.is_some_and(|leaf| self.member_name_matches(imp.target, leaf));
                if (wrote == Some(name)
                    || imp.also.iter().any(|it| it == name)
                    || (by_its_own_name && self.member_name_matches(imp.target, name)))
                    && self.admits(imp.target, &imp.filters)
                {
                    return Some(imp.target);
                }
            }
            if imp.scope.brings_its_members() {
                let inherited = self.inherits_into_imports(imp.target);
                let within = reach.narrowed_to(target_access).inheriting(inherited);
                if let Some(hit) = self.lookup_guarded(imp.target, name, within, guard) {
                    if self.admits(hit, &imp.filters) {
                        return Some(hit);
                    }
                    guard
                        .turned_away
                        .insert((imp.target, target_access, inherited), hit);
                }
                if imp.scope.reaches_below() {
                    for desc in self.nested_visible(imp.target, target_access) {
                        if Some(desc) == reach.exclude || !self.member_name_matches(desc, name) {
                            continue;
                        }
                        // an alias answers with what it names, and it is
                        // that which the filters have to admit
                        let found = if self.model.kind(desc) == ElementKind::Membership {
                            match self.resolve_alias(desc) {
                                Some(target) => target,
                                None => continue,
                            }
                        } else {
                            desc
                        };
                        if self.admits(found, &imp.filters) {
                            return Some(found);
                        }
                    }
                    // "ownedMember->selectAsKind(Namespace)...
                    // visibleMemberships(excluded, true, includeAll)": what
                    // a namespace below imports publicly, and what a type
                    // below inherits, is visible there, and so is reached
                    // as what it declares is
                    for below in self.nested_visible(imp.target, target_access) {
                        let inherited = self.inherits_into_imports(below);
                        if !inherited && !self.re_exports(below) {
                            continue;
                        }
                        let within = reach.narrowed_to(target_access).inheriting(inherited);
                        if let Some(hit) = self.lookup_guarded(below, name, within, guard) {
                            if self.admits(hit, &imp.filters) {
                                return Some(hit);
                            }
                            guard
                                .turned_away
                                .insert((below, target_access, inherited), hit);
                        }
                    }
                }
            }
        }
        None
    }
    /// Does a namespace import anything publicly?
    fn re_exports(&mut self, ns: ElementId) -> bool {
        self.imports_of(ns)
            .into_iter()
            .any(|import| self.visibility(import) == Vis::Public)
    }
    /// Of what `ns` inherits under one name, what it does not redefine.
    ///
    /// `Type::removeRedefinedFeatures`: a type does not inherit "Features
    /// that are redefined by Features owned by the Type". So `part x2 :>>
    /// x;` leaves nothing called `x`, as `part :>> x;` -- named by what it
    /// redefines, however it wrote that: "the effectiveName of a Feature
    /// is ... that of its namingFeature" -- answers to each of its names.
    fn not_redefined(
        &mut self,
        ns: ElementId,
        hits: Vec<ElementId>,
        reach: Reach,
    ) -> Vec<ElementId> {
        if hits.is_empty() {
            return hits;
        }
        let redefined = self.redefined_in(ns);
        let mut kept = Vec::new();
        for hit in hits {
            let by = redefined
                .iter()
                .find(|(own, over)| {
                    Some(*own) != reach.exclude && *own != hit && over.contains(&hit)
                })
                .map(|(own, _)| *own);
            let left = match by {
                None => Some(hit),
                Some(own) => Some(own)
                    .filter(|&it| self.model.name(it).is_none())
                    .filter(|&it| self.visible(it, reach.access)),
            };
            kept.extend(left.filter(|it| !kept.contains(it)));
        }
        kept
    }
    /// The features of `ns` that say they redefine another, each with what
    /// it redefines and what that redefines in turn.
    fn redefined_in(&mut self, ns: ElementId) -> Vec<(ElementId, Vec<ElementId>)> {
        if let Some(known) = self.redefined.get(&ns) {
            return known.clone();
        }
        if self.redefining_in.contains(&ns) {
            // asked while working it out: what it comes to now is the
            // recursion's, and nothing that rests on it is kept
            self.blocked += 1;
            return Vec::new();
        }
        self.redefining_in.push(ns);
        let cut = self.misses;
        let refused = self.blocked;
        let mut found = Vec::new();
        for member in self.model.owned(ns).to_vec() {
            let mut over: Vec<ElementId> = Vec::new();
            let mut pending = vec![member];
            while let Some(feature) = pending.pop() {
                for up in self.redefines_as_written(feature) {
                    if up != member && !over.contains(&up) {
                        over.push(up);
                        pending.push(up);
                    }
                }
            }
            if !over.is_empty() {
                found.push((member, over));
            }
        }
        self.redefining_in.pop();
        if self.misses != cut {
            self.incomplete.insert(ns);
        }
        if self.blocked != refused {
            self.provisional.insert(ns);
        }
        self.redefined.insert(ns, found.clone());
        found
    }
    /// The features a declaration's own clauses say it redefines. A dotted
    /// one names a chain, which is a feature of its own.
    fn redefines_as_written(&mut self, feature: ElementId) -> Vec<ElementId> {
        let Some(node) = self.source.get(&feature).cloned() else {
            return Vec::new();
        };
        if !matches!(node.kind(), SyntaxKind::USAGE | SyntaxKind::CONTROL_STMT) {
            return Vec::new();
        }
        relationship_parts(&node)
            .into_iter()
            .filter(|(part, _)| *part == SyntaxKind::REDEFINITION)
            .flat_map(|(_, targets)| targets)
            .filter(|target| target.chain.len() <= 1)
            .filter_map(|target| {
                self.resolve_clause(
                    feature,
                    SyntaxKind::REDEFINITION,
                    &target.segments,
                    false,
                    Some(ElementKind::Feature),
                )
            })
            .collect()
    }
    /// Of several features answering to one name, the one no other of
    /// them specializes -- by what each declares, whether or not that has
    /// been reified yet: asked of the model alone, the answer changed with
    /// the order the declarations, and the files, came in.
    fn most_refined(&mut self, hits: &[ElementId]) -> Option<ElementId> {
        let mut refines = |other: ElementId, hit: ElementId| {
            other != hit && (reaches(&self.model, other, hit) || self.reaches(other, hit))
        };
        let refined = |hit: &&ElementId| !hits.iter().any(|&other| refines(other, **hit));
        hits.iter().find(refined).or(hits.first()).copied()
    }
    /// The members of `ns` that answer to `name`, in the order a walk
    /// of the namespace would have met them.
    pub(crate) fn members_named(&mut self, ns: ElementId, name: &str) -> Vec<ElementId> {
        if !self.members.contains_key(&ns) {
            let index = self.member_index(ns);
            self.members.insert(ns, index);
        }
        self.members[&ns].get(name).cloned().unwrap_or_default()
    }
    /// Every member of `ns`, filed under each name it answers to.
    ///
    /// Kept until a file arrives, because what resolution itself adds to
    /// a namespace is relationships and connector ends, and neither has
    /// a name to be found under.
    fn member_index(&self, ns: ElementId) -> HashMap<String, Vec<ElementId>> {
        let mut index: HashMap<String, Vec<ElementId>> = HashMap::new();
        for &member in self.model.owned(ns) {
            for name in self.member_names(member) {
                index.entry(name).or_default().push(member);
            }
        }
        index
    }
    /// Does `import T::*` of this namespace bring in what it inherits?
    ///
    /// A package's members are the ones written in it, but a type's
    /// are its own and every public one it inherits -- KerML puts them
    /// both in `Type::visibleMemberships` -- so importing a type
    /// imports what its supertypes give it.
    fn inherits_into_imports(&self, ns: ElementId) -> bool {
        self.model.kind(ns).is_a(ElementKind::Type)
    }
    /// Which side of the library boundary an element is written on:
    /// whether the root package holding it is a `library package`.
    pub(crate) fn in_library(&self, elem: ElementId) -> bool {
        let mut at = elem;
        while let Some(owner) = self.model.owner(at) {
            if owner == self.root {
                return self.model.kind(at).is_a(ElementKind::LibraryPackage);
            }
            at = owner;
        }
        false
    }
    /// One of the standard library's own types, `Actions::Action`, for an
    /// element that specializes it without saying so.
    ///
    /// The path is the library's and not a name the model wrote, so it is
    /// read in the library: a model is free to declare a root package
    /// called `Requirements` or `Actions` of its own -- `SimpleVehicleModel`
    /// does -- and asked from the root as a name written in that model, the
    /// model's package stood in front of the library's, held no
    /// `Actions::Action`, and every action in the workspace specialized
    /// nothing: `start`, `done` and `subj` named nothing.
    /// Where no library package of that name is loaded, the path is asked
    /// as though written at `elem`, which is what it always was.
    pub(crate) fn library_type(&mut self, elem: ElementId, path: &str) -> Option<ElementId> {
        let mut segments = path.split("::");
        let first = segments.next()?;
        let library = self
            .members_named(self.root, first)
            .into_iter()
            .find(|&it| self.in_library(it));
        let Some(mut current) = library else {
            let written: Vec<String> = std::iter::once(String::new())
                .chain(path.split("::").map(String::from))
                .collect();
            return self.resolve_from(elem, &written);
        };
        for seg in segments {
            // whatever it declares, `protected ref var` among it: the
            // path is the standard's and not a reference from outside
            current = self.lookup(current, seg, Reach::all(Access::Inherited))?;
        }
        Some(current)
    }
    /// Everything an `import N::**` reaches below `ns`: the members
    /// `access` can see, then the members of those, and so on down.
    ///
    /// The walk stops at a member it cannot see rather than stepping
    /// over it. KerML's `visibleMemberships` recurses only into member
    /// namespaces that are themselves visible, so a `private package`
    /// hides what is nested in it however public each of those is.
    pub(crate) fn nested_visible(&mut self, ns: ElementId, access: Access) -> Vec<ElementId> {
        let mut out = Vec::new();
        let mut stack: Vec<ElementId> = self.model.owned(ns).iter().rev().copied().collect();
        while let Some(at) = stack.pop() {
            if !self.visible(at, access) {
                continue;
            }
            // An alias is a membership of the namespace it is written in,
            // and so as much a visible member there as anything declared:
            // `import A::**;` reaches `alias AL for D;` in `A::N` as it
            // reaches `D`. It is the one relationship that is, and it has
            // nothing below it to walk into.
            let kind = self.model.kind(at);
            if kind == ElementKind::Membership {
                out.push(at);
                continue;
            }
            if kind.is_a(ElementKind::Relationship) {
                continue;
            }
            out.push(at);
            stack.extend(self.model.owned(at).iter().rev().copied());
        }
        out
    }
    /// Declared visibility of a member (imports default to private, other
    /// members to public).
    pub(crate) fn visibility(&mut self, elem: ElementId) -> Vis {
        if let Some(cached) = self.visibilities.get(&elem) {
            return *cached;
        }
        // what the member was declared with, read from the model rather
        // than worked out from the syntax a second time
        let vis = self.model.member_visibility(elem).unwrap_or_else(|| {
            // nothing written: an import keeps to itself, a member does not
            if self.model.kind(elem).is_a(ElementKind::Import) {
                Vis::Private
            } else {
                Vis::Public
            }
        });
        self.visibilities.insert(elem, vis);
        vis
    }
    pub(crate) fn visible(&mut self, elem: ElementId, access: Access) -> bool {
        match access {
            Access::Internal => true,
            Access::Inherited => self.visibility(elem) != Vis::Private,
            Access::External => self.visibility(elem) == Vis::Public,
        }
    }
    pub(crate) fn member_name_matches(&self, elem: ElementId, name: &str) -> bool {
        self.member_names(elem).iter().any(|known| known == name)
    }
    /// Whether two usages are each named after one written reference:
    /// `perform q; perform q;`. Neither is what the other performs.
    fn refers_to_the_same(&self, one: ElementId, other: ElementId) -> bool {
        if one == other
            || self.model.name(one).is_some()
            || self.model.owner(one) != self.model.owner(other)
        {
            return false;
        }
        let refers = |it: ElementId| self.source.get(&it).and_then(adapter_target_segments);
        refers(one).is_some_and(|written| refers(other) == Some(written))
    }
    /// Every name a member answers to: the one it was declared with or,
    /// where it declared none, the one it borrows from what it
    /// redefines (`attribute :>> mass = 10.0;` is found as `mass`), and
    /// its short name.
    pub(crate) fn member_names(&self, elem: ElementId) -> Vec<String> {
        let mut names = Vec::new();
        match self.model.name(elem) {
            Some(name) => names.push(name.to_string()),
            None => names.extend(self.effective_name(elem)),
        }
        names.extend(
            self.model
                .get(elem, "declaredShortName")
                .and_then(Value::as_str)
                .map(String::from),
        );
        names
    }
    /// Effective name of an unnamed feature from its first redefinition (or
    /// reference-subsetting) target's last segment. An unnamed `return`
    /// parameter is implicitly named `result` (KerML function semantics).
    fn effective_name(&self, elem: ElementId) -> Option<String> {
        let Some(node) = self.source.get(&elem) else {
            // A parameter the standard implies has no syntax to read.
            // `ReferenceUsage::namingFeature` -- "if this ReferenceUsage is the
            // payload parameter of a TransitionUsage, then its naming Feature is the
            // payloadParameter of the triggerAction" -- and what it subsets is that
            // parameter, which is how `bind payload = aState.aTransition.apayload;`
            // names it from the transition.
            return self
                .model
                .owned(elem)
                .iter()
                .find(|&&it| self.model.kind(it) == ElementKind::Subsetting)
                .and_then(|&it| self.model.subsetted_feature(it))
                .and_then(|named| self.model.name(named))
                .map(String::from);
        };
        // `do senseTemperature { out temp; }` is a statement rather than a
        // usage, and answers to what it performs all the same
        if node.kind() == SyntaxKind::CONTROL_STMT {
            if let Some(segments) = adapter_target_segments(node) {
                return segments.last().cloned();
            }
        } else if node.kind() != SyntaxKind::USAGE {
            return None;
        }
        // KerML's `namingFeature()` is what a feature redefines; SysML
        // adds what a variant, a perform, and a constraint a requirement
        // holds reference -- and no other `::>`: the unnamed end of
        // `connector [b] (x, c ::> b);` answers to nothing, and the `b`
        // its multiplicity names is the `b` outside
        let referenced_names = sysml_model::named_by_reference(&self.model, elem);
        for (part, targets) in relationship_parts(node) {
            if part == SyntaxKind::REDEFINITION
                || referenced_names && part == SyntaxKind::REFERENCES
            {
                if let Some(target) = targets.first() {
                    return target.segments.last().cloned();
                }
            }
        }
        // `perform providePower.generateTorque;` subsets the performed
        // feature, so the usage answers to `generateTorque` -- the same
        // target `supertypes_of` already inherits members through.
        //
        // A satisfaction does not. `PerformActionUsage::namingFeature`
        // is "the performedAction", and `ConstraintUsage::namingFeature`
        // names a constraint after what it refers to only "if
        // owningFeatureMembership ... oclIsKindOf(
        // RequirementConstraintMembership)": a `satisfy spec by v;` in a
        // part is under neither, and answers to no name. Named `spec`,
        // it stood beside the requirement it satisfies wherever an
        // `import P::**` reached both, and `verify spec.r { :>> m = x; }`
        // redefined the `m` of the satisfaction, whose value is bound,
        // where it meant the requirement's, whose value is a default.
        let satisfies = self
            .model
            .kind(elem)
            .is_a(ElementKind::SatisfyRequirementUsage);
        // Only the adapters the standard names after their target: a perform
        // (exhibit and include are performs), a required, assumed, verified or
        // framed constraint, and a variant. `satisfy vehicleSpecification by
        // vehicle_b` has no `namingFeature`, and answering to
        // `vehicleSpecification` it hid the requirement of that name from a
        // `**` import of everything beside it.
        let lead = node
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| !t.kind().is_trivia())
            .map(|t| t.kind());
        let named_after_target = !matches!(
            lead,
            Some(
                SyntaxKind::SATISFY_KW
                    | SyntaxKind::ASSERT_KW
                    | SyntaxKind::NOT_KW
                    | SyntaxKind::RENDER_KW
                    | SyntaxKind::EVENT_KW
            )
        );
        if let Some(segments) =
            adapter_target_segments(node).filter(|_| !satisfies && named_after_target)
        {
            return segments.last().cloned();
        }
        let leads_with_return = node
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| !t.kind().is_trivia())
            .is_some_and(|t| t.kind() == SyntaxKind::RETURN_KW);
        if leads_with_return {
            return Some("result".to_string());
        }
        None
    }
}

/// `segments` joined the way the source joined them: `a.cc` is a feature
/// chain, and reported as `a::cc` it named a path nobody wrote, which an
/// editor's quick fix then replaced with one that meant something else.
/// `None` where what is written is not plainly the segments and their
/// separators -- quoted names, a multiplicity in front -- and the plain
/// spelling stands.
fn spelled_as_written(segments: &[String], written: &str) -> Option<String> {
    let compact: String = written.chars().filter(|it| !it.is_whitespace()).collect();
    let (first, rest) = segments.split_first()?;
    let mut rest_of = compact.strip_prefix(first.as_str())?;
    let mut out = first.clone();
    for segment in rest {
        let (separator, after) = if let Some(after) = rest_of.strip_prefix("::") {
            ("::", after)
        } else {
            (".", rest_of.strip_prefix('.')?)
        };
        rest_of = after.strip_prefix(segment.as_str())?;
        out.push_str(separator);
        out.push_str(segment);
    }
    rest_of.is_empty().then_some(out)
}
