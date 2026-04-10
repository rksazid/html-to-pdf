use crate::{
    LayoutDocument, LayoutNode, LayoutNodeKind, PaginatedDocument, PaginatedPage, PositionMode,
};

pub fn paginate_layout_document(layout: &LayoutDocument) -> PaginatedDocument {
    let page_content_height = layout.viewport.content_height().max(1.0);
    let total_pages = ((layout.content_height / page_content_height).ceil() as usize).max(1);
    let fixed_nodes = collect_fixed_nodes(&layout.root);
    let mut pages = Vec::with_capacity(total_pages);

    for page_index in 0..total_pages {
        let page_start = layout.viewport.margin + (page_index as f32 * page_content_height);
        let page_end = page_start + page_content_height;
        let mut root = fragment_node(&layout.root, page_start, page_end, layout.viewport.margin)
            .unwrap_or_else(|| empty_fragment(&layout.root, layout.viewport.margin));
        let used_height = used_height(&root, layout.viewport.margin).min(page_content_height);
        root.children.extend(fixed_nodes.iter().cloned());

        pages.push(PaginatedPage {
            number: page_index + 1,
            root,
            used_height,
        });
    }

    PaginatedDocument {
        viewport: layout.viewport,
        pages,
        flow_height: layout.content_height,
    }
}

fn fragment_node(
    node: &LayoutNode,
    page_start: f32,
    page_end: f32,
    page_top: f32,
) -> Option<LayoutNode> {
    if node.style.position == PositionMode::Fixed {
        return None;
    }

    if !intersects_page(node, page_start, page_end) {
        return None;
    }

    if node.kind == LayoutNodeKind::Text {
        return fragment_text_node(node, page_start, page_end, page_top);
    }

    let top = node.y.max(page_start);
    let bottom = (node.y + node.height).min(page_end);
    let children = node
        .children
        .iter()
        .filter_map(|child| fragment_node(child, page_start, page_end, page_top))
        .collect::<Vec<_>>();
    let mut children = children;
    let page_bottom = page_top + (page_end - page_start);
    prepend_repeated_table_headers(node, &mut children, page_top);
    append_repeated_table_footers(node, &mut children, page_top, page_bottom, page_start);

    if !node.children.is_empty() && children.is_empty() && !node_has_visible_box(node) {
        return None;
    }

    let (y, height) = if children.is_empty() {
        let y = page_top + (top - page_start);
        let height = (bottom - top).max(0.0);
        (y, height)
    } else {
        fragment_bounds_from_children(node, &children, page_top + (top - page_start), page_top)
    };

    Some(LayoutNode {
        kind: node.kind,
        name: node.name.clone(),
        repeat_on_page_break: node.repeat_on_page_break,
        repeat_at_page_end: node.repeat_at_page_end,
        text: node.text.clone(),
        asset_url: node.asset_url.clone(),
        x: node.x,
        y,
        width: node.width,
        height,
        style: node.style.clone(),
        children,
    })
}

fn fragment_text_node(
    node: &LayoutNode,
    page_start: f32,
    page_end: f32,
    page_top: f32,
) -> Option<LayoutNode> {
    if node.y < page_start || node.y >= page_end {
        return None;
    }

    Some(LayoutNode {
        kind: node.kind,
        name: node.name.clone(),
        repeat_on_page_break: node.repeat_on_page_break,
        repeat_at_page_end: node.repeat_at_page_end,
        text: node.text.clone(),
        asset_url: node.asset_url.clone(),
        x: node.x,
        y: page_top + (node.y - page_start),
        width: node.width,
        height: node.height.min(page_end - node.y),
        style: node.style.clone(),
        children: Vec::new(),
    })
}

fn intersects_page(node: &LayoutNode, page_start: f32, page_end: f32) -> bool {
    let top = node.y;
    let bottom = node_extent_bottom(node);

    if node.height <= 0.0 {
        return top >= page_start && top < page_end;
    }

    top < page_end && bottom > page_start
}

fn node_extent_bottom(node: &LayoutNode) -> f32 {
    let mut bottom = node.y + node.height;

    for child in &node.children {
        bottom = bottom.max(node_extent_bottom(child));
    }

    bottom
}

fn node_has_visible_box(node: &LayoutNode) -> bool {
    node.style.background_color.is_some()
        || node.style.border_top_width > 0.0
        || node.style.border_right_width > 0.0
        || node.style.border_bottom_width > 0.0
        || node.style.border_left_width > 0.0
}

fn empty_fragment(node: &LayoutNode, page_top: f32) -> LayoutNode {
    LayoutNode {
        kind: node.kind,
        name: node.name.clone(),
        repeat_on_page_break: node.repeat_on_page_break,
        repeat_at_page_end: node.repeat_at_page_end,
        text: node.text.clone(),
        asset_url: node.asset_url.clone(),
        x: node.x,
        y: page_top,
        width: node.width,
        height: 0.0,
        style: node.style.clone(),
        children: Vec::new(),
    }
}

fn used_height(node: &LayoutNode, page_top: f32) -> f32 {
    let mut bottom = (node.y + node.height - page_top).max(0.0);

    for child in &node.children {
        bottom = bottom.max(used_height(child, page_top));
    }

    bottom
}

fn collect_fixed_nodes(node: &LayoutNode) -> Vec<LayoutNode> {
    let mut fixed_nodes = Vec::new();
    collect_fixed_nodes_into(node, &mut fixed_nodes);
    fixed_nodes
}

fn collect_fixed_nodes_into(node: &LayoutNode, fixed_nodes: &mut Vec<LayoutNode>) {
    if node.style.position == PositionMode::Fixed {
        fixed_nodes.push(node.clone());
        return;
    }

    for child in &node.children {
        collect_fixed_nodes_into(child, fixed_nodes);
    }
}

fn fragment_bounds_from_children(
    node: &LayoutNode,
    children: &[LayoutNode],
    fallback_y: f32,
    page_top: f32,
) -> (f32, f32) {
    let top = children
        .iter()
        .map(fragment_child_top)
        .fold(f32::INFINITY, f32::min)
        .max(page_top);
    let bottom = children
        .iter()
        .map(fragment_child_bottom)
        .fold(0.0, f32::max);
    let y = if top.is_finite() { top } else { fallback_y };
    let height = (bottom - y).max(0.0);

    if node.height <= 0.0 {
        (fallback_y, 0.0)
    } else {
        (y, height)
    }
}

fn fragment_child_top(node: &LayoutNode) -> f32 {
    (node.y - node.style.margin_top).max(0.0)
}

fn fragment_child_bottom(node: &LayoutNode) -> f32 {
    node.y + node.height + node.style.margin_bottom
}

fn prepend_repeated_table_headers(
    node: &LayoutNode,
    children: &mut Vec<LayoutNode>,
    page_top: f32,
) {
    if node.name != "table" || children.is_empty() {
        return;
    }

    if children.iter().any(|child| child.repeat_on_page_break) {
        return;
    }

    let header_rows = node
        .children
        .iter()
        .filter(|child| child.repeat_on_page_break)
        .cloned()
        .collect::<Vec<_>>();
    if header_rows.is_empty() {
        return;
    }

    let existing_top = children
        .iter()
        .map(fragment_child_top)
        .fold(f32::INFINITY, f32::min);
    if !existing_top.is_finite() {
        return;
    }

    let mut repeated_headers = Vec::new();
    let mut cursor_y = page_top;

    for header_row in header_rows {
        let mut clone = header_row;
        let desired_y = cursor_y + clone.style.margin_top;
        let delta_y = desired_y - clone.y;
        shift_fragment_node(&mut clone, 0.0, delta_y);
        cursor_y += clone.style.margin_top + clone.height + clone.style.margin_bottom;
        repeated_headers.push(clone);
    }

    let desired_body_top = cursor_y;
    if existing_top < desired_body_top {
        let offset = desired_body_top - existing_top;
        for child in children.iter_mut() {
            shift_fragment_node(child, 0.0, offset);
        }
    }

    repeated_headers.extend(std::mem::take(children));
    *children = repeated_headers;
}

fn append_repeated_table_footers(
    node: &LayoutNode,
    children: &mut Vec<LayoutNode>,
    page_top: f32,
    page_bottom: f32,
    page_start: f32,
) {
    if node.name != "table" || children.is_empty() || page_start <= node.y {
        return;
    }

    if children.iter().any(|child| child.repeat_at_page_end) {
        return;
    }

    let footer_rows = node
        .children
        .iter()
        .filter(|child| child.repeat_at_page_end)
        .cloned()
        .collect::<Vec<_>>();
    if footer_rows.is_empty() {
        return;
    }

    let footer_total_height = footer_rows
        .iter()
        .map(|row| row.style.margin_top + row.height + row.style.margin_bottom)
        .sum::<f32>();
    let existing_bottom = children
        .iter()
        .map(fragment_child_bottom)
        .fold(0.0, f32::max);
    let desired_footer_top = (page_bottom - footer_total_height).max(page_top);

    if existing_bottom > desired_footer_top {
        return;
    }

    let mut repeated_footers = Vec::new();
    let mut cursor_y = desired_footer_top;

    for footer_row in footer_rows {
        let mut clone = footer_row;
        let desired_y = cursor_y + clone.style.margin_top;
        let delta_y = desired_y - clone.y;
        shift_fragment_node(&mut clone, 0.0, delta_y);
        cursor_y += clone.style.margin_top + clone.height + clone.style.margin_bottom;
        repeated_footers.push(clone);
    }

    children.extend(repeated_footers);
}

fn shift_fragment_node(node: &mut LayoutNode, delta_x: f32, delta_y: f32) {
    node.x += delta_x;
    node.y += delta_y;

    for child in &mut node.children {
        shift_fragment_node(child, delta_x, delta_y);
    }
}
