//! Where the boxes go: the Eclipse Layout Kernel.
//!
//! `elkrs` is ELK's own algorithms ported to Rust, so the engine is linked
//! in and runs here rather than being spawned and spoken to in JSON.
//! Everything visible is still drawn by this crate's renderer in the
//! standard's notation; only the positions and the routes come from ELK.
//! Both, because it picks them together: a line drawn straight across a
//! layout arranged for bends ends up where ELK left no room. Where ELK
//! routes nothing, the renderer routes for itself.

use elkrs::alg_layered::options_gen::{
    SPACING_EDGE_EDGE_BETWEEN_LAYERS, SPACING_EDGE_NODE_BETWEEN_LAYERS,
    SPACING_NODE_NODE_BETWEEN_LAYERS, THOROUGHNESS,
};
use elkrs::core::engine::RecursiveGraphLayoutEngine;
use elkrs::core::options_gen::{
    Direction, ElkPadding, HierarchyHandling, PortConstraints, PortSide, ALGORITHM, DIRECTION,
    HIERARCHY_HANDLING, PADDING, PORT_CONSTRAINTS, PORT_SIDE, SPACING_COMPONENT_COMPONENT,
    SPACING_NODE_NODE, SPACING_PORT_PORT,
};
use elkrs::graph::graph::{EdgeId, ElementId, ElkGraph, NodeId, ShapeId};

use crate::graph::Relation;
use crate::layout::{enclosed, Frame, Layout, Placed};
use crate::{Diagram, Style};

/// Where ELK puts every box of `diagram`, at the sizes it was measured at.
pub(crate) fn elk_layout(diagram: &Diagram, sizes: &[(f64, f64)], style: &Style) -> Layout {
    let mut built = Built::of(diagram, sizes, style);
    let elk = elkrs::create_elk();
    RecursiveGraphLayoutEngine::new(&elk.algorithms)
        .layout(&mut built.graph)
        .expect("every node this crate builds asks for an algorithm ELK has");
    built.read(diagram, sizes, style)
}

/// The diagram as an ELK graph, with what is needed to read the answer
/// back: which ELK node each box and each package became, and which ELK
/// edge each relation did.
struct Built {
    graph: ElkGraph,
    nodes: Vec<Option<NodeId>>,
    groups: Vec<NodeId>,
    /// Indexed by relation, as the routes read back from it are.
    edges: Vec<Option<EdgeId>>,
}

impl Built {
    /// Boxes at the sizes this crate measured, packages as nodes holding
    /// what they contain, and the relations between them as edges.
    fn of(diagram: &Diagram, sizes: &[(f64, f64)], style: &Style) -> Built {
        let mut built = Built {
            graph: ElkGraph::new(),
            nodes: vec![None; diagram.nodes.len()],
            groups: Vec::new(),
            edges: vec![None; diagram.edges.len()],
        };

        let root = built.graph.root;
        let options = &built.graph.node(root).properties;
        options.set(&ALGORITHM, "layered".to_string());
        options.set(&DIRECTION, Direction::DOWN);
        spaced(options, diagram, style);
        // a package holds what it contains, so it goes to ELK as a node
        // with children and the engine arranges each package's contents
        // inside it
        if !diagram.groups.is_empty() {
            options.set(&HIERARCHY_HANDLING, HierarchyHandling::INCLUDE_CHILDREN);
        }

        built.groups = vec![root; diagram.groups.len()];
        for at in 0..diagram.groups.len() {
            if diagram.groups[at].depth == 0 {
                built.package(diagram, sizes, style, at, root);
            }
        }
        for (at, &(width, height)) in sizes.iter().enumerate() {
            if diagram.groups.iter().any(|group| group.nodes.contains(&at)) {
                continue;
            }
            built.box_at(at, width, height, root);
        }

        let owners = edge_owners(diagram);
        built.edges_within(diagram, &owners, style, None);
        built
    }

    /// One package as a node holding its own boxes and the packages
    /// nested inside it. The padding leaves room at the top for the tab
    /// the standard draws the package's name in.
    fn package(
        &mut self,
        diagram: &Diagram,
        sizes: &[(f64, f64)],
        style: &Style,
        at: usize,
        parent: NodeId,
    ) {
        let id = self.graph.create_node(Some(parent));
        self.groups[at] = id;
        let pad = style.padding;
        // the tab and then the same clearance the other three sides get:
        // padding of exactly the tab would leave the first box's top
        // border drawn along the tab's bottom, which reads as one line
        let top = style.package_tab() + pad;
        // and the names a box at either end writes beside its border,
        // which would otherwise be written across the frame
        let side = pad + border_room(diagram, style);
        let options = &self.graph.node(id).properties;
        options.set(&ALGORITHM, "layered".to_string());
        options.set(&DIRECTION, Direction::DOWN);
        spaced(options, diagram, style);
        options.set(&PADDING, ElkPadding::new(top, side, pad, side));

        for &node in &diagram.groups[at].nodes {
            let (width, height) = sizes[node];
            self.box_at(node, width, height, id);
        }
        for below in enclosed(diagram, at) {
            self.package(diagram, sizes, style, below, id);
        }
    }

    /// One box, at the size this crate measured it.
    fn box_at(&mut self, at: usize, width: f64, height: f64, parent: NodeId) {
        let id = self.graph.create_node(Some(parent));
        self.graph.node_mut(id).shape.set_dimensions(width, height);
        self.nodes[at] = Some(id);
    }

    /// The edges one node owns, and then those its packages own. ELK
    /// resolves an edge's ends within the node it is written in, so each
    /// edge belongs to the innermost package holding both of them.
    fn edges_within(
        &mut self,
        diagram: &Diagram,
        owners: &[Option<usize>],
        style: &Style,
        within: Option<usize>,
    ) {
        let holder = within.map_or(self.graph.root, |at| self.groups[at]);
        for (at, edge) in diagram.edges.iter().enumerate() {
            if owners[at] != within || !engine_routes(diagram, edge) {
                continue;
            }
            let ((tail, tail_frame), (head, head_frame)) = if points_upward(edge.relation) {
                ((edge.to, edge.frames.1), (edge.from, edge.frames.0))
            } else {
                ((edge.from, edge.frames.0), (edge.to, edge.frames.1))
            };
            // an end that is a package is the node the package became
            let ends = (
                tail_frame.map(|frame| self.groups[frame]),
                head_frame.map(|frame| self.groups[frame]),
            );
            let (tail, head) = (
                ends.0.unwrap_or_else(|| self.at(tail)),
                ends.1.unwrap_or_else(|| self.at(head)),
            );
            let id = self.graph.create_edge(Some(holder));
            // Each end leaves by a port of its own, on the border the
            // layering points it out of: the bottom of the box above, the
            // top of the box below. Where on that border is left to the
            // engine, which orders a side's ports so that what leaves
            // them crosses as little as it can -- left to itself, it
            // shared one point of the border between every line and
            // spread them in no order, and a box's three diamonds went
            // to the three boxes below it criss-crossed. A line from a
            // box to itself is the engine's own to place.
            match tail == head || ends != (None, None) {
                // and so is a line to a package, which has no border of
                // this crate's measuring to keep a port on
                true => {
                    self.graph.add_edge_source(id, ShapeId::Node(tail));
                    self.graph.add_edge_target(id, ShapeId::Node(head));
                }
                false => {
                    let leaving = self.port_on(tail, PortSide::SOUTH);
                    // A line that runs on to a part drawn inside the box
                    // comes in from below, where the parts are: from
                    // above it would cross everything the box says.
                    let arrives = match points_upward(edge.relation) {
                        true => edge.inside.0.is_some(),
                        false => edge.inside.1.is_some(),
                    };
                    let arriving = self.port_on(
                        head,
                        match arrives {
                            true => PortSide::SOUTH,
                            false => PortSide::NORTH,
                        },
                    );
                    self.graph.add_edge_source(id, ShapeId::Port(leaving));
                    self.graph.add_edge_target(id, ShapeId::Port(arriving));
                }
            }
            self.edges[at] = Some(id);
            // What a line says is written across the middle of it, and a
            // transition's trigger and effect can be longer than
            // everything they run between. ELK is told the words so that
            // it leaves the room, as it does for a box.
            if let Some(said) = &edge.label {
                let label = self.graph.create_label(said, ElementId::Edge(id));
                self.graph
                    .label_mut(label)
                    .shape
                    .set_dimensions(style.text_width(said), style.line_height);
            }
        }
        for at in 0..diagram.groups.len() {
            if enclosing(diagram, at) == within {
                self.edges_within(diagram, owners, style, Some(at));
            }
        }
    }

    /// A port of `node`'s own on `side`, for one end of one line: the
    /// node keeps each to its side and orders them itself.
    fn port_on(&mut self, node: NodeId, side: PortSide) -> elkrs::graph::graph::PortId {
        self.graph
            .node(node)
            .properties
            .set(&PORT_CONSTRAINTS, PortConstraints::FIXED_SIDE);
        let port = self.graph.create_port(node);
        self.graph.port(port).properties.set(&PORT_SIDE, side);
        port
    }

    /// The ELK node a box became.
    fn at(&self, node: usize) -> NodeId {
        self.nodes[node].expect("every box is built exactly once")
    }

    /// The positions ELK chose, on this crate's canvas.
    fn read(&self, diagram: &Diagram, sizes: &[(f64, f64)], style: &Style) -> Layout {
        let placed = sizes
            .iter()
            .enumerate()
            .map(|(at, &(width, height))| {
                let (x, y) = self.corner(self.at(at), style);
                Placed {
                    node: at,
                    x,
                    y,
                    width,
                    height,
                }
            })
            .collect();
        let mut packages: Vec<Frame> = diagram
            .groups
            .iter()
            .zip(&self.groups)
            .map(|(group, &id)| {
                let (x, y) = self.corner(id, style);
                let shape = &self.graph.node(id).shape;
                Frame {
                    name: group.name.clone(),
                    x,
                    y,
                    width: shape.width,
                    height: shape.height,
                }
            })
            .collect();
        // The tab is drawn here and not by the engine, which sizes a
        // package by what it holds: one small box under a long name comes
        // back as a frame narrower than the name written across the top of
        // it. Asking the engine for a minimum size instead is worth less
        // than it looks: it applies one to a nested node along its own
        // axis, so a frame told to be wide comes back tall.
        //
        // So the room is made here, by opening a strip of it down the
        // whole canvas at the frame's right edge: what lies right of it
        // moves over, and what spans it -- the frame itself and every
        // package holding it -- grows. Widening the frame alone drew it
        // over the package beside it and out of the one around it.
        let mut placed: Vec<Placed> = placed;
        let mut routes = self.routes(diagram, style);
        let canvas = &self.graph.node(self.graph.root).shape;
        let mut width = canvas.width + 2.0 * style.margin;
        for at in 0..packages.len() {
            // room for the name and for the corner the tab is cut off
            // at, which the drawing would otherwise take out of it
            let wanted =
                style.name_width(&packages[at].name) + 2.0 * style.padding + style.package_slant();
            let short = wanted - packages[at].width;
            if short > 0.0 {
                let strip = packages[at].x + packages[at].width;
                widen(
                    &mut packages,
                    &mut placed,
                    &mut routes,
                    diagram,
                    strip,
                    short,
                );
                width += short;
            }
        }
        Layout {
            placed,
            width,
            height: canvas.height + 2.0 * style.margin,
            routes,
            // a laned view never reaches here; it is placed by this crate
            lanes: Vec::new(),
            packages,
        }
    }

    /// Where a node sits on the canvas. ELK places a child within its
    /// parent, so the corners of everything holding it add up.
    fn corner(&self, node: NodeId, style: &Style) -> (f64, f64) {
        let (mut x, mut y) = (style.margin, style.margin);
        let mut at = Some(node);
        while let Some(id) = at.filter(|&id| id != self.graph.root) {
            x += self.graph.node(id).shape.x;
            y += self.graph.node(id).shape.y;
            at = self.graph.node(id).parent;
        }
        (x, y)
    }

    /// The path ELK chose for each edge, in the diagram's own order and
    /// running from the edge's `from` to its `to`. An edge ELK said
    /// nothing about keeps an empty route, and the renderer routes it.
    ///
    /// A section is in the coordinates of the node the edge is written
    /// in, which is why that node's corner is added to every point.
    fn routes(&self, diagram: &Diagram, style: &Style) -> Vec<Vec<(f64, f64)>> {
        self.edges
            .iter()
            .enumerate()
            .map(|(at, id)| {
                // a line the engine was not told of has no route of its
                let Some(id) = id else {
                    return Vec::new();
                };
                let edge = self.graph.edge(*id);
                edge.sections.first().map_or_else(Vec::new, |&section| {
                    let (left, top) = edge
                        .containing_node
                        .map_or((style.margin, style.margin), |node| {
                            self.corner(node, style)
                        });
                    let section = self.graph.section(section);
                    let mut walked = vec![(left + section.start_x, top + section.start_y)];
                    for &(x, y) in &section.bend_points {
                        walked.push((left + x, top + y));
                    }
                    walked.push((left + section.end_x, top + section.end_y));
                    // the graph points a hierarchical edge the way it
                    // should be read, which is the opposite of the way it
                    // is drawn
                    if points_upward(diagram.edges[at].relation) {
                        walked.reverse();
                    }
                    walked
                })
            })
            .collect()
    }
}

/// How far apart the engine is to set what one node holds.
///
/// A port's name and a parameter's are written beside the border they sit
/// on, reading outwards, and the engine knows nothing of them: two boxes
/// set the usual gap apart had the names of one written over the other.
/// So the gap between two boxes side by side leaves room for a name from
/// each, and so does the gap between two boxes nothing joins, which the
/// engine sets apart as components rather than as nodes.
fn spaced(options: &elkrs::graph::properties::PropertyMap, diagram: &Diagram, style: &Style) {
    let apart = style.h_gap.max(2.0 * border_room(diagram, style));
    // The engine arranges each layer seven times over and keeps the one
    // with the fewest crossings. Past a thousand lines that is most of the
    // time it takes, over a drawing nobody follows line by line.
    if diagram.edges.len() > 1000 {
        options.set(&THOROUGHNESS, 1);
    }
    options.set(&SPACING_NODE_NODE, apart);
    options.set(&SPACING_COMPONENT_COMPONENT, apart);
    options.set(&SPACING_NODE_NODE_BETWEEN_LAYERS, style.v_gap);
    // What a line carries at its end -- a composition's diamond, a
    // specialization's triangle -- is drawn along the first stretch of
    // it, and a line run across that stretch reads as one ending in the
    // marker. So the first stretch is twice a marker long before any line
    // between the layers may cross it, the lines between two layers are
    // a marker's breadth and more apart, and so are the ports along a
    // border, so two markers side by side do not touch.
    options.set(&SPACING_EDGE_NODE_BETWEEN_LAYERS, 2.0 * MARKER_LENGTH);
    options.set(&SPACING_EDGE_EDGE_BETWEEN_LAYERS, MARKER_BREADTH + 4.0);
    options.set(&SPACING_PORT_PORT, 2.0 * MARKER_BREADTH);
}

/// How long the longest marker a line ends in is drawn: a composition's
/// diamond, along the line.
const MARKER_LENGTH: f64 = 16.0;

/// How broad the broadest marker is drawn, across the line.
const MARKER_BREADTH: f64 = 10.0;

/// The most room any box needs outside its border for the names on it.
fn border_room(diagram: &Diagram, style: &Style) -> f64 {
    (0..diagram.nodes.len())
        .map(|at| crate::svg::label_room(diagram, at, style))
        .fold(0.0, f64::max)
}

/// Open a strip `room` wide down the canvas at `x`.
///
/// What starts at or right of it moves right; a package that starts left
/// of it and reaches it holds it, and grows. A line keeps both its ends on
/// the boxes they were on, and its bends move with whatever side of the
/// strip they were on -- an upright stretch has both its ends on one side,
/// so it stays upright, and a level one crossing the strip grows longer.
fn widen(
    packages: &mut [Frame],
    placed: &mut [Placed],
    routes: &mut [Vec<(f64, f64)>],
    diagram: &Diagram,
    x: f64,
    room: f64,
) {
    let frames_moved: Vec<bool> = packages.iter().map(|frame| frame.x >= x).collect();
    for frame in packages.iter_mut() {
        if frame.x >= x {
            frame.x += room;
        } else if frame.x + frame.width >= x {
            frame.width += room;
        }
    }
    let moved: Vec<bool> = placed.iter().map(|placed| placed.x >= x).collect();
    // an end on a frame goes where the frame went
    let went = |node: usize, frame: Option<usize>| match frame {
        Some(frame) => frames_moved[frame],
        None => moved[node],
    };
    for (placed, &moved) in placed.iter_mut().zip(&moved) {
        if moved {
            placed.x += room;
        }
    }
    for (route, edge) in routes.iter_mut().zip(&diagram.edges) {
        let ends = (went(edge.from, edge.frames.0), went(edge.to, edge.frames.1));
        let shifts = shifted(route, ends, x);
        for (point, shifts) in route.iter_mut().zip(shifts) {
            if shifts {
                point.0 += room;
            }
        }
    }
}

/// Which points of one route move with a strip opened at `x`, given
/// whether the boxes at its two ends moved.
///
/// An end goes where the box it is on went, wherever on the box it is,
/// and so does every bend the end reaches by an upright stretch: the
/// stretch stays upright only if both of its points move together. A box
/// can straddle the strip -- one in a package beside the widened one,
/// reaching past the edge the strip opens at -- and then its end stays
/// put while the bend straight above it, right of the strip, would have
/// moved, turning the stretch into a diagonal drawn across the canvas.
/// An upright stretch touching neither end moves by which side of the
/// strip it is on.
fn shifted(route: &[(f64, f64)], ends: (bool, bool), x: f64) -> Vec<bool> {
    let last = route.len().saturating_sub(1);
    let mut shifts = vec![false; route.len()];
    let mut start = 0;
    while start < route.len() {
        // the upright stretch starting here: every point after it at the
        // same x
        let mut end = start;
        while end < last && (route[end + 1].0 - route[start].0).abs() < 0.01 {
            end += 1;
        }
        let decided = match (start == 0, end == last) {
            // one upright line from box to box: each end keeps to its
            // own box, there being no bend to make the step at
            (true, true) if ends.0 != ends.1 => None,
            (true, _) => Some(ends.0),
            (_, true) => Some(ends.1),
            _ => Some(route[start].0 >= x),
        };
        for (nth, shift) in shifts.iter_mut().enumerate().take(end + 1).skip(start) {
            *shift = decided.unwrap_or(if nth == 0 { ends.0 } else { ends.1 });
        }
        start = end + 1;
    }
    shifts
}

/// The packages each edge is written in: the innermost one holding both
/// of its ends, or the whole drawing where they are in different packages.
fn edge_owners(diagram: &Diagram) -> Vec<Option<usize>> {
    diagram
        .edges
        .iter()
        .map(|edge| {
            let (from, to) = end_holders(diagram, edge);
            from.iter()
                .zip(&to)
                .take_while(|(one, other)| one == other)
                .map(|(one, _)| *one)
                .last()
        })
        .collect()
}

/// The packages each end of an edge is inside, outermost first: those
/// round the box it ends on, or round the package where it ends on one.
fn end_holders(diagram: &Diagram, edge: &crate::Edge) -> (Vec<usize>, Vec<usize>) {
    let of = |node: usize, frame: Option<usize>| match frame {
        Some(frame) => {
            let mut chain: Vec<usize> =
                std::iter::successors(enclosing(diagram, frame), |&at| enclosing(diagram, at))
                    .collect();
            chain.reverse();
            chain
        }
        None => holding(diagram, node),
    };
    (of(edge.from, edge.frames.0), of(edge.to, edge.frames.1))
}

/// Whether the engine is told of an edge. One from a package to something
/// inside that package is not: the engine lays a node's contents out
/// within it, and a line from the node to its own inside is no edge of
/// either graph.
fn engine_routes(diagram: &Diagram, edge: &crate::Edge) -> bool {
    // a line from a part inside a box to the box itself never leaves it
    if edge.from == edge.to && edge.inside != (None, None) {
        return false;
    }
    let (from, to) = end_holders(diagram, edge);
    let inside = |frame: Option<usize>, holders: &[usize], other: Option<usize>| {
        frame.is_some_and(|frame| holders.contains(&frame) || other == Some(frame))
    };
    !inside(edge.frames.0, &to, edge.frames.1) && !inside(edge.frames.1, &from, edge.frames.0)
}

/// The packages a box is inside, outermost first.
fn holding(diagram: &Diagram, node: usize) -> Vec<usize> {
    let Some(innermost) = diagram
        .groups
        .iter()
        .position(|group| group.nodes.contains(&node))
    else {
        return Vec::new();
    };
    let mut chain = vec![innermost];
    let mut depth = diagram.groups[innermost].depth;
    for (at, group) in diagram.groups[..innermost].iter().enumerate().rev() {
        if depth > 0 && group.depth == depth - 1 {
            chain.push(at);
            depth -= 1;
        }
    }
    chain.reverse();
    chain
}

/// The package a package is nested in, if any.
fn enclosing(diagram: &Diagram, group: usize) -> Option<usize> {
    (0..group).find(|&at| enclosed(diagram, at).contains(&group))
}

/// Whether the box an edge is drawn towards is the one that should sit
/// higher -- the supertype, the requirement -- so that ELK is told the
/// edge the other way round from the way it is drawn.
fn points_upward(relation: Relation) -> bool {
    matches!(relation, Relation::Specialization | Relation::Satisfy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::resolved;
    use crate::{definition_diagram, render};

    /// A model with every relation kind the ELK emission distinguishes.
    const SOURCE: &str = "part def A;\n\
                          part def B :> A;\n\
                          requirement def R;\n\
                          satisfy R by B;\n";

    fn diagram() -> Diagram {
        let ws = resolved(SOURCE);
        definition_diagram(ws.model(), &[ws.root()])
    }

    /// Measure the boxes and lay them out, which is what `crate::layout`
    /// does around this module.
    fn laid_out(diagram: &Diagram, style: &Style) -> Layout {
        let sizes: Vec<(f64, f64)> = diagram
            .nodes
            .iter()
            .map(|node| crate::layout::box_size(node, style))
            .collect();
        elk_layout(diagram, &sizes, style)
    }

    #[test]
    fn a_strip_opened_down_the_canvas_moves_what_is_right_of_it() {
        let diagram = diagram();
        let mut frames = [];
        let box_at = |node, x| Placed {
            node,
            x,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        let mut placed: Vec<Placed> = (0..diagram.nodes.len())
            .map(|node| box_at(node, 100.0 * node as f64))
            .collect();
        let mut routes: Vec<Vec<(f64, f64)>> = diagram
            .edges
            .iter()
            .map(|edge| {
                let end = |node: usize| (100.0 * node as f64 + 5.0, 0.0);
                vec![end(edge.from), end(edge.to)]
            })
            .collect();
        widen(&mut frames, &mut placed, &mut routes, &diagram, 50.0, 30.0);
        for (route, edge) in routes.iter().zip(&diagram.edges) {
            assert_eq!(route[0].0, placed[edge.from].x + 5.0);
            assert_eq!(route[1].0, placed[edge.to].x + 5.0);
        }
        assert_eq!((placed[0].x, placed[1].x), (0.0, 130.0));
        // and an end on a frame goes where the frame does, whatever the
        // box it stands for
        let mut diagram = diagram;
        diagram.edges.truncate(1);
        diagram.edges[0].frames = (Some(0), Some(0));
        let mut frames = [Frame {
            name: String::new(),
            x: 60.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        }];
        let mut routes = [vec![(10.0, 0.0), (10.0, 9.0)]];
        widen(&mut frames, &mut placed, &mut routes, &diagram, 50.0, 30.0);
        assert_eq!(frames[0].x, 90.0);
        assert_eq!(routes[0], [(40.0, 0.0), (40.0, 9.0)]);
    }

    /// Where the box named `name` was placed.
    fn at<'a>(diagram: &Diagram, layout: &'a Layout, name: &str) -> &'a Placed {
        let node = diagram
            .nodes
            .iter()
            .position(|node| node.name == name)
            .unwrap_or_else(|| panic!("no box named {name}"));
        &layout.placed[node]
    }

    /// Past a thousand lines a layer is arranged the once.
    #[test]
    fn a_drawing_of_a_thousand_lines_is_arranged_with_less_care() {
        let mut diagram = diagram();
        let asked = |diagram: &Diagram| {
            let graph = ElkGraph::new();
            let options = &graph.node(graph.root).properties;
            spaced(options, diagram, &Style::default());
            options.get(&THOROUGHNESS)
        };
        assert_eq!(asked(&diagram), 7);
        let line = diagram.edges[0].clone();
        diagram.edges.resize(1001, line);
        assert_eq!(asked(&diagram), 1);
    }

    #[test]
    fn the_graph_points_the_way_it_reads() {
        let ws = resolved(
            "part def A;\npart def B :> A;\npart def W { part b : B; }\n\
             part def P { port p : A; }\npart def Q { port q : A; }\n\
             part def Pair { part l : P; part r : Q; connect l.p to r.q; }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let layout = laid_out(&diagram, &style);

        // the supertype lands above its subtype, and the whole above its
        // part, whichever way round the relation is drawn
        assert!(at(&diagram, &layout, "A").y < at(&diagram, &layout, "B").y);
        assert!(at(&diagram, &layout, "W").y < at(&diagram, &layout, "B").y);
        // every box is on the canvas the layout asks for
        for placed in &layout.placed {
            assert!(placed.x >= style.margin, "{placed:?}");
            assert!(placed.x + placed.width <= layout.width, "{placed:?}");
            assert!(placed.y + placed.height <= layout.height, "{placed:?}");
        }
        // the sizes stay this crate's own: ELK is told them and echoes them
        for (placed, node) in layout.placed.iter().zip(&diagram.nodes) {
            assert_eq!(
                (placed.width, placed.height),
                crate::layout::box_size(node, &style)
            );
        }

        // a connection -- drawn in the interconnection view -- is laid
        // out like any other edge: ELK arranges a graph, not a tree
        let model = ws.model();
        let pair = model
            .descendants(ws.root())
            .into_iter()
            .find(|&id| model.name(id) == Some("Pair"))
            .unwrap();
        let inside = crate::interconnection_diagram(model, pair);
        let wired = laid_out(&inside, &style);
        assert_eq!(wired.placed.len(), inside.nodes.len());
        assert_ne!(wired.placed[0].y, wired.placed[1].y);
    }

    /// A package holding a sub-package that holds the definitions.
    const NESTED: &str = "package Outer {\n\
                          package Parts { part def Engine; }\n\
                          package Wholes { part def Car { part e : Parts::Engine; } }\n\
                          }\n";

    #[test]
    fn a_package_frames_what_it_holds() {
        let style = Style::default();
        let ws = resolved(NESTED);
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let names: Vec<&str> = diagram.groups.iter().map(|g| g.name.as_str()).collect();
        // `Outer` owns no definition of its own and is a frame all the same
        assert_eq!(names, ["Outer", "Parts", "Wholes"]);
        assert_eq!(diagram.groups[0].nodes, Vec::<usize>::new());

        let layout = laid_out(&diagram, &style);
        let frame = |name: &str| {
            layout
                .packages
                .iter()
                .find(|frame| frame.name == name)
                .unwrap()
        };
        let holds = |outer: &Frame, x: f64, y: f64, width: f64, height: f64| {
            x >= outer.x
                && y >= outer.y
                && x + width <= outer.x + outer.width
                && y + height <= outer.y + outer.height
        };
        // each frame is inside the one that encloses it
        let outer = frame("Outer");
        for inner in ["Parts", "Wholes"] {
            let inner = frame(inner);
            let (x, y, width, height) = (inner.x, inner.y, inner.width, inner.height);
            assert!(
                holds(outer, x, y, width, height),
                "{inner:?} not in {outer:?}"
            );
        }
        // and every box is inside its own frame, below the tab its name
        // is drawn in
        for (name, holder) in [("Engine", "Parts"), ("Car", "Wholes")] {
            let placed = at(&diagram, &layout, name);
            let holder = frame(holder);
            assert!(
                holds(holder, placed.x, placed.y, placed.width, placed.height),
                "{placed:?} outside {holder:?}"
            );
            assert!(placed.y >= holder.y + style.package_tab(), "{placed:?}");
        }
    }

    #[test]
    fn a_frame_comes_back_no_narrower_than_the_name_in_its_tab() {
        let style = Style::default();
        let ws = resolved("package AVeryLongPackageNameIndeed { part def A; }\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let layout = laid_out(&diagram, &style);

        // the one box it holds is far narrower than the name across its
        // top, which is measured as the bold it is drawn in
        let frame = &layout.packages[0];
        assert!(
            frame.width
                >= style.name_width("AVeryLongPackageNameIndeed")
                    + 2.0 * style.padding
                    + style.package_slant(),
            "{frame:?}"
        );
        // and the canvas holds the frame it was widened to
        assert!(layout.width >= frame.x + frame.width + style.margin);
    }

    #[test]
    fn making_room_for_a_long_package_name_keeps_every_route_square() {
        // C sits in a package beside the one that is widened, and reaches
        // past the edge the room is opened at: its end stayed put while
        // the bend straight above it moved over, and the line ran
        // diagonally across the canvas from one to the other.
        let style = Style::default();
        let ws = resolved(
            "package Outer {\n\
             \tpackage First {\n\
             \t\tpart def A;\n\
             \t\tpackage InnerWithAnotherQuiteLongPackageNameHere_abcdefghijklmnop \
             { part def B :> A; }\n\
             \t}\n\
             \tpackage Sibling { part def C :> First::A; }\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let layout = laid_out(&diagram, &style);
        assert_eq!(layout.routes.len(), 2);
        for route in &layout.routes {
            for leg in route.windows(2) {
                let ((x1, y1), (x2, y2)) = (leg[0], leg[1]);
                assert!(
                    (x1 - x2).abs() < 0.01 || (y1 - y2).abs() < 0.01,
                    "a slanted leg in {route:?}"
                );
            }
        }
    }

    #[test]
    fn a_box_outside_every_package_is_placed_too() {
        let style = Style::default();
        let ws = resolved("package P { part def A; }\npart def Loose;\n");
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let layout = laid_out(&diagram, &style);

        let loose = at(&diagram, &layout, "Loose");
        let frame = &layout.packages[0];
        assert!(loose.x >= style.margin && loose.y >= style.margin);
        // it is drawn beside the package, not inside it
        assert!(
            loose.x >= frame.x + frame.width || loose.y >= frame.y + frame.height,
            "{loose:?} within {frame:?}"
        );
    }

    #[test]
    fn a_route_a_package_holds_is_read_in_the_canvas_it_is_drawn_on() {
        let style = Style::default();
        let ws = resolved(NESTED);
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let layout = laid_out(&diagram, &style);

        // the composition crosses between the two sub-packages, so `Outer`
        // is the node that holds it -- and its bends are `Outer`'s own,
        // which have to be read back onto the whole canvas
        // (the line from the part to what defines it; the diamond to the
        // part is `Wholes`' own)
        assert_eq!(diagram.edges.len(), 2);
        let outer = &layout.packages[0];
        for route in &layout.routes {
            assert!(route.len() >= 2, "{route:?}");
            for &(x, y) in route {
                assert!(x >= outer.x && x <= outer.x + outer.width, "{route:?}");
                assert!(y >= outer.y && y <= outer.y + outer.height, "{route:?}");
            }
        }
    }

    #[test]
    fn the_bends_elk_routes_are_the_ones_drawn() {
        let style = Style::default();
        let diagram = diagram();
        let layout = laid_out(&diagram, &style);

        // the specialization is told to ELK the other way round from the
        // way it is drawn, so its route is read back from `from` to `to`:
        // it starts at the subtype and ends at the supertype
        let specialization = diagram
            .edges
            .iter()
            .position(|edge| edge.relation == Relation::Specialization)
            .unwrap();
        let route = &layout.routes[specialization];
        assert!(route.len() >= 2, "{route:?}");
        let edge = &diagram.edges[specialization];
        let (from, to) = (&layout.placed[edge.from], &layout.placed[edge.to]);
        let (start, finish) = (route[0], route[route.len() - 1]);
        assert!(start.1 >= from.y, "{route:?}");
        assert!(finish.1 <= to.y + to.height, "{route:?}");
        assert_eq!(layout.routes.len(), diagram.edges.len());
    }

    /// Wholes over the parts they share, each part named by all of them:
    /// the lines of one whole cross the lines of another in the gap
    /// between the rows.
    const SHARED: &str = "part def Engine;\npart def Wheel;\npart def Gearbox;\n\
                          part def Car { part e : Engine; part w : Wheel; part g : Gearbox; }\n\
                          part def Van { part e : Engine; part w : Wheel; part g : Gearbox; }\n\
                          part def Bus { part e : Engine; part w : Wheel; part g : Gearbox; }\n";

    /// A line's first stretch is twice a diamond long before it turns,
    /// and nothing between the rows crosses it: a line run across the
    /// diamond read as the one it belonged to.
    #[test]
    fn a_line_leaves_its_box_for_twice_a_marker_before_it_turns() {
        let ws = resolved(SHARED);
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let layout = laid_out(&diagram, &style);
        let mut stubs = Vec::new();
        for (edge, route) in diagram.edges.iter().zip(&layout.routes) {
            let whole = &layout.placed[edge.from];
            let bottom = whole.y + whole.height;
            // it leaves the bottom border straight down
            assert!((route[0].1 - bottom).abs() < 0.5, "{route:?}");
            assert!((route[1].0 - route[0].0).abs() < 0.5, "{route:?}");
            assert!(
                route[1].1 - bottom >= 2.0 * MARKER_LENGTH - 0.5,
                "{route:?}"
            );
            stubs.push((route[0].0, bottom, bottom + 2.0 * MARKER_LENGTH));
        }
        // and no level stretch of any line runs across another's stub
        for route in &layout.routes {
            for leg in route.windows(2) {
                let ((x1, y1), (x2, y2)) = (leg[0], leg[1]);
                if (y1 - y2).abs() > 0.5 {
                    continue;
                }
                let (low, high) = (x1.min(x2), x1.max(x2));
                for &(x, top, foot) in &stubs {
                    let across = low < x - 0.5 && x + 0.5 < high;
                    assert!(!(across && top < y1 && y1 < foot), "{route:?} crosses {x}");
                }
            }
        }
    }

    /// The lines leaving one box leave it in the order of where they are
    /// going, so that two of them never cross just under it; and the
    /// level stretches between two rows are each at a height of their own.
    #[test]
    fn a_box_lets_its_lines_out_in_the_order_they_go() {
        let ws = resolved(SHARED);
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let layout = laid_out(&diagram, &style);
        for whole in 0..diagram.nodes.len() {
            let mut leaving: Vec<(f64, f64)> = diagram
                .edges
                .iter()
                .zip(&layout.routes)
                .filter(|(edge, _)| edge.from == whole)
                .map(|(_, route)| (route[0].0, route[route.len() - 1].0))
                .collect();
            leaving.sort_by(|one, other| one.0.total_cmp(&other.0));
            for pair in leaving.windows(2) {
                assert!(pair[0].1 <= pair[1].1 + 0.5, "{leaving:?}");
            }
        }
        let mut heights: Vec<(f64, (f64, f64))> = Vec::new();
        for route in &layout.routes {
            for leg in route.windows(2) {
                if (leg[0].1 - leg[1].1).abs() < 0.5 && (leg[0].0 - leg[1].0).abs() > 0.5 {
                    let span = (leg[0].0.min(leg[1].0), leg[0].0.max(leg[1].0));
                    for &(y, (low, high)) in &heights {
                        let overlap = span.0 < high && low < span.1;
                        assert!(
                            !(overlap && (y - leg[0].1).abs() < MARKER_BREADTH),
                            "two level stretches share a height near {y}"
                        );
                    }
                    heights.push((leg[0].1, span));
                }
            }
        }
    }

    #[test]
    fn a_port_elk_routed_twice_keeps_one_square() {
        use crate::svg::anchor_tests::{diagram_of, edge_ends, leaves, squares, TWICE};

        // ELK routes each line to a border point of its own, so without
        // an anchor the second of them would set out beside the square
        // rather than from it
        let style = Style::default();
        let diagram = diagram_of(TWICE, "Sys");
        assert_eq!((diagram.nodes.len(), diagram.edges.len()), (3, 2));
        let laid_out = laid_out(&diagram, &style);
        let svg = crate::svg::to_svg(&diagram, &laid_out, &style);

        let squares = squares(&svg);
        assert_eq!(squares.len(), 3, "{svg}");
        let drawn = edge_ends(&svg);
        assert_eq!(drawn.len(), 2, "{svg}");
        for (start, finish) in drawn {
            assert_eq!(leaves(&squares, start, &style), 1, "{start:?} in {svg}");
            assert_eq!(leaves(&squares, finish, &style), 1, "{finish:?} in {svg}");
        }
    }

    #[test]
    fn the_same_model_lays_out_the_same_way_twice() {
        // the engine is a port of ELK's own algorithms and decides
        // nothing at random, so a drawing is reproducible byte for byte
        let diagram = diagram();
        let style = Style::default();
        assert_eq!(render(&diagram, &style), render(&diagram, &style));
        assert_eq!(laid_out(&diagram, &style), laid_out(&diagram, &style));
    }
}
