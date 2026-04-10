use std::cell::RefCell;

use cssparser::{
    parse_important, AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserInput,
    ParserState, QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, ToCss,
    Token,
};

use crate::{
    FontFaceRule, FontFaceSource, FontSourceKind, ParsedStylesheet, StyleDeclaration, StyleModel,
    StyleRule, StylesheetInput,
};

pub fn build_style_model(stylesheets: &[StylesheetInput]) -> StyleModel {
    StyleModel {
        stylesheets: stylesheets.iter().map(parse_stylesheet).collect(),
    }
}

pub fn parse_inline_style(style: &str) -> Vec<StyleDeclaration> {
    let parse_issues = RefCell::new(Vec::new());
    let mut input = ParserInput::new(style);
    let mut parser = Parser::new(&mut input);
    parse_declarations(&mut parser, &parse_issues)
}

fn parse_stylesheet(stylesheet: &StylesheetInput) -> ParsedStylesheet {
    let mut parse_issues = Vec::new();
    let collected = parse_rule_list_from_str(&stylesheet.content, None, &mut parse_issues);

    ParsedStylesheet {
        origin: stylesheet.origin.clone(),
        rules: collected.rules,
        font_faces: collected.font_faces,
        parse_issues,
    }
}

fn parse_rule_list_from_str(
    css: &str,
    media: Option<String>,
    parse_issues: &mut Vec<String>,
) -> CollectedStylesheet {
    let local_issues = RefCell::new(Vec::new());
    let mut input = ParserInput::new(css);
    let mut parser = Parser::new(&mut input);
    let rules = parse_rule_list_from_parser(&mut parser, media, &local_issues);
    parse_issues.extend(local_issues.into_inner());
    rules
}

fn parse_rule_list_from_parser<'i, 't>(
    input: &mut Parser<'i, 't>,
    media: Option<String>,
    parse_issues: &RefCell<Vec<String>>,
) -> CollectedStylesheet {
    let mut stylesheet_parser = StylesheetCollector {
        media,
        parse_issues,
    };
    let mut collected = CollectedStylesheet::default();

    for result in StyleSheetParser::new(input, &mut stylesheet_parser) {
        match result {
            Ok(parsed) => collected.append(parsed),
            Err((_error, slice)) => push_parse_issue(
                &mut parse_issues.borrow_mut(),
                format!("invalid rule: {slice}"),
            ),
        }
    }

    collected
}

#[derive(Debug, Clone, Default)]
struct CollectedStylesheet {
    rules: Vec<StyleRule>,
    font_faces: Vec<FontFaceRule>,
}

impl CollectedStylesheet {
    fn append(&mut self, other: Self) {
        self.rules.extend(other.rules);
        self.font_faces.extend(other.font_faces);
    }

    fn rule(rule: StyleRule) -> Self {
        Self {
            rules: vec![rule],
            font_faces: Vec::new(),
        }
    }

    fn font_face(rule: FontFaceRule) -> Self {
        Self {
            rules: Vec::new(),
            font_faces: vec![rule],
        }
    }
}

struct StylesheetCollector<'a> {
    media: Option<String>,
    parse_issues: &'a RefCell<Vec<String>>,
}

struct AtRulePrelude {
    name: String,
    value: String,
}

impl<'i> AtRuleParser<'i> for StylesheetCollector<'_> {
    type Prelude = AtRulePrelude;
    type AtRule = CollectedStylesheet;
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::Prelude, ParseError<'i, Self::Error>> {
        Ok(AtRulePrelude {
            name: name.to_string(),
            value: component_values_to_css(input).trim().to_string(),
        })
    }

    fn rule_without_block(
        &mut self,
        _prelude: Self::Prelude,
        _start: &ParserState,
    ) -> Result<Self::AtRule, ()> {
        Ok(CollectedStylesheet::default())
    }

    fn parse_block<'t>(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::AtRule, ParseError<'i, Self::Error>> {
        if prelude.name.eq_ignore_ascii_case("media") {
            return Ok(parse_rule_list_from_parser(
                input,
                Some(merge_media(self.media.as_deref(), &prelude.value)),
                self.parse_issues,
            ));
        }

        if prelude.name.eq_ignore_ascii_case("font-face") {
            let declarations = parse_declarations(input, self.parse_issues);
            if let Some(font_face) = parse_font_face_rule(&declarations) {
                return Ok(CollectedStylesheet::font_face(font_face));
            }
            push_parse_issue(
                &mut self.parse_issues.borrow_mut(),
                "invalid @font-face rule".to_string(),
            );
        }

        Ok(CollectedStylesheet::default())
    }
}

impl<'i> QualifiedRuleParser<'i> for StylesheetCollector<'_> {
    type Prelude = Vec<String>;
    type QualifiedRule = CollectedStylesheet;
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::Prelude, ParseError<'i, Self::Error>> {
        let selectors = selector_list_to_strings(input);
        if selectors.is_empty() {
            return Err(input.new_error(cssparser::BasicParseErrorKind::QualifiedRuleInvalid));
        }
        Ok(selectors)
    }

    fn parse_block<'t>(
        &mut self,
        selectors: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::QualifiedRule, ParseError<'i, Self::Error>> {
        let declarations = parse_declarations(input, self.parse_issues);
        Ok(CollectedStylesheet::rule(StyleRule {
            selectors,
            declarations,
            media: self.media.clone(),
        }))
    }
}

struct DeclarationListContext;

impl<'i> DeclarationParser<'i> for DeclarationListContext {
    type Declaration = StyleDeclaration;
    type Error = ();

    fn parse_value<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
        _declaration_start: &ParserState,
    ) -> Result<Self::Declaration, ParseError<'i, Self::Error>> {
        let mut value = String::new();
        let mut important = false;

        loop {
            let state = input.state();
            if input.try_parse(parse_important).is_ok() {
                if input.is_exhausted() {
                    important = true;
                    break;
                }
                input.reset(&state);
            }

            match input.next_including_whitespace().cloned() {
                Ok(token) => append_component_value(token, input, &mut value),
                Err(_) => break,
            }
        }

        Ok(StyleDeclaration {
            property: name.to_string(),
            value: value.trim().to_string(),
            important,
        })
    }
}

impl<'i> AtRuleParser<'i> for DeclarationListContext {
    type Prelude = ();
    type AtRule = StyleDeclaration;
    type Error = ();
}

impl<'i> QualifiedRuleParser<'i> for DeclarationListContext {
    type Prelude = ();
    type QualifiedRule = StyleDeclaration;
    type Error = ();
}

impl RuleBodyItemParser<'_, StyleDeclaration, ()> for DeclarationListContext {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

fn parse_declarations<'i, 't>(
    input: &mut Parser<'i, 't>,
    parse_issues: &RefCell<Vec<String>>,
) -> Vec<StyleDeclaration> {
    let mut parser = DeclarationListContext;
    let mut declarations = Vec::new();

    for result in RuleBodyParser::new(input, &mut parser) {
        match result {
            Ok(declaration) => declarations.push(declaration),
            Err((_error, slice)) => push_parse_issue(
                &mut parse_issues.borrow_mut(),
                format!("invalid declaration: {slice}"),
            ),
        }
    }

    declarations
}

fn parse_font_face_rule(declarations: &[StyleDeclaration]) -> Option<FontFaceRule> {
    let mut font_family = None;
    let mut font_weight = 400;
    let mut italic = false;
    let mut sources = Vec::new();

    for declaration in declarations {
        match declaration.property.as_str() {
            "font-family" => {
                let value = normalize_font_family_name(&declaration.value);
                if !value.is_empty() {
                    font_family = Some(value);
                }
            }
            "font-weight" => {
                font_weight = parse_font_weight(&declaration.value);
            }
            "font-style" => {
                italic = parse_font_style(&declaration.value);
            }
            "src" => {
                let parsed_sources = parse_font_face_sources(&declaration.value);
                if !parsed_sources.is_empty() {
                    sources = parsed_sources;
                }
            }
            _ => {}
        }
    }

    Some(FontFaceRule {
        font_family: font_family?,
        font_weight,
        italic,
        sources: (!sources.is_empty()).then_some(sources)?,
    })
}

fn parse_font_face_sources(value: &str) -> Vec<FontFaceSource> {
    split_top_level_commas(value)
        .into_iter()
        .filter_map(|entry| parse_font_face_source_entry(&entry))
        .collect()
}

fn parse_font_face_source_entry(entry: &str) -> Option<FontFaceSource> {
    let format_hint = extract_function_argument(entry, "format")
        .map(|value| normalize_function_string(&value))
        .filter(|value| !value.is_empty());

    if let Some(value) = extract_function_argument(entry, "url") {
        let normalized = normalize_function_string(&value);
        if !normalized.is_empty() {
            return Some(FontFaceSource {
                kind: FontSourceKind::Url(normalized),
                format_hint,
            });
        }
    }

    if let Some(value) = extract_function_argument(entry, "local") {
        let normalized = normalize_function_string(&value);
        if !normalized.is_empty() {
            return Some(FontFaceSource {
                kind: FontSourceKind::Local(normalized),
                format_hint,
            });
        }
    }

    None
}

fn split_top_level_commas(value: &str) -> Vec<String> {
    let mut entries = Vec::new();
    let mut current = String::new();
    let mut paren_depth = 0usize;
    let mut quote = None;

    for character in value.chars() {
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
            '(' => {
                paren_depth += 1;
                current.push(character);
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                current.push(character);
            }
            ',' if paren_depth == 0 => {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    entries.push(trimmed.to_string());
                }
                current.clear();
            }
            _ => current.push(character),
        }
    }

    let trimmed = current.trim();
    if !trimmed.is_empty() {
        entries.push(trimmed.to_string());
    }

    entries
}

fn extract_function_argument(value: &str, function_name: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    let pattern = format!("{function_name}(");
    let start = lower.find(&pattern)?;
    let content_start = start + pattern.len();
    let mut depth = 1usize;
    let mut quote = None;

    for (index, character) in value[content_start..].char_indices() {
        if let Some(active_quote) = quote {
            if character == active_quote {
                quote = None;
            }
            continue;
        }

        match character {
            '"' | '\'' => quote = Some(character),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let end = content_start + index;
                    return Some(value[content_start..end].trim().to_string());
                }
            }
            _ => {}
        }
    }

    None
}

fn normalize_function_string(value: &str) -> String {
    value
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim()
        .to_string()
}

fn normalize_font_family_name(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        return trimmed[1..trimmed.len() - 1].trim().to_string();
    }
    if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        return trimmed[1..trimmed.len() - 1].trim().to_string();
    }
    trimmed.to_string()
}

fn parse_font_weight(value: &str) -> u16 {
    let trimmed = value.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "normal" => 400,
        "bold" => 700,
        _ => trimmed
            .parse::<u16>()
            .ok()
            .filter(|value| *value > 0)
            .unwrap_or(400),
    }
}

fn parse_font_style(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "italic" | "oblique"
    )
}

fn selector_list_to_strings(input: &mut Parser<'_, '_>) -> Vec<String> {
    let mut selectors = Vec::new();
    let mut current = String::new();

    while let Ok(token) = input.next_including_whitespace().cloned() {
        if matches!(token, Token::Comma) {
            let selector = current.trim();
            if !selector.is_empty() {
                selectors.push(selector.to_string());
            }
            current.clear();
            continue;
        }

        append_component_value(token, input, &mut current);
    }

    let selector = current.trim();
    if !selector.is_empty() {
        selectors.push(selector.to_string());
    }

    selectors
}

fn component_values_to_css(input: &mut Parser<'_, '_>) -> String {
    let mut output = String::new();

    while let Ok(token) = input.next_including_whitespace().cloned() {
        append_component_value(token, input, &mut output);
    }

    output
}

fn append_component_value(token: Token<'_>, input: &mut Parser<'_, '_>, output: &mut String) {
    token.to_css(output).unwrap();

    let closing = match token {
        Token::Function(_) | Token::ParenthesisBlock => Some(')'),
        Token::SquareBracketBlock => Some(']'),
        Token::CurlyBracketBlock => Some('}'),
        _ => None,
    };

    if let Some(closing) = closing {
        let _: Result<(), ParseError<'_, ()>> = input.parse_nested_block(|input| {
            while let Ok(nested) = input.next_including_whitespace().cloned() {
                append_component_value(nested, input, output);
            }
            Ok(())
        });
        output.push(closing);
    }
}

fn merge_media(parent: Option<&str>, current: &str) -> String {
    match parent {
        Some(parent) if !parent.is_empty() && !current.is_empty() => {
            format!("{parent} and {current}")
        }
        Some(parent) if !parent.is_empty() => parent.to_string(),
        _ => current.to_string(),
    }
}

fn push_parse_issue(parse_issues: &mut Vec<String>, issue: String) {
    let trimmed = issue.trim();
    if trimmed.is_empty() {
        return;
    }

    parse_issues.push(trimmed.to_string());
}
