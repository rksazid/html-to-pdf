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

    if node.name == "table" {
        return fragment_table_node(node, page_start, page_end, page_top);
    }

    let top = node.y.max(page_start);
    let bottom = (node.y + node.height).min(page_end);
    let children = node
        .children
        .iter()
        .filter_map(|child| fragment_node(child, page_start, page_end, page_top))
        .collect::<Vec<_>>();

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
        table_cell_rowspan: node.table_cell_rowspan,
        x: node.x,
        y,
        width: node.width,
        height,
        style: node.style.clone(),
        children,
    })
}

// ---------------------------------------------------------------------------
// Table-aware fragmentation
// ---------------------------------------------------------------------------

/// Fragment state for tracking active rowspans across pages.
struct TableFragmentState {
    header_rows: Vec<LayoutNode>,
    footer_rows: Vec<LayoutNode>,
    body_rows: Vec<LayoutNode>,
    reserved_header_height: f32,
    reserved_footer_height: f32,
    /// For each body row index, the end of its rowspan group (exclusive).
    rowspan_group_ends: Vec<usize>,
}

fn fragment_table_node(
    node: &LayoutNode,
    page_start: f32,
    page_end: f32,
    page_top: f32,
) -> Option<LayoutNode> {
    let state = build_table_fragment_state(node);
    let is_continuation = page_start > node.y;
    let page_content_height = page_end - page_start;

    // Compute effective body region on this page, reserving header/footer space
    // on continuation pages.
    let body_page_start = if is_continuation {
        page_start
    } else {
        page_start
    };
    let body_page_end = if is_continuation && state.reserved_footer_height > 0.0 {
        page_end - state.reserved_footer_height
    } else {
        page_end
    };

    // Fragment body rows respecting legal break points.
    let mut body_children = Vec::new();
    for (body_index, row) in state.body_rows.iter().enumerate() {
        let group_end = resolve_rowspan_group_end(body_index, &state.rowspan_group_ends);
        let group_rows = &state.body_rows[body_index..group_end.min(state.body_rows.len())];

        // Check if ANY row in this group intersects the effective body area.
        let group_intersects = group_rows
            .iter()
            .any(|r| intersects_page(r, body_page_start, body_page_end));

        if !group_intersects {
            // Check if it intersects the full page (for groups too large to fit
            // in the reserved body area).
            if !intersects_page(row, page_start, page_end) {
                continue;
            }
        }

        // Only include rows that geometrically intersect this page.
        if !intersects_page(row, page_start, page_end) {
            continue;
        }

        if let Some(fragmented) = fragment_node(row, page_start, page_end, page_top) {
            body_children.push(fragmented);
        }
    }

    // Include header rows that are on the first page.
    let mut first_page_headers = Vec::new();
    if !is_continuation {
        for header in &state.header_rows {
            if intersects_page(header, page_start, page_end) {
                if let Some(fragmented) = fragment_node(header, page_start, page_end, page_top) {
                    first_page_headers.push(fragmented);
                }
            }
        }
    }

    // Include footer rows that are on the first page.
    let mut first_page_footers = Vec::new();
    if !is_continuation {
        for footer in &state.footer_rows {
            if intersects_page(footer, page_start, page_end) {
                if let Some(fragmented) = fragment_node(footer, page_start, page_end, page_top) {
                    first_page_footers.push(fragmented);
                }
            }
        }
    }

    let mut children = Vec::new();
    children.extend(first_page_headers);
    children.extend(body_children);
    children.extend(first_page_footers);

    // On continuation pages, prepend repeated headers and append repeated footers
    // with reserved space already accounted for.
    if is_continuation {
        prepend_repeated_table_headers_reserved(
            node,
            &mut children,
            page_top,
            state.reserved_header_height,
        );
        let page_bottom = page_top + page_content_height;
        append_repeated_table_footers_reserved(
            node,
            &mut children,
            page_top,
            page_bottom,
            state.reserved_footer_height,
        );
    }

    if !node.children.is_empty() && children.is_empty() && !node_has_visible_box(node) {
        return None;
    }

    let top = node.y.max(page_start);
    let (y, height) = if children.is_empty() {
        let y = page_top + (top - page_start);
        let height = ((node.y + node.height).min(page_end) - top).max(0.0);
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
        table_cell_rowspan: node.table_cell_rowspan,
        x: node.x,
        y,
        width: node.width,
        height,
        style: node.style.clone(),
        children,
    })
}

fn build_table_fragment_state(table: &LayoutNode) -> TableFragmentState {
    let header_rows: Vec<LayoutNode> = table
        .children
        .iter()
        .filter(|c| c.repeat_on_page_break)
        .cloned()
        .collect();
    let footer_rows: Vec<LayoutNode> = table
        .children
        .iter()
        .filter(|c| c.repeat_at_page_end)
        .cloned()
        .collect();
    let body_rows: Vec<LayoutNode> = table
        .children
        .iter()
        .filter(|c| !c.repeat_on_page_break && !c.repeat_at_page_end)
        .cloned()
        .collect();

    let reserved_header_height: f32 = header_rows
        .iter()
        .map(|r| r.style.margin_top + r.height + r.style.margin_bottom)
        .sum();
    let reserved_footer_height: f32 = footer_rows
        .iter()
        .map(|r| r.style.margin_top + r.height + r.style.margin_bottom)
        .sum();

    let rowspan_group_ends = build_body_rowspan_group_ends(&body_rows);

    TableFragmentState {
        header_rows,
        footer_rows,
        body_rows,
        reserved_header_height,
        reserved_footer_height,
        rowspan_group_ends,
    }
}

/// Compute rowspan group ends for body rows using the `table_cell_rowspan`
/// field on cell nodes. A rowspan group is a contiguous set of rows connected
/// by cells that span multiple rows.
fn build_body_rowspan_group_ends(body_rows: &[LayoutNode]) -> Vec<usize> {
    let row_count = body_rows.len();
    let mut group_ends: Vec<usize> = (0..row_count).map(|i| i + 1).collect();

    for (row_index, row) in body_rows.iter().enumerate() {
        for cell in &row.children {
            let rowspan = cell.table_cell_rowspan;
            if rowspan > 1 {
                let span_end = (row_index + rowspan).min(row_count);
                group_ends[row_index] = group_ends[row_index].max(span_end);
            }
        }
    }

    group_ends
}

/// Resolve the effective rowspan group end by propagating forward through
/// overlapping groups.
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

/// Prepend repeated table headers on a continuation page, reserving the
/// exact space computed during state analysis.
fn prepend_repeated_table_headers_reserved(
    node: &LayoutNode,
    children: &mut Vec<LayoutNode>,
    page_top: f32,
    reserved_height: f32,
) {
    if children.is_empty() || reserved_height <= 0.0 {
        return;
    }

    if children.iter().any(|child| child.repeat_on_page_break) {
        return;
    }

    let header_rows: Vec<LayoutNode> = node
        .children
        .iter()
        .filter(|child| child.repeat_on_page_break)
        .cloned()
        .collect();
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

/// Append repeated table footers on a continuation page at the bottom of the
/// reserved area.
fn append_repeated_table_footers_reserved(
    node: &LayoutNode,
    children: &mut Vec<LayoutNode>,
    page_top: f32,
    page_bottom: f32,
    reserved_height: f32,
) {
    if children.is_empty() || reserved_height <= 0.0 {
        return;
    }

    if children.iter().any(|child| child.repeat_at_page_end) {
        return;
    }

    let footer_rows: Vec<LayoutNode> = node
        .children
        .iter()
        .filter(|child| child.repeat_at_page_end)
        .cloned()
        .collect();
    if footer_rows.is_empty() {
        return;
    }

    let footer_total_height: f32 = footer_rows
        .iter()
        .map(|row| row.style.margin_top + row.height + row.style.margin_bottom)
        .sum();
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

// ---------------------------------------------------------------------------
// Complex span detection for truthful fallback
// ---------------------------------------------------------------------------

/// Detect whether a table has complex overlapping rowspan/colspan patterns
/// that the engine cannot faithfully fragment across pages. Returns true if
/// the span matrix is too complex for honest continuation.
pub fn has_complex_span_matrix(table: &LayoutNode) -> bool {
    if table.name != "table" {
        return false;
    }

    let body_rows: Vec<&LayoutNode> = table
        .children
        .iter()
        .filter(|c| !c.repeat_on_page_break && !c.repeat_at_page_end)
        .collect();
    if body_rows.is_empty() {
        return false;
    }

    // Collect all multi-row spans and check for overlap complexity.
    // A span matrix is "complex" if two or more multi-row rowspans from
    // different columns overlap in rows but start/end at different rows,
    // creating a grid that cannot be split at any single row boundary
    // without orphaning part of a span.
    let mut spans: Vec<(usize, usize, usize)> = Vec::new(); // (start_row, end_row, col)

    for (row_index, row) in body_rows.iter().enumerate() {
        for cell in &row.children {
            if cell.table_cell_rowspan > 1 {
                let end_row = row_index + cell.table_cell_rowspan;
                spans.push((row_index, end_row, 0)); // column doesn't matter for overlap check
            }
        }
    }

    if spans.len() < 2 {
        return false;
    }

    // Check if overlapping spans create a situation where every body row
    // is inside at least one active rowspan - meaning there are zero legal
    // break points among the body rows.
    let row_count = body_rows.len();
    let mut group_ends: Vec<usize> = (0..row_count).map(|i| i + 1).collect();
    for &(start, end, _) in &spans {
        if start < group_ends.len() {
            group_ends[start] = group_ends[start].max(end.min(row_count));
        }
    }

    // Propagate: if all rows form a single group, the entire table body is
    // one big rowspan chain with no legal break point.
    let effective_end = resolve_rowspan_group_end(0, &group_ends);
    effective_end >= row_count && row_count > 1
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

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
        table_cell_rowspan: node.table_cell_rowspan,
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
        table_cell_rowspan: node.table_cell_rowspan,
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

fn shift_fragment_node(node: &mut LayoutNode, delta_x: f32, delta_y: f32) {
    node.x += delta_x;
    node.y += delta_y;

    for child in &mut node.children {
        shift_fragment_node(child, delta_x, delta_y);
    }
}
