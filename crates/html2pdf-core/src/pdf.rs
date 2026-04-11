use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Write as _;

use ttf_parser::Face;

use crate::{
    Color, ComputedStyle, LayoutNode, LayoutNodeKind, PaginatedDocument, PreparedFont,
    PreparedImage,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum BasePdfFontKey {
    Helvetica,
    HelveticaBold,
    HelveticaOblique,
    HelveticaBoldOblique,
    TimesRoman,
    TimesBold,
    TimesItalic,
    TimesBoldItalic,
    Courier,
    CourierBold,
    CourierOblique,
    CourierBoldOblique,
}

impl BasePdfFontKey {
    fn base_font_name(&self) -> &'static str {
        match self {
            Self::Helvetica => "Helvetica",
            Self::HelveticaBold => "Helvetica-Bold",
            Self::HelveticaOblique => "Helvetica-Oblique",
            Self::HelveticaBoldOblique => "Helvetica-BoldOblique",
            Self::TimesRoman => "Times-Roman",
            Self::TimesBold => "Times-Bold",
            Self::TimesItalic => "Times-Italic",
            Self::TimesBoldItalic => "Times-BoldItalic",
            Self::Courier => "Courier",
            Self::CourierBold => "Courier-Bold",
            Self::CourierOblique => "Courier-Oblique",
            Self::CourierBoldOblique => "Courier-BoldOblique",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PdfFontRef {
    Base(BasePdfFontKey),
    Embedded(usize),
}

#[derive(Debug, Clone, Copy)]
struct FontObjectIds {
    font_id: usize,
    descriptor_id: Option<usize>,
    file_id: Option<usize>,
}

#[derive(Debug, Clone)]
struct EmbeddedFontSubset {
    first_char: u8,
    last_char: u8,
    /// Sorted list of original glyph IDs to keep (always includes glyph 0).
    glyph_ids: Vec<u16>,
    /// Map from original glyph ID to new sequential glyph ID.
    old_to_new: HashMap<u16, u16>,
    /// Map from character code (byte) to new glyph ID, for cmap rebuilding.
    char_to_new_glyph: HashMap<u8, u16>,
}

#[derive(Debug, Clone)]
struct TextRun {
    text: String,
    x: f32,
    y: f32,
    font_size: f32,
    font_ref: PdfFontRef,
    color: Color,
}

#[derive(Debug, Clone)]
struct RectRun {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: Color,
}

#[derive(Debug, Clone)]
struct ImageRun {
    asset_url: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[derive(Debug, Clone)]
enum PaintOp {
    Rect(RectRun),
    Text(TextRun),
    Image(ImageRun),
}

pub fn render_pdf_document(
    document: &PaginatedDocument,
    images: &[PreparedImage],
    fonts: &[PreparedFont],
) -> Vec<u8> {
    let page_paints = document
        .pages
        .iter()
        .map(|page| {
            let mut ops = Vec::new();
            collect_paint_ops(&page.root, fonts, &mut ops);
            ops
        })
        .collect::<Vec<_>>();
    let page_count = document.pages.len();
    let mut used_fonts = Vec::new();

    for ops in &page_paints {
        for op in ops {
            if let PaintOp::Text(run) = op {
                if !used_fonts.contains(&run.font_ref) {
                    used_fonts.push(run.font_ref);
                }
            }
        }
    }

    let mut next_object_id = 3 + (page_count * 2);
    let mut font_object_ids = HashMap::new();
    for font_ref in &used_fonts {
        let ids = match font_ref {
            PdfFontRef::Base(_) => {
                let ids = FontObjectIds {
                    font_id: next_object_id,
                    descriptor_id: None,
                    file_id: None,
                };
                next_object_id += 1;
                ids
            }
            PdfFontRef::Embedded(_) => {
                let ids = FontObjectIds {
                    font_id: next_object_id,
                    descriptor_id: Some(next_object_id + 1),
                    file_id: Some(next_object_id + 2),
                };
                next_object_id += 3;
                ids
            }
        };
        font_object_ids.insert(*font_ref, ids);
    }
    let embedded_font_subsets = collect_embedded_font_subsets(&page_paints, fonts);

    let mut used_images = Vec::new();
    let mut image_object_ids = HashMap::new();

    for ops in &page_paints {
        for op in ops {
            if let PaintOp::Image(run) = op {
                if image_object_ids.contains_key(&run.asset_url) {
                    continue;
                }
                if let Some(image) = images
                    .iter()
                    .find(|image| image.resolved_url == run.asset_url)
                {
                    image_object_ids.insert(run.asset_url.clone(), next_object_id);
                    used_images.push(image);
                    next_object_id += 1;
                }
            }
        }
    }

    let mut objects = Vec::new();
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());

    let kids = (0..page_count)
        .map(|index| format!("{} 0 R", 3 + (index * 2)))
        .collect::<Vec<_>>()
        .join(" ");
    objects.push(format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids, page_count).into_bytes());

    for (index, ops) in page_paints.iter().enumerate() {
        let page_id = 3 + (index * 2);
        let content_id = page_id + 1;
        let font_entries = page_font_resource_entries(ops, &font_object_ids);
        let xobject_entries = page_image_resource_entries(ops, &image_object_ids);
        let resources = if xobject_entries.is_empty() {
            format!("<< /Font << {} >>", font_entries)
        } else {
            format!(
                "<< /Font << {} >> /XObject << {} >> >>",
                font_entries, xobject_entries
            )
        };
        let page_object = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Contents {} 0 R /Resources {} >>",
            format_number(document.viewport.page_width),
            format_number(document.viewport.page_height),
            content_id,
            resources
        );
        objects.push(page_object.into_bytes());

        let content_stream = build_page_stream(
            ops,
            document.viewport.page_height,
            &font_object_ids,
            &image_object_ids,
        );
        let mut content_object =
            format!("<< /Length {} >>\nstream\n", content_stream.len()).into_bytes();
        content_object.extend_from_slice(&content_stream);
        content_object.extend_from_slice(b"endstream");
        objects.push(content_object);
    }

    for font_ref in &used_fonts {
        match font_ref {
            PdfFontRef::Base(font_key) => {
                objects.push(
                    format!(
                        "<< /Type /Font /Subtype /Type1 /BaseFont /{} /Encoding /WinAnsiEncoding >>",
                        font_key.base_font_name()
                    )
                    .into_bytes(),
                );
            }
            PdfFontRef::Embedded(index) => {
                let prepared_font = &fonts[*index];
                let ids = font_object_ids.get(font_ref).unwrap();
                let default_subset = EmbeddedFontSubset {
                    first_char: 32,
                    last_char: 32,
                    glyph_ids: vec![0],
                    old_to_new: HashMap::new(),
                    char_to_new_glyph: HashMap::new(),
                };
                let subset = embedded_font_subsets
                    .get(index)
                    .unwrap_or(&default_subset);
                objects.push(build_embedded_font_object(prepared_font, ids, subset));
                objects.push(build_font_descriptor_object(prepared_font, ids));
                objects.push(build_font_file_object(prepared_font, subset));
            }
        }
    }

    for image in used_images {
        let mut image_object = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length {} >>\nstream\n",
            image.width,
            image.height,
            image.pixels.len()
        )
        .into_bytes();
        image_object.extend_from_slice(&image.pixels);
        image_object.extend_from_slice(b"\nendstream");
        objects.push(image_object);
    }

    build_pdf_bytes(objects)
}

fn collect_paint_ops(node: &LayoutNode, fonts: &[PreparedFont], ops: &mut Vec<PaintOp>) {
    collect_box_paint_ops(node, ops);

    match node.kind {
        LayoutNodeKind::Text => {
            if let Some(text) = &node.text {
                if !text.is_empty() {
                    ops.push(PaintOp::Text(TextRun {
                        text: text.clone(),
                        x: node.x,
                        y: node.y,
                        font_size: node.style.font_size,
                        font_ref: resolve_pdf_font(&node.style, fonts),
                        color: node.style.text_color,
                    }));
                }
            }
        }
        LayoutNodeKind::Image => {
            if let Some(asset_url) = &node.asset_url {
                if node.width > 0.0 && node.height > 0.0 {
                    ops.push(PaintOp::Image(ImageRun {
                        asset_url: asset_url.clone(),
                        x: node.x,
                        y: node.y,
                        width: node.width,
                        height: node.height,
                    }));
                }
            }
        }
        _ => {}
    }

    for child in &node.children {
        collect_paint_ops(child, fonts, ops);
    }
}

fn collect_box_paint_ops(node: &LayoutNode, ops: &mut Vec<PaintOp>) {
    if node.kind == LayoutNodeKind::Text || node.width <= 0.0 || node.height <= 0.0 {
        return;
    }

    if let Some(color) = node.style.background_color {
        ops.push(PaintOp::Rect(RectRun {
            x: node.x,
            y: node.y,
            width: node.width,
            height: node.height,
            color,
        }));
    }

    push_border_rect(
        ops,
        node.x,
        node.y,
        node.width,
        node.style.border_top_width.min(node.height),
        node.style.border_top_color.unwrap_or(node.style.text_color),
    );
    push_border_rect(
        ops,
        (node.x + node.width - node.style.border_right_width).max(node.x),
        node.y,
        node.style.border_right_width.min(node.width),
        node.height,
        node.style
            .border_right_color
            .unwrap_or(node.style.text_color),
    );
    push_border_rect(
        ops,
        node.x,
        (node.y + node.height - node.style.border_bottom_width).max(node.y),
        node.width,
        node.style.border_bottom_width.min(node.height),
        node.style
            .border_bottom_color
            .unwrap_or(node.style.text_color),
    );
    push_border_rect(
        ops,
        node.x,
        node.y,
        node.style.border_left_width.min(node.width),
        node.height,
        node.style
            .border_left_color
            .unwrap_or(node.style.text_color),
    );
}

fn push_border_rect(ops: &mut Vec<PaintOp>, x: f32, y: f32, width: f32, height: f32, color: Color) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }

    ops.push(PaintOp::Rect(RectRun {
        x,
        y,
        width,
        height,
        color,
    }));
}

fn page_font_resource_entries(
    ops: &[PaintOp],
    font_object_ids: &HashMap<PdfFontRef, FontObjectIds>,
) -> String {
    let mut refs = Vec::new();

    for op in ops {
        if let PaintOp::Text(run) = op {
            if !refs.contains(&run.font_ref) {
                refs.push(run.font_ref);
            }
        }
    }

    refs.into_iter()
        .filter_map(|font_ref| {
            let ids = font_object_ids.get(&font_ref)?;
            Some(format!("/{} {} 0 R", font_name(ids.font_id), ids.font_id))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn page_image_resource_entries(
    ops: &[PaintOp],
    image_object_ids: &HashMap<String, usize>,
) -> String {
    let mut names = Vec::new();

    for op in ops {
        if let PaintOp::Image(run) = op {
            if let Some(object_id) = image_object_ids.get(&run.asset_url) {
                let name = image_name(*object_id);
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }

    names
        .into_iter()
        .filter_map(|name| {
            let asset_url = image_object_ids.iter().find_map(|(asset_url, object_id)| {
                (image_name(*object_id) == name).then_some(asset_url)
            })?;
            let object_id = image_object_ids.get(asset_url)?;
            Some(format!("/{name} {} 0 R", object_id))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_page_stream(
    ops: &[PaintOp],
    page_height: f32,
    font_object_ids: &HashMap<PdfFontRef, FontObjectIds>,
    image_object_ids: &HashMap<String, usize>,
) -> Vec<u8> {
    let mut stream = String::new();

    for op in ops {
        match op {
            PaintOp::Rect(run) => {
                let _ = writeln!(
                    stream,
                    "{} {} {} rg {} {} {} {} re f",
                    format_color_component(run.color.red),
                    format_color_component(run.color.green),
                    format_color_component(run.color.blue),
                    format_number(run.x),
                    format_number(pdf_box_y(run.y, run.height, page_height)),
                    format_number(run.width),
                    format_number(run.height),
                );
            }
            PaintOp::Text(run) => {
                if let Some(ids) = font_object_ids.get(&run.font_ref) {
                    let _ = writeln!(
                        stream,
                        "{} {} {} rg BT /{} {} Tf 1 0 0 1 {} {} Tm ({}) Tj ET",
                        format_color_component(run.color.red),
                        format_color_component(run.color.green),
                        format_color_component(run.color.blue),
                        font_name(ids.font_id),
                        format_number(run.font_size),
                        format_number(run.x),
                        format_number(pdf_text_y(run, page_height)),
                        escape_pdf_text(&run.text)
                    );
                }
            }
            PaintOp::Image(run) => {
                if let Some(object_id) = image_object_ids.get(&run.asset_url) {
                    let _ = writeln!(
                        stream,
                        "q {} 0 0 {} {} {} cm /{} Do Q",
                        format_number(run.width),
                        format_number(run.height),
                        format_number(run.x),
                        format_number(pdf_image_y(run, page_height)),
                        image_name(*object_id)
                    );
                }
            }
        }
    }

    stream.into_bytes()
}

fn build_embedded_font_object(
    font: &PreparedFont,
    ids: &FontObjectIds,
    subset: &EmbeddedFontSubset,
) -> Vec<u8> {
    let start_index = subset.first_char.saturating_sub(32) as usize;
    let end_index = subset.last_char.saturating_sub(32) as usize;
    let widths = font
        .widths
        .get(start_index..=end_index)
        .unwrap_or(&font.widths[..1])
        .iter()
        .map(|width| width.to_string())
        .collect::<Vec<_>>()
        .join(" ");

    format!(
        "<< /Type /Font /Subtype /TrueType /BaseFont /{} /FirstChar {} /LastChar {} /Widths [{}] /FontDescriptor {} 0 R /Encoding /WinAnsiEncoding >>",
        font.post_script_name,
        subset.first_char,
        subset.last_char,
        widths,
        ids.descriptor_id.unwrap()
    )
    .into_bytes()
}

fn build_font_descriptor_object(font: &PreparedFont, ids: &FontObjectIds) -> Vec<u8> {
    let family = classify_font_family(&font.family);
    let mut flags = 32;

    if font.monospaced {
        flags |= 1;
    }
    if family == "serif" {
        flags |= 2;
    }
    if font.italic || font.italic_angle != 0.0 {
        flags |= 64;
    }

    let ascent = scale_signed_metric(font.ascender, font.units_per_em);
    let descent = scale_signed_metric(font.descender, font.units_per_em);
    let cap_height = scale_signed_metric(font.bbox_top.max(font.ascender), font.units_per_em);
    let italic_angle = if font.italic_angle == 0.0 && font.italic {
        -12.0
    } else {
        font.italic_angle
    };

    format!(
        "<< /Type /FontDescriptor /FontName /{} /Flags {} /FontBBox [{} {} {} {}] /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV {} /FontFile2 {} 0 R >>",
        font.post_script_name,
        flags,
        scale_signed_metric(font.bbox_left, font.units_per_em),
        scale_signed_metric(font.bbox_bottom, font.units_per_em),
        scale_signed_metric(font.bbox_right, font.units_per_em),
        scale_signed_metric(font.bbox_top, font.units_per_em),
        format_number(italic_angle),
        ascent,
        descent,
        cap_height,
        if font.weight >= 600 { 120 } else { 80 },
        ids.file_id.unwrap()
    )
    .into_bytes()
}

fn build_font_file_object(font: &PreparedFont, subset: &EmbeddedFontSubset) -> Vec<u8> {
    let data = subset_embedded_font_data(font, subset).unwrap_or_else(|| font.data.clone());
    let mut object = format!(
        "<< /Length {} /Length1 {} >>\nstream\n",
        data.len(),
        data.len()
    )
    .into_bytes();
    object.extend_from_slice(&data);
    object.extend_from_slice(b"\nendstream");
    object
}

fn subset_embedded_font_data(font: &PreparedFont, subset: &EmbeddedFontSubset) -> Option<Vec<u8>> {
    if subset.glyph_ids.len() <= 1 {
        return None;
    }

    subset_sfnt_by_glyph_ids(&font.data, &subset.glyph_ids, &subset.old_to_new, &subset.char_to_new_glyph).ok()
}

/// Subset a TrueType font to contain only the specified glyph IDs, remapping
/// glyph IDs to sequential values. Rebuilds glyf, loca, hmtx, cmap, and maxp
/// tables.
fn subset_sfnt_by_glyph_ids(
    data: &[u8],
    keep_glyphs: &[u16],
    old_to_new: &HashMap<u16, u16>,
    char_to_new_glyph: &HashMap<u8, u16>,
) -> std::result::Result<Vec<u8>, ()> {
    if data.len() < 12 || keep_glyphs.is_empty() {
        return Err(());
    }

    let flavor = read_u32_be(data, 0).ok_or(())?;
    let num_tables = read_u16_be(data, 4).ok_or(())? as usize;
    let directory_len = 12usize
        .checked_add(num_tables.checked_mul(16).ok_or(())?)
        .ok_or(())?;
    if directory_len > data.len() {
        return Err(());
    }

    let mut tables = Vec::with_capacity(num_tables);
    for index in 0..num_tables {
        let entry = 12 + index * 16;
        let tag = read_u32_be(data, entry).ok_or(())?;
        let checksum = read_u32_be(data, entry + 4).ok_or(())?;
        let offset = read_u32_be(data, entry + 8).ok_or(())? as usize;
        let length = read_u32_be(data, entry + 12).ok_or(())? as usize;
        let end = offset.checked_add(length).ok_or(())?;
        if end > data.len() {
            return Err(());
        }
        tables.push(SfntTable {
            tag,
            data: data[offset..end].to_vec(),
            checksum,
        });
    }

    let glyf_index = tables.iter().position(|t| t.tag == TAG_GLYF).ok_or(())?;
    let loca_index = tables.iter().position(|t| t.tag == TAG_LOCA).ok_or(())?;
    let head_index = tables.iter().position(|t| t.tag == TAG_HEAD).ok_or(())?;

    let head_data = &tables[head_index].data;
    let index_to_loc_format = read_i16_be(head_data, 50).ok_or(())?;
    let loca_offsets = parse_loca_offsets(&tables[loca_index].data, index_to_loc_format)?;
    if loca_offsets.len() < 2 {
        return Err(());
    }

    let glyf_data = &tables[glyf_index].data;
    let original_glyph_count = loca_offsets.len() - 1;
    let new_glyph_count = keep_glyphs.len();

    if new_glyph_count >= original_glyph_count {
        return Ok(data.to_vec());
    }

    // Build new glyf table with only kept glyphs, remapping composite references.
    let mut new_glyf = Vec::new();
    let mut new_loca_offsets = Vec::with_capacity(new_glyph_count + 1);

    for &old_glyph_id in keep_glyphs {
        new_loca_offsets.push(new_glyf.len() as u32);
        let gid = old_glyph_id as usize;
        if gid >= original_glyph_count {
            continue;
        }

        let start = loca_offsets[gid] as usize;
        let end = loca_offsets[gid + 1] as usize;
        if start >= end || start >= glyf_data.len() || end > glyf_data.len() {
            // Empty glyph (e.g., space) — just add no data, the loca entries
            // will be equal indicating a zero-length glyph.
            continue;
        }

        let mut glyph_bytes = glyf_data[start..end].to_vec();

        // If this is a composite glyph, remap component glyph ID references.
        if glyph_bytes.len() >= 2 {
            let num_contours = i16::from_be_bytes([glyph_bytes[0], glyph_bytes[1]]);
            if num_contours < 0 {
                remap_composite_glyph_refs(&mut glyph_bytes, old_to_new);
            }
        }

        new_glyf.extend_from_slice(&glyph_bytes);
        // Pad to 2-byte boundary for loca short format compatibility.
        if new_glyf.len() % 2 != 0 {
            new_glyf.push(0);
        }
    }
    new_loca_offsets.push(new_glyf.len() as u32);

    // Build new loca table.
    let new_loca = build_loca_from_offsets(&new_loca_offsets, index_to_loc_format)?;

    // Build new hmtx table (only kept glyphs).
    let hmtx_index = tables.iter().position(|t| t.tag == TAG_HMTX);
    if let Some(hi) = hmtx_index {
        let hhea_index = tables.iter().position(|t| t.tag == TAG_HHEA);
        let num_h_metrics = hhea_index
            .and_then(|i| read_u16_be(&tables[i].data, 34))
            .unwrap_or(original_glyph_count as u16) as usize;
        tables[hi].data = build_subsetted_hmtx(
            &tables[hi].data,
            keep_glyphs,
            num_h_metrics,
            original_glyph_count,
        );
        // Update hhea numberOfHMetrics to new glyph count.
        if let Some(i) = hhea_index {
            if tables[i].data.len() >= 36 {
                let new_count = (new_glyph_count as u16).to_be_bytes();
                tables[i].data[34] = new_count[0];
                tables[i].data[35] = new_count[1];
            }
        }
    }

    // Build new cmap table mapping ASCII char codes → new glyph IDs.
    let cmap_index = tables.iter().position(|t| t.tag == TAG_CMAP);
    if let Some(ci) = cmap_index {
        tables[ci].data = build_subsetted_cmap(char_to_new_glyph);
    }

    // Update maxp numGlyphs.
    let maxp_index = tables.iter().position(|t| t.tag == TAG_MAXP);
    if let Some(mi) = maxp_index {
        if tables[mi].data.len() >= 6 {
            let count_bytes = (new_glyph_count as u16).to_be_bytes();
            tables[mi].data[4] = count_bytes[0];
            tables[mi].data[5] = count_bytes[1];
        }
    }

    // Update head indexToLocFormat if needed.
    // Use short format (0) if all offsets fit in u16 after /2.
    let use_short = new_loca_offsets.iter().all(|&o| o % 2 == 0 && o / 2 <= u16::MAX as u32);
    let new_loc_format: i16 = if use_short { 0 } else { 1 };
    if tables[head_index].data.len() >= 52 {
        let fmt_bytes = new_loc_format.to_be_bytes();
        tables[head_index].data[50] = fmt_bytes[0];
        tables[head_index].data[51] = fmt_bytes[1];
    }

    // Rebuild loca with potentially updated format.
    let final_loca = if new_loc_format != index_to_loc_format {
        build_loca_from_offsets(&new_loca_offsets, new_loc_format)?
    } else {
        new_loca
    };

    tables[glyf_index].data = new_glyf;
    tables[loca_index].data = final_loca;

    for table in &mut tables {
        table.checksum = sfnt_table_checksum(&table.data);
    }

    rebuild_sfnt(flavor, &tables)
}

/// Collect composite glyph component dependencies from the glyf table.
fn collect_composite_glyph_deps(font_data: &[u8], needed: &mut HashSet<u16>) {
    let Ok(_face) = Face::parse(font_data, 0) else {
        return;
    };

    // Parse loca/glyf to find composite glyphs among the current needed set.
    let num_tables = read_u16_be(font_data, 4).unwrap_or(0) as usize;
    let mut glyf_offset = 0usize;
    let mut glyf_length = 0usize;
    let mut loca_offset = 0usize;
    let mut loca_length = 0usize;
    let mut head_offset = 0usize;

    for i in 0..num_tables {
        let entry = 12 + i * 16;
        let tag = read_u32_be(font_data, entry).unwrap_or(0);
        let off = read_u32_be(font_data, entry + 8).unwrap_or(0) as usize;
        let len = read_u32_be(font_data, entry + 12).unwrap_or(0) as usize;
        match tag {
            TAG_GLYF => { glyf_offset = off; glyf_length = len; }
            TAG_LOCA => { loca_offset = off; loca_length = len; }
            TAG_HEAD => { head_offset = off; }
            _ => {}
        }
    }

    if glyf_length == 0 || loca_length == 0 {
        return;
    }

    let index_to_loc_format = read_i16_be(font_data, head_offset + 50).unwrap_or(0);
    let loca_data = &font_data[loca_offset..loca_offset + loca_length];
    let Ok(loca_offsets) = parse_loca_offsets(loca_data, index_to_loc_format) else {
        return;
    };

    let glyf_data = &font_data[glyf_offset..glyf_offset + glyf_length];
    let glyph_count = loca_offsets.len().saturating_sub(1);

    // Iteratively expand the set until stable.
    let mut added = true;
    while added {
        added = false;
        let current: Vec<u16> = needed.iter().copied().collect();
        for gid in current {
            let idx = gid as usize;
            if idx >= glyph_count {
                continue;
            }
            let start = loca_offsets[idx] as usize;
            let end = loca_offsets[idx + 1] as usize;
            if start >= end || start >= glyf_data.len() || end > glyf_data.len() {
                continue;
            }
            let glyph_bytes = &glyf_data[start..end];
            if glyph_bytes.len() < 10 {
                continue;
            }
            let num_contours = i16::from_be_bytes([glyph_bytes[0], glyph_bytes[1]]);
            if num_contours >= 0 {
                continue; // Simple glyph, no components.
            }

            // Parse composite glyph components.
            let mut cursor = 10; // Skip header (numContours + bbox).
            loop {
                if cursor + 4 > glyph_bytes.len() {
                    break;
                }
                let flags = u16::from_be_bytes([glyph_bytes[cursor], glyph_bytes[cursor + 1]]);
                let component_glyph = u16::from_be_bytes([glyph_bytes[cursor + 2], glyph_bytes[cursor + 3]]);

                if needed.insert(component_glyph) {
                    added = true;
                }

                cursor += 4;
                // Advance past arguments based on flags.
                let arg_size = if flags & 0x0001 != 0 { 4 } else { 2 }; // ARG_1_AND_2_ARE_WORDS
                cursor += arg_size;
                if flags & 0x0008 != 0 { cursor += 2; } // WE_HAVE_A_SCALE
                else if flags & 0x0040 != 0 { cursor += 4; } // WE_HAVE_AN_X_AND_Y_SCALE
                else if flags & 0x0080 != 0 { cursor += 8; } // WE_HAVE_A_TWO_BY_TWO

                if flags & 0x0020 == 0 { break; } // MORE_COMPONENTS flag
            }
        }
    }
}

/// Remap composite glyph component references from old to new glyph IDs.
fn remap_composite_glyph_refs(glyph_bytes: &mut [u8], old_to_new: &HashMap<u16, u16>) {
    if glyph_bytes.len() < 10 {
        return;
    }

    let mut cursor = 10;
    loop {
        if cursor + 4 > glyph_bytes.len() {
            break;
        }
        let flags = u16::from_be_bytes([glyph_bytes[cursor], glyph_bytes[cursor + 1]]);
        let old_glyph = u16::from_be_bytes([glyph_bytes[cursor + 2], glyph_bytes[cursor + 3]]);

        if let Some(&new_glyph) = old_to_new.get(&old_glyph) {
            let new_bytes = new_glyph.to_be_bytes();
            glyph_bytes[cursor + 2] = new_bytes[0];
            glyph_bytes[cursor + 3] = new_bytes[1];
        }

        cursor += 4;
        let arg_size = if flags & 0x0001 != 0 { 4 } else { 2 };
        cursor += arg_size;
        if flags & 0x0008 != 0 { cursor += 2; }
        else if flags & 0x0040 != 0 { cursor += 4; }
        else if flags & 0x0080 != 0 { cursor += 8; }

        if flags & 0x0020 == 0 { break; }
    }
}

/// Build a subsetted hmtx table for the kept glyphs.
fn build_subsetted_hmtx(
    hmtx_data: &[u8],
    keep_glyphs: &[u16],
    num_h_metrics: usize,
    _original_glyph_count: usize,
) -> Vec<u8> {
    let mut new_hmtx = Vec::new();

    for &old_gid in keep_glyphs {
        let gid = old_gid as usize;
        if gid < num_h_metrics {
            let offset = gid * 4;
            if offset + 4 <= hmtx_data.len() {
                new_hmtx.extend_from_slice(&hmtx_data[offset..offset + 4]);
            } else {
                new_hmtx.extend_from_slice(&[0, 0, 0, 0]);
            }
        } else if num_h_metrics > 0 {
            // Use last advance width, per-glyph lsb from tail.
            let last_aw_offset = (num_h_metrics - 1) * 4;
            let aw = if last_aw_offset + 2 <= hmtx_data.len() {
                [hmtx_data[last_aw_offset], hmtx_data[last_aw_offset + 1]]
            } else {
                [0, 0]
            };
            let lsb_base = num_h_metrics * 4;
            let lsb_index = gid - num_h_metrics;
            let lsb_offset = lsb_base + lsb_index * 2;
            let lsb = if lsb_offset + 2 <= hmtx_data.len() {
                [hmtx_data[lsb_offset], hmtx_data[lsb_offset + 1]]
            } else {
                [0, 0]
            };
            new_hmtx.extend_from_slice(&[aw[0], aw[1], lsb[0], lsb[1]]);
        } else {
            new_hmtx.extend_from_slice(&[0, 0, 0, 0]);
        }
    }

    new_hmtx
}

/// Build a minimal cmap table (format 4) mapping character codes to new glyph IDs.
fn build_subsetted_cmap(char_to_new_glyph: &HashMap<u8, u16>) -> Vec<u8> {
    // Build format 4 subtable for platform 3 (Windows), encoding 1 (Unicode BMP).
    // We map individual character codes from the ASCII range.
    let mut segments: Vec<(u16, u16, i16)> = Vec::new(); // (start, end, idDelta)

    // Build contiguous segments from the char map.
    let mut entries: Vec<(u16, u16)> = char_to_new_glyph
        .iter()
        .map(|(&code, &glyph)| (code as u16, glyph))
        .collect();
    entries.sort();

    let mut i = 0;
    while i < entries.len() {
        let seg_start = entries[i].0;
        let delta_base = entries[i].1 as i32 - entries[i].0 as i32;
        let mut seg_end = seg_start;
        let mut j = i + 1;
        while j < entries.len() {
            let d = entries[j].1 as i32 - entries[j].0 as i32;
            if entries[j].0 == seg_end + 1 && d == delta_base {
                seg_end = entries[j].0;
                j += 1;
            } else {
                break;
            }
        }
        segments.push((seg_start, seg_end, delta_base as i16));
        i = j;
    }

    // Add sentinel segment (0xFFFF).
    segments.push((0xFFFF, 0xFFFF, 1));

    let seg_count = segments.len() as u16;
    let search_range = {
        let mut sr = 1u16;
        while sr * 2 <= seg_count { sr *= 2; }
        sr * 2
    };
    let entry_selector = (search_range / 2).trailing_zeros() as u16;
    let range_shift = seg_count * 2 - search_range;
    let subtable_length = 14 + seg_count as usize * 8;

    let mut cmap = Vec::new();
    // cmap header: version=0, numTables=1
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&1u16.to_be_bytes());
    // encoding record: platform=3, encoding=1, offset=12
    cmap.extend_from_slice(&3u16.to_be_bytes());
    cmap.extend_from_slice(&1u16.to_be_bytes());
    cmap.extend_from_slice(&12u32.to_be_bytes());

    // Format 4 subtable.
    cmap.extend_from_slice(&4u16.to_be_bytes()); // format
    cmap.extend_from_slice(&(subtable_length as u16).to_be_bytes()); // length
    cmap.extend_from_slice(&0u16.to_be_bytes()); // language
    cmap.extend_from_slice(&(seg_count * 2).to_be_bytes()); // segCountX2
    cmap.extend_from_slice(&search_range.to_be_bytes());
    cmap.extend_from_slice(&entry_selector.to_be_bytes());
    cmap.extend_from_slice(&range_shift.to_be_bytes());

    // endCode array
    for &(_, end, _) in &segments { cmap.extend_from_slice(&end.to_be_bytes()); }
    // reservedPad
    cmap.extend_from_slice(&0u16.to_be_bytes());
    // startCode array
    for &(start, _, _) in &segments { cmap.extend_from_slice(&start.to_be_bytes()); }
    // idDelta array
    for &(_, _, delta) in &segments { cmap.extend_from_slice(&(delta as u16).to_be_bytes()); }
    // idRangeOffset array (all zeros — we use delta for all segments)
    for _ in &segments { cmap.extend_from_slice(&0u16.to_be_bytes()); }

    cmap
}

/// Build a loca table from a list of glyph offsets.
fn build_loca_from_offsets(
    offsets: &[u32],
    index_to_loc_format: i16,
) -> std::result::Result<Vec<u8>, ()> {
    match index_to_loc_format {
        0 => {
            let mut bytes = Vec::with_capacity(offsets.len() * 2);
            for &offset in offsets {
                if offset % 2 != 0 || offset / 2 > u16::MAX as u32 {
                    return Err(());
                }
                bytes.extend_from_slice(&((offset / 2) as u16).to_be_bytes());
            }
            Ok(bytes)
        }
        1 => {
            let mut bytes = Vec::with_capacity(offsets.len() * 4);
            for &offset in offsets {
                bytes.extend_from_slice(&offset.to_be_bytes());
            }
            Ok(bytes)
        }
        _ => Err(()),
    }
}

fn parse_loca_offsets(data: &[u8], index_to_loc_format: i16) -> std::result::Result<Vec<u32>, ()> {
    match index_to_loc_format {
        0 => {
            if data.len() % 2 != 0 {
                return Err(());
            }
            let mut offsets = Vec::with_capacity(data.len() / 2);
            let mut index = 0;
            while index + 1 < data.len() {
                let value = u16::from_be_bytes([data[index], data[index + 1]]) as u32;
                offsets.push(value * 2);
                index += 2;
            }
            Ok(offsets)
        }
        1 => {
            if data.len() % 4 != 0 {
                return Err(());
            }
            let mut offsets = Vec::with_capacity(data.len() / 4);
            let mut index = 0;
            while index + 3 < data.len() {
                offsets.push(u32::from_be_bytes([
                    data[index],
                    data[index + 1],
                    data[index + 2],
                    data[index + 3],
                ]));
                index += 4;
            }
            Ok(offsets)
        }
        _ => Err(()),
    }
}

fn rebuild_sfnt(flavor: u32, tables: &[SfntTable]) -> std::result::Result<Vec<u8>, ()> {
    let mut tables = tables.to_vec();
    tables.sort_by_key(|table| table.tag);
    let table_count = tables.len();
    let num_tables = u16::try_from(table_count).map_err(|_| ())?;
    let entry_selector = if table_count <= 1 {
        0
    } else {
        (usize::BITS - 1 - table_count.leading_zeros()) as u16
    };
    let search_range = (1u16 << entry_selector) * 16;
    let range_shift = num_tables
        .checked_mul(16)
        .and_then(|value| value.checked_sub(search_range))
        .ok_or(())?;

    let mut output = Vec::new();
    output.extend_from_slice(&flavor.to_be_bytes());
    output.extend_from_slice(&num_tables.to_be_bytes());
    output.extend_from_slice(&search_range.to_be_bytes());
    output.extend_from_slice(&entry_selector.to_be_bytes());
    output.extend_from_slice(&range_shift.to_be_bytes());

    let mut table_offset = 12 + table_count * 16;
    let mut offsets = Vec::with_capacity(table_count);
    for table in &tables {
        offsets.push(table_offset);
        table_offset = align4(table_offset + table.data.len());
    }

    for (table, offset) in tables.iter().zip(offsets.iter()) {
        output.extend_from_slice(&table.tag.to_be_bytes());
        output.extend_from_slice(&table.checksum.to_be_bytes());
        output.extend_from_slice(&(*offset as u32).to_be_bytes());
        output.extend_from_slice(&(table.data.len() as u32).to_be_bytes());
    }

    for table in &tables {
        output.extend_from_slice(&table.data);
        while output.len() % 4 != 0 {
            output.push(0);
        }
    }

    Ok(output)
}

fn sfnt_table_checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut index = 0usize;
    while index < data.len() {
        let b0 = data.get(index).copied().unwrap_or(0);
        let b1 = data.get(index + 1).copied().unwrap_or(0);
        let b2 = data.get(index + 2).copied().unwrap_or(0);
        let b3 = data.get(index + 3).copied().unwrap_or(0);
        let word = u32::from_be_bytes([b0, b1, b2, b3]);
        sum = sum.wrapping_add(word);
        index += 4;
    }
    sum
}

fn read_u16_be(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..offset + 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_i16_be(data: &[u8], offset: usize) -> Option<i16> {
    let bytes = data.get(offset..offset + 2)?;
    Some(i16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_u32_be(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn align4(value: usize) -> usize {
    (value + 3) & !3
}

#[derive(Debug, Clone)]
struct SfntTable {
    tag: u32,
    checksum: u32,
    data: Vec<u8>,
}

const TAG_HEAD: u32 = 0x6865_6164;
const TAG_HHEA: u32 = 0x6868_6561;
const TAG_MAXP: u32 = 0x6d61_7870;
const TAG_HMTX: u32 = 0x686d_7478;
const TAG_CMAP: u32 = 0x636d_6170;
const TAG_LOCA: u32 = 0x6c6f_6361;
const TAG_GLYF: u32 = 0x676c_7966;

fn font_name(object_id: usize) -> String {
    format!("F{object_id}")
}

fn image_name(object_id: usize) -> String {
    format!("Im{object_id}")
}

fn collect_embedded_font_subsets(
    page_paints: &[Vec<PaintOp>],
    fonts: &[PreparedFont],
) -> HashMap<usize, EmbeddedFontSubset> {
    let mut used_chars = HashMap::<usize, HashSet<u8>>::new();

    for ops in page_paints {
        for op in ops {
            let PaintOp::Text(run) = op else {
                continue;
            };
            let PdfFontRef::Embedded(index) = run.font_ref else {
                continue;
            };
            let entry = used_chars.entry(index).or_default();
            for byte in pdf_text_bytes(&run.text) {
                if (32..=126).contains(&byte) {
                    entry.insert(byte);
                }
            }
        }
    }

    let mut subsets = HashMap::new();
    for (index, chars) in used_chars {
        if chars.is_empty() {
            continue;
        }

        let first_char = *chars.iter().min().unwrap();
        let last_char = *chars.iter().max().unwrap();

        // Resolve character codes to glyph IDs using ttf_parser.
        let mut needed_glyphs = HashSet::new();
        needed_glyphs.insert(0u16); // Always keep .notdef
        let mut char_to_orig_glyph = HashMap::new();

        if let Ok(face) = Face::parse(&fonts[index].data, 0) {
            for &code in &chars {
                if let Some(glyph) = face.glyph_index(code as char) {
                    needed_glyphs.insert(glyph.0);
                    char_to_orig_glyph.insert(code, glyph.0);
                }
            }

            // Collect composite glyph dependencies.
            collect_composite_glyph_deps(&fonts[index].data, &mut needed_glyphs);
        }

        // Sort glyph IDs and build old→new mapping.
        let mut glyph_ids: Vec<u16> = needed_glyphs.into_iter().collect();
        glyph_ids.sort();

        let mut old_to_new = HashMap::new();
        for (new_id, &old_id) in glyph_ids.iter().enumerate() {
            old_to_new.insert(old_id, new_id as u16);
        }

        // Build char code → new glyph ID mapping.
        let mut char_to_new_glyph = HashMap::new();
        for (&code, &orig_glyph) in &char_to_orig_glyph {
            if let Some(&new_glyph) = old_to_new.get(&orig_glyph) {
                char_to_new_glyph.insert(code, new_glyph);
            }
        }

        subsets.insert(
            index,
            EmbeddedFontSubset {
                first_char: first_char,
                last_char: last_char.max(first_char),
                glyph_ids,
                old_to_new,
                char_to_new_glyph,
            },
        );
    }

    subsets
}

fn resolve_pdf_font(style: &ComputedStyle, fonts: &[PreparedFont]) -> PdfFontRef {
    if let Some(index) = resolve_embedded_font(style, fonts) {
        return PdfFontRef::Embedded(index);
    }

    PdfFontRef::Base(resolve_base_pdf_font(style))
}

fn resolve_embedded_font(style: &ComputedStyle, fonts: &[PreparedFont]) -> Option<usize> {
    for family in split_font_families(&style.font_family) {
        let normalized_family = normalize_font_family_name(&family);
        if normalized_family.is_empty() {
            continue;
        }

        let mut best = None;
        let mut best_score = i32::MAX;

        for (index, font) in fonts.iter().enumerate() {
            if !font.family.eq_ignore_ascii_case(&normalized_family) {
                continue;
            }

            let weight_distance = (font.weight as i32 - style.font_weight as i32).abs();
            let italic_penalty = if font.italic == style.italic {
                0
            } else {
                10_000
            };
            let score = italic_penalty + weight_distance;

            if score < best_score {
                best = Some(index);
                best_score = score;
            }
        }

        if best.is_some() {
            return best;
        }
    }

    None
}

fn resolve_base_pdf_font(style: &ComputedStyle) -> BasePdfFontKey {
    let family = classify_font_family(&style.font_family);
    let bold = style.font_weight >= 600;
    let italic = style.italic;

    match (family.as_str(), bold, italic) {
        ("monospace", false, false) => BasePdfFontKey::Courier,
        ("monospace", true, false) => BasePdfFontKey::CourierBold,
        ("monospace", false, true) => BasePdfFontKey::CourierOblique,
        ("monospace", true, true) => BasePdfFontKey::CourierBoldOblique,
        ("sans-serif", false, false) => BasePdfFontKey::Helvetica,
        ("sans-serif", true, false) => BasePdfFontKey::HelveticaBold,
        ("sans-serif", false, true) => BasePdfFontKey::HelveticaOblique,
        ("sans-serif", true, true) => BasePdfFontKey::HelveticaBoldOblique,
        ("serif", false, false) => BasePdfFontKey::TimesRoman,
        ("serif", true, false) => BasePdfFontKey::TimesBold,
        ("serif", false, true) => BasePdfFontKey::TimesItalic,
        ("serif", true, true) => BasePdfFontKey::TimesBoldItalic,
        _ => BasePdfFontKey::TimesRoman,
    }
}

fn split_font_families(font_family: &str) -> Vec<String> {
    let mut families = Vec::new();
    let mut current = String::new();
    let mut quote = None;

    for character in font_family.chars() {
        if let Some(active_quote) = quote {
            current.push(character);
            if character == active_quote {
                quote = None;
            }
            continue;
        }

        match character {
            '"' | '\'' => {
                quote = Some(character);
                current.push(character);
            }
            ',' => {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    families.push(trimmed.to_string());
                }
                current.clear();
            }
            _ => current.push(character),
        }
    }

    let trimmed = current.trim();
    if !trimmed.is_empty() {
        families.push(trimmed.to_string());
    }

    families
}

fn normalize_font_family_name(font_family: &str) -> String {
    font_family
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim()
        .to_string()
}

fn classify_font_family(font_family: &str) -> String {
    for raw_family in split_font_families(font_family) {
        let family = normalize_font_family_name(&raw_family);
        if family.is_empty() {
            continue;
        }

        let lowered = family.to_ascii_lowercase();
        if lowered == "serif"
            || lowered.contains("times")
            || lowered.contains("georgia")
            || lowered.contains("garamond")
            || lowered.contains("palatino")
            || lowered.contains("baskerville")
        {
            return "serif".to_string();
        }
        if lowered == "monospace"
            || lowered.contains("courier")
            || lowered.contains("mono")
            || lowered.contains("consolas")
            || lowered.contains("menlo")
            || lowered.contains("monaco")
        {
            return "monospace".to_string();
        }
        if lowered == "sans-serif"
            || lowered.contains("helvetica")
            || lowered.contains("arial")
            || lowered.contains("verdana")
            || lowered.contains("tahoma")
            || lowered.contains("trebuchet")
            || lowered.contains("sans")
        {
            return "sans-serif".to_string();
        }
    }

    "serif".to_string()
}

fn scale_signed_metric(value: i16, units_per_em: u16) -> i32 {
    ((value as f32 * 1000.0) / units_per_em as f32).round() as i32
}

fn pdf_text_y(run: &TextRun, page_height: f32) -> f32 {
    (page_height - run.y - run.font_size).max(0.0)
}

fn pdf_box_y(y: f32, height: f32, page_height: f32) -> f32 {
    (page_height - y - height).max(0.0)
}

fn pdf_image_y(run: &ImageRun, page_height: f32) -> f32 {
    pdf_box_y(run.y, run.height, page_height)
}

fn escape_pdf_text(text: &str) -> String {
    let mut escaped = String::new();

    for character in text.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '(' => escaped.push_str("\\("),
            ')' => escaped.push_str("\\)"),
            '\n' | '\r' | '\t' => escaped.push(' '),
            ' '..='~' => escaped.push(character),
            _ => escaped.push('?'),
        }
    }

    escaped
}

fn pdf_text_bytes(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());

    for character in text.chars() {
        match character {
            '\n' | '\r' | '\t' => bytes.push(b' '),
            ' '..='~' => bytes.push(character as u8),
            _ => bytes.push(b'?'),
        }
    }

    bytes
}

fn build_pdf_bytes(objects: Vec<Vec<u8>>) -> Vec<u8> {
    let mut output = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());

    for (index, object) in objects.iter().enumerate() {
        offsets.push(output.len());
        let _ = write!(output, "{} 0 obj\n", index + 1);
        output.extend_from_slice(object);
        output.extend_from_slice(b"\nendobj\n");
    }

    let xref_offset = output.len();
    let _ = write!(output, "xref\n0 {}\n", objects.len() + 1);
    output.extend_from_slice(b"0000000000 65535 f \n");

    for offset in offsets {
        let _ = writeln!(output, "{offset:010} 00000 n ");
    }

    let _ = write!(
        output,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
        objects.len() + 1,
        xref_offset
    );

    output
}

fn format_number(value: f32) -> String {
    let mut formatted = format!("{value:.2}");
    while formatted.contains('.') && formatted.ends_with('0') {
        formatted.pop();
    }
    if formatted.ends_with('.') {
        formatted.pop();
    }
    formatted
}

fn format_color_component(value: u8) -> String {
    format_number(value as f32 / 255.0)
}
