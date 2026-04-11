use ego_tree::NodeRef;
use scraper::{node::Node, ElementRef, Html, Selector};

use crate::{
    style, AlignContent, AlignItems, BorderCollapseMode, BreakInside, Color, ComputedStyle,
    DisplayMode, FlexDirection, FlexWrapMode, GridAutoFlow, GridLine, GridTrackSize,
    JustifyContent, LayoutDocument, LayoutNode, LayoutNodeKind, LayoutViewport, PageBreak,
    PositionMode, PreparedDocument, PreparedImage, StyleDeclaration, StyleModel,
};

#[derive(Debug, Clone)]
enum InlineFragment {
    Text {
        name: String,
        text: String,
        style: ComputedStyle,
    },
    Image {
        name: String,
        asset_url: String,
        width: f32,
        height: f32,
        style: ComputedStyle,
    },
}

enum FlexItemSource<'a> {
    Element(ElementRef<'a>),
    Text(String),
}

struct FlexItemSpec<'a> {
    source: FlexItemSource<'a>,
    style: ComputedStyle,
}

enum PositionedElement<'a> {
    Absolute(ElementRef<'a>),
    Fixed(ElementRef<'a>),
}

struct FlexChildren<'a> {
    items: Vec<FlexItemSpec<'a>>,
    positioned: Vec<PositionedElement<'a>>,
}

struct FlexLine {
    indices: Vec<usize>,
    slot_widths: Vec<f32>,
    total_grow: f32,
}

struct FlexLineLayout {
    indices: Vec<usize>,
    nodes: Vec<(LayoutNode, f32)>,
    line_height: f32,
    line_y: f32,
}

struct TableRowSpec<'a> {
    element: ElementRef<'a>,
    repeat_on_page_break: bool,
    repeat_at_page_end: bool,
}

struct TableCellPlacement<'a> {
    element: ElementRef<'a>,
    row_index: usize,
    column_index: usize,
    colspan: usize,
    rowspan: usize,
}

struct TablePlacedCell {
    node: LayoutNode,
    column_index: usize,
    colspan: usize,
    outer_height: f32,
    rowspan: usize,
}

struct TableCellDescriptor {
    row_index: usize,
    cell_index: usize,
    column_index: usize,
    colspan: usize,
    rowspan: usize,
}

#[derive(Debug, Clone, Copy)]
struct AbsoluteContainingBlock {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

pub fn build_layout_document(
    html: &str,
    prepared: &PreparedDocument,
    viewport: LayoutViewport,
) -> LayoutDocument {
    let document = Html::parse_document(html);
    let root_element = find_layout_root(&document);
    let root_style = default_style_for_tag(root_element.value().name(), None);
    let absolute_containing_block = AbsoluteContainingBlock {
        x: viewport.margin,
        y: viewport.margin,
        width: viewport.content_width(),
        height: viewport.content_height(),
    };
    let (root, outer_height) = layout_element(
        root_element,
        prepared,
        &prepared.style_model,
        viewport,
        viewport.margin,
        viewport.margin,
        viewport.content_width(),
        &root_style,
        absolute_containing_block,
        false,
    );

    LayoutDocument {
        viewport,
        root,
        content_height: outer_height,
    }
}

fn find_layout_root(document: &Html) -> ElementRef<'_> {
    let body_selector = Selector::parse("body").unwrap();
    document
        .select(&body_selector)
        .next()
        .unwrap_or_else(|| document.root_element())
}

fn layout_element(
    node: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    x: f32,
    y: f32,
    available_width: f32,
    inherited_style: &ComputedStyle,
    inherited_absolute_containing_block: AbsoluteContainingBlock,
    inherited_has_positioned_ancestor: bool,
) -> (LayoutNode, f32) {
    let style = compute_style(node, style_model, inherited_style);
    if style.display == DisplayMode::Grid {
        return layout_grid_element_with_style(
            node,
            prepared,
            style_model,
            viewport,
            x,
            y,
            available_width,
            style,
            inherited_absolute_containing_block,
            inherited_has_positioned_ancestor,
        );
    }
    if style.display == DisplayMode::Flex {
        return layout_flex_element_with_style(
            node,
            prepared,
            style_model,
            viewport,
            x,
            y,
            available_width,
            style,
            inherited_absolute_containing_block,
            inherited_has_positioned_ancestor,
        );
    }
    let border_x = x + style.margin_left;
    let border_y = y + style.margin_top;
    let border_width = resolved_border_width(&style, available_width);
    let content_x = border_x + style.padding_left;
    let content_y = border_y + style.padding_top;
    let content_width = (border_width - style.padding_left - style.padding_right).max(0.0);
    let current_has_positioned_ancestor = if style.position == PositionMode::Static {
        inherited_has_positioned_ancestor
    } else {
        true
    };
    let current_absolute_containing_block = if current_has_positioned_ancestor {
        if style.position == PositionMode::Static {
            inherited_absolute_containing_block
        } else {
            AbsoluteContainingBlock {
                x: content_x,
                y: content_y,
                width: content_width,
                height: style
                    .specified_height
                    .unwrap_or(0.0)
                    .max(viewport.content_height()),
            }
        }
    } else {
        AbsoluteContainingBlock {
            x: content_x,
            y: content_y,
            width: content_width,
            height: style
                .specified_height
                .unwrap_or(0.0)
                .max(viewport.content_height()),
        }
    };
    let mut cursor_y = content_y;
    let mut children = Vec::new();
    let mut positioned_children = Vec::new();
    let mut inline_fragments = Vec::new();

    for child in node.children() {
        match child.value() {
            Node::Text(text) => collect_text_fragment(
                &mut inline_fragments,
                "#text",
                text.as_ref(),
                &style,
                DisplayMode::Inline,
            ),
            Node::Element(_) => {
                let child_element = ElementRef::wrap(child).unwrap();
                let child_style = compute_style(child_element, style_model, &style);
                if child_style.position == PositionMode::Fixed {
                    flush_inline_fragments(
                        &mut inline_fragments,
                        content_x,
                        cursor_y,
                        content_width,
                        &mut children,
                        &mut cursor_y,
                    );
                    positioned_children.push(PositionedElement::Fixed(child_element));
                    continue;
                }
                if child_style.position == PositionMode::Absolute {
                    flush_inline_fragments(
                        &mut inline_fragments,
                        content_x,
                        cursor_y,
                        content_width,
                        &mut children,
                        &mut cursor_y,
                    );
                    positioned_children.push(PositionedElement::Absolute(child_element));
                    continue;
                }
                match child_style.display {
                    DisplayMode::None => {}
                    DisplayMode::Inline => {
                        collect_inline_fragments(
                            child,
                            prepared,
                            style_model,
                            &style,
                            &mut inline_fragments,
                        );
                    }
                    DisplayMode::Block | DisplayMode::Flex | DisplayMode::Grid => {
                        flush_inline_fragments(
                            &mut inline_fragments,
                            content_x,
                            cursor_y,
                            content_width,
                            &mut children,
                            &mut cursor_y,
                        );
                        cursor_y = apply_break_before(cursor_y, &child_style, viewport);
                        let (child_node, outer_height) = layout_block_child(
                            child_element,
                            prepared,
                            style_model,
                            viewport,
                            content_x,
                            cursor_y,
                            content_width,
                            &style,
                            current_absolute_containing_block,
                            current_has_positioned_ancestor,
                        );
                        let (child_node, outer_height) = reposition_for_pagination(
                            child_element,
                            prepared,
                            style_model,
                            viewport,
                            content_x,
                            cursor_y,
                            content_width,
                            &style,
                            &child_style,
                            child_node,
                            outer_height,
                            current_absolute_containing_block,
                            current_has_positioned_ancestor,
                        );
                        cursor_y += outer_height;
                        children.push(child_node);
                        cursor_y = apply_break_after(cursor_y, &child_style, viewport);
                    }
                }
            }
            _ => {}
        }
    }

    flush_inline_fragments(
        &mut inline_fragments,
        content_x,
        cursor_y,
        content_width,
        &mut children,
        &mut cursor_y,
    );

    let flow_content_height = (cursor_y - (border_y + style.padding_top)).max(0.0);
    let content_height = style
        .specified_height
        .unwrap_or(flow_content_height)
        .max(flow_content_height);
    let positioned_anchor = if current_has_positioned_ancestor {
        AbsoluteContainingBlock {
            x: current_absolute_containing_block.x,
            y: current_absolute_containing_block.y,
            width: current_absolute_containing_block.width,
            height: if style.position == PositionMode::Static {
                current_absolute_containing_block.height
            } else {
                content_height
            },
        }
    } else {
        AbsoluteContainingBlock {
            x: content_x,
            y: content_y,
            width: content_width,
            height: content_height,
        }
    };
    children.extend(layout_positioned_children(
        &positioned_children,
        prepared,
        style_model,
        viewport,
        &style,
        positioned_anchor.x,
        positioned_anchor.y,
        positioned_anchor.width,
        positioned_anchor.height,
        current_absolute_containing_block,
        current_has_positioned_ancestor,
    ));
    let border_height = style.padding_top + content_height + style.padding_bottom;
    let outer_height = style.margin_top + border_height + style.margin_bottom;

    (
        apply_relative_position_offset(LayoutNode {
            kind: LayoutNodeKind::Block,
            name: node.value().name().to_string(),
            repeat_on_page_break: false,
            repeat_at_page_end: false,
            text: None,
            asset_url: None,
            table_cell_rowspan: 1,
            x: border_x,
            y: border_y,
            width: border_width,
            height: border_height,
            style,
            children,
        }),
        outer_height,
    )
}

fn layout_flex_element_with_style(
    node: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    x: f32,
    y: f32,
    available_width: f32,
    style: ComputedStyle,
    inherited_absolute_containing_block: AbsoluteContainingBlock,
    inherited_has_positioned_ancestor: bool,
) -> (LayoutNode, f32) {
    let border_x = x + style.margin_left;
    let border_y = y + style.margin_top;
    let border_width = resolved_border_width(&style, available_width);
    let content_x = border_x + style.padding_left;
    let content_y = border_y + style.padding_top;
    let content_width = (border_width - style.padding_left - style.padding_right).max(0.0);
    let current_has_positioned_ancestor = if style.position == PositionMode::Static {
        inherited_has_positioned_ancestor
    } else {
        true
    };
    let current_absolute_containing_block = if current_has_positioned_ancestor {
        if style.position == PositionMode::Static {
            inherited_absolute_containing_block
        } else {
            AbsoluteContainingBlock {
                x: content_x,
                y: content_y,
                width: content_width,
                height: style
                    .specified_height
                    .unwrap_or(0.0)
                    .max(viewport.content_height()),
            }
        }
    } else {
        AbsoluteContainingBlock {
            x: content_x,
            y: content_y,
            width: content_width,
            height: style
                .specified_height
                .unwrap_or(0.0)
                .max(viewport.content_height()),
        }
    };
    let flex_children = collect_flex_children(node, style_model, &style);

    if flex_children.items.is_empty() && flex_children.positioned.is_empty() {
        let border_height = style.padding_top + style.padding_bottom;
        let outer_height = style.margin_top + border_height + style.margin_bottom;
        return (
            apply_relative_position_offset(LayoutNode {
                kind: LayoutNodeKind::Block,
                name: node.value().name().to_string(),
                repeat_on_page_break: false,
                repeat_at_page_end: false,
                text: None,
                asset_url: None,
                table_cell_rowspan: 1,
                x: border_x,
                y: border_y,
                width: border_width,
                height: border_height,
                style,
                children: Vec::new(),
            }),
            outer_height,
        );
    }

    let mut children = match style.flex_direction {
        FlexDirection::Row => layout_flex_row(
            &flex_children.items,
            prepared,
            style_model,
            viewport,
            content_x,
            content_y,
            content_width,
            &style,
            current_absolute_containing_block,
            current_has_positioned_ancestor,
        ),
        FlexDirection::Column => layout_flex_column(
            &flex_children.items,
            prepared,
            style_model,
            viewport,
            content_x,
            content_y,
            content_width,
            &style,
            current_absolute_containing_block,
            current_has_positioned_ancestor,
        ),
    };
    let flow_content_height = children
        .iter()
        .map(|child| (child.y + child.height + child.style.margin_bottom) - content_y)
        .fold(0.0, f32::max);

    let content_height = style
        .specified_height
        .unwrap_or(flow_content_height)
        .max(flow_content_height);
    let positioned_anchor = if current_has_positioned_ancestor {
        AbsoluteContainingBlock {
            x: current_absolute_containing_block.x,
            y: current_absolute_containing_block.y,
            width: current_absolute_containing_block.width,
            height: if style.position == PositionMode::Static {
                current_absolute_containing_block.height
            } else {
                content_height
            },
        }
    } else {
        AbsoluteContainingBlock {
            x: content_x,
            y: content_y,
            width: content_width,
            height: content_height,
        }
    };
    children.extend(layout_positioned_children(
        &flex_children.positioned,
        prepared,
        style_model,
        viewport,
        &style,
        positioned_anchor.x,
        positioned_anchor.y,
        positioned_anchor.width,
        positioned_anchor.height,
        current_absolute_containing_block,
        current_has_positioned_ancestor,
    ));
    let border_height = style.padding_top + content_height + style.padding_bottom;
    let outer_height = style.margin_top + border_height + style.margin_bottom;

    (
        apply_relative_position_offset(LayoutNode {
            kind: LayoutNodeKind::Block,
            name: node.value().name().to_string(),
            repeat_on_page_break: false,
            repeat_at_page_end: false,
            text: None,
            asset_url: None,
            table_cell_rowspan: 1,
            x: border_x,
            y: border_y,
            width: border_width,
            height: border_height,
            style,
            children,
        }),
        outer_height,
    )
}

fn layout_flex_row(
    specs: &[FlexItemSpec<'_>],
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    content_x: f32,
    content_y: f32,
    content_width: f32,
    container_style: &ComputedStyle,
    absolute_containing_block: AbsoluteContainingBlock,
    has_positioned_ancestor: bool,
) -> Vec<LayoutNode> {
    let lines = build_flex_row_lines(specs, content_width, container_style);
    let line_count = lines.len();
    let mut line_layouts = Vec::new();
    let mut cursor_y = content_y;

    for (line_index, line) in lines.into_iter().enumerate() {
        let mut nodes = Vec::new();
        let mut line_height: f32 = 0.0;
        let mut cursor_x = content_x + line_offset_x(&line, content_width, container_style);
        let gap_value = line_gap_value(&line, content_width, container_style);

        for (&spec_index, slot_width) in line.indices.iter().zip(line.slot_widths.iter().copied()) {
            let (node, outer_height) = layout_flex_item(
                &specs[spec_index],
                prepared,
                style_model,
                viewport,
                cursor_x,
                cursor_y,
                slot_width,
                container_style.flex_direction,
                container_style,
                absolute_containing_block,
                has_positioned_ancestor,
            );
            line_height = line_height.max(outer_height);
            nodes.push((node, outer_height));
            cursor_x += slot_width + gap_value;
        }

        line_layouts.push(FlexLineLayout {
            indices: line.indices,
            nodes,
            line_height,
            line_y: cursor_y,
        });

        cursor_y += line_height;
        if line_index + 1 < line_count {
            cursor_y += container_style.row_gap;
        }
    }

    let (offset_y, line_gap, line_heights) =
        resolved_align_content_layout(&line_layouts, container_style);
    let mut positioned = Vec::new();
    let mut final_y = content_y + offset_y;

    for (line_index, line_layout) in line_layouts.into_iter().enumerate() {
        let line_height = line_heights[line_index];

        positioned.extend(
            line_layout
                .nodes
                .into_iter()
                .zip(line_layout.indices.iter())
                .map(|((node, outer_height), &spec_index)| {
                    let mut node = align_flex_row_item(
                        node,
                        outer_height,
                        line_height,
                        resolved_align_items(&specs[spec_index].style, container_style.align_items),
                    );
                    let delta_y = final_y - line_layout.line_y;
                    shift_layout_node(&mut node, 0.0, delta_y);
                    node
                }),
        );

        final_y += line_height;
        if line_index + 1 < line_heights.len() {
            final_y += line_gap;
        }
    }

    positioned
}

fn layout_flex_column(
    specs: &[FlexItemSpec<'_>],
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    content_x: f32,
    content_y: f32,
    content_width: f32,
    container_style: &ComputedStyle,
    absolute_containing_block: AbsoluteContainingBlock,
    has_positioned_ancestor: bool,
) -> Vec<LayoutNode> {
    let count = specs.len().max(1);
    let gap = container_style.row_gap;
    let mut nodes = Vec::new();
    let mut heights = Vec::new();

    for spec in specs {
        let slot_width = flex_column_slot_width(spec, content_width);
        let (mut node, mut outer_height) = layout_flex_item(
            spec,
            prepared,
            style_model,
            viewport,
            content_x,
            content_y,
            slot_width,
            FlexDirection::Column,
            container_style,
            absolute_containing_block,
            has_positioned_ancestor,
        );
        if let Some(flex_basis) = spec.style.flex_basis {
            let target_outer_height = flex_basis + spec.style.margin_top + spec.style.margin_bottom;
            if outer_height < target_outer_height {
                node.height += target_outer_height - outer_height;
                outer_height = target_outer_height;
            }
        }
        heights.push(outer_height);
        nodes.push(node);
    }

    let target_height = container_style
        .specified_height
        .unwrap_or(heights.iter().sum::<f32>() + gap * (count.saturating_sub(1)) as f32);
    let (resolved_heights, total_grow) =
        resolve_flex_column_heights(specs, heights, target_height, gap);
    let items_height = resolved_heights.iter().sum::<f32>();
    let gap_value = flex_gap_for_justify_content(
        gap,
        container_style.justify_content,
        target_height,
        items_height,
        count,
        total_grow,
    );
    let offset_y = flex_offset_for_justify_content(
        container_style.justify_content,
        target_height,
        items_height,
        gap,
        gap_value,
        count,
    );

    let mut cursor_y = content_y + offset_y;
    let mut positioned = Vec::new();

    for ((mut node, outer_height), spec) in nodes
        .into_iter()
        .zip(resolved_heights.into_iter())
        .zip(specs.iter())
    {
        let target_node_height =
            (outer_height - node.style.margin_top - node.style.margin_bottom).max(0.0);
        node.height = target_node_height;
        let align_mode = resolved_align_items(&spec.style, container_style.align_items);
        stretch_flex_column_item(&mut node, content_width, align_mode);
        let x = aligned_cross_axis_x(
            align_mode,
            content_x,
            content_width,
            outer_width_for_node(&node),
        );
        let delta_x = x - node.x;
        let delta_y = cursor_y - node.y;
        shift_layout_node(&mut node, delta_x, delta_y);
        positioned.push(node);
        cursor_y += outer_height + gap_value;
    }

    positioned
}

fn resolve_flex_column_heights(
    specs: &[FlexItemSpec<'_>],
    mut heights: Vec<f32>,
    target_height: f32,
    gap: f32,
) -> (Vec<f32>, f32) {
    let count = heights.len();
    let total_gap = gap * count.saturating_sub(1) as f32;
    let items_height = heights.iter().sum::<f32>();
    let remaining = target_height - (items_height + total_gap);
    let total_grow = specs
        .iter()
        .map(|spec| spec.style.flex_grow.max(0.0))
        .sum::<f32>();

    if remaining > 0.0 && total_grow > 0.0 {
        for (height, spec) in heights.iter_mut().zip(specs.iter()) {
            *height += remaining * (spec.style.flex_grow.max(0.0) / total_grow);
        }
        return (heights, total_grow);
    }

    if remaining < 0.0 {
        let overflow = -remaining;
        let total_shrink = heights
            .iter()
            .zip(specs.iter())
            .map(|(height, spec)| spec.style.flex_shrink.max(0.0) * height.max(0.0))
            .sum::<f32>();

        if total_shrink > 0.0 {
            for (height, spec) in heights.iter_mut().zip(specs.iter()) {
                let shrink_factor = spec.style.flex_shrink.max(0.0) * height.max(0.0);
                let min_height = spec.style.margin_top + spec.style.margin_bottom;
                let shrink_amount = overflow * (shrink_factor / total_shrink);
                *height = (*height - shrink_amount).max(min_height);
            }
        }
    }

    (heights, 0.0)
}

fn collect_flex_children<'a>(
    node: ElementRef<'a>,
    style_model: &StyleModel,
    inherited_style: &ComputedStyle,
) -> FlexChildren<'a> {
    let mut items = Vec::new();
    let mut positioned = Vec::new();

    for child in node.children() {
        match child.value() {
            Node::Text(text) => {
                let collapsed = collapse_whitespace(text.as_ref());
                if !collapsed.is_empty() {
                    items.push(FlexItemSpec {
                        source: FlexItemSource::Text(collapsed),
                        style: inherited_style.clone(),
                    });
                }
            }
            Node::Element(_) => {
                let element = ElementRef::wrap(child).unwrap();
                let style = compute_style(element, style_model, inherited_style);
                if style.display == DisplayMode::None {
                    continue;
                }
                if style.position == PositionMode::Fixed {
                    positioned.push(PositionedElement::Fixed(element));
                    continue;
                }
                if style.position == PositionMode::Absolute {
                    positioned.push(PositionedElement::Absolute(element));
                    continue;
                }
                items.push(FlexItemSpec {
                    source: FlexItemSource::Element(element),
                    style,
                });
            }
            _ => {}
        }
    }

    FlexChildren { items, positioned }
}

fn flex_row_slot_width(spec: &FlexItemSpec<'_>, default_share: f32) -> f32 {
    if let Some(flex_basis) = spec.style.flex_basis {
        return flex_basis + spec.style.margin_left + spec.style.margin_right;
    }

    match &spec.source {
        FlexItemSource::Text(text) => {
            measure_text_width(text, spec.style.font_size)
                + spec.style.margin_left
                + spec.style.margin_right
        }
        FlexItemSource::Element(_) => spec
            .style
            .specified_width
            .map(|width| width + spec.style.margin_left + spec.style.margin_right)
            .unwrap_or_else(|| {
                if spec.style.flex_grow > 0.0 {
                    spec.style.margin_left + spec.style.margin_right
                } else {
                    default_share
                }
            }),
    }
}

fn build_flex_row_lines(
    specs: &[FlexItemSpec<'_>],
    content_width: f32,
    container_style: &ComputedStyle,
) -> Vec<FlexLine> {
    let count = specs.len().max(1);
    let gap = container_style.column_gap;
    let base_share =
        ((content_width - gap * (count.saturating_sub(1)) as f32) / count as f32).max(0.0);
    let base_slot_widths = specs
        .iter()
        .map(|spec| flex_row_slot_width(spec, base_share))
        .collect::<Vec<_>>();

    if container_style.flex_wrap != FlexWrapMode::Wrap || specs.is_empty() {
        return vec![resolved_flex_line(
            (0..specs.len()).collect::<Vec<_>>(),
            base_slot_widths,
            specs,
            content_width,
            container_style,
        )];
    }

    let mut lines = Vec::new();
    let mut current_indices = Vec::new();
    let mut current_widths = Vec::new();
    let mut used_width = 0.0;

    for (index, slot_width) in base_slot_widths.into_iter().enumerate() {
        let projected = if current_indices.is_empty() {
            slot_width
        } else {
            used_width + gap + slot_width
        };

        if !current_indices.is_empty() && projected > content_width {
            lines.push(resolved_flex_line(
                std::mem::take(&mut current_indices),
                std::mem::take(&mut current_widths),
                specs,
                content_width,
                container_style,
            ));
            used_width = 0.0;
        }

        if !current_indices.is_empty() {
            used_width += gap;
        }
        used_width += slot_width;
        current_indices.push(index);
        current_widths.push(slot_width);
    }

    if !current_indices.is_empty() {
        lines.push(resolved_flex_line(
            current_indices,
            current_widths,
            specs,
            content_width,
            container_style,
        ));
    }

    lines
}

fn resolved_flex_line(
    indices: Vec<usize>,
    mut slot_widths: Vec<f32>,
    specs: &[FlexItemSpec<'_>],
    content_width: f32,
    container_style: &ComputedStyle,
) -> FlexLine {
    let total_grow = indices
        .iter()
        .map(|&index| specs[index].style.flex_grow.max(0.0))
        .sum::<f32>();
    let used_base = slot_widths.iter().sum::<f32>()
        + container_style.column_gap * indices.len().saturating_sub(1) as f32;
    let remaining = content_width - used_base;

    if remaining > 0.0 && total_grow > 0.0 {
        for (slot_width, &index) in slot_widths.iter_mut().zip(indices.iter()) {
            *slot_width += remaining * (specs[index].style.flex_grow.max(0.0) / total_grow);
        }
    } else if remaining < 0.0 {
        let overflow = -remaining;
        let total_shrink = slot_widths
            .iter()
            .zip(indices.iter())
            .map(|(slot_width, &index)| {
                specs[index].style.flex_shrink.max(0.0) * slot_width.max(0.0)
            })
            .sum::<f32>();

        if total_shrink > 0.0 {
            for (slot_width, &index) in slot_widths.iter_mut().zip(indices.iter()) {
                let shrink_factor = specs[index].style.flex_shrink.max(0.0) * slot_width.max(0.0);
                let min_slot_width =
                    specs[index].style.margin_left + specs[index].style.margin_right;
                let shrink_amount = overflow * (shrink_factor / total_shrink);
                *slot_width = (*slot_width - shrink_amount).max(min_slot_width);
            }
        }
    }

    FlexLine {
        indices,
        slot_widths,
        total_grow,
    }
}

fn line_gap_value(line: &FlexLine, content_width: f32, container_style: &ComputedStyle) -> f32 {
    flex_gap_for_justify_content(
        container_style.column_gap,
        container_style.justify_content,
        content_width,
        line.slot_widths.iter().sum(),
        line.indices.len(),
        line.total_grow,
    )
}

fn line_offset_x(line: &FlexLine, content_width: f32, container_style: &ComputedStyle) -> f32 {
    let gap_value = line_gap_value(line, content_width, container_style);
    flex_offset_for_justify_content(
        container_style.justify_content,
        content_width,
        line.slot_widths.iter().sum(),
        container_style.column_gap,
        gap_value,
        line.indices.len(),
    )
}

fn resolved_align_content_layout(
    line_layouts: &[FlexLineLayout],
    container_style: &ComputedStyle,
) -> (f32, f32, Vec<f32>) {
    let mut line_heights = line_layouts
        .iter()
        .map(|line_layout| line_layout.line_height)
        .collect::<Vec<_>>();
    let count = line_heights.len();
    let base_gap = if count > 1 {
        container_style.row_gap
    } else {
        0.0
    };
    let used_height = line_heights.iter().sum::<f32>() + base_gap * count.saturating_sub(1) as f32;
    let target_height = container_style
        .specified_height
        .unwrap_or(used_height)
        .max(used_height);
    let free_space = (target_height - used_height).max(0.0);

    if count <= 1 || container_style.flex_wrap != FlexWrapMode::Wrap {
        return (0.0, base_gap, line_heights);
    }

    match container_style.align_content {
        AlignContent::Stretch => {
            let extra_per_line = free_space / count as f32;
            for line_height in &mut line_heights {
                *line_height += extra_per_line;
            }
            (0.0, base_gap, line_heights)
        }
        AlignContent::Center => (free_space / 2.0, base_gap, line_heights),
        AlignContent::FlexEnd => (free_space, base_gap, line_heights),
        AlignContent::SpaceBetween => {
            let line_gap = if count > 1 {
                base_gap + free_space / (count - 1) as f32
            } else {
                base_gap
            };
            (0.0, line_gap, line_heights)
        }
        AlignContent::SpaceAround => {
            let line_gap = base_gap + free_space / count as f32;
            (free_space / (count as f32 * 2.0), line_gap, line_heights)
        }
        AlignContent::SpaceEvenly => {
            let line_gap = free_space / (count + 1) as f32;
            (line_gap, base_gap + line_gap, line_heights)
        }
        AlignContent::FlexStart => (0.0, base_gap, line_heights),
    }
}

fn flex_column_slot_width(spec: &FlexItemSpec<'_>, content_width: f32) -> f32 {
    spec.style
        .specified_width
        .map(|width| width + spec.style.margin_left + spec.style.margin_right)
        .unwrap_or(content_width)
}

fn flex_gap_for_justify_content(
    base_gap: f32,
    justify_content: JustifyContent,
    available_main: f32,
    items_main: f32,
    count: usize,
    total_grow: f32,
) -> f32 {
    if total_grow > 0.0 || count == 0 {
        return base_gap;
    }

    let free_space =
        (available_main - items_main - base_gap * count.saturating_sub(1) as f32).max(0.0);

    match justify_content {
        JustifyContent::SpaceBetween if count > 1 => base_gap + free_space / (count - 1) as f32,
        JustifyContent::SpaceAround => base_gap + free_space / count as f32,
        JustifyContent::SpaceEvenly => base_gap + free_space / (count + 1) as f32,
        _ => base_gap,
    }
}

fn flex_offset_for_justify_content(
    justify_content: JustifyContent,
    available_main: f32,
    items_main: f32,
    base_gap: f32,
    gap: f32,
    count: usize,
) -> f32 {
    let total_main = items_main + gap * count.saturating_sub(1) as f32;
    let free_space = (available_main - total_main).max(0.0);
    let distributable_space =
        (available_main - items_main - base_gap * count.saturating_sub(1) as f32).max(0.0);

    match justify_content {
        JustifyContent::FlexStart | JustifyContent::SpaceBetween => 0.0,
        JustifyContent::Center => free_space / 2.0,
        JustifyContent::FlexEnd => free_space,
        JustifyContent::SpaceAround => distributable_space / (count as f32 * 2.0),
        JustifyContent::SpaceEvenly => distributable_space / (count + 1) as f32,
    }
}

fn layout_flex_item(
    spec: &FlexItemSpec<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    x: f32,
    y: f32,
    available_width: f32,
    flex_direction: FlexDirection,
    inherited_style: &ComputedStyle,
    absolute_containing_block: AbsoluteContainingBlock,
    has_positioned_ancestor: bool,
) -> (LayoutNode, f32) {
    match &spec.source {
        FlexItemSource::Element(element) => layout_block_child(
            *element,
            prepared,
            style_model,
            viewport,
            x,
            y,
            available_width,
            inherited_style,
            absolute_containing_block,
            has_positioned_ancestor,
        ),
        FlexItemSource::Text(text) => {
            build_text_flex_item(text, &spec.style, x, y, available_width, flex_direction)
        }
    }
}

fn build_text_flex_item(
    text: &str,
    style: &ComputedStyle,
    x: f32,
    y: f32,
    available_width: f32,
    flex_direction: FlexDirection,
) -> (LayoutNode, f32) {
    let fragment = InlineFragment::Text {
        name: "#text".to_string(),
        text: text.to_string(),
        style: style.clone(),
    };
    let inline_width = if flex_direction == FlexDirection::Column {
        available_width.max(0.0)
    } else {
        available_width
            .max(measure_text_width(text, style.font_size))
            .max(1.0)
    };
    let (children, inner_height) = layout_inline_fragments(&[fragment], x, y, inline_width);
    let width = children.iter().map(|child| child.width).fold(0.0, f32::max);
    let height = inner_height.max(style.line_height);
    let outer_height = style.margin_top + height + style.margin_bottom;

    (
        apply_relative_position_offset(LayoutNode {
            kind: LayoutNodeKind::Block,
            name: "#text".to_string(),
            repeat_on_page_break: false,
            repeat_at_page_end: false,
            text: None,
            asset_url: None,
            table_cell_rowspan: 1,
            x: x + style.margin_left,
            y: y + style.margin_top,
            width,
            height,
            style: style.clone(),
            children,
        }),
        outer_height,
    )
}

fn align_flex_row_item(
    mut node: LayoutNode,
    outer_height: f32,
    row_height: f32,
    align_items: AlignItems,
) -> LayoutNode {
    if align_items == AlignItems::Stretch && node.style.specified_height.is_none() {
        let stretched_height =
            (row_height - node.style.margin_top - node.style.margin_bottom).max(node.height);
        node.height = stretched_height;
    }
    let delta_y = match align_items {
        AlignItems::Stretch | AlignItems::FlexStart => 0.0,
        AlignItems::Center => ((row_height - outer_height) / 2.0).max(0.0),
        AlignItems::FlexEnd => (row_height - outer_height).max(0.0),
    };
    shift_layout_node(&mut node, 0.0, delta_y);
    node
}

fn aligned_cross_axis_x(
    align_items: AlignItems,
    content_x: f32,
    content_width: f32,
    item_outer_width: f32,
) -> f32 {
    match align_items {
        AlignItems::Stretch | AlignItems::FlexStart => content_x,
        AlignItems::Center => content_x + ((content_width - item_outer_width) / 2.0).max(0.0),
        AlignItems::FlexEnd => content_x + (content_width - item_outer_width).max(0.0),
    }
}

fn resolved_align_items(style: &ComputedStyle, container_align: AlignItems) -> AlignItems {
    style.align_self.unwrap_or(container_align)
}

fn stretch_flex_column_item(node: &mut LayoutNode, content_width: f32, align_items: AlignItems) {
    if align_items != AlignItems::Stretch || node.style.specified_width.is_some() {
        return;
    }

    let stretched_width =
        (content_width - node.style.margin_left - node.style.margin_right).max(node.width);
    node.width = stretched_width;
}

fn outer_width_for_node(node: &LayoutNode) -> f32 {
    node.style.margin_left + node.width + node.style.margin_right
}

fn shift_layout_node(node: &mut LayoutNode, delta_x: f32, delta_y: f32) {
    node.x += delta_x;
    node.y += delta_y;

    for child in &mut node.children {
        shift_layout_node(child, delta_x, delta_y);
    }
}

fn apply_relative_position_offset(mut node: LayoutNode) -> LayoutNode {
    if node.style.position != PositionMode::Relative {
        return node;
    }

    let delta_x = if let Some(inset_left) = node.style.inset_left {
        inset_left
    } else {
        -node.style.inset_right.unwrap_or(0.0)
    };
    let delta_y = if let Some(inset_top) = node.style.inset_top {
        inset_top
    } else {
        -node.style.inset_bottom.unwrap_or(0.0)
    };

    if delta_x != 0.0 || delta_y != 0.0 {
        shift_layout_node(&mut node, delta_x, delta_y);
    }

    node
}

fn layout_fixed_child(
    element: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    inherited_style: &ComputedStyle,
    absolute_containing_block: AbsoluteContainingBlock,
    has_positioned_ancestor: bool,
) -> LayoutNode {
    let style = compute_style(element, style_model, inherited_style);
    let available_width = resolved_fixed_available_width(&style, viewport);
    let x = viewport.margin + style.inset_left.unwrap_or(0.0) - style.margin_left;
    let y = viewport.margin + style.inset_top.unwrap_or(0.0) - style.margin_top;
    let (mut node, _) = layout_block_child(
        element,
        prepared,
        style_model,
        viewport,
        x,
        y,
        available_width,
        inherited_style,
        absolute_containing_block,
        has_positioned_ancestor,
    );

    if style.inset_left.is_none() {
        if let Some(inset_right) = style.inset_right {
            let desired_x = viewport.page_width
                - viewport.margin
                - inset_right
                - node.width
                - node.style.margin_right;
            let delta_x = desired_x - node.x;
            shift_layout_node(&mut node, delta_x, 0.0);
        }
    }

    if style.inset_top.is_none() {
        if let Some(inset_bottom) = style.inset_bottom {
            let desired_y = viewport.page_height
                - viewport.margin
                - inset_bottom
                - node.height
                - node.style.margin_bottom;
            let delta_y = desired_y - node.y;
            shift_layout_node(&mut node, 0.0, delta_y);
        }
    }

    node
}

fn layout_absolute_child(
    element: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    inherited_style: &ComputedStyle,
    container_x: f32,
    container_y: f32,
    container_width: f32,
    container_height: f32,
    absolute_containing_block: AbsoluteContainingBlock,
    has_positioned_ancestor: bool,
) -> LayoutNode {
    let style = compute_style(element, style_model, inherited_style);
    let available_width = resolved_absolute_available_width(&style, container_width);
    let x = container_x + style.inset_left.unwrap_or(0.0) - style.margin_left;
    let y = container_y + style.inset_top.unwrap_or(0.0) - style.margin_top;
    let (mut node, _) = layout_block_child(
        element,
        prepared,
        style_model,
        viewport,
        x,
        y,
        available_width,
        inherited_style,
        absolute_containing_block,
        has_positioned_ancestor,
    );

    if style.inset_left.is_none() {
        if let Some(inset_right) = style.inset_right {
            let desired_x =
                container_x + container_width - inset_right - node.width - node.style.margin_right;
            let delta_x = desired_x - node.x;
            shift_layout_node(&mut node, delta_x, 0.0);
        }
    }

    if style.inset_top.is_none() {
        if let Some(inset_bottom) = style.inset_bottom {
            let desired_y = container_y + container_height
                - inset_bottom
                - node.height
                - node.style.margin_bottom;
            let delta_y = desired_y - node.y;
            shift_layout_node(&mut node, 0.0, delta_y);
        }
    }

    node
}

fn layout_positioned_children(
    positioned_children: &[PositionedElement<'_>],
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    inherited_style: &ComputedStyle,
    container_x: f32,
    container_y: f32,
    container_width: f32,
    container_height: f32,
    absolute_containing_block: AbsoluteContainingBlock,
    has_positioned_ancestor: bool,
) -> Vec<LayoutNode> {
    let mut nodes = Vec::new();

    for positioned_child in positioned_children {
        nodes.push(match positioned_child {
            PositionedElement::Fixed(element) => layout_fixed_child(
                *element,
                prepared,
                style_model,
                viewport,
                inherited_style,
                absolute_containing_block,
                has_positioned_ancestor,
            ),
            PositionedElement::Absolute(element) => layout_absolute_child(
                *element,
                prepared,
                style_model,
                viewport,
                inherited_style,
                container_x,
                container_y,
                container_width,
                container_height,
                absolute_containing_block,
                has_positioned_ancestor,
            ),
        });
    }

    nodes
}

fn reposition_for_pagination(
    child_element: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    content_x: f32,
    cursor_y: f32,
    content_width: f32,
    inherited_style: &ComputedStyle,
    child_style: &ComputedStyle,
    child_node: LayoutNode,
    outer_height: f32,
    absolute_containing_block: AbsoluteContainingBlock,
    has_positioned_ancestor: bool,
) -> (LayoutNode, f32) {
    if !should_keep_together(child_element, child_style, &child_node) {
        return (child_node, outer_height);
    }

    if outer_height <= 0.0 || outer_height > viewport.content_height() {
        return (child_node, outer_height);
    }

    if !crosses_page_boundary(cursor_y, outer_height, viewport) {
        return (child_node, outer_height);
    }

    let moved_y = next_page_content_top(cursor_y, viewport);
    if moved_y <= cursor_y {
        return (child_node, outer_height);
    }

    layout_block_child(
        child_element,
        prepared,
        style_model,
        viewport,
        content_x,
        moved_y,
        content_width,
        inherited_style,
        absolute_containing_block,
        has_positioned_ancestor,
    )
}

fn should_keep_together(
    child_element: ElementRef<'_>,
    child_style: &ComputedStyle,
    child_node: &LayoutNode,
) -> bool {
    child_style.break_inside == BreakInside::Avoid
        || child_node.kind == LayoutNodeKind::Image
        || child_style.display == DisplayMode::Flex
        || is_table_element(child_element.value().name())
        || is_inline_content_block(child_node)
        || is_simple_flow_container(child_node)
}

fn is_inline_content_block(node: &LayoutNode) -> bool {
    node.kind == LayoutNodeKind::Block && node.children.iter().all(is_inline_content_descendant)
}

fn is_inline_content_descendant(node: &LayoutNode) -> bool {
    match node.kind {
        LayoutNodeKind::Text | LayoutNodeKind::Image => true,
        LayoutNodeKind::Block | LayoutNodeKind::Inline => {
            node.children.iter().all(is_inline_content_descendant)
        }
        LayoutNodeKind::Document => false,
    }
}

fn is_simple_flow_container(node: &LayoutNode) -> bool {
    node.kind == LayoutNodeKind::Block
        && node.children.len() > 1
        && node.children.iter().all(is_simple_flow_child)
}

fn is_simple_flow_child(node: &LayoutNode) -> bool {
    matches!(node.kind, LayoutNodeKind::Block | LayoutNodeKind::Image)
        && node.style.position != PositionMode::Fixed
        && node.style.position != PositionMode::Absolute
}

fn layout_block_child(
    element: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    x: f32,
    y: f32,
    available_width: f32,
    inherited_style: &ComputedStyle,
    absolute_containing_block: AbsoluteContainingBlock,
    has_positioned_ancestor: bool,
) -> (LayoutNode, f32) {
    if is_replaced_graphic_element(element.value().name()) {
        layout_graphic_element(
            element,
            prepared,
            style_model,
            viewport,
            x,
            y,
            available_width,
            inherited_style,
            absolute_containing_block,
            has_positioned_ancestor,
        )
    } else if is_table_element(element.value().name()) {
        layout_table_element(
            element,
            prepared,
            style_model,
            viewport,
            x,
            y,
            available_width,
            inherited_style,
            absolute_containing_block,
            has_positioned_ancestor,
        )
    } else {
        layout_element(
            element,
            prepared,
            style_model,
            viewport,
            x,
            y,
            available_width,
            inherited_style,
            absolute_containing_block,
            has_positioned_ancestor,
        )
    }
}

fn apply_break_before(cursor_y: f32, style: &ComputedStyle, viewport: LayoutViewport) -> f32 {
    if style.break_before != PageBreak::Always {
        return cursor_y;
    }

    let page_top = current_page_content_top(cursor_y, viewport);
    if cursor_y <= page_top {
        cursor_y
    } else {
        next_page_content_top(cursor_y, viewport)
    }
}

fn apply_break_after(cursor_y: f32, style: &ComputedStyle, viewport: LayoutViewport) -> f32 {
    if style.break_after != PageBreak::Always {
        return cursor_y;
    }

    next_page_content_top(cursor_y, viewport)
}

fn current_page_content_top(y: f32, viewport: LayoutViewport) -> f32 {
    let content_height = viewport.content_height().max(1.0);
    let relative = (y - viewport.margin).max(0.0);
    viewport.margin + (relative / content_height).floor() * content_height
}

fn next_page_content_top(y: f32, viewport: LayoutViewport) -> f32 {
    current_page_content_top(y, viewport) + viewport.content_height().max(1.0)
}

fn current_page_content_end(y: f32, viewport: LayoutViewport) -> f32 {
    current_page_content_top(y, viewport) + viewport.content_height().max(1.0)
}

fn crosses_page_boundary(start_y: f32, outer_height: f32, viewport: LayoutViewport) -> bool {
    start_y + outer_height > current_page_content_end(start_y, viewport)
}

fn collect_inline_fragments(
    node: NodeRef<'_, Node>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    inherited_style: &ComputedStyle,
    fragments: &mut Vec<InlineFragment>,
) {
    match node.value() {
        Node::Text(text) => collect_text_fragment(
            fragments,
            "#text",
            text.as_ref(),
            inherited_style,
            DisplayMode::Inline,
        ),
        Node::Element(_) => {
            let element = ElementRef::wrap(node).unwrap();
            let style = compute_style(element, style_model, inherited_style);
            if style.position == PositionMode::Fixed || style.position == PositionMode::Absolute {
                return;
            }
            match style.display {
                DisplayMode::None => {}
                DisplayMode::Inline => {
                    if is_replaced_graphic_element(element.value().name()) {
                        collect_graphic_fragment(element, prepared, &style, fragments);
                        return;
                    }
                    for child in node.children() {
                        collect_inline_fragments(child, prepared, style_model, &style, fragments);
                    }
                }
                DisplayMode::Block | DisplayMode::Flex | DisplayMode::Grid => {}
            }
        }
        _ => {}
    }
}

fn collect_text_fragment(
    fragments: &mut Vec<InlineFragment>,
    name: &str,
    text: &str,
    style: &ComputedStyle,
    display: DisplayMode,
) {
    if display == DisplayMode::None {
        return;
    }

    let collapsed = collapse_whitespace(text);
    if collapsed.is_empty() {
        return;
    }

    fragments.push(InlineFragment::Text {
        name: name.to_string(),
        text: collapsed,
        style: style.clone(),
    });
}

fn collect_graphic_fragment(
    element: ElementRef<'_>,
    prepared: &PreparedDocument,
    style: &ComputedStyle,
    fragments: &mut Vec<InlineFragment>,
) {
    let Some(image) = find_prepared_image(prepared, graphic_lookup_key(element).as_str()) else {
        return;
    };
    let (width, height) = resolve_image_dimensions(element, style, image, f32::MAX);

    fragments.push(InlineFragment::Image {
        name: element.value().name().to_string(),
        asset_url: image.resolved_url.clone(),
        width,
        height,
        style: style.clone(),
    });
}

fn flush_inline_fragments(
    inline_fragments: &mut Vec<InlineFragment>,
    x: f32,
    y: f32,
    width: f32,
    children: &mut Vec<LayoutNode>,
    cursor_y: &mut f32,
) {
    if inline_fragments.is_empty() {
        return;
    }

    let (inline_nodes, inline_height) = layout_inline_fragments(inline_fragments, x, y, width);
    children.extend(inline_nodes);
    *cursor_y += inline_height;
    inline_fragments.clear();
}

fn layout_inline_fragments(
    fragments: &[InlineFragment],
    x: f32,
    y: f32,
    width: f32,
) -> (Vec<LayoutNode>, f32) {
    let mut nodes = Vec::new();
    let mut line_x = x;
    let mut line_y = y;
    let mut line_height: f32 = 0.0;
    let mut used_any = false;
    let mut needs_space = false;

    for fragment in fragments {
        match fragment {
            InlineFragment::Text { name, text, style } => {
                for word in text.split_whitespace() {
                    if word.is_empty() {
                        continue;
                    }

                    let word_width = measure_text_width(word, style.font_size);
                    let space_width = if needs_space {
                        style.font_size * 0.33
                    } else {
                        0.0
                    };

                    if needs_space && (line_x + space_width + word_width) > (x + width) {
                        line_y += line_height.max(style.line_height);
                        line_x = x;
                        line_height = 0.0;
                        needs_space = false;
                    }

                    if needs_space {
                        line_x += space_width;
                    }

                    for chunk in wrap_word(word, width, style.font_size) {
                        let chunk_width = measure_text_width(&chunk, style.font_size);
                        if line_x > x && (line_x + chunk_width) > (x + width) {
                            line_y += line_height.max(style.line_height);
                            line_x = x;
                            line_height = 0.0;
                        }

                        nodes.push(LayoutNode {
                            kind: LayoutNodeKind::Text,
                            name: name.clone(),
                            repeat_on_page_break: false,
                            repeat_at_page_end: false,
                            text: Some(chunk.clone()),
                            asset_url: None,
                            table_cell_rowspan: 1,
                            x: line_x,
                            y: line_y,
                            width: chunk_width,
                            height: style.line_height,
                            style: style.clone(),
                            children: Vec::new(),
                        });

                        used_any = true;
                        line_height = line_height.max(style.line_height);
                        line_x += chunk_width;
                    }

                    needs_space = true;
                }
            }
            InlineFragment::Image {
                name,
                asset_url,
                width: image_width,
                height: image_height,
                style,
            } => {
                let mut image_width = *image_width;
                let mut image_height = *image_height;
                if width > 0.0 && image_width > width {
                    let scale = width / image_width;
                    image_width *= scale;
                    image_height *= scale;
                }

                if line_x > x && (line_x + image_width) > (x + width) {
                    line_y += line_height.max(style.line_height);
                    line_x = x;
                    line_height = 0.0;
                }

                nodes.push(LayoutNode {
                    kind: LayoutNodeKind::Image,
                    name: name.clone(),
                    repeat_on_page_break: false,
                    repeat_at_page_end: false,
                    text: None,
                    asset_url: Some(asset_url.clone()),
                    table_cell_rowspan: 1,
                    x: line_x,
                    y: line_y,
                    width: image_width,
                    height: image_height,
                    style: style.clone(),
                    children: Vec::new(),
                });

                used_any = true;
                line_height = line_height.max(image_height);
                line_x += image_width;
                needs_space = false;
            }
        }
    }

    let total_height = if used_any {
        line_height.max(1.0) + (line_y - y)
    } else {
        0.0
    };
    (nodes, total_height)
}

fn layout_graphic_element(
    element: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    _viewport: LayoutViewport,
    x: f32,
    y: f32,
    available_width: f32,
    inherited_style: &ComputedStyle,
    _absolute_containing_block: AbsoluteContainingBlock,
    _has_positioned_ancestor: bool,
) -> (LayoutNode, f32) {
    let style = compute_style(element, style_model, inherited_style);
    let border_x = x + style.margin_left;
    let border_y = y + style.margin_top;
    let border_width = resolved_border_width(&style, available_width);
    let content_width = (border_width - style.padding_left - style.padding_right).max(0.0);
    let lookup_key = graphic_lookup_key(element);
    let image = find_prepared_image(prepared, &lookup_key);
    let (image_width, image_height, asset_url) = match image {
        Some(image) => {
            let (width, height) = resolve_image_dimensions(element, &style, image, content_width);
            (width, height, Some(image.resolved_url.clone()))
        }
        None => (0.0, 0.0, None),
    };
    let border_height = style.padding_top + image_height + style.padding_bottom;
    let outer_height = style.margin_top + border_height + style.margin_bottom;

    (
        apply_relative_position_offset(LayoutNode {
            kind: LayoutNodeKind::Image,
            name: element.value().name().to_string(),
            repeat_on_page_break: false,
            repeat_at_page_end: false,
            text: None,
            asset_url,
            table_cell_rowspan: 1,
            x: border_x + style.padding_left,
            y: border_y + style.padding_top,
            width: image_width,
            height: image_height,
            style,
            children: Vec::new(),
        }),
        outer_height,
    )
}

fn layout_table_element(
    element: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    x: f32,
    y: f32,
    available_width: f32,
    inherited_style: &ComputedStyle,
    inherited_absolute_containing_block: AbsoluteContainingBlock,
    inherited_has_positioned_ancestor: bool,
) -> (LayoutNode, f32) {
    let mut style = compute_style(element, style_model, inherited_style);
    let border_x = x + style.margin_left;
    let border_y = y + style.margin_top;
    let border_width = resolved_border_width(&style, available_width);
    let content_x = border_x + style.padding_left;
    let content_y = border_y + style.padding_top;
    let content_width = (border_width - style.padding_left - style.padding_right).max(0.0);
    let current_has_positioned_ancestor = if style.position == PositionMode::Static {
        inherited_has_positioned_ancestor
    } else {
        true
    };
    let current_absolute_containing_block = if current_has_positioned_ancestor {
        if style.position == PositionMode::Static {
            inherited_absolute_containing_block
        } else {
            AbsoluteContainingBlock {
                x: content_x,
                y: content_y,
                width: content_width,
                height: style
                    .specified_height
                    .unwrap_or(0.0)
                    .max(viewport.content_height()),
            }
        }
    } else {
        AbsoluteContainingBlock {
            x: content_x,
            y: content_y,
            width: content_width,
            height: style
                .specified_height
                .unwrap_or(0.0)
                .max(viewport.content_height()),
        }
    };
    let rows = collect_table_rows(element);
    let placements = build_table_cell_placements(&rows);
    let column_count = placements
        .iter()
        .map(|placement| placement.column_index + placement.colspan)
        .max()
        .unwrap_or(0)
        .max(1);
    let mut row_styles = rows
        .iter()
        .map(|row| compute_style(row.element, style_model, &style))
        .collect::<Vec<_>>();
    let column_widths = resolve_table_column_widths(
        &placements,
        prepared,
        style_model,
        &row_styles,
        column_count,
        content_width,
    );
    let column_offsets = build_column_offsets(&column_widths);
    let total_column_width = column_widths.iter().sum::<f32>().max(0.0);
    let mut placed_cells_by_row = std::iter::repeat_with(Vec::new)
        .take(rows.len())
        .collect::<Vec<_>>();

    for placement in placements {
        let row_style = &row_styles[placement.row_index];
        let row_border_x = content_x + row_style.margin_left;
        let row_border_width =
            (content_width - row_style.margin_left - row_style.margin_right).max(0.0);
        let row_content_x = row_border_x + row_style.padding_left;
        let row_content_width =
            (row_border_width - row_style.padding_left - row_style.padding_right).max(0.0);
        let row_scale = if total_column_width > 0.0 {
            row_content_width / total_column_width
        } else {
            1.0
        };
        let cell_x = row_content_x + column_offsets[placement.column_index] * row_scale;
        let cell_width =
            table_column_span_width(&column_widths, placement.column_index, placement.colspan)
                * row_scale;
        let (cell_node, cell_outer_height) = layout_element(
            placement.element,
            prepared,
            style_model,
            viewport,
            cell_x,
            0.0,
            cell_width,
            row_style,
            current_absolute_containing_block,
            current_has_positioned_ancestor,
        );

        placed_cells_by_row[placement.row_index].push(TablePlacedCell {
            node: cell_node,
            column_index: placement.column_index,
            colspan: placement.colspan,
            outer_height: cell_outer_height,
            rowspan: placement.rowspan,
        });
    }

    let mut row_content_heights = vec![0.0f32; rows.len()];
    for (row_index, cells) in placed_cells_by_row.iter().enumerate() {
        for cell in cells {
            if cell.rowspan == 1 {
                row_content_heights[row_index] =
                    row_content_heights[row_index].max(cell.outer_height);
            }
        }
    }

    for (row_index, cells) in placed_cells_by_row.iter().enumerate() {
        for cell in cells {
            if cell.rowspan <= 1 {
                continue;
            }
            let span_end = (row_index + cell.rowspan).min(row_content_heights.len());
            let current_total = row_content_heights[row_index..span_end].iter().sum::<f32>();
            if current_total < cell.outer_height {
                row_content_heights[span_end - 1] += cell.outer_height - current_total;
            }
        }
    }

    if style.border_collapse == BorderCollapseMode::Collapse {
        collapse_table_borders(
            &mut style,
            &mut row_styles,
            &mut placed_cells_by_row,
            rows.len(),
        );
    }

    let row_outer_heights = row_styles
        .iter()
        .zip(row_content_heights.iter())
        .map(|(row_style, row_content_height)| {
            let row_height = row_style.padding_top + row_content_height + row_style.padding_bottom;
            row_style.margin_top + row_height + row_style.margin_bottom
        })
        .collect::<Vec<_>>();
    let rowspan_group_ends = build_rowspan_group_ends(&placed_cells_by_row, rows.len());
    let repeated_header_height = repeated_table_header_height(&rows, &row_outer_heights);
    let repeated_footer_height = repeated_table_footer_height(&rows, &row_outer_heights);
    let table_start_page_top = current_page_content_top(content_y, viewport);
    let mut row_cursor_y = content_y;
    let mut row_nodes = Vec::new();

    for (row_index, row) in rows.into_iter().enumerate() {
        let row_style = row_styles[row_index].clone();
        let row_content_height = row_content_heights[row_index];
        let row_height = row_style.padding_top + row_content_height + row_style.padding_bottom;
        let row_outer_height = row_outer_heights[row_index];
        let rowspan_group_end = resolve_rowspan_group_end(row_index, &rowspan_group_ends);
        let rowspan_group_height = row_outer_heights[row_index..rowspan_group_end]
            .iter()
            .sum::<f32>();
        let available_group_height_on_next_page = available_table_group_height_on_next_page(
            row.repeat_on_page_break,
            row.repeat_at_page_end,
            row_cursor_y,
            table_start_page_top,
            repeated_header_height,
            repeated_footer_height,
            viewport,
        );
        let effective_row_cursor_y = if row.repeat_on_page_break {
            row_cursor_y
        } else {
            continuation_table_body_top(
                row_cursor_y,
                table_start_page_top,
                repeated_header_height,
                viewport,
            )
        };
        let row_origin_y = if rowspan_group_height > 0.0
            && rowspan_group_height <= available_group_height_on_next_page
            && row_crosses_table_page_boundary(
                effective_row_cursor_y,
                rowspan_group_height,
                row.repeat_at_page_end,
                table_start_page_top,
                repeated_footer_height,
                viewport,
            ) {
            next_row_page_origin(
                effective_row_cursor_y,
                row.repeat_at_page_end,
                table_start_page_top,
                repeated_header_height,
                viewport,
            )
        } else {
            effective_row_cursor_y
        };
        let row_border_x = content_x + row_style.margin_left;
        let row_border_y = row_origin_y + row_style.margin_top;
        let row_border_width =
            (content_width - row_style.margin_left - row_style.margin_right).max(0.0);
        let row_content_y = row_border_y + row_style.padding_top;
        let mut cell_nodes = Vec::new();

        for mut cell in std::mem::take(&mut placed_cells_by_row[row_index]) {
            if cell.rowspan > 1 {
                let span_end = (row_index + cell.rowspan).min(row_outer_heights.len());
                let span_outer_height = row_outer_heights[row_index..span_end].iter().sum::<f32>();
                let span_border_height = (span_outer_height
                    - cell.node.style.margin_top
                    - cell.node.style.margin_bottom)
                    .max(cell.node.height);
                cell.node.height = span_border_height;
            }
            shift_layout_node(&mut cell.node, 0.0, row_content_y);
            cell.node.table_cell_rowspan = cell.rowspan;
            cell_nodes.push(cell.node);
        }

        row_nodes.push(apply_relative_position_offset(LayoutNode {
            kind: LayoutNodeKind::Block,
            name: row.element.value().name().to_string(),
            repeat_on_page_break: row.repeat_on_page_break,
            repeat_at_page_end: row.repeat_at_page_end,
            text: None,
            asset_url: None,
            table_cell_rowspan: 1,
            x: row_border_x,
            y: row_border_y,
            width: row_border_width,
            height: row_height,
            style: row_style,
            children: cell_nodes,
        }));

        row_cursor_y = row_origin_y + row_outer_height;
    }

    let content_height = (row_cursor_y - content_y).max(0.0);
    let border_height = style.padding_top + content_height + style.padding_bottom;
    let outer_height = style.margin_top + border_height + style.margin_bottom;

    (
        apply_relative_position_offset(LayoutNode {
            kind: LayoutNodeKind::Block,
            name: element.value().name().to_string(),
            repeat_on_page_break: false,
            repeat_at_page_end: false,
            text: None,
            asset_url: None,
            table_cell_rowspan: 1,
            x: border_x,
            y: border_y,
            width: border_width,
            height: border_height,
            style,
            children: row_nodes,
        }),
        outer_height,
    )
}

fn is_replaced_graphic_element(tag: &str) -> bool {
    matches!(tag, "img" | "svg")
}

fn is_table_element(tag: &str) -> bool {
    tag == "table"
}

fn graphic_lookup_key(element: ElementRef<'_>) -> String {
    match element.value().name() {
        "img" => element.value().attr("src").unwrap_or_default().to_string(),
        "svg" => element.html(),
        _ => String::new(),
    }
}

fn find_prepared_image<'a>(prepared: &'a PreparedDocument, src: &str) -> Option<&'a PreparedImage> {
    prepared
        .images
        .iter()
        .find(|image| image.source == src || image.resolved_url == src)
}

fn collect_table_rows(table: ElementRef<'_>) -> Vec<TableRowSpec<'_>> {
    let mut header_rows = Vec::new();
    let mut body_rows = Vec::new();
    let mut footer_rows = Vec::new();

    for child in table.children() {
        let Some(element) = ElementRef::wrap(child) else {
            continue;
        };

        match element.value().name() {
            "tr" => body_rows.push(TableRowSpec {
                element,
                repeat_on_page_break: false,
                repeat_at_page_end: false,
            }),
            "thead" | "tbody" | "tfoot" => {
                let repeat_on_page_break = element.value().name() == "thead";
                let repeat_at_page_end = element.value().name() == "tfoot";
                for row_child in element.children() {
                    let Some(row) = ElementRef::wrap(row_child) else {
                        continue;
                    };
                    if row.value().name() == "tr" {
                        let spec = TableRowSpec {
                            element: row,
                            repeat_on_page_break,
                            repeat_at_page_end,
                        };
                        if repeat_on_page_break {
                            header_rows.push(spec);
                        } else if repeat_at_page_end {
                            footer_rows.push(spec);
                        } else {
                            body_rows.push(spec);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    header_rows.extend(body_rows);
    header_rows.extend(footer_rows);
    header_rows
}

fn collect_table_cells(row: ElementRef<'_>) -> Vec<ElementRef<'_>> {
    row.children()
        .filter_map(ElementRef::wrap)
        .filter(|cell| matches!(cell.value().name(), "td" | "th"))
        .collect()
}

fn build_table_cell_placements<'a>(rows: &[TableRowSpec<'a>]) -> Vec<TableCellPlacement<'a>> {
    let mut placements = Vec::new();
    let mut active_rowspans = Vec::<usize>::new();

    for (row_index, row) in rows.iter().enumerate() {
        let mut column_index = 0usize;
        let mut new_rowspans = Vec::new();

        for cell in collect_table_cells(row.element) {
            while column_index < active_rowspans.len() && active_rowspans[column_index] > 0 {
                column_index += 1;
            }

            let colspan = table_cell_colspan(cell);
            let rowspan = table_cell_rowspan(cell);
            let span_end = column_index + colspan;
            if active_rowspans.len() < span_end {
                active_rowspans.resize(span_end, 0);
            }

            placements.push(TableCellPlacement {
                element: cell,
                row_index,
                column_index,
                colspan,
                rowspan,
            });
            new_rowspans.push((column_index, colspan, rowspan));
            column_index = span_end;
        }

        for span in &mut active_rowspans {
            if *span > 0 {
                *span -= 1;
            }
        }

        for (start, colspan, rowspan) in new_rowspans {
            if rowspan <= 1 {
                continue;
            }
            for column in start..start + colspan {
                active_rowspans[column] = active_rowspans[column].max(rowspan - 1);
            }
        }
    }

    placements
}

fn collapse_table_borders(
    table_style: &mut ComputedStyle,
    row_styles: &mut [ComputedStyle],
    placed_cells_by_row: &mut [Vec<TablePlacedCell>],
    row_count: usize,
) {
    let has_cells = placed_cells_by_row.iter().any(|row| !row.is_empty());
    if !has_cells {
        return;
    }

    let column_count = placed_cells_by_row
        .iter()
        .flat_map(|row| row.iter())
        .map(|cell| cell.column_index + cell.colspan)
        .max()
        .unwrap_or(0)
        .max(1);
    let original_row_styles = row_styles.to_vec();

    for row_style in row_styles {
        clear_all_borders(row_style);
    }

    merge_internal_collapsed_vertical_borders(placed_cells_by_row);
    merge_internal_collapsed_horizontal_borders(placed_cells_by_row, &original_row_styles);

    for (row_index, row) in placed_cells_by_row.iter_mut().enumerate() {
        for cell in row {
            if cell.column_index + cell.colspan < column_count {
                clear_right_border(&mut cell.node.style);
            }
            if row_index + cell.rowspan < row_count {
                clear_bottom_border(&mut cell.node.style);
            }
        }
    }

    merge_outer_collapsed_borders(
        table_style,
        &original_row_styles,
        placed_cells_by_row,
        row_count,
        column_count,
    );
    clear_all_borders(table_style);
}

fn merge_internal_collapsed_vertical_borders(placed_cells_by_row: &mut [Vec<TablePlacedCell>]) {
    let descriptors = table_cell_descriptors(placed_cells_by_row);

    for descriptor in &descriptors {
        let mut merged_width = placed_cells_by_row[descriptor.row_index][descriptor.cell_index]
            .node
            .style
            .border_left_width;
        let mut merged_color = placed_cells_by_row[descriptor.row_index][descriptor.cell_index]
            .node
            .style
            .border_left_color;

        if descriptor.column_index > 0 {
            for neighbor in &descriptors {
                if neighbor.column_index + neighbor.colspan != descriptor.column_index {
                    continue;
                }
                if !row_ranges_overlap(
                    descriptor.row_index,
                    descriptor.row_index + descriptor.rowspan,
                    neighbor.row_index,
                    neighbor.row_index + neighbor.rowspan,
                ) {
                    continue;
                }

                let neighbor_style = &placed_cells_by_row[neighbor.row_index][neighbor.cell_index]
                    .node
                    .style;
                (merged_width, merged_color) = stronger_border(
                    merged_width,
                    merged_color,
                    neighbor_style.border_right_width,
                    neighbor_style.border_right_color,
                );
            }
        }

        let style = &mut placed_cells_by_row[descriptor.row_index][descriptor.cell_index]
            .node
            .style;
        style.border_left_width = merged_width;
        style.border_left_color = merged_color;
    }
}

fn merge_internal_collapsed_horizontal_borders(
    placed_cells_by_row: &mut [Vec<TablePlacedCell>],
    row_styles: &[ComputedStyle],
) {
    let descriptors = table_cell_descriptors(placed_cells_by_row);

    for descriptor in &descriptors {
        let mut merged_width = placed_cells_by_row[descriptor.row_index][descriptor.cell_index]
            .node
            .style
            .border_top_width;
        let mut merged_color = placed_cells_by_row[descriptor.row_index][descriptor.cell_index]
            .node
            .style
            .border_top_color;
        let row_style = &row_styles[descriptor.row_index];
        (merged_width, merged_color) = stronger_border(
            merged_width,
            merged_color,
            row_style.border_top_width,
            row_style.border_top_color,
        );

        if descriptor.row_index > 0 {
            let previous_row_style = &row_styles[descriptor.row_index - 1];
            (merged_width, merged_color) = stronger_border(
                merged_width,
                merged_color,
                previous_row_style.border_bottom_width,
                previous_row_style.border_bottom_color,
            );
            for neighbor in &descriptors {
                if neighbor.row_index + neighbor.rowspan != descriptor.row_index {
                    continue;
                }
                if !column_ranges_overlap(
                    descriptor.column_index,
                    descriptor.column_index + descriptor.colspan,
                    neighbor.column_index,
                    neighbor.column_index + neighbor.colspan,
                ) {
                    continue;
                }

                let neighbor_style = &placed_cells_by_row[neighbor.row_index][neighbor.cell_index]
                    .node
                    .style;
                (merged_width, merged_color) = stronger_border(
                    merged_width,
                    merged_color,
                    neighbor_style.border_bottom_width,
                    neighbor_style.border_bottom_color,
                );
            }
        }

        let style = &mut placed_cells_by_row[descriptor.row_index][descriptor.cell_index]
            .node
            .style;
        style.border_top_width = merged_width;
        style.border_top_color = merged_color;
    }
}

fn merge_outer_collapsed_borders(
    table_style: &ComputedStyle,
    row_styles: &[ComputedStyle],
    placed_cells_by_row: &mut [Vec<TablePlacedCell>],
    row_count: usize,
    column_count: usize,
) {
    for (row_index, row) in placed_cells_by_row.iter_mut().enumerate() {
        for cell in row {
            if cell.column_index == 0 {
                let (width, color) = stronger_border(
                    cell.node.style.border_left_width,
                    cell.node.style.border_left_color,
                    table_style.border_left_width,
                    table_style.border_left_color,
                );
                cell.node.style.border_left_width = width;
                cell.node.style.border_left_color = color;
            }
            if row_index == 0 {
                let (width, color) = stronger_border(
                    cell.node.style.border_top_width,
                    cell.node.style.border_top_color,
                    table_style.border_top_width,
                    table_style.border_top_color,
                );
                let (width, color) = stronger_border(
                    width,
                    color,
                    row_styles[row_index].border_top_width,
                    row_styles[row_index].border_top_color,
                );
                cell.node.style.border_top_width = width;
                cell.node.style.border_top_color = color;
            }
            if cell.column_index + cell.colspan >= column_count {
                let (width, color) = stronger_border(
                    cell.node.style.border_right_width,
                    cell.node.style.border_right_color,
                    table_style.border_right_width,
                    table_style.border_right_color,
                );
                cell.node.style.border_right_width = width;
                cell.node.style.border_right_color = color;
            }
            if row_index + cell.rowspan >= row_count {
                let (width, color) = stronger_border(
                    cell.node.style.border_bottom_width,
                    cell.node.style.border_bottom_color,
                    table_style.border_bottom_width,
                    table_style.border_bottom_color,
                );
                let (width, color) = stronger_border(
                    width,
                    color,
                    row_styles[row_index].border_bottom_width,
                    row_styles[row_index].border_bottom_color,
                );
                cell.node.style.border_bottom_width = width;
                cell.node.style.border_bottom_color = color;
            }
        }
    }
}

fn stronger_border(
    width_a: f32,
    color_a: Option<Color>,
    width_b: f32,
    color_b: Option<Color>,
) -> (f32, Option<Color>) {
    if width_b > width_a {
        (width_b, color_b.or(color_a))
    } else if width_a > width_b {
        (width_a, color_a.or(color_b))
    } else if width_a > 0.0 {
        (width_a, color_a.or(color_b))
    } else {
        (0.0, color_a.or(color_b))
    }
}

fn table_cell_descriptors(
    placed_cells_by_row: &[Vec<TablePlacedCell>],
) -> Vec<TableCellDescriptor> {
    let mut descriptors = Vec::new();

    for (row_index, row) in placed_cells_by_row.iter().enumerate() {
        for (cell_index, cell) in row.iter().enumerate() {
            descriptors.push(TableCellDescriptor {
                row_index,
                cell_index,
                column_index: cell.column_index,
                colspan: cell.colspan,
                rowspan: cell.rowspan,
            });
        }
    }

    descriptors
}

fn row_ranges_overlap(start_a: usize, end_a: usize, start_b: usize, end_b: usize) -> bool {
    start_a < end_b && start_b < end_a
}

fn column_ranges_overlap(start_a: usize, end_a: usize, start_b: usize, end_b: usize) -> bool {
    start_a < end_b && start_b < end_a
}

fn clear_all_borders(style: &mut ComputedStyle) {
    clear_top_border(style);
    clear_right_border(style);
    clear_bottom_border(style);
    clear_left_border(style);
}

fn clear_top_border(style: &mut ComputedStyle) {
    style.border_top_width = 0.0;
    style.border_top_color = None;
}

fn clear_right_border(style: &mut ComputedStyle) {
    style.border_right_width = 0.0;
    style.border_right_color = None;
}

fn clear_bottom_border(style: &mut ComputedStyle) {
    style.border_bottom_width = 0.0;
    style.border_bottom_color = None;
}

fn clear_left_border(style: &mut ComputedStyle) {
    style.border_left_width = 0.0;
    style.border_left_color = None;
}

fn build_rowspan_group_ends(
    placed_cells_by_row: &[Vec<TablePlacedCell>],
    row_count: usize,
) -> Vec<usize> {
    let mut group_ends = (0..row_count).map(|index| index + 1).collect::<Vec<_>>();
    let mut active_span_ends = Vec::<usize>::new();

    for (row_index, row) in placed_cells_by_row.iter().enumerate() {
        active_span_ends.retain(|end| *end > row_index);
        let mut row_group_end = active_span_ends
            .iter()
            .copied()
            .max()
            .unwrap_or(row_index + 1)
            .max(row_index + 1);

        for cell in row {
            let span_end = (row_index + cell.rowspan).min(row_count);
            row_group_end = row_group_end.max(span_end);
            if span_end > row_index + 1 {
                active_span_ends.push(span_end);
            }
        }

        group_ends[row_index] = row_group_end;
    }

    group_ends
}

fn resolve_rowspan_group_end(row_index: usize, group_ends: &[usize]) -> usize {
    let mut group_end = group_ends
        .get(row_index)
        .copied()
        .unwrap_or(row_index + 1)
        .max(row_index + 1);
    let mut cursor = row_index + 1;

    while cursor < group_end && cursor < group_ends.len() {
        group_end = group_end.max(group_ends[cursor]);
        cursor += 1;
    }

    group_end.min(group_ends.len().max(row_index + 1))
}

fn repeated_table_header_height(rows: &[TableRowSpec<'_>], row_outer_heights: &[f32]) -> f32 {
    rows.iter()
        .zip(row_outer_heights.iter())
        .filter(|(row, _)| row.repeat_on_page_break)
        .map(|(_, height)| *height)
        .sum()
}

fn repeated_table_footer_height(rows: &[TableRowSpec<'_>], row_outer_heights: &[f32]) -> f32 {
    rows.iter()
        .zip(row_outer_heights.iter())
        .filter(|(row, _)| row.repeat_at_page_end)
        .map(|(_, height)| *height)
        .sum()
}

fn continuation_table_body_top(
    row_cursor_y: f32,
    table_start_page_top: f32,
    repeated_header_height: f32,
    viewport: LayoutViewport,
) -> f32 {
    let page_top = current_page_content_top(row_cursor_y, viewport);
    if repeated_header_height <= 0.0 || page_top <= table_start_page_top {
        row_cursor_y
    } else {
        row_cursor_y.max(page_top + repeated_header_height)
    }
}

fn next_row_page_origin(
    row_cursor_y: f32,
    repeat_at_page_end: bool,
    table_start_page_top: f32,
    repeated_header_height: f32,
    viewport: LayoutViewport,
) -> f32 {
    let next_page_top = next_page_content_top(row_cursor_y, viewport);
    if repeat_at_page_end || repeated_header_height <= 0.0 || next_page_top <= table_start_page_top
    {
        next_page_top
    } else {
        next_page_top + repeated_header_height
    }
}

fn available_table_group_height_on_next_page(
    repeat_on_page_break: bool,
    repeat_at_page_end: bool,
    row_cursor_y: f32,
    table_start_page_top: f32,
    repeated_header_height: f32,
    repeated_footer_height: f32,
    viewport: LayoutViewport,
) -> f32 {
    let next_page_top = next_page_content_top(row_cursor_y, viewport);
    let is_continuation_page = next_page_top > table_start_page_top;
    let mut available_height = viewport.content_height().max(0.0);

    if is_continuation_page && !repeat_on_page_break {
        available_height = (available_height - repeated_header_height).max(0.0);
    }

    if is_continuation_page && !repeat_at_page_end {
        available_height = (available_height - repeated_footer_height).max(0.0);
    }

    available_height
}

fn continuation_table_body_bottom(
    row_cursor_y: f32,
    table_start_page_top: f32,
    repeated_footer_height: f32,
    viewport: LayoutViewport,
) -> f32 {
    let page_top = current_page_content_top(row_cursor_y, viewport);
    let page_bottom = current_page_content_end(row_cursor_y, viewport);
    if repeated_footer_height <= 0.0 || page_top <= table_start_page_top {
        page_bottom
    } else {
        (page_bottom - repeated_footer_height).max(page_top)
    }
}

fn row_crosses_table_page_boundary(
    start_y: f32,
    outer_height: f32,
    repeat_at_page_end: bool,
    table_start_page_top: f32,
    repeated_footer_height: f32,
    viewport: LayoutViewport,
) -> bool {
    if repeat_at_page_end {
        crosses_page_boundary(start_y, outer_height, viewport)
    } else {
        start_y + outer_height
            > continuation_table_body_bottom(
                start_y,
                table_start_page_top,
                repeated_footer_height,
                viewport,
            )
    }
}

fn resolve_table_column_widths(
    placements: &[TableCellPlacement<'_>],
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    row_styles: &[ComputedStyle],
    column_count: usize,
    available_width: f32,
) -> Vec<f32> {
    let mut column_widths = vec![0.0f32; column_count];
    let mut spanning_cells = Vec::new();

    for placement in placements {
        let row_style = &row_styles[placement.row_index];
        let preferred_width = measure_intrinsic_element_outer_width(
            placement.element,
            prepared,
            style_model,
            row_style,
        );

        if placement.colspan == 1 {
            column_widths[placement.column_index] =
                column_widths[placement.column_index].max(preferred_width);
        } else {
            spanning_cells.push((placement.column_index, placement.colspan, preferred_width));
        }
    }

    for (column_index, colspan, preferred_width) in spanning_cells {
        distribute_span_width(&mut column_widths, column_index, colspan, preferred_width);
    }

    normalize_table_column_widths(&mut column_widths, available_width);
    column_widths
}

fn distribute_span_width(
    column_widths: &mut [f32],
    column_index: usize,
    colspan: usize,
    preferred_width: f32,
) {
    let span_end = (column_index + colspan).min(column_widths.len());
    if column_index >= span_end {
        return;
    }

    let current_width = column_widths[column_index..span_end].iter().sum::<f32>();
    if current_width >= preferred_width {
        return;
    }

    let deficit = preferred_width - current_width;
    let span_width = (span_end - column_index) as f32;
    for width in &mut column_widths[column_index..span_end] {
        *width += deficit / span_width;
    }
}

fn normalize_table_column_widths(column_widths: &mut [f32], available_width: f32) {
    if column_widths.is_empty() {
        return;
    }

    let available_width = available_width.max(0.0);
    let total_width = column_widths.iter().sum::<f32>();

    if total_width <= 0.0 {
        let share = if column_widths.is_empty() {
            0.0
        } else {
            available_width / column_widths.len() as f32
        };
        for width in column_widths {
            *width = share;
        }
        return;
    }

    if available_width <= 0.0 {
        return;
    }

    if total_width > available_width {
        let scale = available_width / total_width;
        for width in column_widths {
            *width *= scale;
        }
        return;
    }

    let remaining_width = available_width - total_width;
    let zero_columns = column_widths
        .iter()
        .enumerate()
        .filter_map(|(index, width)| (*width == 0.0).then_some(index))
        .collect::<Vec<_>>();

    if !zero_columns.is_empty() {
        let share = remaining_width / zero_columns.len() as f32;
        for index in zero_columns {
            column_widths[index] = share;
        }
        return;
    }

    let share = remaining_width / column_widths.len() as f32;
    for width in column_widths {
        *width += share;
    }
}

fn build_column_offsets(column_widths: &[f32]) -> Vec<f32> {
    let mut offsets = Vec::with_capacity(column_widths.len() + 1);
    let mut cursor = 0.0;
    offsets.push(0.0);

    for width in column_widths {
        cursor += *width;
        offsets.push(cursor);
    }

    offsets
}

fn table_column_span_width(column_widths: &[f32], column_index: usize, colspan: usize) -> f32 {
    let span_end = (column_index + colspan).min(column_widths.len());
    column_widths[column_index..span_end].iter().sum::<f32>()
}

fn measure_intrinsic_element_outer_width(
    element: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    inherited_style: &ComputedStyle,
) -> f32 {
    let style = compute_style(element, style_model, inherited_style);
    if style.display == DisplayMode::None
        || style.position == PositionMode::Fixed
        || style.position == PositionMode::Absolute
    {
        return 0.0;
    }

    let border_width = style.specified_width.unwrap_or_else(|| {
        let content_width =
            measure_intrinsic_content_width(element, prepared, style_model, &style).max(0.0);
        style.padding_left + content_width + style.padding_right
    });

    style.margin_left + border_width + style.margin_right
}

fn measure_intrinsic_content_width(
    element: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    inherited_style: &ComputedStyle,
) -> f32 {
    if is_replaced_graphic_element(element.value().name()) {
        let style = compute_style(element, style_model, inherited_style);
        let lookup_key = graphic_lookup_key(element);
        let Some(image) = find_prepared_image(prepared, &lookup_key) else {
            return 0.0;
        };
        let (width, _) = resolve_image_dimensions(element, &style, image, f32::MAX);
        return width;
    }

    let style = compute_style(element, style_model, inherited_style);
    if style.display == DisplayMode::Flex {
        return measure_intrinsic_flex_width(element, prepared, style_model, &style);
    }

    let mut line_width = 0.0f32;
    let mut max_width = 0.0f32;

    for child in element.children() {
        match child.value() {
            Node::Text(text) => {
                let collapsed = collapse_whitespace(text.as_ref());
                if collapsed.is_empty() {
                    continue;
                }
                line_width += measure_text_width(&collapsed, style.font_size);
                max_width = max_width.max(line_width);
            }
            Node::Element(_) => {
                let child_element = ElementRef::wrap(child).unwrap();
                let child_style = compute_style(child_element, style_model, &style);
                if child_style.display == DisplayMode::None
                    || child_style.position == PositionMode::Fixed
                    || child_style.position == PositionMode::Absolute
                {
                    continue;
                }

                let child_width = measure_intrinsic_element_outer_width(
                    child_element,
                    prepared,
                    style_model,
                    &style,
                );

                if child_style.display == DisplayMode::Block
                    || child_style.display == DisplayMode::Flex
                    || is_table_element(child_element.value().name())
                {
                    max_width = max_width.max(line_width);
                    max_width = max_width.max(child_width);
                    line_width = 0.0;
                } else {
                    line_width += child_width;
                    max_width = max_width.max(line_width);
                }
            }
            _ => {}
        }
    }

    max_width.max(line_width)
}

fn measure_intrinsic_flex_width(
    element: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    inherited_style: &ComputedStyle,
) -> f32 {
    let style = compute_style(element, style_model, inherited_style);
    let flex_children = collect_flex_children(element, style_model, &style);
    let mut item_widths = Vec::new();

    for item in flex_children.items {
        let width = item.style.flex_basis.map_or_else(
            || match item.source {
                FlexItemSource::Text(ref text) => {
                    measure_text_width(text, item.style.font_size)
                        + item.style.margin_left
                        + item.style.margin_right
                }
                FlexItemSource::Element(child) => {
                    measure_intrinsic_element_outer_width(child, prepared, style_model, &style)
                }
            },
            |flex_basis| flex_basis + item.style.margin_left + item.style.margin_right,
        );
        item_widths.push(width);
    }

    if item_widths.is_empty() {
        return 0.0;
    }

    match style.flex_direction {
        FlexDirection::Row => {
            item_widths.iter().sum::<f32>()
                + style.column_gap * item_widths.len().saturating_sub(1) as f32
        }
        FlexDirection::Column => item_widths.into_iter().fold(0.0, f32::max),
    }
}

fn table_cell_colspan(cell: ElementRef<'_>) -> usize {
    cell.value()
        .attr("colspan")
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|span| *span > 0)
        .unwrap_or(1)
}

fn table_cell_rowspan(cell: ElementRef<'_>) -> usize {
    cell.value()
        .attr("rowspan")
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|span| *span > 0)
        .unwrap_or(1)
}

fn resolve_image_dimensions(
    element: ElementRef<'_>,
    style: &ComputedStyle,
    image: &PreparedImage,
    max_width: f32,
) -> (f32, f32) {
    let intrinsic_width = image.width as f32;
    let intrinsic_height = image.height as f32;
    let attribute_width = element
        .value()
        .attr("width")
        .and_then(parse_numeric_length_attribute);
    let attribute_height = element
        .value()
        .attr("height")
        .and_then(parse_numeric_length_attribute);
    let mut width = style
        .specified_width
        .or(attribute_width)
        .unwrap_or(intrinsic_width);
    let mut height = style
        .specified_height
        .or(attribute_height)
        .unwrap_or(intrinsic_height);

    if style.specified_width.is_some() && style.specified_height.is_none() {
        height = intrinsic_height * (width / intrinsic_width.max(1.0));
    } else if style.specified_height.is_some() && style.specified_width.is_none() {
        width = intrinsic_width * (height / intrinsic_height.max(1.0));
    } else if attribute_width.is_some() && attribute_height.is_none() {
        height = intrinsic_height * (width / intrinsic_width.max(1.0));
    } else if attribute_height.is_some() && attribute_width.is_none() {
        width = intrinsic_width * (height / intrinsic_height.max(1.0));
    }

    if max_width.is_finite() && max_width > 0.0 && width > max_width {
        let scale = max_width / width;
        width *= scale;
        height *= scale;
    }

    (width.max(0.0), height.max(0.0))
}

fn wrap_word(word: &str, width: f32, font_size: f32) -> Vec<String> {
    let max_chars = ((width / (font_size * 0.6)).floor() as usize).max(1);
    let characters = word.chars().collect::<Vec<_>>();
    if characters.len() <= max_chars {
        return vec![word.to_string()];
    }

    characters
        .chunks(max_chars)
        .map(|chunk| chunk.iter().collect::<String>())
        .collect()
}

fn compute_style(
    element: ElementRef<'_>,
    style_model: &StyleModel,
    inherited_style: &ComputedStyle,
) -> ComputedStyle {
    let mut style = default_style_for_tag(element.value().name(), Some(inherited_style));
    let mut declarations = Vec::new();

    for stylesheet in &style_model.stylesheets {
        for rule in &stylesheet.rules {
            if !media_applies(rule.media.as_deref()) {
                continue;
            }
            if rule
                .selectors
                .iter()
                .any(|selector| selector_matches(selector, element))
            {
                declarations.extend(rule.declarations.iter().cloned());
            }
        }
    }

    if let Some(inline_style) = element.attr("style") {
        declarations.extend(style::parse_inline_style(inline_style));
    }

    apply_declarations(&mut style, inherited_style, &declarations, false);
    apply_declarations(&mut style, inherited_style, &declarations, true);
    style
}

fn apply_declarations(
    style: &mut ComputedStyle,
    inherited_style: &ComputedStyle,
    declarations: &[StyleDeclaration],
    important_only: bool,
) {
    for declaration in declarations {
        if declaration.important != important_only {
            continue;
        }

        match declaration.property.as_str() {
            "display" => {
                style.display = match declaration.value.trim().to_ascii_lowercase().as_str() {
                    "block" => DisplayMode::Block,
                    "inline" => DisplayMode::Inline,
                    "flex" | "inline-flex" => DisplayMode::Flex,
                    "grid" | "inline-grid" => DisplayMode::Grid,
                    "none" => DisplayMode::None,
                    _ => style.display,
                };
            }
            "position" => {
                style.position = parse_position(&declaration.value, inherited_style.position);
            }
            "font-family" => {
                let parsed = declaration.value.trim();
                if !parsed.is_empty() {
                    style.font_family = parsed.to_string();
                }
            }
            "color" => {
                if let Some(color) = parse_color(&declaration.value) {
                    style.text_color = color;
                }
            }
            "background" | "background-color" => {
                style.background_color =
                    parse_background_color(&declaration.value, style.background_color);
            }
            "font-size" => {
                if let Some(value) = parse_length(&declaration.value, inherited_style.font_size) {
                    style.font_size = value;
                    style.line_height = style.line_height.max(value * 1.2);
                }
            }
            "font-weight" => {
                style.font_weight =
                    parse_font_weight(&declaration.value, inherited_style.font_weight);
            }
            "font-style" => {
                style.italic = parse_font_style(&declaration.value, inherited_style.italic);
            }
            "line-height" => {
                style.line_height = parse_line_height(
                    &declaration.value,
                    style.font_size,
                    inherited_style.line_height,
                );
            }
            "break-before" | "page-break-before" => {
                style.break_before =
                    parse_break_before(&declaration.value, inherited_style.break_before);
            }
            "break-after" | "page-break-after" => {
                style.break_after =
                    parse_break_after(&declaration.value, inherited_style.break_after);
            }
            "break-inside" | "page-break-inside" => {
                style.break_inside =
                    parse_break_inside(&declaration.value, inherited_style.break_inside);
            }
            "border-collapse" => {
                style.border_collapse =
                    parse_border_collapse(&declaration.value, inherited_style.border_collapse);
            }
            "flex-direction" => {
                style.flex_direction =
                    parse_flex_direction(&declaration.value, inherited_style.flex_direction);
            }
            "flex-wrap" => {
                style.flex_wrap = parse_flex_wrap(&declaration.value, inherited_style.flex_wrap);
            }
            "justify-content" => {
                style.justify_content =
                    parse_justify_content(&declaration.value, inherited_style.justify_content);
            }
            "align-items" => {
                style.align_items =
                    parse_align_items(&declaration.value, inherited_style.align_items);
            }
            "align-content" => {
                style.align_content =
                    parse_align_content(&declaration.value, inherited_style.align_content);
            }
            "align-self" => {
                style.align_self = parse_align_self(&declaration.value, inherited_style.align_self);
            }
            "gap" => {
                let (row_gap, column_gap) = parse_gap_shorthand(
                    &declaration.value,
                    inherited_style.font_size,
                    inherited_style.row_gap,
                    inherited_style.column_gap,
                );
                style.row_gap = row_gap;
                style.column_gap = column_gap;
            }
            "row-gap" => {
                if let Some(value) = parse_length(&declaration.value, inherited_style.font_size) {
                    style.row_gap = value.max(0.0);
                }
            }
            "column-gap" => {
                if let Some(value) = parse_length(&declaration.value, inherited_style.font_size) {
                    style.column_gap = value.max(0.0);
                }
            }
            "flex-grow" => {
                style.flex_grow = parse_flex_grow(&declaration.value, inherited_style.flex_grow);
            }
            "flex-shrink" => {
                style.flex_shrink =
                    parse_flex_shrink(&declaration.value, inherited_style.flex_shrink);
            }
            "flex-basis" => {
                style.flex_basis = parse_flex_basis(
                    &declaration.value,
                    inherited_style.font_size,
                    inherited_style.flex_basis,
                );
            }
            "flex" => {
                let (flex_grow, flex_shrink, flex_basis) = parse_flex_shorthand(
                    &declaration.value,
                    inherited_style.font_size,
                    inherited_style.flex_grow,
                    inherited_style.flex_shrink,
                    inherited_style.flex_basis,
                );
                style.flex_grow = flex_grow;
                style.flex_shrink = flex_shrink;
                style.flex_basis = flex_basis;
            }
            "width" => {
                style.specified_width = parse_length(&declaration.value, inherited_style.font_size);
            }
            "height" => {
                style.specified_height =
                    parse_length(&declaration.value, inherited_style.font_size);
            }
            "top" => {
                style.inset_top = parse_length(&declaration.value, inherited_style.font_size);
            }
            "right" => {
                style.inset_right = parse_length(&declaration.value, inherited_style.font_size);
            }
            "bottom" => {
                style.inset_bottom = parse_length(&declaration.value, inherited_style.font_size);
            }
            "left" => {
                style.inset_left = parse_length(&declaration.value, inherited_style.font_size);
            }
            "border" => apply_border_shorthand(
                &declaration.value,
                inherited_style.font_size,
                style.text_color,
                &mut style.border_top_width,
                &mut style.border_right_width,
                &mut style.border_bottom_width,
                &mut style.border_left_width,
                &mut style.border_top_color,
                &mut style.border_right_color,
                &mut style.border_bottom_color,
                &mut style.border_left_color,
            ),
            "border-top" => apply_border_value(
                &declaration.value,
                inherited_style.font_size,
                style.text_color,
                &mut style.border_top_width,
                &mut style.border_top_color,
            ),
            "border-right" => apply_border_value(
                &declaration.value,
                inherited_style.font_size,
                style.text_color,
                &mut style.border_right_width,
                &mut style.border_right_color,
            ),
            "border-bottom" => apply_border_value(
                &declaration.value,
                inherited_style.font_size,
                style.text_color,
                &mut style.border_bottom_width,
                &mut style.border_bottom_color,
            ),
            "border-left" => apply_border_value(
                &declaration.value,
                inherited_style.font_size,
                style.text_color,
                &mut style.border_left_width,
                &mut style.border_left_color,
            ),
            "border-width" => apply_border_width_shorthand(
                &declaration.value,
                inherited_style.font_size,
                &mut style.border_top_width,
                &mut style.border_right_width,
                &mut style.border_bottom_width,
                &mut style.border_left_width,
            ),
            "border-top-width" => set_border_width_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.border_top_width,
            ),
            "border-right-width" => set_border_width_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.border_right_width,
            ),
            "border-bottom-width" => set_border_width_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.border_bottom_width,
            ),
            "border-left-width" => set_border_width_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.border_left_width,
            ),
            "border-color" => apply_color_shorthand(
                &declaration.value,
                style.text_color,
                &mut style.border_top_color,
                &mut style.border_right_color,
                &mut style.border_bottom_color,
                &mut style.border_left_color,
            ),
            "border-top-color" => {
                style.border_top_color = parse_border_color(&declaration.value, style.text_color);
            }
            "border-right-color" => {
                style.border_right_color = parse_border_color(&declaration.value, style.text_color);
            }
            "border-bottom-color" => {
                style.border_bottom_color =
                    parse_border_color(&declaration.value, style.text_color);
            }
            "border-left-color" => {
                style.border_left_color = parse_border_color(&declaration.value, style.text_color);
            }
            "border-style" => apply_border_style_shorthand(
                &declaration.value,
                &mut style.border_top_width,
                &mut style.border_right_width,
                &mut style.border_bottom_width,
                &mut style.border_left_width,
            ),
            "border-top-style" => {
                apply_border_style(&declaration.value, &mut style.border_top_width);
            }
            "border-right-style" => {
                apply_border_style(&declaration.value, &mut style.border_right_width);
            }
            "border-bottom-style" => {
                apply_border_style(&declaration.value, &mut style.border_bottom_width);
            }
            "border-left-style" => {
                apply_border_style(&declaration.value, &mut style.border_left_width);
            }
            "margin" => apply_box_shorthand(
                &declaration.value,
                inherited_style.font_size,
                &mut style.margin_top,
                &mut style.margin_right,
                &mut style.margin_bottom,
                &mut style.margin_left,
            ),
            "margin-top" => set_box_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.margin_top,
            ),
            "margin-right" => set_box_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.margin_right,
            ),
            "margin-bottom" => set_box_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.margin_bottom,
            ),
            "margin-left" => set_box_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.margin_left,
            ),
            "padding" => apply_box_shorthand(
                &declaration.value,
                inherited_style.font_size,
                &mut style.padding_top,
                &mut style.padding_right,
                &mut style.padding_bottom,
                &mut style.padding_left,
            ),
            "padding-top" => set_box_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.padding_top,
            ),
            "padding-right" => set_box_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.padding_right,
            ),
            "padding-bottom" => set_box_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.padding_bottom,
            ),
            "padding-left" => set_box_side(
                &declaration.value,
                inherited_style.font_size,
                &mut style.padding_left,
            ),
            "grid-template-columns" => {
                style.grid_template_columns =
                    parse_grid_track_list(&declaration.value, inherited_style.font_size);
            }
            "grid-template-rows" => {
                style.grid_template_rows =
                    parse_grid_track_list(&declaration.value, inherited_style.font_size);
            }
            "grid-auto-flow" => {
                style.grid_auto_flow = match declaration.value.trim().to_ascii_lowercase().as_str()
                {
                    "column" => GridAutoFlow::Column,
                    _ => GridAutoFlow::Row,
                };
            }
            "grid-column-start" => {
                style.grid_column_start = parse_grid_line(&declaration.value);
            }
            "grid-column-end" => {
                style.grid_column_end = parse_grid_line(&declaration.value);
            }
            "grid-row-start" => {
                style.grid_row_start = parse_grid_line(&declaration.value);
            }
            "grid-row-end" => {
                style.grid_row_end = parse_grid_line(&declaration.value);
            }
            "grid-column" => {
                let (start, end) =
                    parse_grid_line_shorthand(&declaration.value);
                style.grid_column_start = start;
                style.grid_column_end = end;
            }
            "grid-row" => {
                let (start, end) =
                    parse_grid_line_shorthand(&declaration.value);
                style.grid_row_start = start;
                style.grid_row_end = end;
            }
            _ => {}
        }
    }
}

fn default_style_for_tag(tag: &str, inherited_style: Option<&ComputedStyle>) -> ComputedStyle {
    let parent_font_family = inherited_style
        .map(|style| style.font_family.clone())
        .unwrap_or_else(|| "serif".to_string());
    let parent_font_size = inherited_style.map(|style| style.font_size).unwrap_or(16.0);
    let parent_font_weight = inherited_style
        .map(|style| style.font_weight)
        .unwrap_or(400);
    let parent_italic = inherited_style.map(|style| style.italic).unwrap_or(false);
    let font_size = match tag {
        "h1" => 32.0,
        "h2" => 28.0,
        "h3" => 24.0,
        "h4" => 20.0,
        "h5" => 18.0,
        "h6" => 16.0,
        _ => parent_font_size,
    };

    ComputedStyle {
        display: default_display_for_tag(tag),
        position: PositionMode::Static,
        font_family: parent_font_family,
        text_color: inherited_style
            .map(|style| style.text_color)
            .unwrap_or(Color {
                red: 0,
                green: 0,
                blue: 0,
            }),
        background_color: None,
        font_size,
        font_weight: default_font_weight_for_tag(tag, parent_font_weight),
        italic: default_italic_for_tag(tag, parent_italic),
        line_height: inherited_style
            .map(|style| style.line_height.max(font_size * 1.2))
            .unwrap_or(font_size * 1.2),
        break_before: PageBreak::Auto,
        break_after: PageBreak::Auto,
        break_inside: BreakInside::Auto,
        border_collapse: BorderCollapseMode::Separate,
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrapMode::NoWrap,
        justify_content: JustifyContent::FlexStart,
        align_items: AlignItems::Stretch,
        align_content: AlignContent::Stretch,
        align_self: None,
        row_gap: 0.0,
        column_gap: 0.0,
        flex_grow: 0.0,
        flex_shrink: 1.0,
        flex_basis: None,
        specified_width: None,
        specified_height: None,
        inset_top: None,
        inset_right: None,
        inset_bottom: None,
        inset_left: None,
        border_top_width: 0.0,
        border_right_width: 0.0,
        border_bottom_width: 0.0,
        border_left_width: 0.0,
        border_top_color: None,
        border_right_color: None,
        border_bottom_color: None,
        border_left_color: None,
        margin_top: 0.0,
        margin_right: 0.0,
        margin_bottom: 0.0,
        margin_left: 0.0,
        padding_top: 0.0,
        padding_right: 0.0,
        padding_bottom: 0.0,
        padding_left: 0.0,
        grid_template_columns: Vec::new(),
        grid_template_rows: Vec::new(),
        grid_auto_flow: GridAutoFlow::Row,
        grid_column_start: GridLine::Auto,
        grid_column_end: GridLine::Auto,
        grid_row_start: GridLine::Auto,
        grid_row_end: GridLine::Auto,
    }
}

fn default_font_weight_for_tag(tag: &str, inherited: u16) -> u16 {
    match tag {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "b" | "strong" => 700,
        _ => inherited,
    }
}

fn default_italic_for_tag(tag: &str, inherited: bool) -> bool {
    match tag {
        "em" | "i" => true,
        _ => inherited,
    }
}

fn default_display_for_tag(tag: &str) -> DisplayMode {
    match tag {
        "html" | "body" | "div" | "main" | "section" | "article" | "header" | "footer" | "nav"
        | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "li" | "table"
        | "thead" | "tbody" | "tr" | "td" | "th" | "blockquote" => DisplayMode::Block,
        _ => DisplayMode::Inline,
    }
}

fn media_applies(media: Option<&str>) -> bool {
    let Some(media) = media else {
        return true;
    };
    let normalized = media.to_ascii_lowercase();
    normalized.is_empty() || normalized.contains("print")
}

fn selector_matches(selector: &str, element: ElementRef<'_>) -> bool {
    let selector = selector.trim();
    if selector.is_empty() {
        return false;
    }
    if selector.contains(' ')
        || selector.contains('>')
        || selector.contains('+')
        || selector.contains('~')
        || selector.contains('[')
        || selector.contains(':')
    {
        return false;
    }

    let mut remaining = selector;
    let mut tag: Option<&str> = None;
    let mut required_id: Option<&str> = None;
    let mut classes = Vec::new();

    while !remaining.is_empty() {
        if let Some(rest) = remaining.strip_prefix('.') {
            let (class, next) = take_selector_ident(rest);
            if class.is_empty() {
                return false;
            }
            classes.push(class);
            remaining = next;
            continue;
        }

        if let Some(rest) = remaining.strip_prefix('#') {
            let (id, next) = take_selector_ident(rest);
            if id.is_empty() {
                return false;
            }
            required_id = Some(id);
            remaining = next;
            continue;
        }

        let (name, next) = take_selector_ident(remaining);
        if name.is_empty() {
            return false;
        }
        tag = Some(name);
        remaining = next;
    }

    if let Some(tag) = tag {
        if tag != "*" && !element.value().name().eq_ignore_ascii_case(tag) {
            return false;
        }
    }

    if let Some(required_id) = required_id {
        if element.value().id() != Some(required_id) {
            return false;
        }
    }

    classes.into_iter().all(|class| {
        element
            .value()
            .has_class(class, scraper::CaseSensitivity::CaseSensitive)
    })
}

fn take_selector_ident(selector: &str) -> (&str, &str) {
    let end = selector
        .char_indices()
        .find(|(_, ch)| !matches!(ch, 'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_'))
        .map(|(index, _)| index)
        .unwrap_or(selector.len());
    selector.split_at(end)
}

fn parse_length(value: &str, base_font_size: f32) -> Option<f32> {
    let normalized = value.trim().to_ascii_lowercase();
    if let Some(px) = normalized.strip_suffix("px") {
        return px.trim().parse::<f32>().ok();
    }
    if let Some(em) = normalized.strip_suffix("em") {
        return em
            .trim()
            .parse::<f32>()
            .ok()
            .map(|value| value * base_font_size);
    }
    if let Some(percent) = normalized.strip_suffix('%') {
        return percent
            .trim()
            .parse::<f32>()
            .ok()
            .map(|value| base_font_size * (value / 100.0));
    }

    normalized.parse::<f32>().ok()
}

fn parse_border_width(value: &str, base_font_size: f32) -> Option<f32> {
    match value.trim().to_ascii_lowercase().as_str() {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        _ => parse_length(value, base_font_size).map(|width| width.max(0.0)),
    }
}

fn parse_numeric_length_attribute(value: &str) -> Option<f32> {
    value.trim().trim_end_matches("px").parse::<f32>().ok()
}

fn parse_color(value: &str) -> Option<Color> {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }

    if let Some(hex) = normalized.strip_prefix('#') {
        return parse_hex_color(hex);
    }

    if normalized.starts_with("rgb(") && normalized.ends_with(')') {
        return parse_rgb_color(&normalized);
    }

    match normalized.as_str() {
        "black" => Some(Color {
            red: 0,
            green: 0,
            blue: 0,
        }),
        "white" => Some(Color {
            red: 255,
            green: 255,
            blue: 255,
        }),
        "red" => Some(Color {
            red: 255,
            green: 0,
            blue: 0,
        }),
        "green" => Some(Color {
            red: 0,
            green: 128,
            blue: 0,
        }),
        "blue" => Some(Color {
            red: 0,
            green: 0,
            blue: 255,
        }),
        "yellow" => Some(Color {
            red: 255,
            green: 255,
            blue: 0,
        }),
        "gray" | "grey" => Some(Color {
            red: 128,
            green: 128,
            blue: 128,
        }),
        "silver" => Some(Color {
            red: 192,
            green: 192,
            blue: 192,
        }),
        "maroon" => Some(Color {
            red: 128,
            green: 0,
            blue: 0,
        }),
        "purple" => Some(Color {
            red: 128,
            green: 0,
            blue: 128,
        }),
        "fuchsia" => Some(Color {
            red: 255,
            green: 0,
            blue: 255,
        }),
        "navy" => Some(Color {
            red: 0,
            green: 0,
            blue: 128,
        }),
        "teal" => Some(Color {
            red: 0,
            green: 128,
            blue: 128,
        }),
        "aqua" => Some(Color {
            red: 0,
            green: 255,
            blue: 255,
        }),
        "orange" => Some(Color {
            red: 255,
            green: 165,
            blue: 0,
        }),
        _ => None,
    }
}

fn parse_hex_color(value: &str) -> Option<Color> {
    match value.len() {
        3 => {
            let red = u8::from_str_radix(&value[0..1].repeat(2), 16).ok()?;
            let green = u8::from_str_radix(&value[1..2].repeat(2), 16).ok()?;
            let blue = u8::from_str_radix(&value[2..3].repeat(2), 16).ok()?;
            Some(Color { red, green, blue })
        }
        6 => {
            let red = u8::from_str_radix(&value[0..2], 16).ok()?;
            let green = u8::from_str_radix(&value[2..4], 16).ok()?;
            let blue = u8::from_str_radix(&value[4..6], 16).ok()?;
            Some(Color { red, green, blue })
        }
        _ => None,
    }
}

fn parse_rgb_color(value: &str) -> Option<Color> {
    let inner = value.strip_prefix("rgb(")?.strip_suffix(')')?;
    let parts = inner
        .split(|ch: char| ch == ',' || ch == '/' || ch.is_ascii_whitespace())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    if parts.len() < 3 {
        return None;
    }

    Some(Color {
        red: parse_rgb_component(parts[0])?,
        green: parse_rgb_component(parts[1])?,
        blue: parse_rgb_component(parts[2])?,
    })
}

fn parse_rgb_component(value: &str) -> Option<u8> {
    if let Some(percent) = value.trim().strip_suffix('%') {
        return percent
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|value| (0.0..=100.0).contains(value))
            .map(|value| ((value / 100.0) * 255.0).round() as u8);
    }

    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| (0.0..=255.0).contains(value))
        .map(|value| value.round() as u8)
}

fn parse_background_color(value: &str, inherited: Option<Color>) -> Option<Color> {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized == "transparent" || normalized == "none" {
        return None;
    }

    if let Some(color) = parse_color(value) {
        return Some(color);
    }

    find_color_in_value(value).or(inherited)
}

fn find_color_in_value(value: &str) -> Option<Color> {
    value.split_whitespace().find_map(parse_color)
}

fn parse_border_color(value: &str, current_color: Color) -> Option<Color> {
    if value.trim().eq_ignore_ascii_case("currentcolor") {
        return Some(current_color);
    }

    parse_color(value).or_else(|| find_color_in_value(value))
}

fn parse_font_weight(value: &str, inherited: u16) -> u16 {
    match value.trim().to_ascii_lowercase().as_str() {
        "normal" => 400,
        "bold" | "bolder" => 700,
        "lighter" => 300,
        value => value
            .parse::<u16>()
            .ok()
            .filter(|weight| (100..=900).contains(weight))
            .unwrap_or(inherited),
    }
}

fn parse_font_style(value: &str, inherited: bool) -> bool {
    match value.trim().to_ascii_lowercase().as_str() {
        "normal" => false,
        "italic" | "oblique" => true,
        _ => inherited,
    }
}

fn parse_break_before(value: &str, inherited: PageBreak) -> PageBreak {
    match value.trim().to_ascii_lowercase().as_str() {
        "always" | "page" | "left" | "right" => PageBreak::Always,
        "auto" | "avoid" => PageBreak::Auto,
        _ => inherited,
    }
}

fn parse_break_after(value: &str, inherited: PageBreak) -> PageBreak {
    match value.trim().to_ascii_lowercase().as_str() {
        "always" | "page" | "left" | "right" => PageBreak::Always,
        "auto" | "avoid" => PageBreak::Auto,
        _ => inherited,
    }
}

fn parse_break_inside(value: &str, inherited: BreakInside) -> BreakInside {
    match value.trim().to_ascii_lowercase().as_str() {
        "avoid" => BreakInside::Avoid,
        "auto" => BreakInside::Auto,
        _ => inherited,
    }
}

fn parse_border_collapse(value: &str, inherited: BorderCollapseMode) -> BorderCollapseMode {
    match value.trim().to_ascii_lowercase().as_str() {
        "collapse" => BorderCollapseMode::Collapse,
        "separate" => BorderCollapseMode::Separate,
        _ => inherited,
    }
}

fn parse_position(value: &str, inherited: PositionMode) -> PositionMode {
    match value.trim().to_ascii_lowercase().as_str() {
        "static" => PositionMode::Static,
        "relative" => PositionMode::Relative,
        "absolute" => PositionMode::Absolute,
        "fixed" => PositionMode::Fixed,
        _ => inherited,
    }
}

fn parse_flex_direction(value: &str, inherited: FlexDirection) -> FlexDirection {
    match value.trim().to_ascii_lowercase().as_str() {
        "row" => FlexDirection::Row,
        "column" => FlexDirection::Column,
        _ => inherited,
    }
}

fn parse_flex_wrap(value: &str, inherited: FlexWrapMode) -> FlexWrapMode {
    match value.trim().to_ascii_lowercase().as_str() {
        "nowrap" => FlexWrapMode::NoWrap,
        "wrap" | "wrap-reverse" => FlexWrapMode::Wrap,
        _ => inherited,
    }
}

fn parse_justify_content(value: &str, inherited: JustifyContent) -> JustifyContent {
    match value.trim().to_ascii_lowercase().as_str() {
        "flex-start" | "start" => JustifyContent::FlexStart,
        "center" => JustifyContent::Center,
        "flex-end" | "end" => JustifyContent::FlexEnd,
        "space-between" => JustifyContent::SpaceBetween,
        "space-around" => JustifyContent::SpaceAround,
        "space-evenly" => JustifyContent::SpaceEvenly,
        _ => inherited,
    }
}

fn parse_align_items(value: &str, inherited: AlignItems) -> AlignItems {
    match value.trim().to_ascii_lowercase().as_str() {
        "stretch" => AlignItems::Stretch,
        "flex-start" | "start" => AlignItems::FlexStart,
        "center" => AlignItems::Center,
        "flex-end" | "end" => AlignItems::FlexEnd,
        _ => inherited,
    }
}

fn parse_align_content(value: &str, inherited: AlignContent) -> AlignContent {
    match value.trim().to_ascii_lowercase().as_str() {
        "stretch" => AlignContent::Stretch,
        "flex-start" | "start" => AlignContent::FlexStart,
        "center" => AlignContent::Center,
        "flex-end" | "end" => AlignContent::FlexEnd,
        "space-between" => AlignContent::SpaceBetween,
        "space-around" => AlignContent::SpaceAround,
        "space-evenly" => AlignContent::SpaceEvenly,
        _ => inherited,
    }
}

fn parse_align_self(value: &str, inherited: Option<AlignItems>) -> Option<AlignItems> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => None,
        "stretch" => Some(AlignItems::Stretch),
        "flex-start" | "start" => Some(AlignItems::FlexStart),
        "center" => Some(AlignItems::Center),
        "flex-end" | "end" => Some(AlignItems::FlexEnd),
        _ => inherited,
    }
}

fn parse_gap_shorthand(
    value: &str,
    base_font_size: f32,
    inherited_row_gap: f32,
    inherited_column_gap: f32,
) -> (f32, f32) {
    let values = value
        .split_whitespace()
        .filter_map(|part| parse_length(part, base_font_size))
        .map(|length| length.max(0.0))
        .collect::<Vec<_>>();

    if values.is_empty() {
        return (inherited_row_gap, inherited_column_gap);
    }
    if values.len() == 1 {
        return (values[0], values[0]);
    }
    (values[0], values[1])
}

fn parse_flex_grow(value: &str, inherited: f32) -> f32 {
    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| *value >= 0.0)
        .unwrap_or(inherited)
}

fn parse_flex_shrink(value: &str, inherited: f32) -> f32 {
    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| *value >= 0.0)
        .unwrap_or(inherited)
}

fn parse_flex_basis(value: &str, base_font_size: f32, inherited: Option<f32>) -> Option<f32> {
    parse_flex_basis_token(value, base_font_size).unwrap_or(inherited)
}

fn parse_flex_basis_token(value: &str, base_font_size: f32) -> Option<Option<f32>> {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    if normalized == "auto" || normalized == "content" {
        return Some(None);
    }
    parse_length(&normalized, base_font_size).map(|value| Some(value.max(0.0)))
}

fn parse_flex_shorthand(
    value: &str,
    base_font_size: f32,
    inherited_grow: f32,
    inherited_shrink: f32,
    inherited_basis: Option<f32>,
) -> (f32, f32, Option<f32>) {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized == "none" {
        return (0.0, 0.0, None);
    }
    if normalized == "auto" {
        return (1.0, 1.0, None);
    }

    let parts = normalized.split_whitespace().collect::<Vec<_>>();
    if parts.is_empty() {
        return (inherited_grow, inherited_shrink, inherited_basis);
    }

    if parts.len() == 1 {
        if let Ok(grow) = parts[0].parse::<f32>() {
            if grow >= 0.0 {
                return (grow, 1.0, Some(0.0));
            }
        }
        if let Some(flex_basis) = parse_flex_basis_token(parts[0], base_font_size) {
            return (1.0, 1.0, flex_basis);
        }
        return (inherited_grow, inherited_shrink, inherited_basis);
    }

    let flex_grow = parts[0]
        .parse::<f32>()
        .ok()
        .filter(|value| *value >= 0.0)
        .unwrap_or(inherited_grow);
    let mut flex_shrink = inherited_shrink;
    let mut flex_basis = inherited_basis;

    if parts.len() == 2 {
        if let Ok(shrink) = parts[1].parse::<f32>() {
            if shrink >= 0.0 {
                flex_shrink = shrink;
                flex_basis = Some(0.0);
            }
        } else {
            if let Some(parsed_basis) = parse_flex_basis_token(parts[1], base_font_size) {
                flex_basis = parsed_basis;
            }
        }
    } else {
        flex_shrink = parts[1]
            .parse::<f32>()
            .ok()
            .filter(|value| *value >= 0.0)
            .unwrap_or(inherited_shrink);
        if let Some(parsed_basis) = parse_flex_basis_token(parts[2], base_font_size) {
            flex_basis = parsed_basis;
        }
    }

    (flex_grow, flex_shrink, flex_basis)
}

fn parse_line_height(value: &str, font_size: f32, inherited: f32) -> f32 {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized == "normal" {
        return font_size * 1.2;
    }
    if let Some(px) = normalized.strip_suffix("px") {
        return px.trim().parse::<f32>().unwrap_or(inherited);
    }
    if let Some(em) = normalized.strip_suffix("em") {
        return em
            .trim()
            .parse::<f32>()
            .map(|value| value * font_size)
            .unwrap_or(inherited);
    }

    normalized
        .parse::<f32>()
        .map(|value| value * font_size)
        .unwrap_or(inherited)
}

fn apply_box_shorthand(
    value: &str,
    base_font_size: f32,
    top: &mut f32,
    right: &mut f32,
    bottom: &mut f32,
    left: &mut f32,
) {
    let values = value
        .split_whitespace()
        .filter_map(|part| parse_length(part, base_font_size))
        .collect::<Vec<_>>();

    match values.as_slice() {
        [all] => {
            *top = *all;
            *right = *all;
            *bottom = *all;
            *left = *all;
        }
        [vertical, horizontal] => {
            *top = *vertical;
            *bottom = *vertical;
            *right = *horizontal;
            *left = *horizontal;
        }
        [top_value, horizontal, bottom_value] => {
            *top = *top_value;
            *right = *horizontal;
            *left = *horizontal;
            *bottom = *bottom_value;
        }
        [top_value, right_value, bottom_value, left_value] => {
            *top = *top_value;
            *right = *right_value;
            *bottom = *bottom_value;
            *left = *left_value;
        }
        _ => {}
    }
}

fn apply_border_width_shorthand(
    value: &str,
    base_font_size: f32,
    top: &mut f32,
    right: &mut f32,
    bottom: &mut f32,
    left: &mut f32,
) {
    let values = value
        .split_whitespace()
        .filter_map(|part| parse_border_width(part, base_font_size))
        .collect::<Vec<_>>();

    match values.as_slice() {
        [all] => {
            *top = *all;
            *right = *all;
            *bottom = *all;
            *left = *all;
        }
        [vertical, horizontal] => {
            *top = *vertical;
            *bottom = *vertical;
            *right = *horizontal;
            *left = *horizontal;
        }
        [top_value, horizontal, bottom_value] => {
            *top = *top_value;
            *right = *horizontal;
            *left = *horizontal;
            *bottom = *bottom_value;
        }
        [top_value, right_value, bottom_value, left_value] => {
            *top = *top_value;
            *right = *right_value;
            *bottom = *bottom_value;
            *left = *left_value;
        }
        _ => {}
    }
}

fn apply_color_shorthand(
    value: &str,
    current_color: Color,
    top: &mut Option<Color>,
    right: &mut Option<Color>,
    bottom: &mut Option<Color>,
    left: &mut Option<Color>,
) {
    let values = value
        .split_whitespace()
        .filter_map(|part| parse_border_color(part, current_color))
        .map(Some)
        .collect::<Vec<_>>();

    match values.as_slice() {
        [all] => {
            *top = *all;
            *right = *all;
            *bottom = *all;
            *left = *all;
        }
        [vertical, horizontal] => {
            *top = *vertical;
            *bottom = *vertical;
            *right = *horizontal;
            *left = *horizontal;
        }
        [top_value, horizontal, bottom_value] => {
            *top = *top_value;
            *right = *horizontal;
            *left = *horizontal;
            *bottom = *bottom_value;
        }
        [top_value, right_value, bottom_value, left_value] => {
            *top = *top_value;
            *right = *right_value;
            *bottom = *bottom_value;
            *left = *left_value;
        }
        _ => {}
    }
}

fn apply_border_shorthand(
    value: &str,
    base_font_size: f32,
    current_color: Color,
    top_width: &mut f32,
    right_width: &mut f32,
    bottom_width: &mut f32,
    left_width: &mut f32,
    top_color: &mut Option<Color>,
    right_color: &mut Option<Color>,
    bottom_color: &mut Option<Color>,
    left_color: &mut Option<Color>,
) {
    apply_border_value(value, base_font_size, current_color, top_width, top_color);
    apply_border_value(
        value,
        base_font_size,
        current_color,
        right_width,
        right_color,
    );
    apply_border_value(
        value,
        base_font_size,
        current_color,
        bottom_width,
        bottom_color,
    );
    apply_border_value(value, base_font_size, current_color, left_width, left_color);
}

fn apply_border_value(
    value: &str,
    base_font_size: f32,
    current_color: Color,
    width: &mut f32,
    color: &mut Option<Color>,
) {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return;
    }
    if normalized == "none" || normalized == "hidden" {
        *width = 0.0;
        return;
    }

    let mut parsed_width = None;
    let mut parsed_color = None;

    for part in value.split_whitespace() {
        let token = part.trim();
        if token.eq_ignore_ascii_case("none") || token.eq_ignore_ascii_case("hidden") {
            *width = 0.0;
            return;
        }
        if parsed_width.is_none() {
            parsed_width = parse_border_width(token, base_font_size);
            if parsed_width.is_some() {
                continue;
            }
        }
        if parsed_color.is_none() {
            parsed_color = parse_border_color(token, current_color);
            if parsed_color.is_some() {
                continue;
            }
        }
    }

    if let Some(parsed_width) = parsed_width {
        *width = parsed_width;
    }
    if let Some(parsed_color) = parsed_color {
        *color = Some(parsed_color);
    }
}

fn apply_border_style_shorthand(
    value: &str,
    top: &mut f32,
    right: &mut f32,
    bottom: &mut f32,
    left: &mut f32,
) {
    let values = value.split_whitespace().collect::<Vec<_>>();

    match values.as_slice() {
        [all] => {
            apply_border_style(all, top);
            apply_border_style(all, right);
            apply_border_style(all, bottom);
            apply_border_style(all, left);
        }
        [vertical, horizontal] => {
            apply_border_style(vertical, top);
            apply_border_style(vertical, bottom);
            apply_border_style(horizontal, right);
            apply_border_style(horizontal, left);
        }
        [top_value, horizontal, bottom_value] => {
            apply_border_style(top_value, top);
            apply_border_style(horizontal, right);
            apply_border_style(horizontal, left);
            apply_border_style(bottom_value, bottom);
        }
        [top_value, right_value, bottom_value, left_value] => {
            apply_border_style(top_value, top);
            apply_border_style(right_value, right);
            apply_border_style(bottom_value, bottom);
            apply_border_style(left_value, left);
        }
        _ => {}
    }
}

fn apply_border_style(value: &str, width: &mut f32) {
    match value.trim().to_ascii_lowercase().as_str() {
        "none" | "hidden" => *width = 0.0,
        _ => {}
    }
}

fn set_box_side(value: &str, base_font_size: f32, target: &mut f32) {
    if let Some(parsed) = parse_length(value, base_font_size) {
        *target = parsed;
    }
}

fn set_border_width_side(value: &str, base_font_size: f32, target: &mut f32) {
    if let Some(parsed) = parse_border_width(value, base_font_size) {
        *target = parsed;
    }
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn measure_text_width(text: &str, font_size: f32) -> f32 {
    text.chars().count() as f32 * (font_size * 0.6)
}

fn resolved_border_width(style: &ComputedStyle, available_width: f32) -> f32 {
    let max_width = (available_width - style.margin_left - style.margin_right).max(0.0);
    style
        .specified_width
        .map(|width| width.min(max_width))
        .unwrap_or(max_width)
}

fn resolved_fixed_available_width(style: &ComputedStyle, viewport: LayoutViewport) -> f32 {
    let inset_left = style.inset_left.unwrap_or(0.0);
    let inset_right = style.inset_right.unwrap_or(0.0);
    (viewport.content_width() - inset_left - inset_right).max(0.0)
        + style.margin_left
        + style.margin_right
}

fn resolved_absolute_available_width(style: &ComputedStyle, container_width: f32) -> f32 {
    let inset_left = style.inset_left.unwrap_or(0.0);
    let inset_right = style.inset_right.unwrap_or(0.0);
    (container_width - inset_left - inset_right).max(0.0) + style.margin_left + style.margin_right
}

// ---------------------------------------------------------------------------
// Grid layout
// ---------------------------------------------------------------------------

struct GridItemSpec<'a> {
    element: ElementRef<'a>,
    style: ComputedStyle,
}

fn layout_grid_element_with_style(
    node: ElementRef<'_>,
    prepared: &PreparedDocument,
    style_model: &StyleModel,
    viewport: LayoutViewport,
    x: f32,
    y: f32,
    available_width: f32,
    style: ComputedStyle,
    inherited_absolute_containing_block: AbsoluteContainingBlock,
    inherited_has_positioned_ancestor: bool,
) -> (LayoutNode, f32) {
    let border_x = x + style.margin_left;
    let border_y = y + style.margin_top;
    let border_width = resolved_border_width(&style, available_width);
    let content_x = border_x + style.padding_left;
    let content_y = border_y + style.padding_top;
    let content_width = (border_width - style.padding_left - style.padding_right).max(0.0);
    let current_has_positioned_ancestor = if style.position == PositionMode::Static {
        inherited_has_positioned_ancestor
    } else {
        true
    };
    let current_absolute_containing_block = if current_has_positioned_ancestor {
        if style.position == PositionMode::Static {
            inherited_absolute_containing_block
        } else {
            AbsoluteContainingBlock {
                x: content_x,
                y: content_y,
                width: content_width,
                height: style
                    .specified_height
                    .unwrap_or(0.0)
                    .max(viewport.content_height()),
            }
        }
    } else {
        AbsoluteContainingBlock {
            x: content_x,
            y: content_y,
            width: content_width,
            height: style
                .specified_height
                .unwrap_or(0.0)
                .max(viewport.content_height()),
        }
    };

    // Collect grid items (skip text, filter positioned).
    let mut items = Vec::new();
    let mut positioned = Vec::new();
    for child in node.children() {
        if let Some(element) = ElementRef::wrap(child) {
            let child_style = compute_style(element, style_model, &style);
            if child_style.display == DisplayMode::None {
                continue;
            }
            if child_style.position == PositionMode::Fixed {
                positioned.push(PositionedElement::Fixed(element));
                continue;
            }
            if child_style.position == PositionMode::Absolute {
                positioned.push(PositionedElement::Absolute(element));
                continue;
            }
            items.push(GridItemSpec {
                element,
                style: child_style,
            });
        }
    }

    if items.is_empty() && positioned.is_empty() {
        let border_height = style.padding_top + style.padding_bottom;
        let outer_height = style.margin_top + border_height + style.margin_bottom;
        return (
            apply_relative_position_offset(LayoutNode {
                kind: LayoutNodeKind::Block,
                name: node.value().name().to_string(),
                repeat_on_page_break: false,
                repeat_at_page_end: false,
                text: None,
                asset_url: None,
                table_cell_rowspan: 1,
                x: border_x,
                y: border_y,
                width: border_width,
                height: border_height,
                style,
                children: Vec::new(),
            }),
            outer_height,
        );
    }

    // Resolve grid tracks.
    let column_count = resolve_grid_column_count(&style.grid_template_columns, &items);
    let column_widths =
        resolve_grid_track_sizes(&style.grid_template_columns, content_width, column_count, style.column_gap);

    // Place items into grid cells.
    let placements = place_grid_items(&items, column_count, &style);

    // Determine row count from placements.
    let row_count = placements
        .iter()
        .map(|p| p.row_end)
        .max()
        .unwrap_or(1);

    // Layout each item in its cell, collecting row heights.
    let mut row_heights = vec![0.0f32; row_count];
    let mut children = Vec::new();

    for (item_index, placement) in placements.iter().enumerate() {
        let item = &items[item_index];
        let col_start = placement.col_start;
        let col_end = placement.col_end.min(column_count);
        let cell_x = content_x
            + column_widths[..col_start].iter().sum::<f32>()
            + style.column_gap * col_start as f32;
        let cell_width: f32 = column_widths[col_start..col_end].iter().sum::<f32>()
            + style.column_gap * (col_end - col_start).saturating_sub(1) as f32;

        let (child_node, outer_height) = layout_block_child(
            item.element,
            prepared,
            style_model,
            viewport,
            cell_x,
            0.0, // y-position computed later
            cell_width,
            &style,
            current_absolute_containing_block,
            current_has_positioned_ancestor,
        );

        // Distribute height across spanned rows.
        let row_start = placement.row_start;
        let row_end = placement.row_end;
        let span_count = row_end - row_start;
        if span_count == 1 {
            row_heights[row_start] = row_heights[row_start].max(outer_height);
        } else {
            let current_total: f32 = row_heights[row_start..row_end].iter().sum();
            if current_total < outer_height {
                row_heights[row_end - 1] += outer_height - current_total;
            }
        }

        children.push((child_node, placement.clone()));
    }

    // Resolve explicit row heights from grid-template-rows.
    let resolved_row_heights = resolve_grid_row_heights(
        &style.grid_template_rows,
        &row_heights,
        row_count,
        style.specified_height,
        style.row_gap,
    );

    // Compute row y-offsets and position children.
    let mut row_offsets = Vec::with_capacity(row_count);
    let mut cursor_y = content_y;
    for (i, &rh) in resolved_row_heights.iter().enumerate() {
        row_offsets.push(cursor_y);
        cursor_y += rh;
        if i + 1 < row_count {
            cursor_y += style.row_gap;
        }
    }

    let mut positioned_children = Vec::new();
    for (mut child_node, placement) in children {
        let cell_y = row_offsets[placement.row_start];
        let delta_y = cell_y - child_node.y;
        shift_layout_node(&mut child_node, 0.0, delta_y);
        positioned_children.push(child_node);
    }

    let flow_content_height = (cursor_y - content_y).max(0.0);
    let content_height = style
        .specified_height
        .unwrap_or(flow_content_height)
        .max(flow_content_height);
    let positioned_anchor = if current_has_positioned_ancestor {
        AbsoluteContainingBlock {
            x: current_absolute_containing_block.x,
            y: current_absolute_containing_block.y,
            width: current_absolute_containing_block.width,
            height: if style.position == PositionMode::Static {
                current_absolute_containing_block.height
            } else {
                content_height
            },
        }
    } else {
        AbsoluteContainingBlock {
            x: content_x,
            y: content_y,
            width: content_width,
            height: content_height,
        }
    };
    positioned_children.extend(layout_positioned_children(
        &positioned,
        prepared,
        style_model,
        viewport,
        &style,
        positioned_anchor.x,
        positioned_anchor.y,
        positioned_anchor.width,
        positioned_anchor.height,
        current_absolute_containing_block,
        current_has_positioned_ancestor,
    ));

    let border_height = style.padding_top + content_height + style.padding_bottom;
    let outer_height = style.margin_top + border_height + style.margin_bottom;

    (
        apply_relative_position_offset(LayoutNode {
            kind: LayoutNodeKind::Block,
            name: node.value().name().to_string(),
            repeat_on_page_break: false,
            repeat_at_page_end: false,
            text: None,
            asset_url: None,
            table_cell_rowspan: 1,
            x: border_x,
            y: border_y,
            width: border_width,
            height: border_height,
            style,
            children: positioned_children,
        }),
        outer_height,
    )
}

#[derive(Debug, Clone)]
struct GridPlacement {
    col_start: usize,
    col_end: usize,
    row_start: usize,
    row_end: usize,
}

fn resolve_grid_column_count(
    template: &[GridTrackSize],
    items: &[GridItemSpec<'_>],
) -> usize {
    if !template.is_empty() {
        return template.len();
    }
    // Default: single column if no template, or infer from item count.
    items.len().max(1)
}

fn resolve_grid_track_sizes(
    template: &[GridTrackSize],
    available: f32,
    count: usize,
    gap: f32,
) -> Vec<f32> {
    if count == 0 {
        return Vec::new();
    }

    let total_gap = gap * count.saturating_sub(1) as f32;
    let available_for_tracks = (available - total_gap).max(0.0);

    if template.is_empty() {
        let share = available_for_tracks / count as f32;
        return vec![share; count];
    }

    let mut sizes = Vec::with_capacity(count);
    let mut fixed_total = 0.0f32;
    let mut fr_total = 0.0f32;

    for (i, track) in template.iter().enumerate() {
        if i >= count {
            break;
        }
        match track {
            GridTrackSize::Fixed(px) => {
                sizes.push(*px);
                fixed_total += *px;
            }
            GridTrackSize::Fraction(fr) => {
                sizes.push(*fr); // Placeholder, resolved below.
                fr_total += *fr;
            }
            GridTrackSize::Auto => {
                sizes.push(0.0); // Placeholder.
            }
        }
    }

    // Fill remaining columns with auto.
    while sizes.len() < count {
        sizes.push(0.0);
    }

    let remaining = (available_for_tracks - fixed_total).max(0.0);
    let auto_count = template
        .iter()
        .take(count)
        .filter(|t| matches!(t, GridTrackSize::Auto))
        .count()
        + (count.saturating_sub(template.len()));

    // Distribute remaining space to fr units first, then auto.
    if fr_total > 0.0 {
        let fr_unit = remaining / fr_total;
        for (i, track) in template.iter().enumerate().take(count) {
            if let GridTrackSize::Fraction(fr) = track {
                sizes[i] = fr_unit * fr;
            }
        }
        // Auto tracks get zero if fr consumed all space.
    } else if auto_count > 0 {
        let auto_share = remaining / auto_count as f32;
        for (i, track) in template.iter().enumerate().take(count) {
            if matches!(track, GridTrackSize::Auto) {
                sizes[i] = auto_share;
            }
        }
        for i in template.len()..count {
            sizes[i] = auto_share;
        }
    }

    sizes
}

fn resolve_grid_row_heights(
    template: &[GridTrackSize],
    content_heights: &[f32],
    row_count: usize,
    specified_height: Option<f32>,
    gap: f32,
) -> Vec<f32> {
    let mut heights = content_heights.to_vec();
    while heights.len() < row_count {
        heights.push(0.0);
    }

    // Apply explicit row sizes from template.
    for (i, track) in template.iter().enumerate() {
        if i >= row_count {
            break;
        }
        if let GridTrackSize::Fixed(px) = track {
            heights[i] = heights[i].max(*px);
        }
    }

    // If specified height, distribute remaining space to fr rows.
    if let Some(target_height) = specified_height {
        let total_gap = gap * row_count.saturating_sub(1) as f32;
        let current_total: f32 = heights.iter().sum::<f32>() + total_gap;
        let remaining = (target_height - current_total).max(0.0);
        let fr_total: f32 = template
            .iter()
            .take(row_count)
            .filter_map(|t| {
                if let GridTrackSize::Fraction(fr) = t {
                    Some(*fr)
                } else {
                    None
                }
            })
            .sum();
        if fr_total > 0.0 && remaining > 0.0 {
            let fr_unit = remaining / fr_total;
            for (i, track) in template.iter().enumerate().take(row_count) {
                if let GridTrackSize::Fraction(fr) = track {
                    heights[i] += fr_unit * fr;
                }
            }
        }
    }

    heights
}

fn place_grid_items(
    items: &[GridItemSpec<'_>],
    column_count: usize,
    container_style: &ComputedStyle,
) -> Vec<GridPlacement> {
    let mut placements = Vec::with_capacity(items.len());
    // Grid occupancy: grid[row][col] = true if occupied.
    let mut grid: Vec<Vec<bool>> = Vec::new();

    let auto_flow_row = container_style.grid_auto_flow == GridAutoFlow::Row;
    let mut auto_cursor_row = 0usize;
    let mut auto_cursor_col = 0usize;

    for item in items {
        let col_start = match item.style.grid_column_start {
            GridLine::Line(n) => Some((n - 1).max(0) as usize),
            GridLine::Auto => None,
        };
        let col_end = match item.style.grid_column_end {
            GridLine::Line(n) => Some((n - 1).max(0) as usize),
            GridLine::Auto => None,
        };
        let row_start = match item.style.grid_row_start {
            GridLine::Line(n) => Some((n - 1).max(0) as usize),
            GridLine::Auto => None,
        };
        let row_end = match item.style.grid_row_end {
            GridLine::Line(n) => Some((n - 1).max(0) as usize),
            GridLine::Auto => None,
        };

        let col_span = match (col_start, col_end) {
            (Some(s), Some(e)) if e > s => e - s,
            _ => 1,
        };
        let row_span = match (row_start, row_end) {
            (Some(s), Some(e)) if e > s => e - s,
            _ => 1,
        };

        if let (Some(cs), Some(rs)) = (col_start, row_start) {
            // Explicit placement.
            let ce = cs + col_span;
            let re = rs + row_span;
            ensure_grid_rows(&mut grid, re, column_count);
            mark_grid_cells(&mut grid, rs, re, cs, ce);
            placements.push(GridPlacement {
                col_start: cs,
                col_end: ce,
                row_start: rs,
                row_end: re,
            });
        } else {
            // Auto-placement.
            let cs = col_start.unwrap_or_else(|| {
                if auto_flow_row {
                    auto_cursor_col
                } else {
                    auto_cursor_row
                }
            });
            let rs = row_start.unwrap_or_else(|| {
                if auto_flow_row {
                    auto_cursor_row
                } else {
                    auto_cursor_col
                }
            });

            // Find next available slot.
            let (found_row, found_col) =
                find_next_available_slot(&grid, rs, cs, row_span, col_span, column_count);
            let re = found_row + row_span;
            let ce = (found_col + col_span).min(column_count);
            ensure_grid_rows(&mut grid, re, column_count);
            mark_grid_cells(&mut grid, found_row, re, found_col, ce);
            placements.push(GridPlacement {
                col_start: found_col,
                col_end: ce,
                row_start: found_row,
                row_end: re,
            });

            // Advance auto cursor.
            if auto_flow_row {
                auto_cursor_col = ce;
                if auto_cursor_col >= column_count {
                    auto_cursor_col = 0;
                    auto_cursor_row = found_row + 1;
                } else {
                    auto_cursor_row = found_row;
                }
            } else {
                auto_cursor_row = re;
                auto_cursor_col = found_col;
            }
        }
    }

    placements
}

fn ensure_grid_rows(grid: &mut Vec<Vec<bool>>, row_count: usize, col_count: usize) {
    while grid.len() < row_count {
        grid.push(vec![false; col_count]);
    }
}

fn mark_grid_cells(
    grid: &mut [Vec<bool>],
    row_start: usize,
    row_end: usize,
    col_start: usize,
    col_end: usize,
) {
    for row in grid.iter_mut().take(row_end).skip(row_start) {
        for col in col_start..col_end.min(row.len()) {
            row[col] = true;
        }
    }
}

fn find_next_available_slot(
    grid: &[Vec<bool>],
    start_row: usize,
    start_col: usize,
    row_span: usize,
    col_span: usize,
    column_count: usize,
) -> (usize, usize) {
    let mut row = start_row;
    let mut col = start_col;

    loop {
        if col + col_span > column_count {
            col = 0;
            row += 1;
            continue;
        }

        let mut fits = true;
        'check: for r in row..row + row_span {
            for c in col..col + col_span {
                if r < grid.len() && c < grid[r].len() && grid[r][c] {
                    fits = false;
                    break 'check;
                }
            }
        }

        if fits {
            return (row, col);
        }

        col += 1;
    }
}

// ---------------------------------------------------------------------------
// Grid CSS parsing helpers
// ---------------------------------------------------------------------------

fn parse_grid_track_list(value: &str, base_font_size: f32) -> Vec<GridTrackSize> {
    let normalized = value.trim();
    if normalized.is_empty() || normalized.eq_ignore_ascii_case("none") {
        return Vec::new();
    }

    let mut tracks = Vec::new();
    let mut cursor = 0usize;
    let bytes = normalized.as_bytes();

    while cursor < bytes.len() {
        // Skip whitespace.
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            break;
        }

        // Check for repeat().
        if normalized[cursor..].to_ascii_lowercase().starts_with("repeat(") {
            if let Some((repeat_tracks, next)) =
                parse_grid_repeat(&normalized[cursor..], base_font_size)
            {
                tracks.extend(repeat_tracks);
                cursor += next;
                continue;
            }
        }

        // Read one token.
        let token_start = cursor;
        while cursor < bytes.len() && !bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let token = &normalized[token_start..cursor];
        if let Some(track) = parse_single_grid_track(token, base_font_size) {
            tracks.push(track);
        }
    }

    tracks
}

fn parse_single_grid_track(token: &str, base_font_size: f32) -> Option<GridTrackSize> {
    let lowered = token.trim().to_ascii_lowercase();
    if lowered == "auto" {
        return Some(GridTrackSize::Auto);
    }
    if let Some(fr) = lowered.strip_suffix("fr") {
        if let Ok(value) = fr.trim().parse::<f32>() {
            if value >= 0.0 {
                return Some(GridTrackSize::Fraction(value));
            }
        }
        return None;
    }
    parse_length(token, base_font_size).map(|px| GridTrackSize::Fixed(px.max(0.0)))
}

fn parse_grid_repeat(value: &str, base_font_size: f32) -> Option<(Vec<GridTrackSize>, usize)> {
    let open = value.find('(')?;
    let close = value.rfind(')')?;
    if close <= open + 1 {
        return None;
    }
    let inner = &value[open + 1..close];
    let comma = inner.find(',')?;
    let count_str = inner[..comma].trim();
    let track_str = inner[comma + 1..].trim();

    let count = count_str.parse::<usize>().ok().filter(|&c| c > 0 && c <= 100)?;
    let track = parse_single_grid_track(track_str, base_font_size)?;

    Some((vec![track; count], close + 1))
}

fn parse_grid_line(value: &str) -> GridLine {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("auto") || trimmed.is_empty() {
        return GridLine::Auto;
    }
    if let Ok(n) = trimmed.parse::<i32>() {
        return GridLine::Line(n);
    }
    GridLine::Auto
}

fn parse_grid_line_shorthand(value: &str) -> (GridLine, GridLine) {
    if let Some((start, end)) = value.split_once('/') {
        (parse_grid_line(start), parse_grid_line(end))
    } else {
        (parse_grid_line(value), GridLine::Auto)
    }
}
