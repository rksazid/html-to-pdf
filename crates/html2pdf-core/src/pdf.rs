use std::collections::HashMap;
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

#[derive(Debug, Clone, Copy)]
struct EmbeddedFontSubset {
    first_char: u8,
    last_char: u8,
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
    let embedded_font_subsets = collect_embedded_font_subsets(&page_paints);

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
                let subset =
                    embedded_font_subsets
                        .get(index)
                        .copied()
                        .unwrap_or(EmbeddedFontSubset {
                            first_char: 32,
                            last_char: 32,
                        });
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
    subset: EmbeddedFontSubset,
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

fn build_font_file_object(font: &PreparedFont, subset: EmbeddedFontSubset) -> Vec<u8> {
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

fn subset_embedded_font_data(font: &PreparedFont, subset: EmbeddedFontSubset) -> Option<Vec<u8>> {
    let face = Face::parse(&font.data, 0).ok()?;
    let mut max_glyph_index = 0usize;
    let mut found_any = false;

    for code in subset.first_char..=subset.last_char {
        if let Some(glyph) = face.glyph_index(code as char) {
            found_any = true;
            max_glyph_index = max_glyph_index.max(glyph.0 as usize);
        }
    }

    if !found_any {
        return None;
    }

    subset_sfnt_by_max_glyph(&font.data, max_glyph_index + 1).ok()
}

fn subset_sfnt_by_max_glyph(
    data: &[u8],
    keep_glyph_count: usize,
) -> std::result::Result<Vec<u8>, ()> {
    if data.len() < 12 {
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

    let glyf_index = tables
        .iter()
        .position(|table| table.tag == TAG_GLYF)
        .ok_or(())?;
    let loca_index = tables
        .iter()
        .position(|table| table.tag == TAG_LOCA)
        .ok_or(())?;
    let head_index = tables
        .iter()
        .position(|table| table.tag == TAG_HEAD)
        .ok_or(())?;

    let loca_data = &tables[loca_index].data;
    let glyf_data = &tables[glyf_index].data;
    let head_data = &tables[head_index].data;
    let index_to_loc_format = read_i16_be(head_data, 50).ok_or(())?;

    let loca_offsets = parse_loca_offsets(loca_data, index_to_loc_format)?;
    if loca_offsets.len() < 2 {
        return Err(());
    }

    let glyph_count = loca_offsets.len() - 1;
    if keep_glyph_count >= glyph_count {
        return Ok(data.to_vec());
    }

    let glyf_end = *loca_offsets.get(keep_glyph_count).ok_or(())? as usize;
    if glyf_end > glyf_data.len() {
        return Err(());
    }
    if glyf_end == glyf_data.len() {
        return Ok(data.to_vec());
    }

    let new_glyf = glyf_data[..glyf_end].to_vec();
    let new_loca = build_loca_with_cap(&loca_offsets, keep_glyph_count, index_to_loc_format)?;

    tables[glyf_index].data = new_glyf;
    tables[loca_index].data = new_loca;
    for table in &mut tables {
        table.checksum = sfnt_table_checksum(&table.data);
    }

    rebuild_sfnt(flavor, &tables)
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

fn build_loca_with_cap(
    offsets: &[u32],
    keep_glyph_count: usize,
    index_to_loc_format: i16,
) -> std::result::Result<Vec<u8>, ()> {
    let capped = *offsets.get(keep_glyph_count).ok_or(())?;
    match index_to_loc_format {
        0 => {
            if capped % 2 != 0 {
                return Err(());
            }
            let mut bytes = Vec::with_capacity(offsets.len() * 2);
            for (index, offset) in offsets.iter().copied().enumerate() {
                let value = if index <= keep_glyph_count {
                    offset
                } else {
                    capped
                };
                if value % 2 != 0 || value / 2 > u16::MAX as u32 {
                    return Err(());
                }
                bytes.extend_from_slice(&((value / 2) as u16).to_be_bytes());
            }
            Ok(bytes)
        }
        1 => {
            let mut bytes = Vec::with_capacity(offsets.len() * 4);
            for (index, offset) in offsets.iter().copied().enumerate() {
                let value = if index <= keep_glyph_count {
                    offset
                } else {
                    capped
                };
                bytes.extend_from_slice(&value.to_be_bytes());
            }
            Ok(bytes)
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
) -> HashMap<usize, EmbeddedFontSubset> {
    let mut used = HashMap::<usize, [bool; 95]>::new();

    for ops in page_paints {
        for op in ops {
            let PaintOp::Text(run) = op else {
                continue;
            };
            let PdfFontRef::Embedded(index) = run.font_ref else {
                continue;
            };
            let entry = used.entry(index).or_insert([false; 95]);
            for byte in pdf_text_bytes(&run.text) {
                if (32..=126).contains(&byte) {
                    entry[(byte - 32) as usize] = true;
                }
            }
        }
    }

    let mut subsets = HashMap::new();
    for (index, flags) in used {
        let first = flags.iter().position(|used| *used).unwrap_or(0) as u8 + 32;
        let last = flags.iter().rposition(|used| *used).unwrap_or(0) as u8 + 32;
        subsets.insert(
            index,
            EmbeddedFontSubset {
                first_char: first,
                last_char: last.max(first),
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
