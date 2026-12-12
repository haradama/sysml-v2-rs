//! The sequence view: who takes part in an interaction, and what passes
//! between them in what order.
//!
//! `sequence-view = (sq-graphical-element)*`, drawn as the standard has
//! it: a head node per participant across the top, a dashed lifeline
//! hanging from each, and one arrow per message or succession between
//! them, in the order the model says they happen.

use crate::Shown as _;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

use sysml_model::{ElementId, ElementKind, Model};

use crate::graph::{
    assembled_from, connector_label, connector_relation, keyword, nesting_owners, Relation,
};
use crate::svg::{document, escape, markers};
use crate::Style;

/// One participant, drawn as a head node with a lifeline under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lifeline {
    /// The feature the lifeline stands for -- the last of the chain that
    /// leads to the event, so `vehicle.cruiseController.sent` belongs to
    /// `cruiseController`.
    pub id: ElementId,
    /// SysML keyword shown in guillemets, e.g. `part`.
    pub keyword: String,
    /// The chain as it was written: `vehicle.cruiseController`.
    pub name: String,
}

impl Lifeline {
    /// The head node's label, as it appears in the drawing.
    pub fn label(&self) -> String {
        format!("\u{ab}{}\u{bb} {}", self.keyword, self.name)
    }
}

/// One thing that passes between two lifelines, in the order the model
/// says it happens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moment {
    /// Indices into [`Sequence::lifelines`].
    pub from: usize,
    /// Index into [`Sequence::lifelines`] of the one it reaches.
    pub to: usize,
    /// What the standard writes on the arrow: a message's payload, or a
    /// succession's name.
    pub label: Option<String>,
    /// `sq-succession` is drawn dashed where a `message` is not.
    pub dashed: bool,
}

/// The participants of one interaction and what passes between them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sequence {
    /// One lifeline per occurrence taking part, left to right.
    pub lifelines: Vec<Lifeline>,
    /// What passes between them, in the order it happens.
    pub moments: Vec<Moment>,
}

/// Read the interaction one definition declares.
///
/// A message names the event at each end by the chain that reaches it
/// (`vehicle.cruiseController.setSpeedReceived`); the participant is that
/// chain without its last step, which is what a lifeline stands for.
///
/// An interaction that specializes another carries on the exchange it
/// inherits, so the messages are read off the same owners the
/// interconnection view is assembled from -- the most general first,
/// since what a subtype adds comes after the exchange it carries on.
///
/// The order the arrows are drawn in is the order the model says they
/// happen: `first m1 then m2` puts `m1` above `m2` wherever the two were
/// written, and so does a succession between the events they reach, in the
/// interaction or in a participant (`part user { event occurrence sent;
/// then event occurrence got; }`) and by way of as many events as it takes.
/// What no succession orders stays in the order it was declared.
pub fn sequence_view(model: &Model, definition: ElementId) -> Sequence {
    let members = assembled_from(model, definition);
    let mut owners = nesting_owners(model, definition);
    owners.reverse();
    let general_first: Vec<ElementId> = owners
        .into_iter()
        .flat_map(|owner| model.owned(owner).iter().copied())
        .collect();
    let mut arrows: Vec<Arrow> = Vec::new();
    let mut orderings: Vec<(Step, Step)> = Vec::new();
    for &child in &general_first {
        // `sq-graphical-relationship = message | sq-succession`, and both
        // reach an event: `first m1 then m2` orders two messages rather
        // than joining two lifelines, so it is not one of these arrows.
        let relation = connector_relation(model, child);
        if !matches!(relation, Relation::Message | Relation::Succession) {
            continue;
        }
        if relation == Relation::Succession {
            orderings.extend(ordered_by(model, child, &[]));
        }
        let mut ends: Vec<Reach> = model
            .owned(child)
            .iter()
            // what a message carries is no end of it
            .filter(|&&end| model.kind(end) != ElementKind::PayloadFeature)
            .filter_map(|&end| reach_of(model, end))
            // `message =| ... msg-end-node = occurrence | sq-l-node | item
            // | part | port | ...`: a message may run between the
            // participants themselves, and only what a succession relates
            // has to be an event
            .filter(|reach| {
                relation == Relation::Message
                    || model
                        .kind(reach.event)
                        .is_a(ElementKind::EventOccurrenceUsage)
            })
            .collect();
        if ends.is_empty() && relation == Relation::Message {
            ends = ends_named_by_events(model, &members, child);
        }
        let Ok([from, to]) = <[Reach; 2]>::try_from(ends) else {
            continue;
        };
        arrows.push(Arrow {
            // A succession arrow is placed where it was written and is
            // ordered by nothing, or `first a.s then b.r` would be put
            // after itself
            steps: match relation {
                Relation::Message => vec![
                    step(model, &[], &[child]),
                    step(model, &[], &from.chain()),
                    step(model, &[], &to.chain()),
                ],
                _ => Vec::new(),
            },
            from,
            to,
            label: connector_label(model, child, relation),
            dashed: relation == Relation::Succession,
        });
    }
    // Whoever takes part, and whoever holds one that does, orders events of
    // its own, under the name it is drawn by: two parts of one type are
    // each in the order the type gives.
    let mut taking_part: BTreeMap<String, &[ElementId]> = BTreeMap::new();
    for reach in arrows.iter().flat_map(|arrow| [&arrow.from, &arrow.to]) {
        for last in 1..=reach.taking_part.len() {
            let chain = &reach.taking_part[..last];
            taking_part.insert(named(model, chain), chain);
        }
    }
    for chain in taking_part.into_values() {
        let owners = chain.last().map(|&it| nesting_owners(model, it));
        for owner in owners.into_iter().flatten() {
            let successions = model.owned(owner).iter();
            orderings.extend(successions.filter_map(|&it| ordered_by(model, it, chain)));
        }
    }
    let mut sequence = Sequence::default();
    for at in in_order(&arrows, &orderings) {
        let arrow = &arrows[at];
        sequence.moments.push(Moment {
            from: lifeline_at(model, &arrow.from, &mut sequence.lifelines),
            to: lifeline_at(model, &arrow.to, &mut sequence.lifelines),
            label: arrow.label.clone(),
            dashed: arrow.dashed,
        });
    }
    sequence
}

/// Something that happens, as a succession and an arrow both name it: the
/// event or the message, and whose it is.
type Step = (String, ElementId);

/// The step `chain` ends at, as it is named from inside `within`.
fn step(model: &Model, within: &[ElementId], chain: &[ElementId]) -> Step {
    let (last, before) = chain
        .split_last()
        .expect("a chain is asked after where there is one");
    (named(model, &[within, before].concat()), *last)
}

/// A participant's name: the chain that leads to it, `vehicle.engine`.
fn named(model: &Model, chain: &[ElementId]) -> String {
    let names: Vec<&str> = chain
        .iter()
        .filter_map(|&step| model.shown_name(step))
        .collect();
    names.join(".")
}

/// What a succession written inside `within` puts first, and what after,
/// where it is one.
fn ordered_by(model: &Model, succession: ElementId, within: &[ElementId]) -> Option<(Step, Step)> {
    if connector_relation(model, succession) != Relation::Succession {
        return None;
    }
    let reached: Vec<Step> = model
        .owned(succession)
        .iter()
        .map(|&end| sysml_model::end_reaches(model, end))
        .filter(|chain| !chain.is_empty())
        .map(|chain| step(model, within, &chain))
        .collect();
    <[Step; 2]>::try_from(reached).ok().map(Into::into)
}

/// One arrow before it has a place in the drawing.
struct Arrow {
    /// What a succession names it by: the message itself, and the events
    /// it leaves and reaches.
    steps: Vec<Step>,
    from: Reach,
    to: Reach,
    label: Option<String>,
    dashed: bool,
}

/// The arrows in the order they happen: each after whatever the
/// successions put before it, and otherwise in the order they were read.
///
/// Successions that contradict one another leave no arrow free to go
/// next, and the earliest-read of those left is drawn then rather than
/// none of them at all.
fn in_order(arrows: &[Arrow], orderings: &[(Step, Step)]) -> Vec<usize> {
    let mut follows: HashMap<&Step, Vec<&Step>> = HashMap::new();
    for (earlier, later) in orderings {
        follows.entry(earlier).or_default().push(later);
    }
    let mut before: Vec<Vec<usize>> = vec![Vec::new(); arrows.len()];
    for (first, arrow) in arrows.iter().enumerate() {
        // everything that comes after it, however many events on
        let mut after: HashSet<&Step> = HashSet::new();
        let mut pending: Vec<&Step> = arrow.steps.iter().collect();
        while let Some(step) = pending.pop() {
            let next = follows.get(step).into_iter().flatten();
            pending.extend(next.copied().filter(|&it| after.insert(it)));
        }
        for (then, other) in arrows.iter().enumerate() {
            if then != first && other.steps.iter().any(|step| after.contains(step)) {
                before[then].push(first);
            }
        }
    }
    let mut placed = vec![false; arrows.len()];
    let mut order = Vec::with_capacity(arrows.len());
    while order.len() < arrows.len() {
        let free = (0..arrows.len())
            .filter(|&at| !placed[at])
            .find(|&at| before[at].iter().all(|&first| placed[first]));
        let next = free.unwrap_or_else(|| {
            (0..arrows.len())
                .find(|&at| !placed[at])
                .expect("an arrow is left while the order is short")
        });
        placed[next] = true;
        order.push(next);
    }
    order
}

/// One end of an arrow: the participant it belongs to, and the event it
/// reaches there.
struct Reach {
    /// The chain that names the participant: `vehicle.cruiseController`.
    taking_part: Vec<ElementId>,
    /// Its last step -- what the lifeline stands for.
    id: ElementId,
    /// The event the chain ends at. The standard's note has it: the nodes
    /// at the ends of a message or a succession must refer to one.
    event: ElementId,
}

impl Reach {
    /// The chain as it was written, down to the event.
    fn chain(&self) -> Vec<ElementId> {
        let mut chain = self.taking_part.clone();
        if chain.last() != Some(&self.event) {
            chain.push(self.event);
        }
        chain
    }
}

/// What an end reaches, where it names a chain at all.
///
/// An end naming only the event -- a chain of one -- belongs to that
/// event's own lifeline, since there is no participant above it.
fn reach_of(model: &Model, end: ElementId) -> Option<Reach> {
    let chain = sysml_model::end_reaches(model, end);
    let (&event, before) = chain.split_last()?;
    // and one naming a part or an item names a participant, not something
    // that happens to whatever holds it: `message m from car.engine to b;`
    // leaves the lifeline of `car.engine`
    let kind = model.kind(event);
    let takes_part = kind.is_a(ElementKind::ItemUsage) || kind == ElementKind::OccurrenceUsage;
    let taking_part = if before.is_empty() || takes_part {
        chain.clone()
    } else {
        before.to_vec()
    };
    Some(Reach {
        id: *taking_part.last()?,
        taking_part,
        event,
    })
}

/// The two ends of a message written the other way round: `message m of
/// S;` names neither, and each participant says which of its events the
/// message leaves or reaches -- `ref part driver { event m.sourceEvent; }`.
/// The source first, then the target, each where some event names it;
/// the participant is the chain of features the event is declared in.
fn ends_named_by_events(model: &Model, members: &[ElementId], message: ElementId) -> Vec<Reach> {
    let end = |wanted: &str| {
        members
            .iter()
            .flat_map(|&member| model.descendants(member))
            .filter(|&id| model.kind(id).is_a(ElementKind::EventOccurrenceUsage))
            .find_map(|event| named_end(model, event, message, wanted))
    };
    end("sourceEvent")
        .into_iter()
        .chain(end("targetEvent"))
        .collect()
}

/// Where `event` refers to the `wanted` end of `message`, the participant
/// it belongs to.
fn named_end(model: &Model, event: ElementId, message: ElementId, wanted: &str) -> Option<Reach> {
    let [named, end] = sysml_model::end_reaches(model, event)[..] else {
        return None;
    };
    if named != message || model.name(end) != Some(wanted) {
        return None;
    }
    let mut taking_part: Vec<ElementId> =
        std::iter::successors(model.owner(event), |&above| model.owner(above))
            .take_while(|&above| model.kind(above).is_a(ElementKind::Feature))
            .collect();
    taking_part.reverse();
    Some(Reach {
        id: *taking_part.last()?,
        taking_part,
        event,
    })
}

/// The lifeline an end belongs to, added to `lifelines` the first time it
/// takes part.
fn lifeline_at(model: &Model, reach: &Reach, lifelines: &mut Vec<Lifeline>) -> usize {
    // `ref part :>> driver;` declares no name of its own and answers to
    // the one it redefines, the way every other view reads it
    let name = named(model, &reach.taking_part);
    if let Some(at) = lifelines.iter().position(|drawn| drawn.name == name) {
        return at;
    }
    lifelines.push(Lifeline {
        id: reach.id,
        keyword: keyword(model.kind(reach.id)),
        name,
    });
    lifelines.len() - 1
}

/// Render a sequence view as a standalone SVG document.
pub fn to_svg(sequence: &Sequence, style: &Style) -> String {
    let head_height = 2.0 * style.padding + style.line_height;
    let column = sequence
        .lifelines
        .iter()
        .map(|line| style.text_width(&line.label()) + 2.0 * style.padding)
        .fold(0.0f64, f64::max)
        .max(style.line_height * 4.0);
    let step = 2.0 * style.line_height;
    // A name is written across the span between the two lifelines it
    // joins, so the lifelines stand far enough apart for the widest to
    // fit there: spaced by their heads alone, a long one ran off the
    // canvas at both ends.
    let pitch = sequence
        .moments
        .iter()
        .filter(|moment| moment.from != moment.to)
        .filter_map(|moment| {
            let span = moment.from.abs_diff(moment.to) as f64;
            Some((style.text_width(moment.label.as_ref()?) + 2.0 * style.padding) / span)
        })
        .fold(column + style.h_gap, f64::max);
    let left = |at: usize| style.margin + at as f64 * pitch;
    let centre = |at: usize| left(at) + column / 2.0;

    // A message whose two ends are on one lifeline crosses no distance:
    // it is drawn as the hook the standard's figures have -- out of the
    // lifeline, down a step and back into it -- rather than as a line of
    // no length under an arrowhead.
    let hook = 2.0 * style.line_height;
    let drop = 0.8 * style.line_height;
    let beside = 0.35 * style.line_height;
    let mut width = left(sequence.lifelines.len().max(1) - 1) + column + style.margin;
    for moment in sequence.moments.iter().filter(|it| it.from == it.to) {
        // the hook and the name beside it reach past the lifeline they
        // leave, and the canvas has to hold them
        let named = moment
            .label
            .as_ref()
            .map_or(0.0, |label| beside + style.text_width(label));
        width = width.max(centre(moment.from) + hook + named + style.margin);
    }
    let height =
        style.margin + head_height + (sequence.moments.len() as f64 + 1.0) * step + style.margin;
    let foot = height - style.margin;

    let mut body = markers(&style.skin);
    for (at, line) in sequence.lifelines.iter().enumerate() {
        writeln!(
            body,
            "<rect class=\"box\" x=\"{:.1}\" y=\"{:.1}\" width=\"{column:.1}\" \
             height=\"{head_height:.1}\" rx=\"{:.1}\"/>",
            left(at),
            style.margin,
            style.line_height / 2.0
        )
        .unwrap();
        writeln!(
            body,
            "<text class=\"keyword\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" \
             dominant-baseline=\"middle\">\u{ab}{}\u{bb} <tspan class=\"name\">{}</tspan></text>",
            centre(at),
            style.margin + head_height / 2.0,
            escape(&line.keyword),
            escape(&line.name),
        )
        .unwrap();
        // the lifeline itself: dashed, and reaching past the last moment
        writeln!(
            body,
            "<line class=\"lifeline\" x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{foot:.1}\"/>",
            centre(at),
            style.margin + head_height,
            centre(at),
        )
        .unwrap();
    }
    for (nth, moment) in sequence.moments.iter().enumerate() {
        let y = style.margin + head_height + (nth as f64 + 1.0) * step;
        let (from, to) = (centre(moment.from), centre(moment.to));
        let class = if moment.dashed { "succession" } else { "edge" };
        if moment.from == moment.to {
            writeln!(
                body,
                "<path class=\"{class}\" d=\"M {from:.1} {y:.1} H {:.1} V {:.1} H {from:.1}\" \
                 marker-end=\"url(#message)\"/>",
                from + hook,
                y + drop,
            )
            .unwrap();
            if let Some(label) = &moment.label {
                // beside the hook rather than over it: there is no span
                // of lifeline between two ends to write it across
                writeln!(
                    body,
                    "<text class=\"feature\" x=\"{:.1}\" y=\"{:.1}\">{}</text>",
                    from + hook + beside,
                    y + drop / 2.0 + 0.35 * style.font_size,
                    escape(label),
                )
                .unwrap();
            }
            continue;
        }
        writeln!(
            body,
            "<line class=\"{class}\" x1=\"{from:.1}\" y1=\"{y:.1}\" x2=\"{to:.1}\" y2=\"{y:.1}\" \
             marker-end=\"url(#message)\"/>"
        )
        .unwrap();
        if let Some(label) = &moment.label {
            writeln!(
                body,
                "<text class=\"feature\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\">{}</text>",
                (from + to) / 2.0,
                y - 0.35 * style.line_height,
                escape(label),
            )
            .unwrap();
        }
    }
    document(width, height, style, &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::resolved;

    fn interaction(source: &str) -> Sequence {
        let ws = resolved(source);
        let target = ws
            .named_elements()
            .find(|(_, name)| *name == "Interaction")
            .map(|(id, _)| id)
            .unwrap();
        sequence_view(ws.model(), target)
    }

    const CRUISE: &str = "item def SetSpeed;\n\
         item def FuelCommand;\n\
         part def Ctl { event occurrence setSpeedReceived; then event occurrence fuelCommandSent; }\n\
         part def Engine { event occurrence fuelCommandReceived; }\n\
         part def Driver { event occurrence setSpeedSent; }\n\
         part def Vehicle { part ctl : Ctl; part engine : Engine; }\n\
         occurrence def Interaction {\n\
         \tref part driver : Driver;\n\
         \tref part vehicle : Vehicle;\n\
         \tmessage setSpeed of SetSpeed from driver.setSpeedSent to vehicle.ctl.setSpeedReceived;\n\
         \tmessage fuelCommand of FuelCommand\n\
         \t\tfrom vehicle.ctl.fuelCommandSent to vehicle.engine.fuelCommandReceived;\n\
         \tfirst setSpeed then fuelCommand;\n\
         }\n";

    #[test]
    fn a_lifeline_stands_for_the_participant_a_message_reaches_through() {
        let sequence = interaction(CRUISE);
        // the participant is the chain without the event it ends at, and
        // each takes its place the first time it takes part
        assert_eq!(
            sequence
                .lifelines
                .iter()
                .map(|line| (line.keyword.as_str(), line.name.as_str()))
                .collect::<Vec<_>>(),
            [
                ("part", "driver"),
                ("part", "vehicle.ctl"),
                ("part", "vehicle.engine"),
            ]
        );
    }

    #[test]
    fn an_arrow_reaches_an_event_or_it_is_no_arrow() {
        let sequence = interaction(CRUISE);
        // `first setSpeed then fuelCommand;` orders two messages rather
        // than joining two lifelines, so it draws no arrow of its own
        assert_eq!(
            sequence
                .moments
                .iter()
                .map(|moment| (moment.from, moment.to, moment.label.as_deref()))
                .collect::<Vec<_>>(),
            [
                (0, 1, Some("setSpeed of SetSpeed")),
                (1, 2, Some("fuelCommand of FuelCommand")),
            ]
        );
        assert!(sequence.moments.iter().all(|moment| !moment.dashed));
    }

    #[test]
    fn a_succession_between_two_events_is_the_dashed_arrow() {
        let sequence = interaction(
            "part def A { event occurrence sent; }\n\
             part def B { event occurrence got; }\n\
             occurrence def Interaction {\n\
             \tref part a : A;\n\
             \tref part b : B;\n\
             \tsuccession first a.sent then b.got;\n\
             }\n",
        );
        assert_eq!(sequence.lifelines.len(), 2);
        assert!(sequence.moments[0].dashed);
    }

    #[test]
    fn an_end_naming_only_the_event_belongs_to_that_events_lifeline() {
        // an interaction whose events are its own: the chain is one step
        // long, and there is no participant above it to belong to
        let sequence = interaction(
            "occurrence def Interaction {\n\
             \tevent occurrence sent;\n\
             \tevent occurrence got;\n\
             \tsuccession first sent then got;\n\
             }\n",
        );
        assert_eq!(
            sequence
                .lifelines
                .iter()
                .map(|line| line.name.as_str())
                .collect::<Vec<_>>(),
            ["sent", "got"]
        );
        assert_eq!(sequence.moments.len(), 1);
    }

    #[test]
    fn a_definition_with_no_interaction_draws_nothing() {
        let sequence = interaction("part def P;\noccurrence def Interaction { part p : P; }\n");
        assert!(sequence.lifelines.is_empty() && sequence.moments.is_empty());
    }

    #[test]
    fn an_interaction_carries_on_the_exchange_it_specializes() {
        let sequence = interaction(
            "part def A { event occurrence sent; event occurrence got; }\n\
             part def B { event occurrence heard; }\n\
             occurrence def Base {\n\
             \tref part a : A;\n\
             \tref part b : B;\n\
             \tmessage reported from a.sent to b.heard;\n\
             }\n\
             occurrence def Interaction :> Base {\n\
             \tmessage answered from a.got to a.sent;\n\
             }\n",
        );
        // the inherited message is drawn, and so are the participants it
        // is the only thing to name -- and it comes first: what the
        // subtype adds carries on from the exchange it inherits
        assert_eq!(
            sequence
                .moments
                .iter()
                .map(|moment| (moment.from, moment.to, moment.label.as_deref()))
                .collect::<Vec<_>>(),
            [(0, 1, Some("reported")), (0, 0, Some("answered"))]
        );
        assert_eq!(
            sequence
                .lifelines
                .iter()
                .map(|line| line.name.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    fn labels(sequence: &Sequence) -> Vec<&str> {
        sequence
            .moments
            .iter()
            .filter_map(|moment| moment.label.as_deref())
            .collect()
    }

    #[test]
    fn a_succession_between_two_messages_orders_them_however_they_were_written() {
        // `first first1 then second` says which happens first, and drawing
        // them in the order they were written put `second` above it
        let source = "part def A { event occurrence s1; event occurrence r2; }\n\
             part def B { event occurrence r1; event occurrence s2; }\n\
             occurrence def Interaction {\n\
             \tref part a : A;\n\
             \tref part b : B;\n\
             \tmessage second from b.s2 to a.r2;\n\
             \tmessage first1 from a.s1 to b.r1;\n\
             \tfirst first1 then second;\n\
             }\n";
        let sequence = interaction(source);
        assert_eq!(labels(&sequence), ["first1", "second"]);
        // and the lifelines take their places in that order too
        let names: Vec<&str> = sequence.lifelines.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
        // a succession between the events the two reach says the same
        let sequence = interaction(&source.replace(
            "first first1 then second;",
            "succession first a.s1 then a.r2;",
        ));
        assert_eq!(labels(&sequence), ["first1", "second"]);
        assert_eq!(sequence.moments.len(), 3);
    }

    #[test]
    fn successions_that_contradict_each_other_still_draw_every_message() {
        let sequence = interaction(
            "part def A { event occurrence e1; event occurrence e2; }\n\
             occurrence def Interaction {\n\
             \tref part a : A;\n\
             \tmessage m1 from a.e1 to a.e2;\n\
             \tmessage m2 from a.e2 to a.e1;\n\
             \tmessage m3 from a.e1 to a.e2;\n\
             \tfirst m1 then m2;\n\
             \tfirst m2 then m1;\n\
             \tfirst m3 then m1;\n\
             }\n",
        );
        let mut drawn = labels(&sequence);
        drawn.sort();
        assert_eq!(drawn, ["m1", "m2", "m3"]);
    }

    #[test]
    fn a_message_between_two_events_of_one_participant_is_drawn_as_a_hook() {
        let sequence = interaction(
            "part def A { event occurrence sent; event occurrence got; }\n\
             occurrence def Interaction {\n\
             \tref part a : A;\n\
             \tmessage answered from a.sent to a.got;\n\
             }\n",
        );
        assert_eq!(sequence.moments[0].from, sequence.moments[0].to);
        let style = Style::default();
        let svg = to_svg(&sequence, &style);
        // out of the lifeline, down a step and back into it, rather than
        // a line from a point to itself
        assert!(!svg.contains("<line class=\"edge\""), "{svg}");
        assert!(svg.contains("<path class=\"edge\""), "{svg}");
        // and the canvas holds the hook and the name written beside it
        let width: f64 = svg
            .split("viewBox=\"0 0 ")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .unwrap()
            .parse()
            .unwrap();
        let label = svg.split("class=\"feature\" x=\"").nth(1).unwrap();
        let x: f64 = label.split('"').next().unwrap().parse().unwrap();
        assert!(x + style.text_width("answered") <= width, "{svg}");
    }

    #[test]
    fn a_long_message_name_is_written_whole_between_its_lifelines() {
        let name = "aVeryLongMessageNameThatGoesOnAndOnAndOnForeverAndEver";
        let sequence = interaction(&format!(
            "part def A {{ event occurrence sent; event occurrence got; }}\n\
             part def B {{ event occurrence heard; }}\n\
             occurrence def Interaction {{\n\
             \tref part a : A;\n\
             \tref part b : B;\n\
             \tmessage {name} from a.sent to b.heard;\n\
             \tmessage from b.heard to a.got;\n\
             }}\n"
        ));
        let style = Style::default();
        let svg = to_svg(&sequence, &style);
        let width: f64 = svg
            .split("viewBox=\"0 0 ")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .unwrap()
            .parse()
            .unwrap();
        // centred between the two lifelines, and the canvas holds both ends
        let at = svg.find(&format!(">{name}</text>")).unwrap();
        let x: f64 = svg[..at]
            .rsplit("x=\"")
            .next()
            .and_then(|rest| rest.split('"').next())
            .unwrap()
            .parse()
            .unwrap();
        let half = style.text_width(name) / 2.0;
        assert!(x - half >= 0.0 && x + half <= width, "{svg}");
    }

    #[test]
    fn a_message_whose_events_name_it_is_drawn_between_their_participants() {
        // `message m;` with `ref part d { event m.sourceEvent; }` and its
        // target alike, which the training's second interaction example
        // writes, as the chain `m.sourceEvent` the event refers to
        let mut model = Model::new();
        let named = |model: &mut Model, kind, name: &str| {
            let id = model.create(kind);
            model.set(id, "declaredName", sysml_model::Value::String(name.into()));
            id
        };
        let interaction = named(&mut model, ElementKind::OccurrenceDefinition, "I");
        let message = named(&mut model, ElementKind::FlowUsage, "m");
        model.set(message, "isAbstract", sysml_model::Value::Bool(true));
        model.add_owned(interaction, message);
        let source = named(&mut model, ElementKind::EventOccurrenceUsage, "sourceEvent");
        let target = named(&mut model, ElementKind::EventOccurrenceUsage, "targetEvent");
        for (part, end) in [("d", source), ("e", target)] {
            let holder = named(&mut model, ElementKind::PartUsage, part);
            model.add_owned(interaction, holder);
            // an event that names no message is none of its ends
            let other = model.create(ElementKind::EventOccurrenceUsage);
            model.add_owned(holder, other);
            let event = model.create(ElementKind::EventOccurrenceUsage);
            model.add_owned(holder, event);
            let chain = model.create(ElementKind::Feature);
            model.set(
                chain,
                "chainingFeature",
                sysml_model::Value::RefList(vec![message, end]),
            );
            let refers = model.create(ElementKind::ReferenceSubsetting);
            model.set(refers, "referencedFeature", sysml_model::Value::Ref(chain));
            model.add_owned(event, refers);
            model.add_owned(refers, chain);
        }
        let sequence = sequence_view(&model, interaction);
        let lifelines: Vec<&str> = sequence.lifelines.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(lifelines, ["d", "e"]);
        assert_eq!(
            sequence
                .moments
                .iter()
                .map(|moment| (moment.from, moment.to, moment.label.as_deref()))
                .collect::<Vec<_>>(),
            [(0, 1, Some("m"))]
        );
    }

    #[test]
    fn the_document_carries_a_head_a_lifeline_and_an_arrow_for_each() {
        let sequence = interaction(CRUISE);
        let svg = to_svg(&sequence, &Style::default());
        assert_eq!(svg.matches("class=\"lifeline\"").count(), 3);
        assert_eq!(svg.matches("url(#message)").count(), 2);
        assert!(svg.contains(">vehicle.ctl</tspan>"), "{svg}");
        assert!(svg.contains(">setSpeed of SetSpeed</text>"), "{svg}");
    }

    #[test]
    fn a_message_between_the_participants_themselves_is_drawn() {
        // `msg-end-node = occurrence | sq-l-node | item | part | port ...`:
        // an event is one of the things it may run to and not the only one
        let sequence = interaction(
            "item def Ack; part def S;\n\
             occurrence def Interaction {\n\
             \tpart server : S { part log : S; event occurrence sent; }\n\
             \tpart db : S;\n\
             \tmessage m of Ack from server to db;\n\
             \tmessage n from server.sent to server.log;\n\
             }\n",
        );
        let lifelines: Vec<&str> = sequence.lifelines.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(lifelines, ["server", "db", "server.log"]);
        assert_eq!(
            sequence
                .moments
                .iter()
                .map(|moment| (moment.from, moment.to, moment.label.as_deref()))
                .collect::<Vec<_>>(),
            [(0, 1, Some("m of Ack")), (0, 2, Some("n"))]
        );
    }
}
