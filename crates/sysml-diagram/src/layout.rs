//! What a drawing is made of: the size of every box, the shapes a
//! finished layout has, and the columns of a swimlane view.
//!
//! Where the boxes go is ELK's answer (`crate::elk`). A view partitioned
//! by performer is the exception: the layered algorithm's partitions run
//! along the flow and a swimlane runs across it, so those columns are
//! placed here.

use std::collections::HashSet;

use crate::graph::{Compartment, Node, Relation, Shape};
use crate::{Diagram, Style};
/// A box placed on the canvas, with its top-left corner at (`x`, `y`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Index into [`Diagram::nodes`].
    pub node: usize,
    /// Left edge, in the canvas's coordinates.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// How wide the box came out.
    pub width: f64,
    /// How tall.
    pub height: f64,
}

/// One box per size, each still at the origin.
///
/// Every arrangement starts from the sizes the boxes were measured at and
/// moves them; the entries are indexed by node, so they are made in the
/// order the sizes come in and never sorted.
fn unplaced(sizes: &[(f64, f64)]) -> Vec<Placed> {
    sizes
        .iter()
        .enumerate()
        .map(|(node, &(width, height))| Placed {
            node,
            x: 0.0,
            y: 0.0,
            width,
            height,
        })
        .collect()
}

/// Placed boxes and the canvas they need.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// One entry per diagram node, indexed by node.
    pub placed: Vec<Placed>,
    /// How wide the whole drawing came out.
    pub width: f64,
    /// How tall.
    pub height: f64,
    /// The path an engine chose for each edge, indexed by edge and
    /// running from the edge's `from` to its `to`. Empty where the
    /// engine chose none and the renderer is to route for itself: a
    /// layout engine picks positions and routes together, and drawing
    /// straight through a layout that expected bends puts lines where
    /// the engine left no room for them.
    pub routes: Vec<Vec<(f64, f64)>>,
    /// Where each swimlane's column sits, in the diagram's lane order.
    /// Empty where the view is not partitioned by performer.
    pub lanes: Vec<Column>,
    /// Where each package's frame sits, in the diagram's group order.
    /// Empty where nothing drawn is packaged.
    pub packages: Vec<Frame>,
}

/// One package's frame: the folder the standard draws round what it
/// holds, with its name in the tab.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// One swimlane's column: what it is headed by and the band it occupies.
/// The lanes are attached to each other on their vertical edges and
/// aligned along the top and bottom, the way the standard's note has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub name: String,
    pub x: f64,
    pub width: f64,
    pub top: f64,
    pub height: f64,
}

/// Assign every node of `diagram` a position.
///
/// The canvas made here holds the names drawn outside the boxes as well
/// as the boxes themselves: a port's name reads outwards from the border
/// it sits on, and on an outermost box that is off the canvas unless the
/// room is left for it.
pub fn layout(diagram: &Diagram, style: &Style) -> Layout {
    let sizes: Vec<(f64, f64)> = diagram
        .nodes
        .iter()
        .map(|node| box_size(node, style))
        .collect();
    let laid_out = if diagram.lanes.is_empty() {
        crate::elk::elk_layout(diagram, &sizes, style)
    } else {
        swimlanes(diagram, &sizes, style)
    };
    crate::svg::with_room_for_labels(diagram, &laid_out, style).unwrap_or(laid_out)
}

/// The packages one package encloses, in document order.
pub(crate) fn enclosed(diagram: &Diagram, at: usize) -> Vec<usize> {
    let depth = diagram.groups[at].depth;
    diagram
        .groups
        .iter()
        .enumerate()
        .skip(at + 1)
        .take_while(|(_, group)| group.depth > depth)
        .filter(|(_, group)| group.depth == depth + 1)
        .map(|(below, _)| below)
        .collect()
}

/// Lay a view out by who carries each node out.
///
/// `swimlane = usage-name-compartment &action-flow-node*`: each performer
/// gets a column headed by its name, and the flow runs down the page
/// through all of them, a node being a row below whatever leads to it.
/// What nothing says a performer for -- the bar a flow splits on, where
/// it starts -- stands in a column to the left of theirs with no heading
/// and no border, in the row the flow reaches it in.
fn swimlanes(diagram: &Diagram, sizes: &[(f64, f64)], style: &Style) -> Layout {
    let mut placed = unplaced(sizes);
    let rows = rows_of_the_flow(diagram);
    let count = rows.iter().map(|row| row + 1).max().unwrap_or(0);

    let laned: HashSet<usize> = diagram
        .lanes
        .iter()
        .flat_map(|lane| lane.nodes.iter().copied())
        .collect();
    let loose: Vec<usize> = (0..sizes.len()).filter(|at| !laned.contains(at)).collect();

    // a row is as deep as the most that stands in one column of it
    let mut depths = vec![0.0f64; count];
    for nodes in diagram.lanes.iter().map(|lane| &lane.nodes).chain([&loose]) {
        let mut here = vec![0.0f64; count];
        for &at in nodes {
            here[rows[at]] += sizes[at].1 + style.v_gap;
        }
        for (depth, here) in depths.iter_mut().zip(here) {
            *depth = depth.max(here);
        }
    }
    let top = style.margin;
    let heading = lane_head(style) + style.line_height;
    let mut starts = Vec::with_capacity(count);
    let mut down = top + heading + style.padding;
    for depth in &depths {
        starts.push(down);
        down += depth;
    }

    let mut stand = |nodes: &[usize], left: f64, width: f64| {
        let mut used = vec![0.0f64; count];
        for &at in nodes {
            placed[at].x = left + (width - sizes[at].0) / 2.0;
            placed[at].y = starts[rows[at]] + used[rows[at]];
            used[rows[at]] += sizes[at].1 + style.v_gap;
        }
    };
    let widest = |nodes: &[usize]| nodes.iter().map(|&at| sizes[at].0).fold(0.0, f64::max);

    let mut left = style.margin;
    if !loose.is_empty() {
        // what a marker is called is written to the right of it
        let named = loose
            .iter()
            .map(|&at| crate::svg::label_room(diagram, at, style))
            .fold(0.0, f64::max);
        let width = widest(&loose);
        stand(&loose, left, width);
        left += width + named + style.h_gap;
    }
    // then the lanes, attached to each other and aligned top and bottom
    let mut columns = Vec::new();
    for lane in &diagram.lanes {
        let width =
            widest(&lane.nodes).max(lane_heading_width(&lane.name, style)) + 2.0 * style.padding;
        stand(&lane.nodes, left, width);
        columns.push(Column {
            name: lane.name.clone(),
            x: left,
            width,
            top,
            height: down - top,
        });
        left += width;
    }

    Layout {
        placed,
        width: left + style.margin,
        height: down + style.margin,
        routes: Vec::new(),
        lanes: columns,
        packages: Vec::new(),
    }
}

/// The row each node of a flow stands in: one below the lowest of what
/// leads to it, what goes back to a step already taken aside.
fn rows_of_the_flow(diagram: &Diagram) -> Vec<usize> {
    let count = diagram.nodes.len();
    let mut onward = vec![Vec::new(); count];
    let mut led_to = vec![false; count];
    for edge in diagram.edges.iter().filter(|it| it.from != it.to) {
        if matches!(
            edge.relation,
            Relation::Transition
                | Relation::Succession
                | Relation::StateSuccession
                | Relation::SuccessionFlow
                | Relation::Flow
        ) {
            onward[edge.from].push(edge.to);
            led_to[edge.to] = true;
        }
    }
    // Depth first from where the flow starts, and then from whatever of
    // it nothing starts: a line to a node still being walked goes back.
    let mut began = vec![false; count];
    let mut open = vec![false; count];
    let mut finished = Vec::with_capacity(count);
    let mut forward = vec![Vec::new(); count];
    let mut first: Vec<usize> = (0..count).collect();
    first.sort_by_key(|&at| led_to[at]);
    for start in first {
        if std::mem::replace(&mut began[start], true) {
            continue;
        }
        open[start] = true;
        let mut walk = vec![(start, 0)];
        while let Some((at, next)) = walk.last_mut() {
            let at = *at;
            let Some(&to) = onward[at].get(*next) else {
                open[at] = false;
                finished.push(at);
                walk.pop();
                continue;
            };
            *next += 1;
            if !open[to] {
                forward[at].push(to);
            }
            if !std::mem::replace(&mut began[to], true) {
                open[to] = true;
                walk.push((to, 0));
            }
        }
    }
    let mut rows = vec![0; count];
    for &at in finished.iter().rev() {
        for &to in &forward[at] {
            rows[to] = rows[to].max(rows[at] + 1);
        }
    }
    rows
}

/// The keyword a swimlane is headed with, over the performer: the
/// standard's own swimlanes (Table 16, perform actions swimlanes) set
/// `«performer»` on one line and `part0.part1` on the next, as a name
/// compartment does, and `perform actions` under the rule.
pub(crate) const LANE_KEYWORD: &str = "\u{ab}performer\u{bb}";

/// The compartment a swimlane holds its nodes in.
pub(crate) const LANE_COMPARTMENT: &str = "perform actions";

/// How far below the top of a swimlane the rule under its heading is
/// drawn: the keyword and the name, padded as a name compartment is.
pub(crate) fn lane_head(style: &Style) -> f64 {
    2.0 * style.padding + 2.0 * style.line_height
}

/// The widest of the three lines a swimlane is headed with.
fn lane_heading_width(performer: &str, style: &Style) -> f64 {
    style
        .name_width(performer)
        .max(style.text_width(LANE_KEYWORD))
        .max(style.text_width(LANE_COMPARTMENT))
}

/// Width and height of one box: wide enough for its longest line, tall
/// enough for the keyword, the name, and every compartment with its
/// label and its lines.
pub(crate) fn box_size(node: &Node, style: &Style) -> (f64, f64) {
    match node.shape {
        // a filled circle, sized to read at the same weight as a box border
        Shape::Initial | Shape::Final | Shape::ConnectionDot => {
            let diameter = style.line_height;
            return (diameter, diameter);
        }
        // long enough that several successions can meet along it
        Shape::Bar => return (3.0 * style.line_height, 0.3 * style.line_height),
        Shape::Diamond => return (1.6 * style.line_height, 1.6 * style.line_height),
        Shape::Cross => return (style.line_height, style.line_height),
        Shape::Package => {
            return (
                style.name_width(&node.name) + 3.0 * style.padding + style.package_slant(),
                style.package_tab() + 2.0 * style.line_height,
            )
        }
        // a note is sized by the text it holds, like a box with one line
        Shape::Note | Shape::Box => {}
    }
    let mut width = style
        .name_width(&node.name)
        .max(style.text_width(&format!("\u{ab}{}\u{bb}", node.keyword)));
    // a note draws its prose flush with its first line; a box indents a
    // line one step in from the label of the compartment holding it
    let indent = if node.shape == Shape::Note {
        0.0
    } else {
        style.padding
    };
    for compartment in &node.compartments {
        width = width.max(style.text_width(compartment.label));
        // (and one with no label has its lines set in the middle)
        let indent = if compartment.label.is_empty() {
            0.0
        } else {
            indent
        };
        for line in &compartment.lines {
            width = width.max(indent + style.text_width(&line.label()));
        }
    }
    if node.shape == Shape::Note {
        // and it is prose and nothing else: no name set off from a
        // keyword above it, no compartment labels, no rules between them
        let said = usize::from(!node.keyword.is_empty())
            + 1
            + node
                .compartments
                .iter()
                .map(|held| held.lines.len())
                .sum::<usize>();
        return (
            width + 2.0 * style.padding,
            2.0 * style.padding + said as f64 * style.line_height,
        );
    }
    let mut height = 2.0 * style.padding + 2.0 * style.line_height;
    for compartment in &node.compartments {
        // the label, then a line each, and a gap before the next rule
        height += compartment_height(compartment, style);
    }
    if !node.children.is_empty() {
        let (nested_width, nested_height) = children_block(node, style);
        width = width.max(nested_width);
        height += style.padding + nested_height;
    }
    (width + 2.0 * style.padding, height)
}

/// How tall one compartment is, with the gap over it: its label, where it
/// has one, and a line for each thing it lists.
pub(crate) fn compartment_height(compartment: &Compartment, style: &Style) -> f64 {
    let label = usize::from(!compartment.label.is_empty());
    style.padding + (label + compartment.lines.len()) as f64 * style.line_height
}

/// The block the nested parts occupy inside their parent: one row of boxes,
/// held together by the padding rather than the gap that separates the
/// top-level ones -- where nothing runs between two of them -- and under
/// the row a band for each line joining two that are not side by side.
pub(crate) fn children_block(node: &Node, style: &Style) -> (f64, f64) {
    let sizes = child_sizes(node, style);
    let width =
        slots(node, &sizes, style).iter().sum::<f64>() + gaps(node, style).iter().sum::<f64>();
    let height = sizes.iter().map(|size| size.1).fold(0.0f64, f64::max);
    let detours = node.links.iter().filter(|link| skips(link)).count();
    // and a band each for the lines that come in from outside, under those
    let bands = detours + node.doors;
    (
        width,
        heading(node, style) + height + bands as f64 * band(style),
    )
}

/// The line over the row of nested parts that says which body of an `if`
/// or a loop they are in, where they are in one.
fn heading(node: &Node, style: &Style) -> f64 {
    match node.children.iter().any(|child| child.heading.is_some()) {
        true => style.line_height,
        false => 0.0,
    }
}

/// How wide the room each nested part is centred in is: its own width, or
/// what is written of it alone where that is wider -- the title of the body
/// it is in, or the label of a line from it to itself, which is set beside
/// the loop.
fn slots(node: &Node, sizes: &[(f64, f64)], style: &Style) -> Vec<f64> {
    let mut wide: Vec<f64> = sizes
        .iter()
        .zip(&node.children)
        .map(|(&(width, _), child)| {
            let title = child.heading.map_or(0.0, |title| style.text_width(title));
            width.max(title)
        })
        .collect();
    // (the lines once over, and not once over for every part)
    for link in node.links.iter().filter(|link| link.from == link.to) {
        if let (Some(label), Some(wide)) = (&link.label, wide.get_mut(link.from)) {
            let beside = 2.0 * (SELF_REACH + 2.0 * style.padding + style.text_width(label));
            *wide = wide.max(beside);
        }
    }
    wide
}

/// How far either side of the middle of a part a line from it to itself
/// leaves and comes back.
pub(crate) const SELF_REACH: f64 = 10.0;

/// Whether a line between two nested parts has parts between them, and
/// so cannot run straight: drawn straight it ran behind them, and `a ->
/// c` read as `a -> b -> c`.
pub(crate) fn skips(link: &crate::Edge) -> bool {
    // and one that comes back to the part it leaves has nowhere to run
    link.from.abs_diff(link.to) != 1
}

/// How far below the row of nested parts each band a skipping line runs
/// along is set from the last.
pub(crate) fn band(style: &Style) -> f64 {
    1.5 * style.line_height
}

/// The gap after each nested part but the last.
///
/// Where a line runs between two side by side, its port names and what
/// it says are written in the gap: at the padding they were written over
/// one another and over both borders. So the gap holds them, the widest
/// line's worth -- lines between one pair are drawn one above another.
fn gaps(node: &Node, style: &Style) -> Vec<f64> {
    let mut gaps: Vec<f64> = node
        .children
        .windows(2)
        // two bodies of an `if` have a rule between them
        .map(|pair| match pair[0].heading == pair[1].heading {
            true => style.padding,
            false => 2.0 * style.padding,
        })
        .collect();
    for link in node.links.iter().filter(|link| !skips(link)) {
        let words: Vec<&String> = [&link.ends.0, &link.ends.1, &link.label]
            .into_iter()
            .flatten()
            .collect();
        let said: f64 = words.iter().map(|word| style.text_width(word)).sum();
        let room = (said + (words.len() + 1) as f64 * style.padding).max(style.h_gap);
        if let Some(gap) = gaps.get_mut(link.from.min(link.to)) {
            *gap = gap.max(room);
        }
    }
    gaps
}

fn child_sizes(node: &Node, style: &Style) -> Vec<(f64, f64)> {
    node.children
        .iter()
        .map(|child| box_size(child, style))
        .collect()
}

/// Where each nested part sits inside the box at `parent`, centred along
/// the bottom of it.
pub(crate) fn child_boxes(
    node: &Node,
    parent: (f64, f64, f64, f64),
    style: &Style,
) -> Vec<(f64, f64, f64, f64)> {
    let (x, y, width, height) = parent;
    let (block_width, block_height) = children_block(node, style);
    let mut next = x + (width - block_width) / 2.0;
    let top = y + height - style.padding - block_height + heading(node, style);
    let sizes = child_sizes(node, style);
    let row = sizes.iter().map(|size| size.1).fold(0.0f64, f64::max);
    let gaps = gaps(node, style);
    let slots = slots(node, &sizes, style);
    sizes
        .into_iter()
        .enumerate()
        .map(|(at, (child_width, child_height))| {
            let placed = (
                next + (slots[at] - child_width) / 2.0,
                top + (row - child_height) / 2.0,
                child_width,
                child_height,
            );
            next += slots[at] + gaps.get(at).copied().unwrap_or_default();
            placed
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::definition_diagram;
    use crate::tests::resolved;

    fn laid_out(source: &str) -> (Diagram, Layout) {
        let ws = resolved(source);
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let layout = layout(&diagram, &Style::default());
        (diagram, layout)
    }

    fn placed_by_name<'a>(diagram: &Diagram, layout: &'a Layout, name: &str) -> &'a Placed {
        let node = diagram.nodes.iter().position(|n| n.name == name).unwrap();
        &layout.placed[node]
    }

    #[test]
    fn the_canvas_encloses_every_box() {
        let (_, layout) = laid_out("part def A;\npart def B :> A;\n");
        let style = Style::default();
        for placed in &layout.placed {
            assert!(placed.x >= style.margin);
            assert!(placed.y >= style.margin);
            assert!(placed.x + placed.width + style.margin <= layout.width + f64::EPSILON);
            assert!(placed.y + placed.height + style.margin <= layout.height + f64::EPSILON);
        }
    }

    #[test]
    fn boxes_grow_with_their_content() {
        let (diagram, layout) = laid_out(
            "part def Bare;\n\
             part def Full {\n\
             \tattribute someRatherLongAttributeName;\n\
             \tattribute another;\n\
             }\n",
        );
        let bare = placed_by_name(&diagram, &layout, "Bare");
        let full = placed_by_name(&diagram, &layout, "Full");
        assert!(full.width > bare.width);
        assert!(full.height > bare.height);
    }

    #[test]
    fn nested_parts_fit_inside_the_box_that_holds_them() {
        let ws = resolved(
            "part def Bolt;\n\
             part def Rim;\n\
             part def Wheel { part bolt : Bolt; part rim : Rim; }\n\
             part def Car {\n\
             \tpart w : Wheel;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let car = diagram.nodes.iter().find(|n| n.name == "Car").unwrap().id;
        let inner = crate::interconnection_diagram(ws.model(), car);
        let style = Style::default();
        let placed = layout(&inner, &style);

        let wheel = placed.placed[0];
        let parent = (wheel.x, wheel.y, wheel.width, wheel.height);
        let boxes = child_boxes(&inner.nodes[0], parent, &style);
        assert_eq!(boxes.len(), 2);
        for (x, y, width, height) in boxes {
            assert!(x >= wheel.x && x + width <= wheel.x + wheel.width);
            assert!(y >= wheel.y && y + height <= wheel.y + wheel.height);
        }
    }

    #[test]
    fn an_empty_diagram_still_yields_a_canvas() {
        let layout = layout(&Diagram::default(), &Style::default());
        assert!(layout.placed.is_empty());
        assert!(layout.width > 0.0 && layout.height > 0.0);
    }

    /// Each performer gets a column, and what nothing says a performer
    /// for is drawn in one beside them.
    #[test]
    fn a_swimlane_view_puts_each_performer_in_a_column() {
        let ws = resolved(
            "action providePower {\n\
             \taction generate;\n\
             \taction convert;\n\
             \taction unassigned;\n\
             }\n\
             part def Engine { perform providePower.generate; }\n\
             part def Gearbox { perform providePower.convert; }\n",
        );
        let providing = ws
            .named_elements()
            .find(|(_, declared)| *declared == "providePower")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = crate::interconnection_diagram(ws.model(), providing);
        let style = Style::default();
        let layout = layout(&diagram, &style);

        assert_eq!(layout.lanes.len(), diagram.lanes.len());
        // the columns are attached to each other and aligned top and bottom
        for pair in layout.lanes.windows(2) {
            assert_eq!(pair[0].x + pair[0].width, pair[1].x);
            assert_eq!(pair[0].top, pair[1].top);
            assert_eq!(pair[0].height, pair[1].height);
        }
        // each performer's node sits inside its own column, under the heading
        for (lane, column) in diagram.lanes.iter().zip(&layout.lanes) {
            for &node in &lane.nodes {
                let placed = &layout.placed[node];
                assert!(placed.x >= column.x, "{placed:?} left of {column:?}");
                assert!(
                    placed.x + placed.width <= column.x + column.width,
                    "{placed:?} right of {column:?}"
                );
                assert!(placed.y > column.top, "{placed:?} above {column:?}");
            }
        }
        // and what no lane claims is to the left of them
        let laned: HashSet<usize> = diagram
            .lanes
            .iter()
            .flat_map(|lane| lane.nodes.iter().copied())
            .collect();
        let loose: Vec<&Placed> = layout
            .placed
            .iter()
            .filter(|placed| !laned.contains(&placed.node))
            .collect();
        assert!(!loose.is_empty());
        for placed in loose {
            assert!(placed.x + placed.width <= layout.lanes[0].x, "{placed:?}");
        }
    }
}

#[cfg(test)]
mod lane_tests {
    use super::*;
    use crate::tests::resolved;

    /// The flow runs down the page through the lanes, with where it
    /// splits and joins between what comes before and after, and a line
    /// back to an earlier step lifts nothing.
    #[test]
    fn a_flow_runs_down_through_its_swimlanes() {
        let ws = resolved(
            "action def Go {\n\
             \taction prep; action one; action two; action pack;\n\
             \tfirst prep then f; fork f; first f then one; first f then two;\n\
             \tfirst one then j; first two then j; join j; first j then pack;\n\
             \tfirst pack then prep;\n\
             }\n\
             action run : Go;\n\
             part eng { perform run.pack; perform run.prep; perform run.one; }\n\
             part gear { perform run.two; }\n",
        );
        let going = ws
            .named_elements()
            .find(|(_, declared)| *declared == "Go")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = crate::interconnection_diagram(ws.model(), going);
        let laid_out = layout(&diagram, &Style::default());
        assert_eq!(laid_out.lanes.len(), 2);
        let at = |name: &str| {
            let node = diagram.nodes.iter().position(|it| it.name == name).unwrap();
            let placed = &laid_out.placed[node];
            (placed.y, placed.y + placed.height)
        };
        let below = |one: &str, other: &str| {
            assert!(at(one).1 < at(other).0, "{one} {other}: {laid_out:?}");
        };
        for (one, other) in [
            ("prep", "f"),
            ("f", "one"),
            ("f", "two"),
            ("one", "j"),
            ("two", "j"),
            ("j", "pack"),
        ] {
            below(one, other);
        }
        assert_eq!(at("one").0, at("two").0);
    }
}

#[cfg(test)]
mod room_tests {
    use super::*;
    use crate::tests::resolved;
    use crate::{definition_diagram, interconnection_diagram, render};

    fn apart(one: &Frame, other: &Frame) -> bool {
        one.x + one.width <= other.x || other.x + other.width <= one.x
    }

    #[test]
    fn a_package_widened_for_its_name_moves_its_neighbours_over() {
        let ws = resolved(
            "package G1 {\n\
             \tpackage AVeryLongPackageNameThatIsMuchWiderThanItsOnlyBox { part def A; }\n\
             \tpackage AnotherVeryLongPackageNameAlsoWiderThanItsBox { part def B; }\n\
             \tpackage C { part def C1; }\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let laid_out = layout(&diagram, &style);
        let frames = &laid_out.packages;
        assert_eq!(frames.len(), 4);
        // the three side by side, none over another, all inside G1
        for one in 1..4 {
            for other in one + 1..4 {
                assert!(apart(&frames[one], &frames[other]), "{frames:?}");
            }
            assert!(frames[one].x >= frames[0].x, "{frames:?}");
            assert!(
                frames[one].x + frames[one].width <= frames[0].x + frames[0].width,
                "{frames:?}"
            );
            // and each holds its own box
            let held = &laid_out.placed[diagram.groups[one].nodes[0]];
            assert!(held.x >= frames[one].x, "{held:?} {frames:?}");
            assert!(held.x + held.width <= frames[one].x + frames[one].width);
        }
        assert!(frames[0].x + frames[0].width + style.margin <= laid_out.width + 0.5);
    }

    #[test]
    fn a_frame_widened_moves_the_lines_right_of_it_with_their_boxes() {
        let ws = resolved(
            "package G2 {\n\
             \tpackage AVeryLongPackageNameThatIsMuchWiderThanItsOnlyBox { part def A; }\n\
             \tpart def B { part c : C; }\n\
             \tpart def C;\n\
             }\n",
        );
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let laid_out = layout(&diagram, &Style::default());
        for (edge, route) in diagram.edges.iter().zip(&laid_out.routes) {
            let (first, last) = (route.first().unwrap(), route.last().unwrap());
            let (from, to) = (&laid_out.placed[edge.from], &laid_out.placed[edge.to]);
            assert!(
                first.0 >= from.x && first.0 <= from.x + from.width,
                "{route:?}"
            );
            assert!(last.0 >= to.x && last.0 <= to.x + to.width, "{route:?}");
        }
    }

    #[test]
    fn boxes_side_by_side_leave_room_for_the_names_on_their_borders() {
        let name = "aParameterWithAVeryLongNameIndeed";
        // both made part of one whole, so the engine sets them in one
        // layer, side by side
        let ws = resolved(&format!(
            "part def A {{ port {name}; }}\npart def B {{ port {name}; }}\n\
             part def W {{ part a : A; part b : B; }}\n"
        ));
        let diagram = definition_diagram(ws.model(), &[ws.root()]);
        let style = Style::default();
        let laid_out = layout(&diagram, &style);
        let (a, b) = (&laid_out.placed[0], &laid_out.placed[1]);
        let (left, right) = if a.x < b.x { (a, b) } else { (b, a) };
        let gap = right.x - (left.x + left.width);
        assert!(gap >= 2.0 * style.text_width(name), "{a:?} {b:?}");
    }

    fn nested(source: &str) -> (Diagram, String) {
        let ws = resolved(source);
        let owner = ws
            .named_elements()
            .find(|(_, name)| *name == "N")
            .map(|(id, _)| id)
            .unwrap();
        let diagram = interconnection_diagram(ws.model(), owner);
        let svg = render(&diagram, &Style::default());
        (diagram, svg)
    }

    #[test]
    fn a_nested_line_past_a_sibling_runs_under_the_row() {
        let (diagram, svg) = nested(
            "action def N { action outer { action a; action b; action c; first a then c; } }\n",
        );
        let style = Style::default();
        let node = &diagram.nodes[0];
        let (_, height) = children_block(node, &style);
        let row = node
            .children
            .iter()
            .map(|child| box_size(child, &style).1)
            .fold(0.0f64, f64::max);
        // one band under the row for the one line that skips
        assert_eq!(height, row + band(&style));
        // and the line goes down, across and up rather than straight
        assert!(svg.contains(" V ") && svg.contains(" H "), "{svg}");
    }

    #[test]
    fn nested_lines_between_one_pair_are_set_apart_with_room_for_their_names() {
        let (diagram, svg) = nested(
            "part def N { part body {\n\
             \tpart seat { port sp; port sq; }\n\tpart belt { port lp; port lq; }\n\
             \tconnect seat.sp to belt.lp;\n\tconnect seat.sq to belt.lq;\n} }\n",
        );
        let style = Style::default();
        let boxes = child_boxes(&diagram.nodes[0], (0.0, 0.0, 1000.0, 1000.0), &style);
        let gap = boxes[1].0 - (boxes[0].0 + boxes[0].2);
        assert!(
            gap >= style.text_width("sp") + style.text_width("lp"),
            "{boxes:?}"
        );
        // two lines, at two heights
        let heights: std::collections::HashSet<String> = svg
            .lines()
            .filter(|line| line.contains("fill=\"none\" d=\"M "))
            .filter_map(|line| line.split(" L ").nth(1))
            .map(|rest| rest.split(' ').nth(1).unwrap_or_default().to_string())
            .collect();
        assert_eq!(heights.len(), 2, "{svg}");
    }
}
