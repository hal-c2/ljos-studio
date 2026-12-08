//! Portable `DESIGN.md` and `tokens.css` export/import bridge for `Ljos.Design`.
//!
//! Exports a project's active `Ljos.Design` tokens (`theme.json` merged over
//! the module's defaults) into:
//! - `DESIGN.md`: the 9-section portable brand contract, filled where
//!   `Ljos.Design` tokens map and left as headed stubs where a person or
//!   coding agent supplies brand guidance; and
//! - `tokens.css`: standard CSS custom properties with `:root`, dark-mode,
//!   and high-contrast media blocks.
//!
//! Importing parses `tokens.css` and/or `DESIGN.md`, maps every `Ljos.Design`
//! role back into `theme.json` losslessly (splicing only tokens whose
//! effective values changed), and reports everything that could not be mapped.
//! Re-importing an unmodified export leaves `theme.json` untouched.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::OnceLock;

use ljos_design::color::Srgba;
use ljos_design::module::DEFAULT_HUE;
use ljos_design::theme::{self as ljos_theme, Kind, Theme};
use serde_json::{Value as Json, json};

use crate::theme::{self, Token};

/// Default filename for the portable brand contract.
pub const DESIGN_MD: &str = "DESIGN.md";
/// Default filename for the CSS custom property stylesheet.
pub const TOKENS_CSS: &str = "tokens.css";

/// The 9 headings of the portable `DESIGN.md` format, in order.
pub const SECTIONS: [&str; 9] = [
    "1. Visual Theme & Atmosphere",
    "2. Color Palette & Roles",
    "3. Typography Rules",
    "4. Component Stylings",
    "5. Layout Principles",
    "6. Depth & Elevation",
    "7. Do's and Don'ts",
    "8. Responsive Behavior",
    "9. Agent Prompt Guide",
];

/// The heading over the corner radii in "4. Component Stylings".
const SHAPE_HEADING: &str = "### Shape Tokens";

/// Generated `DESIGN.md` and `tokens.css` texts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exported {
    pub design_md: String,
    pub tokens_css: String,
}

/// One entry in `tokens.css` or `DESIGN.md` that could not be stored in
/// `theme.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unmapped {
    /// `"tokens.css"` or `"DESIGN.md"`.
    pub source: String,
    /// CSS custom property, token name, or section heading.
    pub name: String,
    /// Raw value when the item carried one.
    pub value: Option<String>,
    /// Why it did not map to `Ljos.Design`.
    pub reason: String,
}

/// Why `DESIGN.md` and/or `tokens.css` could not be imported.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error(transparent)]
    Set(#[from] theme::SetError),
    /// Custom properties whose `var()`s lead back to themselves, in the
    /// order followed, the first one again at the end.
    #[error(
        "{file}: {} point at each other through var(), so none of them has a value: give one of them a value",
        .tokens.iter().map(|t| format!("`{t}`")).collect::<Vec<_>>().join(" → ")
    )]
    AliasCycle { file: String, tokens: Vec<String> },
}

/// Planned result of importing `DESIGN.md` and/or `tokens.css` onto an
/// existing `theme.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPlan {
    /// Resulting `theme.json` text (empty when no file existed and no
    /// overrides were needed).
    pub text: String,
    /// Sorted list of `Ljos.Design` roles mapped from the input.
    pub imported: Vec<String>,
    /// Items that could not be mapped to `Ljos.Design`.
    pub unmapped: Vec<Unmapped>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoleKind {
    Color,
    Pixels,
    Weight,
    Milliseconds,
    Real,
    SeedHue,
    Curve,
}

#[derive(Clone, Debug)]
struct RoleMeta {
    token: String,
    singleton: &'static str,
    css_var: String,
    kind: RoleKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum VariantSlot {
    Light,
    Dark,
    LightHigh,
    DarkHigh,
}

impl VariantSlot {
    const ALL: [Self; 4] = [Self::Light, Self::Dark, Self::LightHigh, Self::DarkHigh];

    fn key(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::LightHigh => "lightHigh",
            Self::DarkHigh => "darkHigh",
        }
    }
}

/// Converts a `Ljos.Design` token name (`Colors.accent`, `Spacing.md`,
/// `Shape.medium`, `Typography.bodySize`, `Motion.easeOut`) into its
/// canonical CSS custom property (`--color-accent`, `--spacing-md`,
/// `--radius-medium`, `--font-size-body`, `--motion-ease-out`).
pub fn css_var(token: &str) -> Option<String> {
    let (singleton, name) = token.split_once('.')?;
    match singleton {
        "Colors" => Some(format!("--color-{}", to_kebab(name))),
        "Spacing" => Some(format!("--spacing-{}", to_kebab(name))),
        // A corner is a radius on the web, and `--radius-*` is the name
        // design tools give it.
        "Shape" => Some(format!("--radius-{}", to_kebab(name))),
        "Typography" => {
            if let Some(step) = name.strip_suffix("Size") {
                Some(format!("--font-size-{}", to_kebab(step)))
            } else if let Some(step) = name.strip_suffix("LineHeight") {
                Some(format!("--line-height-{}", to_kebab(step)))
            } else if let Some(step) = name.strip_suffix("Weight") {
                Some(format!("--font-weight-{}", to_kebab(step)))
            } else {
                Some(format!("--typography-{}", to_kebab(name)))
            }
        }
        "Motion" => Some(format!("--motion-{}", to_kebab(name))),
        _ => None,
    }
}

fn to_kebab(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (i, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
        } else if ch == '_' {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    out
}

struct RoleIndex {
    list: Vec<RoleMeta>,
    by_token: HashMap<String, usize>,
    by_css: HashMap<String, usize>,
}

fn role_index() -> &'static RoleIndex {
    static INDEX: OnceLock<RoleIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut list = Vec::new();
        let mut by_token = HashMap::new();
        let mut by_css = HashMap::new();
        for spec in ljos_theme::roles() {
            let token = format!("{}.{}", spec.singleton, spec.name);
            let var = css_var(&token).expect("known Ljos.Design singleton");
            let kind = match (spec.singleton, spec.name.as_str(), spec.kind) {
                (_, _, Kind::Color) => RoleKind::Color,
                ("Colors", "seedHue", _) => RoleKind::SeedHue,
                ("Spacing" | "Shape", _, Kind::Int { .. }) => RoleKind::Pixels,
                ("Typography", n, Kind::Int { .. }) if n.ends_with("Weight") => RoleKind::Weight,
                ("Typography", _, Kind::Int { .. }) => RoleKind::Pixels,
                ("Motion", _, Kind::Int { .. }) => RoleKind::Milliseconds,
                (_, _, Kind::Curve) => RoleKind::Curve,
                (_, _, Kind::Real { .. }) => RoleKind::Real,
                (_, _, Kind::Int { .. }) => RoleKind::Pixels,
            };
            let idx = list.len();
            by_token.insert(token.clone(), idx);
            by_css.insert(var.clone(), idx);
            if spec.singleton == "Typography" {
                by_css.insert(format!("--typography-{}", to_kebab(&spec.name)), idx);
            }
            list.push(RoleMeta {
                token,
                singleton: spec.singleton,
                css_var: var,
                kind,
            });
        }
        RoleIndex {
            list,
            by_token,
            by_css,
        }
    })
}

/// Exports the active tokens for `theme_file` (with parsed `theme`, if any)
/// into `DESIGN.md` and `tokens.css`.
pub fn export(theme_file: &str, theme: Option<&Theme>) -> Exported {
    export_merging(theme_file, theme, None)
}

/// Exports the active tokens for `theme_file` into `DESIGN.md` and
/// `tokens.css`. When `existing_design_md` is given, authored prose (sections
/// 1, 3–9, and any extra author sections) is preserved verbatim while only the
/// generated token tables and header metadata lines are refreshed.
pub fn export_merging(
    theme_file: &str,
    theme: Option<&Theme>,
    existing_design_md: Option<&str>,
) -> Exported {
    let all = theme::tokens(theme, None);
    let tokens_css = render_tokens_css(theme_file, &all);
    let design_md = match existing_design_md {
        Some(existing) if !existing.trim().is_empty() => {
            merge_design_md(existing, theme_file, &all)
        }
        _ => render_design_md(theme_file, &all),
    };
    Exported {
        design_md,
        tokens_css,
    }
}

fn effective_color(token: &Token, variant: &str) -> String {
    let qml = token
        .theme
        .as_ref()
        .and_then(|v| v.get(variant))
        .and_then(Json::as_str)
        .or_else(|| token.module.get(variant).and_then(Json::as_str))
        .unwrap_or("#000000");
    qml_hex_to_css(qml)
}

fn effective_value(token: &Token) -> &Json {
    token.theme.as_ref().unwrap_or(&token.module)
}

fn render_tokens_css(theme_file: &str, tokens: &[Token]) -> String {
    let idx = role_index();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "/* Generated by Ljós Studio from {theme_file} (Ljos.Design tokens). */\n"
    );
    out.push_str(":root {\n");

    let mut colors = Vec::new();
    let mut spacing = Vec::new();
    let mut shape = Vec::new();
    let mut typography = Vec::new();
    let mut motion = Vec::new();

    for tok in tokens {
        let Some(&i) = idx.by_token.get(&tok.token) else {
            continue;
        };
        let meta = &idx.list[i];
        match meta.singleton {
            "Colors" => colors.push((meta, tok)),
            "Spacing" => spacing.push((meta, tok)),
            "Shape" => shape.push((meta, tok)),
            "Typography" => typography.push((meta, tok)),
            "Motion" => motion.push((meta, tok)),
            _ => {}
        }
    }

    out.push_str("  /* Colors (light) */\n");
    for &(meta, tok) in &colors {
        let val = if meta.kind == RoleKind::Color {
            effective_color(tok, "light")
        } else {
            format_css_value(meta.kind, effective_value(tok))
        };
        let _ = writeln!(out, "  {}: {};", meta.css_var, val);
    }

    out.push_str("\n  /* Spacing */\n");
    for &(meta, tok) in &spacing {
        let _ = writeln!(
            out,
            "  {}: {};",
            meta.css_var,
            format_css_value(meta.kind, effective_value(tok))
        );
    }

    out.push_str("\n  /* Shape */\n");
    for &(meta, tok) in &shape {
        let _ = writeln!(
            out,
            "  {}: {};",
            meta.css_var,
            format_css_value(meta.kind, effective_value(tok))
        );
    }

    out.push_str("\n  /* Typography */\n");
    for &(meta, tok) in &typography {
        let _ = writeln!(
            out,
            "  {}: {};",
            meta.css_var,
            format_css_value(meta.kind, effective_value(tok))
        );
    }

    out.push_str("\n  /* Motion */\n");
    for &(meta, tok) in &motion {
        let _ = writeln!(
            out,
            "  {}: {};",
            meta.css_var,
            format_css_value(meta.kind, effective_value(tok))
        );
    }
    out.push_str("}\n");

    let color_roles: Vec<_> = colors
        .into_iter()
        .filter(|(m, _)| m.kind == RoleKind::Color)
        .collect();

    for (query, variant) in [
        ("@media (prefers-color-scheme: dark)", "dark"),
        ("@media (prefers-contrast: more)", "lightHigh"),
        (
            "@media (prefers-color-scheme: dark) and (prefers-contrast: more)",
            "darkHigh",
        ),
    ] {
        let _ = writeln!(out, "\n{query} {{\n  :root {{");
        for &(meta, tok) in &color_roles {
            let _ = writeln!(
                out,
                "    {}: {};",
                meta.css_var,
                effective_color(tok, variant)
            );
        }
        out.push_str("  }\n}\n");
    }

    out
}

fn render_source_theme_line(theme_file: &str, override_count: usize) -> String {
    format!(
        "- **Source theme**: `{theme_file}` ({override_count} overridden {})",
        if override_count == 1 {
            "token"
        } else {
            "tokens"
        }
    )
}

fn render_seed_hue_line(by_token: &HashMap<&str, &Token>) -> Option<String> {
    by_token.get("Colors.seedHue").map(|seed| {
        let val = format_number_json(effective_value(seed));
        format!("- **Seed hue**: `{val}` (`Colors.seedHue` / `--color-seed-hue`)")
    })
}

fn render_color_table(tokens: &[Token]) -> String {
    let idx = role_index();
    let mut out = String::new();
    out.push_str("| Token | CSS Variable | Light | Dark | Light High | Dark High | Source |\n");
    out.push_str("| --- | --- | --- | --- | --- | --- | --- |");
    for tok in tokens {
        let Some(&i) = idx.by_token.get(&tok.token) else {
            continue;
        };
        let meta = &idx.list[i];
        if meta.kind != RoleKind::Color {
            continue;
        }
        let source = if tok.theme.is_some() {
            "theme"
        } else {
            "module"
        };
        let _ = write!(
            out,
            "\n| `{}` | `{}` | `{}` | `{}` | `{}` | `{}` | {} |",
            tok.token,
            meta.css_var,
            effective_color(tok, "light"),
            effective_color(tok, "dark"),
            effective_color(tok, "lightHigh"),
            effective_color(tok, "darkHigh"),
            source
        );
    }
    out
}

fn render_typography_table(tokens: &[Token], by_token: &HashMap<&str, &Token>) -> String {
    let mut out = String::new();
    out.push_str("| Step | Size | Line Height | Weight | CSS Variables | Source |\n");
    out.push_str("| --- | --- | --- | --- | --- | --- |");
    let mut seen_steps = BTreeSet::new();
    for tok in tokens {
        let Some(rest) = tok.token.strip_prefix("Typography.") else {
            continue;
        };
        let Some(step) = rest.strip_suffix("Size") else {
            continue;
        };
        if !seen_steps.insert(step) {
            continue;
        }
        let size_tok = by_token.get(format!("Typography.{step}Size").as_str());
        let lh_tok = by_token.get(format!("Typography.{step}LineHeight").as_str());
        let wt_tok = by_token.get(format!("Typography.{step}Weight").as_str());
        let size = size_tok
            .map(|t| format_css_value(RoleKind::Pixels, effective_value(t)))
            .unwrap_or_default();
        let lh = lh_tok
            .map(|t| format_css_value(RoleKind::Pixels, effective_value(t)))
            .unwrap_or_default();
        let wt = wt_tok
            .map(|t| format_css_value(RoleKind::Weight, effective_value(t)))
            .unwrap_or_default();
        let kebab = to_kebab(step);
        let customized = [size_tok, lh_tok, wt_tok]
            .into_iter()
            .flatten()
            .any(|t| t.theme.is_some());
        let source = if customized { "theme" } else { "module" };
        let _ = write!(
            out,
            "\n| `{step}` | `{size}` | `{lh}` | `{wt}` | `--font-size-{kebab}`, `--line-height-{kebab}`, `--font-weight-{kebab}` | {source} |"
        );
    }
    out
}

fn render_motion_table(tokens: &[Token]) -> String {
    render_value_table(tokens, "Motion")
}

fn render_spacing_table(tokens: &[Token]) -> String {
    render_value_table(tokens, "Spacing")
}

fn render_shape_table(tokens: &[Token]) -> String {
    render_value_table(tokens, "Shape")
}

/// A table of `singleton`'s roles, one value each.
fn render_value_table(tokens: &[Token], singleton: &str) -> String {
    let idx = role_index();
    let mut out = String::new();
    out.push_str("| Token | CSS Variable | Value | Source |\n");
    out.push_str("| --- | --- | --- | --- |");
    for tok in tokens {
        let Some(&i) = idx.by_token.get(&tok.token) else {
            continue;
        };
        let meta = &idx.list[i];
        if meta.singleton != singleton {
            continue;
        }
        let source = if tok.theme.is_some() {
            "theme"
        } else {
            "module"
        };
        let _ = write!(
            out,
            "\n| `{}` | `{}` | `{}` | {} |",
            tok.token,
            meta.css_var,
            format_css_value(meta.kind, effective_value(tok)),
            source
        );
    }
    out
}

fn render_elevation_table(by_token: &HashMap<&str, &Token>) -> String {
    let mut out = String::new();
    out.push_str("| Role | Token | Light | Dark |\n");
    out.push_str("| --- | --- | --- | --- |");
    for (label, name) in [
        ("Canvas", "Colors.canvas"),
        ("Surface", "Colors.surface"),
        ("Raised surface", "Colors.surfaceRaised"),
        ("Border", "Colors.border"),
        ("Strong border", "Colors.borderStrong"),
        ("Scrim", "Colors.scrim"),
        ("Shadow", "Colors.shadow"),
    ] {
        if let Some(tok) = by_token.get(name) {
            let _ = write!(
                out,
                "\n| {label} | `{name}` | `{}` | `{}` |",
                effective_color(tok, "light"),
                effective_color(tok, "dark"),
            );
        }
    }
    out
}

fn render_standard_section(
    section_idx: usize,
    theme_file: &str,
    tokens: &[Token],
    by_token: &HashMap<&str, &Token>,
    override_count: usize,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "## {}\n", SECTIONS[section_idx]);
    match section_idx {
        0 => {
            let _ = writeln!(
                out,
                "{}",
                render_source_theme_line(theme_file, override_count)
            );
            if let Some(seed_line) = render_seed_hue_line(by_token) {
                let _ = writeln!(out, "{seed_line}");
            }
            out.push_str(
                "\n<!-- Describe the brand personality, visual mood, and aesthetic direction here. -->",
            );
        }
        1 => {
            out.push_str(&render_color_table(tokens));
        }
        2 => {
            out.push_str(&render_typography_table(tokens, by_token));
            out.push_str(
                "\n\n<!-- Specify font families, fallback stacks, and typographic pairing rules here. -->",
            );
        }
        3 => {
            out.push_str("### Motion & Interaction Tokens\n\n");
            out.push_str(&render_motion_table(tokens));
            out.push_str("\n\n");
            out.push_str(SHAPE_HEADING);
            out.push_str("\n\n");
            out.push_str(&render_shape_table(tokens));
            out.push_str(
                "\n\n<!-- Document button, input, card, badge, modal recipes and border radii here. -->",
            );
        }
        4 => {
            out.push_str(&render_spacing_table(tokens));
            out.push_str(
                "\n\n<!-- Document page grids, container max-widths, and whitespace hierarchy here. -->",
            );
        }
        5 => {
            out.push_str(&render_elevation_table(by_token));
            out.push_str(
                "\n\n<!-- Document elevation tiers, shadow offsets/blurs, and z-index layers here. -->",
            );
        }
        6 => {
            out.push_str(
                "<!-- Add brand-specific visual and copy do's and don'ts here. Ljos.Design enforces WCAG contrast automatically. -->",
            );
        }
        7 => {
            out.push_str(
                "<!-- Document responsive breakpoints (Studio previews: Desktop 1280x800, Tablet 820x1180, Phone 390x844) and layout adaptations here. -->",
            );
        }
        8 => {
            out.push_str(
                "<!-- Add project-specific coding agent instructions here. Reference tokens.css (--color-*, --spacing-*, --radius-*, --font-size-*, --line-height-*, --font-weight-*, --motion-*) or Ljos.Design singletons in QML. -->",
            );
        }
        _ => {}
    }
    out
}

fn render_design_md(theme_file: &str, tokens: &[Token]) -> String {
    let by_token: HashMap<&str, &Token> = tokens.iter().map(|t| (t.token.as_str(), t)).collect();
    let override_count = tokens.iter().filter(|t| t.theme.is_some()).count();

    let mut out = String::new();
    out.push_str("# Design System\n\n");
    let _ = writeln!(
        out,
        "> Portable design contract exported by Ljós Studio from `{theme_file}`."
    );
    out.push_str("> Machine-readable custom properties live in `tokens.css`.\n");

    for idx in 0..SECTIONS.len() {
        out.push('\n');
        out.push_str(&render_standard_section(
            idx,
            theme_file,
            tokens,
            &by_token,
            override_count,
        ));
        out.push('\n');
    }

    out
}

#[derive(Clone, Copy)]
struct LineSpan {
    start: usize,
    content_end: usize,
    end: usize,
}

fn line_spans(text: &str) -> Vec<LineSpan> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && bytes[i] != b'\n' {
            i += 1;
        }
        let content_end = if i > start && bytes[i - 1] == b'\r' {
            i - 1
        } else {
            i
        };
        if i < bytes.len() && bytes[i] == b'\n' {
            i += 1;
        }
        spans.push(LineSpan {
            start,
            content_end,
            end: i,
        });
    }
    spans
}

fn is_fence_delim(trimmed: &str) -> Option<char> {
    if trimmed.starts_with("```") {
        Some('`')
    } else if trimmed.starts_with("~~~") {
        Some('~')
    } else {
        None
    }
}

struct ExistingSection<'a> {
    heading_line: &'a str,
    title: &'a str,
    body: &'a str,
}

fn split_h2_sections(text: &str) -> (&str, Vec<ExistingSection<'_>>) {
    let spans = line_spans(text);
    let mut headings: Vec<(usize, usize, &str)> = Vec::new();
    let mut fence: Option<char> = None;
    let mut in_comment = false;

    for span in &spans {
        let line = &text[span.start..span.content_end];
        let trimmed = line.trim();
        if let Some(delim) = is_fence_delim(trimmed) {
            match fence {
                Some(open) if open == delim => fence = None,
                None => fence = Some(delim),
                _ => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        if in_comment {
            if trimmed.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if trimmed.starts_with("<!--") {
            if !trimmed.contains("-->") {
                in_comment = true;
            }
            continue;
        }
        if let Some(title) = trimmed.strip_prefix("## ") {
            headings.push((span.start, span.end, title.trim()));
        }
    }

    let Some(&(first_start, _, _)) = headings.first() else {
        return (text, Vec::new());
    };
    let preamble = &text[..first_start];
    let mut sections = Vec::with_capacity(headings.len());
    for (idx, &(start, end, title)) in headings.iter().enumerate() {
        let body_end = headings
            .get(idx + 1)
            .map_or(text.len(), |&(next_start, _, _)| next_start);
        sections.push(ExistingSection {
            heading_line: &text[start..end],
            title,
            body: &text[end..body_end],
        });
    }
    (preamble, sections)
}

fn match_standard_section(title: &str) -> Option<usize> {
    let norm = title.trim();
    let unnumbered = strip_section_number(norm);
    SECTIONS.iter().position(|expected| {
        norm.eq_ignore_ascii_case(expected)
            || unnumbered.eq_ignore_ascii_case(strip_section_number(expected))
    })
}

fn strip_section_number(title: &str) -> &str {
    let bytes = title.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0 && i < bytes.len() && bytes[i] == b'.' {
        title[i + 1..].trim_start()
    } else {
        title
    }
}

fn with_eol(text: &str, eol: &str) -> String {
    if eol == "\n" {
        text.to_owned()
    } else {
        text.replace('\n', eol)
    }
}

fn merge_section_one(body: &str, source_line: &str, seed_line: Option<&str>) -> String {
    let spans = line_spans(body);
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    let mut fence: Option<char> = None;
    let mut in_comment = false;

    for span in &spans {
        let line = &body[span.start..span.content_end];
        let trimmed = line.trim();
        if let Some(delim) = is_fence_delim(trimmed) {
            match fence {
                Some(open) if open == delim => fence = None,
                None => fence = Some(delim),
                _ => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        if in_comment {
            if trimmed.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if trimmed.starts_with("<!--") {
            if !trimmed.contains("-->") {
                in_comment = true;
            }
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            && let Some((label, _)) = parse_bold_bullet(rest)
        {
            let lower = label.to_ascii_lowercase();
            if lower == "source theme" {
                replacements.push((span.start, span.content_end, source_line.to_owned()));
            } else if lower == "seed hue"
                && let Some(seed) = seed_line
            {
                replacements.push((span.start, span.content_end, seed.to_owned()));
            }
        }
    }

    if replacements.is_empty() {
        return body.to_owned();
    }

    let mut out = String::with_capacity(body.len() + 64);
    let mut cursor = 0;
    for (start, end, replacement) in replacements {
        out.push_str(&body[cursor..start]);
        out.push_str(&replacement);
        cursor = end;
    }
    out.push_str(&body[cursor..]);
    out
}

struct TableSpan<'a> {
    start: usize,
    end: usize,
    headers: Vec<String>,
    rows: Vec<&'a str>,
    preceding_h3: Option<&'a str>,
}

fn find_md_tables(body: &str) -> Vec<TableSpan<'_>> {
    let spans = line_spans(body);
    let mut tables = Vec::new();
    let mut fence: Option<char> = None;
    let mut in_comment = false;
    let mut last_h3: Option<&str> = None;
    let mut i = 0;

    while i < spans.len() {
        let span = spans[i];
        let line = &body[span.start..span.content_end];
        let trimmed = line.trim();

        if let Some(delim) = is_fence_delim(trimmed) {
            match fence {
                Some(open) if open == delim => fence = None,
                None => fence = Some(delim),
                _ => {}
            }
            i += 1;
            continue;
        }
        if fence.is_some() {
            i += 1;
            continue;
        }
        if in_comment {
            if trimmed.contains("-->") {
                in_comment = false;
            }
            i += 1;
            continue;
        }
        if trimmed.starts_with("<!--") {
            if !trimmed.contains("-->") {
                in_comment = true;
            }
            i += 1;
            continue;
        }
        if let Some(h3) = trimmed.strip_prefix("### ") {
            last_h3 = Some(h3.trim());
            i += 1;
            continue;
        }

        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            let table_start = span.start;
            let mut j = i;
            while j < spans.len() {
                let t = body[spans[j].start..spans[j].content_end].trim();
                if t.starts_with('|') && t.ends_with('|') {
                    j += 1;
                } else {
                    break;
                }
            }
            if j - i >= 2 {
                let header_line = body[spans[i].start..spans[i].content_end].trim();
                let sep_line = body[spans[i + 1].start..spans[i + 1].content_end].trim();
                let sep = split_md_row(sep_line);
                if is_md_separator(&sep) {
                    let headers = split_md_row(header_line)
                        .into_iter()
                        .map(|h| h.to_ascii_lowercase())
                        .collect();
                    let rows = spans[i + 2..j]
                        .iter()
                        .map(|s| body[s.start..s.content_end].trim())
                        .collect();
                    tables.push(TableSpan {
                        start: table_start,
                        end: spans[j - 1].content_end,
                        headers,
                        rows,
                        preceding_h3: last_h3,
                    });
                }
            }
            i = j;
            continue;
        }

        if !trimmed.is_empty() {
            last_h3 = None;
        }
        i += 1;
    }

    tables
}

fn has_header(headers: &[String], names: &[&str]) -> bool {
    headers.iter().any(|h| names.contains(&h.as_str()))
}

fn is_color_palette_table(t: &TableSpan<'_>) -> bool {
    has_header(&t.headers, &["light"])
        && has_header(
            &t.headers,
            &["token", "role", "css variable", "css var", "variable"],
        )
}

fn is_typography_table(t: &TableSpan<'_>) -> bool {
    has_header(&t.headers, &["step"])
        && has_header(&t.headers, &["size"])
        && has_header(&t.headers, &["line height", "line-height"])
        && has_header(&t.headers, &["weight"])
}

fn is_motion_table(t: &TableSpan<'_>) -> bool {
    let header_ok = has_header(&t.headers, &["value"])
        && has_header(
            &t.headers,
            &["token", "css variable", "css var", "variable"],
        );
    if !header_ok {
        return false;
    }
    let h3_motion = t
        .preceding_h3
        .is_some_and(|h| h.to_ascii_lowercase().contains("motion"));
    let row_motion = t
        .rows
        .iter()
        .any(|r| r.contains("Motion.") || r.contains("--motion-"));
    h3_motion || row_motion
}

/// A Shape table is told from Motion's, which shares its columns, by its
/// rows or the `### Shape` heading over it.
fn is_shape_table(t: &TableSpan<'_>) -> bool {
    let header_ok = has_header(&t.headers, &["value"])
        && has_header(
            &t.headers,
            &["token", "css variable", "css var", "variable"],
        );
    if !header_ok {
        return false;
    }
    let h3_shape = t
        .preceding_h3
        .is_some_and(|h| h.to_ascii_lowercase().starts_with("shape"));
    let row_shape = t
        .rows
        .iter()
        .any(|r| r.contains("Shape.") || r.contains("--radius-"));
    h3_shape || row_shape
}

/// `body` with its Shape table refreshed, or, in a DESIGN.md written before
/// Shape roles existed, the table added under its heading right after the
/// Motion table, so the author's prose below keeps its place.
fn replace_or_follow_motion(body: &str, table: &str, eol: &str) -> String {
    let tables = find_md_tables(body);
    if let Some(found) = tables.iter().find(|t| is_shape_table(t)) {
        let mut out = String::with_capacity(body.len() + table.len());
        out.push_str(&body[..found.start]);
        out.push_str(&with_eol(table, eol));
        out.push_str(&body[found.end..]);
        return out;
    }
    let block = with_eol(&format!("{SHAPE_HEADING}\n\n{table}"), eol);
    let Some(motion) = tables.iter().find(|t| is_motion_table(t)) else {
        return format!(
            "{}{eol}{eol}{block}{eol}",
            body.trim_end_matches(['\r', '\n'])
        );
    };
    let mut out = String::with_capacity(body.len() + block.len() + 8);
    out.push_str(&body[..motion.end]);
    out.push_str(eol);
    out.push_str(eol);
    out.push_str(&block);
    out.push_str(&body[motion.end..]);
    out
}

fn is_spacing_table(t: &TableSpan<'_>) -> bool {
    let header_ok = has_header(&t.headers, &["value"])
        && has_header(
            &t.headers,
            &["token", "css variable", "css var", "variable"],
        );
    if !header_ok {
        return false;
    }
    let row_spacing = t
        .rows
        .iter()
        .any(|r| r.contains("Spacing.") || r.contains("--spacing-"));
    let empty_canonical = t.rows.is_empty()
        && has_header(&t.headers, &["token"])
        && has_header(&t.headers, &["css variable"]);
    row_spacing || empty_canonical
}

fn is_elevation_table(t: &TableSpan<'_>) -> bool {
    let header_ok =
        has_header(&t.headers, &["light"]) && has_header(&t.headers, &["token", "role"]);
    if !header_ok {
        return false;
    }
    let row_colors = t.rows.iter().any(|r| r.contains("Colors."));
    let canonical = t.rows.is_empty()
        && has_header(&t.headers, &["role"])
        && has_header(&t.headers, &["token"])
        && has_header(&t.headers, &["dark"]);
    row_colors || canonical
}

fn replace_or_prepend_table(
    body: &str,
    predicate: impl Fn(&TableSpan<'_>) -> bool,
    new_table: &str,
    prepend_block: &str,
    eol: &str,
) -> String {
    let tables = find_md_tables(body);
    if let Some(found) = tables.into_iter().find(predicate) {
        let mut out = String::with_capacity(body.len() + new_table.len());
        out.push_str(&body[..found.start]);
        out.push_str(&with_eol(new_table, eol));
        out.push_str(&body[found.end..]);
        return out;
    }

    let block = with_eol(prepend_block, eol);
    let trimmed_start = body.trim_start_matches(['\r', '\n']);
    if trimmed_start.trim().is_empty() {
        format!("{eol}{block}{eol}{eol}")
    } else {
        format!("{eol}{block}{eol}{eol}{trimmed_start}")
    }
}

fn merge_design_md(existing: &str, theme_file: &str, tokens: &[Token]) -> String {
    let by_token: HashMap<&str, &Token> = tokens.iter().map(|t| (t.token.as_str(), t)).collect();
    let override_count = tokens.iter().filter(|t| t.theme.is_some()).count();
    let eol = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };

    let (preamble, sections) = split_h2_sections(existing);
    let mut seen = [false; SECTIONS.len()];
    let mut out = String::with_capacity(existing.len() + 1024);
    out.push_str(preamble);

    let source_line = render_source_theme_line(theme_file, override_count);
    let seed_line = render_seed_hue_line(&by_token);

    for sec in sections {
        out.push_str(sec.heading_line);
        let Some(idx) = match_standard_section(sec.title) else {
            out.push_str(sec.body);
            continue;
        };
        seen[idx] = true;
        match idx {
            0 => out.push_str(&merge_section_one(
                sec.body,
                &source_line,
                seed_line.as_deref(),
            )),
            1 => {
                let table = render_color_table(tokens);
                out.push_str(&replace_or_prepend_table(
                    sec.body,
                    is_color_palette_table,
                    &table,
                    &table,
                    eol,
                ));
            }
            2 => {
                let table = render_typography_table(tokens, &by_token);
                out.push_str(&replace_or_prepend_table(
                    sec.body,
                    is_typography_table,
                    &table,
                    &table,
                    eol,
                ));
            }
            3 => {
                let table = render_motion_table(tokens);
                let prepend = format!("### Motion & Interaction Tokens\n\n{table}");
                let body =
                    replace_or_prepend_table(sec.body, is_motion_table, &table, &prepend, eol);
                out.push_str(&replace_or_follow_motion(
                    &body,
                    &render_shape_table(tokens),
                    eol,
                ));
            }
            4 => {
                let table = render_spacing_table(tokens);
                out.push_str(&replace_or_prepend_table(
                    sec.body,
                    is_spacing_table,
                    &table,
                    &table,
                    eol,
                ));
            }
            5 => {
                let table = render_elevation_table(&by_token);
                out.push_str(&replace_or_prepend_table(
                    sec.body,
                    is_elevation_table,
                    &table,
                    &table,
                    eol,
                ));
            }
            _ => out.push_str(sec.body),
        }
    }

    for (idx, present) in seen.iter().enumerate() {
        if *present {
            continue;
        }
        if !out.is_empty() {
            if !out.ends_with('\n') {
                out.push_str(eol);
            }
            if !out.ends_with("\n\n") && !out.ends_with("\r\n\r\n") {
                out.push_str(eol);
            }
        }
        let rendered = render_standard_section(idx, theme_file, tokens, &by_token, override_count);
        out.push_str(&with_eol(&rendered, eol));
        out.push_str(eol);
    }

    out
}

/// Computes a lossless update plan for `theme.json` (`before`, empty when no
/// file exists) from `design_md` and/or `tokens_css`.
///
/// # Errors
/// Returns [`ImportError::Set`] if `before` is malformed JSON Studio cannot
/// splice, and [`ImportError::AliasCycle`] if `tokens.css`'s `var()`s go
/// round in a circle.
pub fn plan_import(
    theme_file: &str,
    before: &str,
    design_md: Option<&str>,
    tokens_css: Option<&str>,
) -> Result<ImportPlan, ImportError> {
    let mut parsed = ParsedTokens::default();
    let mut unmapped = Vec::new();

    if let Some(css) = tokens_css {
        parse_css(css, TOKENS_CSS, false, &mut parsed, &mut unmapped)?;
    }
    if let Some(md) = design_md {
        let fill_only = tokens_css.is_some();
        parse_design_md(md, fill_only, &mut parsed, &mut unmapped)?;
    }

    let current_theme = if before.trim().is_empty() {
        None
    } else {
        theme::read(theme_file, before).ok()
    };
    let current_tokens = theme::tokens(current_theme.as_ref(), None);
    let current_by_token: HashMap<&str, &Token> = current_tokens
        .iter()
        .map(|t| (t.token.as_str(), t))
        .collect();

    let current_hue = current_theme
        .as_ref()
        .and_then(Theme::seed_hue)
        .unwrap_or(f64::from(DEFAULT_HUE));
    let target_hue = parsed
        .values
        .get("Colors.seedHue")
        .and_then(Json::as_f64)
        .unwrap_or(current_hue);

    let seed_json = format!("{{ \"Colors\": {{ \"seedHue\": {target_hue} }} }}");
    let seed_theme = theme::read(theme_file, &seed_json).ok();
    let target_defaults = theme::tokens(seed_theme.as_ref(), None);
    let default_by_token: HashMap<&str, &Token> = target_defaults
        .iter()
        .map(|t| (t.token.as_str(), t))
        .collect();

    let mut after = before.to_owned();
    let mut imported = BTreeSet::new();

    if let Some(val) = parsed.values.get("Colors.seedHue") {
        imported.insert("Colors.seedHue".to_owned());
        let cur = current_by_token
            .get("Colors.seedHue")
            .map(|t| effective_value(t));
        let same_as_current = cur.is_some_and(|c| json_eq(c, val));
        if !same_as_current {
            let is_default = val
                .as_f64()
                .is_some_and(|n| (n - f64::from(DEFAULT_HUE)).abs() < 1e-9);
            if is_default {
                if current_by_token
                    .get("Colors.seedHue")
                    .and_then(|t| t.theme.as_ref())
                    .is_some()
                {
                    after = theme::set(&after, "Colors.seedHue", None, None)?;
                }
            } else {
                after = theme::set(&after, "Colors.seedHue", None, Some(val))?;
            }
        }
    }

    for (token, val) in &parsed.values {
        if token == "Colors.seedHue" {
            continue;
        }
        imported.insert(token.clone());
        let cur_tok = current_by_token.get(token.as_str());
        if cur_tok.is_some_and(|t| json_eq(effective_value(t), val)) {
            continue;
        }
        let is_default = default_by_token
            .get(token.as_str())
            .is_some_and(|t| json_eq(&t.module, val));
        if is_default {
            if cur_tok.and_then(|t| t.theme.as_ref()).is_some() {
                after = theme::set(&after, token, None, None)?;
            }
        } else {
            after = theme::set(&after, token, None, Some(val))?;
        }
    }

    let hue_changed = (target_hue - current_hue).abs() >= 1e-9;
    for (token, incoming) in &parsed.colors {
        imported.insert(token.clone());
        let Some(&cur_tok) = current_by_token.get(token.as_str()) else {
            continue;
        };
        let Some(&def_tok) = default_by_token.get(token.as_str()) else {
            continue;
        };

        let current_eff = |slot: VariantSlot| -> String {
            let k = slot.key();
            cur_tok
                .theme
                .as_ref()
                .and_then(|v| v.get(k))
                .and_then(Json::as_str)
                .or_else(|| cur_tok.module.get(k).and_then(Json::as_str))
                .unwrap_or("#000000")
                .to_owned()
        };
        let module_def = |slot: VariantSlot| -> String {
            def_tok
                .module
                .get(slot.key())
                .and_then(Json::as_str)
                .unwrap_or("#000000")
                .to_owned()
        };

        let desired: BTreeMap<VariantSlot, String> = VariantSlot::ALL
            .into_iter()
            .map(|slot| {
                let hex = incoming.get(&slot).cloned().unwrap_or_else(|| {
                    if hue_changed {
                        cur_tok
                            .theme
                            .as_ref()
                            .and_then(|v| v.get(slot.key()))
                            .and_then(Json::as_str)
                            .map(ToOwned::to_owned)
                            .unwrap_or_else(|| module_def(slot))
                    } else {
                        current_eff(slot)
                    }
                });
                (slot, hex)
            })
            .collect();

        if !hue_changed
            && VariantSlot::ALL
                .into_iter()
                .all(|slot| desired[&slot] == current_eff(slot))
        {
            continue;
        }

        let diffs: Vec<(VariantSlot, &str)> = VariantSlot::ALL
            .into_iter()
            .filter_map(|slot| {
                let want = desired[&slot].as_str();
                (want != module_def(slot)).then_some((slot, want))
            })
            .collect();

        let was_set = cur_tok.theme.is_some();

        if diffs.is_empty() {
            if was_set {
                after = theme::set(&after, token, None, None)?;
            }
            continue;
        }

        let light = desired[&VariantSlot::Light].as_str();
        let dark = desired[&VariantSlot::Dark].as_str();
        let light_high_default =
            desired[&VariantSlot::LightHigh] == module_def(VariantSlot::LightHigh);
        let dark_high_default =
            desired[&VariantSlot::DarkHigh] == module_def(VariantSlot::DarkHigh);
        if light == dark && light_high_default && dark_high_default {
            after = theme::set(&after, token, None, Some(&json!(light)))?;
            continue;
        }

        if was_set {
            after = theme::set(&after, token, None, None)?;
        }
        for (slot, hex) in diffs {
            after = theme::set(&after, token, Some(slot.key()), Some(&json!(hex)))?;
        }
    }

    Ok(ImportPlan {
        text: after,
        imported: imported.into_iter().collect(),
        unmapped,
    })
}

#[derive(Default)]
struct ParsedTokens {
    values: BTreeMap<String, Json>,
    colors: BTreeMap<String, BTreeMap<VariantSlot, String>>,
}

impl ParsedTokens {
    fn set_value(&mut self, token: &str, value: Json, fill_only: bool) {
        if fill_only && self.values.contains_key(token) {
            return;
        }
        self.values.insert(token.to_owned(), value);
    }

    fn set_color(&mut self, token: &str, slot: VariantSlot, hex: String, fill_only: bool) {
        let entry = self.colors.entry(token.to_owned()).or_default();
        if fill_only && entry.contains_key(&slot) {
            return;
        }
        entry.insert(slot, hex);
    }
}

// ------------------------------------------------------------ CSS parser

fn parse_css(
    input: &str,
    source: &str,
    fill_only: bool,
    out: &mut ParsedTokens,
    unmapped: &mut Vec<Unmapped>,
) -> Result<(), ImportError> {
    let cleaned = strip_css_comments(input);
    let mut decls = Vec::new();
    parse_css_block(&cleaned, VariantSlot::Light, &mut decls);
    let aliases = Aliases::new(&decls);
    for decl in &decls {
        let value = match aliases.resolve(&decl.value, decl.ctx, &mut Vec::new(), 0) {
            Err(cycle) => {
                return Err(ImportError::AliasCycle {
                    file: source.to_owned(),
                    tokens: cycle,
                });
            }
            Ok(unresolved @ (Substituted::Missing(_) | Substituted::TooDeep)) => {
                // Only a property Studio would store is worth the reason;
                // an unmapped one is reported as unmapped below either way.
                if role_index()
                    .by_css
                    .contains_key(&decl.prop.to_ascii_lowercase())
                {
                    // Named by its variant: a `var()` in `:root` that only
                    // a dark block sets has no light value, yet is still
                    // imported for dark below.
                    let variant = decl.ctx.key();
                    let reason = match unresolved {
                        Substituted::Missing(name) => format!(
                            "`var({name})` names a custom property {source} does not set in {variant}"
                        ),
                        _ => {
                            format!("its `var()`s nest more than {MAX_VAR_DEPTH} deep in {variant}")
                        }
                    };
                    unmapped.push(Unmapped {
                        source: source.to_owned(),
                        name: decl.prop.clone(),
                        value: Some(decl.value.clone()),
                        reason,
                    });
                    continue;
                }
                decl.value.clone()
            }
            Ok(Substituted::Value(value, _)) => value,
        };
        parse_css_decl(
            &decl.prop,
            &decl.value,
            &value,
            decl.ctx,
            source,
            fill_only,
            out,
            unmapped,
        );
    }
    // A property set once in `:root` as `var(--x)` follows `--x` into
    // every variant that sets `--x` again, as a browser computes it.
    for decl in decls
        .iter()
        .filter(|d| d.ctx == VariantSlot::Light && d.value.contains("var("))
    {
        if !role_index()
            .by_css
            .contains_key(&decl.prop.to_ascii_lowercase())
        {
            continue;
        }
        for ctx in [
            VariantSlot::Dark,
            VariantSlot::LightHigh,
            VariantSlot::DarkHigh,
        ] {
            if aliases.declared(&decl.prop, ctx) {
                continue;
            }
            if let Ok(Substituted::Value(value, true)) = aliases.resolve(
                &decl.value,
                ctx,
                &mut vec![decl.prop.to_ascii_lowercase()],
                0,
            ) {
                parse_css_decl(
                    &decl.prop,
                    &decl.value,
                    &value,
                    ctx,
                    source,
                    fill_only,
                    out,
                    &mut Vec::new(),
                );
            }
        }
    }
    Ok(())
}

/// One custom property as `tokens.css` sets it, in the variant whose
/// block it is in.
struct CssDecl {
    prop: String,
    value: String,
    ctx: VariantSlot,
}

enum Substituted {
    /// The value with every `var()` replaced; `true` when one of them was
    /// set in the very variant asked about rather than one it falls back to.
    Value(String, bool),
    /// The first `var()` that names nothing and has no fallback.
    Missing(String),
    /// `var()`s, through aliases or fallbacks, nested past
    /// [`MAX_VAR_DEPTH`].
    TooDeep,
}

/// How deep `var()`s may nest, through aliases and fallbacks, before a
/// value is given up on: a file of a few thousand nested fallbacks would
/// otherwise take the stack.
const MAX_VAR_DEPTH: usize = 32;

/// The custom properties of one `tokens.css`, for `var()` to look up.
struct Aliases<'a> {
    /// The last value each lower-cased property is set to in each variant.
    by_name: HashMap<(String, VariantSlot), &'a str>,
}

impl<'a> Aliases<'a> {
    fn new(decls: &'a [CssDecl]) -> Self {
        let by_name = decls
            .iter()
            .map(|d| ((d.prop.to_ascii_lowercase(), d.ctx), d.value.as_str()))
            .collect();
        Self { by_name }
    }

    fn declared(&self, prop: &str, ctx: VariantSlot) -> bool {
        self.by_name.contains_key(&(prop.to_ascii_lowercase(), ctx))
    }

    /// Where a variant's property comes from when its own block does not
    /// set it: the blocks whose conditions it also meets, `:root` last.
    fn cascade(ctx: VariantSlot) -> &'static [VariantSlot] {
        match ctx {
            VariantSlot::Light => &[VariantSlot::Light],
            VariantSlot::Dark => &[VariantSlot::Dark, VariantSlot::Light],
            VariantSlot::LightHigh => &[VariantSlot::LightHigh, VariantSlot::Light],
            VariantSlot::DarkHigh => &[
                VariantSlot::DarkHigh,
                VariantSlot::Dark,
                VariantSlot::LightHigh,
                VariantSlot::Light,
            ],
        }
    }

    /// `value` with each `var(--name[, fallback])` replaced by what
    /// `--name` is in `ctx`, following chains. `seen` holds the
    /// properties being looked up, so a chain back into one is a cycle,
    /// returned as its names from where it closes. `depth` counts the
    /// `var()`s this one is inside.
    fn resolve(
        &self,
        value: &str,
        ctx: VariantSlot,
        seen: &mut Vec<String>,
        depth: usize,
    ) -> Result<Substituted, Vec<String>> {
        if depth > MAX_VAR_DEPTH {
            return Ok(Substituted::TooDeep);
        }
        let mut out = String::with_capacity(value.len());
        let mut own = false;
        let mut rest = value;
        while let Some(at) = find_var(rest) {
            out.push_str(&rest[..at]);
            let args_start = at + 4;
            let Some(len) = closing_paren(&rest[args_start..]) else {
                // Unbalanced: leave it as written for the value's parser to refuse.
                out.push_str(&rest[at..]);
                return Ok(Substituted::Value(out, own));
            };
            let args = &rest[args_start..args_start + len];
            rest = &rest[args_start + len + 1..];
            let (name, fallback) = match top_level_comma(args) {
                Some(comma) => (args[..comma].trim(), Some(args[comma + 1..].trim())),
                None => (args.trim(), None),
            };
            let key = name.to_ascii_lowercase();
            if let Some(from) = seen.iter().position(|s| *s == key) {
                let mut cycle: Vec<String> = seen[from..].to_vec();
                cycle.push(key);
                return Err(cycle);
            }
            let found = Self::cascade(ctx)
                .iter()
                .find_map(|slot| self.by_name.get(&(key.clone(), *slot)).map(|v| (*slot, *v)));
            let replaced = match (found, fallback) {
                (Some((slot, target)), _) => {
                    own |= slot == ctx;
                    seen.push(key);
                    let inner = self.resolve(target, ctx, seen, depth + 1);
                    seen.pop();
                    inner?
                }
                (None, Some(fallback)) => self.resolve(fallback, ctx, seen, depth + 1)?,
                (None, None) => return Ok(Substituted::Missing(name.to_owned())),
            };
            match replaced {
                Substituted::Value(text, inner_own) => {
                    own |= inner_own;
                    out.push_str(&text);
                }
                unresolved @ (Substituted::Missing(_) | Substituted::TooDeep) => {
                    return Ok(unresolved);
                }
            }
        }
        out.push_str(rest);
        Ok(Substituted::Value(out, own))
    }
}

/// Where the first `var(` in `text` starts, in any case.
fn find_var(text: &str) -> Option<usize> {
    text.as_bytes()
        .windows(4)
        .position(|w| w.eq_ignore_ascii_case(b"var("))
}

/// The length of what is inside the parenthesis `text` follows.
fn closing_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, b) in text.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' if depth == 0 => return Some(i),
            b')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn top_level_comma(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, b) in text.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

fn strip_css_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push(' ');
        } else {
            let ch = input[i..].chars().next().expect("valid UTF-8");
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn parse_css_block(block: &str, ctx: VariantSlot, decls: &mut Vec<CssDecl>) {
    let bytes = block.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b';') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        let mut depth = 0usize;
        let mut in_quote: Option<u8> = None;
        let mut found_brace = false;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = in_quote {
                if b == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if b == q {
                    in_quote = None;
                }
                i += 1;
                continue;
            }
            match b {
                b'"' | b'\'' => {
                    in_quote = Some(b);
                    i += 1;
                }
                b'(' => {
                    depth += 1;
                    i += 1;
                }
                b')' => {
                    depth = depth.saturating_sub(1);
                    i += 1;
                }
                b'{' if depth == 0 => {
                    found_brace = true;
                    break;
                }
                b';' if depth == 0 => break,
                _ => i += 1,
            }
        }
        let head = block[start..i].trim();
        if found_brace {
            let body_start = i + 1;
            let mut brace_depth = 1usize;
            i = body_start;
            let mut q: Option<u8> = None;
            while i < bytes.len() && brace_depth > 0 {
                let b = bytes[i];
                if let Some(quote) = q {
                    if b == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                        continue;
                    }
                    if b == quote {
                        q = None;
                    }
                    i += 1;
                    continue;
                }
                match b {
                    b'"' | b'\'' => q = Some(b),
                    b'{' => brace_depth += 1,
                    b'}' => brace_depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            let body_end = if brace_depth == 0 { i - 1 } else { i };
            let body = &block[body_start..body_end];
            let next_ctx = variant_for_prelude(head, ctx);
            parse_css_block(body, next_ctx, decls);
        } else {
            if let Some(decl) = css_decl(head, ctx) {
                decls.push(decl);
            }
            if i < bytes.len() && bytes[i] == b';' {
                i += 1;
            }
        }
    }
}

fn variant_for_prelude(prelude: &str, current: VariantSlot) -> VariantSlot {
    let lower = prelude.to_ascii_lowercase();
    let dark = lower.contains("prefers-color-scheme: dark")
        || lower.contains("prefers-color-scheme:dark")
        || lower.contains("data-theme=\"dark\"")
        || lower.contains("data-theme='dark'")
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.')
            .any(|tok| tok == ".dark");
    let high = lower.contains("prefers-contrast: more")
        || lower.contains("prefers-contrast:more")
        || lower.contains("data-contrast=\"high\"")
        || lower.contains("data-contrast='high'");
    match (dark, high) {
        (true, true) => VariantSlot::DarkHigh,
        (true, false) => {
            if current == VariantSlot::LightHigh {
                VariantSlot::DarkHigh
            } else {
                VariantSlot::Dark
            }
        }
        (false, true) => {
            if current == VariantSlot::Dark {
                VariantSlot::DarkHigh
            } else {
                VariantSlot::LightHigh
            }
        }
        (false, false) => current,
    }
}

fn css_decl(decl: &str, ctx: VariantSlot) -> Option<CssDecl> {
    let (prop, raw_val) = decl.split_once(':')?;
    let prop = prop.trim();
    if !prop.starts_with("--") {
        return None;
    }
    let val = raw_val
        .trim()
        .strip_suffix("!important")
        .map(str::trim)
        .unwrap_or_else(|| raw_val.trim());
    Some(CssDecl {
        prop: prop.to_owned(),
        value: val.to_owned(),
        ctx,
    })
}

/// Stores `prop`, written `written` and `val` once its `var()`s are
/// replaced, or says why it cannot be stored.
#[allow(clippy::too_many_arguments)]
fn parse_css_decl(
    prop: &str,
    written: &str,
    val: &str,
    ctx: VariantSlot,
    source: &str,
    fill_only: bool,
    out: &mut ParsedTokens,
    unmapped: &mut Vec<Unmapped>,
) {
    let idx = role_index();
    let Some(&meta_i) = idx.by_css.get(&prop.to_ascii_lowercase()) else {
        unmapped.push(Unmapped {
            source: source.to_owned(),
            name: prop.to_owned(),
            value: Some(written.to_owned()),
            reason: "no Ljos.Design role maps to this CSS custom property".to_owned(),
        });
        return;
    };
    let meta = &idx.list[meta_i];
    if meta.kind == RoleKind::Color {
        match css_color_to_qml(val) {
            Ok(hex) => out.set_color(&meta.token, ctx, hex, fill_only),
            Err(reason) => unmapped.push(Unmapped {
                source: source.to_owned(),
                name: prop.to_owned(),
                value: Some(written.to_owned()),
                reason,
            }),
        }
    } else {
        match parse_role_value(meta.kind, val) {
            Ok(json_val) => out.set_value(&meta.token, json_val, fill_only),
            Err(reason) => unmapped.push(Unmapped {
                source: source.to_owned(),
                name: prop.to_owned(),
                value: Some(written.to_owned()),
                reason,
            }),
        }
    }
}

// ------------------------------------------------------------ DESIGN.md parser

fn parse_design_md(
    input: &str,
    fill_only: bool,
    out: &mut ParsedTokens,
    unmapped: &mut Vec<Unmapped>,
) -> Result<(), ImportError> {
    let mut section: Option<String> = None;
    let mut in_code_fence = false;
    let mut fence_is_css = false;
    let mut fence_buf = String::new();
    let mut in_comment = false;
    let mut table_lines: Vec<String> = Vec::new();
    let mut prose_sections: BTreeSet<String> = BTreeSet::new();

    let flush_table =
        |lines: &mut Vec<String>, out: &mut ParsedTokens, unmapped: &mut Vec<Unmapped>| {
            if lines.is_empty() {
                return;
            }
            parse_md_table(lines, fill_only, out, unmapped);
            lines.clear();
        };

    for raw_line in input.lines() {
        let trimmed = raw_line.trim();

        if let Some(rest) = trimmed.strip_prefix("```") {
            flush_table(&mut table_lines, out, unmapped);
            if in_code_fence {
                if fence_is_css {
                    parse_css(&fence_buf, DESIGN_MD, fill_only, out, unmapped)?;
                } else if let Some(sec) = &section
                    && !fence_buf.trim().is_empty()
                {
                    prose_sections.insert(sec.clone());
                }
                fence_buf.clear();
                in_code_fence = false;
                fence_is_css = false;
            } else {
                in_code_fence = true;
                let lang = rest.trim().to_ascii_lowercase();
                fence_is_css = lang == "css" || lang == "tokens.css";
            }
            continue;
        }
        if in_code_fence {
            fence_buf.push_str(raw_line);
            fence_buf.push('\n');
            continue;
        }

        if in_comment {
            if trimmed.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if trimmed.starts_with("<!--") {
            if !trimmed.contains("-->") {
                in_comment = true;
            }
            continue;
        }

        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            table_lines.push(trimmed.to_owned());
            continue;
        }
        flush_table(&mut table_lines, out, unmapped);

        if trimmed.is_empty() || trimmed.starts_with('>') || trimmed.starts_with("# ") {
            continue;
        }
        if let Some(h) = trimmed.strip_prefix("## ") {
            section = Some(h.trim().to_owned());
            continue;
        }
        if trimmed.starts_with("### ") {
            continue;
        }

        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            && let Some((label, body)) = parse_bold_bullet(rest)
        {
            let lower = label.to_ascii_lowercase();
            if lower == "source theme" {
                continue;
            }
            if lower == "seed hue" {
                let first = first_code_span(body)
                    .unwrap_or_else(|| body.split_whitespace().next().unwrap_or("").to_owned());
                if let Ok(val) = parse_role_value(RoleKind::SeedHue, &first) {
                    out.set_value("Colors.seedHue", val, fill_only);
                    continue;
                }
            }
            if try_parse_md_kv(label, body, fill_only, out, unmapped) {
                continue;
            }
            unmapped.push(Unmapped {
                source: DESIGN_MD.to_owned(),
                name: label.to_owned(),
                value: Some(body.to_owned()),
                reason: "DESIGN.md attribute has no Ljos.Design token".to_owned(),
            });
            continue;
        }

        if let Some(sec) = &section {
            prose_sections.insert(sec.clone());
        }
    }

    flush_table(&mut table_lines, out, unmapped);

    for sec in prose_sections {
        unmapped.push(Unmapped {
            source: DESIGN_MD.to_owned(),
            name: sec,
            value: None,
            reason: "prose guidance is kept in DESIGN.md and not stored in theme.json".to_owned(),
        });
    }
    Ok(())
}

fn parse_bold_bullet(rest: &str) -> Option<(&str, &str)> {
    let after = rest.strip_prefix("**")?;
    let end = after.find("**")?;
    let label = after[..end].trim();
    let tail = after[end + 2..].trim();
    let body = tail.strip_prefix(':')?.trim();
    Some((label, body))
}

fn first_code_span(s: &str) -> Option<String> {
    let start = s.find('`')? + 1;
    let end = s[start..].find('`')?;
    Some(s[start..start + end].trim().to_owned())
}

fn strip_ticks(s: &str) -> &str {
    s.trim().trim_matches('`').trim()
}

fn try_parse_md_kv(
    label: &str,
    body: &str,
    fill_only: bool,
    out: &mut ParsedTokens,
    unmapped: &mut Vec<Unmapped>,
) -> bool {
    let key = strip_ticks(label);
    let idx = role_index();
    let meta = idx
        .by_token
        .get(key)
        .or_else(|| idx.by_css.get(&key.to_ascii_lowercase()))
        .map(|&i| &idx.list[i]);
    let Some(meta) = meta else {
        return false;
    };
    let val_str = first_code_span(body).unwrap_or_else(|| body.trim().to_owned());
    if meta.kind == RoleKind::Color {
        match css_color_to_qml(&val_str) {
            Ok(hex) => out.set_color(&meta.token, VariantSlot::Light, hex, fill_only),
            Err(reason) => unmapped.push(Unmapped {
                source: DESIGN_MD.to_owned(),
                name: meta.token.clone(),
                value: Some(val_str),
                reason,
            }),
        }
    } else {
        match parse_role_value(meta.kind, &val_str) {
            Ok(v) => out.set_value(&meta.token, v, fill_only),
            Err(reason) => unmapped.push(Unmapped {
                source: DESIGN_MD.to_owned(),
                name: meta.token.clone(),
                value: Some(val_str),
                reason,
            }),
        }
    }
    true
}

fn split_md_row(line: &str) -> Vec<String> {
    let inner = line
        .trim()
        .strip_prefix('|')
        .unwrap_or(line)
        .strip_suffix('|')
        .unwrap_or(line);
    inner.split('|').map(|c| c.trim().to_owned()).collect()
}

fn is_md_separator(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|c| {
            let t = c.trim();
            !t.is_empty() && t.chars().all(|ch| ch == '-' || ch == ':')
        })
}

fn parse_md_table(
    lines: &[String],
    fill_only: bool,
    out: &mut ParsedTokens,
    unmapped: &mut Vec<Unmapped>,
) {
    if lines.len() < 3 {
        return;
    }
    let headers: Vec<String> = split_md_row(&lines[0])
        .into_iter()
        .map(|h| h.to_ascii_lowercase())
        .collect();
    let sep = split_md_row(&lines[1]);
    if !is_md_separator(&sep) {
        return;
    }

    let col = |names: &[&str]| -> Option<usize> {
        headers.iter().position(|h| names.contains(&h.as_str()))
    };
    let idx = role_index();

    if let (Some(c_step), Some(c_size), Some(c_lh), Some(c_wt)) = (
        col(&["step"]),
        col(&["size"]),
        col(&["line height", "line-height"]),
        col(&["weight"]),
    ) {
        for line in &lines[2..] {
            let cells = split_md_row(line);
            let Some(step) = cells.get(c_step).map(|s| strip_ticks(s)) else {
                continue;
            };
            if step.is_empty() {
                continue;
            }
            let size_name = format!("Typography.{step}Size");
            let lh_name = format!("Typography.{step}LineHeight");
            let wt_name = format!("Typography.{step}Weight");
            if !idx.by_token.contains_key(&size_name) {
                unmapped.push(Unmapped {
                    source: DESIGN_MD.to_owned(),
                    name: format!("Typography.{step}"),
                    value: cells.get(c_size).map(|s| strip_ticks(s).to_owned()),
                    reason: "unknown Ljos.Design typography step".to_owned(),
                });
                continue;
            }
            for (tok_name, kind, cell_i) in [
                (&size_name, RoleKind::Pixels, c_size),
                (&lh_name, RoleKind::Pixels, c_lh),
                (&wt_name, RoleKind::Weight, c_wt),
            ] {
                if let Some(raw) = cells.get(cell_i).map(|s| strip_ticks(s))
                    && !raw.is_empty()
                {
                    match parse_role_value(kind, raw) {
                        Ok(v) => out.set_value(tok_name, v, fill_only),
                        Err(reason) => unmapped.push(Unmapped {
                            source: DESIGN_MD.to_owned(),
                            name: tok_name.clone(),
                            value: Some(raw.to_owned()),
                            reason,
                        }),
                    }
                }
            }
        }
        return;
    }

    if let Some(c_light) = col(&["light"]) {
        let c_tok = col(&["token"]).or_else(|| col(&["role"]));
        let c_css = col(&["css variable", "css var", "variable"]);
        let c_dark = col(&["dark"]);
        let c_lh = col(&["light high", "lighthigh"]);
        let c_dh = col(&["dark high", "darkhigh"]);

        for line in &lines[2..] {
            let cells = split_md_row(line);
            let tok_key = c_tok
                .and_then(|i| cells.get(i))
                .map(|s| strip_ticks(s))
                .unwrap_or("");
            let css_key = c_css
                .and_then(|i| cells.get(i))
                .map(|s| strip_ticks(s))
                .unwrap_or("");
            let meta = idx
                .by_token
                .get(tok_key)
                .or_else(|| idx.by_css.get(&css_key.to_ascii_lowercase()))
                .or_else(|| idx.by_css.get(&tok_key.to_ascii_lowercase()))
                .map(|&i| &idx.list[i]);
            let Some(meta) = meta else {
                let label = if !tok_key.is_empty() {
                    tok_key
                } else {
                    css_key
                };
                if !label.is_empty() {
                    unmapped.push(Unmapped {
                        source: DESIGN_MD.to_owned(),
                        name: label.to_owned(),
                        value: cells.get(c_light).map(|s| strip_ticks(s).to_owned()),
                        reason: "no Ljos.Design colour role maps to this row".to_owned(),
                    });
                }
                continue;
            };
            let row_fill_only = fill_only || c_lh.is_none();
            for (slot, maybe_col) in [
                (VariantSlot::Light, Some(c_light)),
                (VariantSlot::Dark, c_dark),
                (VariantSlot::LightHigh, c_lh),
                (VariantSlot::DarkHigh, c_dh),
            ] {
                if let Some(ci) = maybe_col
                    && let Some(raw) = cells.get(ci).map(|s| strip_ticks(s))
                    && !raw.is_empty()
                    && raw != "-"
                    && raw != "—"
                {
                    match css_color_to_qml(raw) {
                        Ok(hex) => out.set_color(&meta.token, slot, hex, row_fill_only),
                        Err(reason) => unmapped.push(Unmapped {
                            source: DESIGN_MD.to_owned(),
                            name: format!("{} {}", meta.token, slot.key()),
                            value: Some(raw.to_owned()),
                            reason,
                        }),
                    }
                }
            }
        }
        return;
    }

    if let Some(c_val) = col(&["value"]) {
        let c_tok = col(&["token"]).or_else(|| col(&["name", "role"]));
        let c_css = col(&["css variable", "css var", "variable"]);
        for line in &lines[2..] {
            let cells = split_md_row(line);
            let tok_key = c_tok
                .and_then(|i| cells.get(i))
                .map(|s| strip_ticks(s))
                .unwrap_or("");
            let css_key = c_css
                .and_then(|i| cells.get(i))
                .map(|s| strip_ticks(s))
                .unwrap_or("");
            let val = cells.get(c_val).map(|s| strip_ticks(s)).unwrap_or("");
            let meta = idx
                .by_token
                .get(tok_key)
                .or_else(|| idx.by_css.get(&css_key.to_ascii_lowercase()))
                .or_else(|| idx.by_css.get(&tok_key.to_ascii_lowercase()))
                .map(|&i| &idx.list[i]);
            let Some(meta) = meta else {
                let label = if !tok_key.is_empty() {
                    tok_key
                } else {
                    css_key
                };
                if !label.is_empty() {
                    unmapped.push(Unmapped {
                        source: DESIGN_MD.to_owned(),
                        name: label.to_owned(),
                        value: (!val.is_empty()).then(|| val.to_owned()),
                        reason: "no Ljos.Design role maps to this row".to_owned(),
                    });
                }
                continue;
            };
            if meta.kind == RoleKind::Color {
                match css_color_to_qml(val) {
                    Ok(hex) => {
                        out.set_color(&meta.token, VariantSlot::Light, hex.clone(), fill_only);
                        out.set_color(&meta.token, VariantSlot::Dark, hex, fill_only);
                    }
                    Err(reason) => unmapped.push(Unmapped {
                        source: DESIGN_MD.to_owned(),
                        name: meta.token.clone(),
                        value: Some(val.to_owned()),
                        reason,
                    }),
                }
            } else {
                match parse_role_value(meta.kind, val) {
                    Ok(v) => out.set_value(&meta.token, v, fill_only),
                    Err(reason) => unmapped.push(Unmapped {
                        source: DESIGN_MD.to_owned(),
                        name: meta.token.clone(),
                        value: Some(val.to_owned()),
                        reason,
                    }),
                }
            }
        }
    }
}

// ------------------------------------------------------------ Value codecs

fn qml_hex_to_css(qml_hex: &str) -> String {
    let Ok(c) = Srgba::parse(qml_hex) else {
        return qml_hex.to_owned();
    };
    let [r, g, b] = c.rgb().to_u8();
    let a = (c.a.clamp(0.0, 1.0) * 255.0).round() as u8;
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

/// Parses a CSS colour (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(...)`,
/// `rgba(...)`, or named SVG/CSS colour) into QML's canonical lowercase
/// `#rrggbb` or `#aarrggbb` (alpha FIRST).
pub fn css_color_to_qml(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if let Some(hex) = t.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid hex colour".to_owned());
        }
        let v = u32::from_str_radix(hex, 16).map_err(|_| "invalid hex colour".to_owned())?;
        let nib = |shift: u32| ((v >> shift) & 0xf) as u8 * 17;
        return match hex.len() {
            3 => Ok(format!("#{:02x}{:02x}{:02x}", nib(8), nib(4), nib(0))),
            4 => {
                let (r, g, b, a) = (nib(12), nib(8), nib(4), nib(0));
                Ok(format_qml_rgba(r, g, b, a))
            }
            6 => Ok(format!("#{}", hex.to_ascii_lowercase())),
            8 => {
                let r = ((v >> 24) & 0xff) as u8;
                let g = ((v >> 16) & 0xff) as u8;
                let b = ((v >> 8) & 0xff) as u8;
                let a = (v & 0xff) as u8;
                Ok(format_qml_rgba(r, g, b, a))
            }
            _ => Err("unsupported hex colour length".to_owned()),
        };
    }

    let lower = t.to_ascii_lowercase();
    if lower == "rebeccapurple" {
        return Ok("#663399".to_owned());
    }
    if let Some(inner) = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|s| s.strip_suffix(')'))
    {
        return parse_css_rgb(inner);
    }

    Srgba::parse(&lower)
        .map(Srgba::to_hex)
        .map_err(|_| "unsupported CSS colour syntax for Ljos.Design".to_owned())
}

fn format_qml_rgba(r: u8, g: u8, b: u8, a: u8) -> String {
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{a:02x}{r:02x}{g:02x}{b:02x}")
    }
}

fn parse_css_rgb(inner: &str) -> Result<String, String> {
    let (rgb_part, alpha_part) = if let Some((left, right)) = inner.split_once('/') {
        (left.trim(), Some(right.trim()))
    } else {
        (inner.trim(), None)
    };
    let parts: Vec<&str> = if rgb_part.contains(',') {
        rgb_part.split(',').map(str::trim).collect()
    } else {
        rgb_part.split_whitespace().collect()
    };
    let (r_s, g_s, b_s, a_s) = match (parts.as_slice(), alpha_part) {
        ([r, g, b], a) => (*r, *g, *b, a),
        ([r, g, b, a], None) => (*r, *g, *b, Some(*a)),
        _ => return Err("unsupported rgb()/rgba() syntax".to_owned()),
    };
    let channel = |s: &str| -> Result<u8, String> {
        if let Some(pct) = s.strip_suffix('%') {
            let v: f64 = pct
                .trim()
                .parse()
                .map_err(|_| "invalid rgb channel".to_owned())?;
            Ok((v.clamp(0.0, 100.0) * 255.0 / 100.0).round() as u8)
        } else {
            let v: f64 = s.parse().map_err(|_| "invalid rgb channel".to_owned())?;
            Ok(v.clamp(0.0, 255.0).round() as u8)
        }
    };
    let alpha = match a_s {
        None => 255u8,
        Some(s) => {
            if let Some(pct) = s.strip_suffix('%') {
                let v: f64 = pct
                    .trim()
                    .parse()
                    .map_err(|_| "invalid alpha channel".to_owned())?;
                (v.clamp(0.0, 100.0) * 255.0 / 100.0).round() as u8
            } else {
                let v: f64 = s.parse().map_err(|_| "invalid alpha channel".to_owned())?;
                (v.clamp(0.0, 1.0) * 255.0).round() as u8
            }
        }
    };
    Ok(format_qml_rgba(
        channel(r_s)?,
        channel(g_s)?,
        channel(b_s)?,
        alpha,
    ))
}

fn format_css_value(kind: RoleKind, val: &Json) -> String {
    match kind {
        RoleKind::Color => val.as_str().map(qml_hex_to_css).unwrap_or_default(),
        RoleKind::Pixels => format!("{}px", format_number_json(val)),
        RoleKind::Weight | RoleKind::Real | RoleKind::SeedHue => format_number_json(val),
        RoleKind::Milliseconds => format!("{}ms", format_number_json(val)),
        RoleKind::Curve => {
            let nums: Vec<f64> = val
                .as_array()
                .map(|a| a.iter().filter_map(Json::as_f64).collect())
                .unwrap_or_default();
            if nums.len() == 6 && (nums[4] - 1.0).abs() < 1e-6 && (nums[5] - 1.0).abs() < 1e-6 {
                format!(
                    "cubic-bezier({}, {}, {}, {})",
                    format_f64(nums[0]),
                    format_f64(nums[1]),
                    format_f64(nums[2]),
                    format_f64(nums[3]),
                )
            } else {
                let list = nums
                    .iter()
                    .map(|n| format_f64(*n))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("bezier({list})")
            }
        }
    }
}

fn format_number_json(val: &Json) -> String {
    if let Some(n) = val.as_i64() {
        n.to_string()
    } else if let Some(n) = val.as_u64() {
        n.to_string()
    } else if let Some(f) = val.as_f64() {
        format_f64(f)
    } else {
        val.to_string()
    }
}

fn format_f64(n: f64) -> String {
    if n.fract().abs() < 1e-9 && n.abs() < 1e12 {
        format!("{}", n.round() as i64)
    } else {
        let s = format!("{n:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn parse_role_value(kind: RoleKind, raw: &str) -> Result<Json, String> {
    let t = raw.trim();
    match kind {
        RoleKind::Pixels => {
            let px = if let Some(s) = t.strip_suffix("px") {
                s.trim()
                    .parse::<f64>()
                    .map_err(|_| "expected pixel length".to_owned())?
            } else if let Some(s) = t.strip_suffix("rem") {
                s.trim()
                    .parse::<f64>()
                    .map_err(|_| "expected rem length".to_owned())?
                    * 16.0
            } else {
                t.parse::<f64>()
                    .map_err(|_| "unsupported CSS length unit for Ljos.Design".to_owned())?
            };
            if !px.is_finite() || px < 0.0 || (px - px.round()).abs() > 1e-4 {
                return Err("Ljos.Design pixel roles require non-negative whole pixels".to_owned());
            }
            Ok(json!(px.round() as i64))
        }
        RoleKind::Weight => {
            let lower = t.to_ascii_lowercase();
            let w: i64 = match lower.as_str() {
                "normal" => 400,
                "bold" => 700,
                _ => lower
                    .parse::<i64>()
                    .map_err(|_| "expected font weight 1..=1000".to_owned())?,
            };
            if !(1..=1000).contains(&w) {
                return Err("font weight must be between 1 and 1000".to_owned());
            }
            Ok(json!(w))
        }
        RoleKind::Milliseconds => {
            let ms = if let Some(s) = t.strip_suffix("ms") {
                s.trim()
                    .parse::<f64>()
                    .map_err(|_| "expected duration in ms".to_owned())?
            } else if let Some(s) = t.strip_suffix('s') {
                s.trim()
                    .parse::<f64>()
                    .map_err(|_| "expected duration in s".to_owned())?
                    * 1000.0
            } else {
                t.parse::<f64>()
                    .map_err(|_| "unsupported CSS duration for Ljos.Design".to_owned())?
            };
            if !ms.is_finite() || ms < 0.0 {
                return Err("Ljos.Design durations must be non-negative".to_owned());
            }
            Ok(json!(ms.round() as i64))
        }
        RoleKind::SeedHue => {
            let s = t.strip_suffix("deg").unwrap_or(t).trim();
            let n: f64 = s
                .parse()
                .map_err(|_| "expected numeric hue in degrees".to_owned())?;
            if !n.is_finite() {
                return Err("expected finite hue".to_owned());
            }
            Ok(json_number(n))
        }
        RoleKind::Real => {
            let n: f64 = t
                .parse()
                .map_err(|_| "expected non-negative number".to_owned())?;
            if !n.is_finite() || n < 0.0 {
                return Err("expected non-negative finite number".to_owned());
            }
            Ok(json_number(n))
        }
        RoleKind::Curve => parse_curve(t),
        RoleKind::Color => Err("colour role parsed as scalar".to_owned()),
    }
}

fn json_number(n: f64) -> Json {
    if n.fract().abs() < 1e-9 && n.abs() < 1e12 {
        json!(n.round() as i64)
    } else {
        json!(n)
    }
}

fn parse_curve(raw: &str) -> Result<Json, String> {
    let lower = raw.trim().to_ascii_lowercase();
    let pts: Vec<f64> = match lower.as_str() {
        "linear" => vec![0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        "ease" => vec![0.25, 0.1, 0.25, 1.0, 1.0, 1.0],
        "ease-in" => vec![0.42, 0.0, 1.0, 1.0, 1.0, 1.0],
        "ease-out" => vec![0.0, 0.0, 0.58, 1.0, 1.0, 1.0],
        "ease-in-out" => vec![0.42, 0.0, 0.58, 1.0, 1.0, 1.0],
        _ => {
            if let Some(inner) = lower
                .strip_prefix("cubic-bezier(")
                .and_then(|s| s.strip_suffix(')'))
            {
                let mut v = parse_number_list(inner)?;
                if v.len() != 4 {
                    return Err("cubic-bezier() takes 4 numbers".to_owned());
                }
                v.push(1.0);
                v.push(1.0);
                v
            } else if let Some(inner) = lower
                .strip_prefix("bezier(")
                .and_then(|s| s.strip_suffix(')'))
                .or_else(|| lower.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
            {
                parse_number_list(inner)?
            } else {
                return Err("unsupported CSS timing function for Ljos.Design".to_owned());
            }
        }
    };
    if pts.is_empty()
        || !pts.len().is_multiple_of(6)
        || (pts[pts.len() - 2] - 1.0).abs() > 1e-6
        || (pts[pts.len() - 1] - 1.0).abs() > 1e-6
    {
        return Err("Ljos.Design curve must have groups of 6 numbers ending in 1, 1".to_owned());
    }
    Ok(Json::Array(pts.into_iter().map(json_number).collect()))
}

fn parse_number_list(inner: &str) -> Result<Vec<f64>, String> {
    inner
        .split(',')
        .map(|part| {
            let n: f64 = part
                .trim()
                .parse()
                .map_err(|_| "expected numbers in bezier curve".to_owned())?;
            if !n.is_finite() {
                return Err("expected finite numbers in bezier curve".to_owned());
            }
            Ok(n)
        })
        .collect()
}

fn json_eq(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Number(x), Json::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(xf), Some(yf)) => (xf - yf).abs() < 1e-6,
            _ => x == y,
        },
        (Json::Array(xs), Json::Array(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| json_eq(x, y))
        }
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ljos_role_maps_to_a_unique_css_var() {
        let idx = role_index();
        assert_eq!(idx.list.len(), ljos_theme::roles().len());
        let unique: BTreeSet<&str> = idx.list.iter().map(|r| r.css_var.as_str()).collect();
        assert_eq!(unique.len(), idx.list.len());
    }

    #[test]
    fn export_includes_all_nine_sections_and_css_variants() {
        let out = export("theme.json", None);
        let mut pos = 0;
        for heading in SECTIONS {
            let needle = format!("## {heading}");
            let found = out.design_md[pos..]
                .find(&needle)
                .unwrap_or_else(|| panic!("missing `{needle}`"));
            pos += found + needle.len();
        }
        assert!(out.tokens_css.contains(":root {"));
        assert!(out.tokens_css.contains("--color-accent:"));
        assert!(out.tokens_css.contains("--spacing-md: 16px;"));
        assert!(out.tokens_css.contains("--font-size-body: 14px;"));
        assert!(out.tokens_css.contains("--motion-ease-out: cubic-bezier("));
        assert!(
            out.tokens_css
                .contains("@media (prefers-color-scheme: dark)")
        );
        assert!(out.tokens_css.contains("@media (prefers-contrast: more)"));
        assert!(
            out.tokens_css
                .contains("@media (prefers-color-scheme: dark) and (prefers-contrast: more)")
        );
    }

    #[test]
    fn reimporting_default_export_changes_nothing() {
        let out = export("theme.json", None);
        let plan = plan_import(
            "theme.json",
            "",
            Some(&out.design_md),
            Some(&out.tokens_css),
        )
        .unwrap();
        assert_eq!(plan.text, "");
        assert!(plan.unmapped.is_empty(), "{:?}", plan.unmapped);
        assert_eq!(plan.imported.len(), ljos_theme::roles().len());
    }

    #[test]
    fn reimporting_custom_theme_export_keeps_theme_bytes_identical() {
        let before = "{\n  \"Colors\": {\n    \"seedHue\": 30,\n    \"accent\": { \"light\": \"#6a1b9a\", \"dark\": \"#9c4dc4\" },\n    \"scrim\": \"#80000000\"\n  },\n  \"Spacing\": { \"md\": 20 },\n  \"Typography\": { \"bodySize\": 15, \"bodyWeight\": 500 },\n  \"Motion\": { \"enterSmall\": 120, \"easeOut\": [0.2, 0, 0, 1, 1, 1] }\n}\n";
        let parsed = theme::check("theme.json", before).unwrap();
        let out = export("theme.json", Some(&parsed));

        assert!(out.tokens_css.contains("--color-scrim: #00000080;"));
        assert!(out.design_md.contains("`#00000080`"));

        let plan = plan_import(
            "theme.json",
            before,
            Some(&out.design_md),
            Some(&out.tokens_css),
        )
        .unwrap();
        assert_eq!(plan.text, before);
        assert!(plan.unmapped.is_empty(), "{:?}", plan.unmapped);
    }

    #[test]
    fn import_css_maps_tokens_and_reports_unmapped() {
        let css = r#"
:root {
  --color-accent: #6a1b9a;
  --color-scrim: #00000080;
  --spacing-md: 24px;
  --font-size-body: 16px;
  --font-weight-body: bold;
  --motion-press: 0.12s;
  --motion-ease-out: cubic-bezier(0.1, 0.2, 0.3, 1);
  --radius-md: 8px;
  --font-family-sans: "Inter", sans-serif;
  --spacing-lg: clamp(16px, 2vw, 32px);
}
@media (prefers-color-scheme: dark) {
  :root {
    --color-accent: #9c4dc4;
  }
}
"#;
        let plan = plan_import("theme.json", "", None, Some(css)).unwrap();
        let checked = theme::check("theme.json", &plan.text).unwrap();
        let tokens = theme::tokens(Some(&checked), None);
        let find = |name: &str| tokens.iter().find(|t| t.token == name).unwrap();

        assert_eq!(
            find("Colors.accent").theme,
            Some(json!({ "light": "#6a1b9a", "dark": "#9c4dc4" }))
        );
        assert_eq!(
            find("Colors.scrim").theme,
            Some(json!({ "light": "#80000000" }))
        );
        assert_eq!(find("Spacing.md").theme, Some(json!(24)));
        assert_eq!(find("Typography.bodySize").theme, Some(json!(16)));
        assert_eq!(find("Typography.bodyWeight").theme, Some(json!(700)));
        assert_eq!(find("Motion.press").theme, Some(json!(120)));
        assert_eq!(
            find("Motion.easeOut").theme,
            Some(json!([0.1, 0.2, 0.3, 1.0, 1.0, 1.0]))
        );

        let unmapped_names: Vec<&str> = plan.unmapped.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(
            unmapped_names,
            vec!["--radius-md", "--font-family-sans", "--spacing-lg"]
        );
    }

    #[test]
    fn a_token_written_as_var_of_another_takes_the_value_it_points_to() {
        let css = r#"
:root {
  --brand-purple: #6a1b9a;
  --brand: var(--brand-purple);
  --color-accent: var(--brand);
  --gap: 20px;
  --spacing-md: var(--gap);
  --spacing-lg: var(--undefined-gap, 28px);
}
@media (prefers-color-scheme: dark) {
  :root {
    --brand-purple: #9c4dc4;
  }
}
"#;
        let plan = plan_import("theme.json", "", None, Some(css)).unwrap();
        let checked = theme::check("theme.json", &plan.text).unwrap();
        let tokens = theme::tokens(Some(&checked), None);
        let find = |name: &str| tokens.iter().find(|t| t.token == name).unwrap();

        // As a browser computes it: the dark block changes what the alias
        // in :root points to, so the accent is dark's purple there.
        assert_eq!(
            find("Colors.accent").theme,
            Some(json!({ "light": "#6a1b9a", "dark": "#9c4dc4" }))
        );
        assert_eq!(find("Spacing.md").theme, Some(json!(20)));
        assert_eq!(find("Spacing.lg").theme, Some(json!(28)));
        let unmapped: Vec<&str> = plan.unmapped.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(
            unmapped,
            vec!["--brand-purple", "--brand", "--gap", "--brand-purple"]
        );
    }

    #[test]
    fn a_var_naming_nothing_the_file_sets_is_reported_as_unmapped() {
        let css = ":root { --spacing-md: var(--nowhere); }";
        let plan = plan_import("theme.json", "", None, Some(css)).unwrap();
        assert!(plan.imported.is_empty(), "{:?}", plan.imported);
        assert_eq!(plan.unmapped.len(), 1);
        assert_eq!(plan.unmapped[0].name, "--spacing-md");
        assert_eq!(plan.unmapped[0].value.as_deref(), Some("var(--nowhere)"));
        assert_eq!(
            plan.unmapped[0].reason,
            "`var(--nowhere)` names a custom property tokens.css does not set in light"
        );
    }

    #[test]
    fn an_alias_only_a_dark_block_sets_is_imported_for_dark_and_said_missing_in_light() {
        let css = r#"
:root { --color-accent: var(--brand); }
@media (prefers-color-scheme: dark) {
  :root { --brand: #9c4dc4; }
}
"#;
        let plan = plan_import("theme.json", "", None, Some(css)).unwrap();
        assert_eq!(plan.imported, vec!["Colors.accent".to_owned()]);
        let accent: Vec<&str> = plan
            .unmapped
            .iter()
            .filter(|u| u.name == "--color-accent")
            .map(|u| u.reason.as_str())
            .collect();
        assert_eq!(
            accent,
            vec!["`var(--brand)` names a custom property tokens.css does not set in light"]
        );
    }

    #[test]
    fn fallbacks_nested_past_the_limit_are_given_up_on_not_followed() {
        let mut value = "8px".to_owned();
        for n in 0..10_000 {
            value = format!("var(--none-{n}, {value})");
        }
        let css =
            format!(":root {{ --spacing-md: {value}; --spacing-lg: var(--a, var(--b, 28px)); }}");
        let plan = plan_import("theme.json", "", None, Some(&css)).unwrap();
        assert_eq!(plan.imported, vec!["Spacing.lg".to_owned()]);
        assert_eq!(plan.unmapped.len(), 1, "{:?}", plan.unmapped);
        assert_eq!(plan.unmapped[0].name, "--spacing-md");
        assert_eq!(
            plan.unmapped[0].reason,
            "its `var()`s nest more than 32 deep in light"
        );
    }

    #[test]
    fn a_design_md_css_fence_follows_aliases_and_refuses_a_cycle() {
        let md =
            "## Tokens\n\n```css\n:root {\n  --gap: 20px;\n  --spacing-md: var(--gap);\n}\n```\n";
        let plan = plan_import("theme.json", "", Some(md), None).unwrap();
        assert_eq!(plan.imported, vec!["Spacing.md".to_owned()]);
        let checked = theme::check("theme.json", &plan.text).unwrap();
        let tokens = theme::tokens(Some(&checked), Some("Spacing.md"));
        assert_eq!(tokens[0].theme, Some(json!(20)));

        let md = "```css\n:root { --spacing-md: var(--a); --a: var(--b); --b: var(--a); }\n```\n";
        let err = plan_import("theme.json", "", Some(md), None).unwrap_err();
        assert_eq!(
            err.to_string(),
            "DESIGN.md: `--a` → `--b` → `--a` point at each other through var(), so none of them has a value: give one of them a value"
        );
    }

    #[test]
    fn aliases_that_point_at_each_other_are_refused_naming_them() {
        let css = ":root { --spacing-md: var(--a); --a: var(--b); --b: var(--a); }";
        let err = plan_import("theme.json", "", None, Some(css)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "tokens.css: `--a` → `--b` → `--a` point at each other through var(), so none of them has a value: give one of them a value"
        );
    }

    #[test]
    fn shape_roles_are_radii_in_css_and_a_table_under_component_stylings() {
        let text = "{\n  \"Shape\": { \"medium\": 10 }\n}\n";
        let parsed = theme::check("theme.json", text).unwrap();
        let out = export("theme.json", Some(&parsed));
        assert!(
            out.tokens_css.contains("  /* Shape */\n"),
            "{}",
            out.tokens_css
        );
        assert!(out.tokens_css.contains("--radius-small: 4px;"));
        assert!(out.tokens_css.contains("--radius-medium: 10px;"));
        assert!(out.tokens_css.contains("--radius-large: 12px;"));
        assert!(out.tokens_css.contains("--radius-full: 9999px;"));

        let md = &out.design_md;
        let motion = md.find("### Motion & Interaction Tokens").unwrap();
        let shape = md.find(SHAPE_HEADING).unwrap();
        let layout = md.find("## 5. Layout Principles").unwrap();
        assert!(motion < shape && shape < layout, "{md}");
        assert!(md.contains("| `Shape.medium` | `--radius-medium` | `10px` | theme |"));
        assert!(md.contains("| `Shape.small` | `--radius-small` | `4px` | module |"));
    }

    #[test]
    fn importing_a_radius_sets_its_shape_role() {
        let css = ":root { --radius-large: 20px; --radius-md: 8px; }";
        let plan = plan_import("theme.json", "", None, Some(css)).unwrap();
        assert_eq!(plan.imported, vec!["Shape.large".to_owned()]);
        let checked = theme::check("theme.json", &plan.text).unwrap();
        let tokens = theme::tokens(Some(&checked), Some("Shape.large"));
        assert_eq!(tokens[0].theme, Some(json!(20)));
        // `md` is no corner Ljos.Design names, so it stays the author's.
        let unmapped: Vec<&str> = plan.unmapped.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(unmapped, vec!["--radius-md"]);
    }

    #[test]
    fn merge_adds_the_shape_table_after_motion_in_a_design_md_written_before_it() {
        let fresh = export("theme.json", None).design_md;
        let table = render_shape_table(&theme::tokens(None, None));
        let shape_block = format!("\n\n{SHAPE_HEADING}\n\n{table}");
        assert!(fresh.contains(&shape_block));
        let older = fresh.replace(&shape_block, "").replace(
            "<!-- Document button, input, card, badge, modal recipes and border radii here. -->",
            "Cards use soft corners.",
        );
        assert!(!older.contains(SHAPE_HEADING));

        let merged = export_merging("theme.json", None, Some(&older)).design_md;
        let motion = merged.find("### Motion & Interaction Tokens").unwrap();
        let shape = merged.find(SHAPE_HEADING).unwrap();
        let prose = merged.find("Cards use soft corners.").unwrap();
        assert!(motion < shape && shape < prose, "{merged}");
        assert!(merged.contains("| `Shape.medium` | `--radius-medium` | `8px` | module |"));

        let again = export_merging("theme.json", None, Some(&merged)).design_md;
        assert_eq!(again, merged);
    }

    #[test]
    fn import_design_md_only_maps_tables_and_reports_prose() {
        let out = export("theme.json", None);
        let edited = out
            .design_md
            .replace(
                "| `Spacing.md` | `--spacing-md` | `16px` | module |",
                "| `Spacing.md` | `--spacing-md` | `20px` | theme |",
            )
            .replace(
                "<!-- Add brand-specific visual and copy do's and don'ts here. Ljos.Design enforces WCAG contrast automatically. -->",
                "- Never use pure black on white backgrounds.",
            );
        let plan = plan_import("theme.json", "", Some(&edited), None).unwrap();
        let checked = theme::check("theme.json", &plan.text).unwrap();
        let md = theme::tokens(Some(&checked), Some("Spacing.md"));
        assert_eq!(md[0].theme, Some(json!(20)));
        assert!(
            plan.unmapped
                .iter()
                .any(|u| u.source == DESIGN_MD && u.name == "7. Do's and Don'ts"),
            "{:?}",
            plan.unmapped
        );
    }

    #[test]
    fn color_alpha_converts_between_css_and_qml() {
        assert_eq!(qml_hex_to_css("#80ff00aa"), "#ff00aa80");
        assert_eq!(css_color_to_qml("#ff00aa80").unwrap(), "#80ff00aa");
        assert_eq!(css_color_to_qml("#ff00aaff").unwrap(), "#ff00aa");
        assert_eq!(
            css_color_to_qml("rgba(255, 0, 170, 0.5)").unwrap(),
            "#80ff00aa"
        );
        assert_eq!(
            css_color_to_qml("rgb(255 0 170 / 50%)").unwrap(),
            "#80ff00aa"
        );
        assert_eq!(css_color_to_qml("#f0a8").unwrap(), "#88ff00aa");
    }

    #[test]
    fn low_contrast_import_is_refused_by_theme_check() {
        let css = ":root { --color-accent: #ffffff; }";
        let plan = plan_import("theme.json", "", None, Some(css)).unwrap();
        let err = theme::check("theme.json", &plan.text).unwrap_err();
        assert!(
            err.iter()
                .any(|e| e.message.contains("contrast") || e.message.contains(":1")),
            "{err:?}"
        );
    }

    #[test]
    fn merge_unchanged_export_is_byte_for_byte_identical() {
        let before = "{\n  \"Colors\": {\n    \"seedHue\": 220,\n    \"accent\": { \"light\": \"#6a1b9a\", \"dark\": \"#9c4dc4\" }\n  },\n  \"Spacing\": { \"md\": 20 }\n}\n";
        let parsed = theme::check("app/theme.json", before).unwrap();
        let first = export("app/theme.json", Some(&parsed));
        let second = export_merging("app/theme.json", Some(&parsed), Some(&first.design_md));
        assert_eq!(second.design_md, first.design_md);
        assert_eq!(second.tokens_css, first.tokens_css);
    }

    #[test]
    fn merge_preserves_authored_prose_and_extra_sections_while_updating_tables() {
        let initial = export("theme.json", None);
        let mut authored = initial.design_md.clone();
        authored = authored
            .replace(
                "<!-- Describe the brand personality, visual mood, and aesthetic direction here. -->",
                "Quiet editorial clarity with crisp ink contrast.",
            )
            .replace(
                "<!-- Specify font families, fallback stacks, and typographic pairing rules here. -->",
                "Use Inter for UI copy and JetBrains Mono for tabular metrics.",
            )
            .replace(
                "<!-- Document button, input, card, badge, modal recipes and border radii here. -->",
                "Primary buttons use 8px radius.\n\n| Component | Radius |\n| --- | --- |\n| Button | 8px |",
            )
            .replace(
                "<!-- Document page grids, container max-widths, and whitespace hierarchy here. -->",
                "12-column grid capped at 1200px.",
            )
            .replace(
                "<!-- Document elevation tiers, shadow offsets/blurs, and z-index layers here. -->",
                "Modals sit at z-index 400.",
            )
            .replace(
                "<!-- Add brand-specific visual and copy do's and don'ts here. Ljos.Design enforces WCAG contrast automatically. -->",
                "- Do keep body copy at 65ch max.\n- Don't mix rounded and sharp corners.",
            )
            .replace(
                "<!-- Document responsive breakpoints (Studio previews: Desktop 1280x800, Tablet 820x1180, Phone 390x844) and layout adaptations here. -->",
                "Collapse the sidebar into a drawer below 820px.",
            )
            .replace(
                "<!-- Add project-specific coding agent instructions here. Reference tokens.css (--color-*, --spacing-*, --radius-*, --font-size-*, --line-height-*, --font-weight-*, --motion-*) or Ljos.Design singletons in QML. -->",
                "Always reference Ljos.Design singletons instead of hex literals.",
            );
        authored
            .push_str("\n## 10. Iconography\n\nUse 1.5px stroke Lucide icons at 16px and 20px.\n");

        let updated_json = r##"{
  "Colors": {
    "seedHue": 30,
    "accent": { "light": "#6a1b9a", "dark": "#9c4dc4" }
  },
  "Spacing": { "md": 24 },
  "Typography": { "bodySize": 16 },
  "Motion": { "enterSmallFrequent": 140 }
}"##;
        let updated_theme = theme::check("theme.json", updated_json).unwrap();
        let merged = export_merging("theme.json", Some(&updated_theme), Some(&authored));

        assert!(
            merged
                .design_md
                .contains("Quiet editorial clarity with crisp ink contrast.")
        );
        assert!(
            merged
                .design_md
                .contains("Use Inter for UI copy and JetBrains Mono for tabular metrics.")
        );
        assert!(merged.design_md.contains("Primary buttons use 8px radius."));
        assert!(merged.design_md.contains("| Component | Radius |"));
        assert!(merged.design_md.contains("| Button | 8px |"));
        assert!(
            merged
                .design_md
                .contains("12-column grid capped at 1200px.")
        );
        assert!(merged.design_md.contains("Modals sit at z-index 400."));
        assert!(
            merged
                .design_md
                .contains("- Do keep body copy at 65ch max.")
        );
        assert!(
            merged
                .design_md
                .contains("Collapse the sidebar into a drawer below 820px.")
        );
        assert!(
            merged
                .design_md
                .contains("Always reference Ljos.Design singletons instead of hex literals.")
        );
        assert!(
            merged.design_md.contains(
                "## 10. Iconography\n\nUse 1.5px stroke Lucide icons at 16px and 20px.\n"
            )
        );

        assert!(merged.design_md.contains("- **Seed hue**: `30`"));
        assert!(
            merged
                .design_md
                .contains("| `Colors.accent` | `--color-accent` | `#6a1b9a` | `#9c4dc4` |")
        );
        assert!(
            merged
                .design_md
                .contains("| `Spacing.md` | `--spacing-md` | `24px` | theme |")
        );
        assert!(merged.design_md.contains("| `body` | `16px` |"));
        assert!(merged.design_md.contains(
            "| `Motion.enterSmallFrequent` | `--motion-enter-small-frequent` | `140ms` | theme |"
        ));

        let again = export_merging("theme.json", Some(&updated_theme), Some(&merged.design_md));
        assert_eq!(again.design_md, merged.design_md);
    }

    #[test]
    fn merge_partial_handwritten_design_md_appends_missing_sections() {
        let handwritten = "# Brand Guide\n\n## 1. Visual Theme & Atmosphere\n\nBold Swiss editorial.\n\n## 7. Do's and Don'ts\n\n- Never stretch logos.\n";
        let merged = export_merging("theme.json", None, Some(handwritten));
        assert!(merged.design_md.starts_with(
            "# Brand Guide\n\n## 1. Visual Theme & Atmosphere\n\nBold Swiss editorial."
        ));
        assert!(
            merged
                .design_md
                .contains("## 7. Do's and Don'ts\n\n- Never stretch logos.")
        );
        for heading in SECTIONS {
            assert!(
                merged.design_md.contains(&format!("## {heading}")),
                "missing `{heading}`"
            );
        }
        assert!(merged.design_md.contains("| `Colors.accent` |"));
        assert!(merged.design_md.contains("| `Spacing.md` |"));
    }

    #[test]
    fn merge_ignores_headings_and_tables_inside_code_fences() {
        let initial = export("theme.json", None);
        let authored = initial.design_md.replace(
            "<!-- Add project-specific coding agent instructions here. Reference tokens.css (--color-*, --spacing-*, --radius-*, --font-size-*, --line-height-*, --font-weight-*, --motion-*) or Ljos.Design singletons in QML. -->",
            "Example:\n\n```markdown\n## 2. Color Palette & Roles\n\n| Token | Light |\n| --- | --- |\n| fake | #123456 |\n```",
        );
        let merged = export_merging("theme.json", None, Some(&authored));
        assert_eq!(merged.design_md, authored);
    }
}
