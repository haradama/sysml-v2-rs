# Changelog

Each crate published from this repository carries its own
version, because what a number moves for is a change in the crate it is
on. So an entry here names the crates it is about and the version each
went to; a crate not named in an entry did not change in it.

Dates are the day the tag was cut. Anything under **Unreleased** is on
`main` and is not on crates.io yet.

## Unreleased

## 2026-12-14

Published: `sysmlv2-syntax` **0.2.0**, `sysmlv2-model` **0.2.0**,
`sysmlv2-semantics` **0.2.0**, `sysmlv2-interchange` **0.3.0**,
`sysmlv2-diagram` **0.3.0**, `sysmlv2-rust` **0.2.0**,
`sysmlv2-lsp` **0.3.0**, `sysmlv2-cli` **0.3.0**. Every one is a
breaking release: the model a text builds, the document it is written
as and the drawing made of it all changed, as the entries below say,
and each crate that did not change that way itself is built on one that
did. `sysmlv2-stdlib` did not change and stays at 0.1.1.

### The library as the reference implementation's files have it

`sysmlv2-model`, `sysmlv2-semantics`, `sysmlv2-interchange`, `sysmlv2-cli`

Compared with the reference implementation's interchange files for the
whole standard library, 143 places differed in what an element owns;
2 do now, and both are what those files alone hold (a feature named `""`
inside an argument of `StatePerformances`, and an unnamed reference
usage at the end of the transition in `Actions::AcceptAction`).

- An attribute, item, part or port usage a definition or usage owns,
  with no explicit owned subsetting or redefinition, owns the `[1..1]`
  SysML 7.6.3 says "is implicitly declared" for it: an empty
  `Multiplicity`, after everything written, that subsets
  `Base::exactlyOne` by implication. So does an end with no
  multiplicity of its own, wherever it is declared (7.13.2). A
  redefinition of what a package owns, `attribute angle :>>
  angularMeasure;`, does not count against it, as those files have it.
  An enum value and a metadata usage have none. Written as text, it is
  left out, and reading the text back declares it again (breaking:
  `multiplicity` of such a usage was null).
- An end declared in a body, `connector k { end feature a references b;
  }`, is held by a `FeatureMembership` (`OwnedFeatureMember`); only the
  ends of `from a to b` and `(a, b)` are `EndFeatureMembership`s
  (breaking: every end of a connector was the latter). The model records
  which with `Model::set_end_member`, JSON read back included.
- `end [1] feature s references src;` in a connector's body made its
  cross feature twice, the second from the `[1]` read as a list end's.
- `x.metadata` owns no result parameter: `MetadataAccessExpression =
  ElementReferenceMember '.' 'metadata'` writes no `EmptyResultMember`,
  and the result is the one `Performances::MetadataAccessEvaluation` has
  (breaking).
- `xs->selectOne {in ref a { doc /* ... */ } ...}` keeps what the
  parameter's body says; the documentation was dropped.
- `self` and `that` are names like any other where the library declares
  them (`Base::Anything::self`, `Base::things::that`, and what redefines
  them): `thisConnection = self` in `Flows::Message` names
  `Actions::Action::self`, as the reference implementation's files have
  it, and not the definition `Message`, which is no feature for a
  feature reference to refer to. Without the library they still stand
  for the type they are written in.
- `satisfy r by p` reads `p` inside the satisfaction, whose subject
  parameter it is the value of, as the reference implementation does:
  `satisfy requirement viewpointConformance by that` in `Views::View`
  names `Base::things::that`, where it named the definition `View`.
  The satisfied requirement's own subject is passed over -- the
  satisfaction's subject redefines it -- so `by boiler` beside a
  requirement with `subject boiler` still names the `boiler` beside.
- Ten sentences of the grammar's whose connector is left with one end
  when a name resolves to nothing are no longer checked: no text writes
  a connector with one end in its list, and they came back alike only
  while both kinds of end were held alike.

### The last four sentences that came back as another model

`sysmlv2-syntax`, `sysmlv2-model`, `sysmlv2-semantics`, `sysmlv2-cli`

- `message of [1] :> a = b` gives the payload what it subsets and its
  value, as `PayloadFeatureSpecializationPart = MultiplicityPart
  FeatureSpecialization+` and `ValuePart?` have it. Both went to the
  flow, which came back as `flow :> a = b of [1]`.
- `protected if g then b;` keeps its guard. The visibility in front hid
  the `if`, and the branch came back as `protected else b;`.
- `then individual requirement r ::> q;` declares a requirement after a
  succession, as `then action b;` does. It was taken for the end the
  succession runs to, a bare reference, and the requirement was lost.
- Written back from JSON, the `a` of `event a::b::c crosses a` is not
  where `a::b::c` stands, so the crossing is no longer written first.
- The sentence `end … bind b = Foo::Bar.Foo::Bar.a.b { … }` is checked
  only where every name it uses is defined, as was meant: an end that
  names nothing cannot be written back.

### Names, ends and order, as the standard says

`sysmlv2-syntax`, `sysmlv2-model`, `sysmlv2-semantics`, `sysmlv2-cli`,
`sysmlv2-diagram`

- A feature that declares no name is named after what it redefines, and
  after what it references only where SysML says so: a variant, a
  perform, and a constraint a requirement assumes, requires, frames or
  verifies. `ref part ::> hub;` and the unnamed end of `connector [b]
  (x, c ::> b);` answer to no name, so that `[b]` is the `b` outside,
  whichever way the connector is written. A diagram still labels such a
  usage with what it refers to.
- A relationship that is no namespace has no members to look a name up
  in: the `a::**` of `import a::**[f] { step a; }` is not the `step a`
  beside it.
- `end x bind a = b;` is a binding whose cross feature is `x`, as
  `UsagePrefix` has it, and so are `end x connect`, `end x first` and
  `end ref x bind`. The `bind a` was dropped without a word. A binding
  with more ends than two declares the rest in its body, and is written
  back that way.
- `first a if g then x ::> b;` makes `x` the end its succession runs to,
  where it stood beside the transition, and names the source on the
  transition as any other guarded succession does.
- Written back from JSON: the anonymous `member` of an end is no longer
  taken for its cross feature; metadata in a body that `about` follows
  stays in the body; a flow's value stands before its ends; and an end
  is no longer placed at a name the heading wrote before it.

### How many a subset is, as the standard says

`sysmlv2-rust`

- `sysml rustgen` gives a usage that says nothing of how many the
  multiplicity of what it subsets or redefines, as SysML 7.6.3 has it:
  `attribute mass :>> ISQ::mass;` and `attribute mass :> ISQ::mass;` are
  `[*]`, and so a `Vec<f64>`, where they were one `f64`. The default of
  one is only for a usage that names neither. A model that means one
  mass writes `attribute mass :> ISQ::mass[1];`.

### What sentences made from the grammar found

`sysmlv2-syntax`, `sysmlv2-model`, `sysmlv2-semantics`,
`sysmlv2-interchange`, `sysmlv2-cli`, `sysmlv2-diagram`,
`sysmlv2-rust`, `sysmlv2-lsp`

Read and looked up:

- Forms the grammar writes are no longer refused, among them
  `bind a = e ::> b;`, `#M <x> = 1;`, `state def parallel { }` and
  `end a #M connect ...`; and forms it does not write are reported, such
  as what follows an alias's or an import's body, `[]`, and `send` in the
  body of a part.
- A definition named where a feature is referred to is reported, so
  `check` refuses `verify` or `satisfy` of a bare definition; `verify
  requirement : R;` verifies one.
- `accept s do action { ... } then b;` is one transition, which goes on
  past the body; `connect`, `bind` and `first` take metadata and an end
  in front; and the end of a `binding x ::> a = b` keeps its name.
- The `constant` in `end constant x part f;` is the cross feature's, and
  `end a succession flow f ...` is a succession flow.
- `then b;` after a state is a transition; transitions, control nodes
  and payloads keep what they declare; several `chains` clauses are one
  chain; interface ends are ports.
- The name after `connector` with no `from` is its first end's, in
  `connector d ::> x to y;` too.
- A unit in a guard, the name in `featuring f by T;`, and the bounds in
  `multiplicity m [n];` are looked up.
- What stands between `end` and the kind of an end is its cross feature:
  `end in var all y expr e;`, `end derived ref #M x;`, `end abstract flow
  f ...`. `all` after an end's prefixes, `first` after `succession all`,
  and `connect`, `bind`, `first` or `allocate` after the keyword of a
  connector are no longer said to be names.
- `end bind a = d ::> b;` binds as `bind a = d ::> b;` does; KerML's
  `connector : T ([1] a, b);` lists its ends after its declaration, where
  they were read as parameters; and `return end binding all y of a = b;`
  and `return end #M x;` declare what they return.
- `then in individual include u;`, `then abstract #M viewpoint v;`,
  `then viewpoint <v>;` and `accept b.c;` are read whole.
- The relationships a declaration writes are in the model in the order
  they are written, `featured by A intersects B featured by C` among them.

Written back from JSON:

- A flow with a body, `flow q from b to a.p { ... }`, runs the way it is
  written; its ends came out of the JSON the other way about.
- The heading of a named `if`, loop, `send`, `accept`, `assign` or
  `terminate` is kept whole -- `action w : W while c { }` lost its type --
  with the metadata in front, in an `else` as well.
- What a declaration is related to and cannot be named is said not to be
  written. It was left out in silence.
- Prefixes, short names, cross features and the order of a header are
  kept, and a document without derived properties is read.
- The steps of a chain that starts at a qualified name, `N::f.a`, are
  exported in the order they are taken; they came out the other way
  about, and its `featureTarget` was `N::f`.
- A relationship of which one side resolves to nothing is said not to be
  written. It came back as a relationship of the other side to itself.
- More of a declaration comes back as written: a typing before what a
  feature specializes after a keyword, `chains` in two clauses, a named
  end in a list of ends, the word after an end's cross feature, a feature
  of another kind that an end owns, prefix metadata named from what it
  annotates and before `flow of T`, `of [1] T`, `return` before a
  connector, a `then` with no step before it or after a value, and
  `then message m;`.

Generated Rust and plans:

- Inherited steps, parameters and formulas are generated; `assert not
  constraint` is negated; guards are translated with their units; a state
  machine starts where its entry goes; handed values are converted or
  declined.
- `rustgen` and `plan` say more of what they leave out; `accept Go via
  5` is among it.
- A plan says what a definition asserts, in `asserts`, and what the
  states of a machine do, in `state_actions`.
- What is generated compiles where a name has a line break in it, and
  where a definition is called `std`.

In an editor:

- Completion offers a name only where it would be found: not one a
  redefinition has taken the place of, and after `$::` only what is at
  the root.

Diagrams:

- A swimlane view runs down the page in the order of the flow, with what
  nobody performs in a column beside the lanes. What was in no lane was
  in one row above them all.
- An enumeration's value, or a variant, is not drawn with the type it has
  by being one. A drawing of a thousand lines and more takes about half
  as long.
- What two connections say of their ends is no longer written one over
  the other.
- `import --diagram` draws a document as `diagram` draws the file it
  came from, and both say what they leave out.
- `--internal` draws the lines between nested parts, and is some twenty
  times faster with thousands of them; a sequence view follows
  successions within participants.

In an editor, an archive and an assistant:

- Renaming and finding references reach every part of an alias's name;
  an unsaved file no longer changes what is said of others; formatting
  leaves the inside of a comment alone; excluded directories may have
  spaces in their names.
- A `.kpar` of JSON is said not to be read, and an assistant's `path`
  beside `text` names the file.

### What a second reading against the standard found

`sysmlv2-syntax`, `sysmlv2-model`, `sysmlv2-semantics`, `sysmlv2-cli`,
`sysmlv2-diagram`, `sysmlv2-rust`

- A redefinition is read among what the owner inherits, so it no longer
  reaches a sibling of its own; what a connector's end refers to is read
  from around the connector; and a file does not see another's private
  root members or imports.
- An import's filter that reads a property of the metadata, `[@S and
  S::m == 1]`, is evaluated.
- In JSON, a connector's end written as a path refers to a chain of
  features and is not one itself; `do accept` is a transition's effect
  and not its trigger; a loop's variable has no direction; and `assign
  p.x` assigns to `x` of `p`.
- A real number is read from JSON as the number that was written; `1e-24`
  came back as `1.0000000000000001e-24`.
- Read back from JSON, `(1, 2, 3)` keeps its order, `inv false` stays
  false, and `assign p.x` keeps its path.
- Generated Rust divides two integers into a real number, takes an
  `inout` parameter and gives it back, and declines parallel states,
  which it wrote as an enum of which only one holds. A `fn` of an action
  with an `inout` parameter changes its signature by this.
- A connection whose ends have names is drawn.
- `attribute a = D;`, where `D` is a definition, and `part x-y;` are
  errors. Neither was reported.

### Expressions, and the ids of library elements, are the standard's

`sysmlv2-model`, `sysmlv2-semantics`, `sysmlv2-interchange`, `sysmlv2-cli`

**The `@id` of some standard library elements changes.** An id there
follows from where the element stands, and some stood where the published
library does not have them. A document exported before refers to those
elements by ids this version no longer gives them.

- A body `{ ... }` is inside a reference to it, `xs->select { ... }` is an
  invocation, `x istype T`, `x as T` and `x meta T` hand over a feature
  typed by `T`, and a `for` runs over the value of a parameter.
- An end a definition declares is a member of its body, and only a
  connector's own ends are `EndFeatureMembership`s.
- Documentation in the body of an alias or an import is held by an
  `Annotation`, and is written back.
- A path is a chain in `unions`, `inverse of`, `~` and a typing too, and
  is written back there.
- The text kept beside an expression says it is `kerml` in a KerML file.

### The rest of what the second reading found

`sysmlv2-syntax`, `sysmlv2-model`, `sysmlv2-semantics`,
`sysmlv2-interchange`, `sysmlv2-cli`, `sysmlv2-diagram`, `sysmlv2-rust`

Some models that passed `sysml check` no longer do.

- Now errors: a reserved word as a name, a second multiplicity, `def` with
  no kind, `standard package`, `assign x = 1`, and a statement after a
  declaration that was not ended.
- Now reported by `check`: a second result expression beside an inherited
  one, a redefinition within the type that declares what it redefines,
  `accept after` a literal, a filter that calls a function of the model's
  own, a constructor that gives a feature two values, and a crossing of a
  chain that is not of two.
- Now read: `exhibit s parallel`, a `transition` with no source, `$::`
  names, a payload's short name, `#keyword;`, `then snapshot part b;`,
  and `message` or `flow a to b`.
- A feature redefined away is not found under its old name, an alias
  imports under both its names, `**` follows public imports, and a
  definition may specialize itself. `xs->N::f()` is read.
- The relationships the standard implies are written for invocations,
  chains, objectives, transitions, loop variables, literals and what
  varies over time. `check --format json` names the rules it evaluated in
  part or not at all, under `rules`.
- `import` refuses values of the wrong type; `export` and `api push` warn
  of names that resolve to nothing; a `.kpar` is validated and what it
  unpacks to is limited; `-o` onto an input is refused; with `--format
  json` a failure is JSON; and a write to standard output that fails
  exits 1. `sysml mcp` is stricter about its arguments.
- Diagrams draw a transition or connection to the state or part it names,
  however deep; show what requirements, calculations, sends, accepts and
  assignments contain; and no longer print labels over each other.
- `[1.5]`, `["a"]` and `[true]` are reported by `check`; `import N::**`
  reaches what a type below `N` inherits; a directory that cannot be read
  is an error rather than passed over; and `sysml mcp` names the rules it
  did not evaluate, as `check --format json` does.
- Generated Rust carries values from part bodies and redefinitions into
  `Default`, gives enums `value()`, declines a feature that would contain
  itself, and is fast on long chains.

### Reading and checking a model does less work for the same answers

`sysmlv2-model`, `sysmlv2-semantics`

From Rubiaceae65/sysml-v2-rs. Seven changes to what a read and a check
do per call; none changes what is built, resolved or reported.

- `ElementKind::is_a` and `ElementKind::feature` read tables, and no
  longer walk a metaclass's ancestors.
- `Model::maybe` reads the property off the element without asking the
  metaclass first.
- The builder looks for a keyword among a declaration's tokens where
  they are, and no longer gathers them for every question.
- `check_rules` reads the OCL of the constraints once per process, and
  works out which metaclasses a model builds once per check.
- `named_globally` takes its candidates from an index of the elements by
  name. The ends of a connector, which are named after they are made,
  are entered in it too.

### `sysml mcp` takes several project roots

`sysmlv2-cli`

From MichaelD-42/sysml-v2-rs. `--project` may be given more than once,
and `SYSML_PROJECT_PATH` may hold a list of paths, as `PATH` does: the
roots are one project, and a file reached twice is read once. `project`
in an answer is a list where there are several roots, and the one root
as before where there is one.

### What forks of this repository had found

`sysmlv2-syntax`, `sysmlv2-model`, `sysmlv2-semantics`, `sysmlv2-cli`

Found and fixed in MichaelD-42/sysml-v2-rs and Rubiaceae65/sysml-v2-rs,
and brought in from there.

- A variant takes a short name after its kind: `variant part <'PC-2'>
  radar;` was refused. So does a result, `return part <r> x;`.
  (MichaelD-42)
- A reserved word naming a usage is reported: `inout item frame : L;`
  and `ref action join : A;` came out as something else, without a word.
  (both)
- A modifier written after a user-defined keyword is reported: it is
  `variation #E part`, not `#E variation part`. (MichaelD-42)
- `satisfy r by x;` where `x` reaches nothing satisfies nothing. `trace`
  and `relations` credited the package around it. (MichaelD-42)
- A usage typed by something of the wrong kind -- a part by an attribute
  definition, a port by a part definition -- is reported, by the property
  whose type the standard narrows. (Rubiaceae65)
- A transition's trigger, guard and effect redefine the library's
  `accepter`, `guard` and `effect`, which are no longer inherited beside
  them. (Rubiaceae65)
- `validateSubsettingFeaturingTypes` runs, as the pilot implementation's
  `checkSubsetting` runs it: `part e :> A::b::c;` reaches nothing that
  features `c`, and `part e :> b.c;` does. (MichaelD-42)
- `then` written after a flow starts at the step before the flow, not
  where the flow went. `assert`, `render` and `event` usages answer to no
  name they were not given. A transition's payload subsetting is marked
  implied, and the metamodel keeps every property a property redefines.
  (MichaelD-42)

### Text that parsed and meant something else

`sysmlv2-syntax`, `sysmlv2-model`, `sysmlv2-semantics`

Each of these parsed with no error and resolved every name it still
looked up, and the model was short of what the text said.

- The last item of a list was dropped where another clause followed it
  with a symbol: `part t : A, B :> h, k;` was typed by `A` alone, and
  `:> h, k :>> m, n` subset `h` alone. The standard library's
  `Actions::TransitionAction::acceptedMessage : MessageTransfer,
  MessageAction :>> trigger` is written this way. Inside a parameter
  list the comma still begins the next parameter.
- `=>` is read as `crosses`, which it is another spelling of: `feature
  t => a.b;` declared an unnamed feature that crossed nothing.
- `**` and `^` associate to the right: `2 ** 3 ** 2` is `2 ** (3 ** 2)`.
- A prefix before a statement keyword no longer swallows the statement.
  `abstract connect a to b;`, `abstract bind a = b;`, `abstract allocate
  a to b;` and `abstract first a then b;` build the connector, where
  they built a reference usage with no ends and never looked `a` or `b`
  up. `ref perform z;`, `abstract exhibit s;`, `abstract assert not c;`,
  `abstract include u;` and `individual event o;` keep what they refer
  to and their `not`. `individual if c { }`, `abstract while c { }`,
  `abstract merge m;`, `individual decide d;` and `snapshot fork f;`
  are the nodes they say.
- The prefixes written after `then` are the declaration's: `then ref
  part q;` declares a referential `q` rather than a referential
  succession, and `then individual d : D;` declares `d` at all.

### Usages in a definition diagram

`sysmlv2-diagram`, `sysmlv2-cli`

- A part, action, state or requirement usage a package holds is a box of
  the definition diagram, rounded as a usage is: a model written as
  usages (`part charger { ... } part ukCharger :> charger;`) drew as
  whatever definitions it happened to name and nothing of itself.
- A usage nested in one of those is a box too where it declares
  something of its own, joined to its owner by the diamond; one that
  only says what it is stays a line in its owner's compartment.
- `Relation::Definition` (breaking for an exhaustive `match`): a usage
  drawn beside the definition it is typed by is joined to it by the
  hollow triangle with the two dots of the colon. Subsettings and
  redefinitions between drawn usages are lines as well.
- `sysml diagram` counts those lines as `typing(s)` in what it reports,
  and `sysml mcp` refuses an empty view with "there are no definitions
  or usages to box here".

### Snapshots and timeslices as boxes

`sysmlv2-diagram`

- A `snapshot` or `timeslice` nested in a drawn usage is a box of its
  own where it declares something, headed `«snapshot»` or `«timeslice»`
  and joined to what it is a portion of; one that declares nothing stays
  a line in the `snapshots` or `timeslices` compartment.
- A succession between two usages that both have a box -- `then
  timeslice dayShift { ... }` after a snapshot -- is the dashed arrow
  between them.
- The mark at the whole's end of a portion line is the standard's disc
  with a wedge cut where the line enters, not a plain disc.
- An individual that is more than an occurrence is listed with its kind:
  `individual :>> battery : BatteryA` under `parts`. `individuals` holds
  the individual occurrences.

### Transition labels as the notation writes them

`sysmlv2-diagram`

- A transition is labelled with what it waits for and no keyword before
  it: `ButtonPressed`, not `accept ButtonPressed`. `transition-label =
  trigger-expression '/' ActionUsage` is made of the
  `AcceptParameterPart`, and `accept` belongs to the membership that
  holds it. `after 5 [s]` and `when n == 3` keep their word, which is
  part of the parameter.
- The transition's own name is no longer written on the line: the
  production has no place for it. A transition that waits for nothing
  and does nothing is a bare arrow.
- What a transition does is written after a slash whether or not
  anything stands before it, and as it was declared rather than by its
  kind: `/ send new Start() via ctl.p`, `/ powerUp : PowerUp`. The
  standard's state figures write the effect out. An effect the model
  keeps nothing of but its kind still says only that.

### Keywords and titles the standard's tables write

`sysmlv2-diagram`

- An abstract definition or usage says so in its keyword, `«abstract
  part def»`, as well as in the italic of its name. A variation says
  `variation`, which already means it; an `enum def` is one, and its name
  is no longer set in italic.
- The literals of an enumeration are listed under `enums`, not
  `variants`.

### Compartment lines as the notation writes them

`sysmlv2-diagram`

- A line in a compartment named for its kind no longer repeats the kind:
  `mass : Real` under `attributes`, not `attribute mass : Real`. The
  standard's `attributes-compartment-element = el-prefix? UsagePrefix
  usage-cp` has no keyword in it, and neither has any of the others.
  `features`, which holds every kind, still says which.
- A feature with no name of its own that redefines another is written
  `:>> mass`, as it was declared, instead of as if it were called that.
- `individual`, `abstract` and `variation` are written before a line
  declared with them.
- A `:>>` line names a type only where it declares one: `:>>
  serialNumber = "FL-2207"`, not the `: String` it inherits.
- `Feature` has two more public fields, `prefix` and `redefines`
  (breaking for a `Feature { .. }` written out in full).

### Text the grammar writes that was refused or read as something else

`sysmlv2-syntax`, `sysmlv2-model`, `sysmlv2-semantics`

- Any end of an n-ary connector may be counted or named, not only the
  first: `connect (a, x ::> b, c);` and `allocate (a, [1] b, c);` were
  errors.
- A succession counts the end it runs from: `then [1] occurrence c;` and
  `[1] then b;` parse. The count is not yet on the end.
- An `if` or a loop named before what it asks is handed a declared body
  like one that is not: `action i if c action t { } else action e { }`,
  `action w while c action b { } until d;`. `action i if c { }` is an
  `IfActionUsage`, where it was a plain action.
- `assert satisfy requirement r : R by p;` and its `not` declare the
  requirement.
- `for <k> kk in xs { }` declares both names of the loop variable.
- `@m : M;` and `@<s> m : M;` declare the usage `metadata m : M;`
  declares; `m` was read as the definition and resolved to nothing.
- What an `accept` writes of its payload is the payload's: `accept S
  [1];` and `accept [1] S;` type it and count it, and the `[1]` and the
  `= v` of `accept s : S [1] = v;` are no longer the action's. `flow f of
  [1] T from a to b;` has a payload.
- `return ref q;`, `variant individual i;` and `variant bind a = b;`
  keep the name and the kind they declare. `assume #M c;`, `frame #M
  c;` and `verify #M r;` declare `c` and `r`, as the user-defined
  keyword makes them do; `require #goal vehicleMassRequirement;` in the
  published examples is such a declaration, so one name fewer is looked
  up there.
- `ref b = P;` in a metadata body redefines `b`.
- `then private part u;` declares a private `u`.
- `feature f : A : B;` is typed by both, in either notation: a second
  typing was an error.
- `xs->P::F(1)`, `= istype B`, `= hastype B`, `= as B` and `standard
  library #M package L;` parse.
- A comment says what KerML 8.2.3.3.2 leaves of its text: a body closed
  on a line of its own ends in a line terminator, `/* said */` keeps its
  closing space, and each line loses its white space, one `*` and one
  space. The bodies now match the standard library's own interchange
  files.
- `entry action e;`, `do action d;`, `exit action x;` and the `do action
  d` of a transition are `PerformActionUsage`s, and what an accept, a
  send, an assignment, a loop, an `if` or a transition is handed is owned
  through a `ParameterMembership`, as the library's interchange files
  have them.
- A KerML feature is composite where it says `composite`, whatever owns
  it, and `:=` does not make it variable.

### Text the grammar has no production for is said to be wrong

`sysmlv2-syntax`

Each of these parsed in silence. The tree is still built and still
holds every byte; `Parse::ok()` is now false.

- An `import` with no visibility, `import *;`, `import A::*::*;`.
- A definition typed, valued, counted or redefining (`part def A = 1;`,
  `part def A : B;`), or with a usage's prefix (`in part def A;`,
  `individual attribute def K;`, `abstract enum def E;`); a classifier
  with a feature's clause (`datatype D : E;`, `class C chains a.b;`); a
  package with anything between its name and its body; `use` without
  `case`.
- `filter` outside a package or a view; `parallel` on what is no state.
- A statement that stops short: `perform;`, `connect a;`, `bind a;`,
  `dependency a;`, `first a then;`, `then;`, `flow a to;`, `accept;`.
- What follows the last thing a statement names: `feature x = a ? b
  else c;`, `F(a = 1, 2)`, `private import A, Q;`, `alias X for A::B,
  A::C;`, `feature f all;`. Each lost its tail without a word.
- A bare `$`; an integer or a real too large to hold; a multiplicity
  bound that is no literal and no name, and one written after `ordered`.
- In KerML, a member that begins with `first`, `then`, `else` or `for`,
  and the `if` statement; in both notations a reserved word where a
  feature's name belongs (`feature by;`).

### What a statement owns, and what the standard implies of it

`sysmlv2-model`, `sysmlv2-semantics`

Each of these parsed, resolved and passed every constraint, and the
model held something other than the text or than the standard says of it.

- `satisfy r by p;` and `verify r;` own the reference subsetting the
  grammar gives them, and `by p` is the value the satisfaction's subject
  is bound to. `satisfy anAttribute;` is reported:
  `validateSatisfyRequirementUsageReference` had no reference to ask
  about. A satisfaction no longer answers to the name of the
  requirement it satisfies, which no `namingFeature()` gives it: an
  `import P::**` brought it in beside the requirement, and `verify
  spec.r { :>> m = x; }` redefined the wrong `m`.
- The ends of a connector stand in the order they are written.
  `connect a to x ::> b;` ran from `b` to `a`, and so did the interface
  and the allocation written that way; `bind a = y ::> b;` reported `y`
  as naming nothing; `first a then q ::> b;` left `q` an end of the
  body around it. `Model::reorder_owned` is how the order is said.
- The ends of an interface are ports (`InterfaceEnd : PortUsage`),
  whether or not they say `port`.
- A transition's effect keeps what it names: `do action1` refers to
  `action1`, and `do nope` is reported; `do assign t := 0` is an
  assignment, where the value was the transition's own.
- `const end [1] feature a;` makes `a` constant, not the `[1]`.
- A type that names itself after `unions`, `intersects` or
  `differences`, and a feature that chains itself, are told so by the
  constraint that is about it rather than told the name is unknown.
- A feature that redefines an end is an end only where it says `end`.
  It was made one, so `validateRedefinitionEndConformance` could not
  fire; no file of the published corpus needed that.
- Constraints that held of everything now say when they do not: two
  `entry` actions in one state, a transition inside a parallel state, a
  trigger on a transition that leaves an action, a flow definition with
  three ends, a value given to a feature whose inherited value is not a
  default, a class that specializes a data type, a variable feature of
  something that is no occurrence, and a named feature in the body of
  an annotation. Four of them were the specification's OCL saying
  something other than its words, and are read as the words say.
- `materialize_implied` writes what each `check...Specialization`
  asks for. A usage subsets the library feature of its kind
  (`Parts::parts`, `Actions::actions`, `Base::dataValues`) instead of
  being typed by the classifier; one written inside another subsets
  that type's feature for it (`Items::Item::subparts`,
  `Actions::Action::subactions`, `Parts::Part::ownedPorts`); `entry`,
  `do` and `exit` redefine the state's; connections, interfaces,
  allocations, flows, successions and bindings specialize at all;
  parameters, subjects and objectives redefine the ones they stand in
  the place of; a variant is one of its variation. Against the
  reference implementation's library, the implied relationships it has
  and this lacked went from 2457 to 98, and the ones this had and it
  lacked from 4267 to 86. What a name is looked up through is
  unchanged.

### The drawing against the graphical notation

`sysmlv2-diagram`, `sysmlv2-cli`

Each of these drew, and drew something the standard's graphical BNF and
its clause 7 tables do not.

- `satisfy r by p;` and `part p { satisfy r; }` are the `«satisfy»` line
  in the definition diagram too, and `verify r` the `«verify»` line from
  its verification case; where the other end has no box the requirement
  keeps a `satisfies` compartment and the case a `verifies` one.
- `perform a;`, `exhibit s;`, `assert c;`, `assume c;`, `require r;`,
  `frame c;`, `include u;` and `event o;` end on the usage they name
  where it is drawn, rather than on the definition that types it or on
  nothing. `Relation::Frame`, `Relation::Include` and `Relation::Verify`
  (breaking for an exhaustive `match`).
- `assert not c` is listed as `not c` and draws no `«assert»` line.
- In a flow of actions a guarded succession and a branch out of a
  `decide` are dashed, as `aflow-succession` is, and the branch taken
  otherwise says `else`. A succession flow is dashed. Between states a
  succession is the plain line every state figure of the standard draws:
  `Relation::StateSuccession` (breaking for an exhaustive `match`),
  counted with the transitions in what `sysml diagram` reports.
- `terminate` is the crossed circle; an `entry` with several ways out is
  one start node; a swimlane is dashed and headed `«performer»`; a proxy
  is a filled disc.
- A state's actions are listed as `entry assign t := 1`, `do send S()
  via p`, `exit monitor`: the word that says which, and what was
  declared, named or not. Drawn as a node each is `«entry action»`,
  whatever kind of action was written.
- A subject, an actor and a stakeholder are written without `in`, and an
  action usage calls its directed features `parameters` as a definition
  does.
- A usage declared `ref` inside a type says so -- `ref rp : Eng` in a
  compartment, `«ref part»` over a box -- and its box is dashed
  (`Node::dashed`). One declared `ref` in a package is not told from one
  that is not.
- A compartment line keeps `derived` and `constant`, the short name
  (`<e2> eng2 : Eng`), and what it `subsets`, `redefines` or
  `references` by name (`Feature::short_name`, `Feature::specializes`).
  It writes no type its declaration did not: `attribute a9 :>> d1;` is
  `a9 redefines d1`, and the box of `part spare :> wheels;` is `spare`.
- What a usage box holds because its definition declares it is marked
  `^` (`Feature::inherited`), lines and nested boxes alike.
- A name that is not a basic name is written in its quotes, a short name
  before it (`<QD2> 'Q D2'`), and an alias after it (`Car «alias»
  P::Auto`).
- `part b2 references b1;` is the `reference-subsetting` line
  (`Relation::ReferenceSubsetting`, breaking for an exhaustive `match`),
  and is part of the box's name where `b1` has no box.
- A usage of any kind that a package holds is a node -- attributes,
  items, ports, occurrences, enumerations and constraints as well as
  parts -- and a connection, binding, interface, flow or allocation
  between two usage nodes is drawn in the definition diagram. A
  connection that declares a name or a type says so on its line:
  `«connection» pipe1 : Pipe`.
- A metadata annotation is its note and no longer a hollow diamond to
  the metadata definition as well. The note lists `level = 3`, not `ref
  :>> level = 3`, and `#Sem part def Tagged;` is a `«#Sem part def»`
  where `Sem` is semantic metadata.
- A named comment is `«comment»` and its name inside the note, with its
  `locale`; nothing is written on the line to what it is about. `rep R1
  language "Python" /* ... */` is a `«rep»` note rather than a line of
  the `doc` compartment, a package's `doc` is a `«doc»` note inside it,
  and an internal view draws the notes written in it.
- A compartment's title is set in the middle of it.
- A feature of a definition is a node where there is something to join
  it to: `part def Vehicle { part eng : Engine; }` beside `Engine` draws
  `«part» eng`, the diamond from `Vehicle` ending on it and the line that
  says what defines it running on to `Engine`. No diamond and no portion
  marker ends on a definition any more. A feature typed by nothing drawn,
  and declaring nothing, stays the line it was; so does a subject, an
  actor, a variant and a bare parameter, which are joined to nothing
  now, and everything the standard library declares. A node keeps what
  its line said -- `«derived attribute»`, `«in item»`, `c = 1.0`.
- `private import Lib::*;` and `expose Lib::Deep::**;` are the dashed
  arrows `«private import»*` and `«expose»**`, to the box of what they
  name or to the frame of its package (`Relation::Import`,
  `Relation::Expose`, `Edge::frames` -- breaking for an exhaustive
  `match` and for an `Edge` written out). What an import reaches is the
  resolver's to say: `definition_diagram_with_imports`. `sysml diagram`
  and the MCP tool say it; the language server does not yet.
- A connection's ends say what they declare where the line ends: `src
  [1]`, `dst [0..*]` (`Edge::roles`). `Edge::ends` is the feature the
  line lands on and nothing after it.
- A comment about a line of a box -- `comment about B::mass` -- is
  joined to that line and no longer left out.
- `entry assign t := 1;` and `do send S() via p;` are nodes of a state's
  internal view, `«entry action»` and `«do action»` over what was
  written; a bare `entry;` is still the dot.
- An objective with no name lists what its body says: `doc Check it.`,
  `verify r`.
- A swimlane is headed `«performer»` over its performer, with `perform
  actions` under the rule, as Table 16 draws it.
- What an internal view holds because a supertype or a definition
  declares it is marked `^` at the top level too: `^pump`.
- `ref part r1 : Car;` in a package is drawn as the reference it was
  declared, and `part myCar : Car;` beside it is not: the drawing asks
  `Model::written_ref`. A model read from a document, which has no such
  record, is worked out as before.

### A document another tool can read

`sysmlv2-interchange`, `sysmlv2-cli`

What `sysml export` wrote had the right property names and the wrong
identities, scope and derived values, and nothing else could read it.

- An element of a standard library package has the UUID KerML 9.1 makes
  normative: `ScalarValues` is `40bb440c-5036-58e1-8675-5afccb8b8f1d`,
  as it is in the library's official serialization. All 405 277 ids of
  that serialization are derived again from where each element stands,
  in every one of its 94 files. Breaking: a document written before
  names the library by ids nothing answers to any more.
- A file is a root namespace, and a document is one root namespace and
  its ownership tree (10.2): it no longer owns the library's packages
  without carrying them. Several files are several root namespaces, one
  after another; `-o dir/` and `-o project.kpar` write a model
  interchange file for each.
- `sysml import` reads what `sysml export` writes by default. A
  reference to a library element is read against the library, whichever
  tool wrote it; `-o FILE` writes the model back as the notation.
- A derived property is derived, by the constraint the metamodel gives
  for it: a usage's `definition` and `partDefinition`, what a definition
  owns by metaclass, `featureTarget`, `mayTimeVary`, a connector's ends
  and what they relate, a requirement's subject, actors and constraints,
  a state's actions, a transition's source and target, an expression's
  `result`, `function` and `argument`, the bounds of a multiplicity.
  Each was written empty. `defaultFeaturingType` is left out only where
  it cannot be answered, rather than written as nothing (Table 13 note
  4); see below.
- `isLibraryElement` is whether the element is in a library package --
  one anybody wrote, and the memberships in it too -- and not whether
  its file was passed as `--library`.
- `ownedRelationship` runs as the text did: what a declaration says of
  itself, then its body, then what is implied.
- `qualifiedName` is null for the second of two namesakes and does not
  quote a keyword; an unnamed feature is named by what it redefines and
  not by what it refers to.
- `sysml check`, `export` and the rest load the models of a `.kpar`
  (KerML 10.3), and check them against its `.meta.json`; see below.

### Written back as what it was

`sysmlv2-cli`

- `objective { verify r; }`, `flow a.y to b.x1;`, `var connector` and
  `feature bf chains b.f;` come back as themselves; each came back as
  something else, with nothing said.
- A specialization stated in a package is written as the statement it
  is, and never as `package P :> A`.
- A document of stored properties alone keeps its multiplicities and
  values.
- What a heading cannot say is marked where it would have stood,
  `//* not written: multiplicity */`, as well as listed.
- A heading is written in the order the model holds it, and metadata
  owned ahead of it as `#M` in front.
- `entry action x { }` is written back as that, and a comment so that it
  reads back the same: `/* said */` where the body ends in a space,
  `/* said*/` where it does not,
  and `*/` on a line of its own only where the body ends in a line
  terminator.
- `perform a;`, `verify r;` and `frame R1;` are written with the short
  name where it reaches what they name. A `verify` or a `satisfy` that
  only borrows a short name does not stand between an MCP lookup and
  the element that declares it.
- `individual part def BatteryA :> Battery;` is written back as that,
  and not with a `// not written: Multiplicity` in a body it never had:
  the multiplicity an individual definition has is what its keyword
  writes.

### The model the grammar writes

`sysmlv2-syntax`, `sysmlv2-model`, `sysmlv2-semantics`,
`sysmlv2-interchange`, `sysmlv2-diagram`, `sysmlv2-cli`, `sysmlv2-rust`

Each of these parsed, resolved every name and passed every constraint,
and the model was close to the text and not it. All of it is breaking
for a reader that walks the tree or an exported document.

- `-2` is the operator over `2`: "DECIMAL_VALUE does not include a sign,
  because negating a literal is an operator", and
  `UnaryOperatorExpression : OperatorExpression` is what is built. No
  literal holds a negative `value` (breaking for a reader of `value`).
  `sysml_model::literal_of` is how a reader has the number, and
  `declared_value` still answers `-2`.
- `x.u.v` refers to `x` and chains through `u` to `v`:
  `FeatureChainExpression = ownedRelationship +=
  NonFeatureChainPrimaryArgumentMember '.' ownedRelationship +=
  FeatureChainMember`. It was one `FeatureReferenceExpression` to `v`,
  which said nothing of `x` (breaking: its `referent` is gone). One name
  after the dot is a `Membership`; several are a `Feature` the
  expression owns, with a `FeatureChaining` apiece. `(x).u.v` is one
  chain expression and not one for every dot.
  `sysml_model::referent_of` answers what either names, and
  `sysml_syntax::chain_base` reads the nesting back.
- `type T :> A;` is a `Specialization` with `specific` and `general`
  (`SpecializationPart : Type = SPECIALIZES ownedRelationship +=
  OwnedSpecialization`), not a `Subclassification`: a KerML type is no
  classifier (breaking for a reader of `superclassifier`). What is
  implied of such a type is one as well. `classifier C :> K;` is as it
  was.
- The expression ending a body is the result itself:
  `ResultExpressionMember : ResultExpressionMembership = MemberPrefix
  ownedRelatedElement += OwnedExpression`. `calc def C { in q; q + 1 }`
  owned an `Expression` that owned the sum as its own result (breaking).
- What an `if` or a loop asks, and what a transition is guarded by, is
  the expression written: `if n > 1 { }` is handed an
  `OperatorExpression`, `while n { } until true;` a
  `FeatureReferenceExpression` and a `LiteralBoolean`, and the guard of
  `transition first a if n > 0 then b;` is owned by the transition with
  nothing in between (breaking: an `Expression` holding the text stood
  around each). `sysml_model::expression_text` gives the text of any of
  them, a literal's too (breaking: it answered nothing for a literal);
  `kept_text` is the text kept beside a tree and nothing else.
- `then [1] occurrence c;` and `[0..1] then b;` count the end the
  succession runs from: `SourceEnd : ReferenceUsage = (
  ownedRelationship += OwnedMultiplicity )?`. The range is that end's
  `multiplicity`. What stands before a named end, `first [1] a then
  [0..1] b`, is still the cross multiplicity.
- An end is one thing without having written `[1..1]`: an end SysML
  writes owns a `Multiplicity` with no bounds that subsets
  `Base::exactlyOne` by implication, and an end KerML writes owns none
  (breaking: a `MultiplicityRange` of two literal ones stood there, and
  `sysml export -o` wrote `end ref u [1..1] ::> a;`). An end the
  notation leaves out -- the source of `then b;`, both of `then action
  b;` -- refers to what it relates by an implied `ReferenceSubsetting`.
- A transition names what it leaves through a `Membership` of its own,
  first of what it owns, or through a chain it owns for `first s1.s3`;
  its succession is a member and no feature of it
  (`TransitionSuccessionMember : OwningMembership`), and the end that
  succession runs from is the `EmptyEndMember`, referring only by
  implication. `accept S then s1;` names no source.
- `message m of T from a to b;` is handed two events and has no ends:
  `MessageEventMember : ParameterMembership = ownedRelatedElement +=
  MessageEvent`, `MessageEvent : EventOccurrenceUsage =
  ownedRelationship += OwnedReferenceSubsetting` (breaking: it was built
  with the `FlowEnd`s of a flow, which said something flows out of `a`).
  `from a.p` is a chain the event's reference subsetting owns.
  `sysml_model::message_event` knows one, and `relates_through` is an
  end or one of these; `end_reaches` reads both.
- `:=` says the value is initial and nothing of the feature
  (`FeatureValue = ... | isInitial ?= ':=' ...`). Whether a usage may
  vary is `deriveUsageMayTimeVary`, so `attribute top := 1;` in a
  package and `attribute inData := 1;` in an `attribute def` are
  reported by `validateFeatureValueIsInitial`, which could not fire
  (breaking: `isVariable` is no longer set by `:=`). An end that may
  vary is constant without saying so, as the note under `ValuePart`
  has it, and is exported with `isConstant` true.
- `satisfy requirement r : R by p;` satisfies the requirement it
  declares, which is itself:
  `deriveAssertConstraintUsageAssertedConstraint`, "if
  referencedFeatureTarget() = null then self" (breaking:
  `satisfiedRequirement` was `R`, a definition). `satisfy requirement by
  v;` satisfies itself too, where it satisfied nothing. `sysml mcp` and
  the generated claims still trace it to `R`.
- `Model::written_ref` says whether a declaration wrote `ref`: `ref part
  r : Car;` in a package and `part c : Car;` beside it are both
  referential, and only one said so. It is kept beside the model and is
  no property of it, so no document carries it.

### What a model is held to, and was not

`sysmlv2-semantics`

- A transition's guard is a truth value: `transition first a if 1 then b;`
  and `if x` where `x` is an `Integer` are reported.
  `validateTransitionFeatureMembershipGuardExpression` binds the guard to
  `oclIsKindOf(Expression)`, which is a truth value itself, and then asks
  its result for a multiplicity no expression owns; it is read as its
  words say. `if x == 1`, `if ok` and `if not ok and x > 2` pass, and a
  guard that cannot be told without evaluating it is left unanswered.
  A guard written with a dot is what the dot arrives at: `if q.n` is
  reported where `n` is an `Integer`, and `if q.ok` passes.
- A filter's condition is one too: `filter 1;` is reported, and `filter
  @Safety | @Security;`, which the constraint was left unrun for, is two
  truth values under `|` and passes.
- An end that says how many it is says one: `end feature e : C [2];` is
  reported by `validateFeatureEndMultiplicity`. The count before the
  keyword, `end [0..*] feature e : C;`, is the cross feature's and no
  business of the rule. It is asked only of an end that declares a
  multiplicity: as written it is false of 26 ends of the published
  examples' three-ended connections, which inherit a count that is not
  one, and the reference implementation says so as a warning.
- The end of `connect a to b` subsets and specializes what it refers to.
  A reference subsetting was not counted among a feature's subsettings,
  so an end had the types of the association's end and not of `a`.

### What the standard implies, beyond specializations

`sysmlv2-semantics`

- `materialize_implied` writes what features each feature
  (`checkFeatureFeatureMembershipTypeFeaturing` and its kin): the type
  that owns it, or for one that varies a feature of that type redefining
  `Occurrences::Occurrence::snapshots`; a multiplicity, its bounds, a
  value and a variant are featured where their feature is.
- A feature is bound to what its value comes to, a reference to what it
  refers to, and a function's result to its result expression's: the
  `BindingConnector` each `check...BindingConnector` asks for, one of
  `Links::selfLinks`. An initial value binds at `that.startShot`.
- `a + b` is typed by `DataFunctions::'+'`; an individual definition has
  the multiplicity `Base::zeroOrOne`; `assign x := 1` redefines
  `startingAt`, `accessedFeature` and `x`; a succession out of a `decide`
  or into a `merge` subsets that node's `outgoingHBLink` or
  `incomingHBLink`; an end that writes a count before itself crosses to
  it. A `calc` that is invoked is one of `Calculations::calculations` and
  no longer typed by `Calculations::Calculation` beside that.
- Against the reference implementation's library, the implied elements
  that agree in place, kind and target went from 27 156 to 114 318 of its
  178 162. Breaking for size: a document carries several times the
  implied elements it did.

### Text the grammar has no production for is said to be wrong (more)

`sysmlv2-syntax`

- Prefixes out of the one order the grammar gives them, or two that share
  a place: `ref abstract part p;`, `abstract variation part p;`, and in
  KerML `composite portion feature f;`, `var const feature f;`.
- `individual`, `snapshot` and `timeslice` on what is no occurrence: an
  `attribute`, an `enum`, a `bind`, a `first`, a `metadata`.
- After `entry`, `do` or `exit`, anything but the action performed, an
  `accept`, a `send`, an `assign` or `;`: `entry state s;`. A transition
  that names no state to leave: `transition then a;`.
- An `else` with nothing before it to be the other way out of, and an
  `until` that follows no loop's body.
- In KerML, a member that begins with its value; `multiplicity m;` and
  the like; `class C :> D [1];`.
- `new A` with no argument list, `xs->size` handed nothing, `f(1,)`.
- A feature chain where only a qualified name stands: `subclassifier a.b
  :> B;`, `typing a.b : T;`, `dependency a.b to c;`, `alias X for a.b;`.
- A backslash before what is no escape: `"a\qb"`.

### A document that says what the standard derives, under the ids it came with

`sysmlv2-interchange`, `sysmlv2-cli`

Each of these was written, and was not what the metamodel's constraints
make it.

- `supertypes()` of a conjugated type is its original type alone, and
  `directionOf(f)` turns a direction round on the way through a
  conjugation. `~PD` had no `feature` and no `inheritedFeature`, and
  `port q : ~PD` no `input`, `output` or `directedFeature`: what `PD`
  takes in, `~PD` and a port typed by it now give out. A KerML
  `conjugates` is the same, and twice over a direction is what it was.
- `verifiedRequirement` of a verification case holds the requirement a
  `verify requirement own : R;` declares in place as well as the ones a
  `verify r;` names, each once.
- `satisfiedRequirement` and `assertedConstraint` of `satisfy
  requirement s : R by v;` are `s`, and not `R`: "if
  referencedFeatureTarget() = null then self".
- `referencedConstraint`, `includedUseCase` and their kin are null where
  what the usage refers to did not resolve or is not of the kind the
  property holds. Each fell back to the usage itself (breaking for a
  reader that took that for an answer).
- `defaultFeaturingType` is derived as
  `deriveConnectorDefaultFeaturingType` has it: the nearest type that
  features every feature the connector relates, and null where there is
  none. It is still left out where the answer turns on the second way
  `isCompatibleWith` has of being compatible, which is not worked out
  (Table 13 note 4). Breaking for a reader that relied on it being
  absent; `UNDERIVED` still names it.
- An element read from a document keeps the `elementId` the document
  gave it, which "must not change during the lifetime of the Element"
  (KerML 8.3.2.1.2), and is written back under it; every `@id` was made
  again from where the element stands. `from_json_identified` hands back
  the ids of the memberships too, in `Extras::membership_ids` (breaking
  for an `Extras { .. }` written out in full, and for whoever counted on
  the ids made again). A model read by `from_json` stores `elementId`.
  The notation has nowhere to say an id, so `sysml import -o` followed
  by `sysml export` still names everything afresh.

### A project archive that is checked, and says its version

`sysmlv2-cli`

- A `.kpar` is written with a `checksum` of every model interchange
  file in its `.meta.json` (Table 13): `{ "value": ..., "algorithm":
  "SHA256" }`, one object for a path as the archives the standard
  publishes have it.
- On reading, every SHA-256 stated is worked out again. A file that is
  not the file its checksum was taken of is refused, and so are a
  checksum of a file the archive does not hold and a `checksum` that
  lacks a `value` or an `algorithm` (breaking: such an archive loaded
  before). A checksum by another of the algorithms Table 13 note 6
  allows is left as it is found, and so is a file no checksum is stated
  of. All 94 models of the published library archives pass.
- An archive past four gigabytes or 65 535 files (ZIP64) is read, where
  it was refused. None is written.
- `sysml export --project-version 2.1.0 -o p.kpar` states that `version`
  in `.project.json`; it is `0.0.0` until told another.
- `kpar::sha256` and `kpar::zip` are public.

## 2026-11-25

Published: `sysmlv2-syntax` **0.1.4**, `sysmlv2-model` **0.1.3**,
`sysmlv2-semantics` **0.1.3**, `sysmlv2-interchange` **0.2.1**,
`sysmlv2-lsp` **0.2.1**, `sysmlv2-diagram` **0.2.2**,
`sysmlv2-rust` **0.1.2**, `sysmlv2-cli` **0.2.0** (breaking: the keys
of `--format json` and `sysml mcp`, below).

### Lines that can be told apart

`sysmlv2-diagram`

- A line leaves its box straight for twice the length of the marker it
  carries before it turns, and no other line crosses that stretch: a
  line run just under a row of diamonds read as ending in whichever
  diamond it passed.
- Each end of a line has a port of its own on the border the layering
  points it out of, ordered along that border so that what leaves a box
  goes the way its lines are going.
- The level stretches between two rows are a marker's breadth and more
  apart. A drawing with many lines between its rows is taller for it.

### A name declared twice is said where it is repeated

`sysmlv2-semantics`, `sysmlv2-cli`, `sysmlv2-lsp`

- Two declarations of one name in one namespace are reported at the
  second, saying which name it is and where the first is -- in
  `sysml check`'s text and JSON (`detail`, `first`), in `check` over
  MCP, and in the editor, with the first declaration as related
  information. They were one violation of the namespace around them,
  in the specification's general words, and six `part def Vehicle`
  read as one unnamed complaint about the package.
- The editor and the playground show it as an error, as `sysml check`
  counts it. The other constraints stay warnings there: they are asked
  of what this toolchain builds of the abstract syntax, and a repeated
  name is in the text itself.

### One spelling for every key, a name for every element, and the whole model written back

`sysmlv2-cli`, `sysmlv2-semantics`, `sysmlv2-lsp`, `sysmlv2-model`

- **Breaking:** every key `sysml --format json` and `sysml mcp` name
  themselves is `snake_case`, as the arguments already were:
  `parseErrors`, `libraryUnresolved`, `declaredAs`, `didYouMean`,
  `endOffset`, `endLine`, `endColumn`, `shortName` and `newText` are now
  `parse_errors`, `library_unresolved`, `declared_as`, `did_you_mean`,
  `end_offset`, `end_line`, `end_column`, `short_name` and `new_text`.
  The check that `sysml mcp` answered and the one the command line
  printed had spelt the same hint two ways. What the protocols define
  (MCP's `inputSchema`, LSP's `newText`) and the standard JSON's
  metamodel names (`declaredName`, `@id`) are left as they are.
- `import_json` writes back the whole of a model rather than its
  declarations: connections, bindings, flows, messages, interfaces and
  allocations by the ends they connect; successions, with `then b;` and
  `then action b;` where one follows the step before it; decisions'
  `if g then b;` and `else c;`; transitions with their triggers, guards
  and effects; `accept`, `send`, `assign`, `if`, `while`, `loop`, `for`
  and `terminate`; `perform`, `exhibit`, `include`, `satisfy`, `assert`,
  `render` and events; metadata, dependencies, filtered imports,
  exposures, named comments and what they are `about`; KerML's
  connectors, `unions`, `intersects`, `differences`, `disjoint from`,
  `featured by` and `inverse of`; and every expression -- as the text
  the document kept of it, which `sysml export` keeps of each, and
  otherwise from its structure. Exported again, what it writes of each
  official example whose names all resolve is the document it was read
  from in 31 of 32 training directories, 37 of 38 example and validation
  directories, and 8 of 13 KerML ones.
- Each name it writes is the one that finds the element from where it
  stands -- through an import, from the nearest namespace that holds it,
  or from `$::` past a nearer declaration of the same name -- rather than
  its whole qualified name, which does not reach a private member and
  which a package of the model's own can hide.
- `interface a to b;` connects `a` and `b`. It was read as an interface
  named `a` with the one end `b`: SysML writes an interface's declaration
  only in front of `connect`, as KerML writes a connector's only in front
  of `from`.
- The unit in `accept after 5 [s] then off;` is part of the time it
  waits, and no longer the multiplicity of the transition: only a step's
  name takes one in a statement, as `then timeslice t[0..*]` does.
- `import A::**;` is the import of `A` and everything under it, a
  `MembershipImport`, and no longer the `NamespaceImport` that
  `A::*::**` is, which does not bring `A` in.
- Writing `[*]` asked `LiteralInfinity` for a value it has no property
  for, which a debug build stops on.
- An element that declares no name of its own but borrows one, such as
  `part :>> engine;`, is named by that name in `sysml check`, in the
  language server's hover and signature help, and in suggestions,
  rather than as `'?'`.

### Any language, both ways

`sysmlv2-rust` **0.1.2**, `sysmlv2-cli` **0.1.5**

Rust is the language that ships, as it was; every other is now yours to
add. Both halves of the seam live in `sysmlv2-rust`, stated as data in
no language in particular, rather than in crates of their own: the
official support is for Rust, and the way to another language is part
of it.

- `sysml import-code` imports code in any language the way Doxygen
  takes one it has never heard of: through a program that writes what
  the tool already reads. What is already read is a *surface* — the
  records, enumerations, interfaces and functions some code declares,
  as JSON, in no language in particular — and one writer turns any
  surface into a package whose every definition carries a `@code`
  binding. Which names are quoted, how two members that want one name
  are told apart, what is refused for naming a type nothing declares:
  decided once, in `sysml_rust::surface`, and not by each importer
  again.
- The importer is found by name on `PATH`, as `cargo` and `git` find a
  subcommand: `sysml-import-<lang>`, where the language is the inputs'
  extension unless `--lang` names it or `--via` names the command. It
  may write the surface or the SysML itself. Either way the package is
  parsed and resolved against the standard library before it is
  written out, and an importer that got a name wrong is told here
  rather than by the first model that imports what it wrote.
  `--schema` prints what a surface is.
- `import-rust` now reads a crate as a surface and writes it through
  the same writer, so the two subcommands cannot drift; `--surface`
  writes that JSON instead of the SysML, which is the quickest way to
  see what an importer for another language has to say. What the
  fixture crate imports as is unchanged to the byte, except two
  comment lines that no longer say `Rust`.
- The MCP server's `import_code` takes a surface as an object, and its
  input schema is the surface's own, so a client builds the call from
  what a front end's author reads. An agent may write one itself, for
  a language no tool reads yet: it says what it can see of the code,
  and the answer is a checked package rather than a guess.
- `examples/import-python` is such an importer, in two hundred lines
  of Python, with the package it writes checked in beside it and held
  there by a test.
- `sysmlv2-rust` gains `surface`, `plan` and `binding` as public
  modules, `rustdoc_to_surface`, and a `schema` feature that derives
  the JSON schema of a surface and of a plan; nothing it had is
  changed. It depends on `sysmlv2-semantics` now, since a plan is read
  off a resolved workspace.
- The same seam the other way: `sysml codegen --lang <lang>` hands the
  plan — what the model implies for code, in no language in particular,
  as `sysml plan` prints it — to `sysml-gen-<lang>` on `PATH` on
  standard input, and takes what comes back as the code. `--lang rust`
  is the generator built in, and writes what `rustgen` writes. A model
  that does not resolve is refused before any generator runs, as
  `rustgen` refuses it. `--via` names a command instead, and both it
  and `import-code --via` now split the command as a shell would, so a
  path with a space in it can be quoted.
- The plan moved out of the tool into `sysml_rust::plan`, where a
  generator written in Rust reads it back as a `Plan` rather than as
  JSON; `sysml plan --schema` prints its schema for one written in
  anything else.
  The metaclass and shape a definition is planned with are `String`s
  now, not borrowed for the life of the program. Two things are no
  longer planned as records: a metadata definition, which is the
  vocabulary an annotation is written in, and the conjugated port
  implied beside every port definition, which a generator could not
  even name — a class `code` and a class `~Gpio` came out of a model
  that declared neither.
- `examples/generate-python` is a generator for Python, with the module
  it writes for a thermostat model checked in beside it and held there
  by a test; it imports and runs as it is.

### A quantity is a number

`sysmlv2-rust` **0.1.2**, `sysmlv2-cli` **0.1.5**

- A feature typed by a scalar quantity — `ISQ::MassValue`, or a
  model's own `attribute def Payload :> MassValue` — is generated as
  the `f64` of SI coherent units it holds, with the unit on the line
  above it: `` /// `SpeedValue` in `m/s`. `` Before, it had no Rust
  type and was left out, and so was every calculation with one among
  its parameters. Over the corpus's examples and training models, the
  features left out for want of a type go from 198 to 82 and the
  definitions from 53 to 6, among them the four calculations of
  `Dynamics.sysml`; every file generated still compiles.
- A feature that names no type and subsets one that does holds what
  that one holds: `attribute mass :> ISQ::mass;`, which is how the
  corpus writes most of its quantities, is a `MassValue`, as is a
  subset of it, however many subsets away. The multiplicity stays the
  subset's own, so `in m :> ISQ::mass` is one mass and not the `[*]`
  of them `ISQ::mass` allows. The generator and the plan ask this in
  one place, where they used to each follow a redefinition one step
  and stop. The unit is read off the
  dimension the library gives the quantity, not off a list of names.
- A value written with a unit is converted: `2500 [g]` is `2.5`,
  `100 [km/h]` is `27.7777777777778`, `3 [ft]` is `0.9144`, and
  `s [km/h]` over a parameter is `s * 0.2777777777777778`. A unit is
  worth what the library says — `kW` is `kilo` times `W`, which is
  `J/s`, down to `kg*m/s^2` — and its names are the ones resolved where
  it is written. Degree Celsius and Fahrenheit are not converted: the
  library makes them units of temperature *difference*, and `20
  ['°C']` written for a temperature would come out twenty kelvin.
- A model's own quantity definition is `pub type Payload = f64;`
  rather than a struct of the library's machinery for a quantity
  value.
- A declared value the generator cannot write — `= y * 2`, or one of
  those temperatures — still starts the field at its type's default,
  but now says so on the line above the field and among what was left
  open. It used to read as a zero the model chose.
- The plan says a quantity is a `Real`, as its documentation always
  claimed and its code never did — a quantity value specializes
  `NumericalValue`, which is above `Real`, and the walk up its
  supertypes never got there — and gains `unit`, the SI unit that
  number counts.

### Two lines that cross are drawn crossing

`sysmlv2-diagram` **0.2.2**

- Where one line runs across another, the one drawn along the page now
  steps over the one drawn down it: a small arc, a third of the font
  across and as high, standing over the crossing. A crossing drawn flat
  reads as a junction — which is what a port square and an n-ary dot are
  drawn to say — so a drawing claimed a connection the model never had.
  The eight examples in the corpus that have any crossings at all had
  205 of them between them, 155 in the vehicle example alone.
- A line that stops on another still meets it flat: two lines drawn to
  one port touch at the square, and a line turning into a channel
  another runs along meets it at the bend. Neither is a crossing. Two
  crossings too close together for separate arcs are carried by one arc
  wide enough for both, and a crossing with no room for the arc before
  the bend at either end is left flat.
- Every line is now written out after the last of them is worked out,
  because what a line does where it meets another is a property of the
  pair. A line with no bend in it is still a `<line>` where nothing
  crosses it; the routes a layout engine hands back are now spelled with
  `H` and `V` like the renderer's own detours, rather than with `L`.

## 2026-09-17

Nine of the ten went up together: `sysmlv2-syntax` 0.1.3, `sysmlv2-model`
0.1.2, `sysmlv2-semantics` 0.1.2, `sysmlv2-stdlib` 0.1.1,
`sysmlv2-interchange` 0.2.0, `sysmlv2-diagram` 0.2.1, `sysmlv2-rust`
0.1.1, `sysmlv2-lsp` 0.2.0 and `sysmlv2-cli` 0.1.4. `sysmlv2-corpus` is
not published and never was.

### A name is drawn in a face wider than the one it was measured in

`sysmlv2-diagram` **0.2.1**

- A package's name no longer hangs over the end of the tab it is written
  in. A name is set bold, and a bold face is about a tenth wider than the
  regular one at the same size, which boxes have allowed for since they
  were written and packages and swimlanes had not.
  `ArduinoCompatibleHardware` came to 198 px in DejaVu Sans Bold — what a
  Linux box renders `Arial, Helvetica, sans-serif` as — and was given
  190; thirteen of the fifty-seven package names in the corpus were over
  their tabs the same way.
- A frame now leaves room for the corner its tab is cut off at as well,
  so a package holding one small box under a long name is not widened to
  the name and then narrowed again by the cut.

### A language server that runs where there is no machine

`sysmlv2-lsp` **0.2.0**, and `sysmlv2-wasm`, which is new and is not
published: it is the inside of the VSCode extension.

- The server no longer reads its messages from a channel or its files
  from a filesystem, because a browser has neither to offer.
  `Session::handle` takes one message and hands back the messages that
  answer it, and `Files` says where a project's files come from — a
  disk, or the client, which in a browser is the only side of the
  connection that can read a workspace. `run` over stdio is that session
  with a loop around it; the binary and every other editor's client are
  unchanged.
- Two additions to what a client may say, for a client that has to do
  the reading: `initializationOptions.files` is the set of files the
  project starts as, and `sysml/files` is how it changes afterwards —
  each `{ "uri", "text" }`, and a `text` of `null` a file that is gone.
  The set travels in the handshake rather than after it so that the
  first document opened is not diagnosed against a project of nothing.
- `sysmlv2-wasm` compiles all of it to `wasm32-unknown-unknown`: 6.3 MiB,
  1.7 MiB over the wire, holding the parser, the metamodel, name
  resolution, the constraints, the diagrams and the standard library.
  The toolchain is `rustup target add wasm32-unknown-unknown` and
  `cargo build` — what crosses between the two languages is one string
  each way, which is not worth a binding generator pinned to a crate's
  version.
- The VSCode extension (**0.2.0**) ships that module instead of five
  platform binaries, and runs in a browser as well as on a machine. The
  package is 1.8 MB where each platform's was 3.9 MB.
- What the server wrote to standard error it now says in
  `window/logMessage`. Standard error in a worker goes nowhere at all,
  and a library path that would not open was a setting that went wrong
  in silence.
- One crate in the workspace does not take the workspace's
  `unsafe_code = "forbid"`: `sysmlv2-wasm` keeps it at `deny`, with the
  exception on the module holding the four exports, because
  `#[no_mangle]` is itself an unsafe attribute and a `cdylib` has no
  other way to name what it exports. Everything the model is actually
  made of still forbids it.

### A reserved word written as a name

`sysmlv2-syntax` **0.1.3**, `sysmlv2-model` **0.1.2**

- A role keyword is the role of the declaration it leads, and of no
  other. It used to be whichever role keyword turned up anywhere in the
  declaration — and a declaration collects loose keywords, because a
  reserved word written as a name is swept up into it. So
  `part frame : R;` came out as a framed concern, which the standard
  makes a kind of requirement constraint, and
  `validateRequirementConstraintMembershipIsComposite` and
  `validateRequirementConstraintMembershipOwningType` were both violated
  by a file that declares no requirement at all. Nothing in the message
  pointed at the name, which is where the mistake was.
- A definition named after a reserved word is reported, with the
  quoting that fixes it: ``part def frame;`` now says ``` `frame` is
  reserved; write `'frame'` to use it as a name ```. The word used to be
  swept up the same way and the definition came out with no name, in
  silence, because nothing had asked it for one. The word is kept as the
  name it was written as, so an editor can still find and rename it.
- Only where a definition is named. A usage's name is not so certain:
  `return part : Engine;` is a return parameter that is a part, and
  `succession first [0..1] a then [1] b;` opens the succession's own
  clause — in both the keyword is doing its own job in the very position
  a name would take, and the official corpus writes both.

### What a name that resolved to nothing might have meant, in an editor

`sysmlv2-lsp` **0.2.0**

- `textDocument/codeAction` answers with the spellings a dangling name
  might have wanted, as edits. `Workspace::suggestions` has told the two
  mistakes apart since `sysml check` and the MCP server first asked it —
  a name nothing declares was mistyped, a name something declares was
  never in scope here — and the server was the one front end that had
  never asked. Both come back as `quickfix`, and the title says which.
- Asked rather than published. That walk is over every declared name,
  sixty thousand with the standard library loaded, which is nothing on
  the click that wants it and a stutter on every keystroke.

### SysML v2 in a browser tab, with nothing behind it

`web`, which is new, publishes no crate and is not on crates.io: it is a
static site.

- The toolchain as a page, at
  [haradama.github.io/sysml-v2-rs](https://haradama.github.io/sysml-v2-rs/)
  — a model on the left, the diagram of it on the right, redrawn as it is
  typed. The PlantUML web server's arrangement without the server: the
  same `.wasm` the VSCode extension ships runs in the reader's tab, so a
  model is never uploaded and the whole site is five static files and a
  module. The three views the preview has — definitions, internal
  structure, tree — and the diagnostics under the editor, each naming
  where it is written.
- The address bar carries the model, so a link is the whole thing a
  reader needs. It is a fragment, which a browser never sends.
- One **Save** button in place of the two that wrote the drawing out, and
  one dialog behind it — the page's own, in every browser. The box holds
  a name and the menu beside it the extension: `.sysml` is the model as
  it was typed, `.svg` and `.png` the drawing. `showSaveFilePicker` can
  choose the folder as well and was what this used at first, but what it
  does with the name is the browser's, and on at least one platform it
  ignores the type the reader picks and hands back `model.sysml.sysml`
  for a drawing asked for as SVG.
- The panes are divided by a handle: drag it, double-click it for half
  and half, or reach it with the keyboard and use the arrow keys.
- What the page edits, a reader can take back. A textarea keeps its own
  undo history and nothing written into `value` joins it, so applying a
  fix and indenting with `Tab` both go through `execCommand` — deprecated,
  and still the only edit a page can make that `Ctrl`+`Z` knows about.
- The editor numbers its lines, and clicking a problem asks the server
  what the name might have meant — `did you mean \`Garage::Wheel\`?` where
  nothing declares it, `\`Garage::Wheel\`, declared elsewhere` where
  something does and nothing brought it into scope. Clicking the answer
  applies it, and `Escape` puts them away.
- The editor is coloured by the grammar the VSCode extension ships, read
  by the engine VSCode itself tokenises with — so the colouring is the
  same in both and there is one grammar to keep right, held to the
  lexer's own keyword table by the extension's test. It is a `<pre>`
  under a transparent `<textarea>`; the layer is handed the showing only
  once the grammar has arrived, so a grammar that does not load leaves a
  plain editor rather than an empty one.
- The worker that drives the module is the extension's own file, bundled
  from where it lives rather than copied. Two copies of a binary
  interface is one copy that quietly stops matching the `.wasm`.
- `.github/workflows/pages.yml` builds the module, builds the site, types
  into the built page against the module that is about to be published,
  and deploys. `make web-serve` is the same thing at
  `http://localhost:8000`.

### The standard interchange, read as well as written

`sysmlv2-cli` **0.1.4**

- `sysml import <json>` reads a standard interchange document back into a
  model and says what it holds, or draws it with `--diagram`. The reader
  it calls has been round-trip tested over the whole standard library
  since it was written and was reachable from no command at all, so a
  document off a model server — which `sysml api` will fetch for you —
  had nowhere to go.
- A document that names elements it does not carry is refused in words
  rather than by a bare UUID. That is what `sysml export` writes without
  `--include-library`, since every definition implicitly specializes
  something in the library, and it is also the shape a model server
  returns for one page of elements.

### A drawing's skin answers with an error, not with a string

`sysmlv2-diagram` **0.2.0** (breaking), `sysmlv2-lsp`, `sysmlv2-cli`

- `skin::read` answers `Result<Skin, SkinError>` where it answered
  `Result<Skin, String>`. It was the one public function in the
  workspace whose error was a bare `String`, which is nobody's error but
  its own: it cannot go into a `Box<dyn Error>`, and `?` cannot carry it
  into a function that returns one. `SkinError` displays the same
  sentence, so a caller that only printed it needs no change; one that
  matched on the text does.

### What the specification says about each metaclass

`sysmlv2-model`, `sysmlv2-syntax`

- The generator lifts the paragraph the OMG metamodel writes about each
  of the 175 metaclasses and each enumeration and its literals into the
  doc comment on `ElementKind` and on the enumerations. It was there all
  along, in the same comment a constraint's `says` is read from, and
  nothing had read it. `NOTICE` says which parts of the generated file
  are the OMG's and this is now among them.
- `missing_docs` is on in every crate here. It had been off in
  `sysmlv2-model`, whose surface is generated, and in `sysmlv2-syntax`,
  where the argument was that the syntax kinds are their own
  documentation — true of the kinds, and it had been excusing `AstNode`,
  `Parse` and every accessor of the typed tree along with them. The
  exemption is now taken on `SyntaxKind` itself, where it can only cover
  what it was argued for.
- Every crate takes its lints from `[workspace.lints]` rather than
  repeating the same attributes and the same paragraph of reasoning in
  ten `lib.rs` files, where it had gone stale in eight of them. The
  binaries are held to them too, which the per-library attributes never
  reached.

### A document that is never a document

`sysmlv2-interchange` **0.2.0**

- `write_json` writes a model out an element at a time, and `read_json`
  reads one back the same way. Between them, a document of the standard
  library no longer has to exist whole as a `serde_json::Value`:

  | | before | after |
  | --- | --- | --- |
  | `sysml export --include-library` | 6,746 MB | **83 MB** |
  | `sysml import` of what it wrote | 6,938 MB | **862 MB** |

  The model is 47 MB and the document is 754 MB of text. The six
  gigabytes between them were the `Value` — a hundred and twenty times
  the model, built only to be turned into text and dropped. What is left
  on the way in is the text itself, which is what `@id` references are
  resolved against.
- Export is also quicker for it (79 s to 61 s), and the bytes it writes
  are the same bytes. Import is 21% slower (38 s to 46 s): the array is
  read twice, once for the two fields that pass one wants and once for
  each element as pass two reaches it.
- `ImportError::NotJson` says that text is not JSON at all, which is not
  what `NotAnArray` says — JSON this reader can read but did not expect.
  `serde` tells them apart and so does the message.
- `sysml api push` still builds the document whole: it sends a body
  rather than writes a file, so `to_json`/`from_json` stay as they are.
- The four tests that drive a whole document run at once again, as the
  harness would have them: 3.4 GB together, where they used to ask for
  27 and be killed for it.

### Housekeeping

- Three lines nothing executed, which the coverage gate had not been
  able to say so about: the gate runs after the measurement, and the
  measurement was the job being killed. An `assert!` evaluates its
  message only when it fails, so a sum written both as the condition and
  as the message is a line that never runs while the test passes -- it
  is named once now and said once. A `sysml/files` this server cannot
  read, and a buffer that is no file, are both answered in a test.
- The four tests that drive a whole interchange document take it in
  turns and share the one document. A document that carries the library
  is 754 MB, `export` peaks around 6.7 GB writing it and `import` around
  6.9 GB reading it back, and the test harness runs as many at once as
  the machine has cores -- so four asked for 27 GB, which is more than a
  CI runner has. What a runner does about that is kill the process, so
  two jobs came back signalled with no test having failed and nothing
  said about why. One at a time is 6.8 GB and 760 MB on disk.

- `sysml rustgen` writes its `#![allow(...)]` header the way `rustfmt`
  would, so the first thing it generates is no longer the first thing
  that comes back as a diff.
- `tools/render` and `examples/arduino-uno` are held to `cargo fmt` and
  `cargo clippy` in CI. Both sit outside the workspace, so neither gate
  had ever read them, and both were failing `fmt`.
- The `sysml` tool is built for five platforms on each `v*` tag and
  attached to the release with checksums. `cargo install` wants a
  toolchain, and the people this is for are systems engineers.
- `cargo deny check` runs weekly and on any change to what is depended
  on: advisories, yanked crates, and the licence of everything in the
  tree. What it answers changes without anything here changing, which is
  why it has a schedule of its own. `deny.toml` names each licence and
  what is under it — EPL-2.0 scoped to `sysmlv2-stdlib` alone, since
  carrying the OMG library is the reason that crate exists.

## Earlier

The versions on crates.io before this were cut from `main` without a file
like this one. What each number moved for is written beside it in
`Cargo.toml` — the workspace manifest for the dependency floors, each
crate's own for its version — and the commit that moved it says the rest.
