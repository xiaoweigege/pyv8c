//! An ephemeral formatting tree for one document flush. Box indices never
//! escape into the DOM. Absolute descendants use their CSS containing block,
//! while offsetParent and transformed viewport coordinates are kept distinct.
mod inputs;
#[cfg(test)]
mod tests;
mod transform;

use super::{
    Geometry, NodeId, Properties, Tree, Viewport,
    values::{px, resolve_length},
};
use inputs::{Text, box_style, replaced};
use std::collections::HashMap;
use taffy::{
    DetailedLayoutInfo, NodeId as BoxId,
    prelude::{
        AvailableSpace, Display, Layout, Size, Style, TaffyTree, TraversePartialTree, length,
    },
};
use transform::Matrix;

fn prop<'a>(style: &'a Properties, key: &str) -> &'a str {
    style.get(key).map_or("", String::as_str)
}

// Taffy descends recursively on the owner thread; debug frames are larger.
// This guards formatting contexts only, never DOM construction or selectors.
// Before raising the cap, stress nested block, flex and grid with the default
// owner stack. Deeper boxes currently have no geometry; extending support
// requires solving subtrees in segments, not enlarging every page's stack.
const MAX_BOX_DEPTH: usize = if cfg!(debug_assertions) { 24 } else { 96 };

struct BoxEntry {
    node: NodeId,
    handle: BoxId,
    parent: usize,
    offset_parent: usize,
    depth: usize,
    inline_flow: bool,
    inline_item: bool,
}

#[derive(Default, Copy, Clone)]
struct Ancestors {
    flow: usize,
    absolute: usize,
    fixed: usize,
    offset: usize,
}

fn inline_run(tree: &Tree, id: NodeId, styles: &HashMap<NodeId, Properties>) -> bool {
    if matches!(
        prop(&styles[&id], "display"),
        "flex" | "inline-flex" | "grid" | "inline-grid"
    ) {
        return false;
    }
    let mut has_inline = false;
    for child in &tree[id].children {
        if let Some(style) = styles.get(child) {
            let display = prop(style, "display");
            if display == "none" || matches!(prop(style, "position"), "absolute" | "fixed") {
                continue;
            }
            if !display.starts_with("inline") {
                return false;
            }
            has_inline = true;
        } else if tree[*child].kind == 3 && !tree[*child].text.trim().is_empty() {
            has_inline = true;
        }
    }
    has_inline
}

pub(super) fn solve(
    tree: &Tree,
    document: NodeId,
    viewport: Viewport,
    styles: &mut HashMap<NodeId, Properties>,
) -> HashMap<NodeId, Geometry> {
    let mut taffy = TaffyTree::<Text>::with_capacity(styles.len() + 1);
    taffy.disable_rounding();
    let basis = Size {
        width: viewport.width,
        height: viewport.height,
    };
    let root = taffy
        .new_leaf(Style {
            display: Display::Block,
            size: basis.map(length),
            ..Style::DEFAULT
        })
        .unwrap();
    let mut boxes = vec![BoxEntry {
        node: document,
        handle: root,
        parent: 0,
        offset_parent: 0,
        depth: 0,
        inline_flow: false,
        inline_item: false,
    }];
    let mut mixed = vec![];
    let mut stack = tree[document]
        .children
        .iter()
        .rev()
        .map(|&id| (id, Ancestors::default()))
        .collect::<Vec<_>>();
    while let Some((id, parents)) = stack.pop() {
        let node = &tree[id];
        if node.kind == 3 && parents.flow != 0 {
            let parent = &boxes[parents.flow];
            if let Some(text) = Text::new(&node.text, &styles[&parent.node]) {
                let leaf = taffy.new_leaf_with_context(Style::DEFAULT, text).unwrap();
                taffy.add_child(parent.handle, leaf).unwrap();
            }
            continue;
        }
        let Some(properties) = styles.get(&id) else {
            continue;
        };
        match prop(properties, "display") {
            "none" => continue,
            "contents" => {
                stack.extend(node.children.iter().rev().map(|&c| (c, parents)));
                continue;
            }
            _ => {}
        }
        let position = prop(properties, "position");
        let parent = match position {
            "absolute" => parents.absolute,
            "fixed" => parents.fixed,
            _ => parents.flow,
        };
        let depth = boxes[parent].depth + 1;
        if depth > MAX_BOX_DEPTH {
            continue;
        }
        let inline_flow = inline_run(tree, id, styles);
        let inline_item = boxes[parent].inline_flow && !matches!(position, "absolute" | "fixed");
        let style = box_style(
            &node.name,
            properties,
            basis,
            inline_flow,
            inline_item,
            parents.flow == 0,
        );
        let ordered = !inline_flow && matches!(style.display, Display::Flex | Display::Grid);
        let handle = taffy.new_leaf(style).unwrap();
        taffy.add_child(boxes[parent].handle, handle).unwrap();
        let index = boxes.len();
        if properties.values().any(|v| v.starts_with("calc(")) {
            mixed.push(index);
        }
        let body = node.name == "body" && tree.section(document, false) == Some(id);
        let offset_parent = if body {
            0
        } else if position == "fixed" {
            parents.fixed
        } else {
            parents.offset
        };
        boxes.push(BoxEntry {
            node: id,
            handle,
            parent,
            offset_parent,
            depth,
            inline_flow,
            inline_item,
        });
        let transformed = !matches!(prop(properties, "transform"), "" | "none");
        let positioned = transformed || !matches!(position, "" | "static");
        let next = Ancestors {
            flow: index,
            absolute: if positioned { index } else { parents.absolute },
            fixed: if transformed { index } else { parents.fixed },
            offset: if body || positioned {
                index
            } else {
                parents.offset
            },
        };
        let base = stack.len();
        stack.extend(node.children.iter().rev().map(|&c| (c, next)));
        if ordered {
            stack[base..].sort_by_key(|(id, _)| {
                std::cmp::Reverse(
                    styles
                        .get(id)
                        .and_then(|s| prop(s, "order").parse::<i32>().ok())
                        .unwrap_or_default(),
                )
            });
        }
    }
    // Taffy resolves independent px/% directly. Re-evaluate only mixed terms
    // against actual parent content boxes; no retained expression pointers.
    for pass in 0..=3 {
        taffy
            .compute_layout_with_measure(
                root,
                basis.map(AvailableSpace::Definite),
                |known, space, _, text, _| {
                    text.map_or(Size::ZERO, |text| text.measure(known, space))
                },
            )
            .unwrap();
        if pass == 3 {
            break;
        }
        let mut changed = false;
        for &i in &mixed {
            let b = &boxes[i];
            let parent = taffy.layout(boxes[b.parent].handle).unwrap();
            let css = &styles[&b.node];
            let basis = containing_size(parent, prop(css, "position"));
            let style = box_style(
                &tree[b.node].name,
                css,
                basis,
                b.inline_flow,
                b.inline_item,
                b.depth == 1,
            );
            if taffy.style(b.handle).unwrap() != &style {
                taffy.set_style(b.handle, style).unwrap();
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    collect(tree, &taffy, &boxes, viewport, styles)
}

fn containing_size(parent: &Layout, position: &str) -> Size<f32> {
    if matches!(position, "absolute" | "fixed") {
        Size {
            width: parent.size.width - parent.border.left - parent.border.right,
            height: parent.size.height - parent.border.top - parent.border.bottom,
        }
    } else {
        parent.content_box_size()
    }
}

#[derive(Copy, Clone, Default)]
struct Origin {
    x: f32,
    y: f32,
    local: Matrix,
    world: Matrix,
}

fn collect(
    tree: &Tree,
    taffy: &TaffyTree<Text>,
    boxes: &[BoxEntry],
    viewport: Viewport,
    styles: &mut HashMap<NodeId, Properties>,
) -> HashMap<NodeId, Geometry> {
    let mut origins = Vec::with_capacity(boxes.len());
    origins.push(Origin::default());
    let mut result = HashMap::with_capacity(boxes.len());
    let root_font = tree
        .element(boxes[0].node)
        .and_then(|id| styles.get(&id))
        .and_then(|s| resolve_length(prop(s, "font-size"), 16.))
        .unwrap_or(16.);
    for entry in &boxes[1..] {
        let parent = origins[entry.parent];
        let layout = taffy.layout(entry.handle).unwrap();
        let container = taffy.layout(boxes[entry.parent].handle).unwrap();
        let x = parent.x + layout.location.x;
        let y = parent.y + layout.location.y;
        let mut left = x;
        let mut top = y;
        if entry.offset_parent != 0 {
            let op = &boxes[entry.offset_parent];
            // A static body is still offsetParent, but its margin and padding
            // are included in child offsets, unlike a positioned ancestor.
            let css = &styles[&op.node];
            if tree[op.node].name != "body"
                || prop(css, "position") != "static"
                || !matches!(prop(css, "transform"), "none" | "")
            {
                let border = taffy.layout(op.handle).unwrap().border;
                left -= origins[entry.offset_parent].x + border.left;
                top -= origins[entry.offset_parent].y + border.top;
            }
        } else if tree[entry.node].name == "body" {
            left = 0.;
            top = 0.;
        }
        let css = styles.get_mut(&entry.node).unwrap();
        let inline = entry.inline_item
            && prop(css, "display") == "inline"
            && !replaced(&tree[entry.node].name);
        used_values(
            css,
            layout,
            container,
            inline,
            taffy.detailed_layout_info(entry.handle),
        );
        let local = Matrix::default()
            .translate(layout.location.x, layout.location.y)
            .transform(css, layout.size, viewport, root_font, inline);
        let world = parent.world.concat(local);
        origins.push(Origin { x, y, local, world });
        let mut geometry = world.bounds(layout.size);
        geometry.content_width = layout.content_box_width().max(0.);
        geometry.content_height = layout.content_box_height().max(0.);
        geometry.offset_parent =
            (entry.offset_parent != 0).then_some(boxes[entry.offset_parent].node);
        geometry.offset_left = left.round();
        geometry.offset_top = top.round();
        geometry.offset_width = layout.size.width.round();
        geometry.offset_height = layout.size.height.round();
        if !inline {
            let root = tree[entry.node].parent == Some(boxes[0].node);
            let size = containing_size(layout, "absolute");
            geometry.client_width = if root {
                viewport.width
            } else {
                size.width.round()
            };
            geometry.client_height = if root {
                viewport.height
            } else {
                size.height.round()
            };
            geometry.client_left = layout.border.left.round();
            geometry.client_top = layout.border.top.round();
            let extent = scroll_extent(taffy, entry.handle, layout);
            geometry.scroll_width = extent
                .width
                .max(size.width)
                .max(geometry.client_width)
                .round();
            geometry.scroll_height = extent
                .height
                .max(size.height)
                .max(geometry.client_height)
                .round();
        }
        result.insert(entry.node, geometry);
    }
    // Transforms extend scrollable overflow without changing the layout size.
    // Propagate in local coordinates; a clipping ancestor stops each axis.
    for (entry, origin) in boxes[1..].iter().zip(&origins[1..]).rev() {
        if entry.parent == 0 {
            continue;
        }
        let css = &styles[&entry.node];
        let layout = taffy.layout(entry.handle).unwrap();
        let geometry = result[&entry.node];
        let mut size = layout.size;
        if prop(css, "overflow-x") == "visible" {
            size.width = size.width.max(layout.border.left + geometry.scroll_width);
        }
        if prop(css, "overflow-y") == "visible" {
            size.height = size.height.max(layout.border.top + geometry.scroll_height);
        }
        if size == layout.size && prop(css, "transform") == "none" {
            continue;
        }
        let projected = origin.local.bounds(size);
        let parent = &boxes[entry.parent];
        let border = taffy.layout(parent.handle).unwrap().border;
        let g = result.get_mut(&parent.node).unwrap();
        g.scroll_width = g
            .scroll_width
            .max((projected.x + projected.width - border.left).round());
        g.scroll_height = g
            .scroll_height
            .max((projected.y + projected.height - border.top).round());
    }
    result
}

fn scroll_extent(taffy: &TaffyTree<Text>, handle: BoxId, layout: &Layout) -> Size<f32> {
    // Taffy 0.11: leaf measurement includes both paddings. A flex final
    // layout pass includes the trailing padding too, but its item offsets
    // are relative to the border edge. Blocks start at the content edge.
    if taffy.child_count(handle) == 0 {
        return layout.content_size;
    }
    if taffy.style(handle).unwrap().display == Display::Flex {
        return Size {
            width: layout.content_size.width - layout.border.left,
            height: layout.content_size.height - layout.border.top,
        };
    }
    Size {
        width: layout.content_size.width + layout.padding.left + layout.padding.right,
        height: layout.content_size.height + layout.padding.top + layout.padding.bottom,
    }
}

// Only the properties resolved by used_values or Matrix::transform, and
// shorthands containing them, depend on box dimensions. Fall back to a full
// flush for unnormalized getPropertyValue input.
pub(super) fn needs_geometry(name: &str) -> bool {
    !name.starts_with("--")
        && (name.bytes().any(|ch| ch.is_ascii_uppercase())
            || matches!(
                name,
                "width"
                    | "height"
                    | "left"
                    | "right"
                    | "top"
                    | "bottom"
                    | "inset"
                    | "transform"
                    | "transform-origin"
                    | "grid-template-columns"
                    | "grid-template-rows"
            )
            || name.starts_with("margin")
            || name.starts_with("padding"))
}

fn used_values(
    css: &mut Properties,
    layout: &Layout,
    parent: &Layout,
    inline: bool,
    details: &DetailedLayoutInfo,
) {
    if !inline {
        let size = if prop(css, "box-sizing") == "border-box" {
            layout.size
        } else {
            layout.content_box_size()
        };
        css.insert("width".into(), px(size.width.max(0.)));
        css.insert("height".into(), px(size.height.max(0.)));
    }
    for (key, value) in [
        ("padding-left", layout.padding.left),
        ("padding-right", layout.padding.right),
        ("padding-top", layout.padding.top),
        ("padding-bottom", layout.padding.bottom),
        ("margin-left", layout.margin.left),
        ("margin-right", layout.margin.right),
        ("margin-top", layout.margin.top),
        ("margin-bottom", layout.margin.bottom),
    ] {
        if let Some(old) = css.get_mut(key)
            && !old.ends_with("px")
        {
            *old = px(value);
        }
    }
    if let DetailedLayoutInfo::Grid(grid) = details {
        for (key, tracks) in [
            ("grid-template-columns", &grid.columns),
            ("grid-template-rows", &grid.rows),
        ] {
            if !tracks.sizes.is_empty() {
                css.insert(
                    key.into(),
                    tracks
                        .sizes
                        .iter()
                        .copied()
                        .map(px)
                        .collect::<Vec<_>>()
                        .join(" "),
                );
            }
        }
    }
    match prop(css, "position") {
        "absolute" | "fixed" => {
            let area = containing_size(parent, "absolute");
            let x = layout.location.x - parent.border.left;
            let y = layout.location.y - parent.border.top;
            for (key, value) in [
                ("left", x - layout.margin.left),
                ("top", y - layout.margin.top),
                (
                    "right",
                    area.width - x - layout.size.width - layout.margin.right,
                ),
                (
                    "bottom",
                    area.height - y - layout.size.height - layout.margin.bottom,
                ),
            ] {
                if !prop(css, key).ends_with("px") {
                    css.insert(key.into(), px(value));
                }
            }
        }
        "relative" => {
            for (start, end, basis) in [
                ("left", "right", parent.content_box_width()),
                ("top", "bottom", parent.content_box_height()),
            ] {
                let a = resolve_length(prop(css, start), basis);
                let b = resolve_length(prop(css, end), basis);
                css.insert(
                    start.into(),
                    px(a.unwrap_or_else(|| -b.unwrap_or_default())),
                );
                css.insert(end.into(), px(b.unwrap_or_else(|| -a.unwrap_or_default())));
            }
        }
        _ => {}
    }
}
