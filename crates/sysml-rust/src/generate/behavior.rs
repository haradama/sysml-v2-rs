//! What a model says happens, written as Rust that does it.
//!
//! A `calc def` becomes a function and a method, with its result
//! expression translated where it is within the subset and a `todo!`
//! naming what the model wrote where it is not. A `state def` becomes a
//! state machine -- an enum of states and a step that reads an event. An
//! `action def` whose dataflow the model wired end to end becomes the body
//! that performs it; one it did not becomes a trait for a person to write.

use std::collections::{HashMap, HashSet};

use sysml_model::{ElementId, ElementKind, Value};

use super::parameters::Parameter;
use super::*;

/// Whether a parameter is one a caller hands over. An `inout` is handed
/// over and handed back: an argument, and one of the results.
pub(crate) fn passed_in(model: &Model, parameter: ElementId) -> bool {
    matches!(model.direction(parameter), Some("in" | "inout"))
}

/// Whether a parameter is one a caller is handed.
pub(crate) fn passed_out(model: &Model, parameter: ElementId) -> bool {
    matches!(model.direction(parameter), Some("out" | "inout"))
}

impl<'a> Generator<'a> {
    /// A `state def` as a runnable machine: states, events, hooks and a
    /// `step` over the transition table.
    pub(crate) fn state_machine(&self, def: ElementId, out: &mut String) {
        let model = self.model;
        let name = type_ident(model.name(def).expect("collected named"));
        // a state of `parallel` states is in all of them at once, which
        // an enum of them -- in one at a time -- says the opposite of
        if self.parallel(def) {
            let why = "its states are parallel, and a machine here is in one state at a time";
            self.open(OpenKind::Skipped, name.clone(), None, why);
            writeln!(out, "\n// not generated: state def `{name}` -- {why}").unwrap();
            return;
        }
        let states = self.machine_states(def);
        let mut unsaid = self.unsaid_of_machine(def, &states);
        let mut transitions: Vec<Transition> = Vec::new();
        for child in self.members(def) {
            if model.kind(child) != ElementKind::TransitionUsage {
                continue;
            }
            match self.transition(child, &states, None) {
                Some(transition) => transitions.push(transition),
                // where the machine starts is no row of its table
                None if entered_by(model, child).is_some() => {}
                // one to `done`, for one: the machine has no state to be
                // in once it is finished
                None => unsaid.push(format!(
                    "{} -- an end of it is no state of this machine",
                    self.transition_shown(child)
                )),
            }
        }
        // a transition written inside a state -- `state a { accept go
        // then b; }` -- names only where it goes, and leaves from the
        // state it is written in: a row of the table like any other
        let mut unplaced: Vec<&str> = Vec::new();
        for &(state, state_name) in &states {
            for child in self.state_members(state) {
                let kind = model.kind(child);
                if kind == ElementKind::TransitionUsage {
                    match self.transition(child, &states, Some(state_name)) {
                        Some(transition) => transitions.push(transition),
                        None => unplaced.push(state_name),
                    }
                } else if kind == ElementKind::SuccessionAsUsage && !self.leaves_entry(child) {
                    unplaced.push(state_name);
                }
            }
        }
        unplaced.dedup();
        // a transition the model left unnamed is still a row of the
        // table; it is called after its ends, clear of every name the
        // model did give one
        let mut taken: HashSet<String> = transitions
            .iter()
            .filter(|transition| transition.named)
            .map(|transition| transition.name.clone())
            .collect();
        for transition in transitions.iter_mut().filter(|t| !t.named) {
            let mut name = transition.name.clone();
            let mut count = 1;
            while !taken.insert(name.clone()) {
                count += 1;
                name = format!("{}_{count}", transition.name);
            }
            transition.event = type_ident(&camel(&name));
            transition.name = name;
        }
        for transition in &transitions {
            unsaid.extend(self.unsaid_of_trigger(transition));
        }

        writeln!(out).unwrap();
        if let Some(doc) = documentation(model, def) {
            doc_comment(&doc, "", out);
        }
        writeln!(out, "/// SysML: `state def {name}` -- the states").unwrap();
        // what is written inside a state and is no transition the table
        // can hold -- a bare succession, one whose target is no state of
        // this machine -- is said out loud rather than left out
        for state_name in unplaced {
            self.open(
                OpenKind::Skipped,
                state_name,
                None,
                "a transition inside it -- its target is no state of this machine",
            );
            writeln!(
                out,
                "// not generated: a transition inside state `{state_name}` -- \
                 its target is no state of this machine"
            )
            .unwrap();
        }
        // and so is everything else it says that the table does not hold
        for why in unsaid {
            writeln!(out, "// not generated: {why}").unwrap();
            self.open(OpenKind::Skipped, name.clone(), None, why);
        }
        writeln!(out, "#[derive(Clone, Copy, Debug, PartialEq, Eq)]").unwrap();
        // a state's name is written into an enum, so it goes through
        // the same mangling a type name does: `'red light'` is a state
        // in SysML and `Red light` is not a variant in Rust
        let mut spelling = Namespace::default();
        let variants: HashMap<&str, String> = states
            .iter()
            .map(|(_, state)| (*state, spelling.take(type_ident(&camel(state)))))
            .collect();
        let variant = |state: &str| variants.get(state).cloned().unwrap_or_default();
        writeln!(out, "pub enum {name}State {{").unwrap();
        for (_, state) in &states {
            writeln!(out, "    {},", variant(state)).unwrap();
        }
        writeln!(out, "}}").unwrap();
        // where the machine starts is what the model says it enters --
        // `entry; then b;` -- and only where it says nothing is it the
        // first state declared
        let entered = self
            .machine_levels(def)
            .into_iter()
            .find_map(|level| initial_state(model, model.owned(level)))
            .and_then(|state| states.iter().find(|(id, _)| redefines(model, *id, state)));
        if let Some((_, first)) = entered.or(states.first()) {
            writeln!(out, "\nimpl {name}State {{").unwrap();
            let said = if entered.is_some() {
                let levels = self.machine_levels(def);
                let written = levels.iter().any(|&level| {
                    model
                        .owned(level)
                        .iter()
                        .any(|&child| model.member_role(child) == Some(Role::Entry))
                });
                let from = if written { "entry;" } else { "first start" };
                format!("The state the definition enters first: `{from} then {first};`.")
            } else {
                "The first state the definition declares.".to_string()
            };
            writeln!(out, "    /// {said}\n    #[must_use]").unwrap();
            writeln!(out, "    pub fn initial() -> Self {{").unwrap();
            writeln!(out, "        {name}State::{}", variant(first)).unwrap();
            writeln!(out, "    }}").unwrap();
            writeln!(out, "}}").unwrap();
        }

        // one event per transition: the payload it accepts, or a bare
        // signal named after the transition
        writeln!(out, "\n/// What `{name}State::step` reacts to.").unwrap();
        let mut spelling = Namespace::default();
        let events: Vec<String> = transitions
            .iter()
            .map(|transition| spelling.take(transition.event.clone()))
            .collect();
        writeln!(out, "pub enum {name}Event {{").unwrap();
        for (transition, event) in transitions.iter().zip(&events) {
            if let Some(accepted) = self.accepted_unnamed(transition) {
                writeln!(out, "    /// SysML: `accept {accepted}`.").unwrap();
            }
            match &transition.payload {
                Some((_, ty)) => writeln!(out, "    {event}({ty}),").unwrap(),
                None => writeln!(out, "    {event},").unwrap(),
            }
        }
        writeln!(out, "}}").unwrap();

        // guards, effects, and entry/exit notifications, defaulted so an
        // implementation only writes what it cares about
        writeln!(
            out,
            "\n/// The machine's open decisions; every hook has a default."
        )
        .unwrap();
        self.open(
            OpenKind::Hooks,
            self.model.name(def).unwrap_or(&name),
            Some(format!("{name}Hooks")),
            "the guards, effects and entry/exit notifications of a state machine",
        );
        // A hook is named after its state or transition behind a prefix,
        // so it is never a keyword -- `on_entry_r#move` is no name at
        // all -- and two that spell alike take a number, as their
        // variants do: `'a b'` and `a_b` are two states.
        let bare = |name: &str| ident(name).trim_start_matches("r#").to_string();
        let mut hooked = Namespace::default();
        let state_hooks: HashMap<&str, String> = states
            .iter()
            .map(|(_, state)| (*state, hooked.take(bare(state))))
            .collect();
        let state_hook = |state: &str| state_hooks.get(state).cloned().unwrap_or_default();
        let mut hooked = Namespace::default();
        let transition_hooks: Vec<String> = transitions
            .iter()
            .map(|transition| hooked.take(bare(&transition.name)))
            .collect();
        writeln!(out, "#[allow(unused_variables)]").unwrap();
        writeln!(out, "pub trait {name}Hooks {{").unwrap();
        for (transition, hook) in transitions.iter().zip(&transition_hooks) {
            let payload = transition
                .payload
                .as_ref()
                .map(|(param, ty)| format!(", {}: &{ty}", ident(param)))
                .unwrap_or_default();
            if let Some(guard) = &transition.guard {
                // a guard over the event's payload translates into the
                // default body; anything else stays an open decision
                //
                // The hook is handed the payload by reference. A struct
                // reads its fields through one as it would without, but a
                // number is compared only as a number: `lvl > 3` is no
                // Rust for a `&i64`, and `(*lvl) > 3` is. A `String` is
                // read by `clone()` already, which goes through it.
                let resolve = |chain: &str| {
                    let (param, _) = transition.payload.as_ref()?;
                    let mut names = chain.split('.');
                    let leading = names.next().filter(|it| it == param)?;
                    let field = self.held_by(transition.accepts?)?;
                    let spelled = match chain == leading && self.copied(&field) {
                        true => format!("(*{})", ident(param)),
                        false => ident(param),
                    };
                    self.along(field, spelled, names, true)
                };
                let beside: Vec<String> = transition
                    .payload
                    .iter()
                    .map(|(param, _)| ident(param))
                    .collect();
                let body = translate_to(
                    guard,
                    Some("bool"),
                    &crate::quantity::units_under(model, transition.usage),
                    &resolve,
                    &|name| self.callable(transition.usage, name, &beside),
                )
                .filter(|translated| translated.boolean)
                .map(|translated| translated.rust);
                writeln!(out, "    /// SysML guard: `[{}]`", on_one_line(guard)).unwrap();
                // one that could not be read lets every event past, which
                // is not what the model says
                let body = body.unwrap_or_else(|| {
                    writeln!(
                        out,
                        "    /// Beyond the translated subset: it passes until you write it."
                    )
                    .unwrap();
                    self.open(
                        OpenKind::Hooks,
                        name.clone(),
                        Some(format!("{name}Hooks::guard_{hook}")),
                        format!(
                            "the guard `{}` is beyond the translated subset, and passes until \
                             it is written",
                            on_one_line(guard)
                        ),
                    );
                    "true".to_string()
                });
                writeln!(
                    out,
                    "    fn guard_{hook}(&self{payload}) -> bool {{\n        {body}\n    }}"
                )
                .unwrap();
            }
            if transition.effect {
                writeln!(out, "    /// SysML effect of {}.", transition.shown()).unwrap();
                writeln!(out, "    fn effect_{hook}(&mut self{payload}) {{}}").unwrap();
            }
        }
        for (id, state) in &states {
            let hook = state_hook(state);
            // what the model says is done there is the hook's to do
            self.hook_doc(*id, Role::Entry, "entry", out);
            writeln!(out, "    fn on_entry_{hook}(&mut self) {{}}").unwrap();
            self.hook_doc(*id, Role::Exit, "exit", out);
            writeln!(out, "    fn on_exit_{hook}(&mut self) {{}}").unwrap();
        }
        writeln!(out, "}}").unwrap();

        writeln!(out, "\nimpl {name}State {{").unwrap();
        writeln!(
            out,
            "    /// One step of the machine: the transition table, guards\n    \
             /// first, exit-effect-entry in order."
        )
        .unwrap();
        writeln!(out, "    #[must_use]").unwrap();
        writeln!(
            out,
            "    pub fn step(self, event: &{name}Event, hooks: &mut impl {name}Hooks) -> Self {{"
        )
        .unwrap();
        writeln!(out, "        match (self, event) {{").unwrap();
        for ((transition, event), hook) in transitions.iter().zip(&events).zip(&transition_hooks) {
            let pattern = match &transition.payload {
                // only a guard or an effect reads the payload; binding it
                // for an arm that does neither is an unused variable
                Some((param, _)) => format!(
                    "({name}State::{}, {name}Event::{event}({}))",
                    variant(&transition.source),
                    if transition.guard.is_some() || transition.effect {
                        ident(param)
                    } else {
                        "_".to_string()
                    }
                ),
                None => format!(
                    "({name}State::{}, {name}Event::{event})",
                    variant(&transition.source)
                ),
            };
            let guard = match (&transition.guard, &transition.payload) {
                (Some(_), Some((param, _))) => {
                    format!(" if hooks.guard_{hook}({})", ident(param))
                }
                (Some(_), None) => format!(" if hooks.guard_{hook}()"),
                (None, _) => String::new(),
            };
            writeln!(out, "            {pattern}{guard} => {{").unwrap();
            writeln!(
                out,
                "                hooks.on_exit_{}();",
                state_hook(&transition.source)
            )
            .unwrap();
            if transition.effect {
                let argument = transition
                    .payload
                    .as_ref()
                    .map(|(param, _)| ident(param))
                    .unwrap_or_default();
                writeln!(out, "                hooks.effect_{hook}({argument});").unwrap();
            }
            writeln!(
                out,
                "                hooks.on_entry_{}();",
                state_hook(&transition.target)
            )
            .unwrap();
            writeln!(
                out,
                "                {name}State::{}",
                variant(&transition.target)
            )
            .unwrap();
            writeln!(out, "            }}").unwrap();
        }
        writeln!(out, "            (state, _) => state,").unwrap();
        writeln!(out, "        }}").unwrap();
        writeln!(out, "    }}").unwrap();
        writeln!(out, "}}").unwrap();
    }
    /// A state definition and the generals the model wrote for it, nearest
    /// first: a machine is in the states it inherits as much as in those
    /// it declares.
    pub(crate) fn machine_levels(&self, def: ElementId) -> Vec<ElementId> {
        let mut levels = vec![def];
        let mut at = 0;
        while at < levels.len() {
            for general in self.model_generals(levels[at]) {
                if !levels.contains(&general) {
                    levels.push(general);
                }
            }
            at += 1;
        }
        levels
    }
    /// Whether a state definition, or one it inherits its states from, has
    /// it in all of them at once.
    pub(crate) fn parallel(&self, def: ElementId) -> bool {
        self.machine_levels(def)
            .into_iter()
            .any(|level| self.model.flag(level, "isParallel"))
    }
    /// The states of a machine, its own first and then those it inherits.
    fn machine_states(&self, def: ElementId) -> Vec<(ElementId, &'a str)> {
        let model: &'a Model = self.model;
        self.members(def)
            .into_iter()
            .filter(|&child| model.kind(child) == ElementKind::StateUsage)
            .filter_map(|child| Some((child, model.effective_name(child)?)))
            .collect()
    }
    /// What is written inside a state, or inside one it redefines.
    fn state_members(&self, state: ElementId) -> Vec<ElementId> {
        lineage_of(self.model, state)
            .into_iter()
            .flat_map(|level| self.model.owned(level).iter().copied())
            .collect()
    }
    /// Whether a succession is the one out of an `entry` -- `entry; then
    /// idle;` -- or out of `start`, which says where a machine starts.
    fn leaves_entry(&self, succession: ElementId) -> bool {
        let model = self.model;
        model
            .owned(succession)
            .iter()
            .filter(|&&end| crate::connector_end(model, end))
            .find_map(|&end| sysml_model::end_reaches(model, end).last().copied())
            .is_some_and(|from| starts(model, from))
    }
    /// What an `entry`, a `do` or an `exit` does, for saying so -- nothing
    /// where it does nothing, as `entry;` only marks a place.
    fn done_by(&self, action: ElementId) -> Option<String> {
        let model = self.model;
        if let Some(name) = model.effective_name(action) {
            return Some(format!("`{name}`"));
        }
        if let Some(name) = model.type_of(action).and_then(|ty| model.name(ty)) {
            return Some(format!("`{name}`"));
        }
        let says = model
            .owned(action)
            .iter()
            .any(|&child| !model.flag(child, "isImplied"));
        (says || model.kind(action) != ElementKind::ActionUsage)
            .then(|| "what the model writes there".to_string())
    }
    /// What the model says a state does on its way in or out, over the hook
    /// that is to do it.
    fn hook_doc(&self, state: ElementId, role: Role, word: &str, out: &mut String) {
        for child in self.state_members(state) {
            if self.model.member_role(child) == Some(role) {
                if let Some(done) = self.done_by(child) {
                    writeln!(out, "    /// SysML: `{word}` performs {done}.").unwrap();
                }
            }
        }
    }
    /// A transition no row stands for, as it is referred to.
    fn transition_shown(&self, usage: ElementId) -> String {
        let model = self.model;
        if let Some(name) = model.name(usage) {
            return format!("transition `{name}`");
        }
        let relates = model
            .owned(usage)
            .iter()
            .copied()
            .find(|&child| model.kind(child).is_a(ElementKind::SuccessionAsUsage))
            .unwrap_or(usage);
        match self.ends_of(relates) {
            Some(ends) => format!("the transition {ends}"),
            None => "a transition".to_string(),
        }
    }
    /// What a machine says besides its states and transitions, which its
    /// table has no place for.
    fn unsaid_of_machine(&self, def: ElementId, states: &[(ElementId, &str)]) -> Vec<String> {
        let model = self.model;
        let mut unsaid = Vec::new();
        for level in self.machine_levels(def) {
            for &child in model.owned(level) {
                let role = match model.member_role(child) {
                    Some(Role::Entry) => "entry",
                    Some(Role::Do) => "do",
                    Some(Role::Exit) => "exit",
                    _ => {
                        if model.kind(child).is_a(ElementKind::SuccessionAsUsage)
                            && !self.leaves_entry(child)
                        {
                            unsaid.push(match self.ends_of(child) {
                                Some(ends) => format!(
                                    "the succession {ends} -- only a transition is a row of \
                                     the table"
                                ),
                                None => "a succession -- only a transition is a row of the \
                                         table"
                                    .to_string(),
                            });
                        }
                        continue;
                    }
                };
                if let Some(done) = self.done_by(child) {
                    unsaid.push(format!(
                        "the machine's own `{role}`, {done} -- nothing runs it here"
                    ));
                }
            }
        }
        for &(state, name) in states {
            let mut nested = false;
            for child in self.state_members(state) {
                if model.member_role(child) == Some(Role::Do) {
                    if let Some(done) = self.done_by(child) {
                        unsaid.push(format!(
                            "the `do` of state `{name}`, {done} -- nothing runs it here"
                        ));
                    }
                }
                nested |= model.kind(child) == ElementKind::StateUsage;
            }
            if nested {
                unsaid.push(format!(
                    "the states inside state `{name}` -- the machine is in `{name}`, and not \
                     in which of them"
                ));
            }
            let typed = lineage_of(model, state)
                .into_iter()
                .find_map(|it| model.type_of(it))
                .and_then(|ty| model.name(ty));
            if let Some(typed) = typed {
                unsaid.push(format!(
                    "the states of `{typed}`, which state `{name}` is one of -- the machine \
                     is in `{name}`, and not in which of them"
                ));
            }
        }
        unsaid
    }
    /// The type of what a transition accepts and calls nothing: `accept
    /// Msg` waits for a `Msg`, which no guard or effect can then read, and
    /// its event is as bare as a signal.
    fn accepted_unnamed(&self, transition: &Transition) -> Option<&str> {
        let model = self.model;
        let Some(Value::RefList(triggers)) = model.get(transition.usage, "triggerAction") else {
            return None;
        };
        let waits = sysml_model::payload_parameter(model, *triggers.first()?)?;
        model
            .type_of(waits)
            .filter(|_| model.name(waits).is_none())
            .and_then(|ty| model.name(ty))
    }
    /// What the trigger of a transition says that its event does not: when
    /// a time or a change happens is for whoever steps the machine.
    fn unsaid_of_trigger(&self, transition: &Transition) -> Vec<String> {
        let model = self.model;
        let mut unsaid = Vec::new();
        let Some(Value::RefList(triggers)) = model.get(transition.usage, "triggerAction") else {
            return unsaid;
        };
        let shown = transition.shown();
        for &accept in triggers {
            // what it waits for comes first, and what it listens through
            // after it
            let parameters = model.owned(accept).iter().copied();
            let parameters = parameters.filter(|&it| model.maybe(it, "direction").is_some());
            for (at, waits) in parameters.enumerate() {
                if at > 0 {
                    if let Some(via) = sysml_model::declared_value(model, waits) {
                        let via = match via {
                            sysml_model::Declared::Text(text) => {
                                format!(", `{}`", on_one_line(&text))
                            }
                            sysml_model::Declared::Literal(_) => String::new(),
                        };
                        unsaid.push(format!(
                            "what {shown} accepts through{via} -- the event says nothing of \
                             where it came from"
                        ));
                    }
                    continue;
                }
                match crate::plan::event(model, waits) {
                    Some((kind, expression)) if kind != "signal" => unsaid.push(format!(
                        "what {shown} waits for, `accept {kind} {}` -- whoever steps the machine \
                     says when",
                        on_one_line(&expression.unwrap_or_default())
                    )),
                    // what `accept Msg` waits for the model calls nothing, so
                    // nothing reads it, and the event says so where it is
                    _ if transition.payload.is_none() && model.name(waits).is_some() => {
                        if let Some(ty) = model.type_of(waits).and_then(|ty| model.name(ty)) {
                            unsaid.push(format!(
                                "what {shown} accepts, a `{ty}` -- no Rust type for its SysML type"
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }
        unsaid
    }
    /// One transition of a state machine, when both its ends are states
    /// of the machine.
    /// One row of the table; `inside` is the state whose body the
    /// transition is written in, which it leaves from when it names only
    /// where it goes.
    fn transition(
        &self,
        usage: ElementId,
        states: &[(ElementId, &str)],
        inside: Option<&str>,
    ) -> Option<Transition> {
        let model = self.model;
        // A transition is not a connector: what it relates it relates
        // through the `Succession` it owns, and that is where its two
        // ends are.
        let relates = model
            .owned(usage)
            .iter()
            .copied()
            .find(|&child| model.kind(child).is_a(ElementKind::SuccessionAsUsage))
            .unwrap_or(usage);
        // the two unnamed chaining features are the ends, source first
        let ends: Vec<ElementId> = model
            .owned(relates)
            .iter()
            .filter(|&&child| crate::connector_end(model, child))
            .filter_map(|&child| sysml_model::end_reaches(model, child).last().copied())
            .collect();
        let state_name = |id: ElementId| {
            states
                .iter()
                .find(|(state, _)| redefines(model, *state, id))
                .map(|(_, n)| (*n).to_string())
        };
        let (source, target) = match (ends.as_slice(), inside) {
            (&[source, target], _) => (state_name(source)?, state_name(target)?),
            (&[target], Some(inside)) => (inside.to_string(), state_name(target)?),
            _ => return None,
        };
        let named = model.name(usage);
        let name = named.map_or_else(|| format!("{source}_to_{target}"), str::to_string);

        // `TriggerAction : AcceptActionUsage = AcceptParameterPart` -- what
        // the transition waits for is the accept action's first parameter,
        // and the action is written with no name of its own
        let accepts = match model.get(usage, "triggerAction") {
            Some(Value::RefList(triggers)) => triggers
                .first()
                .and_then(|&accept| sysml_model::payload_parameter(model, accept)),
            _ => None,
        };
        // what the transition waits for, and what that carries
        let carries = |waits: ElementId| {
            let param = model.name(waits)?;
            let ty = model.type_of(waits)?;
            // a scalar is carried as Rust spells it, as a field or a
            // parameter of that type would be: `accept go : Boolean`
            // waits for a `bool`, and an event that dropped it left
            // the guard over it nothing to read
            let rust = if let Some(bound) = binding(model, ty) {
                bound.get(binding::ITEM)?.clone()
            } else if self.written_as_a_type(ty) {
                type_ident(model.name(ty)?)
            } else {
                scalar_type(model, ty)?.to_string()
            };
            Some((param.to_string(), rust))
        };
        let payload = accepts.and_then(carries);
        let event = type_ident(&camel(&name));
        let guard = match model.get(usage, "guardExpression") {
            Some(Value::RefList(guards)) => guards
                .first()
                .and_then(|&expression| expression_text(model, expression)),
            _ => None,
        };
        let effect = matches!(model.get(usage, "effectAction"), Some(Value::RefList(list)) if !list.is_empty());
        Some(Transition {
            usage,
            named: named.is_some(),
            name,
            source,
            target,
            event,
            payload,
            accepts,
            guard,
            effect,
        })
    }
    /// A `calc def` as a function: `in` parameters become arguments, the
    /// return parameter -- or, failing a declared one, what the result
    /// expression's references agree on -- the return type. A simple
    /// result expression becomes the body; anything richer stays in the
    /// model's own words behind a `todo!`.
    pub(crate) fn calculation(&self, def: ElementId, out: &mut String) {
        let model = self.model;
        let spelled = model.name(def).expect("collected named");
        let name = type_ident(spelled);
        let constraint = model.kind(def) == ElementKind::ConstraintDefinition;
        let keyword = if constraint { "constraint" } else { "calc" };
        let Formula {
            params,
            clause,
            translated,
            returns,
        } = match self.formula(def) {
            Ok(formula) => formula,
            Err(why) => {
                writeln!(out, "\n// not generated: {keyword} def `{name}` -- {why}").unwrap();
                self.open(OpenKind::Skipped, name, None, why);
                return;
            }
        };
        let arguments = params
            .iter()
            .map(|(param, ty)| format!("{}: {ty}", ident(param)))
            .collect::<Vec<_>>();

        // `abstract` is the model saying it has no formula to give. What
        // Rust has for that is a trait method -- left without a default,
        // so the compiler asks for it -- and not a body that panics when
        // it is finally reached.
        if model.is_abstract(def) {
            let signature = std::iter::once("&self".to_string())
                .chain(arguments)
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(out).unwrap();
            if let Some(doc) = documentation(model, def) {
                doc_comment(&doc, "", out);
            }
            writeln!(out, "/// SysML: `abstract {keyword} def {name}`").unwrap();
            writeln!(
                out,
                "/// The model gives no formula; the implementation is yours."
            )
            .unwrap();
            self.open(
                OpenKind::Trait,
                spelled,
                Some(format!("{name}::{}", ident(spelled))),
                "an abstract definition declares no formula",
            );
            writeln!(out, "pub trait {name} {{").unwrap();
            writeln!(out, "    fn {}({signature}) -> {returns};", ident(spelled)).unwrap();
            writeln!(out, "}}").unwrap();
            return;
        }

        let (body, unfit) = self.formula_body(&clause, translated, name.clone(), ident(spelled));

        writeln!(out).unwrap();
        if let Some(doc) = documentation(model, def) {
            doc_comment(&doc, "", out);
        }
        writeln!(out, "/// SysML: `{keyword} def {name}`").unwrap();
        if unfit {
            writeln!(
                out,
                "/// The formula is beyond the simple subset; the body is left to write."
            )
            .unwrap();
        }
        if body.starts_with("todo!") {
            writeln!(out, "#[allow(unused_variables)]").unwrap();
        }
        // A formula over a `Real` and a `Natural` is a formula Rust will
        // not have: the numeric literals were kept as written rather than
        // coerced, so the mixing surfaces as a type error. Saying which
        // parameters disagree puts that where it can be acted on -- in
        // the model -- and not only in a file marked DO NOT EDIT.
        if let Some(mixed) = mixed_numerics(&params) {
            writeln!(out, "/// {mixed}").unwrap();
        }
        let arguments = arguments.join(", ");
        writeln!(
            out,
            "pub fn {}({arguments}) -> {returns} {{",
            ident(spelled)
        )
        .unwrap();
        writeln!(out, "    {body}").unwrap();
        writeln!(out, "}}").unwrap();
    }
    /// What a calculation is handed and comes to: its parameters and its
    /// result expression, its own or the nearest one it inherits, and --
    /// where it declares no result -- what its formula makes of them.
    pub(crate) fn formula(&self, def: ElementId) -> Result<Formula, String> {
        let model = self.model;
        let parameters = self.in_parameters(def);
        let mut params: Vec<(String, String)> = Vec::new();
        for parameter in &parameters {
            let param = parameter.name(model).unwrap_or_default();
            let ty = self
                .type_of_parameter(parameter)
                .ok_or_else(|| format!("parameter `{param}` has no Rust type"))?;
            params.push((param.to_string(), ty));
        }
        let levels = self.machine_levels(def);
        let result_of = |level: ElementId| {
            let mut owned = model.owned(level).iter().copied();
            owned.find(|&child| model.member_role(child) == Some(Role::Return))
        };
        let results: Vec<ElementId> = levels.iter().filter_map(|&it| result_of(it)).collect();
        let typed = results
            .iter()
            .copied()
            .find(|&it| self.parameter_type(it).is_some());
        if typed.is_none() && !results.is_empty() {
            return Err("its return has no Rust type".to_string());
        }
        // a constraint is a boolean expression by definition, whatever
        // its body turns out to say
        let constraint = model.kind(def) == ElementKind::ConstraintDefinition;
        let declared = typed
            .and_then(|it| self.parameter_type(it))
            .or_else(|| constraint.then(|| "bool".to_string()));
        let stated = levels.iter().find_map(|&level| {
            let value = || {
                let result = result_of(level)?;
                value_clause_as(model, valued(model, result)?, typed.unwrap_or(result))
            };
            Some((result_clause(model, level).or_else(value)?, level))
        });
        let beside: Vec<String> = params.iter().map(|(param, _)| ident(param)).collect();
        // a parameter on its own is a value of the type it is declared
        // with, which is what lets `a * b + 1` over two `Real`s be `+ 1.0`
        let read = |ty: Option<&str>, spelled: bool| {
            let (clause, level) = stated.as_ref()?;
            let ValueClause::Text(text) = clause else {
                return None;
            };
            let units = crate::quantity::units_under(model, *level);
            let resolve = |chain: &str| {
                let mut reached = self.through_parameters(def, &parameters, chain)?;
                reached.ty = reached.ty.filter(|_| !spelled);
                Some(reached)
            };
            let call = |name: &str| {
                let mut callee = self.callable(*level, name, &beside)?;
                callee.returns = callee.returns.filter(|_| !spelled);
                for parameter in &mut callee.parameters {
                    parameter.ty = parameter.ty.take().filter(|_| !spelled);
                }
                Some(callee)
            };
            match spelled {
                true => translate_as(text, Numbers::of(ty), &units, &resolve, &call),
                false => translate_to(text, ty, &units, &resolve, &call),
            }
        };
        let mut translated = read(declared.as_deref(), false);
        // the type every parameter a formula reads is declared with
        let shared = |translated: &expr::Translated| {
            let mut types = translated.references.iter().map(|reference| {
                let mut named = params.iter();
                named.find(|(param, _)| param == reference)
            });
            let (_, first) = types.next()??;
            types
                .all(|it| it.is_some_and(|(_, ty)| ty == first))
                .then(|| first.clone())
        };
        // A model that binds its numbers to `u16` works in `u16`: what it
        // makes of two of them is another, and not the wider number a
        // formula is otherwise worked out in.
        let bound = read(None, false).and_then(|wide| {
            let ty = shared(&wide)?;
            let whole = !matches!(wide.number, expr::Number::Real);
            let works = expr::narrow(&ty) && !wide.boolean && (whole || ty == "f32");
            (works && declared.as_ref().is_none_or(|it| *it == ty)).then_some(ty)
        });
        if bound.is_some() {
            translated = read(bound.as_deref(), true);
        }
        // an undeclared return type can still be read off the expression:
        // a comparison is a bool, arithmetic is whatever every referenced
        // parameter is
        let returns = declared.or(bound).or_else(|| {
            let translated = translated.as_ref()?;
            comes_to(translated)
                .map(str::to_string)
                .or_else(|| shared(translated))
        });
        Ok(Formula {
            params,
            clause: stated.map(|(clause, _)| clause),
            translated,
            returns: returns.ok_or("its result type is neither declared nor inferable")?,
        })
    }
    /// A `calc` usage of a struct as a method: its own `in` parameters
    /// as arguments, the struct's fields reachable as `self.field`.
    pub(crate) fn calc_method(&self, usage: ElementId, fields: &[Field]) -> Result<String, String> {
        let model = self.model;
        let name = &self.member_name(usage).expect("named, or it was skipped");

        // typed by a calculation definition and carrying no formula of
        // its own, the usage performs that definition rather than being
        // one: what it says is which of the parameters come off the part
        let mut owned = model.owned(usage).iter().copied();
        let result = owned.find(|&child| model.member_role(child) == Some(Role::Return));
        // `calc c { return : Real = w * 2; }` and `calc c : Real` both say
        // what it comes to
        let typed = [Some(usage), result]
            .into_iter()
            .flatten()
            .find(|&it| self.parameter_type(it).is_some());
        let clause = result_clause(model, usage)
            .or_else(|| value_clause(model, usage))
            .or_else(|| value_clause_as(model, valued(model, result?)?, typed.or(result)?));
        if let Some(def) = model.type_of(usage) {
            if self.shapes.get(&def) == Some(&Shape::Calculation) && clause.is_none() {
                return self.calc_delegation(usage, def, fields);
            }
        }

        let owner = model.owner(usage).unwrap_or(usage);
        let units = crate::quantity::units_under(model, usage);
        let handed = model.owned(usage).iter().copied();
        let handed = handed.filter(|&it| passed_in(model, it));
        let beside: Vec<String> = handed
            .filter_map(|it| model.effective_name(it).map(ident))
            .collect();
        let mut params: Vec<(String, String)> = Vec::new();
        let mut parameters: Vec<Parameter> = Vec::new();
        // what the usage says one of them is, Rust is told first
        let mut given = String::new();
        for &child in model.owned(usage) {
            if !passed_in(model, child) {
                continue;
            }
            let Some(param) = model.effective_name(child) else {
                continue;
            };
            let Some(ty) = self.parameter_type(child) else {
                return Err(format!(
                    "calc `{name}` -- parameter `{param}` has no Rust type"
                ));
            };
            match self.value_text(child) {
                Some(text) => {
                    let read = translate_to(
                        &text,
                        Some(&ty),
                        &units,
                        &|chain| self.through_fields(fields, self.unqualified(owner, chain)?),
                        &|name| self.callable(usage, name, &beside),
                    )
                    .ok_or_else(|| {
                        format!(
                            "calc `{name}` -- `{param}` is bound to `{}`, beyond the simple subset",
                            on_one_line(&text)
                        )
                    })?;
                    writeln!(given, "        let {}: {ty} = {};", ident(param), read.rust).unwrap();
                }
                None => params.push((param.to_string(), ty)),
            }
            parameters.push(Parameter {
                id: child,
                also: Vec::new(),
            });
        }

        let resolve = |chain: &str| {
            self.through_parameters(usage, &parameters, chain)
                .or_else(|| self.through_fields(fields, self.unqualified(owner, chain)?))
        };
        let returns = typed.and_then(|it| self.parameter_type(it));
        let translated = match &clause {
            Some(ValueClause::Text(text)) => {
                translate_to(text, returns.as_deref(), &units, &resolve, &|name| {
                    self.callable(usage, name, &beside)
                })
            }
            _ => None,
        };
        let inferred = || translated.as_ref().and_then(comes_to).map(str::to_string);
        let Some(returns) = returns.or_else(inferred) else {
            return Err(format!("calc `{name}` -- its result has no Rust type"));
        };
        let (body, unfit) = self.formula_body(&clause, translated, name, ident(name));

        let mut method = String::new();
        writeln!(method, "    /// SysML: `calc {name}`").unwrap();
        method.push_str(&self.unnamed_note(usage));
        if unfit {
            writeln!(
                method,
                "    /// The formula is beyond the simple subset; the body is left to write."
            )
            .unwrap();
        }
        if body.starts_with("todo!") {
            writeln!(method, "    #[allow(unused_variables)]").unwrap();
        }
        let arguments = params
            .iter()
            .map(|(param, ty)| format!(", {}: {ty}", ident(param)))
            .collect::<Vec<_>>()
            .join("");
        writeln!(
            method,
            "    pub fn {}(&self{arguments}) -> {returns} {{",
            ident(name)
        )
        .unwrap();
        method.push_str(&given);
        writeln!(method, "        {body}").unwrap();
        writeln!(method, "    }}").unwrap();
        Ok(method)
    }
    /// Whether the machine a `state` usage names declares a state to
    /// start in.
    pub(crate) fn state_starts(&self, usage: ElementId) -> bool {
        self.model
            .type_of(usage)
            .is_some_and(|def| !self.machine_states(def).is_empty())
    }
    /// A `state` usage of a part: the state its machine is in, as the
    /// generated enum, under the name the model gave the usage.
    pub(crate) fn state_field(&self, usage: ElementId) -> Option<(String, String)> {
        let def = self.model.type_of(usage)?;
        if self.shapes.get(&def) != Some(&Shape::StateMachine) || self.parallel(def) {
            return None;
        }
        let name = self.model.name(usage)?.to_string();
        Some((name, format!("{}State", type_ident(self.model.name(def)?))))
    }
    /// An action definition's body, compiled out of what the model says its
    /// parts are and how they are wired: the subactions in the order the
    /// successions and flows put them in, each called with what the flows
    /// and bindings feed it, and the result read off the flows into the
    /// definition's own `out` parameters.
    ///
    /// The control flow is the model's too. A `decide` becomes an `if` over
    /// the guards of the ways out of it, so that one branch runs and not
    /// every one; an `if` action an `if`, a `while` or `loop` action a loop;
    /// a `fork`, `join` or `merge` only orders what is around it, since one
    /// order its branches may run in is to run them one after another.
    ///
    /// It is all-or-nothing. A dataflow with a gap in it, or a construct
    /// past what this writes, is not written half-way; the trait method
    /// stays open and what stopped it is named, because a modeller who is
    /// one flow short should not have to guess which.
    fn action_body(&self, def: ElementId) -> Result<Body, String> {
        let model = self.model;
        let mut wiring = Wiring {
            def,
            steps: Vec::new(),
            into: HashMap::new(),
            fanout: HashMap::new(),
            remaining: HashMap::new(),
            scope_of: HashMap::new(),
            blocks: 0,
        };
        self.gather(def, &mut wiring)?;
        if wiring.steps.is_empty() {
            // a leaf behaviour is not a dataflow with a gap in it; there
            // was never anything here to perform, and saying so on every
            // one of them is noise
            return Err(String::new());
        }
        // a flow a general writes is of the step that stands in the place
        // of the one it names
        let steps: Vec<ElementId> = wiring.steps.iter().map(|&(usage, _)| usage).collect();
        let standing = |id: ElementId| stand_in(model, &steps, id);
        let mut flows: Vec<_> = std::mem::take(&mut wiring.into).into_iter().collect();
        flows.sort_unstable();
        wiring.into = flows
            .into_iter()
            .map(|((to, parameter), (from, out))| {
                ((to.map(standing), parameter), (standing(from), out))
            })
            .collect();
        for &source in wiring.into.values() {
            *wiring.fanout.entry(source).or_default() += 1;
        }
        // how many times each enclosing parameter is read
        for parameter in self.in_parameters(def) {
            if let Some(name) = parameter.name(model) {
                let count = self.readings_of(&wiring, name);
                wiring.remaining.insert(ident(name), count);
            }
        }

        let mut lines = self.sequence(def, &[], &mut wiring)?;

        // the result is whatever flows into the definition's own outs
        let mut results = Vec::new();
        for out in self.out_parameters(def) {
            let named = out.name(model).unwrap_or("?");
            let (source, parameter) = out
                .declared()
                .find_map(|it| wiring.into.get(&(None, it)).copied())
                .ok_or_else(|| format!("nothing produces `{named}`"))?;
            if wiring
                .scope_of
                .get(&source)
                .is_some_and(|at| !at.is_empty())
            {
                return Err(format!(
                    "`{named}` is produced only inside a branch or a loop, which leaves it \
                     unproduced on the way that does not run it"
                ));
            }
            let ty = self.type_of_parameter(&out).unwrap_or_default();
            results.push(
                self.read_out(source, parameter, &ty, &mut wiring.fanout, false)
                    .ok_or_else(|| format!("what flows into `{named}` is no result of its own"))?,
            );
        }
        match results.len() {
            0 => {}
            1 => lines.push(results.join("")),
            _ => lines.push(format!("({})", results.join(", "))),
        }

        let mut supertraits: Vec<String> = Vec::new();
        for &(_, performed) in &wiring.steps {
            if performed == def {
                // a behaviour made of itself is not a supertrait of
                // itself, and Rust reads that as a circle
                return Err("it is made of itself".to_string());
            }
            // and nor is one made of something made of it, however far
            // round: `A1: B1` with `B1: A1` is the same circle
            if self.performs_in_the_end(performed, def) {
                return Err(format!(
                    "it is made of itself, by way of `{}`",
                    model.name(performed).unwrap_or("?")
                ));
            }
            let name = type_ident(
                model
                    .name(performed)
                    .ok_or("a subaction performs something unnamed")?,
            );
            if !supertraits.contains(&name) {
                supertraits.push(name);
            }
        }
        Ok(Body { supertraits, lines })
    }
    /// Whether `from` performs `target`, itself or through what it is
    /// made of: every action usage it owns, at any depth, and the
    /// actions those perform in turn.
    fn performs_in_the_end(&self, from: ElementId, target: ElementId) -> bool {
        let model = self.model;
        let mut seen = HashSet::new();
        let mut waiting = vec![from];
        while let Some(def) = waiting.pop() {
            if !seen.insert(def) {
                continue;
            }
            waiting.extend(self.model_generals(def));
            let mut under = model.owned(def).to_vec();
            while let Some(child) = under.pop() {
                under.extend_from_slice(model.owned(child));
                let performed = model
                    .type_of(child)
                    .filter(|_| model.kind(child).is_a(ElementKind::ActionUsage));
                if let Some(performed) = performed {
                    if performed == target {
                        return true;
                    }
                    waiting.push(performed);
                }
            }
        }
        false
    }
    /// Every subaction and flow of a behaviour, into the bodies of its
    /// `if` and loop actions too -- or what stops it from being written,
    /// named, where it holds something no generated body performs.
    fn gather(&self, container: ElementId, wiring: &mut Wiring) -> Result<(), String> {
        let model = self.model;
        for child in self.within(container, wiring.def) {
            if model.direction(child).is_some() {
                continue;
            }
            let kind = model.kind(child);
            match kind {
                ElementKind::ActionUsage | ElementKind::PerformActionUsage => {
                    let named = model
                        .effective_name(child)
                        .ok_or("a subaction with no name")?;
                    if self
                        .made_of(child)
                        .iter()
                        .any(|&it| model.direction(it).is_none() && is_node(model.kind(it)))
                    {
                        return Err(format!("`{named}` has steps of its own"));
                    }
                    let performed = self
                        .performed(child)
                        .ok_or_else(|| format!("`{named}` performs nothing"))?;
                    if self.shapes.get(&performed) != Some(&Shape::Action) {
                        return Err(format!("`{named}` performs no generated action"));
                    }
                    wiring.steps.push((child, performed));
                }
                ElementKind::IfActionUsage | ElementKind::WhileLoopActionUsage => {
                    self.gather_clauses(child, wiring)?;
                }
                ElementKind::ForkNode
                | ElementKind::JoinNode
                | ElementKind::MergeNode
                | ElementKind::DecisionNode
                | ElementKind::TransitionUsage => {}
                _ if kind.is_a(ElementKind::FlowUsage) => {
                    let (from, to) = self
                        .end_chains(child)
                        .ok_or("a flow whose ends did not resolve")?;
                    let [source, out] = from.as_slice() else {
                        return Err("a flow that does not come out of a subaction".to_string());
                    };
                    // `subaction.parameter` arrives at that subaction;
                    // anything else names the definition's own parameter,
                    // which is where a result comes from
                    let target = if let [usage, parameter] = to.as_slice() {
                        (Some(*usage), *parameter)
                    } else {
                        (None, *to.last().expect("a resolved end has a segment"))
                    };
                    wiring.into.insert(target, (*source, *out));
                }
                _ if kind.is_a(ElementKind::SuccessionAsUsage) => {}
                _ if kind.is_a(ElementKind::ActionUsage) => {
                    return Err(format!(
                        "{} is {} -- no generated body performs one",
                        model
                            .name(child)
                            .map_or_else(|| "a step of it".to_string(), |n| format!("`{n}`")),
                        construct(kind)
                    ));
                }
                _ => {}
            }
        }
        Ok(())
    }
    /// [`Self::gather`] over the bodies of one `if` or loop action.
    fn gather_clauses(&self, structured: ElementId, wiring: &mut Wiring) -> Result<(), String> {
        for clause in clauses(self.model, structured) {
            if self.model.kind(clause) == ElementKind::IfActionUsage {
                // `else if`: the clause is an `if` of its own
                self.gather_clauses(clause, wiring)?;
            } else if self.model.kind(clause).is_a(ElementKind::ActionUsage) {
                self.gather(clause, wiring)?;
            }
        }
        Ok(())
    }
    /// What one body of the behaviour `def` is made of: what `def` inherits
    /// is as much of it as what it owns.
    fn within(&self, container: ElementId, def: ElementId) -> Vec<ElementId> {
        match container == def {
            true => self.made_of(def),
            false => self.model.owned(container).to_vec(),
        }
    }
    /// The statements one behaviour, or one body inside it, comes to: its
    /// steps and control nodes in the order its successions and flows
    /// allow. `scope` is the blocks the statements are written in,
    /// outermost first, each with whether it repeats.
    fn sequence(
        &self,
        container: ElementId,
        scope: &[(usize, bool)],
        wiring: &mut Wiring,
    ) -> Result<Vec<String>, String> {
        let model = self.model;
        let nodes: Vec<ElementId> = self
            .within(container, wiring.def)
            .into_iter()
            .filter(|&child| model.direction(child).is_none() && is_node(model.kind(child)))
            .collect();
        let edges = self.edges(container, &nodes, wiring)?;
        self.region(&nodes, &edges, scope, wiring)
    }
    /// The ways from one node of a behaviour to the next: its successions,
    /// guarded or not, and the flows, since what reads a result can only
    /// come after what produces it. Only those between two of `nodes`
    /// order anything here.
    fn edges(
        &self,
        container: ElementId,
        nodes: &[ElementId],
        wiring: &Wiring,
    ) -> Result<Vec<Edge>, String> {
        let model = self.model;
        let mut edges = Vec::new();
        for child in self.within(container, wiring.def) {
            let kind = model.kind(child);
            let (relates, guard) = if kind == ElementKind::TransitionUsage {
                // what a guarded succession relates it relates through the
                // succession it owns
                let relates = model
                    .owned(child)
                    .iter()
                    .copied()
                    .find(|&inner| model.kind(inner).is_a(ElementKind::SuccessionAsUsage))
                    .ok_or("a guarded succession whose ends did not resolve")?;
                let guard = match model.get(child, "guardExpression") {
                    Some(Value::RefList(guards)) => guards.first().copied(),
                    _ => None,
                };
                (relates, guard)
            } else if kind.is_a(ElementKind::SuccessionAsUsage) {
                (child, None)
            } else {
                continue;
            };
            let (from, to) = self
                .end_chains(relates)
                .ok_or("a succession whose ends did not resolve")?;
            // `end_chains` answers only for two ends that resolved, so
            // each has at least the one segment it resolved from
            let from = stand_in(
                model,
                nodes,
                *from.first().expect("a resolved end has a segment"),
            );
            let to = stand_in(
                model,
                nodes,
                *to.first().expect("a resolved end has a segment"),
            );
            let decides = model.kind(from) == ElementKind::DecisionNode;
            if guard.is_some() && !decides {
                return Err(format!(
                    "the succession out of `{}` is guarded, and a guard is honoured here \
                     only on the way out of a `decide`",
                    model.name(from).unwrap_or("?")
                ));
            }
            // where a `decide` can go says what it decides, so a way out
            // of it to `done` counts for as much as one to a step
            let leads = nodes.contains(&to) || decides && of_every_action(model, to, "done");
            if decides && !leads {
                return Err(format!(
                    "a `decide` leads to `{}`, which is no step beside it",
                    model.name(to).unwrap_or("?")
                ));
            }
            if !nodes.contains(&from) || !leads {
                continue;
            }
            edges.push(Edge {
                from,
                to,
                guard,
                flows: false,
            });
        }
        for (&(consumer, _), &(source, _)) in &wiring.into {
            if let Some(consumer) = consumer {
                if nodes.contains(&source) && nodes.contains(&consumer) {
                    edges.push(Edge {
                        from: source,
                        to: consumer,
                        guard: None,
                        flows: true,
                    });
                }
            }
        }
        // the flows came out of a map; what is written must not depend
        // on the order it hands them back in
        edges.sort_by_key(|edge| (edge.from, edge.to, edge.flows));
        edges.dedup_by_key(|edge| (edge.from, edge.to, edge.flows, edge.guard));
        Ok(edges)
    }
    /// The statements a set of nodes comes to, in an order the edges
    /// between them allow.
    fn region(
        &self,
        nodes: &[ElementId],
        edges: &[Edge],
        scope: &[(usize, bool)],
        wiring: &mut Wiring,
    ) -> Result<Vec<String>, String> {
        let model = self.model;
        let mut after: HashMap<ElementId, Vec<ElementId>> = HashMap::new();
        for edge in edges {
            if nodes.contains(&edge.from) && nodes.contains(&edge.to) {
                after.entry(edge.from).or_default().push(edge.to);
            }
        }
        let order =
            ordered(nodes, &after).ok_or("its subactions follow one another in a circle")?;
        let mut done: HashSet<ElementId> = HashSet::new();
        let mut lines = Vec::new();
        for node in order {
            if !done.insert(node) {
                continue;
            }
            match model.kind(node) {
                ElementKind::ActionUsage | ElementKind::PerformActionUsage => {
                    lines.push(self.call(node, scope, wiring)?);
                }
                ElementKind::DecisionNode => {
                    lines.extend(self.decision(node, nodes, edges, scope, wiring, &mut done)?);
                }
                ElementKind::IfActionUsage => {
                    lines.extend(self.if_action(node, scope, wiring)?);
                }
                ElementKind::WhileLoopActionUsage => {
                    lines.extend(self.loop_action(node, scope, wiring)?);
                }
                // a fork, a join or a merge orders what is around it and
                // does nothing of its own
                _ => {}
            }
        }
        Ok(lines)
    }
    /// One subaction, called with what feeds it.
    fn call(
        &self,
        usage: ElementId,
        scope: &[(usize, bool)],
        wiring: &mut Wiring,
    ) -> Result<String, String> {
        let model = self.model;
        let performed = wiring
            .steps
            .iter()
            .find(|&&(u, _)| u == usage)
            .map(|&(_, performed)| performed)
            .expect("gathered before it is called");
        let mine = model.effective_name(usage).unwrap_or("?");
        wiring.scope_of.insert(usage, scope.to_vec());
        let mut arguments = Vec::new();
        for (parameter, bound) in self.handed(usage, performed) {
            let named = parameter.name(model).unwrap_or("?");
            let from = parameter
                .declared()
                .chain(bound)
                .find_map(|it| wiring.into.get(&(Some(usage), it)).copied());
            // what a step inside a loop reads from outside it is read
            // again on every pass, so it cannot be taken on the first
            let repeats = match from {
                Some((source, _)) => {
                    let source_name = model.effective_name(source).unwrap_or("?");
                    let Some(at) = wiring.scope_of.get(&source) else {
                        return Err(format!(
                            "`{mine}.{named}` reads what `{source_name}` produces, which \
                             nothing runs before it"
                        ));
                    };
                    if !scope.starts_with(at) {
                        return Err(format!(
                            "`{mine}.{named}` reads what `{source_name}` produces only inside \
                             a branch or a loop `{mine}` is not in"
                        ));
                    }
                    scope[at.len()..].iter().any(|&(_, repeats)| repeats)
                }
                None => scope.iter().any(|&(_, repeats)| repeats),
            };
            let shown = format!("`{mine}.{named}`");
            let ty = self
                .type_of_parameter(&parameter)
                .ok_or_else(|| format!("{shown} has no Rust type"))?;
            arguments.push(match from {
                Some((source, out)) => self
                    .read_out(source, out, &ty, &mut wiring.fanout, repeats)
                    .ok_or_else(|| format!("{shown} cannot be what flows into it"))?,
                None => {
                    let text = bound.and_then(|it| self.value_text(it));
                    let text = text.ok_or_else(|| format!("nothing feeds {shown}"))?;
                    self.fed_by(usage, &text, &ty, wiring, repeats)
                        .ok_or_else(|| {
                            format!(
                                "{shown} is bound to `{}`, past what this generator translates",
                                on_one_line(&text)
                            )
                        })?
                }
            });
        }
        Ok(format!(
            "let {} = self.{}({});",
            ident(mine),
            ident(model.name(performed).unwrap_or("?")),
            arguments.join(", ")
        ))
    }
    /// A `decide` as an `if` over the guards of the ways out of it, each
    /// way running what only it leads to, up to a `merge`.
    fn decision(
        &self,
        node: ElementId,
        nodes: &[ElementId],
        every: &[Edge],
        scope: &[(usize, bool)],
        wiring: &mut Wiring,
        done: &mut HashSet<ElementId>,
    ) -> Result<Vec<String>, String> {
        let model = self.model;
        let named = model.name(node).unwrap_or("?");
        // a flow orders what reads after what it reads, and says nothing
        // of which way a decision goes
        let edges: Vec<&Edge> = every.iter().filter(|edge| !edge.flows).collect();
        let ways: Vec<&Edge> = edges
            .iter()
            .copied()
            .filter(|edge| edge.from == node)
            .collect();
        // the guarded ways first, in the order the model wrote them, and
        // the one with no guard -- the `else` -- last
        let mut guarded: Vec<&Edge> = ways.iter().copied().filter(|w| w.guard.is_some()).collect();
        guarded.sort_by_key(|way| way.guard);
        let otherwise: Vec<&Edge> = ways.iter().copied().filter(|w| w.guard.is_none()).collect();
        if otherwise.len() > 1 {
            return Err(format!(
                "`{named}` has more than one way out with no guard, and a decision takes one"
            ));
        }
        let mut claimed: HashSet<ElementId> = HashSet::new();
        let mut branches: Vec<(Option<String>, Vec<ElementId>)> = Vec::new();
        let mut arrives: Vec<Vec<ElementId>> = Vec::new();
        for way in guarded.iter().chain(&otherwise) {
            // what only this way leads to, up to where the ways merge --
            // and past a `merge` that only this way arrives at
            let mut reached: Vec<ElementId> = Vec::new();
            let mut merges: Vec<ElementId> = Vec::new();
            let mut stack = vec![way.to];
            while let Some(at) = stack.pop() {
                let ended = of_every_action(model, at, "done");
                if !ended && !reached.contains(&at) && !merges.contains(&at) {
                    if model.kind(at) == ElementKind::MergeNode {
                        merges.push(at);
                    } else {
                        reached.push(at);
                        stack.extend(edges.iter().filter(|e| e.from == at).map(|e| e.to));
                    }
                }
                let mine = merges.iter().position(|&merge| {
                    let mut arriving = edges.iter().filter(|e| e.to == merge);
                    arriving.all(|e| reached.contains(&e.from) || std::ptr::eq(*e, *way))
                });
                if let Some(merge) = mine.map(|at| merges.remove(at)) {
                    reached.push(merge);
                    stack.extend(edges.iter().filter(|e| e.from == merge).map(|e| e.to));
                }
            }
            merges.sort_unstable();
            arrives.push(merges);
            for &at in &reached {
                let joins = edges
                    .iter()
                    .filter(|e| e.to == at)
                    .any(|e| e.from != node && !reached.contains(&e.from));
                if joins || !claimed.insert(at) || done.contains(&at) {
                    return Err(format!(
                        "the ways out of `{named}` meet again other than at a `merge`, \
                         at `{}`",
                        model.name(at).unwrap_or("?")
                    ));
                }
            }
            let condition = match way.guard {
                Some(guard) => Some(self.condition(guard, wiring)?),
                None => None,
            };
            let mut ordered_region: Vec<ElementId> = nodes
                .iter()
                .copied()
                .filter(|n| reached.contains(n))
                .collect();
            ordered_region.dedup();
            branches.push((condition, ordered_region));
        }
        // What comes after a `merge` is written once, after the whole of
        // the `if`, and so runs whichever way was taken. A way that ends
        // before it -- at `done`, or at nothing -- does not lead there.
        let goes_on = |merge: &ElementId| {
            let mut after = edges.iter().filter(|e| e.from == *merge);
            after.any(|e| !of_every_action(model, e.to, "done"))
        };
        if arrives.windows(2).any(|two| two[0] != two[1]) && arrives.iter().flatten().any(goes_on) {
            return Err(format!(
                "the ways out of `{named}` do not all arrive at one `merge`, and what comes \
                 after it runs on some of them only"
            ));
        }
        let mut lines = Vec::new();
        for (at, (condition, region)) in branches.iter().enumerate() {
            // an `else` that only ends is no `else`
            if condition.is_none() && region.is_empty() {
                continue;
            }
            done.extend(region.iter().copied());
            let mut inner = scope.to_vec();
            wiring.blocks += 1;
            inner.push((wiring.blocks, false));
            let body = self.region(region, every, &inner, wiring)?;
            let opening = match (at, condition) {
                (0, Some(condition)) => format!("if {condition} {{"),
                (_, Some(condition)) => format!("}} else if {condition} {{"),
                // nothing but an `else`: the one way there is, always
                (0, None) => "{".to_string(),
                (_, None) => "} else {".to_string(),
            };
            lines.push(opening);
            lines.extend(body.into_iter().map(|line| format!("    {line}")));
        }
        if !lines.is_empty() {
            lines.push("}".to_string());
        }
        Ok(lines)
    }
    /// An `if` action as an `if`, its `else` -- a body or another `if` --
    /// as an `else`.
    fn if_action(
        &self,
        node: ElementId,
        scope: &[(usize, bool)],
        wiring: &mut Wiring,
    ) -> Result<Vec<String>, String> {
        let model = self.model;
        let clauses = clauses(model, node);
        let [condition, then, rest @ ..] = clauses.as_slice() else {
            return Err("an `if` with no condition or no body".to_string());
        };
        let condition = self.condition(*condition, wiring)?;
        let mut lines = vec![format!("if {condition} {{")];
        lines.extend(self.block(*then, scope, false, wiring)?);
        match rest {
            [] => {}
            [otherwise] if model.kind(*otherwise) == ElementKind::IfActionUsage => {
                let nested = self.if_action(*otherwise, scope, wiring)?;
                lines.push(format!("}} else {}", nested[0]));
                lines.extend(nested[1..nested.len() - 1].iter().cloned());
            }
            [otherwise] => {
                lines.push("} else {".to_string());
                lines.extend(self.block(*otherwise, scope, false, wiring)?);
            }
            _ => return Err("an `if` with more than one `else`".to_string()),
        }
        lines.push("}".to_string());
        Ok(lines)
    }
    /// A `while` action as a `while`, a `loop` as a `loop`, and an `until`
    /// as the `break` at the end of the body.
    fn loop_action(
        &self,
        node: ElementId,
        scope: &[(usize, bool)],
        wiring: &mut Wiring,
    ) -> Result<Vec<String>, String> {
        let model = self.model;
        let clauses = clauses(model, node);
        let [condition, body, rest @ ..] = clauses.as_slice() else {
            return Err("a loop with no body".to_string());
        };
        // `loop` writes no condition, and the model holds an empty
        // parameter where `while` holds one
        let mut lines = vec![if model.kind(*condition).is_a(ElementKind::Expression) {
            format!("while {} {{", self.condition(*condition, wiring)?)
        } else {
            "loop {".to_string()
        }];
        lines.extend(self.block(*body, scope, true, wiring)?);
        match rest {
            [] => {}
            [until] if model.kind(*until).is_a(ElementKind::Expression) => {
                lines.push(format!("    if {} {{", self.condition(*until, wiring)?));
                lines.push("        break;".to_string());
                lines.push("    }".to_string());
            }
            _ => return Err("a loop whose `until` is no expression".to_string()),
        }
        lines.push("}".to_string());
        Ok(lines)
    }
    /// The statements of one body of an `if` or a loop, indented into it.
    fn block(
        &self,
        body: ElementId,
        scope: &[(usize, bool)],
        repeats: bool,
        wiring: &mut Wiring,
    ) -> Result<Vec<String>, String> {
        let mut inner = scope.to_vec();
        wiring.blocks += 1;
        inner.push((wiring.blocks, repeats));
        Ok(self
            .sequence(body, &inner, wiring)?
            .into_iter()
            .map(|line| format!("    {line}"))
            .collect())
    }
    /// A guard or a condition of a behaviour as the Rust `bool` it is,
    /// over the behaviour's own `in` parameters -- or why it is not one.
    fn condition(&self, expression: ElementId, wiring: &Wiring) -> Result<String, String> {
        let model = self.model;
        let text = expression_text(model, expression)
            .ok_or("a condition the model holds no text for".to_string())?;
        let parameters = self.in_parameters(wiring.def);
        // what is read to decide is still there to be done with
        let resolve = |chain: &str| {
            let reached = self.through_parameters(wiring.def, &parameters, chain)?;
            Some(lent(reached))
        };
        let beside = self.beside(wiring);
        translate_to(
            &text,
            Some("bool"),
            &crate::quantity::units_under(model, expression),
            &resolve,
            &|name| self.callable(expression, name, &beside),
        )
        .filter(|translated| translated.boolean)
        .map(|translated| translated.rust)
        .ok_or_else(|| {
            format!(
                "the condition `{}` is past what this generator translates into a `bool`",
                text.trim()
            )
        })
    }
    /// What a body knows by a name of its own, as Rust spells it: the
    /// parameters, and what each step produces.
    fn beside(&self, wiring: &Wiring) -> Vec<String> {
        let model = self.model;
        self.in_parameters(wiring.def)
            .iter()
            .filter_map(|it| it.name(model))
            .chain(
                wiring
                    .steps
                    .iter()
                    .filter_map(|&(it, _)| model.effective_name(it)),
            )
            .map(ident)
            .collect()
    }
    /// What the text a usage binds a parameter of type `ty` to comes to.
    /// `repeats` says the call is read again on every pass of a loop the
    /// value comes from outside of, so whatever is not a copy is cloned
    /// rather than taken -- as is a parameter something further on reads,
    /// unless every call copies it anyway.
    fn fed_by(
        &self,
        usage: ElementId,
        text: &str,
        ty: &str,
        wiring: &mut Wiring,
        repeats: bool,
    ) -> Option<String> {
        let model = self.model;
        let parameters = self.in_parameters(wiring.def);
        let mut kept: Vec<String> = Vec::new();
        for name in parameters.iter().filter_map(|it| it.name(model)) {
            if mentions(text, name) {
                let left = wiring.remaining.entry(ident(name)).or_insert(0);
                *left = left.saturating_sub(1);
                if *left > 0 || repeats {
                    kept.push(ident(name));
                }
            }
        }
        let resolve = |chain: &str| {
            let reached = self.through_parameters(wiring.def, &parameters, chain)?;
            let leading = reached.rust.split('.').next().unwrap_or_default();
            Some(match kept.iter().any(|it| it == leading) {
                true => lent(reached),
                false => reached,
            })
        };
        let beside = self.beside(wiring);
        let units = crate::quantity::units_under(model, usage);
        translate_to(text, Some(ty), &units, &resolve, &|name| {
            self.callable(usage, name, &beside)
        })
        .map(|it| it.rust)
    }
    /// How many times a behaviour reads one of its parameters: where a
    /// step is handed something said of it, and where a guard or a
    /// condition asks after it.
    fn readings_of(&self, wiring: &Wiring, name: &str) -> usize {
        let model = self.model;
        let handed = wiring.steps.iter().flat_map(|&(usage, performed)| {
            let handed = self.handed(usage, performed).into_iter();
            handed.filter_map(|(_, bound)| self.value_text(bound?))
        });
        let asked = self
            .machine_levels(wiring.def)
            .into_iter()
            .flat_map(|level| model.descendants(level))
            .filter(|&it| {
                let decides = model.owner(it).map(|owner| model.kind(owner));
                model.kind(it).is_a(ElementKind::Expression)
                    && decides.is_some_and(|kind| {
                        kind == ElementKind::TransitionUsage
                            || kind == ElementKind::IfActionUsage
                            || kind == ElementKind::WhileLoopActionUsage
                    })
            })
            .filter_map(|it| expression_text(model, it));
        handed
            .chain(asked)
            .filter(|text| mentions(text, name))
            .count()
    }
    /// One `out` of an earlier subaction: the call answered with a tuple
    /// where its definition declares several, in declaration order.
    fn read_out(
        &self,
        source: ElementId,
        parameter: ElementId,
        ty: &str,
        fanout: &mut HashMap<(ElementId, ElementId), usize>,
        repeats: bool,
    ) -> Option<String> {
        let model = self.model;
        let outs = self.out_parameters(self.performed(source)?);
        // A flow comes out of what it names, so where the end resolved to
        // an `in` of the same name -- which an action that transforms its
        // input has -- the `out` is what was meant.
        let mut declaring = outs.iter();
        let at = declaring
            .position(|out| out.declared().any(|it| it == parameter))
            .or_else(|| {
                let named = model.effective_name(parameter)?;
                outs.iter().position(|out| out.name(model) == Some(named))
            });
        let named = ident(model.effective_name(source)?);
        let (out, read) = match outs.as_slice() {
            // a flow comes out of an `out`, so there is at least one
            [only] => (only, named),
            _ => (outs.get(at?)?, format!("{named}.{}", at?)),
        };
        // one output feeding two consumers is read by clone until the
        // last of them, which may take it -- and a scalar is copied by
        // every call anyway
        let field = out.declared().find_map(|it| self.held_by(it))?;
        let left = fanout.entry((source, parameter)).or_insert(0);
        *left = left.saturating_sub(1);
        let again = *left > 0 || repeats;
        let mut reached = self.along(field, read, std::iter::empty(), again)?;
        match reached.held {
            expr::Held::Lent(expr::Clonable(false)) => return None,
            expr::Held::Lent(_) => reached.rust = format!("{}.clone()", reached.rust),
            _ => {}
        }
        expr::handed(reached, ty)
    }
    /// The two ends of a connector, each as the chain its operand
    /// resolved to: `wash.washedState` is `[wash, washedState]`, and a
    /// bare `weights` is `[weights]`. The final target alone cannot say
    /// which subaction an end belongs to, which is exactly what wiring a
    /// dataflow needs to know.
    fn end_chains(&self, usage: ElementId) -> Option<(Vec<ElementId>, Vec<ElementId>)> {
        let chains: Vec<Vec<ElementId>> = self
            .model
            .owned(usage)
            .iter()
            // an event of a message stands where a flow has an end
            .filter(|&&child| sysml_model::relates_through(self.model, child))
            .map(|&child| sysml_model::end_reaches(self.model, child))
            .filter(|chain| !chain.is_empty())
            .collect();
        match chains.as_slice() {
            [from, to] => Some((from.clone(), to.clone())),
            _ => None,
        }
    }
    /// The two ends of a succession or a flow, as the model resolved
    /// them -- `relatedFeature` is where the semantics pass records what
    /// the operands of `first ... then ...` and `flow ... to ...` point
    /// at.
    pub(crate) fn ends_of(&self, usage: ElementId) -> Option<String> {
        let ends = self.model.related_feature(usage);
        let named: Vec<&str> = ends
            .iter()
            .filter_map(|&end| self.model.name(end))
            .collect();
        (named.len() == 2).then(|| format!("`{}` -> `{}`", named[0], named[1]))
    }
    /// What an action definition's `out` parameters make of its result:
    /// nothing, the one type, or a tuple of them. An `inout` is one of
    /// them, as the caller gets it back.
    pub(crate) fn action_result(&self, def: ElementId) -> Option<String> {
        let mut outputs = Vec::new();
        for out in self.out_parameters(def) {
            outputs.push(self.type_of_parameter(&out)?);
        }
        Some(match outputs.len() {
            0 => "()".to_string(),
            1 => outputs.join(""),
            _ => format!("({})", outputs.join(", ")),
        })
    }
    /// An `action def` as a trait with one method: `in` parameters become
    /// its arguments and `out` parameters its result -- a tuple where
    /// there are several -- and an `inout` is both. A behaviour assembled from subactions, flows
    /// and successions is not something this generator can write, so it
    /// asks for it the way it asks for an abstract calculation.
    pub(crate) fn action(&self, def: ElementId, out: &mut String) {
        let model = self.model;
        let spelled = model.name(def).expect("collected named");
        let name = type_ident(spelled);
        let mut inputs: Vec<String> = Vec::new();
        for parameter in self.in_parameters(def) {
            let param = parameter.name(model).unwrap_or_default();
            let Some(ty) = self.type_of_parameter(&parameter) else {
                self.open(
                    OpenKind::Skipped,
                    name.clone(),
                    None,
                    format!("parameter `{param}` has no Rust type"),
                );
                writeln!(
                    out,
                    "\n// not generated: action def `{name}` -- parameter `{param}` has no \
                     Rust type"
                )
                .unwrap();
                return;
            };
            inputs.push(format!("{}: {ty}", ident(param)));
        }
        let Some(returns) = self.action_result(def) else {
            self.open(
                OpenKind::Skipped,
                name.clone(),
                None,
                "a result of it has no Rust type",
            );
            writeln!(
                out,
                "\n// not generated: action def `{name}` -- a result of it has no Rust type"
            )
            .unwrap();
            return;
        };
        let signature = std::iter::once("&mut self".to_string())
            .chain(inputs)
            .collect::<Vec<_>>()
            .join(", ");

        writeln!(out).unwrap();
        if let Some(doc) = documentation(model, def) {
            doc_comment(&doc, "", out);
        }
        writeln!(out, "/// SysML: `action def {name}`").unwrap();
        writeln!(
            out,
            "/// The model names this behaviour without saying how it runs; \
             the implementation is yours."
        )
        .unwrap();
        // What the model does say is what the behaviour is made of. The
        // generator cannot compile a dataflow into a body, but it can
        // hand the implementor the model's own account of one instead of
        // making them go and read it.
        for step in self.decomposition(def) {
            writeln!(out, "/// {step}").unwrap();
        }
        // Where the model wired its parts up completely, that wiring is
        // the body: the implementation owes the parts, not the whole.
        let body = self.action_body(def);
        if let Err(why) = &body {
            if !why.is_empty() {
                writeln!(out, "/// Not performed here: {why}.").unwrap();
            }
        }
        let supertraits = body
            .as_ref()
            .ok()
            .filter(|body| !body.supertraits.is_empty())
            .map(|body| format!(": {}", body.supertraits.join(" + ")))
            .unwrap_or_default();
        self.open(
            OpenKind::Trait,
            self.model.name(def).unwrap_or(&name),
            Some(name.clone()),
            match &body {
                Ok(_) => "the model wired its parts up, so the parts are what is owed",
                Err(_) => "the model names the behaviour without saying how it runs",
            },
        );
        writeln!(out, "pub trait {name}{supertraits} {{").unwrap();
        match &body {
            Ok(body) => {
                writeln!(
                    out,
                    "    fn {}({signature}){} {{",
                    ident(spelled),
                    returns_clause(&returns)
                )
                .unwrap();
                for line in &body.lines {
                    writeln!(out, "        {line}").unwrap();
                }
                writeln!(out, "    }}").unwrap();
            }
            Err(_) => writeln!(
                out,
                "    fn {}({signature}){};",
                ident(spelled),
                returns_clause(&returns)
            )
            .unwrap(),
        }
        writeln!(out, "}}").unwrap();
    }
    /// A `calc` usage typed by a calculation definition, as a method that
    /// performs it: the parameters the usage bound are read off the part,
    /// the rest stay arguments of the method, and the calculation itself
    /// is called outright where the definition had a formula, or arrives
    /// as an implementation of the trait an `abstract` one generated.
    fn calc_delegation(
        &self,
        usage: ElementId,
        def: ElementId,
        fields: &[Field],
    ) -> Result<String, String> {
        let model = self.model;
        let name = &self.member_name(usage).expect("named, or it was skipped");
        let def_name = type_ident(model.name(def).expect("collected named"));
        let of = |parameter: &Parameter| {
            let param = parameter.name(model).unwrap_or_default();
            format!("parameter `{param}` of `{def_name}`")
        };
        let returns = self.formula(def).map_err(|_| {
            let parameters = self.in_parameters(def);
            let mut untyped = parameters
                .iter()
                .filter(|it| self.type_of_parameter(it).is_none());
            let what = untyped
                .next()
                .map_or(format!("the result of `{def_name}`"), of);
            format!("calc `{name}` -- {what} has no Rust type")
        });
        let returns = returns?.returns;
        // an abstract definition generated a trait, so the caller brings
        // the implementation along; a concrete one generated a function
        let performer = model.is_abstract(def);
        self.delegation(usage, def, fields, "calc", &returns, performer, "&")
    }
    /// The body common to every performance of a definition: pair each of
    /// the definition's `in` parameters with what the usage bound it to,
    /// leave the rest for the caller, and write the method around them.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn delegation(
        &self,
        usage: ElementId,
        def: ElementId,
        fields: &[Field],
        label: &str,
        returns: &str,
        performer: bool,
        provider_ref: &str,
    ) -> Result<String, String> {
        let model = self.model;
        let name = &self.member_name(usage).expect("named, or it was skipped");
        let spelled = model.name(def).expect("collected named");
        let def_name = type_ident(spelled);
        let owner = model.owner(usage).unwrap_or(usage);
        let resolve = |chain: &str| self.through_fields(fields, self.unqualified(owner, chain)?);
        let units = crate::quantity::units_under(model, usage);

        let mut params: Vec<(String, String)> = Vec::new();
        let mut arguments: Vec<String> = Vec::new();
        let handed = self.handed(usage, def);
        let beside: Vec<String> = handed
            .iter()
            .filter_map(|(it, _)| it.name(model).map(ident))
            .collect();
        for (parameter, bound) in &handed {
            let param = parameter.name(model).unwrap_or_default();
            let Some(ty) = self.type_of_parameter(parameter) else {
                return Err(format!(
                    "{label} `{name}` -- parameter `{param}` of `{def_name}` has no Rust type"
                ));
            };
            // whatever the usage did not bind, the caller still owes
            let Some(text) = bound.and_then(|it| self.value_text(it)) else {
                arguments.push(ident(param));
                params.push((param.to_string(), ty));
                continue;
            };
            // A parameter bound to a feature of the very part that owns it
            // has to be spelled `Part::feature`, since the bare name would
            // be the parameter itself. What Rust reads is the feature.
            let read = translate_to(&text, Some(&ty), &units, &resolve, &|name| {
                self.callable(usage, name, &beside)
            });
            let Some(read) = read else {
                let kept = resolve(text.trim())
                    .is_some_and(|it| it.held == expr::Held::Lent(expr::Clonable(false)));
                return Err(match kept {
                    true => format!(
                        "{label} `{name}` -- `{param}` is read off the part, and `{ty}` cannot be \
                         cloned into the call"
                    ),
                    false => format!(
                        "{label} `{name}` -- `{param}` is bound to `{}`, beyond the simple subset",
                        on_one_line(&text)
                    ),
                });
            };
            arguments.push(read.rust);
        }

        let provider = if params.iter().any(|(param, _)| param == "with") {
            "with_"
        } else {
            "with"
        };
        let mut signature = String::from("&self");
        if performer {
            write!(signature, ", {provider}: {provider_ref}impl {def_name}").unwrap();
        }
        for (param, ty) in &params {
            write!(signature, ", {}: {ty}", ident(param)).unwrap();
        }
        let arguments = arguments.join(", ");
        let call = if performer {
            format!("{provider}.{}({arguments})", ident(spelled))
        } else if params
            .iter()
            .any(|(param, _)| ident(param) == ident(spelled))
        {
            // a parameter called what the function is hides it
            format!("self::{}({arguments})", ident(spelled))
        } else {
            format!("{}({arguments})", ident(spelled))
        };
        let call = match label {
            "assert not" => format!("!{call}"),
            _ => call,
        };

        let mut method = String::new();
        writeln!(method, "    /// SysML: `{label} {name} : {def_name}`").unwrap();
        method.push_str(&self.unnamed_note(usage));
        writeln!(
            method,
            "    pub fn {}({signature}){} {{",
            ident(name),
            returns_clause(returns)
        )
        .unwrap();
        writeln!(method, "        {call}").unwrap();
        writeln!(method, "    }}").unwrap();
        Ok(method)
    }
}

/// What a calculation is handed and comes to.
pub(crate) struct Formula {
    /// Its parameters and their Rust types.
    params: Vec<(String, String)>,
    /// What the model writes of it.
    clause: Option<ValueClause>,
    /// That, where Rust can spell it.
    translated: Option<expr::Translated>,
    /// The Rust type of what it comes to.
    pub returns: String,
}

/// What an action body is being compiled from, and what has been written
/// of it so far.
struct Wiring {
    /// The definition whose body this is.
    def: ElementId,
    /// Every subaction, nested ones too, and what it performs.
    steps: Vec<(ElementId, ElementId)>,
    /// Every flow, by the (subaction, parameter) it arrives at.
    into: HashMap<(Option<ElementId>, ElementId), (ElementId, ElementId)>,
    /// How many reads each output has left.
    fanout: HashMap<(ElementId, ElementId), usize>,
    /// How many subactions each enclosing parameter is still fed to.
    remaining: HashMap<String, usize>,
    /// The blocks each written subaction sits in, outermost first, each
    /// with whether it repeats: what it produces is in Rust's scope only
    /// inside them.
    scope_of: HashMap<ElementId, Vec<(usize, bool)>>,
    /// Blocks opened so far, to tell them apart.
    blocks: usize,
}

/// The Rust type an expression comes to, where what is done in it says.
fn comes_to(translated: &expr::Translated) -> Option<&'static str> {
    match translated.number {
        _ if translated.boolean => Some("bool"),
        expr::Number::Real => Some("f64"),
        expr::Number::Whole => Some("i64"),
        expr::Number::Natural => Some("u64"),
        _ => None,
    }
}

/// What is read without being taken.
fn lent(reached: expr::Reference) -> expr::Reference {
    let held = match reached.held {
        expr::Held::Owned(clonable) => expr::Held::Lent(clonable),
        held => held,
    };
    expr::Reference { held, ..reached }
}

/// Whether the text of an expression says `name`.
fn mentions(text: &str, name: &str) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    match name.chars().all(word) {
        true => text.split(|ch| !word(ch)).any(|it| it == name),
        false => text.contains(name),
    }
}

/// Which of `nodes` stands where `id` does: itself, or what redefines it.
fn stand_in(model: &Model, nodes: &[ElementId], id: ElementId) -> ElementId {
    let mut nodes = nodes.iter().copied();
    nodes.find(|&it| redefines(model, it, id)).unwrap_or(id)
}

/// One way from a node of a behaviour to the next.
struct Edge {
    from: ElementId,
    to: ElementId,
    /// The guard on it, where it is a guarded succession.
    guard: Option<ElementId>,
    /// Whether it is a flow, which orders but does not branch.
    flows: bool,
}

/// What can stand in a behaviour's order: a subaction, a control node, or
/// an `if` or loop action.
fn is_node(kind: ElementKind) -> bool {
    matches!(
        kind,
        ElementKind::ActionUsage
            | ElementKind::PerformActionUsage
            | ElementKind::ForkNode
            | ElementKind::JoinNode
            | ElementKind::MergeNode
            | ElementKind::DecisionNode
            | ElementKind::IfActionUsage
            | ElementKind::WhileLoopActionUsage
    )
}

/// The clauses of an `if` or loop action, in the order the model holds
/// them: the condition, the body, and the `else` or the `until`.
fn clauses(model: &Model, structured: ElementId) -> Vec<ElementId> {
    model
        .owned(structured)
        .iter()
        .copied()
        .filter(|&child| model.direction(child) == Some("in"))
        .collect()
}

/// A step of a behaviour no generated body performs, as a reader would
/// call it.
fn construct(kind: ElementKind) -> String {
    match kind {
        ElementKind::SendActionUsage => "a `send`".to_string(),
        ElementKind::AcceptActionUsage => "an `accept`".to_string(),
        ElementKind::AssignmentActionUsage => "an assignment".to_string(),
        ElementKind::ForLoopActionUsage => "a `for` loop".to_string(),
        ElementKind::TerminateActionUsage => "a `terminate`".to_string(),
        other => format!("a {other:?}"),
    }
}
