use std::env;
use std::fs;
use std::process::ExitCode;

use html2pdf_core::{Engine, RenderRequest};

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let mut args = env::args().skip(1);
    let Some(command) = args.next() else {
        return Err(usage());
    };

    match command.as_str() {
        "inspect" => {
            let Some(input_path) = args.next() else {
                return Err(usage());
            };
            let base_url = args.next();
            if args.next().is_some() {
                return Err(usage());
            }
            inspect_file(&input_path, base_url.as_deref())
        }
        "prepare" => {
            let Some(input_path) = args.next() else {
                return Err(usage());
            };
            let base_url = args.next();
            if args.next().is_some() {
                return Err(usage());
            }
            prepare_file(&input_path, base_url.as_deref())
        }
        "layout" => {
            let Some(input_path) = args.next() else {
                return Err(usage());
            };
            let base_url = args.next();
            if args.next().is_some() {
                return Err(usage());
            }
            layout_file(&input_path, base_url.as_deref())
        }
        "paginate" => {
            let Some(input_path) = args.next() else {
                return Err(usage());
            };
            let base_url = args.next();
            if args.next().is_some() {
                return Err(usage());
            }
            paginate_file(&input_path, base_url.as_deref())
        }
        "render" => {
            let Some(input_path) = args.next() else {
                return Err(usage());
            };
            let Some(output_path) = args.next() else {
                return Err(usage());
            };
            let base_url = args.next();
            if args.next().is_some() {
                return Err(usage());
            }
            render_file(&input_path, &output_path, base_url.as_deref())
        }
        _ => Err(usage()),
    }
}

fn inspect_file(input_path: &str, base_url: Option<&str>) -> Result<ExitCode, String> {
    let html = fs::read_to_string(input_path)
        .map_err(|error| format!("failed to read {input_path}: {error}"))?;
    let engine = Engine::default();
    let request = base_request(html, base_url);
    let plan = engine.inspect(&request);

    println!("mode: {}", plan.execution_mode.as_str());
    println!("pipeline:");
    for stage in &plan.pipeline {
        println!("- {}", stage.as_str());
    }

    println!("features:");
    if plan.detected_features.is_empty() {
        println!("- none");
    } else {
        for feature in &plan.detected_features {
            println!("- {} ({})", feature.kind.as_str(), feature.evidence);
        }
    }

    println!("assets:");
    if plan.asset_references.is_empty() {
        println!("- none");
    } else {
        for asset in &plan.asset_references {
            println!("- {} ({})", asset.kind.as_str(), asset.source);
        }
    }

    println!("issues:");
    if plan.issues.is_empty() {
        println!("- none");
    } else {
        for issue in &plan.issues {
            println!("- {}: {}", issue.level.as_str(), issue.message);
        }
    }

    println!("compatibility:");
    println!(
        "  score: {:.2}{}",
        plan.compatibility.score,
        if plan.compatibility.provisional {
            " (provisional)"
        } else {
            ""
        }
    );
    println!(
        "  supported: {} partial: {} unsupported: {} ignored: {}",
        plan.compatibility.supported_count,
        plan.compatibility.partial_count,
        plan.compatibility.unsupported_count,
        plan.compatibility.ignored_count
    );
    if !plan.compatibility.top_risks.is_empty() {
        println!("  top risks:");
        for risk in &plan.compatibility.top_risks {
            println!(
                "  - {} [{}]: {}",
                risk.property,
                risk.support.as_str(),
                risk.reason
            );
        }
    }

    Ok(ExitCode::SUCCESS)
}

fn prepare_file(input_path: &str, base_url: Option<&str>) -> Result<ExitCode, String> {
    let html = fs::read_to_string(input_path)
        .map_err(|error| format!("failed to read {input_path}: {error}"))?;
    let engine = Engine::default();
    let request = base_request(html, base_url);
    let prepared = engine
        .prepare(&request)
        .map_err(|error| error.to_string())?;

    println!("mode: {}", prepared.plan.execution_mode.as_str());

    println!("stylesheets:");
    if prepared.stylesheets.is_empty() {
        println!("- none");
    } else {
        for stylesheet in &prepared.stylesheets {
            match &stylesheet.origin {
                html2pdf_core::StylesheetOrigin::Inline => println!("- inline"),
                html2pdf_core::StylesheetOrigin::External(url) => println!("- {url}"),
            }
        }
    }

    println!("resolved assets:");
    if prepared.assets.is_empty() {
        println!("- none");
    } else {
        for asset in &prepared.assets {
            println!(
                "- {} ({} -> {})",
                asset.kind.as_str(),
                asset.source,
                asset.resolved_url
            );
        }
    }

    println!("images:");
    if prepared.images.is_empty() {
        println!("- none");
    } else {
        for image in &prepared.images {
            println!(
                "- {} ({}x{})",
                image.resolved_url, image.width, image.height
            );
        }
    }

    println!("fonts:");
    if prepared.fonts.is_empty() {
        println!("- none");
    } else {
        for font in &prepared.fonts {
            println!(
                "- {} weight={} italic={} source={}",
                font.family, font.weight, font.italic, font.resolved_url
            );
        }
    }

    println!("features:");
    if prepared.plan.detected_features.is_empty() {
        println!("- none");
    } else {
        for feature in &prepared.plan.detected_features {
            println!("- {} ({})", feature.kind.as_str(), feature.evidence);
        }
    }

    println!("style model:");
    if prepared.style_model.stylesheets.is_empty() {
        println!("- none");
    } else {
        for stylesheet in &prepared.style_model.stylesheets {
            let origin = match &stylesheet.origin {
                html2pdf_core::StylesheetOrigin::Inline => "inline".to_string(),
                html2pdf_core::StylesheetOrigin::External(url) => url.clone(),
            };
            println!("- stylesheet: {origin}");
            println!("  rules: {}", stylesheet.rules.len());
            println!("  font faces: {}", stylesheet.font_faces.len());
            if stylesheet.parse_issues.is_empty() {
                println!("  parse issues: 0");
            } else {
                println!("  parse issues: {}", stylesheet.parse_issues.len());
            }
        }
    }

    println!("issues:");
    if prepared.plan.issues.is_empty() {
        println!("- none");
    } else {
        for issue in &prepared.plan.issues {
            println!("- {}: {}", issue.level.as_str(), issue.message);
        }
    }

    Ok(ExitCode::SUCCESS)
}

fn layout_file(input_path: &str, base_url: Option<&str>) -> Result<ExitCode, String> {
    let html = fs::read_to_string(input_path)
        .map_err(|error| format!("failed to read {input_path}: {error}"))?;
    let engine = Engine::default();
    let request = base_request(html, base_url);
    let layout = engine.layout(&request).map_err(|error| error.to_string())?;

    println!(
        "viewport: {} x {}",
        layout.viewport.page_width, layout.viewport.page_height
    );
    println!("content height: {}", layout.content_height);
    print_layout_node(&layout.root, 0);

    Ok(ExitCode::SUCCESS)
}

fn render_file(
    input_path: &str,
    output_path: &str,
    base_url: Option<&str>,
) -> Result<ExitCode, String> {
    let html = fs::read_to_string(input_path)
        .map_err(|error| format!("failed to read {input_path}: {error}"))?;
    let engine = Engine::default();
    let request = base_request(html, base_url);

    match engine.render(&request) {
        Ok(pdf_bytes) => {
            fs::write(output_path, pdf_bytes)
                .map_err(|error| format!("failed to write {output_path}: {error}"))?;
            Ok(ExitCode::SUCCESS)
        }
        Err(error) => Err(error.to_string()),
    }
}

fn paginate_file(input_path: &str, base_url: Option<&str>) -> Result<ExitCode, String> {
    let html = fs::read_to_string(input_path)
        .map_err(|error| format!("failed to read {input_path}: {error}"))?;
    let engine = Engine::default();
    let request = base_request(html, base_url);
    let paginated = engine
        .paginate(&request)
        .map_err(|error| error.to_string())?;

    println!(
        "viewport: {} x {}",
        paginated.viewport.page_width, paginated.viewport.page_height
    );
    println!("flow height: {}", paginated.flow_height);
    println!("pages: {}", paginated.pages.len());

    for page in &paginated.pages {
        println!("page {} used height: {}", page.number, page.used_height);
        print_layout_node(&page.root, 1);
    }

    Ok(ExitCode::SUCCESS)
}

fn print_layout_node(node: &html2pdf_core::LayoutNode, depth: usize) {
    let indent = "  ".repeat(depth);
    match (&node.text, &node.asset_url) {
        (Some(text), _) => println!(
            "{indent}- {}:{} x={} y={} w={} h={} text={}",
            node.kind.as_str(),
            node.name,
            node.x,
            node.y,
            node.width,
            node.height,
            text
        ),
        (None, Some(asset_url)) => println!(
            "{indent}- {}:{} x={} y={} w={} h={} asset={}",
            node.kind.as_str(),
            node.name,
            node.x,
            node.y,
            node.width,
            node.height,
            asset_url
        ),
        (None, None) => println!(
            "{indent}- {}:{} x={} y={} w={} h={}",
            node.kind.as_str(),
            node.name,
            node.x,
            node.y,
            node.width,
            node.height
        ),
    }

    for child in &node.children {
        print_layout_node(child, depth + 1);
    }
}

fn base_request(html: String, base_url: Option<&str>) -> RenderRequest {
    let request = RenderRequest::new(html);
    match base_url {
        Some(base_url) => request.with_base_url(base_url),
        None => request,
    }
}

fn usage() -> String {
    [
        "usage:",
        "  html2pdf-cli inspect <input.html> [base-url]",
        "  html2pdf-cli prepare <input.html> [base-url]",
        "  html2pdf-cli layout <input.html> [base-url]",
        "  html2pdf-cli paginate <input.html> [base-url]",
        "  html2pdf-cli render <input.html> <output.pdf> [base-url]",
    ]
    .join("\n")
}
