//! Serializing a laid-out diagram as a standalone SVG document.

use std::collections::HashMap;
use std::fmt::Write;

use crate::graph::{lines, Inside, Node};
use crate::layout::{band, box_size, child_boxes, compartment_height, skips, SELF_REACH};
use crate::{Diagram, Edge, Feature, Layout, Placed, Relation, Shape, Style};

/// The arrowheads and diamonds every view draws with, defined once so a
/// document that uses one carries it.
///
/// These are the notation's and not a skin's: which marker a line
/// carries is what the line means, so [`crate::Skin`] paints them and
/// never redraws them.
/// Every marker the notation draws, as a name, the shape of the space it
/// is drawn in, and what is drawn there.
///
/// A table rather than one long string because a painted relation is
/// drawn with a copy of its marker: a marker takes no colour from the
/// line that refers to it, so a red line pointing at the common
/// arrowhead would have a black head.
const MARKERS: &[(&str, &str, &str)] = &[
    (
        "specialization",
        "viewBox=\"0 0 12 10\" refX=\"12\" refY=\"5\" markerWidth=\"12\" markerHeight=\"10\" orient=\"auto\"",
        "<path class=\"arrow\" d=\"M0,0 L12,5 L0,10 z\"/>",
    ),
    (
        "composition",
        "viewBox=\"0 0 16 10\" refX=\"0\" refY=\"5\" markerWidth=\"16\" markerHeight=\"10\" orient=\"auto\"",
        "<path class=\"diamond\" d=\"M0,5 L8,0 L16,5 L8,10 z\"/>",
    ),
    (
        "subsetting",
        "viewBox=\"0 0 12 10\" refX=\"12\" refY=\"5\" markerWidth=\"12\" markerHeight=\"10\" orient=\"auto\"",
        "<path class=\"hollow\" d=\"M0,0 L12,5 L0,10 z\"/>",
    ),
    (
        "redefinition",
        "viewBox=\"0 0 16 10\" refX=\"16\" refY=\"5\" markerWidth=\"16\" markerHeight=\"10\" orient=\"auto\"",
        "<path class=\"hollow\" d=\"M4,0 L16,5 L4,10 z\"/><path class=\"tip\" d=\"M2,0 L2,10\"/>",
    ),
    (
        "definition",
        "viewBox=\"0 0 16 10\" refX=\"16\" refY=\"5\" markerWidth=\"16\" markerHeight=\"10\" orient=\"auto\"",
        "<path class=\"hollow\" d=\"M6,0 L16,5 L6,10 z\"/><circle class=\"diamond\" cx=\"2\" cy=\"1.2\" r=\"1.2\"/><circle class=\"diamond\" cx=\"2\" cy=\"8.8\" r=\"1.2\"/>",
    ),
    (
        // `reference-subsetting`: the triangle, and behind it the two
        // pairs of dots the figure sets either side of the line
        "reference-subsetting",
        "viewBox=\"0 0 20 10\" refX=\"20\" refY=\"5\" markerWidth=\"20\" markerHeight=\"10\" orient=\"auto\"",
        "<path class=\"hollow\" d=\"M10,0 L20,5 L10,10 z\"/><circle class=\"diamond\" cx=\"2\" cy=\"1.2\" r=\"1.2\"/><circle class=\"diamond\" cx=\"2\" cy=\"8.8\" r=\"1.2\"/><circle class=\"diamond\" cx=\"6\" cy=\"1.2\" r=\"1.2\"/><circle class=\"diamond\" cx=\"6\" cy=\"8.8\" r=\"1.2\"/>",
    ),
    (
        "reference",
        "viewBox=\"0 0 16 10\" refX=\"0\" refY=\"5\" markerWidth=\"16\" markerHeight=\"10\" orient=\"auto\"",
        "<path class=\"hollow\" d=\"M0,5 L8,0 L16,5 L8,10 z\"/>",
    ),
    (
        "transition",
        "viewBox=\"0 0 10 8\" refX=\"10\" refY=\"4\" markerWidth=\"10\" markerHeight=\"8\" orient=\"auto\"",
        "<path class=\"tip\" d=\"M0,0 L10,4 L0,8\"/>",
    ),
    (
        "flow",
        "viewBox=\"0 0 10 9\" refX=\"10\" refY=\"4.5\" markerWidth=\"10\" markerHeight=\"9\" orient=\"auto\"",
        "<path class=\"diamond\" d=\"M0,0 L10,4.5 L0,9 z\"/>",
    ),
    (
        "message",
        "viewBox=\"0 0 10 9\" refX=\"10\" refY=\"4.5\" markerWidth=\"10\" markerHeight=\"9\" orient=\"auto\"",
        "<path class=\"tip\" d=\"M0,0 L10,4.5 L0,9 L2.5,4.5 z\"/>",
    ),
    (
        "portion",
        "viewBox=\"0 0 10 10\" refX=\"0\" refY=\"5\" markerWidth=\"10\" markerHeight=\"10\" orient=\"auto\"",
        // the standard's figure is a disc with a wedge cut out of it where
        // the line comes in, cut a little past the centre so that the stroke
        // round it does not close it up
        "<path class=\"diamond\" d=\"M4,5 L8.3,2 A4.5,4.5 0 1 0 8.3,8 z\"/>",
    ),
    (
        "membership",
        "viewBox=\"0 0 12 12\" refX=\"0\" refY=\"6\" markerWidth=\"12\" markerHeight=\"12\" orient=\"auto\"",
        "<circle class=\"hollow\" cx=\"6\" cy=\"6\" r=\"5\"/><path class=\"tip\" d=\"M1,6 L11,6 M6,1 L6,11\"/>",
    ),
];

/// The markers a document carries: every one the notation draws, and a
/// copy of each that a skin paints, carrying the relation's own class.
pub(crate) fn markers(skin: &crate::Skin) -> String {
    let mut out = String::from("<defs>");
    for (name, space, drawn) in MARKERS {
        let _ = write!(out, "<marker id=\"{name}\" {space}>{drawn}</marker>");
    }
    for relation in skin.painted_relations() {
        let (Some(name), _) = marker_of(relation) else {
            continue;
        };
        let (_, space, drawn) = MARKERS
            .iter()
            .find(|(marker, _, _)| *marker == name)
            .expect("every marker a relation carries is one the notation draws");
        // the same shape, told which relation it is drawn for
        let drawn = drawn.replace(
            "class=\"",
            &format!("class=\"{} ", relation_class(relation)),
        );
        let _ = write!(
            out,
            "<marker id=\"{name}--{}\" {space}>{drawn}</marker>",
            relation_slug(relation)
        );
    }
    out.push_str("</defs>\n");
    out
}

/// One drawing being made.
///
/// The accumulators travel together, and what ties them is that a
/// drawing is made in passes. Every line
/// goes down before any box, because the boxes paint over the ends. Every
/// box before any port, because a port sits on a border. Every name last,
/// because where a name reads best depends on what is already there. Each
/// pass leaves what the next one needs.
struct Canvas<'a> {
    diagram: &'a Diagram,
    layout: &'a Layout,
    style: &'a Style,
    /// Which lane each edge runs in and how many edges share its pair of
    /// boxes, so that two connections between the same two do not
    /// collapse into one line.
    lanes: Vec<(f64, usize)>,
    /// Where along a supertype's bottom border each subtype arrives, so
    /// that a hierarchy does not pile every arrowhead on one point.
    arrivals: Vec<f64>,
    departures: Vec<(f64, f64)>,
    /// Where every box's ports sit, worked out once. A port is asked
    /// after twice per line that names one and again when the box itself
    /// is drawn, and the answer cannot change between one and the next.
    placements: Vec<Vec<Placement<'a>>>,

    /// The drawing so far.
    out: String,
    /// The ports, held back until every box is down.
    ports: String,
    /// Where a line that did not run straight left its box, for the
    /// ports drawn on those borders once every line is down.
    landings: Vec<Leaving>,
    /// Where each port's square came to rest, so that the second line to
    /// name a port is drawn to the same square as the first rather than
    /// to a point of its own that nothing is drawn at.
    anchors: Vec<Anchor>,
    /// How far down a detour reached, so the canvas can grow to hold it.
    floor: f64,
    /// And how far right a name set beside a line reached, for the same
    /// reason.
    verge: f64,
    /// The lines, held back until every one of them is worked out.
    /// Where a line goes is settled as it is worked out; what it does
    /// where it meets another cannot be, because the other may not be
    /// worked out yet.
    wires: Vec<Wire>,
    /// Every run of every line, for the names set beside them.
    drawn: Vec<Leg>,
    /// And those names, held back until all the lines are down.
    asides: Vec<Aside>,
    /// What a connection's ends say of themselves, each with the point
    /// its line ends at and the point the line runs on to from there.
    roles: Vec<(Leg, String)>,
    /// The names already written over the drawing -- the ones beside the
    /// ports and the ones along the lines alike -- so that no two of
    /// them are put on one another.
    written: Vec<Placed>,
    /// The ends of lines that run on past a border to a part drawn inside
    /// the box: which edge, which of its ends, and where on the border it
    /// came in. The box is drawn over whatever is under it, so what is
    /// inside waits until it is.
    doors: Vec<(usize, bool, (f64, f64))>,
}

impl<'a> Canvas<'a> {
    fn new(diagram: &'a Diagram, layout: &'a Layout, style: &'a Style) -> Canvas<'a> {
        let lanes = lanes(diagram);
        let placements = (0..layout.placed.len())
            .map(|at| port_places(diagram, layout, at, &lanes, style))
            .collect();
        Canvas {
            diagram,
            layout,
            style,
            arrivals: arrivals(diagram),
            departures: departures(diagram),
            lanes,
            placements,
            out: markers(&style.skin),
            ports: String::new(),
            landings: Vec::new(),
            anchors: Vec::new(),
            floor: 0.0,
            verge: 0.0,
            wires: Vec::new(),
            drawn: Vec::new(),
            asides: Vec::new(),
            roles: Vec::new(),
            written: Vec::new(),
            doors: Vec::new(),
        }
    }

    /// The package frames, under everything.
    fn frames(&mut self) {
        // the package frames first, so every box and line sits on top of them
        for frame in &self.layout.packages {
            let rect = (frame.x, frame.y, frame.width, frame.height);
            draw_package(&mut self.out, &frame.name, rect, self.style);
        }
    }

    /// And the swimlanes, under everything but the frames.
    fn swimlanes(&mut self) {
        // the swimlanes next, so every box and line sits on top of them:
        // `swimlane` is a dashed rectangle, and the standard's own rule
        // off the performer under it is dashed with it
        for column in &self.layout.lanes {
            writeln!(
                self.out,
                "<rect class=\"lane\" x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" \
                 height=\"{:.1}\"/>\n\
                 <line class=\"lane\" x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\"/>",
                column.x,
                column.top,
                column.width,
                column.height,
                column.x,
                column.top + crate::layout::lane_head(self.style),
                column.x + column.width,
                column.top + crate::layout::lane_head(self.style),
            )
            .unwrap();
            // the standard's own swimlanes are headed `«performer»` over
            // `part0.part1`, with `perform actions` under the rule
            // (Table 16, perform actions swimlanes)
            let middle = column.x + column.width / 2.0;
            let line = column.top + self.style.padding + 0.75 * self.style.line_height;
            writeln!(
                self.out,
                "<text class=\"keyword\" x=\"{middle:.1}\" y=\"{line:.1}\" \
                 text-anchor=\"middle\">{}</text>\n\
                 <text class=\"name\" x=\"{middle:.1}\" y=\"{:.1}\" \
                 text-anchor=\"middle\">{}</text>\n\
                 <text class=\"compartment\" x=\"{middle:.1}\" y=\"{:.1}\" \
                 text-anchor=\"middle\">{}</text>",
                crate::layout::LANE_KEYWORD,
                line + self.style.line_height,
                escape(&column.name),
                column.top + crate::layout::lane_head(self.style) + 0.85 * self.style.line_height,
                crate::layout::LANE_COMPARTMENT,
            )
            .unwrap();
        }
    }

    /// Every edge, each in the shape its relation is drawn with.
    fn edges(&mut self) {
        for (index, (edge, &(lane, siblings))) in
            self.diagram.edges.iter().zip(&self.lanes).enumerate()
        {
            let from = &self.layout.placed[edge.from];
            let to = &self.layout.placed[edge.to];
            // the path the engine chose for this line, if it chose one: read
            // once, and the same answer for whichever way the line is drawn
            let routed = given(self.layout, index);
            // a line from a part inside a box to the box itself is drawn
            // inside it from end to end, over the box
            if edge.from == edge.to && edge.inside != (None, None) {
                continue;
            }
            // A line that stops on a package stops on its frame: `import`
            // runs between namespace nodes, and a package is drawn round
            // what it holds rather than as a box. The engine routes it
            // where it could be told of it; where a frame holds the other
            // end there is no route to be had, and the line is the
            // shortest one from border to border. A package with nothing in
            // it is a box to the engine, drawn as the same folder.
            let folder = |node: usize| {
                let node = &self.diagram.nodes[node];
                (node.shape == Shape::Package).then_some(node.name.as_str())
            };
            let folders = (folder(edge.from), folder(edge.to));
            if edge.frames != (None, None) || folders != (None, None) {
                let rect = |node: usize, frame: Option<usize>| match frame {
                    Some(frame) => self.layout.packages.get(frame).map(|frame| {
                        let tab = self.style.package_tab();
                        Placed {
                            node,
                            x: frame.x,
                            y: frame.y + tab,
                            width: frame.width,
                            height: frame.height - tab,
                        }
                    }),
                    None => {
                        let mut placed = self.layout.placed[node];
                        if folder(node).is_some() {
                            placed.y += self.style.package_tab();
                            placed.height -= self.style.package_tab();
                        }
                        Some(placed)
                    }
                };
                let (Some(one), Some(other)) =
                    (rect(edge.from, edge.frames.0), rect(edge.to, edge.frames.1))
                else {
                    continue;
                };
                let mut walked = match routed {
                    Some(walked) => walked.to_vec(),
                    None => between(&one, &other),
                };
                // The engine ends a line on the node a package became,
                // whose top is the top of the tab and whose border it
                // reads its own way; the line is drawn to the frame as
                // this crate draws it.
                let tabs = |frame: Option<usize>, name: Option<&str>| {
                    frame
                        .and_then(|frame| self.layout.packages.get(frame))
                        .map(|frame| frame.name.as_str())
                        .or(name)
                        .map(|name| {
                            self.style.name_width(name)
                                + 2.0 * self.style.padding
                                + self.style.package_slant()
                        })
                };
                let tabs = (
                    tabs(edge.frames.0, folders.0),
                    tabs(edge.frames.1, folders.1),
                );
                if let Some(wide) = tabs.0 {
                    walked.reverse();
                    land(&mut walked, &one, wide, self.style.package_tab());
                    walked.reverse();
                }
                if let Some(wide) = tabs.1 {
                    land(&mut walked, &other, wide, self.style.package_tab());
                }
                hold(
                    &mut self.wires,
                    &mut self.drawn,
                    &walked,
                    pen(edge.relation, &self.style.skin),
                    walked.len() == 2,
                );
                if let Some(label) = &edge.label {
                    let middle = walked.len() / 2;
                    self.asides.push(Aside {
                        run: (walked[middle - 1], walked[middle]),
                        text: label.clone(),
                    });
                }
                continue;
            }
            // `annotation-link` to an `element-inside-textual-compartment`:
            // a note about a feature its owner lists stops at that line,
            // on the side of the box the note is on. (A port is a line
            // too, and has its square on the border to stop at.)
            if edge.relation == Relation::Annotation {
                let line = edge.ends.1.as_deref().and_then(|name| {
                    port_at(&self.placements[edge.to], Some(name))
                        .is_none()
                        .then(|| line_height_of(&self.diagram.nodes[edge.to], to, name, self.style))
                        .flatten()
                });
                if let Some(y) = line {
                    let left = centre_of(from).0 < centre_of(to).0;
                    let at = (if left { to.x } else { to.x + to.width }, y);
                    let start = border_point(from, at);
                    hold(
                        &mut self.wires,
                        &mut self.drawn,
                        &[start, at],
                        pen(edge.relation, &self.style.skin),
                        true,
                    );
                    continue;
                }
            }
            match edge.relation {
                // the layering already put the supertype above, so the line
                // runs from the subtype's top edge to the supertype's bottom
                Relation::Specialization if routed.is_some() => {
                    let walked = routed.expect("the arm this route matched");
                    hold(
                        &mut self.wires,
                        &mut self.drawn,
                        walked,
                        pen(Relation::Specialization, &self.style.skin),
                        false,
                    );
                }
                Relation::Specialization => {
                    let (x1, y1) = (from.x + from.width / 2.0, from.y);
                    // subtypes of one supertype would otherwise pile their
                    // arrowheads on a single point of its border
                    let (x2, y2) = (to.x + to.width * self.arrivals[index], to.y + to.height);
                    // the gap under the supertype's row is where a hierarchy
                    // usually gathers; the gap over the subtype's is the fallback
                    let bands = (
                        band_above(self.layout, edge.from, self.style),
                        band_below(self.layout, edge.to, self.style),
                    );
                    let blocked = hidden(self.layout, (edge.from, edge.to), (x1, y1), (x2, y2));
                    // only these two: a channel above the supertype's own
                    // row would have to come back down through the
                    // supertype to reach its bottom border
                    let channel = blocked
                        .then(|| {
                            channel_for(self.layout, ((x1, y1), (x2, y2)), &[bands.1, bands.0])
                        })
                        .flatten();
                    match channel {
                        Some(channel) => hold(
                            &mut self.wires,
                            &mut self.drawn,
                            &[(x1, y1), (x1, channel), (x2, channel), (x2, y2)],
                            pen(Relation::Specialization, &self.style.skin),
                            false,
                        ),
                        // no single gap reaches: go round the rows in between
                        None => match blocked
                            .then(|| sidestep(self.layout, ((x1, y1), (x2, y2)), bands, self.style))
                            .flatten()
                        {
                            Some(column) => hold(
                                &mut self.wires,
                                &mut self.drawn,
                                &[
                                    (x1, y1),
                                    (x1, bands.0),
                                    (column, bands.0),
                                    (column, bands.1),
                                    (x2, bands.1),
                                    (x2, y2),
                                ],
                                pen(Relation::Specialization, &self.style.skin),
                                false,
                            ),
                            None => hold(
                                &mut self.wires,
                                &mut self.drawn,
                                &[(x1, y1), (x2, y2)],
                                pen(Relation::Specialization, &self.style.skin),
                                true,
                            ),
                        },
                    }
                }
                // Neither of these follows the layering, so the line runs centre to
                // centre clipped to both borders. Composition puts a filled diamond on
                // the side of the whole; a connection is undirected and gets no marker.
                // A feature typed by the thing that declares it has nowhere to go but
                // back, so it drops into the gap under the row and returns -- downward,
                // the one direction the canvas grows in.
                Relation::Composition | Relation::Reference | Relation::Portion
                    if edge.from == edge.to =>
                {
                    let (marker, class) = pen(edge.relation, &self.style.skin);
                    let bottom = from.y + from.height;
                    // a loop has no side to be shifted onto, so what tells
                    // two of them apart is which came first, not the signed
                    // lane a pair of boxes shares
                    let nth = lane + (siblings as f64 - 1.0) / 2.0;
                    let inset = nth * self.style.line_height / 2.0;
                    let left = from.x + from.width / 3.0 + inset;
                    let right = from.x + from.width * 2.0 / 3.0 - inset;
                    // The row is every box beside this one, and a taller
                    // one there puts the gap under the row below whatever
                    // sits under this box: the legs ran down through it.
                    // The loop then turns in the gap under its own box
                    // instead, which nothing beside it reaches into.
                    let below = |floor: f64| floor + nth * self.style.line_height;
                    let row = below(band_below(self.layout, edge.from, self.style));
                    let clear = |band: f64| {
                        !obstructed(
                            self.layout,
                            Some((edge.from, edge.from)),
                            &[(left, bottom), (left, band), (right, band), (right, bottom)],
                        )
                    };
                    let band = if clear(row) {
                        row
                    } else {
                        below(bottom + self.style.v_gap * 0.4)
                    };
                    self.floor = self.floor.max(band);
                    // A feature typed by what declares it faces no other
                    // box, so the border point a square would be worked out
                    // from is the box's own middle -- inside it, on no
                    // border at all. The loop sets out from the bottom
                    // border and comes back to it, and that is where the
                    // squares belong.
                    let mut legs = [(left, bottom), (right, bottom)];
                    for (nth, name) in [&edge.ends.0, &edge.ends.1].into_iter().enumerate() {
                        let (point, toward) = (legs[nth], (legs[nth].0, band));
                        // a port an earlier line already settled keeps the
                        // square that line left it on
                        let Some(name) = name.as_deref().filter(|name| {
                            anchored(&self.anchors, edge.from, Some(name)).is_none()
                                && port_at(&self.placements[edge.from], Some(name)).is_some()
                        }) else {
                            continue;
                        };
                        self.landings.push(Leaving {
                            at: edge.from,
                            name: name.to_string(),
                            point,
                            toward,
                        });
                        self.anchors.push(Anchor {
                            at: edge.from,
                            name: name.to_string(),
                            point,
                            away: heading(point, toward),
                        });
                        legs[nth] = off_port(point, toward, true, self.style);
                    }
                    let ((sx, sy), (ex, ey)) = (legs[0], legs[1]);
                    hold(
                        &mut self.wires,
                        &mut self.drawn,
                        &[(sx, sy), (sx, band), (ex, band), (ex, ey)],
                        (marker, class),
                        false,
                    );
                }
                Relation::Composition
                | Relation::Reference
                | Relation::Subsetting
                | Relation::Redefinition
                | Relation::ReferenceSubsetting
                | Relation::Definition
                | Relation::Connection
                | Relation::Transition
                | Relation::Succession
                | Relation::StateSuccession
                | Relation::Satisfy
                | Relation::Binding
                | Relation::Interface
                | Relation::Allocation
                | Relation::Flow
                | Relation::SuccessionFlow
                | Relation::Message
                | Relation::Assert
                | Relation::Assume
                | Relation::Require
                | Relation::Perform
                | Relation::Exhibit
                | Relation::Verify
                | Relation::Frame
                | Relation::Include
                | Relation::Dependency
                | Relation::Portion
                | Relation::Event
                | Relation::Annotation
                | Relation::Client
                | Relation::Import
                | Relation::Expose
                | Relation::Membership => {
                    // A connection ends at the port it names, where the box declares one: the
                    // standard draws the port on the border, and a second square beside it
                    // would be a port the model never had.
                    //
                    // A port is one square, so a second line naming it is drawn to where the
                    // first left it rather than to a place worked out afresh, which would
                    // leave one of the two touching nothing.
                    let held = (
                        anchored(&self.anchors, edge.from, edge.ends.0.as_deref()),
                        anchored(&self.anchors, edge.to, edge.ends.1.as_deref()),
                    );
                    let places = (
                        held.0.or_else(|| {
                            port_at(&self.placements[edge.from], edge.ends.0.as_deref())
                        }),
                        held.1
                            .or_else(|| port_at(&self.placements[edge.to], edge.ends.1.as_deref())),
                    );
                    // A line from a box back to itself, with no route from the
                    // engine -- a swimlane view lays its boxes out by hand --
                    // faces no other box, so both of its ends would be worked
                    // out from the box's own middle: a line of no length,
                    // drawn over by the box. It goes out of the right border
                    // and back in instead, the loop the engine draws where it
                    // routes, and short enough to stay inside the padding a
                    // swimlane keeps round what it holds.
                    if edge.from == edge.to
                        && routed.is_none()
                        && places.0.is_none()
                        && places.1.is_none()
                    {
                        let nth = lane + (siblings as f64 - 1.0) / 2.0;
                        let reach = self.style.padding * 0.8 + nth * self.style.padding * 0.4;
                        let right = from.x + from.width;
                        let inset = (nth * self.style.line_height / 4.0).min(from.height / 6.0);
                        let (high, low) = (
                            from.y + from.height / 3.0 - inset,
                            from.y + from.height * 2.0 / 3.0 + inset,
                        );
                        let walked = [
                            (right, high),
                            (right + reach, high),
                            (right + reach, low),
                            (right, low),
                        ];
                        hold(
                            &mut self.wires,
                            &mut self.drawn,
                            &walked,
                            pen(edge.relation, &self.style.skin),
                            false,
                        );
                        self.verge = self.verge.max(right + reach);
                        if let Some(label) = &edge.label {
                            self.asides.push(Aside {
                                run: (walked[1], walked[2]),
                                text: label.clone(),
                            });
                        }
                        continue;
                    }
                    // the line starts on the square's outer face rather than
                    // at its middle, so what it carries there -- a
                    // composition's diamond -- sits against the port instead
                    // of on top of it
                    let clear = port_side(self.style) / 2.0;
                    let outer = |(at, away): ((f64, f64), (f64, f64))| {
                        ((at.0 + away.0 * clear, at.1 + away.1 * clear), away)
                    };
                    let (((mut x1, mut y1), first_away), first_is_port) = match places.0 {
                        Some(place) => (outer(place), true),
                        None => (facing(from, centre_of(to)), false),
                    };
                    let (((mut x2, mut y2), second_away), second_is_port) = match places.1 {
                        Some(place) => (outer(place), true),
                        None => (facing(to, centre_of(from)), false),
                    };
                    // Hold edges sharing a pair of boxes apart, so two connections do not
                    // collapse into one line. A line leaves through a border, so what holds
                    // two of them apart runs along that border: shifted across the line
                    // instead, an end drifts off the box -- outside it at one end, inside it
                    // at the other.
                    //
                    // An end on a port has been slid already, by the same amount, so the
                    // square stays on the border it straddles.
                    let shift = lane * lane_spacing(from, to, siblings, self.style);
                    if !first_is_port {
                        (x1, y1) = slid(from, (x1, y1), first_away, shift);
                    }
                    if !second_is_port {
                        (x2, y2) = slid(to, (x2, y2), second_away, shift);
                    }
                    let (marker, class) = pen(edge.relation, &self.style.skin);
                    // what the line carries at an end that runs on inside
                    // the box is drawn where it ends there
                    let marker = match marker_of(edge.relation) {
                        (_, true) if edge.inside.0.is_some() => String::new(),
                        (_, false) if edge.inside.1.is_some() => String::new(),
                        _ => marker,
                    };
                    // a straight line that runs under an unrelated box reads as
                    // a connection to that box, so step around it instead: both
                    // boxes are left downward and joined in a clear channel
                    // beneath the row, one lane per shared pair
                    let lane_shift = lane.abs() * self.style.line_height;
                    let Facing { mut detour, bands } = facing_sides(
                        self.layout,
                        edge,
                        self.style,
                        lane_shift,
                        self.departures[index],
                    );
                    // a detour would set out from a border of its own
                    // choosing; where the square is already drawn, it sets
                    // out from there instead
                    if let Some((point, _)) = held.0 {
                        detour.0 = point;
                    }
                    if let Some((point, _)) = held.1 {
                        detour.1 = point;
                    }
                    let route = match routed {
                        Some(walked) => Some(Detour::Given(walked)),
                        None => hidden(self.layout, (edge.from, edge.to), (x1, y1), (x2, y2))
                            .then(|| {
                                channel_for(self.layout, detour, &[bands.0, bands.1])
                                    .map(Detour::Channel)
                                    .or_else(|| {
                                        sidestep(self.layout, detour, bands, self.style)
                                            .map(Detour::Sidestep)
                                    })
                            })
                            .flatten(),
                    };
                    // a straight line crosses the border where a port is
                    // already drawn; anything else leaves by a side of its
                    // own choosing, and the square has to be told where
                    let bent = route.is_some();
                    // The run a name written on the line is set beside. It
                    // has to be the run the name sits on rather than the
                    // line as a whole: a detour bends, and a name offset to
                    // one side of the line's far end lands back across the
                    // run it is written over.
                    //
                    // An end that names a port stops at the square, whether
                    // the box lists the port or the line brings the square
                    // with it: an arrowhead run on to the border is under it.
                    let squares = (edge.ends.0.is_some(), edge.ends.1.is_some());
                    let (first_toward, second_toward, run) = match route {
                        None => {
                            let (one, other) = ((x1, y1), (x2, y2));
                            let walked = [
                                off_port(one, other, squares.0 && !first_is_port, self.style),
                                off_port(other, one, squares.1 && !second_is_port, self.style),
                            ];
                            hold(
                                &mut self.wires,
                                &mut self.drawn,
                                &walked,
                                (marker, class),
                                true,
                            );
                            ((x2, y2), (x1, y1), ((x1, y1), (x2, y2)))
                        }
                        Some(Detour::Channel(channel)) => {
                            ((x1, y1), (x2, y2)) = detour;
                            let (sx, sy) = off_port((x1, y1), (x1, channel), squares.0, self.style);
                            let (ex, ey) = off_port((x2, y2), (x2, channel), squares.1, self.style);
                            hold(
                                &mut self.wires,
                                &mut self.drawn,
                                &[(sx, sy), (sx, channel), (ex, channel), (ex, ey)],
                                (marker, class),
                                false,
                            );
                            self.floor = self.floor.max(channel);
                            ((x1, channel), (x2, channel), ((x1, channel), (x2, channel)))
                        }
                        Some(Detour::Given(route)) => {
                            // The engine routed each line to a border point
                            // of its own, and a port that is already drawn
                            // pulls the ones after the first back to it. That
                            // square can be on another border than the one
                            // the engine came in by, so the end is brought
                            // round to it rather than drawn straight there,
                            // which ran through the box.
                            //
                            // Two squares of one box keep their bends at
                            // heights of their own: at one height, a line
                            // round to the one ran along a line round to
                            // the other, and the two read as joined.
                            let reach = |at: usize, name: &Option<String>| {
                                let before = self
                                    .anchors
                                    .iter()
                                    .filter(|anchor| anchor.at == at)
                                    .position(|anchor| Some(&anchor.name) == name.as_ref());
                                let nth = before.unwrap_or_default() % 4;
                                self.style.padding * (1.0 + 0.5 * nth as f64)
                            };
                            let mut walked = route.to_vec();
                            if let Some(anchor) = held.1 {
                                walked = rejoin(
                                    self.layout,
                                    &walked,
                                    anchor,
                                    to,
                                    reach(edge.to, &edge.ends.1),
                                );
                            }
                            if let Some(anchor) = held.0 {
                                walked.reverse();
                                walked = rejoin(
                                    self.layout,
                                    &walked,
                                    anchor,
                                    from,
                                    reach(edge.from, &edge.ends.0),
                                );
                                walked.reverse();
                            }
                            let last = walked.len() - 1;
                            let (start, finish) = (walked[0], walked[last]);
                            let toward = (walked[1], walked[last - 1]);
                            walked[0] = off_port(start, toward.0, squares.0, self.style);
                            walked[last] = off_port(finish, toward.1, squares.1, self.style);
                            self.verge = self
                                .verge
                                .max(walked.iter().map(|&(x, _)| x).fold(0.0, f64::max));
                            hold(
                                &mut self.wires,
                                &mut self.drawn,
                                &walked,
                                (marker, class),
                                false,
                            );
                            (x1, y1) = start;
                            (x2, y2) = finish;
                            self.floor = self
                                .floor
                                .max(walked.iter().map(|&(_, y)| y).fold(0.0, f64::max));
                            let middle = walked.len() / 2;
                            (toward.0, toward.1, (walked[middle - 1], walked[middle]))
                        }
                        Some(Detour::Sidestep(column)) => {
                            ((x1, y1), (x2, y2)) = detour;
                            let (first, second) = bands;
                            let (sx, sy) = off_port((x1, y1), (x1, first), squares.0, self.style);
                            let (ex, ey) = off_port((x2, y2), (x2, second), squares.1, self.style);
                            hold(
                                &mut self.wires,
                                &mut self.drawn,
                                &[
                                    (sx, sy),
                                    (sx, first),
                                    (column, first),
                                    (column, second),
                                    (ex, second),
                                    (ex, ey),
                                ],
                                (marker, class),
                                false,
                            );
                            self.floor = self.floor.max(first.max(second));
                            // the column can be hard against the margin, so the
                            // name is written along the gap the line sets out
                            // in instead
                            ((x1, first), (x2, second), ((x1, first), (column, first)))
                        }
                    };
                    // A detour leaves both boxes downward and a route leaves by the border it
                    // was routed out of, neither of which is the border a straight line
                    // crosses. The square is drawn on that border later, so it is told where
                    // the line really left.
                    //
                    // Only the first line to name a port says where its square goes; the
                    // later ones were drawn to that square.
                    for (name, at, held, place, point, toward) in [
                        (
                            &edge.ends.0,
                            edge.from,
                            held.0,
                            places.0,
                            (x1, y1),
                            first_toward,
                        ),
                        (
                            &edge.ends.1,
                            edge.to,
                            held.1,
                            places.1,
                            (x2, y2),
                            second_toward,
                        ),
                    ] {
                        let (Some(name), None) = (name.as_deref(), held) else {
                            continue;
                        };
                        // a port the box does not list gets its square from
                        // the first line to name it
                        let square = (point, heading(point, toward));
                        let (place, bent) = match place {
                            Some(place) => (place, bent),
                            None => (square, false),
                        };
                        if bent {
                            self.landings.push(Leaving {
                                at,
                                name: name.to_string(),
                                point,
                                toward,
                            });
                        }
                        self.anchors.push(Anchor {
                            at,
                            name: name.to_string(),
                            // a straight line meets the port where the box
                            // itself puts it; a bent one leaves the square
                            // where it left the border
                            point: if bent { point } else { place.0 },
                            away: if bent { square.1 } else { place.1 },
                        });
                    }
                    // A connection meets each box at a port, drawn the SysML
                    // way: a small square on the border, named beside it.
                    // Where the box declares that port, it is already
                    // drawn there and the line simply arrives at it.
                    if let Some(first) = edge.ends.0.as_ref().filter(|_| !first_is_port) {
                        port(
                            &mut self.ports,
                            &mut self.written,
                            (x1, y1),
                            first_toward,
                            first,
                            None,
                            self.style,
                        );
                    }
                    if let Some(second) = edge.ends.1.as_ref().filter(|_| !second_is_port) {
                        port(
                            &mut self.ports,
                            &mut self.written,
                            (x2, y2),
                            second_toward,
                            second,
                            None,
                            self.style,
                        );
                    }
                    // `connection-graphical`: `rolename`, `multiplicity`
                    // and `c-adornment` are written where the line ends
                    for (second, role, inside, at, toward) in [
                        (false, &edge.roles.0, &edge.inside.0, (x1, y1), first_toward),
                        (true, &edge.roles.1, &edge.inside.1, (x2, y2), second_toward),
                    ] {
                        if inside.is_some() {
                            self.doors.push((index, second, at));
                        } else if let Some(role) = role {
                            self.roles.push(((at, toward), role.clone()));
                        }
                    }
                    if let Some(label) = &edge.label {
                        self.asides.push(Aside {
                            run,
                            text: label.clone(),
                        });
                    }
                }
            }
        }
        self.cross();
    }

    /// Write every line, each stepping over the ones it crosses.
    ///
    /// Held to the last because a crossing belongs to a pair: the first
    /// line down cannot see the one that will later run across it, and a
    /// line already written cannot be told about it.
    fn cross(&mut self) {
        let wires = std::mem::take(&mut self.wires);
        let reach = hop_reach(self.style);
        for (at, wire) in wires.iter().enumerate() {
            let hops = hops_along(&wires, at, reach);
            let (marker, class) = (&wire.marker, &wire.class);
            match wire.straight && hops.iter().all(Vec::is_empty) {
                true => {
                    let ((x1, y1), (x2, y2)) = (wire.walked[0], wire.walked[1]);
                    writeln!(
                        self.out,
                        "<line{class} x1=\"{x1:.1}\" y1=\"{y1:.1}\" x2=\"{x2:.1}\" \
                         y2=\"{y2:.1}\"{marker}/>"
                    )
                }
                false => writeln!(
                    self.out,
                    "<path{class} fill=\"none\" d=\"{}\"{marker}/>",
                    spelled(&wire.walked, &hops, reach)
                ),
            }
            .unwrap();
        }
    }

    /// The names set beside the lines, once every line is down.
    fn names(&mut self) {
        // Every line is down, so each name can be put where the least of it
        // is covered: a drawing gets dense enough that the spot opposite the
        // middle of a name's own run is taken -- by the leg of another
        // detour, or by a channel running the length of the page.
        // What an end says of itself goes first, hard by the end it is
        // said of: beside an upright stretch, and over a level one, a
        // marker's length out from the border so that it is clear of the
        // port or the arrowhead drawn there.
        for ((at, toward), text) in std::mem::take(&mut self.roles) {
            // ... and two lines may come in at one end side by side, closer
            // than what is said of them is long
            let (put, anchor) = role_spots(at, toward, self.style)
                .into_iter()
                .find(|&(put, anchor)| {
                    let rect = text_box(put, anchor, &text, self.style);
                    let mut there = self.written.iter().chain(&self.layout.placed);
                    rect.x >= 0.0 && !there.any(|other| overlaps(&rect, other))
                })
                .unwrap_or_else(|| role_spot(at, toward, self.style));
            label_at(&mut self.out, put, anchor, &text);
            let rect = text_box(put, anchor, &text, self.style);
            self.floor = self.floor.max(rect.y + rect.height);
            self.verge = self.verge.max(rect.x + rect.width);
            self.written.push(rect);
        }
        let mut taken: Vec<Placed> = self.layout.placed.clone();
        taken.extend(self.written.iter().copied());
        // and what the markers are called, and the packages, is written
        // over the drawing too, the one after the names and the other
        // before
        for placed in &self.layout.placed {
            let node = &self.diagram.nodes[placed.node];
            if let Some((put, anchor)) = marker_name(node, placed, self.style) {
                taken.push(text_box(put, anchor, &node.name, self.style));
            }
        }
        taken.extend(self.layout.packages.iter().map(|frame| Placed {
            node: 0,
            x: frame.x,
            y: frame.y,
            width: self.style.name_width(&frame.name)
                + 2.0 * self.style.padding
                + self.style.package_slant(),
            height: self.style.package_tab(),
        }));
        for aside in &self.asides {
            let put = clear_spot(aside, &self.drawn, &taken, self.style);
            // the spot is the clearest one, but a name off the left of the
            // canvas is clipped away entirely rather than merely crowded,
            // so it is slid back on
            let half = self.style.text_width(&aside.text) / 2.0;
            let put = (put.0.max(self.style.margin + half), put.1);
            // a name written under the lowest channel is the lowest thing on
            // the canvas, and one past the right of it the widest
            self.floor = self.floor.max(put.1);
            self.verge = self.verge.max(put.0 + half);
            label_at(&mut self.out, put, "middle", &aside.text);
            // and it is something every name after it has to keep clear of
            let rect = text_box(put, "middle", &aside.text, self.style);
            taken.push(rect);
            self.written.push(rect);
        }
    }

    /// The boxes, over the lines, and the ports they carry.
    fn boxes(&mut self) {
        for (at, placed) in self.layout.placed.iter().enumerate() {
            let node = &self.diagram.nodes[placed.node];
            if let Some(glyph) = glyph_of(node.shape, placed) {
                self.out.push_str(&glyph);
                // what a marker is called is read beside it: the
                // `cdot-label` of an n-ary connection, or the name a
                // control node was declared with
                if let Some((put, anchor)) = marker_name(node, placed, self.style) {
                    label_at(&mut self.out, put, anchor, &node.name);
                }
                continue;
            }
            draw_box(
                &mut self.out,
                node,
                (placed.x, placed.y, placed.width, placed.height),
                self.style,
            );
            // The standard draws a part's ports on its border, on any of
            // the four sides: `part-def = part-def-name-compartment
            // interconnection-view compartment-stack port-l* port-r*
            // port-t* port-b*`. They go in with the other ports, after
            // every box, so a neighbour drawn later cannot cover one.
            border_ports(
                &mut self.ports,
                &mut self.written,
                &self.placements[at],
                at,
                &self.landings,
                self.style,
            );
        }
    }

    /// The lines that run on past a border to a part drawn inside the box,
    /// from where each came in to the part it ends at.
    fn inside(&mut self) {
        let mut opened: HashMap<usize, usize> = HashMap::new();
        let doors = std::mem::take(&mut self.doors);
        for (index, edge) in self.diagram.edges.iter().enumerate() {
            if edge.from == edge.to && edge.inside != (None, None) {
                let nth = opened.entry(edge.from).or_default();
                self.wholly_inside(edge, *nth);
                *nth += 1;
                continue;
            }
            for &(_, second, at) in doors.iter().filter(|door| door.0 == index) {
                let (holder, inside, role) = match second {
                    false => (edge.from, &edge.inside.0, &edge.roles.0),
                    true => (edge.to, &edge.inside.1, &edge.roles.1),
                };
                let Some(inside) = inside else { continue };
                let nth = opened.entry(holder).or_default();
                let door = self.door(holder, inside.child, *nth);
                *nth += 1;
                let mut walked = inward(&self.layout.placed[holder], at, &door, self.style);
                if !second {
                    walked.reverse();
                }
                let (marker, class) = pen(edge.relation, &self.style.skin);
                let carried = marker_of(edge.relation).1 != second;
                let marker = if carried { marker } else { String::new() };
                let ends = match second {
                    false => (inside.port.as_deref(), None),
                    true => (None, inside.port.as_deref()),
                };
                self.run(walked, (marker, class), ends);
                if let Some(role) = role {
                    let put = (door.x + 0.3 * self.style.line_height, door.level());
                    label_at(&mut self.out, put, "start", role);
                }
            }
        }
    }

    /// A line from a part inside a box to another, or to the box itself:
    /// its border, or the port of it the line names.
    fn wholly_inside(&mut self, edge: &Edge, nth: usize) {
        let holder = edge.from;
        let rect = self.layout.placed[holder];
        let door = |inside: &Inside| self.door(holder, inside.child, nth);
        let on_border = |name: &Option<String>| {
            let (at, away) = anchored(&self.anchors, holder, name.as_deref())
                .or_else(|| port_at(&self.placements[holder], name.as_deref()))?;
            let half = port_side(self.style) / 2.0;
            Some((at.0 - away.0 * half, at.1 - away.1 * half))
        };
        let from_border = |name: &Option<String>, door: &Door| match on_border(name) {
            Some(at) => inward(&rect, at, door, self.style),
            None => vec![(door.x, rect.y + rect.height), (door.x, door.bottom)],
        };
        // (two parts of one box are joined by one of its links)
        let (walked, door) = match (&edge.inside.0, &edge.inside.1) {
            (Some(one), _) => {
                let one = door(one);
                let mut walked = from_border(&edge.ends.1, &one);
                walked.reverse();
                (walked, one)
            }
            (None, other) => {
                let other = door(other.as_ref().expect("an end inside the box"));
                (from_border(&edge.ends.0, &other), other)
            }
        };
        let ends = (
            edge.inside.0.as_ref().and_then(|it| it.port.as_deref()),
            edge.inside.1.as_ref().and_then(|it| it.port.as_deref()),
        );
        self.run(walked, pen(edge.relation, &self.style.skin), ends);
        if let Some(label) = &edge.label {
            let put = (door.x + 0.5 * self.style.line_height, door.level());
            label_at(&mut self.out, put, "start", label);
            // nothing made room for it, and the box may be narrower
            let rect = text_box(put, "start", label, self.style);
            self.verge = self.verge.max(rect.x + rect.width);
            self.floor = self.floor.max(rect.y + rect.height);
        }
    }

    /// Where the `nth` line to run on inside a box meets the part it ends
    /// at: at the bottom of it, by way of a band of its own under the row.
    fn door(&self, holder: usize, child: usize, nth: usize) -> Door {
        let rect = &self.layout.placed[holder];
        let node = &self.diagram.nodes[holder];
        let inners = child_boxes(node, (rect.x, rect.y, rect.width, rect.height), self.style);
        let row = inners
            .iter()
            .map(|&(_, y, _, height)| y + height)
            .fold(f64::MIN, f64::max);
        let detours = node.links.iter().filter(|link| skips(link)).count();
        let (x, y, width, height) = inners[child];
        // beside whatever else leaves the part by the bottom
        let spread = (nth as f64 - (node.doors as f64 - 1.0) / 2.0) * port_side(self.style)
            + if detours > 0 {
                0.5 * port_side(self.style)
            } else {
                0.0
            };
        let reach = (width / 2.0 - port_side(self.style)).max(0.0);
        let x = x + width / 2.0 + spread.clamp(-reach, reach);
        // and off the legs of the lines between the parts that do, or the
        // two are drawn as one
        let legs = skipping_legs(node, &inners, self.style);
        let clear = |x: f64| legs.iter().all(|leg| (leg - x).abs() >= 4.0);
        Door {
            x: [x, x + 5.0, x - 5.0]
                .into_iter()
                .find(|&x| clear(x))
                .unwrap_or(x),
            bottom: y + height,
            band: row + (detours + nth + 1) as f64 * band(self.style),
        }
    }

    /// Write one line drawn inside a box, and the ports at its ends.
    fn run(
        &mut self,
        mut walked: Vec<(f64, f64)>,
        (marker, class): (String, String),
        ends: (Option<&str>, Option<&str>),
    ) {
        let last = walked.len() - 1;
        let (start, finish) = (walked[0], walked[last]);
        let toward = (walked[1], walked[last - 1]);
        walked[0] = off_port(start, toward.0, ends.0.is_some(), self.style);
        walked[last] = off_port(finish, toward.1, ends.1.is_some(), self.style);
        let plain: Vec<Vec<Hop>> = walked.windows(2).map(|_| Vec::new()).collect();
        writeln!(
            self.out,
            "<path{class} fill=\"none\" d=\"{}\"{marker}/>",
            spelled(&walked, &plain, 0.0)
        )
        .unwrap();
        for (name, at, toward) in [(ends.0, start, toward.0), (ends.1, finish, toward.1)] {
            if let Some(name) = name {
                port(
                    &mut self.out,
                    &mut self.written,
                    at,
                    toward,
                    name,
                    None,
                    self.style,
                );
            }
        }
    }

    /// The whole document.
    fn finish(mut self) -> String {
        self.out.push_str(&self.ports);
        let height = self.layout.height.max(self.floor + self.style.margin);
        let width = self.layout.width.max(self.verge + self.style.margin);
        document(width, height, self.style, &self.out)
    }
}

/// Render a laid-out diagram. The output is a complete SVG document: it can
/// be written to a `.svg` file or inlined into HTML as-is.
pub fn to_svg(diagram: &Diagram, layout: &Layout, style: &Style) -> String {
    let mut canvas = Canvas::new(diagram, layout, style);
    canvas.frames();
    canvas.swimlanes();
    canvas.edges();
    canvas.names();
    canvas.boxes();
    canvas.inside();
    canvas.finish()
}

/// Where a line that runs on inside a box meets the part it ends at.
struct Door {
    /// How far across the bottom of the part.
    x: f64,
    /// The bottom of the part.
    bottom: f64,
    /// The band under the row of parts that the line runs along.
    band: f64,
}

impl Door {
    /// Where what is said of the line is read: just above its band.
    fn level(&self) -> f64 {
        (self.bottom.max(self.band - 20.0) + self.band) / 2.0
    }
}

/// The way from `at`, on the border of a box, to the part inside it that
/// `door` describes: along the inside of the border, clear of everything
/// the box says, to the band under its parts and up into the one.
fn inward(rect: &Placed, at: (f64, f64), door: &Door, style: &Style) -> Vec<(f64, f64)> {
    let (right, bottom) = (rect.x + rect.width, rect.y + rect.height);
    let reach = 0.5 * style.padding;
    // nearer the bottom than any other side, it is under the row already
    let gaps = [bottom - at.1, at.0 - rect.x, right - at.0, at.1 - rect.y];
    let nearest = (0..gaps.len())
        .min_by(|&one, &other| gaps[one].abs().total_cmp(&gaps[other].abs()))
        .expect("a box has four sides");
    let mut walked = vec![at];
    match nearest {
        0 => walked.push((at.0, door.band)),
        side => {
            let left = match side {
                1 => true,
                2 => false,
                _ => at.0 - rect.x < right - at.0,
            };
            let x = if left { rect.x + reach } else { right - reach };
            if side == 3 {
                walked.push((at.0, rect.y + reach));
            }
            let level = walked[walked.len() - 1].1;
            walked.push((x, level));
            walked.push((x, door.band));
        }
    }
    walked.push((door.x, door.band));
    walked.push((door.x, door.bottom));
    walked
}

/// How far past a border a name set beside a port is put: out along the
/// way the port faces, then off to one side of the line leaving it.
fn beside_room(style: &Style) -> f64 {
    0.45 * style.line_height + across_of(style).abs()
}

/// The room one box needs outside itself for the names drawn on its
/// border: its ports, its parameters, and the ends of the lines that
/// arrive at it, each of which reads outwards, away from the box.
pub(crate) fn label_room(diagram: &Diagram, at: usize, style: &Style) -> f64 {
    let node = &diagram.nodes[at];
    let named = |name: &String| style.text_width(name);
    let ports = std::iter::once(node)
        .chain(&node.children)
        .flat_map(|held| &held.compartments)
        .filter(|compartment| matches!(compartment.label, "ports" | "parameters"))
        .flat_map(|compartment| &compartment.lines)
        .map(|line| named(&line.name));
    // a connection end names its port whether or not the box declares
    // one, and a nested part's links are drawn inside this box
    let ends = diagram
        .edges
        .iter()
        .flat_map(|edge| {
            [
                (edge.from == at).then_some(&edge.ends.0),
                (edge.to == at).then_some(&edge.ends.1),
            ]
        })
        .chain(
            node.links
                .iter()
                .flat_map(|link| [Some(&link.ends.0), Some(&link.ends.1)]),
        )
        .flatten()
        .flatten()
        .map(named);
    let mut room = ports.chain(ends).fold(0.0f64, f64::max);
    if room > 0.0 {
        room += beside_room(style);
    }
    // a marker -- the bar a flow splits on, the dot lines meet at -- is
    // named to the right of itself, which is where the lines are not
    if !matches!(node.shape, Shape::Box | Shape::Note | Shape::Package) && !node.name.is_empty() {
        room = room.max(named(&node.name) + 0.5 * style.line_height);
    }
    // and what a line between two nested parts that are not side by side
    // says is written across the middle of it, under the parts, which is
    // inside this box as far as the box is wide: a transition's trigger and
    // effect can be longer than everything they run between. (Between two
    // side by side the gap was made wide enough to hold it.)
    let (width, height) = box_size(node, style);
    let inners = child_boxes(node, (0.0, 0.0, width, height), style);
    let middle = |at: usize| inners[at].0 + inners[at].2 / 2.0;
    for link in node.links.iter().filter(|link| skips(link)) {
        if let Some(label) = link.label.as_ref().filter(|_| link.from != link.to) {
            let at = (middle(link.from) + middle(link.to)) / 2.0;
            room = room.max(named(label) / 2.0 - at.min(width - at));
        }
    }
    room
}

/// The same layout with the canvas grown to hold the names drawn outside
/// the boxes, or `None` where it already holds them.
///
/// A port is a square on a border with its name reading outwards, and on
/// the outer border of an outermost box that name reads off the canvas.
/// The engines place boxes and know nothing of the words round them, so
/// the room is made here.
pub(crate) fn with_room_for_labels(
    diagram: &Diagram,
    layout: &Layout,
    style: &Style,
) -> Option<Layout> {
    // a name reads horizontally, so downwards it reaches only as far as
    // it was set from the border, plus the half line it is centred on
    let deep = beside_room(style) + 0.5 * style.font_size;
    let (mut left, mut top, mut right, mut bottom) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for placed in &layout.placed {
        let room = label_room(diagram, placed.node, style);
        if room == 0.0 {
            continue;
        }
        left = left.max(room - placed.x);
        right = right.max(placed.x + placed.width + room - layout.width);
        top = top.max(deep - placed.y);
        bottom = bottom.max(placed.y + placed.height + deep - layout.height);
    }
    // whole pixels, because the canvas is written out rounded to them
    let (left, top) = (left.max(0.0).ceil(), top.max(0.0).ceil());
    let (right, bottom) = (right.max(0.0).ceil(), bottom.max(0.0).ceil());
    if left + top + right + bottom == 0.0 {
        return None;
    }
    let mut grown = layout.clone();
    for placed in &mut grown.placed {
        placed.x += left;
        placed.y += top;
    }
    for route in &mut grown.routes {
        for point in route {
            point.0 += left;
            point.1 += top;
        }
    }
    for lane in &mut grown.lanes {
        lane.x += left;
        lane.top += top;
    }
    for frame in &mut grown.packages {
        frame.x += left;
        frame.y += top;
    }
    grown.width += left + right;
    grown.height += top + bottom;
    Some(grown)
}

/// Where the name of a node drawn as a marker is written, and the way it
/// grows: to the right of it. A flow runs down the page, into the top of
/// one and out of the bottom, and a name set over a bar was written across
/// both the bar and the arrow landing on it -- as one set over the dot of
/// an n-ary connection was across the lines that meet there.
fn marker_name(node: &Node, placed: &Placed, style: &Style) -> Option<((f64, f64), &'static str)> {
    if matches!(node.shape, Shape::Box | Shape::Note | Shape::Package) || node.name.is_empty() {
        return None;
    }
    let (_, cy) = centre_of(placed);
    let beside = placed.x + placed.width + 0.3 * style.line_height;
    Some(((beside, cy), "start"))
}

/// The glyph the standard gives a node that is not a box: the filled
/// circle a flow starts at or an n-ary connection meets at, the bar it
/// splits at, the diamond it chooses at, the crossed circle it stops at. A box has
/// no glyph -- it is drawn as a box.
fn glyph_of(shape: Shape, placed: &Placed) -> Option<String> {
    let (cx, cy) = centre_of(placed);
    let (w, h) = (placed.width, placed.height);
    Some(match shape {
        // a note and a box are both drawn with their text inside
        Shape::Note | Shape::Box | Shape::Package => return None,
        Shape::Initial | Shape::ConnectionDot => format!(
            "<circle class=\"initial\" cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"{:.1}\"/>\n",
            w / 2.0
        ),
        // the same dot inside a ring
        Shape::Final => format!(
            "<circle class=\"box\" cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"{:.1}\"/>\n\
             <circle class=\"initial\" cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"{:.1}\"/>\n",
            w / 2.0,
            w / 3.5
        ),
        Shape::Bar => format!(
            "<rect class=\"initial\" x=\"{:.1}\" y=\"{:.1}\" width=\"{w:.1}\" \
             height=\"{h:.1}\"/>\n",
            placed.x, placed.y
        ),
        Shape::Diamond => format!(
            "<path class=\"box\" d=\"M {cx:.1} {:.1} L {:.1} {cy:.1} L {cx:.1} {:.1} \
             L {:.1} {cy:.1} z\"/>\n",
            placed.y,
            placed.x + w,
            placed.y + h,
            placed.x
        ),
        // `terminate-node` is a circle with the cross inside it, corner
        // to corner of the square the circle is drawn round
        Shape::Cross => {
            let reach = w / 2.0 * std::f64::consts::FRAC_1_SQRT_2;
            format!(
                "<circle class=\"box\" cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"{:.1}\"/>\n\
                 <path class=\"rule\" d=\"M {:.1} {:.1} L {:.1} {:.1} M {:.1} {:.1} \
                 L {:.1} {:.1}\"/>\n",
                w / 2.0,
                cx - reach,
                cy - reach,
                cx + reach,
                cy + reach,
                cx + reach,
                cy - reach,
                cx - reach,
                cy + reach
            )
        }
    })
}

/// Do the two boxes share a band of the canvas -- that is, is one drawn
/// beside the other rather than above or below it?
fn alongside(one: &Placed, other: &Placed) -> bool {
    one.y < other.y + other.height && other.y < one.y + one.height
}

/// The gap under the row `node` sits in. Nothing is drawn there, so a line
/// can cross the whole width of the diagram along it.
fn band_below(layout: &Layout, node: usize, style: &Style) -> f64 {
    let row = &layout.placed[node];
    layout
        .placed
        .iter()
        .filter(|rect| alongside(rect, row))
        .map(|rect| rect.y + rect.height)
        .fold(f64::MIN, f64::max)
        + style.v_gap * 0.4
}

/// The gap over the row `node` sits in, the counterpart of [`band_below`].
fn band_above(layout: &Layout, node: usize, style: &Style) -> f64 {
    let row = &layout.placed[node];
    layout
        .placed
        .iter()
        .filter(|rect| alongside(rect, row))
        .map(|rect| rect.y)
        .fold(f64::MAX, f64::min)
        - style.v_gap * 0.4
}

/// Where a three-segment route should cross, for a line that would
/// otherwise run under a box. Returns the first candidate channel that
/// clears everything, and `None` when the straight line is already fine or
/// no candidate is any better -- a detour that still crosses a box is worth
/// nothing, and the straight line at least reads as a straight line.
fn channel_for(
    layout: &Layout,
    detour: ((f64, f64), (f64, f64)),
    candidates: &[f64],
) -> Option<f64> {
    // a detour leaves both boxes squarely through a border, so nothing is
    // excused here: a leg that turns back into its own box is no good either
    let (start, finish) = detour;
    candidates.iter().copied().find(|&channel| {
        !obstructed(
            layout,
            None,
            &[start, (start.0, channel), (finish.0, channel), finish],
        )
    })
}

/// Would the straight line between two boxes disappear under a third? The
/// line may start just inside a border once it has been shifted into its
/// lane, so its own two boxes do not count against it.
fn hidden(layout: &Layout, ends: (usize, usize), start: (f64, f64), finish: (f64, f64)) -> bool {
    obstructed(layout, Some(ends), &[start, finish])
}

/// How a line that cannot be drawn straight gets round what is in the way.
enum Detour<'a> {
    /// The layout engine already said where the line goes.
    Given(&'a [(f64, f64)]),
    /// One gap between the rows carries the whole crossing.
    Channel(f64),
    /// Two gaps do, joined by a column nothing is drawn in.
    Sidestep(f64),
}

/// The path the layout engine chose for one edge, where it chose one
/// worth drawing.
fn given(layout: &Layout, edge: usize) -> Option<&[(f64, f64)]> {
    layout
        .routes
        .get(edge)
        .map(Vec::as_slice)
        .filter(|walked| walked.len() >= 2)
}

/// An engine's route brought round to end at a port square that an
/// earlier line already settled, on `rect`, rather than at the border
/// point the engine chose for it.
///
/// The square may be on another border than the one the route came in
/// by -- the bottom, say, of a box the route reached from above -- and a
/// last leg drawn straight to it would run through the box and end on a
/// border with no port in sight. So the route is cut back a little from
/// where it met the box and joined to a point just outside the square by
/// square bends: one corner where that clears everything, else a lane
/// running round the box on one side. Of those, the one that runs
/// through the fewest boxes is drawn, and of equals, the shortest.
fn rejoin(
    layout: &Layout,
    route: &[(f64, f64)],
    (point, away): ((f64, f64), (f64, f64)),
    rect: &Placed,
    reach: f64,
) -> Vec<(f64, f64)> {
    let last = route.len() - 1;
    let met = route[last];
    if (met.0 - point.0).abs() < SAME && (met.1 - point.1).abs() < SAME {
        return route.to_vec();
    }
    // a little short of the border along the leg the engine came in on,
    // so the new bends start outside the box
    let before = route[last - 1];
    let leg = (met.0 - before.0).hypot(met.1 - before.1);
    let cut = along(met, before, reach.min(leg / 2.0));
    let out = (point.0 + away.0 * reach, point.1 + away.1 * reach);
    let ring = (
        rect.x - reach,
        rect.x + rect.width + reach,
        rect.y - reach,
        rect.y + rect.height + reach,
    );
    let candidates = [
        vec![(out.0, cut.1)],
        vec![(cut.0, out.1)],
        vec![(cut.0, ring.2), (out.0, ring.2)],
        vec![(cut.0, ring.3), (out.0, ring.3)],
        vec![(ring.0, cut.1), (ring.0, out.1)],
        vec![(ring.1, cut.1), (ring.1, out.1)],
    ];
    // the boxes round the square's own -- the parts that hold it -- hold
    // the whole of the new stretch as well, and cost it nothing
    let counted: Vec<&Placed> = layout
        .placed
        .iter()
        .filter(|other| {
            !(other.x < out.0
                && out.0 < other.x + other.width
                && other.y < out.1
                && out.1 < other.y + other.height)
        })
        .collect();
    candidates
        .into_iter()
        .map(|corners| {
            let mut walked = route[..last].to_vec();
            walked.push(cut);
            walked.extend(corners);
            walked.push(out);
            walked.push(point);
            walked.dedup_by(|one, other| {
                (one.0 - other.0).abs() < SAME && (one.1 - other.1).abs() < SAME
            });
            // a bend between two points in line with it is no bend, and
            // one the line comes back through is a spur
            let mut nth = 1;
            while nth + 1 < walked.len() {
                let (one, at, other) = (walked[nth - 1], walked[nth], walked[nth + 1]);
                let upright = (one.0 - at.0).abs() < SAME && (at.0 - other.0).abs() < SAME;
                let level = (one.1 - at.1).abs() < SAME && (at.1 - other.1).abs() < SAME;
                if upright || level {
                    walked.remove(nth);
                } else {
                    nth += 1;
                }
            }
            let under = counted
                .iter()
                .filter(|other| walked.windows(2).any(|leg| crosses(other, leg[0], leg[1])))
                .count();
            let length: f64 = walked
                .windows(2)
                .map(|leg| (leg[1].0 - leg[0].0).hypot(leg[1].1 - leg[0].1))
                .sum();
            (under, length, walked)
        })
        .min_by(|one, other| one.0.cmp(&other.0).then_with(|| one.1.total_cmp(&other.1)))
        .map(|(_, _, walked)| walked)
        .expect("a way round")
}

/// One line worked out but not yet written.
struct Wire {
    walked: Vec<(f64, f64)>,
    marker: String,
    class: String,
    /// Written as a `<line>` where nothing runs across it: it is what a
    /// line with no bend in it has always been drawn as, and a `<path>`
    /// saying the same thing would change every drawing that has none.
    straight: bool,
}

/// Hold a line back until every line is known, remembering its runs for
/// the names set beside them as [`note`] does.
fn hold(
    wires: &mut Vec<Wire>,
    drawn: &mut Vec<Leg>,
    walked: &[(f64, f64)],
    (marker, class): (String, String),
    straight: bool,
) {
    note(drawn, walked);
    wires.push(Wire {
        walked: walked.to_vec(),
        marker,
        class,
        straight,
    });
}

/// One crossing drawn as a hop: where along the run it stands, and how
/// far it reaches to either side of that.
struct Hop {
    at: f64,
    reach: f64,
}

/// How near two coordinates have to be to be the same one. The drawing
/// is written to a tenth of a pixel, so two that round to one number are
/// one number here as well.
const SAME: f64 = 0.05;

/// How far a hop reaches either side of the line it steps over, which is
/// also how high it stands.
///
/// A third of the font, so it reads as a hop at the size the drawing is
/// written at: smaller and it is a thickening of the line, larger and it
/// is a bend the route never made.
fn hop_reach(style: &Style) -> f64 {
    style.font_size / 3.0
}

/// Is the run drawn along the page?
fn level(one: (f64, f64), other: (f64, f64)) -> bool {
    (one.1 - other.1).abs() < SAME && (one.0 - other.0).abs() > SAME
}

/// And is it drawn down it?
fn upright(one: (f64, f64), other: (f64, f64)) -> bool {
    (one.0 - other.0).abs() < SAME && (one.1 - other.1).abs() > SAME
}

/// Where other lines run across `wires[mine]`, run by run and in the
/// order that run travels.
///
/// Only a level run hops. Which of two lines steps over the other has to
/// be the same answer wherever they meet, or a crossing is drawn twice or
/// not at all -- and level over upright is the way a hand draws it.
fn hops_along(wires: &[Wire], mine: usize, reach: f64) -> Vec<Vec<Hop>> {
    wires[mine]
        .walked
        .windows(2)
        .map(|run| {
            let (one, other) = (run[0], run[1]);
            if !level(one, other) {
                return Vec::new();
            }
            let (left, right) = (one.0.min(other.0), one.0.max(other.0));
            let mut met: Vec<f64> = wires
                .iter()
                .enumerate()
                .filter(|&(at, _)| at != mine)
                .flat_map(|(_, wire)| wire.walked.windows(2))
                .filter(|leg| upright(leg[0], leg[1]))
                // A line that stops on this one meets it rather than
                // crossing it: two lines drawn to one port touch at the
                // square, and a hop there would say they do not. So the
                // crossing has to fall inside the upright run, and far
                // enough along this one that the arc has room before the
                // bend at either end.
                .filter(|leg| {
                    let (top, bottom) = (leg[0].1.min(leg[1].1), leg[0].1.max(leg[1].1));
                    one.1 > top + SAME
                        && one.1 < bottom - SAME
                        && leg[0].0 - reach > left
                        && leg[0].0 + reach < right
                })
                .map(|leg| leg[0].0)
                .collect();
            met.sort_by(f64::total_cmp);
            let mut hops: Vec<Hop> = Vec::new();
            for at in met {
                match hops.last_mut() {
                    // two crossings near enough that their arcs would run
                    // into one another are carried by a single arc wide
                    // enough for both, which still reads as one hop where
                    // two overlapping ones read as a scribble
                    Some(last) if at - reach <= last.at + last.reach => {
                        let from = last.at - last.reach;
                        *last = Hop {
                            at: (from + at + reach) / 2.0,
                            reach: (at + reach - from) / 2.0,
                        };
                    }
                    _ => hops.push(Hop { at, reach }),
                }
            }
            // found left to right; a run travelling the other way meets
            // them the other way round
            if one.0 > other.0 {
                hops.reverse();
            }
            hops
        })
        .collect()
}

/// A run of points as an SVG path, stepping over the lines that cross it.
///
/// A level or upright run is written with `H` or `V`, so that the numbers
/// a reader follows are the ones the layout decided and only one of them
/// changes at a time.
fn spelled(walked: &[(f64, f64)], hops: &[Vec<Hop>], rise: f64) -> String {
    let mut out = String::new();
    write!(out, "M {:.1} {:.1}", walked[0].0, walked[0].1).unwrap();
    for (at, run) in walked.windows(2).enumerate() {
        let (one, other) = (run[0], run[1]);
        let rightwards = other.0 > one.0;
        for hop in &hops[at] {
            // An arc turning clockwise steps up out of a run travelling
            // right, and one turning the other way up out of a run
            // travelling left: a hop stands over the line it crosses
            // whichever way the run is going. It is `reach` across and
            // `rise` high rather than round, so one widened to carry two
            // crossings is no taller than one carrying a single crossing.
            let (before, after) = match rightwards {
                true => (hop.at - hop.reach, hop.at + hop.reach),
                false => (hop.at + hop.reach, hop.at - hop.reach),
            };
            write!(
                out,
                " H {before:.1} A {:.1} {rise:.1} 0 0 {} {after:.1} {:.1}",
                hop.reach,
                u8::from(rightwards),
                one.1,
            )
            .unwrap();
        }
        if level(one, other) {
            write!(out, " H {:.1}", other.0)
        } else if upright(one, other) {
            write!(out, " V {:.1}", other.1)
        } else {
            write!(out, " L {:.1} {:.1}", other.0, other.1)
        }
        .unwrap();
    }
    out
}

/// Which border each box is left through on a detour, and the gap the line
/// runs along after it.
///
/// A line leaves a box on the side facing the other one: where the
/// layering has put a whole above its parts, it leaves downward and
/// arrives from above. Between boxes in one row there is no such side, and
/// both are left downward -- the one direction the canvas grows in.
fn facing_sides(
    layout: &Layout,
    edge: &Edge,
    style: &Style,
    lane_shift: f64,
    along: (f64, f64),
) -> Facing {
    let (from, to) = (&layout.placed[edge.from], &layout.placed[edge.to]);
    let (middle, other) = (from.x + from.width * along.0, to.x + to.width * along.1);
    if from.y + from.height <= to.y {
        return Facing {
            detour: ((middle, from.y + from.height), (other, to.y)),
            bands: (
                band_below(layout, edge.from, style) + lane_shift,
                band_above(layout, edge.to, style) - lane_shift,
            ),
        };
    }
    if to.y + to.height <= from.y {
        return Facing {
            detour: ((middle, from.y), (other, to.y + to.height)),
            bands: (
                band_above(layout, edge.from, style) - lane_shift,
                band_below(layout, edge.to, style) + lane_shift,
            ),
        };
    }
    Facing {
        detour: ((middle, from.y + from.height), (other, to.y + to.height)),
        bands: (
            band_below(layout, edge.from, style) + lane_shift,
            band_below(layout, edge.to, style) + lane_shift,
        ),
    }
}

/// Where a detour leaves its two boxes, and the gap each end runs along
/// after it.
struct Facing {
    detour: ((f64, f64), (f64, f64)),
    bands: (f64, f64),
}

/// A way round whole rows of boxes, for a line that cannot reach its
/// supertype through any one gap: up into the gap over its own row, along
/// to a column nothing is drawn in, up to the gap under the supertype, and
/// across to it. Returns the two gaps and the column between them.
fn sidestep(
    layout: &Layout,
    detour: ((f64, f64), (f64, f64)),
    (first, second): (f64, f64),
    style: &Style,
) -> Option<f64> {
    let (start, finish) = detour;
    if (first - second).abs() < f64::EPSILON {
        // both gaps are the same one, which [`channel_for`] has already tried
        return None;
    }
    let mut columns: Vec<f64> = layout
        .placed
        .iter()
        .flat_map(|rect| {
            [
                rect.x - style.h_gap / 2.0,
                rect.x + rect.width + style.h_gap / 2.0,
            ]
        })
        .chain([style.margin / 2.0, layout.width - style.margin / 2.0])
        // a column outside the canvas would take the line off the drawing
        .filter(|&column| {
            (style.margin / 2.0..=layout.width - style.margin / 2.0).contains(&column)
        })
        .collect();
    // the shortest way round is the one nearest the boxes it joins
    let middle = (start.0 + finish.0) / 2.0;
    columns.sort_by(|one, other| (one - middle).abs().total_cmp(&(other - middle).abs()));
    columns.into_iter().find(|&column| {
        !obstructed(
            layout,
            None,
            &[
                start,
                (start.0, first),
                (column, first),
                (column, second),
                (finish.0, second),
                finish,
            ],
        )
    })
}

/// Does a box get in the route's way, the `spare` pair aside?
fn obstructed(layout: &Layout, spare: Option<(usize, usize)>, route: &[(f64, f64)]) -> bool {
    layout.placed.iter().enumerate().any(|(other, rect)| {
        !spare.is_some_and(|(from, to)| other == from || other == to)
            && route.windows(2).any(|leg| crosses(rect, leg[0], leg[1]))
    })
}

/// Does the segment cross the inside of the rectangle? Used to tell a line
/// that merely passes near a box from one that disappears under it, so the
/// borders themselves do not count as a crossing.
fn crosses(rect: &Placed, one: (f64, f64), other: (f64, f64)) -> bool {
    through(rect, one, other) > 0.0
}

/// How much of the segment lies inside the rectangle. A line drawn along
/// a name strikes it out where one merely crossing it costs a letter, so
/// what the two are told apart by is how much of the line falls inside.
fn through(rect: &Placed, (x1, y1): (f64, f64), (x2, y2): (f64, f64)) -> f64 {
    const GRAZE: f64 = 1.0;
    let (dx, dy) = (x2 - x1, y2 - y1);
    let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
    let sides = [
        (-dx, x1 - (rect.x + GRAZE)),
        (dx, rect.x + rect.width - GRAZE - x1),
        (-dy, y1 - (rect.y + GRAZE)),
        (dy, rect.y + rect.height - GRAZE - y1),
    ];
    for (towards, room) in sides {
        if towards == 0.0 {
            // parallel to this side: outside it means outside the box
            if room < 0.0 {
                return 0.0;
            }
        } else if towards < 0.0 {
            enter = enter.max(room / towards);
        } else {
            leave = leave.min(room / towards);
        }
    }
    (leave - enter).max(0.0) * dx.hypot(dy)
}

/// Where the names written beside a border -- a port's, a parameter's --
/// say `text`, as offsets of the closing `>` of each. The compartment line
/// for the same feature says its name too, so the text alone no longer
/// tells the two apart; the class they are written in does.
#[cfg(test)]
fn asides(svg: &str, text: &str) -> Vec<usize> {
    svg.match_indices(&format!(">{text}</text>"))
        .map(|(at, _)| at)
        .filter(|&at| {
            svg[..at]
                .rfind("<text ")
                .is_some_and(|tag| svg[tag..].starts_with("<text class=\"aside\""))
        })
        .collect()
}

/// The marker a centre-to-centre relation carries, and on which end.
/// A specialization never comes this way: it draws along the layering,
/// with its own hollow-triangle marker.
fn marker_of(relation: Relation) -> (Option<&'static str>, bool) {
    match relation {
        // drawn along the layering rather than centre to centre, but
        // the head it carries is a marker like any other
        Relation::Specialization => (Some("specialization"), false),
        Relation::Composition => (Some("composition"), true),
        // the same hollow triangle a subclassification carries, and for
        // a redefinition a bar across the line with it
        Relation::Subsetting => (Some("subsetting"), false),
        Relation::Redefinition => (Some("redefinition"), false),
        // and for what defines a usage the colon the notation writes
        // between the two, as a dot either side of the line
        Relation::Definition => (Some("definition"), false),
        // and for what a usage references, two pairs of them
        Relation::ReferenceSubsetting => (Some("reference-subsetting"), false),
        // what the owner refers to but is not made of: the same diamond,
        // left hollow, which is how a drawing has told the two apart
        // since long before SysML
        Relation::Reference => (Some("reference"), true),
        // `aflow-succession` is dashed where `transition` and the
        // `st-succession` of the state figures are plain, and
        // `binary-dependency` is dashed too; all carry the arrowhead a
        // transition does. So do `allocate-relationship` and the edges
        // that are one figure with a keyword each -- `assert`, `assume`,
        // `require`, `perform`, `exhibit`, `event`, `satisfy`, `verify`,
        // `frame` and `include`, which the specification draws solid.
        Relation::Transition
        | Relation::Succession
        | Relation::StateSuccession
        | Relation::Allocation
        | Relation::Assert
        | Relation::Assume
        | Relation::Require
        | Relation::Perform
        | Relation::Exhibit
        | Relation::Verify
        | Relation::Frame
        | Relation::Include
        | Relation::Event
        | Relation::Satisfy
        // `import` and `expose-r` are the dashed line with the same head
        | Relation::Import
        | Relation::Expose
        | Relation::Dependency => (Some("transition"), false),
        // `portion-relationship` marks the whole the way a composition
        // does, with a filled glyph of its own
        Relation::Portion => (Some("portion"), true),
        // the circled plus at the namespace that owns what the line
        // reaches
        Relation::Membership => (Some("membership"), true),
        // what flows has the filled head; a message has the open dart the
        // standard keeps for it
        Relation::Flow | Relation::SuccessionFlow => (Some("flow"), false),
        Relation::Message => (Some("message"), false),
        // `annotation-link` carries nothing at either end: which is the
        // note is plain from the shapes. So does
        // `n-ary-dependency-client-link`, since the dot is not what the
        // client depends on. A connection, an interface and a binding are
        // undirected, and what each is, its label says.
        _ => (None, false),
    }
}

/// The class the line itself is drawn in: what tells a dashed line from
/// a plain one, which is the notation's and not a skin's.
fn line_class(relation: Relation) -> &'static str {
    match relation {
        // `succession-flow` is the dashed line too, told from a
        // succession by the filled head a flow carries
        Relation::Succession | Relation::SuccessionFlow => "succession",
        Relation::Dependency
        | Relation::Annotation
        | Relation::Client
        | Relation::Import
        | Relation::Expose => "dependency",
        _ => "edge",
    }
}

/// The word a painted relation is written under, spelled as one:
/// `succession flow` is `succession-flow`.
fn relation_slug(relation: Relation) -> String {
    crate::skin::class_of(relation.name())
        .trim_start_matches("kind-")
        .to_string()
}

/// The class a painted relation is written under: `satisfy` is
/// `rel-satisfy`.
pub(crate) fn relation_class(relation: Relation) -> String {
    format!("rel-{}", relation_slug(relation))
}

/// The marker attribute and the class a relation is drawn with.
///
/// Where a skin paints the relation, the line says which relation it is
/// and points at the marker's own copy: a marker is referred to by name
/// and takes no colour from the line that refers to it, so a painted
/// line with the common marker would be a red line with a black head.
fn pen(relation: Relation, skin: &crate::Skin) -> (String, String) {
    let (marker, at_start) = marker_of(relation);
    let painted = skin.paints(relation);
    let marker = match marker {
        Some(id) => {
            let id = match painted {
                true => format!("{id}--{}", relation_slug(relation)),
                false => id.to_string(),
            };
            let side = if at_start { "start" } else { "end" };
            format!(" marker-{side}=\"url(#{id})\"")
        }
        None => String::new(),
    };
    let class = match painted {
        true => format!(
            " class=\"{} {}\"",
            line_class(relation),
            relation_class(relation)
        ),
        false => format!(" class=\"{}\"", line_class(relation)),
    };
    (marker, class)
}

/// Wrap `body` in the SVG shell every view shares: the canvas, the font and
/// the palette that travels with the document.
pub(crate) fn document(width: f64, height: f64, style: &Style, body: &str) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width:.0}\" height=\"{height:.0}\" \
         viewBox=\"0 0 {width:.0} {height:.0}\" font-family=\"{}\" \
         font-size=\"{:.0}\">",
        // a skin's font is CSS as its author wrote it, quotes and all --
        // `"Helvetica Neue", Arial` -- and written bare into the attribute
        // the first quote ended it, which left the drawing no SVG at all
        escape(&style.skin.font),
        style.font_size
    )
    .expect("writing to a String cannot fail");
    writeln!(out, "<style>\n{}</style>", style.skin.stylesheet()).unwrap();
    // Painted before anything else, and only where a skin paints one: a
    // drawing with no canvas of its own is transparent, which is what
    // one dropped into a page wants and what this always wrote.
    if style.skin.grounded() {
        writeln!(
            out,
            "<rect class=\"ground\" x=\"0\" y=\"0\" width=\"{width:.0}\" height=\"{height:.0}\"/>"
        )
        .unwrap();
    }
    out.push_str(body);
    writeln!(out, "</svg>").unwrap();
    out
}

/// Draw one box and, inside it, the parts it is assembled from.
/// The word a skin paints a box under: what the drawing writes in
/// guillemets, and `comment` for the folded note, which writes none.
fn kind_of(node: &Node) -> &str {
    match node.keyword.as_str() {
        "" if node.shape == Shape::Note => "comment",
        keyword => keyword,
    }
}

/// The group a box is drawn in, carrying its kind where a skin paints
/// that kind otherwise.
///
/// Only where it does: a drawing that says which kind every box is would
/// be a different file from the one this wrote before skins, and the
/// point of a default skin is that it is not.
fn group_of(node: &Node, style: &Style) -> (String, &'static str) {
    let kind = kind_of(node);
    match style.skin.tints(kind) {
        true => (
            format!("<g class=\"{}\">", crate::skin::class_of(kind)),
            "</g>",
        ),
        false => ("<g>".to_string(), "</g>"),
    }
}

/// Draw a package: the folder, with its name in the tab.
fn draw_package(
    out: &mut String,
    name: &str,
    (x, y, width, height): (f64, f64, f64, f64),
    style: &Style,
) {
    let tab = style.package_tab();
    // The tab widens as it descends, and is closed along the bottom, so it
    // reads as a tab of its own rather than as a step in the outline --
    // the folder as PlantUML and the UML tools before it have always drawn
    // it.
    let slant = style.package_slant();
    let notch = (style.name_width(name) + 2.0 * style.padding)
        .min(width - slant)
        .max(0.0);
    // a package writes no keyword, so a skin paints it under the word a
    // reader would use for it
    let wrapped = style.skin.tints("package");
    if wrapped {
        writeln!(out, "<g class=\"{}\">", crate::skin::class_of("package")).unwrap();
    }
    writeln!(
        out,
        "<path class=\"box\" d=\"M {x:.1} {y:.1} H {:.1} L {:.1} {:.1} H {:.1} V {:.1} \
         H {x:.1} z\"/>\n\
         <line class=\"rule\" x1=\"{x:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\"/>",
        x + notch,
        x + notch + slant,
        y + tab,
        x + width,
        y + height,
        y + tab,
        x + notch + slant,
        y + tab,
    )
    .unwrap();
    writeln!(
        out,
        "<text class=\"name\" x=\"{:.1}\" y=\"{:.1}\">{}</text>",
        x + style.padding,
        y + 0.5 * style.padding + 0.75 * style.line_height,
        escape(name)
    )
    .unwrap();
    if wrapped {
        writeln!(out, "</g>").unwrap();
    }
}

fn draw_box(out: &mut String, node: &Node, rect: (f64, f64, f64, f64), style: &Style) {
    let (x, y, width, height) = rect;
    if node.shape == Shape::Package {
        return draw_package(out, &node.name, rect, style);
    }
    // a control node inside a box is the same bar or diamond it is outside
    // one
    let whole = Placed {
        node: 0,
        x,
        y,
        width,
        height,
    };
    if let Some(glyph) = glyph_of(node.shape, &whole) {
        out.push_str(&glyph);
        if let Some((put, anchor)) = marker_name(node, &whole, style) {
            label_at(out, put, anchor, &node.name);
        }
        return;
    }
    // `comment-node` is the folded-corner note, holding its text and
    // nothing else -- no keyword line, no compartments
    if node.shape == Shape::Note {
        let fold = style.line_height;
        let wrapped = style.skin.tints(kind_of(node));
        if wrapped {
            writeln!(out, "{}", group_of(node, style).0).unwrap();
        }
        writeln!(
            out,
            "<path class=\"box\" d=\"M {x:.1} {y:.1} H {:.1} L {:.1} {:.1} V {:.1} \
             H {x:.1} z\"/>\n\
             <path class=\"rule\" fill=\"none\" d=\"M {:.1} {y:.1} V {:.1} H {:.1}\"/>",
            x + width - fold,
            x + width,
            y + fold,
            y + height,
            x + width - fold,
            y + fold,
            x + width,
        )
        .unwrap();
        let mut line = y + style.padding + 0.75 * style.line_height;
        if !node.keyword.is_empty() {
            writeln!(
                out,
                "<text class=\"keyword\" x=\"{:.1}\" y=\"{line:.1}\">\u{ab}{}\u{bb}</text>",
                x + style.padding,
                escape(&node.keyword)
            )
            .unwrap();
            line += style.line_height;
        }
        // the text of a comment, or what a metadata usage was declared as
        // and the values it sets
        for written in std::iter::once(node.name.clone()).chain(lines(node).map(Feature::label)) {
            writeln!(
                out,
                "<text class=\"feature\" x=\"{:.1}\" y=\"{line:.1}\">{}</text>",
                x + style.padding,
                escape(&written)
            )
            .unwrap();
            line += style.line_height;
        }
        if wrapped {
            writeln!(out, "</g>").unwrap();
        }
        return;
    }
    {
        let placed = Placed {
            node: 0,
            x,
            y,
            width,
            height,
        };
        let centre = placed.x + placed.width / 2.0;
        let header = placed.y + style.padding;

        writeln!(
            out,
            "{}\n<rect class=\"box{}\" x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"{}\"/>",
            group_of(node, style).0,
            // `part-ref`, `state-ref`, `action-ref`: the same figure
            // with its border broken
            if node.dashed { " ref" } else { "" },
            placed.x,
            placed.y,
            placed.width,
            placed.height,
            // the notation rounds usages and leaves definitions square
            if node.rounded { 10 } else { 0 }
        )
        .unwrap();
        // `send-action-node` carries a small arrow-ended flag in its corner
        // and `accept-action-node` the notched one that fits it
        let flag = match &node.keyword {
            keyword if keyword.ends_with("send action") => Some("h 7 l 3 3.5 l -3 3.5 h -7 z"),
            keyword if keyword.ends_with("accept action") => Some("h 10 v 7 h -10 l 3 -3.5 z"),
            _ => None,
        };
        if let Some(flag) = flag {
            writeln!(
                out,
                "<path class=\"initial\" d=\"M {:.1} {:.1} {flag}\"/>",
                placed.x + 0.8 * style.padding,
                placed.y + 0.5 * style.padding,
            )
            .unwrap();
        }
        writeln!(
            out,
            "<text class=\"keyword\" x=\"{centre:.1}\" y=\"{:.1}\" text-anchor=\"middle\">\u{ab}{}\u{bb}</text>",
            header + 0.75 * style.line_height,
            escape(&node.keyword)
        )
        .unwrap();
        writeln!(
            out,
            "<text class=\"name{}\" x=\"{centre:.1}\" y=\"{:.1}\" \
             text-anchor=\"middle\">{}</text>",
            // UML sets an abstract classifier's name in italic
            if node.is_abstract { " abstract" } else { "" },
            header + 1.75 * style.line_height,
            escape(&node.name)
        )
        .unwrap();

        // the standard stacks labelled compartments under the name:
        // `extended-def = extended-def-name-compartment compartment-stack`
        let mut top = header + 2.0 * style.line_height;
        for compartment in &node.compartments {
            let rule = top + style.padding / 2.0;
            // what a send, an accept or an assignment says stands under
            // its name with neither a rule nor a title over it
            if compartment.label.is_empty() {
                for (row, line) in compartment.lines.iter().enumerate() {
                    writeln!(
                        out,
                        "<text class=\"feature\" x=\"{centre:.1}\" y=\"{:.1}\" \
                         text-anchor=\"middle\">{}</text>",
                        top + style.padding + (row as f64 + 0.75) * style.line_height,
                        escape(&line.label())
                    )
                    .unwrap();
                }
                top += compartment_height(compartment, style);
                continue;
            }
            writeln!(
                out,
                "<line class=\"rule\" x1=\"{:.1}\" y1=\"{rule:.1}\" x2=\"{:.1}\" y2=\"{rule:.1}\"/>",
                placed.x,
                placed.x + placed.width
            )
            .unwrap();
            // every `*-compartment` figure sets its title in the middle
            // of the compartment, over lines that start at the left
            writeln!(
                out,
                "<text class=\"compartment\" x=\"{centre:.1}\" y=\"{:.1}\" \
                 text-anchor=\"middle\">{}</text>",
                top + style.padding + 0.75 * style.line_height,
                escape(compartment.label)
            )
            .unwrap();
            for (row, line) in compartment.lines.iter().enumerate() {
                writeln!(
                    out,
                    "<text class=\"feature\" x=\"{:.1}\" y=\"{:.1}\">{}</text>",
                    placed.x + 2.0 * style.padding,
                    top + style.padding + (row as f64 + 1.75) * style.line_height,
                    escape(&line.label())
                )
                .unwrap();
            }
            top += compartment_height(compartment, style);
        }
        writeln!(out, "</g>").unwrap();
    }
    let inners = child_boxes(node, rect, style);
    bodies(out, node, &inners, &whole, style);
    // the lines first, so the boxes paint over their ends -- the same
    // order the canvas itself is drawn in
    interconnections(out, node, &inners, style);
    for (child, inner) in node.children.iter().zip(inners) {
        draw_box(out, child, inner, style);
    }
}

/// The bodies an `if` or a loop is drawn in: `then-body`, `else-body` and
/// `loop-body`, each a rule with its title over the steps it holds, and a
/// rule between one body and the next.
fn bodies(
    out: &mut String,
    node: &Node,
    inners: &[(f64, f64, f64, f64)],
    rect: &Placed,
    style: &Style,
) {
    let row = inners.iter().map(|inner| inner.1).fold(f64::MAX, f64::min);
    let mut first = true;
    let mut at = 0;
    while at < node.children.len() {
        let heading = node.children[at].heading;
        let run = node.children[at..]
            .iter()
            .take_while(|child| child.heading == heading)
            .count();
        let (one, other) = (inners[at], inners[at + run - 1]);
        if let Some(heading) = heading {
            let top = row - style.line_height - style.padding / 2.0;
            if first {
                writeln!(
                    out,
                    "<line class=\"rule\" x1=\"{:.1}\" y1=\"{top:.1}\" x2=\"{:.1}\" y2=\"{top:.1}\"/>",
                    rect.x,
                    rect.x + rect.width
                )
                .unwrap();
            } else {
                let x = (inners[at - 1].0 + inners[at - 1].2 + one.0) / 2.0;
                writeln!(
                    out,
                    "<line class=\"rule\" x1=\"{x:.1}\" y1=\"{top:.1}\" x2=\"{x:.1}\" y2=\"{:.1}\"/>",
                    rect.y + rect.height
                )
                .unwrap();
            }
            first = false;
            writeln!(
                out,
                "<text class=\"compartment\" x=\"{:.1}\" y=\"{:.1}\" \
                 text-anchor=\"middle\">{heading}</text>",
                (one.0 + other.0 + other.2) / 2.0,
                row - 0.4 * style.line_height,
            )
            .unwrap();
        }
        at += run;
    }
}

/// What joins the parts drawn inside a box: the other half of
/// `interconnection-view`, drawn straight between the two children with
/// the same pen the canvas uses and a port square at each named end.
fn interconnections(out: &mut String, node: &Node, inners: &[(f64, f64, f64, f64)], style: &Style) {
    let placed = |at: usize| {
        let (x, y, width, height) = inners[at];
        Placed {
            node: at,
            x,
            y,
            width,
            height,
        }
    };
    // the names inside one box are written among themselves, and the
    // ones outside it are already down
    let mut written: Vec<Placed> = Vec::new();
    let row = inners
        .iter()
        .map(|&(_, y, _, height)| y + height)
        .fold(f64::MIN, f64::max);
    let detours = node.links.iter().filter(|link| skips(link)).count();
    let mut detoured = 0usize;
    let pair = |link: &Edge| (link.from.min(link.to), link.from.max(link.to));
    for (nth, link) in node.links.iter().enumerate() {
        let (from, to) = (placed(link.from), placed(link.to));
        let (marker, class) = pen(link.relation, &style.skin);
        // A line between two parts with others between them leaves the
        // bottom of the one, runs along a band of its own under the row,
        // and comes up into the other: drawn straight it ran behind the
        // parts between and read as a line through each of them.
        if skips(link) {
            let band = row + (detoured + 1) as f64 * band(style);
            detoured += 1;
            let (fx, tx) = skipping_feet(link, detoured - 1, detours, inners, style);
            let itself = link.from == link.to;
            let first = (fx, from.y + from.height);
            let second = (tx, to.y + to.height);
            writeln!(
                out,
                "<path{class} fill=\"none\" d=\"M {:.1} {:.1} V {band:.1} H {tx:.1} V {:.1}\"{marker}/>",
                first.0, first.1, second.1
            )
            .unwrap();
            if let Some(name) = &link.ends.0 {
                port(out, &mut written, first, (fx, band), name, None, style);
            }
            if let Some(name) = &link.ends.1 {
                port(out, &mut written, second, (tx, band), name, None, style);
            }
            match &link.label {
                // beside the loop, there being no room within it
                Some(label) if itself => label_at(
                    out,
                    (tx + 0.3 * style.line_height, band - 0.4 * style.line_height),
                    "start",
                    label,
                ),
                // over the band whichever way it runs: under the lowest of
                // them is the border of the box
                Some(label) => beside(
                    out,
                    ((fx + tx) / 2.0, band),
                    (fx.max(tx), band),
                    label,
                    style,
                ),
                None => {}
            }
            continue;
        }
        // lines between the same two parts are set one above another,
        // or they are drawn as one line with every name written on it
        let siblings: Vec<usize> = (0..node.links.len())
            .filter(|&other| pair(&node.links[other]) == pair(link))
            .collect();
        let lane = siblings.iter().position(|&other| other == nth).unwrap_or(0);
        // -- as far apart as a line of text, or as the shorter border
        // has room for, so that every one still ends on both
        let room = from.height.min(to.height) - 2.0 * port_side(style);
        let step = style.line_height.min(room / siblings.len() as f64);
        let lift = (lane as f64 - (siblings.len() as f64 - 1.0) / 2.0) * step;
        let first = border_point(&from, centre_of(&to));
        let second = border_point(&to, centre_of(&from));
        let (first, second) = ((first.0, first.1 + lift), (second.0, second.1 + lift));
        writeln!(
            out,
            "<path{class} fill=\"none\" d=\"M {:.1} {:.1} L {:.1} {:.1}\"{marker}/>",
            first.0, first.1, second.0, second.1
        )
        .unwrap();
        if let Some(name) = &link.ends.0 {
            port(out, &mut written, first, second, name, None, style);
        }
        if let Some(name) = &link.ends.1 {
            port(out, &mut written, second, first, name, None, style);
        }
        if let Some(label) = &link.label {
            beside(
                out,
                ((first.0 + second.0) / 2.0, (first.1 + second.1) / 2.0),
                second,
                label,
                style,
            );
        }
    }
}

/// How far across the parts it joins the `nth` line run under the row of
/// them comes down and goes up again.
///
/// One that comes back to the part it leaves goes down, along and up
/// again beside itself: the loop a state's own transition is drawn as.
fn skipping_feet(
    link: &Edge,
    nth: usize,
    of: usize,
    inners: &[(f64, f64, f64, f64)],
    style: &Style,
) -> (f64, f64) {
    let spread = (nth as f64 - (of as f64 - 1.0) / 2.0) * port_side(style);
    let foot = |at: usize| inners[at].0 + inners[at].2 / 2.0 + spread;
    match link.from == link.to {
        true => (foot(link.from) - SELF_REACH, foot(link.to) + SELF_REACH),
        false => (foot(link.from), foot(link.to)),
    }
}

/// Where every such line inside one box comes down and goes up.
fn skipping_legs(node: &Node, inners: &[(f64, f64, f64, f64)], style: &Style) -> Vec<f64> {
    let skipping: Vec<&Edge> = node.links.iter().filter(|link| skips(link)).collect();
    skipping
        .iter()
        .enumerate()
        .flat_map(|(nth, link)| {
            let (one, other) = skipping_feet(link, nth, skipping.len(), inners, style);
            [one, other]
        })
        .collect()
}

/// For each edge, its perpendicular offset factor and how many edges share
/// its pair of boxes. Edges of one pair are spread symmetrically about the
/// straight line between them.
fn lanes(diagram: &Diagram) -> Vec<(f64, usize)> {
    let pair = |edge: &Edge| (edge.from.min(edge.to), edge.from.max(edge.to));
    let mut total: HashMap<(usize, usize), usize> = HashMap::new();
    for edge in &diagram.edges {
        *total.entry(pair(edge)).or_default() += 1;
    }
    let mut taken: HashMap<(usize, usize), usize> = HashMap::new();
    diagram
        .edges
        .iter()
        .map(|edge| {
            let siblings = total[&pair(edge)];
            let slot = taken.entry(pair(edge)).or_default();
            let index = *slot;
            *slot += 1;
            (index as f64 - (siblings as f64 - 1.0) / 2.0, siblings)
        })
        .collect()
}

/// Where along a supertype's border each specialization lands, as a
/// fraction of its width. Subtypes are spread evenly so their arrowheads
/// stay apart; anything else arrives at the middle.
fn arrivals(diagram: &Diagram) -> Vec<f64> {
    let mut total: HashMap<usize, usize> = HashMap::new();
    for edge in &diagram.edges {
        if edge.relation == Relation::Specialization {
            *total.entry(edge.to).or_default() += 1;
        }
    }
    let mut taken: HashMap<usize, usize> = HashMap::new();
    diagram
        .edges
        .iter()
        .map(|edge| {
            if edge.relation != Relation::Specialization {
                return 0.5;
            }
            let slot = taken.entry(edge.to).or_default();
            let index = *slot;
            *slot += 1;
            (index as f64 + 1.0) / (total[&edge.to] as f64 + 1.0)
        })
        .collect()
}

/// Where along each border a detour sets out from and comes back to, as
/// a fraction of the width.
///
/// Every detour leaving one box would otherwise set out from the middle
/// of it, so two of them pile their markers -- and the squares of any
/// ports they name -- on the one point. They are spread the way subtypes
/// arriving at one supertype are.
fn departures(diagram: &Diagram) -> Vec<(f64, f64)> {
    let spread = |edge: &Edge| edge.relation != Relation::Specialization && edge.from != edge.to;
    let mut total: HashMap<usize, usize> = HashMap::new();
    for edge in diagram.edges.iter().filter(|edge| spread(edge)) {
        *total.entry(edge.from).or_default() += 1;
        *total.entry(edge.to).or_default() += 1;
    }
    let mut taken: HashMap<usize, usize> = HashMap::new();
    diagram
        .edges
        .iter()
        .map(|edge| {
            if !spread(edge) {
                return (0.5, 0.5);
            }
            let mut share = |at: usize| {
                let slot = taken.entry(at).or_default();
                let index = *slot;
                *slot += 1;
                (index as f64 + 1.0) / (total[&at] as f64 + 1.0)
            };
            (share(edge.from), share(edge.to))
        })
        .collect()
}

/// How far apart to hold edges sharing a pair of boxes.
///
/// A line has to leave through a border, so the whole spread must fit within
/// the extent the two boxes share. Enough of them and the preferred spacing
/// would push the outermost lines clear off the boxes entirely.
fn lane_spacing(from: &Placed, to: &Placed, siblings: usize, style: &Style) -> f64 {
    let spread = (siblings as f64 - 1.0).max(1.0);
    let room = from.height.min(to.height).min(from.width).min(to.width) * 0.8;
    (room / spread).min(style.line_height)
}

/// The ports a box declares, drawn on its border with their labels.
///
/// They are spread over the left and right sides, top to bottom, which
/// is where a reader looks for them and where the gap between columns
/// leaves room for a name.
fn border_ports(
    out: &mut String,
    written: &mut Vec<Placed>,
    places: &[Placement<'_>],
    at: usize,
    landings: &[Leaving],
    style: &Style,
) {
    for place in places {
        // where the line for this port did not run straight it left by
        // a border of its own choosing, and said so
        let bent = landings
            .iter()
            .find(|landing| landing.at == at && landing.name == place.feature.name);
        // `port-label = QualifiedName (':' QualifiedName)?`: the name
        // alone, because every port drawn on a border was read out of
        // the box's own ports compartment, which says the type an inch
        // away. Saying it twice only gives a line more to run through.
        marked(
            out,
            written,
            Marked {
                at: bent.map_or(place.at, |landing| landing.point),
                toward: bent.map_or(place.toward, |landing| landing.toward),
                peer: place.peer,
                name: &place.feature.name,
                direction: place.feature.direction,
                rounded: place.rounded,
            },
            style,
        );
    }
}

/// The port a connection end names, where the box declares one by that
/// name: the middle of the square it is drawn as, and the way out of the
/// box through the border it sits on.
fn port_at(places: &[Placement<'_>], end: Option<&str>) -> Option<((f64, f64), (f64, f64))> {
    let end = end?;
    places
        .iter()
        .find(|place| place.feature.name == end)
        .map(|place| (place.at, place.away))
}

/// Where a port has already been settled, because an earlier line named
/// it: the same pair [`port_at`] gives, so that every line after the
/// first leaves the square rather than a point of its own.
fn anchored(anchors: &[Anchor], at: usize, end: Option<&str>) -> Option<((f64, f64), (f64, f64))> {
    let end = end?;
    anchors
        .iter()
        .find(|anchor| anchor.at == at && anchor.name == end)
        .map(|anchor| (anchor.point, anchor.away))
}

/// How wide the square the standard draws a port as is.
fn port_side(style: &Style) -> f64 {
    0.6 * style.line_height
}

/// Where a line that did not run straight left a box, and which port of
/// it the line was drawn to: what the square is moved onto, once every
/// line is down and the box's own ports come to be drawn.
struct Leaving {
    at: usize,
    name: String,
    point: (f64, f64),
    toward: (f64, f64),
}

/// Where one port's square ended up, so that the lines naming it after
/// the first are drawn to the same point.
///
/// A port is one square on one border. Which point that is depends on
/// how the first line naming it was drawn -- straight, and it is the
/// port's own place on the border; routed, and it is wherever the route
/// left the box -- so the first line settles it and the rest follow.
struct Anchor {
    at: usize,
    name: String,
    point: (f64, f64),
    away: (f64, f64),
}

/// One port on a border: what it is, where it sits, and the point its
/// name reads towards.
struct Placement<'a> {
    feature: &'a Feature,
    at: (f64, f64),
    toward: (f64, f64),
    /// The way out of the box through the border the port sits on.
    away: (f64, f64),
    /// What the line leaving this port reaches, where one does.
    peer: Option<(f64, f64)>,
    /// A parameter, drawn as the rounded rectangle `param-l` has rather
    /// than the square of a port.
    rounded: bool,
}

/// Where each of a box's ports sits on its border, and which way its
/// name reads from there.
///
/// Worked out once and used twice: to draw the ports, and to end a
/// connection at the port it names rather than at a square of its own.
/// They alternate sides so a box with several does not stack them all
/// down one edge.
fn port_places<'a>(
    diagram: &'a Diagram,
    layout: &Layout,
    at: usize,
    lanes: &[(f64, usize)],
    style: &Style,
) -> Vec<Placement<'a>> {
    let placed = &layout.placed[at];
    let node = &diagram.nodes[placed.node];
    // An action's parameters sit on its border exactly as a part's ports
    // do -- `param-l | param-r | param-t | param-b` against `port-l ...`
    // -- and are drawn rounded rather than square.
    let listed: Vec<(&Feature, bool)> = node
        .compartments
        .iter()
        .filter_map(|compartment| match compartment.label {
            "ports" => Some((compartment, false)),
            "parameters" => Some((compartment, true)),
            _ => None,
        })
        .flat_map(|(compartment, rounded)| {
            compartment.lines.iter().map(move |line| (line, rounded))
        })
        .collect();

    // A port faces whatever it is connected to -- the standard puts one
    // on any of the four sides, and the side a reader expects is the
    // one the line comes from. A port nothing reaches falls back to the
    // sides a name has room to grow out of.
    // Which port faces a line is settled before any of them is placed:
    // the ones that face nothing are spread evenly down the side they
    // fall on, and how far apart that is depends on how many there are.
    let wired: Vec<Option<(usize, usize)>> = listed
        .iter()
        .map(|(feature, _)| {
            diagram.edges.iter().enumerate().find_map(|(index, edge)| {
                // a line inside the box comes to the port from behind
                // and turns it to face nothing
                if edge.from == edge.to && edge.inside != (None, None) {
                    return None;
                }
                let (mine, theirs) = match (edge.from == at, edge.to == at) {
                    (true, _) => (0, edge.to),
                    (_, true) => (1, edge.from),
                    _ => return None,
                };
                let named = if mine == 0 {
                    &edge.ends.0
                } else {
                    &edge.ends.1
                };
                (named.as_deref() == Some(feature.name.as_str())).then_some((index, theirs))
            })
        })
        .collect();
    let free = wired.iter().filter(|joined| joined.is_none()).count();

    let mut placements = Vec::new();
    let mut spare = 0usize;
    for ((feature, rounded), joined) in listed.into_iter().zip(wired) {
        let peer = joined.map(|(_, theirs)| centre_of(&layout.placed[theirs]));
        let (point, away) = match joined {
            // Two features of one type face the same point of the
            // border, and the shift that keeps their lines apart has to
            // keep their squares apart too. It runs along the border
            // rather than across the line: that is the one direction a
            // square can be moved in and still straddle the border.
            Some((index, theirs)) => {
                let other = &layout.placed[theirs];
                let (point, away) = facing(placed, centre_of(other));
                let (lane, siblings) = lanes[index];
                let slide = lane * lane_spacing(placed, other, siblings, style);
                (slid(placed, point, away, slide), away)
            }
            None => {
                // they alternate sides, so the left takes the odd one
                // out; each side is then divided into as many equal
                // steps as it has ports, plus one
                let left = spare.is_multiple_of(2);
                let down = placed.y
                    + (spare / 2 + 1) as f64 * placed.height
                        / (if left { free.div_ceil(2) } else { free / 2 } + 1) as f64;
                spare += 1;
                let x = if left {
                    placed.x
                } else {
                    placed.x + placed.width
                };
                ((x, down), (if left { -1.0 } else { 1.0 }, 0.0))
            }
        };
        placements.push(Placement {
            feature,
            at: point,
            toward: (point.0 + away.0 * 8.0, point.1 + away.1 * 8.0),
            away,
            peer,
            rounded,
        });
    }
    // Two features can face two boxes that lie the same way and come to
    // the same point of the border. Spread whatever has piled up along
    // the border it sits on -- the lines follow, because this is where
    // they are told the port is.
    let points: Vec<(f64, f64)> = placements.iter().map(|place| place.at).collect();
    for pile in piles(&points).into_iter().filter(|pile| pile.len() > 1) {
        let spread = (pile.len() as f64 - 1.0) / 2.0;
        for (nth, &which) in pile.iter().enumerate() {
            let place = &mut placements[which];
            let slide = (nth as f64 - spread) * style.line_height;
            place.at = slid(placed, place.at, place.away, slide);
            place.toward = (
                place.at.0 + place.away.0 * 8.0,
                place.at.1 + place.away.1 * 8.0,
            );
        }
    }
    placements
}

/// How near two points have to be to count as one place. The drawing is
/// written out to a tenth of a pixel, so anything closer than half of one
/// lands on the same spot however the arithmetic came out.
const TOGETHER: f64 = 0.5;

/// The points that came out on top of each other, as groups of indices
/// into `points`.
///
/// Rounding each point into a bucket instead would separate two points a
/// tenth of a pixel apart whenever a bucket boundary happened to fall
/// between them, and leave their squares drawn over one another.
fn piles(points: &[(f64, f64)]) -> Vec<Vec<usize>> {
    let mut piles: Vec<Vec<usize>> = Vec::new();
    for (nth, &at) in points.iter().enumerate() {
        let together = piles.iter_mut().find(|pile| {
            let first = points[pile[0]];
            (first.0 - at.0).abs() < TOGETHER && (first.1 - at.1).abs() < TOGETHER
        });
        match together {
            Some(pile) => pile.push(nth),
            None => piles.push(vec![nth]),
        }
    }
    piles
}

/// An end of a line pulled back to the outer face of the square a port
/// is drawn as, where the end names one.
///
/// The square straddles the border the line sets out from, so a line
/// drawn to the border itself runs under it, and what it carries there
/// -- a composition's diamond, a reference's -- is drawn half inside the
/// square. `at_port` holds a straight line off by the same half square.
fn off_port(at: (f64, f64), toward: (f64, f64), is_port: bool, style: &Style) -> (f64, f64) {
    if is_port {
        along(at, toward, port_side(style) / 2.0)
    } else {
        at
    }
}

/// The point `by` along from `from` towards `to`.
fn along(from: (f64, f64), to: (f64, f64), by: f64) -> (f64, f64) {
    let (dx, dy) = heading(from, to);
    (from.0 + dx * by, from.1 + dy * by)
}

/// The direction from `at` towards `toward`, as a unit vector. `max`
/// keeps it finite when the two points coincide.
fn heading(at: (f64, f64), toward: (f64, f64)) -> (f64, f64) {
    let (dx, dy) = (toward.0 - at.0, toward.1 - at.1);
    let length = dx.hypot(dy).max(f64::EPSILON);
    (dx / length, dy / length)
}

/// A point on a box's border, slid `by` along it.
///
/// It slides rightwards on a top or bottom border and downwards on a left
/// or right one -- one direction per border, so both ends of a line slide
/// the same way rather than splaying it -- and stops at the corner, since
/// past that there is no border left to sit on.
fn slid(rect: &Placed, at: (f64, f64), away: (f64, f64), by: f64) -> (f64, f64) {
    let along = (away.1.abs(), away.0.abs());
    (
        (at.0 + along.0 * by).clamp(rect.x, rect.x + rect.width),
        (at.1 + along.1 * by).clamp(rect.y, rect.y + rect.height),
    )
}

/// Where on a box's border a port facing `peer` sits, and which way its
/// name reads from there.
fn facing(placed: &Placed, peer: (f64, f64)) -> ((f64, f64), (f64, f64)) {
    let point = border_point(placed, peer);
    let centre = centre_of(placed);
    let (dx, dy) = (point.0 - centre.0, point.1 - centre.1);
    let away = if dx.abs() * placed.height >= dy.abs() * placed.width {
        (dx.signum(), 0.0)
    } else {
        (0.0, dy.signum())
    };
    (point, away)
}

/// Draw the port a connection attaches to: a small square centred on the
/// box border at `at`, with its name set just clear of it along the edge
/// and `across` (-1 or 1) to one side of it.
fn port(
    out: &mut String,
    written: &mut Vec<Placed>,
    at: (f64, f64),
    toward: (f64, f64),
    name: &str,
    direction: Option<&str>,
    style: &Style,
) {
    marked(
        out,
        written,
        Marked {
            at,
            toward,
            // the line runs straight to the other end, so the name has a
            // side of it to be kept off
            peer: Some(toward),
            name,
            direction,
            rounded: false,
        },
        style,
    )
}

/// A port to draw: the square straddling a border, the name beside it,
/// and the direction the feature declares where it declares one.
struct Marked<'a> {
    /// The middle of the square, on the border it sits on.
    at: (f64, f64),
    /// A point the way out of the box, which the name is set beyond.
    toward: (f64, f64),
    /// What the line leaving the port reaches, where one does. The name
    /// goes on the other side of the port from it, so that the line does
    /// not run through the name it belongs to.
    peer: Option<(f64, f64)>,
    name: &'a str,
    direction: Option<&'a str>,
    rounded: bool,
}

/// How many rows out from its port a name may be set to clear one
/// already written before it stays where it belongs.
const ROWS: usize = 4;

/// The glyph straddling a border and the name beside it: `port-l` draws a
/// square, `param-l` the same rounded, and the direction arrow goes inside
/// either.
fn marked(out: &mut String, written: &mut Vec<Placed>, mark: Marked<'_>, style: &Style) {
    let Marked {
        at,
        toward,
        peer,
        name,
        direction,
        rounded,
    } = mark;
    let side = port_side(style);
    // `proxy-v`/`proxy-h` stand a filled disc in for what a name reaches
    // through the border rather than declares on it
    if name.contains('.') {
        writeln!(
            out,
            "<circle class=\"initial\" cx=\"{:.1}\" cy=\"{:.1}\" r=\"{:.1}\"/>",
            at.0,
            at.1,
            side / 2.0
        )
        .unwrap();
    } else {
        let corner = if rounded { side / 3.0 } else { 0.0 };
        writeln!(
            out,
            "<rect class=\"port\" x=\"{:.1}\" y=\"{:.1}\" width=\"{side:.1}\" \
             height=\"{side:.1}\" rx=\"{corner:.1}\"/>",
            at.0 - side / 2.0,
            at.1 - side / 2.0
        )
        .unwrap();
    }

    // `max` keeps the direction finite when the two boxes somehow coincide
    let (dx, dy) = (toward.0 - at.0, toward.1 - at.1);
    let length = dx.hypot(dy).max(f64::EPSILON);
    let (ux, uy) = (dx / length, dy / length);
    // The name is set just past the port and off to one side of it: the
    // side the line is not on, so that the line and what it carries --
    // a composition's diamond -- are not drawn over the name.
    let along = 0.45 * style.line_height;
    let (px, py) = (-uy, ux);
    let across = across_of(style)
        * match peer {
            Some(peer) => {
                let (dx, dy) = (peer.0 - at.0, peer.1 - at.1);
                if dx * px + dy * py >= 0.0 {
                    1.0
                } else {
                    -1.0
                }
            }
            None => 1.0,
        };
    // and it grows the way it was offset, so a long name never runs back
    // over the square it belongs to
    let anchored = |put: (f64, f64)| if put.0 >= at.0 { "start" } else { "end" };
    // Two ports on one border can sit closer together than their names
    // are long, and one name written over another leaves neither
    // readable. A name that would land on one already written is set a
    // row further out, along the way its own port faces, where it still
    // reads as that port's.
    let row = |(nth, off): (usize, f64)| {
        beside_point(at, (ux, uy), along + nth as f64 * style.line_height, off)
    };
    let put = (0..ROWS)
        // the side the line is not on comes first, and the other one is
        // still better than a name nobody can read
        .flat_map(|nth| [(nth, across), (nth, -across)])
        .map(row)
        .find(|&put| {
            let rect = text_box(put, anchored(put), name, style);
            !written.iter().any(|other| overlaps(&rect, other))
        })
        .unwrap_or(row((0, across)));
    let anchor = anchored(put);
    written.push(text_box(put, anchor, name, style));
    if let Some(direction) = direction {
        direction_arrow(out, at, (ux, uy), direction, side);
    }
    label_at(out, put, anchor, name);
}

/// The arrow the standard draws inside a port's square -- `pdh` on a left
/// or right border, `pdv` on a top or bottom one. `out` runs the way the
/// port faces, `in` runs back into the box it belongs to, and `inout` is
/// the one shaft with a head at each end.
fn direction_arrow(out: &mut String, at: (f64, f64), away: (f64, f64), direction: &str, side: f64) {
    let (reach, head) = (0.42 * side, 0.3 * side);
    let (fx, fy) = if direction == "in" {
        (-away.0, -away.1)
    } else {
        away
    };
    let tip = (at.0 + fx * reach, at.1 + fy * reach);
    let tail = (at.0 - fx * reach, at.1 - fy * reach);
    writeln!(
        out,
        "<path class=\"rule\" d=\"M {:.1} {:.1} L {:.1} {:.1}\"/>",
        tail.0, tail.1, tip.0, tip.1
    )
    .unwrap();
    arrowhead(out, tip, (fx, fy), head);
    if direction == "inout" {
        arrowhead(out, tail, (-fx, -fy), head);
    }
}

/// An open arrowhead at `tip`, opening back against the way it points.
fn arrowhead(out: &mut String, tip: (f64, f64), (ux, uy): (f64, f64), size: f64) {
    let (px, py) = (-uy * size * 0.7, ux * size * 0.7);
    writeln!(
        out,
        "<path class=\"tip\" d=\"M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}\"/>",
        tip.0 - ux * size + px,
        tip.1 - uy * size + py,
        tip.0,
        tip.1,
        tip.0 - ux * size - px,
        tip.1 - uy * size - py,
    )
    .unwrap();
}

/// Set `text` beside the point `at`, offset to one side of the line running
/// toward `toward`.
fn beside(out: &mut String, at: (f64, f64), toward: (f64, f64), text: &str, style: &Style) {
    let (dx, dy) = (toward.0 - at.0, toward.1 - at.1);
    let length = dx.hypot(dy).max(f64::EPSILON);
    beside_with(
        out,
        at,
        (dx / length, dy / length),
        0.0,
        "middle",
        style,
        text,
    );
}

/// How far off the line a label set beside it is put.
fn across_of(style: &Style) -> f64 {
    -0.7 * style.line_height
}

/// Shared placement: `along` the given direction from `at`, then off to one
/// side of it.
fn beside_with(
    out: &mut String,
    at: (f64, f64),
    (ux, uy): (f64, f64),
    along: f64,
    anchor: &str,
    style: &Style,
    text: &str,
) {
    label_at(
        out,
        beside_point(at, (ux, uy), along, across_of(style)),
        anchor,
        text,
    );
}

/// Where a label set beside a line through `at` running `(ux, uy)` goes:
/// `along` the line from there, then `across` to one side of it.
fn beside_point(at: (f64, f64), (ux, uy): (f64, f64), along: f64, across: f64) -> (f64, f64) {
    (
        at.0 + ux * along - uy * across,
        at.1 + uy * along + ux * across,
    )
}

/// One straight run of a line, as it was drawn.
type Leg = ((f64, f64), (f64, f64));

/// A name written along a line, and the run of it the name belongs to.
struct Aside {
    run: Leg,
    text: String,
}

/// Where what an end says of itself is written, and which end of the
/// words is there: beside an upright stretch, and over a level one.
fn role_spot(at: (f64, f64), toward: (f64, f64), style: &Style) -> ((f64, f64), &'static str) {
    let (ux, uy) = heading(at, toward);
    let out = 1.2 * style.line_height;
    let gap = 0.4 * style.line_height;
    if uy.abs() >= ux.abs() {
        ((at.0 + gap, at.1 + uy.signum() * out), "start")
    } else if ux > 0.0 {
        ((at.0 + out, at.1 - 0.7 * style.line_height), "start")
    } else {
        ((at.0 - out, at.1 - 0.7 * style.line_height), "end")
    }
}

/// Where else it may be written where something else is written there: on
/// the other side of the line, and then further along it, as far as the
/// stretch goes.
fn role_spots(
    at: (f64, f64),
    toward: (f64, f64),
    style: &Style,
) -> Vec<((f64, f64), &'static str)> {
    let (ux, uy) = heading(at, toward);
    let length = (toward.0 - at.0).hypot(toward.1 - at.1);
    let mut spots = Vec::new();
    for nth in 0..ROWS {
        let along = nth as f64 * style.line_height;
        if nth > 0 && along > length {
            break;
        }
        let from = (at.0 + ux * along, at.1 + uy * along);
        let (put, anchor) = role_spot(from, toward, style);
        spots.push((put, anchor));
        spots.push(match uy.abs() >= ux.abs() {
            true => ((2.0 * from.0 - put.0, put.1), "end"),
            false => ((put.0, 2.0 * from.1 - put.1), anchor),
        });
    }
    spots
}

/// Remember where a line went, leg by leg.
fn note(drawn: &mut Vec<Leg>, walked: &[(f64, f64)]) {
    drawn.extend(walked.windows(2).map(|leg| (leg[0], leg[1])));
}

/// Where along its run a name is tried, the middle first and the rest
/// outwards from it, so a name only moves where moving buys it
/// something.
const STOPS: [f64; 9] = [0.5, 0.4, 0.6, 0.3, 0.7, 0.2, 0.8, 0.1, 0.9];

/// Where a name written along a run goes: off to one side of it, and
/// along it to wherever the least of the name is covered.
fn clear_spot(aside: &Aside, drawn: &[Leg], taken: &[Placed], style: &Style) -> (f64, f64) {
    let (start, finish) = aside.run;
    let (dx, dy) = (finish.0 - start.0, finish.1 - start.1);
    // `max` keeps the direction finite when a run has no length at all
    let length = dx.hypot(dy).max(f64::EPSILON);
    let along = (dx / length, dy / length);
    let cost = |put: &(f64, f64)| covered(*put, &aside.text, drawn, taken, style);
    let spots = |across: &[f64]| {
        let mut spots = Vec::new();
        for stop in STOPS {
            let on = (start.0 + dx * stop, start.1 + dy * stop);
            // the side the name would fall on anyway comes first
            for &off in across {
                for side in [off, -off] {
                    spots.push(beside_point(on, along, 0.0, side));
                }
            }
        }
        spots
    };
    let best = |spots: Vec<(f64, f64)>| {
        spots
            .into_iter()
            .map(|put| (cost(&put), put))
            // ties go to the first, which is the stop nearest the middle
            .min_by(|(mine, _), (theirs, _)| {
                mine.0
                    .cmp(&theirs.0)
                    .then_with(|| mine.1.total_cmp(&theirs.1))
            })
            .expect("a stop to write the name at")
    };
    let hard_by = best(spots(&[across_of(style)]));
    if hard_by.0 .0 == 0 {
        return hard_by.1;
    }
    // Everywhere hard by the run is under a box or another name: a run can
    // be no longer than the gap between a package's border and a box
    // inside it. A name further off still reads as the line's, and one
    // under something else does not read at all.
    // (Beside an upright run, that is half of itself away.)
    let clear = -0.3 * style.line_height - style.text_width(&aside.text) / 2.0;
    let further: Vec<f64> = (1..ROWS)
        .map(|nth| across_of(style) - nth as f64 * style.line_height)
        .chain([clear])
        .collect();
    let off = best(spots(&further));
    match off.0 .0 < hard_by.0 .0 {
        true => off.1,
        false => hard_by.1,
    }
}

/// How much of a name set at `put` is lost, worst first: how many boxes
/// and other names are drawn over it, and then the length of line drawn
/// through the words.
///
/// The two do not trade against each other. A box is drawn after the
/// names and a name under one is not dimmed but gone, and two names on
/// one spot leave neither readable; a line through a name costs it the
/// letters it runs through and no more, and a name stands on a ground of
/// its own that keeps even those.
fn covered(
    put: (f64, f64),
    text: &str,
    drawn: &[Leg],
    taken: &[Placed],
    style: &Style,
) -> (usize, f64) {
    let rect = text_box(put, "middle", text, style);
    (
        taken.iter().filter(|other| overlaps(&rect, other)).count(),
        drawn
            .iter()
            .map(|&(one, other)| through(&rect, one, other))
            .sum(),
    )
}

/// The ground a name takes up, set at `at` and growing the way `anchor`
/// says. `node` names nothing here: only the four sides are ever read.
fn text_box(at: (f64, f64), anchor: &str, text: &str, style: &Style) -> Placed {
    let width = style.text_width(text);
    let x = match anchor {
        "start" => at.0,
        "end" => at.0 - width,
        // "middle", the anchor everything written along a line carries
        _ => at.0 - width / 2.0,
    };
    Placed {
        node: 0,
        x,
        y: at.1 - style.font_size / 2.0,
        width,
        height: style.font_size,
    }
}

/// Do two rectangles share any ground at all?
fn overlaps(one: &Placed, other: &Placed) -> bool {
    one.x < other.x + other.width
        && other.x < one.x + one.width
        && one.y < other.y + other.height
        && other.y < one.y + one.height
}

/// One line of text written over the drawing rather than inside a box,
/// anchored so that it grows the way it was put.
///
/// It is drawn on a ground of its own. [`clear_spot`] puts a name where
/// the least of it is covered, but a drawing can be dense enough that
/// every spot on a run has a line through it, and a name is what a
/// reader came to the line for. The lines are all down by the time any
/// name is written and the boxes are not, so the ground reaches back
/// over the lines and never over a box.
fn label_at(out: &mut String, (x, y): (f64, f64), anchor: &str, text: &str) {
    writeln!(
        out,
        "<text class=\"aside\" x=\"{x:.1}\" y=\"{y:.1}\" text-anchor=\"{anchor}\" \
         dominant-baseline=\"middle\">{}</text>",
        escape(text)
    )
    .unwrap();
}

/// How far down the canvas the line of a box that lists `name` is
/// written, where one does: the middle of the text, as [`draw_box`] sets
/// it.
fn line_height_of(node: &Node, placed: &Placed, name: &str, style: &Style) -> Option<f64> {
    let mut top = placed.y + style.padding + 2.0 * style.line_height;
    for compartment in &node.compartments {
        let listed = !compartment.label.is_empty();
        let row = compartment.lines.iter().position(|line| line.name == name);
        if let Some(row) = row.filter(|_| listed) {
            return Some(top + style.padding + (row as f64 + 1.5) * style.line_height);
        }
        top += compartment_height(compartment, style);
    }
    None
}

/// Bring the last point of a square path onto the border of the frame it
/// ends at: along the stretch it arrives by, to the side of the frame it
/// arrives from. Over the tab, that is the top of the tab.
fn land(walked: &mut [(f64, f64)], frame: &Placed, tab_width: f64, tab: f64) {
    let [.., before, last] = walked else {
        return;
    };
    let (right, bottom) = (frame.x + frame.width, frame.y + frame.height);
    if upright(*before, *last) {
        if before.1 <= frame.y {
            let over_tab = last.0 <= frame.x + tab_width;
            last.1 = if over_tab { frame.y - tab } else { frame.y };
        } else if before.1 >= bottom {
            last.1 = bottom;
        }
    } else if level(*before, *last) {
        if before.0 <= frame.x {
            last.0 = frame.x;
        } else if before.0 >= right {
            last.0 = right;
        }
    }
}

/// The shortest square path from the border of one rectangle to the
/// border of another, for a line the engine routed nowhere.
///
/// Straight where the two face each other across a gap, one bend where
/// they do not, and from the nearest side inwards where one holds the
/// other -- a package importing from a package inside it.
fn between(one: &Placed, other: &Placed) -> Vec<(f64, f64)> {
    let holds = |outer: &Placed, inner: &Placed| {
        outer.x <= inner.x
            && outer.y <= inner.y
            && outer.x + outer.width >= inner.x + inner.width
            && outer.y + outer.height >= inner.y + inner.height
    };
    for (outer, inner, outward) in [(one, other, false), (other, one, true)] {
        if !holds(outer, inner) {
            continue;
        }
        let (cx, cy) = centre_of(inner);
        // each side of the inner one, with how far the outer one's is
        let sides = [
            (inner.x - outer.x, (outer.x, cy), (inner.x, cy)),
            (
                outer.x + outer.width - inner.x - inner.width,
                (outer.x + outer.width, cy),
                (inner.x + inner.width, cy),
            ),
            (inner.y - outer.y, (cx, outer.y), (cx, inner.y)),
            (
                outer.y + outer.height - inner.y - inner.height,
                (cx, outer.y + outer.height),
                (cx, inner.y + inner.height),
            ),
        ];
        let (_, from, to) = sides
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .expect("a rectangle has four sides");
        return if outward {
            vec![to, from]
        } else {
            vec![from, to]
        };
    }
    let across = (
        one.x.max(other.x),
        (one.x + one.width).min(other.x + other.width),
    );
    let down = (
        one.y.max(other.y),
        (one.y + one.height).min(other.y + other.height),
    );
    let below = other.y >= one.y + one.height;
    let right = other.x >= one.x + one.width;
    let (leaves, arrives) = (
        if below { one.y + one.height } else { one.y },
        if below {
            other.y
        } else {
            other.y + other.height
        },
    );
    if across.0 < across.1 {
        let x = (across.0 + across.1) / 2.0;
        return vec![(x, leaves), (x, arrives)];
    }
    let (out, into) = (
        if right { one.x + one.width } else { one.x },
        if right {
            other.x
        } else {
            other.x + other.width
        },
    );
    if down.0 < down.1 {
        let y = (down.0 + down.1) / 2.0;
        return vec![(out, y), (into, y)];
    }
    let (x, y) = (centre_of(one).0, centre_of(other).1);
    vec![(x, leaves), (x, y), (into, y)]
}

fn centre_of(rect: &Placed) -> (f64, f64) {
    (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}

/// Where the segment from the centre of `rect` toward `target` crosses the
/// rectangle's border, so a line between two boxes stops at their edges
/// instead of running underneath them.
fn border_point(rect: &Placed, target: (f64, f64)) -> (f64, f64) {
    let (cx, cy) = centre_of(rect);
    let (dx, dy) = (target.0 - cx, target.1 - cy);
    let horizontal = rect.width / 2.0 / dx.abs();
    let vertical = rect.height / 2.0 / dy.abs();
    let scale = horizontal.min(vertical);
    if scale.is_finite() {
        (cx + dx * scale, cy + dy * scale)
    } else {
        // the two centres coincide: there is no direction to clip along
        (cx, cy)
    }
}

/// Escape the five characters that cannot appear literally in XML text,
/// and drop the ones it cannot carry at all.
///
/// A `doc` body is whatever the file put between the comment markers, so a
/// model can hand the drawing a form feed or a stray `NUL` -- and XML
/// admits no control character but tab, newline and return, not even as a
/// character reference. One of them in a name is the difference between a
/// drawing and a file no viewer will open. They are dropped rather than
/// stood in for: there is no glyph for a character that was never
/// printable. [`columns`] drops them too, so a box is measured on the text
/// drawn in it.
///
/// [`columns`]: crate::columns
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ if xml_carries(ch) => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Whether XML can hold `ch` at all.
///
/// `Char ::= #x9 | #xA | #xD | [#x20-#xD7FF] | [#xE000-#xFFFD] |
/// [#x10000-#x10FFFF]`. A Rust `char` is never a surrogate, so what the
/// production leaves out is the control characters below `#x20` and the
/// two non-characters that end the basic plane.
pub(crate) fn xml_carries(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r' | ' '..='\u{fffd}' | '\u{10000}'..)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::resolved;
    use crate::{definition_diagram, interconnection_diagram, layout, render, Node};
    use sysml_model::{ElementKind, Model, Value};

    fn svg_of(source: &str) -> String {
        let ws = resolved(source);
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        render(&diagram, &Style::default())
    }

    /// One definition of `source` drawn with nothing beside it, so that
    /// what it owns is listed in it and set on its border: beside the
    /// definition that types it, a feature is a node of its own.
    fn alone(source: &str, name: &str) -> Diagram {
        let ws = resolved(source);
        let only = ws
            .named_elements()
            .find(|(_, declared)| *declared == name)
            .map(|(id, _)| id)
            .unwrap();
        definition_diagram(ws.model(), &[only])
    }

    /// The drawing of `source` with lines put in by hand, each from one
    /// box to another by name and landing on the feature of the first it
    /// names. How a line is routed past a box, round to itself or onto a
    /// port's square is the renderer's whatever the line stands for, and
    /// a general view no longer draws the lines these were first written
    /// against -- a diamond from a definition to the definition typing
    /// one of its features.
    fn joined_by_hand(source: &str, lines: &[(&str, &str, Relation, Option<&str>)]) -> Diagram {
        let ws = resolved(source);
        let mut diagram = definition_diagram(ws.model(), &[ws.root()]);
        let at = |name: &str| {
            diagram
                .nodes
                .iter()
                .position(|node| node.name == name)
                .unwrap_or_else(|| panic!("no box named {name}"))
        };
        let added: Vec<crate::Edge> = lines
            .iter()
            .map(|&(from, to, relation, end)| crate::Edge {
                from: at(from),
                to: at(to),
                relation,
                roles: (None, None),
                frames: (None, None),
                inside: (None, None),
                ends: (end.map(str::to_string), None),
                label: None,
            })
            .collect();
        diagram.edges.extend(added);
        diagram
    }

    #[test]
    fn an_import_is_a_dashed_arrow_that_stops_on_the_frame() {
        // `import`: a dashed line, an open head, `'«' VisibilityIndicator?
        // 'import' '»'` on it -- to the package's frame, which is the
        // namespace node a package is
        let mut ws = resolved(
            "package Lib { part def L1; }\n\
             package User { private import Lib::*; part def U1; }\n",
        );
        let found: Vec<_> = ws
            .model()
            .descendants(ws.root())
            .into_iter()
            .filter(|&id| ws.model().kind(id).is_a(sysml_model::ElementKind::Import))
            .collect();
        let imports = found
            .into_iter()
            .filter_map(|id| Some((id, ws.import_of(id)?)))
            .collect();
        let diagram = crate::definition_diagram_with_imports(ws.model(), &[ws.root()], &imports);
        let style = Style::default();
        let layout = layout(&diagram, &style);
        let svg = to_svg(&diagram, &layout, &style);
        assert!(svg.contains(">\u{ab}private import\u{bb}*</text>"), "{svg}");
        let drawn = svg
            .lines()
            .find(|line| line.contains("class=\"dependency\""))
            .unwrap_or_else(|| panic!("no dashed line in {svg}"));
        assert!(drawn.contains("marker-end=\"url(#transition)\""), "{drawn}");
        // both ends are on the frames' borders: the body of each, under
        // its tab, or the top of the tab itself
        let numbers: Vec<f64> = drawn
            .split(['"', ' '])
            .filter_map(|word| word.parse().ok())
            .collect();
        let ends = [
            (numbers[0], numbers[1]),
            (numbers[numbers.len() - 2], numbers[numbers.len() - 1]),
        ];
        let on_a_frame = |(x, y): (f64, f64)| {
            layout.packages.iter().any(|frame| {
                let within = x >= frame.x - 0.1 && x <= frame.x + frame.width + 0.1;
                let tab = style.package_tab();
                within
                    && [frame.y, frame.y + tab, frame.y + frame.height]
                        .iter()
                        .any(|border| (y - border).abs() < 0.1)
            })
        };
        assert!(
            ends.into_iter().all(on_a_frame),
            "{drawn} {:?}",
            layout.packages
        );
    }

    #[test]
    fn a_line_nobody_routed_runs_from_border_to_border() {
        let rect = |x, y, width, height| place(0, x, y, width, height);
        // facing across a gap: straight
        assert_eq!(
            between(
                &rect(0.0, 0.0, 100.0, 50.0),
                &rect(20.0, 200.0, 100.0, 50.0)
            ),
            [(60.0, 50.0), (60.0, 200.0)]
        );
        assert_eq!(
            between(
                &rect(0.0, 0.0, 100.0, 50.0),
                &rect(300.0, 10.0, 100.0, 50.0)
            ),
            [(100.0, 30.0), (300.0, 30.0)]
        );
        // neither: one bend
        assert_eq!(
            between(
                &rect(0.0, 0.0, 100.0, 50.0),
                &rect(300.0, 200.0, 100.0, 50.0)
            ),
            [(50.0, 50.0), (50.0, 225.0), (300.0, 225.0)]
        );
        assert_eq!(
            between(
                &rect(300.0, 0.0, 100.0, 50.0),
                &rect(0.0, 10.0, 100.0, 50.0)
            ),
            [(300.0, 30.0), (100.0, 30.0)]
        );
        // one inside the other: from the nearest side in
        assert_eq!(
            between(
                &rect(0.0, 0.0, 400.0, 400.0),
                &rect(20.0, 100.0, 100.0, 50.0)
            ),
            [(0.0, 125.0), (20.0, 125.0)]
        );
        assert_eq!(
            between(
                &rect(20.0, 100.0, 100.0, 50.0),
                &rect(0.0, 0.0, 400.0, 400.0)
            ),
            [(20.0, 125.0), (0.0, 125.0)]
        );
        // and a route the engine ended short of the frame is brought to it
        let frame = rect(100.0, 100.0, 200.0, 100.0);
        let mut walked = vec![(250.0, 0.0), (250.0, 60.0)];
        land(&mut walked, &frame, 50.0, 20.0);
        assert_eq!(walked[1], (250.0, 100.0));
        let mut over_the_tab = vec![(120.0, 0.0), (120.0, 60.0)];
        land(&mut over_the_tab, &frame, 50.0, 20.0);
        assert_eq!(over_the_tab[1], (120.0, 80.0));
        // from a side, to that side
        let mut from_the_left = vec![(0.0, 150.0), (60.0, 150.0)];
        land(&mut from_the_left, &frame, 50.0, 20.0);
        assert_eq!(from_the_left[1], (100.0, 150.0));
        let mut from_the_right = vec![(400.0, 150.0), (360.0, 150.0)];
        land(&mut from_the_right, &frame, 50.0, 20.0);
        assert_eq!(from_the_right[1], (300.0, 150.0));
        // out of it, or of no length, it stays where it is
        let mut within = vec![(150.0, 150.0), (200.0, 150.0)];
        land(&mut within, &frame, 50.0, 20.0);
        assert_eq!(within[1], (200.0, 150.0));
        let mut slanted = vec![(0.0, 0.0), (60.0, 50.0)];
        land(&mut slanted, &frame, 50.0, 20.0);
        assert_eq!(slanted[1], (60.0, 50.0));
        let mut nowhere = vec![(60.0, 50.0)];
        land(&mut nowhere, &frame, 50.0, 20.0);
        assert_eq!(nowhere, [(60.0, 50.0)]);
    }

    #[test]
    fn what_an_end_says_of_itself_is_written_where_the_line_ends() {
        // `connection-graphical`: `rolename` and `multiplicity` at each end
        let ws = resolved(
            "part def A;\npart def Sys {\n\tpart a1 : A; part a2 : A;\n\
             \tconnect [1] src ::> a1 to [0..*] dst ::> a2;\n}\n",
        );
        let sys = ws
            .named_elements()
            .find(|(_, name)| *name == "Sys")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), sys);
        let svg = render(&diagram, &Style::default());
        assert_eq!(super::asides(&svg, "src [1]").len(), 1, "{svg}");
        assert_eq!(super::asides(&svg, "dst [0..*]").len(), 1, "{svg}");
        // and no square is drawn for an end that names no port
        assert!(!svg.contains("<rect class=\"port\""), "{svg}");
    }

    #[test]
    fn what_an_end_says_goes_beside_an_upright_stretch_and_over_a_level_one() {
        let style = Style::default();
        let (out, up) = (1.2 * style.line_height, 0.7 * style.line_height);
        let toward = |x, y| role_spot((100.0, 100.0), (x, y), &style);
        assert_eq!(
            toward(100.0, 200.0),
            ((100.0 + 0.4 * style.line_height, 100.0 + out), "start")
        );
        assert_eq!(toward(200.0, 100.0), ((100.0 + out, 100.0 - up), "start"));
        assert_eq!(toward(0.0, 100.0), ((100.0 - out, 100.0 - up), "end"));
        // and where that is taken, on the other side of the line and then
        // further along it, but never past the end of the stretch
        let spots = |x, y| super::role_spots((100.0, 100.0), (x, y), &style);
        let upright = spots(100.0, 200.0);
        assert_eq!(
            upright[1],
            ((100.0 - 0.4 * style.line_height, 100.0 + out), "end")
        );
        assert_eq!(upright[2].0 .1, 100.0 + out + style.line_height);
        assert_eq!(spots(105.0, 100.0)[1], ((100.0 + out, 100.0 + up), "start"));
        assert_eq!(spots(105.0, 100.0).len(), 2);
    }

    #[test]
    fn what_a_usage_references_is_drawn_with_a_head_of_its_own() {
        let svg = svg_of("package Q { part def B; part b1 : B; part b2 references b1; }\n");
        assert!(
            svg.contains("marker-end=\"url(#reference-subsetting)\""),
            "{svg}"
        );
    }

    #[test]
    fn an_import_the_engine_routed_nowhere_still_reaches_the_frame() {
        let mut ws = resolved(
            "package Lib { part def L1; }\n\
             package User { part def U1 { private import Lib::*; } }\n",
        );
        let import = ws
            .model()
            .descendants(ws.root())
            .into_iter()
            .find(|&id| ws.model().kind(id).is_a(ElementKind::Import))
            .unwrap();
        let imports = HashMap::from([(import, ws.import_of(import).unwrap())]);
        let diagram = crate::definition_diagram_with_imports(ws.model(), &[ws.root()], &imports);
        let style = Style::default();
        let drawn = |layout: &Layout| {
            to_svg(&diagram, layout, &style)
                .matches("class=\"dependency\"")
                .count()
        };
        // from a box to a frame
        let mut placed = crate::tests::routed_here(&diagram, &style);
        assert_eq!(drawn(&placed), 1);
        // and with no frame to reach there is no line
        placed.packages.clear();
        assert_eq!(drawn(&placed), 0);
    }

    #[test]
    fn a_line_inside_a_box_to_nothing_on_its_border_leaves_by_the_bottom() {
        let source = "port def P;\n\
             part def V { part a { port o : P; part x { port p : P; } bind o = x.p; } }\n";
        let ws = resolved(source);
        let v = ws
            .named_elements()
            .find(|(_, name)| *name == "V")
            .map(|(id, _)| id)
            .unwrap();
        let mut diagram = interconnection_diagram(ws.model(), v);
        assert_eq!(diagram.edges.len(), 1);
        let style = Style::default();
        let place = layout(&diagram, &style).placed[0];
        let bottom = format!(" {:.1} V", place.y + place.height);
        let named = render(&diagram, &style);
        diagram.edges[0].ends.0 = None;
        let unnamed = render(&diagram, &style);
        assert!(!named.contains(&bottom), "{named}");
        assert!(unnamed.contains(&bottom), "{unnamed}");
    }

    #[test]
    fn a_note_about_a_line_of_a_box_stops_at_that_line() {
        // `annotation-link` to an `element-inside-textual-compartment`
        let ws = resolved(
            "part def B { attribute u; attribute mass; }\n\
             comment about B::mass /* the mass of it */\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let layout = layout(&diagram, &style);
        let svg = to_svg(&diagram, &layout, &style);
        let b = &layout.placed[0];
        let y = line_height_of(&diagram.nodes[0], b, "mass", &style).expect("B lists mass");
        // the second line of the one compartment, and inside the box
        assert!(y > b.y && y < b.y + b.height);
        assert!(
            y > line_height_of(&diagram.nodes[0], b, "u", &style).unwrap(),
            "{y}"
        );
        assert_eq!(line_height_of(&diagram.nodes[0], b, "cost", &style), None);
        let link = svg
            .lines()
            .find(|line| line.contains("class=\"dependency\""))
            .unwrap_or_else(|| panic!("no link in {svg}"));
        assert!(link.contains(&format!("y2=\"{y:.1}\"")), "{link}");
        assert!(
            link.contains(&format!("x2=\"{:.1}\"", b.x))
                || link.contains(&format!("x2=\"{:.1}\"", b.x + b.width)),
            "{link}"
        );
    }

    const BOLTED: &str = "part def LugBolt;\npart def Wheel;\npart def Chassis;\n";
    const BOLTS: [(&str, &str, Relation, Option<&str>); 3] = [
        ("Wheel", "LugBolt", Relation::Composition, None),
        ("Chassis", "Wheel", Relation::Composition, None),
        ("Chassis", "LugBolt", Relation::Composition, None),
    ];

    /// A route that already ends at the square an earlier line settled is
    /// left as the engine drew it: there is nothing to bring round.
    #[test]
    fn a_route_that_ends_at_the_square_already_is_left_as_it_is() {
        let ws = resolved("part def A;\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let layout = layout(&diagram, &style);
        let rect = &layout.placed[0];
        let square = (rect.x, rect.y + rect.height / 2.0);
        let route = [(rect.x - 40.0, square.1), square];
        let away = (square.0 - 10.0, square.1);
        assert_eq!(
            rejoin(&layout, &route, (square, away), rect, style.padding),
            route
        );
    }

    /// The same drawing with its lines routed by the renderer rather
    /// than by ELK, which is how a swimlane view is drawn.
    fn svg_routed_here(source: &str) -> String {
        let ws = resolved(source);
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        to_svg(
            &diagram,
            &crate::tests::routed_here(&diagram, &style),
            &style,
        )
    }

    #[test]
    fn the_palette_is_written_in_colours_a_plain_renderer_can_read() {
        // librsvg and resvg -- between them, most of what opens a saved
        // drawing that is not a browser -- read no custom property. A
        // declaration whose `var()` they cannot resolve leaves the shape
        // in the initial paint, which is a black box with no outline and
        // a tree with no branches, so the stylesheet names none.
        let sheet = Style::default().skin.stylesheet();
        let css = sheet.as_str();
        assert!(!css.contains("var("), "{css}");
        assert!(!css.contains("--"), "{css}");
        // and the dark half is behind a query, which is what they skip
        let dark = css.find("prefers-color-scheme").expect("a dark palette");
        assert!(
            css[..dark].contains("#ffffff"),
            "the light half comes first"
        );
        assert!(css[dark..].contains("#1e1e1e"), "the dark half is inside");
    }

    #[test]
    fn draws_a_box_per_definition_and_a_line_per_specialization() {
        let svg = svg_of("part def A;\npart def B :> A;\n");
        assert_eq!(svg.matches("<rect class=\"box\"").count(), 2);
        assert_eq!(svg.matches("class=\"edge\"").count(), 1);
        assert!(svg.contains("marker-end=\"url(#specialization)\""));
        assert!(svg.contains("\u{ab}part def\u{bb}"));
    }

    #[test]
    fn a_channel_above_the_supertype_is_no_route_down_to_it() {
        // the last leg of such a route runs from over the supertype down
        // to its bottom border, straight through the box it is meant to
        // arrive at, so it is never one of the channels offered
        let boxes = |at: usize, y: f64| Placed {
            node: at,
            x: 100.0,
            y,
            width: 200.0,
            height: 100.0,
        };
        let layout = Layout {
            placed: vec![boxes(0, 200.0), boxes(1, 0.0)],
            width: 400.0,
            height: 400.0,
            ..Layout::default()
        };
        // from the subtype's top border to the supertype's bottom one
        let ends = ((150.0, 200.0), (200.0, 100.0));
        assert_eq!(channel_for(&layout, ends, &[-10.0]), None);
        // where the gap under the supertype's row does carry it
        assert_eq!(channel_for(&layout, ends, &[150.0]), Some(150.0));
    }

    #[test]
    fn making_room_moves_everything_the_drawing_holds() {
        // routes, swimlanes and package frames are all read in canvas
        // coordinates, so sliding the boxes clear of the corner has to
        // slide them too or the drawing comes apart
        let ws = resolved("port def Fuel;\npart def Tank { port aVeryLongPortName; }\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let tight = Layout {
            placed: (0..diagram.nodes.len())
                .map(|node| Placed {
                    node,
                    x: 0.0,
                    y: 0.0,
                    width: 80.0,
                    height: 40.0,
                })
                .collect(),
            width: 80.0,
            height: 40.0,
            routes: vec![vec![(1.0, 2.0), (3.0, 4.0)]],
            lanes: vec![crate::layout::Column {
                name: "lane".to_string(),
                x: 5.0,
                width: 10.0,
                top: 6.0,
                height: 10.0,
            }],
            packages: vec![crate::layout::Frame {
                name: "P".to_string(),
                x: 7.0,
                y: 8.0,
                width: 10.0,
                height: 10.0,
            }],
        };
        let grown = with_room_for_labels(&diagram, &tight, &style).expect("room was needed");
        let (across, down) = (grown.placed[0].x, grown.placed[0].y);
        assert!(across > style.text_width("aVeryLongPortName"));
        assert!(down > 0.0);
        assert_eq!(
            grown.routes[0],
            [(1.0 + across, 2.0 + down), (3.0 + across, 4.0 + down)]
        );
        assert_eq!(
            (grown.lanes[0].x, grown.lanes[0].top),
            (5.0 + across, 6.0 + down)
        );
        assert_eq!(
            (grown.packages[0].x, grown.packages[0].y),
            (7.0 + across, 8.0 + down)
        );
        assert!(grown.width > tight.width + across && grown.height > tight.height + down);

        // and a drawing with nothing written outside its boxes is left
        // exactly as it was laid out
        let plain = resolved("part def A;\n");
        let plain = definition_diagram(plain.model(), &[plain.root()]);
        assert!(with_room_for_labels(&plain, &layout(&plain, &style), &style).is_none());
    }

    #[test]
    fn two_ports_a_tenth_of_a_pixel_apart_are_one_place() {
        // 100.4 and 100.6 fall either side of a half-pixel boundary, so
        // bucketing by one would leave these two squares drawn over
        // each other while spreading a pair that straddled no boundary
        let together = piles(&[(100.4, 5.0), (100.6, 5.0), (300.0, 5.0)]);
        assert_eq!(together, [vec![0, 1], vec![2]]);
        // and a point half a pixel off is a place of its own
        assert_eq!(piles(&[(0.0, 0.0), (0.0, 0.5)]), [vec![0], vec![1]]);
    }

    #[test]
    fn the_canvas_leaves_room_for_the_names_written_outside_the_boxes() {
        let source = "port def Fuel;\n\
             part def Tank { port aVeryLongPortNameIndeed[1]; }\n";
        let ws = resolved(source);
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let placed = layout(&diagram, &style);
        let tank = diagram
            .nodes
            .iter()
            .position(|it| it.name == "Tank")
            .unwrap();

        // the box is held clear of the canvas edge by the width of the
        // name its port writes outside it
        let room = style.text_width("aVeryLongPortNameIndeed");
        assert!(placed.placed[tank].x > room, "{:?}", placed.placed[tank]);
        assert!(placed.width > placed.placed[tank].x + placed.placed[tank].width + room);

        // and the name itself is on the canvas, whichever side it fell on
        let svg = render(&diagram, &style);
        let at = svg
            .split("aVeryLongPortNameIndeed</text>")
            .next()
            .and_then(|before| before.rsplit_once("<text class=\"aside\" x=\""))
            .map(|(_, tag)| tag)
            .expect("the port's name is drawn");
        let x: f64 = at.split('"').next().unwrap().parse().unwrap();
        assert!(x - room > 0.0 && x + room < placed.width, "{svg}");
    }

    #[test]
    fn the_arrowhead_points_at_the_supertype() {
        let ws = resolved("part def Super;\npart def Sub :> Super;\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let placed = crate::tests::routed_here(&diagram, &style);
        let svg = to_svg(&diagram, &placed, &style);

        let sub = diagram.nodes.iter().position(|n| n.name == "Sub").unwrap();
        let sup = diagram
            .nodes
            .iter()
            .position(|n| n.name == "Super")
            .unwrap();
        let (sub, sup) = (&placed.placed[sub], &placed.placed[sup]);
        // the line starts on the subtype's top edge and ends on the
        // supertype's bottom edge, where the marker draws the triangle
        assert!(svg.contains(&format!("y1=\"{:.1}\"", sub.y)));
        assert!(svg.contains(&format!("y2=\"{:.1}\"", sup.y + sup.height)));
    }

    #[test]
    fn composition_is_drawn_with_a_filled_diamond_at_the_whole() {
        let svg = svg_of(
            "part def Engine;\n\
             part def Vehicle {\n\
             	part eng : Engine;\n\
             }\n",
        );
        assert_eq!(svg.matches("marker-start=\"url(#composition)\"").count(), 1);
        assert!(!svg.contains("marker-end=\"url(#specialization)\""));
        assert!(svg.contains("class=\"diamond\""));
    }

    #[test]
    fn a_composition_line_stops_on_both_borders() {
        let ws = resolved("part def Engine;\npart def Vehicle {\n\tpart eng : Engine;\n}\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let placed = crate::tests::routed_here(&diagram, &style);
        let edge = &diagram.edges[0];
        let (whole, part) = (&placed.placed[edge.from], &placed.placed[edge.to]);

        let (x1, y1) = border_point(whole, centre_of(part));
        // the whole is drawn above its part, so the line leaves the
        // bottom border and arrives at the top of the other
        assert!((y1 - (whole.y + whole.height)).abs() < 0.1, "{y1}");
        assert!(x1 >= whole.x && x1 <= whole.x + whole.width);
        assert!(to_svg(&diagram, &placed, &style).contains(&format!("x1=\"{x1:.1}\"")));
        assert!(y1.is_finite());
    }

    #[test]
    fn an_abstract_name_is_set_in_italic() {
        let svg = svg_of("abstract part def PowerSource;\npart def Engine;\n");
        assert!(svg.contains("class=\"name abstract\""));
        assert_eq!(svg.matches("class=\"name\"").count(), 1);
        assert!(svg.contains(".abstract { font-style: italic; }"));
    }

    #[test]
    fn a_line_leaves_each_box_on_the_side_that_faces_the_other() {
        let style = Style::default();
        let ws = resolved(
            "part def LugBolt;\n\
             part def Wheel { part lb : LugBolt; }\n\
             part def Chassis {\n\
             \tpart w : Wheel;\n\
             \tpart lb : LugBolt;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let placed = layout(&diagram, &style);
        let spanning = diagram
            .edges
            .iter()
            .position(|edge| {
                let (from, to) = (&placed.placed[edge.from], &placed.placed[edge.to]);
                to.y > from.y + from.height + style.v_gap
            })
            .expect("the bolt is two rows below the chassis");
        let edge = &diagram.edges[spanning];
        let Facing {
            detour: (leaves, arrives),
            bands: (first, second),
        } = facing_sides(&placed, edge, &style, 0.0, (0.5, 0.5));
        let (whole, part) = (&placed.placed[edge.from], &placed.placed[edge.to]);

        // down out of the whole and in through the top of the part
        assert_eq!(leaves.1, whole.y + whole.height);
        assert_eq!(arrives.1, part.y);
        // and the gaps it runs along lie between them
        assert!(first > whole.y + whole.height && first < part.y);
        assert!(second > whole.y + whole.height && second < part.y);
    }

    #[test]
    fn a_line_between_peers_leaves_both_downward() {
        // neither box is above the other, so there is no facing side and
        // the line drops into the gap under the row they share
        let style = Style::default();
        let ws = resolved(
            "part def Sensor;\n\
             part def Display;\n\
             dependency from Sensor to Display;\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let mut placed = crate::tests::routed_here(&diagram, &style);
        // put them on one row: ELK stacks what a dependency joins, and
        // what is asked here is what happens when neither is above
        assert_eq!(placed.placed.len(), 2);
        for (box_, x) in placed.placed.iter_mut().zip([0.0, 300.0]) {
            box_.x = x;
            box_.y = 100.0;
        }
        let joined = diagram
            .edges
            .iter()
            .position(|edge| edge.relation == Relation::Dependency)
            .expect("one definition depends on the other");
        let edge = &diagram.edges[joined];
        let Facing {
            detour: (leaves, arrives),
            bands: (first, second),
        } = facing_sides(&placed, edge, &style, 0.0, (0.5, 0.5));
        let (one, other) = (&placed.placed[edge.from], &placed.placed[edge.to]);

        assert_eq!(leaves.1, one.y + one.height);
        assert_eq!(arrives.1, other.y + other.height);
        assert!(first > one.y + one.height && second > other.y + other.height);
    }

    #[test]
    fn a_line_that_would_run_under_a_box_steps_around_it() {
        // `Chassis` is made of a wheel and of a bolt the wheel is made
        // of too, so the line to the bolt has a row to get past
        let diagram = joined_by_hand(BOLTED, &BOLTS);
        let style = Style::default();
        let svg = to_svg(
            &diagram,
            &crate::tests::routed_here(&diagram, &style),
            &style,
        );
        // the detour is a three-segment path, not a straight line
        assert!(svg.contains("<path class=\"edge\" fill=\"none\" d=\"M "));
        assert!(svg.contains(" V "));
        assert!(svg.contains(" H "));
        // and it still carries the diamond on the side of the whole
        assert_eq!(svg.matches("marker-start=\"url(#composition)\"").count(), 3);
    }

    #[test]
    fn a_specialization_that_would_run_under_a_box_steps_around_it() {
        let ws = resolved("part def Super;\npart def Sub :> Super;\npart def Blocker;\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        // placed by hand: the straight line from `Sub` up to `Super` would
        // pass through `Blocker`, but the gap under `Super`'s row is clear
        let placed = Layout {
            placed: vec![
                place(0, 0.0, 0.0, 100.0, 50.0),
                place(1, 400.0, 200.0, 100.0, 50.0),
                place(2, 120.0, 100.0, 300.0, 50.0),
            ],
            width: 520.0,
            height: 270.0,
            routes: Vec::new(),
            lanes: Vec::new(),
            packages: Vec::new(),
        };
        let svg = to_svg(&diagram, &placed, &style);
        assert!(svg.contains("<path class=\"edge\" fill=\"none\" d=\"M 450.0 200.0 V "));
        assert!(svg.contains("marker-end=\"url(#specialization)\""));
        assert!(!svg.contains("<line class=\"edge\""));
    }

    /// The `d` of the first edge drawn as a path, the markers in the
    /// document's own definitions aside.
    fn edge_route(svg: &str) -> Option<&str> {
        svg.split("<path class=\"edge\" fill=\"none\" d=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
    }

    fn place(node: usize, x: f64, y: f64, width: f64, height: f64) -> Placed {
        Placed {
            node,
            x,
            y,
            width,
            height,
        }
    }

    /// Three rows, the middle one so wide that no single gap between the
    /// rows lets a line reach from the bottom row to the top.
    #[test]
    fn a_route_the_engine_chose_is_the_one_drawn() {
        // The renderer works out its own way round a box in the way.
        // Where a layout engine has already said where the line goes,
        // that is what is drawn -- it picked the positions expecting
        // its own bends, and a line cutting straight across them ends
        // up somewhere it left no room for.
        let ws =
            resolved("part def Super;\npart def Sub :> Super;\npart def W { part s : Sub; }\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let straight = Layout {
            placed: (0..diagram.nodes.len())
                .map(|at| place(at, 0.0, 200.0 * at as f64, 100.0, 50.0))
                .collect(),
            width: 600.0,
            height: 700.0,
            routes: Vec::new(),
            lanes: Vec::new(),
            packages: Vec::new(),
        };
        let bend = vec![(50.0, 40.0), (50.0, 120.0), (300.0, 120.0), (300.0, 200.0)];
        let bent = Layout {
            routes: vec![bend; diagram.edges.len()],
            ..straight.clone()
        };

        let drawn = to_svg(&diagram, &bent, &style);
        let spelled = "d=\"M 50.0 40.0 V 120.0 H 300.0 V 200.0\"";
        assert_eq!(
            drawn.matches(spelled).count(),
            diagram.edges.len(),
            "{drawn}"
        );
        // every kind of edge keeps the marker that says what it is
        assert!(
            drawn.contains("marker-end=\"url(#specialization)\""),
            "{drawn}"
        );
        assert!(
            drawn.contains("marker-start=\"url(#composition)\""),
            "{drawn}"
        );
        // without a route the renderer decides for itself, as before
        assert!(!to_svg(&diagram, &straight, &style).contains(spelled));
    }

    /// Boxes in a column with a route given for every edge, so that
    /// what the lines do where they meet is the only thing under test.
    fn along_routes(diagram: &Diagram, routes: Vec<Vec<(f64, f64)>>) -> Layout {
        Layout {
            placed: (0..diagram.nodes.len())
                .map(|at| place(at, 0.0, 160.0 * at as f64, 100.0, 50.0))
                .collect(),
            width: 600.0,
            height: 700.0,
            routes,
            lanes: Vec::new(),
            packages: Vec::new(),
        }
    }

    /// Two definitions and their supertypes, once per pair: one edge per
    /// pair, and every one of them a specialization, so a route given
    /// for it is drawn as it stands.
    fn pairs(many: usize) -> (Diagram, Style) {
        let source: String = (0..many)
            .map(|nth| {
                let (sup, sub) = (
                    (b'A' + 2 * nth as u8) as char,
                    (b'A' + 2 * nth as u8 + 1) as char,
                );
                format!("part def {sup};\npart def {sub} :> {sup};\n")
            })
            .collect();
        let ws = resolved(&source);
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        assert_eq!(diagram.edges.len(), many, "one edge per pair");
        (diagram, Style::default())
    }

    #[test]
    fn a_line_that_crosses_another_steps_over_it() {
        // Lines meeting at a point are lines that join there, which is
        // what a port square or an n-ary dot is drawn to say. Two that
        // merely cross say it too when the crossing is drawn flat, and
        // the drawing then claims a connection the model never had.
        let (diagram, style) = pairs(2);
        let placed = along_routes(
            &diagram,
            vec![
                vec![(200.0, 100.0), (200.0, 500.0)],
                vec![(50.0, 300.0), (400.0, 300.0)],
            ],
        );
        let svg = to_svg(&diagram, &placed, &style);
        let reach = hop_reach(&style);

        // the run along the page hops, standing over the crossing
        assert!(
            svg.contains(&format!(
                "H {:.1} A {reach:.1} {reach:.1} 0 0 1 {:.1} 300.0 H 400.0",
                200.0 - reach,
                200.0 + reach
            )),
            "{svg}"
        );
        // and the run down it is drawn straight through: only one of the
        // two may step, or the crossing is drawn twice
        assert!(svg.contains("d=\"M 200.0 100.0 V 500.0\""), "{svg}");
    }

    #[test]
    fn a_run_travelling_left_hops_the_same_way_up() {
        let (diagram, style) = pairs(2);
        let placed = along_routes(
            &diagram,
            vec![
                vec![(200.0, 100.0), (200.0, 500.0)],
                vec![(400.0, 300.0), (50.0, 300.0)],
            ],
        );
        let svg = to_svg(&diagram, &placed, &style);
        let reach = hop_reach(&style);

        // the arc turns the other way round, which is what keeps it on
        // the same side of a line drawn the other way round
        assert!(
            svg.contains(&format!(
                "H {:.1} A {reach:.1} {reach:.1} 0 0 0 {:.1} 300.0 H 50.0",
                200.0 + reach,
                200.0 - reach
            )),
            "{svg}"
        );
    }

    #[test]
    fn a_line_that_stops_on_another_does_not_step_over_it() {
        // Two lines drawn to one port meet at its square, and a line
        // that turns into a channel another one runs along meets it at
        // the bend. A hop there would say they do not meet.
        let (diagram, style) = pairs(2);
        let placed = along_routes(
            &diagram,
            vec![
                vec![(200.0, 300.0), (200.0, 500.0)],
                vec![(50.0, 300.0), (400.0, 300.0)],
            ],
        );
        let svg = to_svg(&diagram, &placed, &style);

        assert!(svg.contains("d=\"M 50.0 300.0 H 400.0\""), "{svg}");
        assert!(!svg.contains(" A "), "{svg}");
    }

    #[test]
    fn two_crossings_too_close_to_hop_apart_are_carried_by_one_arc() {
        // Arcs that overlap read as a scribble rather than as two hops,
        // and the pair of lines under them is no clearer for it.
        let (diagram, style) = pairs(3);
        let reach = hop_reach(&style);
        let placed = along_routes(
            &diagram,
            vec![
                vec![(200.0, 100.0), (200.0, 500.0)],
                vec![(200.0 + reach, 100.0), (200.0 + reach, 500.0)],
                vec![(50.0, 300.0), (400.0, 300.0)],
            ],
        );
        let svg = to_svg(&diagram, &placed, &style);

        // one arc, from before the first crossing to after the second,
        // and no taller than a single hop
        let wide = (2.0 * reach + reach) / 2.0;
        assert_eq!(svg.matches(" A ").count(), 1, "{svg}");
        assert!(
            svg.contains(&format!(
                "H {:.1} A {wide:.1} {reach:.1} 0 0 1 {:.1} 300.0",
                200.0 - reach,
                200.0 + 2.0 * reach
            )),
            "{svg}"
        );
    }

    #[test]
    fn a_crossing_with_no_room_for_the_arc_is_left_flat() {
        // The arc has to fit inside the run: one drawn over a bend
        // would take the corner with it.
        let (diagram, style) = pairs(2);
        let reach = hop_reach(&style);
        let placed = along_routes(
            &diagram,
            vec![
                vec![(200.0, 100.0), (200.0, 500.0)],
                vec![(200.0 - reach / 2.0, 300.0), (400.0, 300.0)],
            ],
        );
        let svg = to_svg(&diagram, &placed, &style);

        assert!(!svg.contains(" A "), "{svg}");
    }

    fn three_rows() -> Layout {
        Layout {
            placed: vec![
                place(0, 16.0, 16.0, 100.0, 50.0),
                place(1, 16.0, 116.0, 400.0, 50.0),
                place(2, 16.0, 216.0, 100.0, 50.0),
            ],
            width: 452.0,
            height: 300.0,
            routes: Vec::new(),
            lanes: Vec::new(),
            packages: Vec::new(),
        }
    }

    #[test]
    fn a_specialization_goes_round_a_row_it_cannot_get_past() {
        let ws = resolved("part def Super;\npart def Blocker;\npart def Sub :> Super;\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        // declared in the order they are placed: `Super`, then `Blocker`
        // across the whole width, then `Sub` beneath it
        let svg = to_svg(&diagram, &three_rows(), &style);

        // five segments: out of `Sub`, along, up the clear column, along
        // again and into `Super`
        let route = edge_route(&svg).expect("the line is drawn as a path");
        assert_eq!(route.matches(" V ").count(), 3, "route: {route}");
        assert_eq!(route.matches(" H ").count(), 2, "route: {route}");
        assert!(!svg.contains("<line class=\"edge\""));
    }

    #[test]
    fn a_connection_goes_round_a_row_it_cannot_get_past() {
        let ws = resolved(
            "port def P;\n\
             part def A { port p : P; }\n\
             part def C { port q : P; }\n\
             part def Blocker;\n\
             part def Top {\n\
             	part a : A;\n\
             	part b : Blocker;\n\
             	part c : C;\n\
             	connect a.p to c.q;\n\
             }\n",
        );
        let model = ws.model();
        let top = model
            .descendants(ws.root())
            .into_iter()
            .find(|&id| model.name(id) == Some("Top"))
            .expect("Top is in the model");
        let diagram = interconnection_diagram(model, top);
        let style = Style::default();
        let svg = to_svg(&diagram, &three_rows(), &style);
        let route = edge_route(&svg).expect("the connection is drawn as a path");
        assert_eq!(route.matches(" V ").count(), 3, "route: {route}");
        assert_eq!(route.matches(" H ").count(), 2, "route: {route}");
        // the column it goes round by stays on the canvas
        for step in route.split(" H ").skip(1) {
            let column: f64 = step.split(' ').next().unwrap().parse().unwrap();
            assert!((0.0..=452.0).contains(&column), "off the canvas: {column}");
        }
        // and both ports are still named beside their own box, the way
        // `port-label = QualifiedName (':' QualifiedName)?` reads
        assert!(svg.contains(">p</text>"), "{svg}");
        assert!(svg.contains(">q</text>"), "{svg}");
    }

    #[test]
    fn boxes_in_one_row_have_no_row_to_go_round() {
        let style = Style::default();
        let side_by_side = Layout {
            placed: vec![
                place(0, 16.0, 16.0, 100.0, 50.0),
                place(1, 200.0, 16.0, 100.0, 50.0),
            ],
            width: 320.0,
            height: 100.0,
            routes: Vec::new(),
            lanes: Vec::new(),
            packages: Vec::new(),
        };
        let band = band_below(&side_by_side, 0, &style);
        assert_eq!(
            sidestep(
                &side_by_side,
                ((66.0, 66.0), (250.0, 66.0)),
                (band, band),
                &style
            ),
            None
        );
    }

    #[test]
    fn a_detour_is_kept_inside_the_canvas() {
        let diagram = joined_by_hand(BOLTED, &BOLTS);
        let style = Style::default();
        let placed = crate::tests::routed_here(&diagram, &style);
        let svg = to_svg(&diagram, &placed, &style);

        let height: f64 = svg
            .split("height=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .and_then(|value| value.parse().ok())
            .expect("the canvas states a height");
        let channel: f64 = svg
            .split(" V ")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .and_then(|value| value.parse().ok())
            .expect("the detour states a channel");
        assert!(channel < height, "the detour runs off the canvas");
        assert!(height >= placed.height);
    }

    #[test]
    fn a_line_beside_a_box_is_left_straight() {
        // one part, so nothing can be in the way
        let svg = svg_routed_here("part def Engine;\npart def Vehicle { part eng : Engine; }\n");
        assert!(!svg.contains("<path class=\"edge\""));
        assert!(svg.contains("<line class=\"edge\""));
    }

    #[test]
    fn a_box_beside_a_line_is_not_a_crossing() {
        let rect = Placed {
            node: 0,
            x: 10.0,
            y: 10.0,
            width: 40.0,
            height: 40.0,
        };
        // straight through the middle
        assert!(crosses(&rect, (0.0, 30.0), (100.0, 30.0)));
        // parallel and clear of it, on either side
        assert!(!crosses(&rect, (0.0, 100.0), (100.0, 100.0)));
        assert!(!crosses(&rect, (0.0, 0.0), (100.0, 0.0)));
        assert!(!crosses(&rect, (100.0, 0.0), (100.0, 100.0)));
        // ending short of it, and starting past it
        assert!(!crosses(&rect, (0.0, 30.0), (5.0, 30.0)));
        assert!(!crosses(&rect, (60.0, 30.0), (100.0, 30.0)));
        // grazing the border does not count
        assert!(!crosses(&rect, (0.0, 10.0), (100.0, 10.0)));
    }

    #[test]
    fn subtypes_of_one_supertype_arrive_at_different_points() {
        let ws = resolved(
            "part def Vehicle;\n\
             part def Car :> Vehicle;\n\
             part def Truck :> Vehicle;\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let spread = arrivals(&diagram);
        let mut landings: Vec<f64> = diagram
            .edges
            .iter()
            .zip(&spread)
            .filter(|(edge, _)| edge.relation == Relation::Specialization)
            .map(|(_, &at)| at)
            .collect();
        assert_eq!(landings.len(), 2);
        landings.sort_by(f64::total_cmp);
        assert_eq!(landings, vec![1.0 / 3.0, 2.0 / 3.0]);
    }

    #[test]
    fn anything_but_a_specialization_arrives_at_the_middle() {
        let ws = resolved("part def Engine;\npart def Vehicle { part eng : Engine; }\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        // the diamond to the part, and the part's line to its definition
        assert_eq!(arrivals(&diagram), vec![0.5, 0.5]);
    }

    #[test]
    fn a_port_name_is_written_away_from_its_own_box() {
        let ws = resolved(
            "port def P;\n\
             part def A { port p : P; }\n\
             part def B { port q : P; }\n\
             part def Top {\n\
             	part a : A;\n\
             	part b : B;\n\
             	connect a.p to b.q;\n\
             }\n",
        );
        let top = ws
            .model()
            .descendants(ws.root())
            .into_iter()
            .find(|&id| ws.model().name(id) == Some("Top"))
            .expect("Top is in the model");
        let diagram = interconnection_diagram(ws.model(), top);
        let style = Style::default();
        let svg = to_svg(&diagram, &layout(&diagram, &style), &style);
        // the standard puts a port on a side and its name outside
        // that side, so a left-hand port reads leftward and a
        // right-hand one rightward
        assert!(svg.contains("text-anchor=\"end\""), "{svg}");
    }

    #[test]
    fn a_port_sets_its_name_on_the_side_its_line_is_not_on() {
        // the line leaves the left border going down, so the name goes up
        let style = Style::default();
        let above = |out: &str| {
            let y: f64 = out
                .split("<text")
                .nth(1)
                .and_then(|text| text.split("y=\"").nth(1))
                .and_then(|value| value.split('"').next())
                .and_then(|value| value.parse().ok())
                .expect("the name states where it sits");
            y < 20.0
        };
        let beside = |peer: (f64, f64)| {
            let mut out = String::new();
            marked(
                &mut out,
                &mut Vec::new(),
                Marked {
                    at: (50.0, 20.0),
                    // the border faces left, whatever the line then does
                    toward: (42.0, 20.0),
                    peer: Some(peer),
                    name: "p",
                    direction: None,
                    rounded: false,
                },
                &style,
            );
            out
        };
        let down = beside((10.0, 90.0));
        assert!(above(&down), "{down}");

        // and the other way round when the line leaves going up
        let up = beside((10.0, -50.0));
        assert!(!above(&up), "{up}");
    }

    #[test]
    fn a_port_on_a_horizontal_border_sets_its_name_beside_it() {
        // a line leaving straight down has no room under the port for a
        // name, so the name goes to one side of it and grows that way --
        // centred, it would be drawn over its own square
        let style = Style::default();
        let mut out = String::new();
        port(
            &mut out,
            &mut Vec::new(),
            (50.0, 20.0),
            (50.0, 90.0),
            "p",
            None,
            &style,
        );

        assert!(out.contains("text-anchor=\"start\""), "{out}");
        let x: f64 = out
            .split("<text")
            .nth(1)
            .and_then(|text| text.split("x=\"").nth(1))
            .and_then(|value| value.split('"').next())
            .and_then(|value| value.parse().ok())
            .expect("the name states where it starts");
        assert!(
            x > 50.0 + port_side(&style) / 2.0,
            "the name covers its port"
        );
    }

    /// The tips a port's direction arrow draws, and which way each points:
    /// one head for `in` or `out`, one at each end for `inout`.
    fn tips(direction: &str) -> Vec<f64> {
        let mut out = String::new();
        // a port on the left border of a box that lies to the right, so
        // the way it faces is -x and `in` runs back into the box
        port(
            &mut out,
            &mut Vec::new(),
            (50.0, 20.0),
            (42.0, 20.0),
            "p",
            Some(direction),
            &Style::default(),
        );
        out.lines()
            .filter(|line| line.contains("class=\"tip\""))
            .map(|line| {
                // the head's own point is the middle of its three, and it
                // sits ahead of the shaft on the side it points to
                let x: Vec<f64> = line
                    .split(char::is_whitespace)
                    .filter_map(|word| word.parse().ok())
                    .collect();
                x[2] - x[0]
            })
            .collect()
    }

    #[test]
    fn a_parameter_sits_on_the_border_rounded() {
        // `param-l | param-r | param-t | param-b` against `port-l ...`:
        // an action's parameters are drawn on its border the way a part's
        // ports are, and rounded rather than square
        let ws = resolved(
            "attribute def Temp;\n\
             action def Heat {\n\
             \tin item cold : Temp;\n\
             \tout item hot : Temp;\n\
             }\n\
             part def Kettle { action h : Heat; }\n",
        );
        let kettle = ws
            .named_elements()
            .find(|(_, name)| *name == "Kettle")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), kettle);
        let svg = render(&diagram, &Style::default());
        let glyphs: Vec<&str> = svg
            .lines()
            .filter(|line| line.contains("class=\"port\""))
            .collect();
        assert_eq!(glyphs.len(), 2, "{svg}");
        assert!(
            glyphs.iter().all(|glyph| !glyph.contains("rx=\"0.0\"")),
            "a parameter is not square: {glyphs:?}"
        );
        // the name beside the glyph, the type in the compartment
        assert!(svg.contains(">cold</text>"), "{svg}");
        assert!(svg.contains(">hot</text>"), "{svg}");
        assert!(svg.contains(">^in cold : Temp</text>"), "{svg}");
    }

    #[test]
    fn a_name_that_reaches_through_the_border_is_a_proxy() {
        // `proxy-v`/`proxy-h` stand a filled disc in for what a name
        // reaches through the border, where a port it declares is a square
        let mut out = String::new();
        port(
            &mut out,
            &mut Vec::new(),
            (50.0, 20.0),
            (42.0, 20.0),
            "hub.pin",
            None,
            &Style::default(),
        );
        assert!(out.contains("<circle class=\"initial\""), "{out}");
        let mut declared = String::new();
        port(
            &mut declared,
            &mut Vec::new(),
            (50.0, 20.0),
            (42.0, 20.0),
            "pin",
            None,
            &Style::default(),
        );
        assert!(declared.contains("<rect class=\"port\""), "{declared}");
    }

    #[test]
    fn a_port_draws_the_direction_it_was_declared_with() {
        assert_eq!(tips("out").len(), 1);
        assert_eq!(tips("in").len(), 1);
        assert_eq!(tips("inout").len(), 2);
        // `out` faces away from the box, `in` back into it, and `inout`
        // does both from the one shaft
        assert!(tips("out")[0] < 0.0);
        assert!(tips("in")[0] > 0.0);
        let both = tips("inout");
        assert!(both[0] < 0.0 && both[1] > 0.0);
    }

    #[test]
    fn a_slide_along_a_border_stops_at_the_corner() {
        let placed = Placed {
            node: 0,
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 40.0,
        };
        // a top or bottom border slides rightwards
        assert_eq!(slid(&placed, (50.0, 60.0), (0.0, 1.0), 20.0), (70.0, 60.0));
        // and no further than the corner, past which there is no border
        // left to sit on
        assert_eq!(
            slid(&placed, (100.0, 60.0), (0.0, 1.0), 40.0),
            (110.0, 60.0)
        );
        // a left or right border slides downwards instead
        assert_eq!(slid(&placed, (10.0, 30.0), (-1.0, 0.0), 5.0), (10.0, 35.0));
    }

    #[test]
    fn lane_spacing_shrinks_to_fit_the_boxes() {
        let style = Style::default();
        let boxed = Placed {
            node: 0,
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 84.0,
        };

        // a couple of edges fit at the preferred spacing
        assert_eq!(lane_spacing(&boxed, &boxed, 1, &style), style.line_height);
        assert_eq!(lane_spacing(&boxed, &boxed, 2, &style), style.line_height);

        // six do not, so they close up rather than run off the borders
        // they have to leave through
        let tight = lane_spacing(&boxed, &boxed, 6, &style);
        assert!(tight < style.line_height);
        assert!(5.0 * tight < boxed.height);
    }

    #[test]
    fn coincident_centres_clip_to_the_centre() {
        let rect = Placed {
            node: 0,
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        assert_eq!(border_point(&rect, centre_of(&rect)), (5.0, 5.0));
    }

    #[test]
    fn a_connection_is_drawn_as_a_plain_line() {
        let ws = resolved(
            "part def Wheel { port hub; }\n\
             part def Axle { port mount; }\n\
             part def Car {\n\
             \tpart w : Wheel;\n\
             \tpart a : Axle;\n\
             \tconnect w.hub to a.mount;\n\
             }\n",
        );
        let car = ws
            .named_elements()
            .find(|(_, name)| *name == "Car")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), car);
        let style = Style::default();
        let svg = to_svg(
            &diagram,
            &crate::tests::routed_here(&diagram, &style),
            &style,
        );

        // a connection is undirected, so neither end carries a marker
        assert_eq!(svg.matches("<line class=\"edge\"").count(), 1);
        assert!(!svg.contains("marker-start"));
        assert!(!svg.contains("marker-end"));
        assert!(svg.contains(">w : Wheel</text>"));
    }

    #[test]
    fn an_initial_node_is_drawn_as_a_filled_circle() {
        let ws = resolved(
            "state def Modes {\n\
             \tentry; then off;\n\
             \tstate off;\n\
             }\n",
        );
        let modes = ws
            .named_elements()
            .find(|(_, name)| *name == "Modes")
            .map(|(id, _)| id)
            .unwrap();
        let svg = render(
            &interconnection_diagram(ws.model(), modes),
            &Style::default(),
        );

        assert_eq!(svg.matches("<circle class=\"initial\"").count(), 1);
        // the circle carries no label of its own, only the state does
        assert_eq!(svg.matches("<rect class=\"box\"").count(), 1);
        assert!(svg.contains(">off</text>"));
    }

    #[test]
    fn a_transition_is_labelled_with_what_it_waits_for_and_not_its_name() {
        let ws = resolved(
            "item def Pressed;\n\
             state def Modes {\n\
             \tstate off;\n\
             \tstate on;\n\
             \ttransition off_to_on first off accept Pressed then on;\n\
             }\n",
        );
        let modes = ws
            .named_elements()
            .find(|(_, name)| *name == "Modes")
            .map(|(id, _)| id)
            .unwrap();
        let svg = render(
            &interconnection_diagram(ws.model(), modes),
            &Style::default(),
        );
        assert!(svg.contains(">Pressed</text>"), "{svg}");
        assert!(!svg.contains("off_to_on"), "{svg}");
    }

    #[test]
    fn a_nested_connection_is_drawn_inside_the_box_that_holds_it() {
        let ws = resolved(
            "port def Hub;\n\
             part def Wheel { port hub : Hub; }\n\
             part def Axle { port mount : Hub; }\n\
             part def Chassis {\n\
             \tpart w : Wheel;\n\
             \tpart a : Axle;\n\
             \tconnect w.hub to a.mount;\n\
             }\n\
             part def Car { part c : Chassis; }\n",
        );
        let car = ws
            .named_elements()
            .find(|(_, name)| *name == "Car")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), car);
        let layout = crate::layout(&diagram, &Style::default());
        let svg = to_svg(&diagram, &layout, &Style::default());
        // the line runs between the two nested boxes, and each end is
        // named by the port it attaches to
        assert!(svg.contains(">hub</text>"), "{svg}");
        assert!(svg.contains(">mount</text>"), "{svg}");
        let chassis = &layout.placed[0];
        for name in ["hub", "mount"] {
            let at = svg.find(&format!(">{name}</text>")).unwrap();
            let x: f64 = svg[..at]
                .rsplit_once("x=\"")
                .and_then(|(_, rest)| rest.split('"').next())
                .and_then(|n| n.parse().ok())
                .unwrap();
            assert!(
                x > chassis.x && x < chassis.x + chassis.width,
                "{name} at {x} is outside the box it belongs to"
            );
        }
    }

    #[test]
    fn a_portion_carries_its_own_filled_marker() {
        let ws = resolved(
            "occurrence def O;\n\
             part def P { snapshot s : O; }\n",
        );
        let svg = render(
            &definition_diagram(ws.model(), &[ws.root()]),
            &Style::default(),
        );
        assert!(svg.contains("url(#portion)"), "{svg}");
        assert!(!svg.contains("url(#composition)"), "{svg}");
    }

    #[test]
    fn a_note_is_drawn_with_its_corner_folded() {
        let ws = resolved(
            "package P {\n\
             \tpart def A;\n\
             \tcomment about A /* Said. */\n\
             }\n",
        );
        let svg = render(
            &definition_diagram(ws.model(), &[ws.root()]),
            &Style::default(),
        );
        // the fold is a rule of its own across the corner, and the line
        // to what it annotates carries nothing at either end
        assert!(svg.contains("<path class=\"box\" d=\"M"), "{svg}");
        assert!(svg.contains(">Said.</text>"), "{svg}");
        assert_eq!(svg.matches("class=\"dependency\"").count(), 1);
    }

    #[test]
    fn a_package_is_the_folder_the_standard_draws_round_what_it_holds() {
        let ws = resolved(
            "package Outer {\n\
             \tpart def A;\n\
             \tpackage Inner { part def C; }\n\
             }\n\
             package Other { part def E; }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let layout = crate::layout(&diagram, &Style::default());
        let svg = to_svg(&diagram, &layout, &Style::default());
        assert!(svg.contains(">Outer</text>"), "{svg}");

        // `Inner` is drawn inside `Outer`, and `Other` beside neither
        let frame = |name: &str| {
            layout
                .packages
                .iter()
                .find(|frame| frame.name == name)
                .unwrap()
        };
        let (outer, inner, other) = (frame("Outer"), frame("Inner"), frame("Other"));
        assert!(outer.x <= inner.x && inner.x + inner.width <= outer.x + outer.width);
        assert!(outer.y < inner.y && inner.y + inner.height <= outer.y + outer.height);
        assert!(
            other.x >= outer.x + outer.width || other.y >= outer.y + outer.height,
            "two frames overlap"
        );

        // and every definition sits inside the package that owns it
        for (group, frame) in diagram.groups.iter().zip(&layout.packages) {
            for &at in &group.nodes {
                let placed = &layout.placed[at];
                assert!(placed.x >= frame.x, "{} escaped its package", placed.node);
                assert!(placed.x + placed.width <= frame.x + frame.width);
                assert!(placed.y >= frame.y && placed.y + placed.height <= frame.y + frame.height);
            }
        }
    }

    #[test]
    fn a_package_tab_is_clear_of_what_the_package_holds() {
        // the tab is drawn inside the frame, so a box at the very top of
        // it would have its own border drawn along the tab's bottom line
        // and the two would read as one
        let style = Style::default();
        let ws = resolved(
            "package Outer {\n\
             \tpart def A;\n\
             \tpackage Inner { part def C; }\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let placed = layout(&diagram, &style);
        let tab = style.package_tab();
        for (group, frame) in diagram.groups.iter().zip(&placed.packages) {
            for &at in &group.nodes {
                let clear = frame.y + tab + style.padding;
                let named = &diagram.nodes[at].name;
                assert!(placed.placed[at].y >= clear, "{named} is under the tab");
            }
        }
    }

    /// The name is written one padding in, so the tab has to be wider
    /// than the name by more than that -- and a bold face is a tenth
    /// wider than what [`Style::text_width`] measures. Otherwise a long
    /// package name sits over the end of its tab.
    #[test]
    fn a_package_tab_is_wide_enough_for_the_name_in_it() {
        let style = Style::default();
        for name in [
            "ArduinoCompatibleHardware",
            "ParametersOfInterestMetadata",
            "ISQThermodynamics",
            "A",
        ] {
            let svg = svg_of(&format!("package {name} {{ part def P; }}\n"));
            let tab = svg
                .lines()
                .find(|line| line.starts_with("<path class=\"box\" d=\"M "))
                .unwrap_or_else(|| panic!("no package frame in {svg}"));
            // `M x y H notch L ...`: the top edge runs to the notch
            let mut walk = tab.split_whitespace().skip(3);
            let left: f64 = walk.next().unwrap().parse().unwrap();
            let notch: f64 = walk.nth(2).unwrap().parse().unwrap();
            let written = svg
                .lines()
                .find(|line| line.starts_with("<text class=\"name\""))
                .expect("the name is written in the tab");
            let at = crate::svg::anchor_tests::number(written, " x=\"");
            assert!(at >= left, "{name} is written left of its own frame");
            // named rather than said twice: an `assert!` evaluates its
            // message only when it fails, so the same sum written there
            // is a line that never runs while the test passes
            let reaches = at + style.name_width(name);
            assert!(
                reaches <= notch,
                "{name} reaches {reaches} and the tab ends at {notch}"
            );
        }
    }

    #[test]
    fn a_package_that_owns_only_packages_is_drawn_round_them() {
        let ws = resolved(
            "package Top {\n\
             \tpackage One { part def A; }\n\
             \tpackage Two { part def B; }\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let layout = crate::layout(&diagram, &Style::default());
        let frame = |name: &str| {
            layout
                .packages
                .iter()
                .find(|frame| frame.name == name)
                .unwrap()
        };
        let (top, one, two) = (frame("Top"), frame("One"), frame("Two"));
        for within in [one, two] {
            assert!(top.x <= within.x && within.x + within.width <= top.x + top.width);
            assert!(top.y < within.y && within.y + within.height <= top.y + top.height);
        }
        assert!(
            two.x >= one.x + one.width || two.y >= one.y + one.height,
            "two frames overlap"
        );
        assert!(to_svg(&diagram, &layout, &Style::default()).contains(">Top</text>"));
    }

    #[test]
    fn a_swimlane_is_headed_by_its_performer_and_holds_what_it_carries_out() {
        let ws = resolved(
            "action def Generate;\n\
             action def Convert;\n\
             action providePower {\n\
             \taction generateTorque : Generate;\n\
             \taction convert : Convert;\n\
             }\n\
             part def Engine { perform providePower.generateTorque; }\n\
             part def Gearbox { perform providePower.convert; }\n",
        );
        let power = ws
            .named_elements()
            .find(|(_, name)| *name == "providePower")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), power);
        let layout = crate::layout(&diagram, &Style::default());
        let svg = to_svg(&diagram, &layout, &Style::default());
        assert_eq!(svg.matches("<rect class=\"lane\"").count(), 2, "{svg}");
        // Table 16 heads a swimlane as a name compartment is written --
        // `«performer»` over the performer -- with `perform actions`
        // under the rule
        for line in [
            "\u{ab}performer\u{bb}",
            "Engine",
            "Gearbox",
            "perform actions",
        ] {
            assert!(svg.contains(&format!(">{line}</text>")), "{line}: {svg}");
        }
        assert_eq!(svg.matches(">perform actions</text>").count(), 2, "{svg}");
        // `swimlane` is a dashed rectangle
        assert!(
            svg.contains(
                ".lane { fill: none; stroke: #000000; stroke-width: 1; stroke-dasharray: 6 4; }"
            ),
            "{svg}"
        );

        // the lanes touch on their vertical edges and are aligned along
        // the top and the bottom, the way the standard's note has it
        assert_eq!(layout.lanes.len(), 2);
        let (first, second) = (&layout.lanes[0], &layout.lanes[1]);
        assert_eq!(first.x + first.width, second.x);
        assert_eq!((first.top, first.height), (second.top, second.height));
        // and each box sits inside the lane that carries it out
        for (lane, column) in diagram.lanes.iter().zip(&layout.lanes) {
            for &at in &lane.nodes {
                let placed = &layout.placed[at];
                assert!(placed.x >= column.x, "a box outside its lane");
                assert!(placed.x + placed.width <= column.x + column.width);
            }
        }
    }

    #[test]
    fn a_transition_back_to_its_own_step_in_a_swimlane_is_a_loop_beside_it() {
        // A swimlane view is laid out by hand, so no engine routes the
        // line from `c` back to `c`; worked out centre to centre it had
        // no length, sat at the box's middle with its guard, and the box
        // was drawn over both.
        let ws = resolved(
            "action def Flow {\n\
             \tfirst start;\n\
             \tthen action a;\n\
             \tthen action c;\n\
             \tfirst c if true then c;\n\
             \tthen done;\n\
             }\n\
             action run : Flow;\n\
             part q1 { perform run.a; }\n\
             part q2 { perform run.c; }\n",
        );
        let flow = ws
            .named_elements()
            .find(|(_, name)| *name == "Flow")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), flow);
        let style = Style::default();
        let layout = crate::layout(&diagram, &style);
        assert!(!layout.lanes.is_empty(), "the view is laned");
        let svg = to_svg(&diagram, &layout, &style);
        let c = diagram
            .nodes
            .iter()
            .position(|node| node.name == "c")
            .expect("the step c");
        let rect = &layout.placed[c];
        // the loop: one of the paths with every point on or beside c's
        // right border, reaching out of it
        let looped = svg
            .lines()
            .filter(|line| line.starts_with("<path") && line.contains("url(#transition)"))
            .filter_map(|line| line.split(" d=\"").nth(1)?.split('"').next())
            .find(|d| {
                let numbers: Vec<f64> = d
                    .split(|ch: char| ch.is_ascii_alphabetic() || ch == ' ')
                    .filter_map(|word| word.parse().ok())
                    .collect();
                numbers
                    .first()
                    .is_some_and(|x| (x - (rect.x + rect.width)).abs() < 0.1)
            });
        let looped = looped.unwrap_or_else(|| panic!("no loop off c's right border in {svg}"));
        assert!(looped.contains('V'), "a loop with no height: {looped}");
        // the guard is written outside the box, where it can be read
        let guard = svg
            .lines()
            .find(|line| line.contains(">[true]</text>"))
            .expect("the guard");
        let x: f64 = guard
            .split("x=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .and_then(|x| x.parse().ok())
            .unwrap();
        assert!(
            x > rect.x + rect.width,
            "the guard is under the box: {guard}"
        );
        // and nothing at all is a line of no length
        fn attribute<'a>(line: &'a str, name: &str) -> Option<&'a str> {
            line.split(&format!("{name}=\"")).nth(1)?.split('"').next()
        }
        assert!(
            !svg.lines().any(|line| {
                line.starts_with("<line")
                    && (attribute(line, "x1"), attribute(line, "y1"))
                        == (attribute(line, "x2"), attribute(line, "y2"))
            }),
            "{svg}"
        );
    }

    #[test]
    fn an_n_ary_dependency_meets_at_a_dot() {
        // the standard's note: two or more of either end makes it n-ary,
        // and then a client link reaches the dot with no arrowhead --
        // the dot is not what the client depends on
        let ws = resolved(
            "package P {\n\
             \tpart def A;\n\
             \tpart def B;\n\
             \tpart def C;\n\
             \tdependency Wide from A, B to C;\n\
             }\n",
        );
        let svg = render(
            &definition_diagram(ws.model(), &[ws.root()]),
            &Style::default(),
        );
        assert_eq!(svg.matches("class=\"dependency\"").count(), 3, "{svg}");
        // one of the three carries the arrowhead: the supplier link
        assert_eq!(svg.matches("url(#transition)").count(), 1, "{svg}");
        assert_eq!(svg.matches("class=\"initial\"").count(), 1, "{svg}");
        assert!(svg.contains(">Wide</text>"), "{svg}");
    }

    #[test]
    fn a_dependency_is_the_one_dashed_line_in_the_notation() {
        let ws = resolved(
            "package P {\n\
             \tpart def A;\n\
             \tpart def B;\n\
             \tdependency Use from A to B;\n\
             }\n",
        );
        let svg = render(
            &definition_diagram(ws.model(), &[ws.root()]),
            &Style::default(),
        );
        assert_eq!(svg.matches("class=\"dependency\"").count(), 1);
        assert!(svg.contains("stroke-dasharray"), "{svg}");
        assert!(svg.contains(">Use</text>"), "{svg}");
    }

    #[test]
    fn a_satisfaction_is_drawn_the_way_the_standard_draws_one() {
        let ws = resolved(
            "requirement def R;\n\
             part def P;\n\
             package K {\n\
             \trequirement r : R;\n\
             \tpart p : P;\n\
             \tsatisfy r by p;\n\
             }\n",
        );
        let package = ws
            .named_elements()
            .find(|(_, name)| *name == "K")
            .map(|(id, _)| id)
            .unwrap();
        let svg = render(
            &interconnection_diagram(ws.model(), package),
            &Style::default(),
        );

        // `satisfy-edge` is a plain line with the open arrowhead, said
        // in words: the specification draws no dependency here
        assert_eq!(svg.matches("url(#transition)").count(), 1);
        assert!(svg.contains(">\u{ab}satisfy\u{bb}</text>"), "{svg}");
    }

    #[test]
    fn a_succession_is_dashed_where_a_transition_is_not() {
        let ws = resolved(
            "state def Modes {\n\
             \tstate off;\n\
             \tstate on;\n\
             \ttransition off_to_on first off then on;\n\
             \tsuccession on then off;\n\
             }\n\
             action def Steps {\n\
             \taction a; action b; action c;\n\
             \tfirst a then b;\n\
             \tfirst a if true then c;\n\
             \tsuccession flow from b to c;\n\
             }\n",
        );
        let drawn = |name: &str| {
            let owner = ws
                .named_elements()
                .find(|(_, declared)| *declared == name)
                .map(|(id, _)| id)
                .unwrap();
            render(
                &interconnection_diagram(ws.model(), owner),
                &Style::default(),
            )
        };
        // `aflow-succession`, with or without its guard, and
        // `succession-flow`, which is told from it by its filled head
        let svg = drawn("Steps");
        assert_eq!(svg.matches("class=\"succession\"").count(), 3, "{svg}");
        assert_eq!(svg.matches("class=\"edge\"").count(), 0, "{svg}");
        assert_eq!(svg.matches("url(#flow)").count(), 1, "{svg}");
        assert!(svg.contains(">[true]</text>"), "{svg}");
        assert!(svg.contains("stroke-dasharray: 4 3"), "{svg}");
        // and between states both the transition and the succession are
        // the plain line every state figure of the standard draws
        let svg = drawn("Modes");
        assert_eq!(svg.matches("class=\"succession\"").count(), 0, "{svg}");
        assert_eq!(svg.matches("class=\"edge\"").count(), 2, "{svg}");
    }

    #[test]
    fn a_transition_is_drawn_with_an_open_arrowhead() {
        let ws = resolved(
            "state def Modes {\n\
             \tstate off;\n\
             \tstate on;\n\
             \ttransition first off then on;\n\
             }\n",
        );
        let modes = ws
            .named_elements()
            .find(|(_, name)| *name == "Modes")
            .map(|(id, _)| id)
            .unwrap();
        let svg = render(
            &interconnection_diagram(ws.model(), modes),
            &Style::default(),
        );

        assert_eq!(svg.matches("marker-end=\"url(#transition)\"").count(), 1);
        assert!(svg.contains("class=\"tip\""));
        // a transition is directed, so nothing is drawn at its source
        assert!(!svg.contains("marker-start"));
    }

    #[test]
    fn parallel_connections_are_separated_and_labelled() {
        let ws = resolved(
            "part def Wheel { port hub; port rim; }\n\
             part def Axle { port mount; port brace; }\n\
             part def Car {\n\
             \tpart w : Wheel;\n\
             \tpart a : Axle;\n\
             \tconnect w.hub to a.mount;\n\
             \tconnect w.rim to a.brace;\n\
             }\n",
        );
        let car = ws
            .named_elements()
            .find(|(_, name)| *name == "Car")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), car);
        let style = Style::default();
        let svg = to_svg(
            &diagram,
            &crate::tests::routed_here(&diagram, &style),
            &style,
        );

        let lines: Vec<&str> = svg
            .lines()
            .filter(|line| line.starts_with("<line class=\"edge\""))
            .collect();
        assert_eq!(lines.len(), 2);
        // the pair shares both boxes, so only the lane offset keeps them apart
        assert_ne!(lines[0], lines[1]);

        for port in ["hub", "mount", "rim", "brace"] {
            assert!(svg.contains(&format!(">{port}</text>")), "{svg}");
        }
    }

    #[test]
    fn a_port_is_drawn_on_the_border_it_belongs_to() {
        // `part-def = part-def-name-compartment interconnection-view
        // compartment-stack port-l* port-r* port-t* port-b*` -- a port
        // only listed in a compartment is one a reader cannot see
        // anything connect to.
        let diagram = alone(
            "port def Fuel;\n\
             port def Air;\n\
             part def Engine {\n\
             \tport fuelIn : Fuel;\n\
             \tport airIn : Air;\n\
             }\n",
            "Engine",
        );
        let svg = render(&diagram, &Style::default());
        assert_eq!(svg.matches("<rect class=\"port\"").count(), 2, "{svg}");
        // each is named beside itself. The name alone: the compartment
        // an inch away says what it is typed by, and a second copy of
        // that only gives a line more to be drawn through
        assert_eq!(super::asides(&svg, "fuelIn").len(), 1, "{svg}");
        assert_eq!(super::asides(&svg, "airIn").len(), 1, "{svg}");
        assert!(super::asides(&svg, "fuelIn : Fuel").is_empty(), "{svg}");
        assert!(svg.contains(">fuelIn : Fuel</text>"), "{svg}");
        // and the two sit on opposite edges rather than on top of one
        // another
        let squares: Vec<&str> = svg.matches("<rect class=\"port\"").collect();
        assert_eq!(squares.len(), 2);
        let first = svg.find("<rect class=\"port\"").unwrap();
        let second = svg[first + 1..].find("<rect class=\"port\"").unwrap() + first + 1;
        assert_ne!(&svg[first..first + 40], &svg[second..second + 40]);
    }

    #[test]
    fn a_port_sits_where_the_route_leaves_the_box_not_where_a_straight_line_would() {
        // An engine that routes for itself bends, and leaves through
        // whichever border it chose. Placing the square by the straight
        // line to the other box instead leaves it on a border the line
        // never touches, with the diamond stranded somewhere else.
        let diagram = joined_by_hand(
            "port def Fuel;\npart def Tank { port out1; }\n",
            &[("Tank", "Fuel", Relation::Reference, Some("out1"))],
        );
        let style = Style::default();
        let mut layout = crate::tests::routed_here(&diagram, &style);
        let at = diagram
            .edges
            .iter()
            .position(|edge| edge.ends.0.as_deref() == Some("out1"))
            .unwrap();
        let tank = &layout.placed[diagram.edges[at].from];
        let leaves = (tank.x + tank.width / 3.0, tank.y + tank.height);
        layout.routes = vec![Vec::new(); diagram.edges.len()];
        layout.routes[at] = vec![leaves, (leaves.0, leaves.1 + 40.0), (0.0, leaves.1 + 40.0)];
        let svg = to_svg(&diagram, &layout, &style);
        let clear = port_side(&style) / 2.0;
        assert!(
            svg.contains(&format!(
                "<rect class=\"port\" x=\"{:.1}\" y=\"{:.1}\"",
                leaves.0 - clear,
                leaves.1 - clear
            )),
            "{svg}"
        );
        // and the line starts on the square's outer face, so what it
        // carries there is against the square rather than under it
        assert!(
            svg.contains(&format!("d=\"M {:.1} {:.1} ", leaves.0, leaves.1 + clear)),
            "{svg}"
        );
    }

    #[test]
    fn ports_of_one_type_get_a_square_each_rather_than_one_between_them() {
        // the lines are held apart by a lane each; the squares they end
        // on have to be held apart by the same amount, or three lines
        // arrive at one square and two of them look unattached
        let diagram = joined_by_hand(
            "port def Sig;\npart def Box { port p; port q; port r; }\n",
            &[
                ("Box", "Sig", Relation::Reference, Some("p")),
                ("Box", "Sig", Relation::Reference, Some("q")),
                ("Box", "Sig", Relation::Reference, Some("r")),
            ],
        );
        let svg = render(&diagram, &Style::default());
        let squares: Vec<&str> = svg
            .match_indices("<rect class=\"port\"")
            .map(|(at, _)| &svg[at..at + 46])
            .collect();
        assert_eq!(squares.len(), 3, "{svg}");
        assert_eq!(
            squares
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            3,
            "{svg}"
        );
    }

    #[test]
    fn ports_facing_two_boxes_the_same_way_are_spread_along_the_border() {
        // two features can be typed by two definitions that lie the same
        // way, and the border point each faces is then the same point
        let diagram = joined_by_hand(
            "port def One;\nport def Two;\npart def Box { port p; port q; }\n",
            &[
                ("Box", "One", Relation::Reference, Some("p")),
                ("Box", "Two", Relation::Reference, Some("q")),
            ],
        );
        let style = Style::default();
        let mut layout = layout(&diagram, &style);
        let box_at = diagram.edges[0].from;
        layout.placed[box_at].x = 100.0;
        layout.placed[box_at].y = 0.0;
        layout.placed[box_at].width = 200.0;
        layout.placed[box_at].height = 100.0;
        // both types straight below, so both face the middle of the
        // bottom border
        for (nth, edge) in diagram.edges.iter().enumerate() {
            let peer = &mut layout.placed[edge.to];
            peer.x = 100.0;
            peer.y = 400.0 + 400.0 * nth as f64;
            peer.width = 200.0;
            peer.height = 100.0;
        }
        let svg = to_svg(&diagram, &layout, &style);
        let squares: Vec<&str> = svg
            .match_indices("<rect class=\"port\"")
            .map(|(at, _)| &svg[at..at + 46])
            .collect();
        assert_eq!(squares.len(), 2, "{svg}");
        assert_ne!(squares[0], squares[1], "{svg}");
    }

    #[test]
    fn a_feature_typed_by_what_declares_it_sits_on_the_loop_it_draws() {
        // there is no other box to face, so the border point works out
        // as the box's own middle -- inside it, on no border at all.
        // The loop leaves the bottom border, and the square goes there.
        let diagram = joined_by_hand(
            "port def Chain { port next; }\n",
            &[("Chain", "Chain", Relation::Reference, Some("next"))],
        );
        let svg = render(&diagram, &Style::default());
        let drawn = svg.split("d=\"M ").nth(1).expect("a loop is drawn");
        let start: Vec<f64> = drawn
            .split(' ')
            .take(2)
            .map(|word| word.parse().expect("two numbers after the M"))
            .collect();
        // the square straddles the border the loop sets out from, and
        // the loop starts on its outer face
        let clear = port_side(&Style::default()) / 2.0;
        assert!(
            svg.contains(&format!(
                "<rect class=\"port\" x=\"{:.1}\" y=\"{:.1}\"",
                start[0] - clear,
                start[1] - 2.0 * clear
            )),
            "loop starts at {start:?} in {svg}"
        );
    }

    #[test]
    fn a_loop_turns_above_the_box_under_it_when_the_row_reaches_lower() {
        // `Tall` beside A puts the gap under the row below B, which sits
        // under A; turned there, the loop's legs ran down through B and
        // read as A composing B three times over.
        let diagram = joined_by_hand(
            "part def A;\npart def B { attribute x; }\npart def Tall { attribute a1; }\n",
            &[
                ("A", "A", Relation::Composition, None),
                ("A", "B", Relation::Composition, None),
            ],
        );
        let style = Style::default();
        let named = |name: &str| {
            diagram
                .nodes
                .iter()
                .position(|node| node.name == name)
                .unwrap_or_else(|| panic!("no box named {name}"))
        };
        let (a, b, tall) = (named("A"), named("B"), named("Tall"));
        let mut placed: Vec<Placed> = (0..diagram.nodes.len())
            .map(|at| place(at, 600.0, 600.0 + 60.0 * at as f64, 40.0, 40.0))
            .collect();
        placed[a] = place(a, 100.0, 20.0, 120.0, 100.0);
        placed[b] = place(b, 110.0, 180.0, 100.0, 100.0);
        placed[tall] = place(tall, 300.0, 20.0, 100.0, 300.0);
        let layout = Layout {
            placed,
            width: 700.0,
            height: 900.0,
            routes: Vec::new(),
            lanes: Vec::new(),
            packages: Vec::new(),
        };
        let svg = to_svg(&diagram, &layout, &style);
        let looped = svg
            .split("<path class=\"edge\" fill=\"none\" d=\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .find(|d| d.contains('H'))
            .unwrap_or_else(|| panic!("no loop in {svg}"));
        // M x top V band H x' V top
        let numbers: Vec<f64> = looped
            .split(' ')
            .filter_map(|word| word.parse().ok())
            .collect();
        let (left, band, right) = (numbers[0], numbers[2], numbers[3]);
        let under = &layout.placed[b];
        assert!(
            !crosses(under, (left, numbers[1]), (left, band))
                && !crosses(under, (right, band), (right, numbers[1])),
            "{looped} runs through B at {under:?}"
        );
        assert!(band > 120.0, "{looped} turns inside A");
    }

    #[test]
    fn a_portion_of_what_declares_it_loops_rather_than_collapsing() {
        // `timeslice t : Person` inside `item def Person` relates the
        // box to itself; run centre to centre it would be a line of no
        // length at all, with its marker adrift in the middle of the box
        let svg = svg_of("item def Person { timeslice was : Person; }\n");
        assert!(svg.contains("marker-start=\"url(#portion)\""), "{svg}");
        assert!(
            !svg.contains("<line class=\"edge\""),
            "a loop is a path, not a line of no length: {svg}"
        );
    }

    #[test]
    fn a_parameter_that_detours_is_drawn_where_the_detour_leaves() {
        // A line that would run under a box in the way goes round it
        // instead, leaving downward rather than through the border a
        // straight line would cross. The glyph an action's parameter is
        // drawn as has to go with it, or it is left on a border the
        // line never touches.
        let diagram = joined_by_hand(
            "attribute def Millis;\naction def Wait { in millis; }\npart def Wall;\n",
            &[("Wait", "Millis", Relation::Reference, Some("millis"))],
        );
        let style = Style::default();
        let mut layout = crate::tests::routed_here(&diagram, &style);
        let at = diagram
            .edges
            .iter()
            .position(|edge| edge.ends.0.as_deref() == Some("millis"))
            .unwrap();
        let (wait, millis) = (diagram.edges[at].from, diagram.edges[at].to);
        let wall = (0..layout.placed.len())
            .find(|&at| at != wait && at != millis)
            .unwrap();
        // stack them: the wall square between the two, so a straight
        // line from one to the other runs under it
        for (at, y) in [(wait, 0.0), (wall, 200.0), (millis, 400.0)] {
            layout.placed[at].x = 100.0;
            layout.placed[at].y = y;
            layout.placed[at].width = 200.0;
            layout.placed[at].height = 100.0;
        }
        let svg = to_svg(&diagram, &layout, &style);
        // the detour leaves the middle of the border it sets out from
        let leaves = (200.0, 100.0);
        let clear = port_side(&style) / 2.0;
        assert!(
            svg.contains(&format!(
                "<rect class=\"port\" x=\"{:.1}\" y=\"{:.1}\"",
                leaves.0 - clear,
                leaves.1 - clear
            )),
            "{svg}"
        );
        assert!(
            svg.contains(&format!("d=\"M {:.1} {:.1} V", leaves.0, leaves.1 + clear)),
            "{svg}"
        );
    }

    #[test]
    fn a_name_slides_along_its_run_to_where_no_line_covers_it() {
        // which side of its run a name falls on says nothing about what
        // is drawn there: another line can run the length of the page
        // through the very spot, and the name is the thing a reader
        // came to the line for
        let style = Style::default();
        let aside = Aside {
            run: ((0.0, 100.0), (600.0, 100.0)),
            text: "connected".to_string(),
        };
        let across = across_of(&style);
        let struck = ((0.0, 100.0 + across), (600.0, 100.0 + across));

        let put = clear_spot(&aside, &[struck], &[], &style);
        assert_eq!(covered(put, &aside.text, &[struck], &[], &style), (0, 0.0));
        // it is still beside its own run, on the other side of it
        assert!((put.1 - (100.0 - across)).abs() < 0.05, "{put:?}");

        // and with nothing in the way it stays opposite the middle
        assert_eq!(
            clear_spot(&aside, &[], &[], &style),
            (300.0, 100.0 + across)
        );
    }

    #[test]
    fn a_name_with_nowhere_clear_to_go_stays_hard_by_its_run() {
        let style = Style::default();
        let aside = Aside {
            run: ((0.0, 100.0), (600.0, 100.0)),
            text: "hidden".to_string(),
        };
        let everywhere = place(0, -1000.0, -1000.0, 3000.0, 3000.0);
        let put = clear_spot(&aside, &[], &[everywhere], &style);
        assert_eq!(put, (300.0, 100.0 + across_of(&style)));
    }

    #[test]
    fn a_name_gives_way_to_a_box_that_would_be_drawn_over_it() {
        // the boxes are drawn after the names, so a name under one is
        // not dimmed but gone, which is why a box costs a name its
        // whole width where a line costs it the letters it runs through
        let style = Style::default();
        let aside = Aside {
            run: ((0.0, 100.0), (600.0, 100.0)),
            text: "hidden".to_string(),
        };
        let over = Placed {
            node: 0,
            x: 200.0,
            y: 60.0,
            width: 200.0,
            height: 60.0,
        };
        let put = clear_spot(&aside, &[], &[over], &style);
        assert_eq!(covered(put, &aside.text, &[], &[over], &style), (0, 0.0));
        assert!(!overlaps(
            &text_box(put, "middle", &aside.text, &style),
            &over
        ));
    }

    #[test]
    fn a_name_would_rather_be_run_through_than_hidden_under_a_box() {
        // the two do not trade against each other: a box is drawn after
        // the names and a name under one is gone, where a line through
        // one costs it the letters it runs through and the ground it
        // stands on keeps even those
        let style = Style::default();
        let aside = Aside {
            run: ((0.0, 100.0), (600.0, 100.0)),
            text: "counted".to_string(),
        };
        let across = across_of(&style);
        // the side the name falls on anyway is clear of every line and
        // under a box for the whole length of the run; the other side
        // has a line down all of it
        let over = Placed {
            node: 0,
            x: 0.0,
            y: 100.0 + across - 10.0,
            width: 600.0,
            height: 20.0,
        };
        let struck = ((0.0, 100.0 - across), (600.0, 100.0 - across));

        let put = clear_spot(&aside, &[struck], &[over], &style);
        assert!((put.1 - (100.0 - across)).abs() < 0.05, "{put:?}");
        assert_eq!(covered(put, &aside.text, &[struck], &[over], &style).0, 0);
    }

    #[test]
    fn a_port_name_that_would_land_on_one_already_written_is_set_out_a_row() {
        // two ports on one border can sit closer together than their
        // names are long, and one name over another leaves neither
        // readable
        let style = Style::default();
        let mut written = Vec::new();
        let mut out = String::new();
        // both leave the same border downward, closer together than
        // `shaftPort_x` is wide
        for at in [(100.0, 50.0), (140.0, 50.0)] {
            port(
                &mut out,
                &mut written,
                at,
                (at.0, 90.0),
                "shaftPort_x",
                None,
                &style,
            );
        }

        let rows: Vec<f64> = out
            .lines()
            .filter(|line| line.starts_with("<text"))
            .map(|line| anchor_tests::number(line, " y=\""))
            .collect();
        assert_eq!(rows.len(), 2, "{out}");
        assert!((rows[1] - rows[0]).abs() >= style.line_height, "{out}");
        assert!(!overlaps(&written[0], &written[1]), "{written:?}");
    }

    #[test]
    fn a_name_written_over_the_drawing_stands_on_a_ground_of_its_own() {
        // a drawing gets dense enough that every spot along a run has a
        // line through it, and where the name cannot be moved clear it
        // is read against whatever the lines there are doing
        let svg = svg_of(
            "part def A;\n\
             connection def D {\n\
             \tend one : A;\n\
             }\n",
        );
        assert!(svg.contains("<text class=\"aside\""), "{svg}");
        assert!(
            svg.contains(
                ".aside { fill: #000000; paint-order: stroke; \
                          stroke: #ffffff; stroke-width: 3; stroke-linejoin: round; }"
            ),
            "{svg}"
        );
    }

    #[test]
    fn a_name_on_a_bent_line_is_written_clear_of_the_run_it_carries() {
        // the name was set off to one side of the line's far end, which
        // for a bent line is not the run the name is written along:
        // where the line doubled back on itself, the offset put the
        // name back over the channel and it was drawn through the words
        let ws = resolved(
            "part def A;\n\
             part def Wall;\n\
             connection def D {\n\
             \tend one : A;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let mut layout = crate::tests::routed_here(&diagram, &style);
        // one row, with the wall standing between the two boxes the
        // line joins: a straight line would run under it, so the line
        // drops into the channel beneath the row and runs back along it
        let row: Vec<usize> = ["A", "Wall", "D"]
            .iter()
            .map(|name| {
                (0..layout.placed.len())
                    .find(|&at| diagram.nodes[layout.placed[at].node].name == *name)
                    .expect("the box is drawn")
            })
            .collect();
        for (nth, &at) in row.iter().enumerate() {
            layout.placed[at].x = 300.0 * nth as f64;
            layout.placed[at].y = 0.0;
            layout.placed[at].width = 200.0;
            layout.placed[at].height = 100.0;
        }
        let svg = to_svg(&diagram, &layout, &style);

        let route = svg
            .lines()
            .find(|line| line.starts_with("<path class=\"edge\""))
            .expect("the line went round the wall");
        let channel: f64 = route
            .split(" V ")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .and_then(|it| it.parse().ok())
            .expect("the channel it runs along");
        let name = svg
            .lines()
            .find(|line| line.contains(">one<"))
            .expect("the end is named beside the line");
        let put = anchor_tests::number(name, " y=\"");
        // half the font is what a line has to clear to miss the letters
        assert!(
            (put - channel).abs() >= 0.5 * style.font_size,
            "`one` is written at {put}, on the run at {channel}\n{svg}"
        );
    }

    #[test]
    fn two_detours_leaving_one_box_set_out_from_different_points() {
        // both would leave the middle of the border it faces them
        // through, piling their markers -- and the square of any port
        // they name -- on the one point
        let diagram = joined_by_hand(
            "attribute def One;\nattribute def Two;\n\
             action def Act { in a; in b; }\npart def Wall;\n",
            &[
                ("Act", "One", Relation::Reference, Some("a")),
                ("Act", "Two", Relation::Reference, Some("b")),
            ],
        );
        let style = Style::default();
        let mut layout = layout(&diagram, &style);
        let act = diagram.edges[0].from;
        let wall = (0..layout.placed.len())
            .find(|at| *at != act && diagram.edges.iter().all(|edge| edge.to != *at))
            .expect("a box nothing is typed by");
        // stack them, so a straight line to either type runs under the
        // wall and has to go round it
        layout.placed[act].x = 100.0;
        layout.placed[act].y = 0.0;
        layout.placed[wall].x = 100.0;
        layout.placed[wall].y = 200.0;
        for (nth, edge) in diagram.edges.iter().enumerate() {
            layout.placed[edge.to].x = 100.0;
            layout.placed[edge.to].y = 400.0 + 200.0 * nth as f64;
        }
        for at in [act, wall] {
            layout.placed[at].width = 300.0;
            layout.placed[at].height = 100.0;
        }
        for edge in &diagram.edges {
            layout.placed[edge.to].width = 300.0;
            layout.placed[edge.to].height = 100.0;
        }
        let svg = to_svg(&diagram, &layout, &style);
        let mark = "<path class=\"edge\" fill=\"none\" d=\"M ";
        let starts: Vec<&str> = svg
            .match_indices(mark)
            .map(|(at, _)| &svg[at + mark.len()..at + mark.len() + 11])
            .collect();
        assert_eq!(starts.len(), 2, "{svg}");
        assert_ne!(starts[0], starts[1], "{svg}");
    }

    #[test]
    fn a_route_arriving_at_a_port_stops_at_its_square_too() {
        // the far end of a route names a port as readily as the near
        // one, and is held off the square by the same half a square
        let ws = resolved(
            "port def Fuel;\n\
             part def Tank { port out1 : Fuel; }\n\
             part def Engine { port in1 : Fuel; }\n\
             part def Car {\n\
             \tpart t : Tank;\n\
             \tpart e : Engine;\n\
             \tconnect t.out1 to e.in1;\n\
             }\n",
        );
        let car = ws
            .named_elements()
            .find(|(_, name)| *name == "Car")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), car);
        let style = Style::default();
        let mut layout = layout(&diagram, &style);
        let at = diagram
            .edges
            .iter()
            .position(|edge| edge.ends.1.as_deref() == Some("in1"))
            .unwrap();
        let edge = &diagram.edges[at];
        let (from, to) = (&layout.placed[edge.from], &layout.placed[edge.to]);
        let leaves = (from.x + from.width / 3.0, from.y + from.height);
        let arrives = (to.x + to.width / 3.0, to.y + to.height);
        let below = leaves.1.max(arrives.1) + 40.0;
        layout.routes = vec![Vec::new(); diagram.edges.len()];
        layout.routes[at] = vec![leaves, (leaves.0, below), (arrives.0, below), arrives];
        let svg = to_svg(&diagram, &layout, &style);
        let clear = port_side(&style) / 2.0;
        assert!(
            svg.contains(&format!(
                "<rect class=\"port\" x=\"{:.1}\" y=\"{:.1}\"",
                arrives.0 - clear,
                arrives.1 - clear
            )),
            "{svg}"
        );
        assert!(
            svg.contains(&format!("H {:.1} V {:.1}\"", arrives.0, arrives.1 + clear)),
            "{svg}"
        );
    }

    #[test]
    fn each_compartment_gets_a_rule_a_label_and_one_line_each() {
        let diagram = alone(
            "part def FuelPort;\n\
             part def Engine {\n\
             	attribute power;\n\
             	port fuelIn : FuelPort;\n\
             }\n",
            "Engine",
        );
        let svg = render(&diagram, &Style::default());
        // one rule and one label per compartment: the standard names
        // every compartment after what it holds
        assert_eq!(svg.matches("<line class=\"rule\"").count(), 2);
        assert!(svg.contains(">attributes</text>"), "{svg}");
        assert!(svg.contains(">ports</text>"), "{svg}");
        assert!(svg.contains(">power</text>"));
        assert!(svg.contains(">fuelIn : FuelPort</text>"));
    }

    #[test]
    fn nested_parts_are_drawn_as_boxes_inside_their_parent() {
        let ws = resolved(
            "part def Bolt;\n\
             part def Wheel { part bolt : Bolt; }\n\
             part def Car {\n\
             \tpart w : Wheel;\n\
             }\n",
        );
        let car = ws
            .named_elements()
            .find(|(_, name)| *name == "Car")
            .map(|(id, _)| id)
            .unwrap();
        let svg = render(&interconnection_diagram(ws.model(), car), &Style::default());

        // the part and the sub-part it holds
        assert_eq!(svg.matches("<rect class=\"box\"").count(), 2);
        assert!(svg.contains(">w : Wheel</text>"));
        assert!(svg.contains(">^bolt : Bolt</text>"));
    }

    #[test]
    fn a_flow_stops_at_a_crossed_circle() {
        // `terminate-node` is a circle with the cross inside it, where a
        // bare cross is no figure of the notation
        let ws = resolved("action def A { action a; action stop terminate; first a then stop; }\n");
        let owner = ws
            .named_elements()
            .find(|(_, name)| *name == "A")
            .map(|(id, _)| id)
            .unwrap();
        let svg = render(
            &interconnection_diagram(ws.model(), owner),
            &Style::default(),
        );
        let glyph = svg
            .lines()
            .position(|line| line.starts_with("<circle class=\"box\""))
            .expect("the circle");
        assert!(
            svg.lines()
                .nth(glyph + 1)
                .is_some_and(|line| line.starts_with("<path class=\"rule\" d=\"M ")),
            "{svg}"
        );
    }

    #[test]
    fn a_usage_referred_to_is_drawn_with_a_dashed_outline() {
        // `part-ref`: the figure of `part` with its border dashed
        let ws = resolved("part def E;\npart def Car { part e : E; ref part driver : E; }\n");
        let car = ws
            .named_elements()
            .find(|(_, name)| *name == "Car")
            .map(|(id, _)| id)
            .unwrap();
        let svg = render(&interconnection_diagram(ws.model(), car), &Style::default());
        assert_eq!(svg.matches("<rect class=\"box\"").count(), 1, "{svg}");
        assert_eq!(svg.matches("<rect class=\"box ref\"").count(), 1, "{svg}");
        assert!(svg.contains(".ref { stroke-dasharray: 6 4; }"), "{svg}");
        assert!(svg.contains(">\u{ab}ref part\u{bb}</text>"), "{svg}");
    }

    #[test]
    fn a_compartment_is_titled_in_the_middle() {
        // every `*-compartment` figure of the standard centres its title
        // over lines that start at the left
        let svg = svg_of("part def A { attribute mass; }\n");
        let title = svg
            .lines()
            .find(|line| line.contains(">attributes</text>"))
            .expect("the title");
        assert!(title.contains("text-anchor=\"middle\""), "{title}");
        let line = svg
            .lines()
            .find(|line| line.contains(">mass</text>"))
            .expect("the line");
        assert!(!line.contains("text-anchor"), "{line}");
    }

    #[test]
    fn a_definition_without_features_gets_no_rule() {
        let svg = svg_of("part def Bare;\n");
        assert!(!svg.contains("class=\"rule\""));
        assert_eq!(svg.matches("<rect class=\"box\"").count(), 1);
    }

    #[test]
    fn the_document_carries_its_own_palette_and_size() {
        let svg = svg_of("part def A;\n");
        assert!(svg.contains("prefers-color-scheme: dark"));
        assert!(svg.contains("viewBox=\"0 0 "));
        assert!(svg.contains("font-family="));
    }

    /// A skin's font is CSS, and CSS quotes a family with a space in its
    /// name. Written bare, the first quote ended the attribute: the
    /// drawing was no SVG at all, and a font could add attributes of its
    /// own to the document element.
    #[test]
    fn a_font_is_written_as_text_in_its_attribute() {
        let ws = resolved("part def A;\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let mut style = Style::default();
        style.skin.font = "\"Helvetica Neue\", Arial".to_string();
        let svg = render(&diagram, &style);
        assert!(
            svg.contains("font-family=\"&quot;Helvetica Neue&quot;, Arial\""),
            "{svg}"
        );
        style.skin.font = "x\" onload=\"alert(1)".to_string();
        let svg = render(&diagram, &style);
        assert!(!svg.contains(" onload=\""), "{svg}");
    }

    #[test]
    fn markup_in_names_is_escaped() {
        let mut model = Model::new();
        let definition = model.create(ElementKind::PartDefinition);
        model.set(
            definition,
            "declaredName",
            Value::String("A<B>&\"C\"'D'".to_string()),
        );
        let diagram = definition_diagram(&model, &[definition]);
        let svg = render(&diagram, &Style::default());

        // (in the quotes a name that is not a basic one is written in,
        // with its own quotes escaped the way SysML escapes them)
        assert!(svg.contains("&apos;A&lt;B&gt;&amp;&quot;C&quot;\\&apos;D\\&apos;&apos;"));
        assert!(!svg.contains("A<B>"));
    }

    #[test]
    fn an_empty_diagram_still_renders_a_valid_document() {
        let svg = render(&Diagram::default(), &Style::default());
        assert!(svg.starts_with("<svg xmlns="));
        assert!(svg.ends_with("</svg>\n"));
        assert!(!svg.contains("<rect"));
    }

    #[test]
    fn escaping_leaves_ordinary_text_alone() {
        assert_eq!(escape("plain text 123"), "plain text 123");
        assert_eq!(escape(""), "");
        // tab, newline and return are the control characters XML keeps
        assert_eq!(escape("a\tb\nc\rd"), "a\tb\nc\rd");
        assert_eq!(escape("ここ"), "ここ");
    }

    /// A control character in a model reaches the drawing as a name or a
    /// line of prose, and there is no spelling of one that XML accepts.
    #[test]
    fn a_character_xml_cannot_carry_never_reaches_the_drawing() {
        let dropped = "\u{0}\u{7}\u{b}\u{c}\u{1b}\u{1f}\u{fffe}\u{ffff}";
        assert_eq!(escape(&format!("a{dropped}b")), "ab");

        let mut model = Model::new();
        let definition = model.create(ElementKind::PartDefinition);
        model.set(
            definition,
            "declaredName",
            Value::String(format!("Bel{dropped}l No. 5")),
        );
        let diagram = definition_diagram(&model, &[definition]);
        let svg = render(&diagram, &Style::default());
        assert!(svg.contains("Bell No. 5"));
        assert!(svg.chars().all(xml_carries), "the SVG is not well-formed");

        // and the box is the size the name without them measures, since
        // that is the width it was laid out at
        let mut plain = Model::new();
        let same = plain.create(ElementKind::PartDefinition);
        plain.set(
            same,
            "declaredName",
            Value::String("Bell No. 5".to_string()),
        );
        let plain = render(&definition_diagram(&plain, &[same]), &Style::default());
        assert_eq!(svg, plain);
    }

    #[test]
    fn every_box_carries_its_node_label() {
        let ws = resolved("part def Alpha;\npart def Beta;\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let svg = render(&diagram, &Style::default());
        let names: Vec<&Node> = diagram.nodes.iter().collect();
        for node in names {
            assert!(svg.contains(&format!(">{}</text>", node.name)));
        }
    }
}

#[cfg(test)]
mod port_tests {
    use super::*;
    use crate::tests::resolved;
    use crate::{interconnection_diagram, render};

    fn car() -> String {
        let ws = resolved(
            "part def Wheel { port hub; }\n\
             part def Axle { port mount; }\n\
             part def Car {\n\
             \tpart w : Wheel;\n\
             \tpart a : Axle;\n\
             \tconnect w.hub to a.mount;\n\
             }\n",
        );
        let car = ws
            .named_elements()
            .find(|(_, name)| *name == "Car")
            .map(|(id, _)| id)
            .unwrap();
        render(&interconnection_diagram(ws.model(), car), &Style::default())
    }

    #[test]
    fn a_connection_ends_at_a_port_square_on_each_border() {
        let svg = car();
        assert_eq!(svg.matches("<rect class=\"port\"").count(), 2);
        assert!(svg.contains(">hub</text>") && svg.contains(">mount</text>"));
    }

    #[test]
    fn ports_are_drawn_after_the_boxes_they_sit_on() {
        let svg = car();
        // a port straddles the border, so a box painted over it would cut
        // it in half
        let last_box = svg.rfind("<rect class=\"box\"").unwrap();
        let first_port = svg.find("<rect class=\"port\"").unwrap();
        assert!(first_port > last_box, "ports must come last");
    }

    #[test]
    fn the_two_names_of_one_connection_sit_on_opposite_sides() {
        let ws = resolved(
            "part def Wheel { port hub; }\n\
             part def Axle { port mount; }\n\
             part def Car {\n\
             \tpart w : Wheel;\n\
             \tpart a : Axle;\n\
             \tconnect w.hub to a.mount;\n\
             }\n",
        );
        let car = ws
            .named_elements()
            .find(|(_, name)| *name == "Car")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), car);
        let style = Style::default();
        let placed = crate::tests::routed_here(&diagram, &style);
        let svg = to_svg(&diagram, &placed, &style);

        let y_of = |name: &str| -> f64 {
            let at = super::asides(&svg, name)[0];
            let head = &svg[..at];
            let start = head.rfind("y=\"").unwrap() + 3;
            head[start..].split('"').next().unwrap().parse().unwrap()
        };
        // each name sits beside its own port, on the border of the box
        // that declares it, rather than beside the line between them
        let x_of = |name: &str| -> f64 {
            let at = super::asides(&svg, name)[0];
            let head = &svg[..at];
            let start = head.rfind("x=\"").unwrap() + 3;
            head[start..].split('"').next().unwrap().parse().unwrap()
        };
        // each sits nearer the box that declares it than the other one
        let reach = |name: &str, box_: &Placed| {
            let (x, y) = (x_of(name), y_of(name));
            (x - (box_.x + box_.width / 2.0)).hypot(y - (box_.y + box_.height / 2.0))
        };
        let near = |name: &str, at: usize| {
            let mine = reach(name, &placed.placed[at]);
            let theirs = reach(name, &placed.placed[1 - at]);
            assert!(mine < theirs, "`{name}` is written beside the wrong box");
        };
        near("hub", 0);
        near("mount", 1);
        // and neither is written inside the box it sits on
        let wheel = &placed.placed[0];
        let (x, y) = (x_of("hub"), y_of("hub"));
        assert!(
            x <= wheel.x
                || x >= wheel.x + wheel.width
                || y <= wheel.y
                || y >= wheel.y + wheel.height,
            "hub is written inside its box"
        );
    }
}

#[cfg(test)]
pub(crate) mod anchor_tests {
    use super::*;
    use crate::tests::resolved;
    use crate::{definition_diagram, interconnection_diagram, layout};

    /// One port named by two connections: the second box lies straight
    /// ahead of the first, so one line runs straight there and the other
    /// has to go round it.
    pub(crate) const TWICE: &str = "port def P;\n\
                         part def Src { port o : P; }\n\
                         part def Dst { port i : P; }\n\
                         part def Sys {\n\
                         \tpart s : Src;\n\
                         \tpart d1 : Dst;\n\
                         \tpart d2 : Dst;\n\
                         \tconnect s.o to d1.i;\n\
                         \tconnect s.o to d2.i;\n\
                         }\n";

    pub(crate) fn diagram_of(source: &str, name: &str) -> Diagram {
        let ws = resolved(source);
        let owner = ws
            .named_elements()
            .find(|(_, declared)| *declared == name)
            .map(|(id, _)| id)
            .expect("the definition is declared");
        interconnection_diagram(ws.model(), owner)
    }

    /// The value of one `name="123.4"` attribute.
    pub(crate) fn number(text: &str, key: &str) -> f64 {
        text.split(key)
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| panic!("`{key}` in `{text}`"))
    }

    /// The middle of every square a port is drawn as.
    pub(crate) fn squares(svg: &str) -> Vec<(f64, f64)> {
        svg.lines()
            .filter(|line| line.starts_with("<rect class=\"port\""))
            .map(|line| {
                let side = number(line, " width=\"");
                (
                    number(line, " x=\"") + side / 2.0,
                    number(line, " y=\"") + side / 2.0,
                )
            })
            .collect()
    }

    /// Where every edge meets a box, both ends of it: the two ends of a
    /// straight line, and the first and last point of a routed one.
    pub(crate) fn edge_ends(svg: &str) -> Vec<((f64, f64), (f64, f64))> {
        svg.lines()
            .filter_map(|line| {
                if line.starts_with("<line class=\"edge\"") {
                    return Some((
                        (number(line, " x1=\""), number(line, " y1=\"")),
                        (number(line, " x2=\""), number(line, " y2=\"")),
                    ));
                }
                let path = line
                    .starts_with("<path class=\"edge\"")
                    .then(|| line.split(" d=\"").nth(1))
                    .flatten()?;
                let mut walked = path.split('"').next()?.split_whitespace();
                let mut at = (0.0, 0.0);
                let mut first = None;
                while let Some(step) = walked.next() {
                    let mut number = || walked.next().and_then(|it| it.parse::<f64>().ok());
                    match step {
                        "H" => at.0 = number()?,
                        "V" => at.1 = number()?,
                        // `M` and `L`, the only other commands the
                        // renderer writes
                        _ => at = (number()?, number()?),
                    }
                    first = first.or(Some(at));
                }
                Some((first?, at))
            })
            .collect()
    }

    /// How many of `squares` the line touching `at` could be said to
    /// leave from: the square is drawn round the point a line sets out
    /// from, half a side away.
    pub(crate) fn leaves(squares: &[(f64, f64)], at: (f64, f64), style: &Style) -> usize {
        let clear = port_side(style) / 2.0;
        squares
            .iter()
            .filter(|square| (at.0 - square.0).hypot(at.1 - square.1) - clear < 0.05)
            .count()
    }

    #[test]
    fn ports_nothing_reaches_are_spread_evenly_down_their_side() {
        // placing them at (k + 1) / (k + 2) of the height would
        // converge on the bottom corner: the third one on a side and
        // everything after it would pile up there
        // untyped, so nothing is drawn for the ports to face
        let mut source = String::from("part def Eight {\n");
        for nth in 0..8 {
            source.push_str(&format!("\tport p{nth};\n"));
        }
        source.push_str("}\n");
        let ws = resolved(&source);
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let placed = layout(&diagram, &style);
        let svg = to_svg(&diagram, &placed, &style);

        let squares = squares(&svg);
        assert_eq!(squares.len(), 8, "{svg}");
        for side in [
            placed.placed[0].x,
            placed.placed[0].x + placed.placed[0].width,
        ] {
            let mut down: Vec<f64> = squares
                .iter()
                .filter(|square| (square.0 - side).abs() < 0.05)
                .map(|square| square.1)
                .collect();
            down.sort_by(f64::total_cmp);
            assert_eq!(down.len(), 4, "{squares:?}");
            let step = down[1] - down[0];
            for gap in down.windows(2) {
                assert!((gap[1] - gap[0] - step).abs() < 0.05, "{down:?}");
            }
        }
    }

    #[test]
    fn both_lines_naming_one_port_set_out_from_its_square() {
        let diagram = diagram_of(TWICE, "Sys");
        let style = Style::default();
        // routed here rather than by ELK, which is how a swimlane view
        // is drawn: a line with nothing in its way stays straight
        let svg = to_svg(
            &diagram,
            &crate::tests::routed_here(&diagram, &style),
            &style,
        );

        // one square for `o` and one for each `i`, not two for `o`
        let squares = squares(&svg);
        assert_eq!(squares.len(), 3, "{svg}");
        // one line runs straight and the other is routed round the box
        // in the way, and both leave `o` where its square is drawn
        let drawn = edge_ends(&svg);
        assert_eq!(drawn.len(), 2, "{svg}");
        for (start, finish) in drawn {
            assert_eq!(leaves(&squares, start, &style), 1, "{svg}");
            assert_eq!(leaves(&squares, finish, &style), 1, "{svg}");
        }
    }

    #[test]
    fn both_lines_arriving_at_one_port_meet_the_same_square() {
        let diagram = diagram_of(
            "port def P;\n\
             part def Src { port o : P; }\n\
             part def Dst { port i : P; }\n\
             part def Sys {\n\
             \tpart d : Dst;\n\
             \tpart s1 : Src;\n\
             \tpart s2 : Src;\n\
             \tconnect s1.o to d.i;\n\
             \tconnect s2.o to d.i;\n\
             }\n",
            "Sys",
        );
        let style = Style::default();
        let svg = to_svg(&diagram, &layout(&diagram, &style), &style);

        let squares = squares(&svg);
        assert_eq!(squares.len(), 3, "{svg}");
        let drawn = edge_ends(&svg);
        assert_eq!(drawn.len(), 2, "{svg}");
        for (start, finish) in drawn {
            assert_eq!(leaves(&squares, start, &style), 1, "{svg}");
            assert_eq!(leaves(&squares, finish, &style), 1, "{svg}");
        }
    }

    #[test]
    fn a_second_line_to_a_settled_port_goes_round_its_box_to_it() {
        // The engine brought the binding into the tank from above, but
        // the connection before it had already put the `vent` square on
        // the tank's bottom border. The binding's last leg was drawn
        // straight from above to that square: through the tank, under its
        // fill, and out at a border the line seemed to stop on for no
        // reason.
        let ws = resolved(
            "part def Tank { port vent; }\n\
             part def Engine { port inlet; }\n\
             part def Car {\n\
             \tport ext;\n\
             \tpart tank : Tank;\n\
             \tpart eng : Engine;\n\
             \tconnect tank.vent to eng.inlet;\n\
             \tbind ext = tank.vent;\n\
             }\n",
        );
        let car = ws
            .named_elements()
            .find(|(_, name)| *name == "Car")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), car);
        let style = Style::default();
        let named = |name: &str| {
            diagram
                .nodes
                .iter()
                .position(|node| node.name.split(' ').next() == Some(name))
                .unwrap_or_else(|| panic!("no box named {name}"))
        };
        let (ext, tank, eng) = (named("ext"), named("tank"), named("eng"));
        // a column: ext over the tank over the engine, every line
        // routed straight down from the box above to the one below
        let mut placed: Vec<Placed> = (0..diagram.nodes.len())
            .map(|at| Placed {
                node: at,
                x: 400.0,
                y: 40.0 * at as f64,
                width: 30.0,
                height: 30.0,
            })
            .collect();
        for (at, y, height) in [(ext, 20.0, 50.0), (tank, 200.0, 100.0), (eng, 450.0, 50.0)] {
            placed[at] = Placed {
                node: at,
                x: 20.0,
                y,
                width: 100.0,
                height,
            };
        }
        let routes = diagram
            .edges
            .iter()
            .map(|edge| {
                let (from, to) = (&placed[edge.from], &placed[edge.to]);
                vec![(70.0, from.y + from.height), (70.0, to.y)]
            })
            .collect();
        let layout = Layout {
            placed,
            width: 400.0,
            height: 560.0,
            routes,
            lanes: Vec::new(),
            packages: Vec::new(),
        };
        let svg = to_svg(&diagram, &layout, &style);

        // one vent square, and no line drawn through the tank to it
        assert_eq!(super::asides(&svg, "vent").len(), 1, "{svg}");
        let box_of = &layout.placed[tank];
        for d in svg
            .split("<path class=\"edge\" fill=\"none\" d=\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
        {
            let mut walked: Vec<(f64, f64)> = Vec::new();
            let mut words = d.split(' ');
            while let Some(command) = words.next() {
                let mut number = || -> f64 { words.next().unwrap().parse().unwrap() };
                let (x, y) = walked.last().copied().unwrap_or((0.0, 0.0));
                match command {
                    "M" | "L" => walked.push((number(), number())),
                    "H" => walked.push((number(), y)),
                    _ => {
                        assert_eq!(command, "V", "{command} in {d}");
                        walked.push((x, number()));
                    }
                }
            }
            for leg in walked.windows(2) {
                let ((x1, y1), (x2, y2)) = (leg[0], leg[1]);
                assert!(x1 == x2 || y1 == y2, "a slanted leg in {d}");
                assert!(
                    !crosses(box_of, leg[0], leg[1]),
                    "{d} runs through the tank at {box_of:?}"
                );
            }
        }
    }

    #[test]
    fn a_line_to_a_part_inside_a_box_is_drawn_over_the_box_to_the_part() {
        let ws = resolved(
            "state def S {\n\
             \tstate a; state b { state c; state d; transition first c then c; }\n\
             \ttransition first a then b.d;\n\
             }\n",
        );
        let owner = ws
            .named_elements()
            .find(|(_, name)| *name == "S")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = crate::interconnection_diagram(ws.model(), owner);
        let style = Style::default();
        let laid_out = crate::layout(&diagram, &style);
        let svg = to_svg(&diagram, &laid_out, &style);

        // two heads: the loop's and the one that comes in from outside,
        // which the line to the border does not have
        assert_eq!(svg.matches("url(#transition)").count(), 2, "{svg}");
        let b = diagram.nodes.iter().position(|it| it.name == "b").unwrap();
        let rect = &laid_out.placed[b];
        let inners = child_boxes(
            &diagram.nodes[b],
            (rect.x, rect.y, rect.width, rect.height),
            &style,
        );
        // the last line drawn comes up into the bottom of `d`, over
        // every box
        let last = svg.rfind("marker-end=\"url(#transition)\"").unwrap();
        assert!(last > svg.rfind("<rect class=\"box\"").unwrap());
        let (x, y, width, height) = inners[1];
        let start = svg[..last].rfind(" d=\"").unwrap();
        let words: Vec<&str> = svg[start..last]
            .trim_end_matches("\" ")
            .split(' ')
            .collect();
        let landed: f64 = words[words.len() - 1].parse().unwrap();
        assert!((landed - (y + height)).abs() < 0.1, "{words:?}");
        let across: f64 = words[words.len() - 3].parse().unwrap();
        assert!(x < across && across < x + width, "{words:?}");
    }

    #[test]
    fn a_send_and_an_accept_carry_their_flags() {
        let ws = resolved(
            "item def Sig; action def A { action s send new Sig(); then action a accept Sig; \
             then action b; }\n",
        );
        let owner = ws
            .named_elements()
            .find(|(_, name)| *name == "A")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = crate::interconnection_diagram(ws.model(), owner);
        let style = Style::default();
        let svg = to_svg(&diagram, &crate::layout(&diagram, &style), &style);
        assert_eq!(svg.matches("<path class=\"initial\"").count(), 2, "{svg}");
    }

    #[test]
    fn a_bar_is_named_beside_itself_and_clear_of_it() {
        let ws = resolved("action def A { fork fk; action b; first fk then b; }\n");
        let owner = ws
            .named_elements()
            .find(|(_, name)| *name == "A")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = crate::interconnection_diagram(ws.model(), owner);
        let style = Style::default();
        let laid_out = crate::layout(&diagram, &style);
        let at = diagram.nodes.iter().position(|it| it.name == "fk").unwrap();
        let bar = &laid_out.placed[at];
        let (put, anchor) = super::marker_name(&diagram.nodes[at], bar, &style).unwrap();
        let name = text_box(put, anchor, "fk", &style);
        assert!(!overlaps(&name, bar));
        assert!(name.x + name.width <= laid_out.width);
    }

    #[test]
    fn a_name_on_a_run_too_short_to_hold_it_moves_off_what_is_there() {
        // a package's border and a box just inside it: the gap between
        // them is the whole of the run
        let style = Style::default();
        let aside = Aside {
            run: ((100.0, 40.0), (100.0, 50.0)),
            text: "\u{ab}private import\u{bb}".to_string(),
        };
        let taken = [Placed {
            node: 0,
            x: 96.0,
            y: 30.0,
            width: 40.0,
            height: 30.0,
        }];
        let put = clear_spot(&aside, &[], &taken, &style);
        let rect = text_box(put, "middle", &aside.text, &style);
        assert!(!overlaps(&rect, &taken[0]), "{put:?}");
    }

    #[test]
    fn two_lines_to_a_port_its_box_does_not_list_share_one_square() {
        let ws = resolved(
            "part def A { out item o; attribute v; }\n\
             part def T {\n\
             \tpart a : A; part b : A; part c : A;\n\
             \tflow a.o to b.o; flow a.o to c.o; bind a.v = b.v; bind a.v = c.v;\n\
             }\n",
        );
        let owner = ws
            .named_elements()
            .find(|(_, name)| *name == "T")
            .map(|(id, _)| id)
            .unwrap();
        let svg = crate::render(
            &crate::interconnection_diagram(ws.model(), owner),
            &Style::default(),
        );
        let squares: Vec<f64> = svg
            .lines()
            .filter(|line| line.starts_with("<rect class=\"port\""))
            .map(|line| anchor_tests::number(line, " y=\""))
            .collect();
        // two on `a`, and two each on `b` and on `c`
        assert_eq!(squares.len(), 6, "{svg}");
        // each line as its heights, in the order it walks them
        let walked: Vec<Vec<f64>> = svg
            .lines()
            .filter(|line| line.starts_with("<path class=\"edge\""))
            .map(|line| {
                line.split(['V', '"'])
                    .skip(1)
                    .filter_map(|run| run.split_whitespace().next()?.parse().ok())
                    .collect()
            })
            .collect();
        // the two drawn round to a square run at heights of their own
        let (flow, bind) = (walked[1][0], walked[3][0]);
        assert!((flow - bind).abs() > 1.0, "{walked:?}");
        // and an arrowhead stops at the square it points at, not under it
        for line in &walked[..2] {
            assert!(squares.contains(line.last().unwrap()), "{walked:?}");
        }
    }
}
