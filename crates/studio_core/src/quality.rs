//! What Ljós's design audit says of what a preview shows, as Studio lists
//! it: beside the compiler's and the app's warnings in the problems, and in
//! a web export's answer.
//!
//! The rules and the checks are Ljós's own (`ljos_design::RULES`, run by
//! `ljos_audit` inside the running app through its `app_audit` tool), so
//! Studio holds no second copy of them that could drift. An audit runs when
//! asked (`preview_events`' `audit`, the problems panel's "Check design",
//! a web export) and never on a timer: an idle Studio does no work.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The settings an audit runs under, as `app_audit` takes them: `current`
/// (the app as it shows), `full` (light and dark at both contrasts, larger
/// text and a small window) or points separated by `;`.
pub const CURRENT: &str = "current";
pub const FULL: &str = "full";

/// One thing the audit found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct Finding {
    /// The rule, as Ljós names it: `a11y-target-size`.
    pub code: String,
    /// `error`, `warning` or `hint`.
    pub severity: String,
    pub message: String,
    /// What to write so that it no longer is.
    pub fix: String,
    /// The guideline section in Ljós's docs.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub guide: String,
    /// As the project names it; `None` for an item made in Rust.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// What was measured against what the rule allows: `2.9:1 < 4.5:1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<String>,
    /// Where in the settings it shows (`scheme=dark contrast=normal`);
    /// empty for the app as it shows.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<String>,
}

/// What one audit found.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Audit {
    pub matrix: String,
    pub findings: Vec<Finding>,
    /// How many more the app found than it listed.
    pub left_out: usize,
    /// The rules asked for that were not checked: no finding of one says
    /// nothing of it.
    pub not_checked: Vec<String>,
}

/// Whether a web export stops at an audit's errors. A project that knows
/// what it ships turns it off in its `ljos-page.json` (`"audit": "warn"`);
/// warnings and hints never stop one.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Gate {
    #[default]
    Block,
    Warn,
}

impl Audit {
    /// The audit `app_audit` answered under `matrix`, with each finding's
    /// file named as the project names it (`root`: the project's directory,
    /// which an app may put before a file's name).
    pub fn read(matrix: &str, answer: &serde_json::Value, root: Option<&Path>) -> Self {
        let text =
            |v: &serde_json::Value, key: &str| v[key].as_str().unwrap_or_default().to_owned();
        let findings = answer["findings"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|f| {
                let (file, line) = f["source"]
                    .as_str()
                    .map_or((None, None), |source| placed(source, root));
                Finding {
                    code: text(f, "code"),
                    severity: text(f, "severity"),
                    message: text(f, "message"),
                    fix: text(f, "fix"),
                    guide: text(f, "guide"),
                    file,
                    line,
                    measured: f["measured"].as_str().map(str::to_owned),
                    points: f["points"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|p| p.as_str().map(str::to_owned))
                        .collect(),
                }
            })
            .collect();
        Self {
            matrix: matrix.to_owned(),
            findings,
            left_out: answer["leftOut"].as_u64().unwrap_or(0) as usize,
            not_checked: answer["notChecked"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(|c| c.as_str().map(str::to_owned))
                .collect(),
        }
    }

    pub fn count(&self, severity: &str) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == severity)
            .count()
    }

    /// The errors a web export stops at under `gate`; none when it warns.
    pub fn blocking(&self, gate: Gate) -> Vec<&Finding> {
        match gate {
            Gate::Warn => Vec::new(),
            Gate::Block => self
                .findings
                .iter()
                .filter(|f| f.severity == "error")
                .collect(),
        }
    }
}

/// The file and line of `file:line:column` (or `file:line`), the file
/// relative to `root` when the app named it from there.
pub fn placed(source: &str, root: Option<&Path>) -> (Option<String>, Option<u32>) {
    let mut parts = source.rsplitn(3, ':');
    let last = parts.next();
    let middle = parts.next();
    let rest = parts.next();
    let number = |s: Option<&str>| s.and_then(|s| s.parse::<u32>().ok());
    let (file, line) = match (rest, number(middle), number(last)) {
        // file:line:column
        (Some(file), Some(line), Some(_)) => (file.to_owned(), Some(line)),
        // file:line, the file's name holding no colon
        (_, _, Some(line)) => {
            let file = source.rsplit_once(':').map_or(source, |(file, _)| file);
            (file.to_owned(), Some(line))
        }
        _ => (source.to_owned(), None),
    };
    // The app names a file it loaded by its URL.
    let file = file
        .strip_prefix("file://")
        .map(str::to_owned)
        .unwrap_or(file);
    let file = match root {
        Some(root) => Path::new(&file)
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or(file),
        None => file,
    };
    ((!file.is_empty()).then_some(file), line)
}

/// What a critique (`review`'s `critique`) scores a design on. Each is a
/// reading of Ljós's own rules, by the part of an interface each is about,
/// so the critique checks nothing the audit does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Dimension {
    /// What stands out first: text size, length and clipping, how much
    /// accent there is.
    Hierarchy,
    /// Layout: the spacing scale, alignment, overlap, what fits.
    Spacing,
    /// Text and what is not text against what is behind them.
    Contrast,
    /// The theme's tokens over literals, colours that mean one thing.
    Consistency,
    /// Names, targets and the keyboard.
    Accessibility,
}

impl Dimension {
    /// In the order a critique answers them.
    pub const ALL: [Dimension; 5] = [
        Dimension::Hierarchy,
        Dimension::Spacing,
        Dimension::Contrast,
        Dimension::Consistency,
        Dimension::Accessibility,
    ];

    /// The dimension a rule of Ljós's scores, by its code; `None` for one
    /// about motion, words or the app's health, which are not how a design
    /// looks and stay the audit's.
    pub fn of(code: &str) -> Option<Self> {
        use ljos_design::Area;
        // A rule newer than the Ljós Studio was built with is read by its
        // code's area, as Ljós names them.
        let area = ljos_design::rule(code).map(|r| r.area).or_else(|| {
            Some(match code.split('-').next()? {
                "a11y" => Area::A11y,
                "focus" => Area::Focus,
                "color" => Area::Color,
                "text" => Area::Text,
                "layout" => Area::Layout,
                _ => return None,
            })
        })?;
        Some(match area {
            Area::A11y | Area::Focus => Dimension::Accessibility,
            Area::Color if code.ends_with("-contrast") => Dimension::Contrast,
            Area::Color if code == "color-accent-weight" => Dimension::Hierarchy,
            Area::Color => Dimension::Consistency,
            Area::Text if code == "text-font-literal" => Dimension::Consistency,
            Area::Text => Dimension::Hierarchy,
            Area::Layout => Dimension::Spacing,
            _ => return None,
        })
    }
}

/// How a dimension scored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Band {
    /// Nothing found but hints.
    Good,
    /// Warnings, no errors.
    Fair,
    /// An error.
    Poor,
    /// None of its rules was checked: no finding says nothing of it.
    NotChecked,
}

/// One dimension of a critique.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct Score {
    pub dimension: Dimension,
    pub band: Band,
    pub errors: usize,
    pub warnings: usize,
    pub hints: usize,
    /// Its rules the audit did not check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_checked: Vec<String>,
}

impl Audit {
    /// Every dimension's band, from what this audit found and left
    /// unchecked.
    pub fn scores(&self) -> Vec<Score> {
        Dimension::ALL
            .into_iter()
            .map(|dimension| {
                let found: Vec<&Finding> = self
                    .findings
                    .iter()
                    .filter(|f| Dimension::of(&f.code) == Some(dimension))
                    .collect();
                let count = |s: &str| found.iter().filter(|f| f.severity == s).count();
                let (errors, warnings, hints) = (count("error"), count("warning"), count("hint"));
                let not_checked: Vec<String> = self
                    .not_checked
                    .iter()
                    .filter(|c| Dimension::of(c) == Some(dimension))
                    .cloned()
                    .collect();
                let rules = ljos_design::RULES
                    .iter()
                    .filter(|r| Dimension::of(r.code) == Some(dimension))
                    .count();
                let band = if errors > 0 {
                    Band::Poor
                } else if warnings > 0 {
                    Band::Fair
                } else if found.is_empty() && rules > 0 && not_checked.len() >= rules {
                    Band::NotChecked
                } else {
                    Band::Good
                };
                Score {
                    dimension,
                    band,
                    errors,
                    warnings,
                    hints,
                    not_checked,
                }
            })
            .collect()
    }
}

impl Finding {
    /// What a critique's pin says of it: the rule first, so the next
    /// critique knows its own pin again.
    pub fn pin_text(&self) -> String {
        let mut text = format!("[{}] {}", self.code, self.message);
        if let Some(measured) = &self.measured {
            text.push_str(&format!(" ({measured})"));
        }
        if !self.points.is_empty() {
            text.push_str(&format!(" In {}.", self.points.join("; ")));
        }
        if !self.fix.is_empty() {
            text.push_str(&format!(" Fix: {}", self.fix));
        }
        text
    }
}

/// The rule a critique's pin is about, as [`Finding::pin_text`] wrote it.
pub fn pinned_code(text: &str) -> Option<&str> {
    text.strip_prefix('[')?
        .split_once(']')
        .map(|(code, _)| code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_place_is_read_with_or_without_its_column_and_from_the_root() {
        assert_eq!(
            placed("Main.qml:12:5", None),
            (Some("Main.qml".into()), Some(12))
        );
        assert_eq!(
            placed("Main.qml:12", None),
            (Some("Main.qml".into()), Some(12))
        );
        assert_eq!(
            placed("/p/ui/Card.qml:3:1", Some(Path::new("/p"))),
            (Some("ui/Card.qml".into()), Some(3))
        );
        assert_eq!(
            placed("file:///p/ui/Card.qml:3:1", Some(Path::new("/p"))),
            (Some("ui/Card.qml".into()), Some(3))
        );
        assert_eq!(placed("Main.qml", None), (Some("Main.qml".into()), None));
    }

    #[test]
    fn an_audit_is_read_from_what_the_app_answered() {
        let answer = json!({
            "findings": [{
                "code": "a11y-target-size", "severity": "error", "area": "a11y",
                "message": "Close is 12 x 12", "fix": "Grow the target",
                "guide": "docs/design/accessibility.md#a11y-target-size",
                "source": "Main.qml:7:5", "points": ["scheme=dark contrast=normal"]
            }, {
                "code": "text-line-length", "severity": "hint", "message": "long",
                "fix": "", "guide": ""
            }],
            "leftOut": 2,
            "notChecked": ["focus-order"]
        });
        let audit = Audit::read(FULL, &answer, None);
        assert_eq!(audit.findings.len(), 2);
        assert_eq!(audit.findings[0].file.as_deref(), Some("Main.qml"));
        assert_eq!(audit.findings[0].line, Some(7));
        assert_eq!(audit.findings[0].points, ["scheme=dark contrast=normal"]);
        assert_eq!(audit.findings[1].file, None);
        assert_eq!(audit.left_out, 2);
        assert_eq!(audit.not_checked, ["focus-order"]);
        assert_eq!(audit.count("error"), 1);
        assert_eq!(audit.blocking(Gate::Block).len(), 1);
        assert!(audit.blocking(Gate::Warn).is_empty());
    }

    fn finding(code: &str, severity: &str) -> Finding {
        Finding {
            code: code.into(),
            severity: severity.into(),
            message: "m".into(),
            fix: String::new(),
            guide: String::new(),
            file: None,
            line: None,
            measured: None,
            points: Vec::new(),
        }
    }

    #[test]
    fn each_rule_scores_the_dimension_of_what_it_is_about() {
        use Dimension::*;
        assert_eq!(Dimension::of("a11y-target-size"), Some(Accessibility));
        assert_eq!(Dimension::of("focus-order"), Some(Accessibility));
        assert_eq!(Dimension::of("color-text-contrast"), Some(Contrast));
        assert_eq!(Dimension::of("color-nontext-contrast"), Some(Contrast));
        assert_eq!(Dimension::of("color-literal"), Some(Consistency));
        assert_eq!(Dimension::of("text-font-literal"), Some(Consistency));
        assert_eq!(Dimension::of("color-accent-weight"), Some(Hierarchy));
        assert_eq!(Dimension::of("text-too-small"), Some(Hierarchy));
        assert_eq!(Dimension::of("layout-spacing-scale"), Some(Spacing));
        assert_eq!(Dimension::of("motion-bounce"), None);
        assert_eq!(Dimension::of("health-fault"), None);
        // One newer than this Ljós, by its area.
        assert_eq!(Dimension::of("layout-something-new"), Some(Spacing));
        assert_eq!(Dimension::of("color-new-contrast"), Some(Contrast));
        assert_eq!(Dimension::of("nonsense"), None);
        // Every dimension has rules of Ljós's to score it.
        for d in Dimension::ALL {
            assert!(
                ljos_design::RULES
                    .iter()
                    .any(|r| Dimension::of(r.code) == Some(d)),
                "{d:?}"
            );
        }
    }

    #[test]
    fn a_dimension_is_banded_by_the_worst_it_found() {
        let audit = Audit {
            matrix: FULL.into(),
            findings: vec![
                finding("a11y-target-size", "error"),
                finding("a11y-target-size", "warning"),
                finding("layout-spacing-scale", "warning"),
                finding("text-line-length", "hint"),
                finding("motion-bounce", "error"),
            ],
            left_out: 0,
            not_checked: ljos_design::RULES
                .iter()
                .filter(|r| Dimension::of(r.code) == Some(Dimension::Consistency))
                .map(|r| r.code.to_owned())
                .chain(["color-text-contrast".to_owned()])
                .collect(),
        };
        let scores = audit.scores();
        let band = |d| scores.iter().find(|s| s.dimension == d).unwrap();
        assert_eq!(scores.len(), 5);
        assert_eq!(band(Dimension::Accessibility).band, Band::Poor);
        assert_eq!(band(Dimension::Accessibility).errors, 1);
        assert_eq!(band(Dimension::Accessibility).warnings, 1);
        assert_eq!(band(Dimension::Spacing).band, Band::Fair);
        assert_eq!(band(Dimension::Hierarchy).band, Band::Good);
        assert_eq!(band(Dimension::Hierarchy).hints, 1);
        assert_eq!(band(Dimension::Consistency).band, Band::NotChecked);
        // Some of its rules unchecked: what was checked found nothing.
        assert_eq!(band(Dimension::Contrast).band, Band::Good);
        assert_eq!(
            band(Dimension::Contrast).not_checked,
            ["color-text-contrast"]
        );
    }

    #[test]
    fn a_pin_says_its_rule_first() {
        let mut f = finding("color-text-contrast", "error");
        f.message = "Text is faint".into();
        f.measured = Some("1.5:1 < 4.5:1".into());
        f.points = vec!["scheme=dark contrast=normal".into()];
        f.fix = "Use Colors.text".into();
        let text = f.pin_text();
        assert_eq!(
            text,
            "[color-text-contrast] Text is faint (1.5:1 < 4.5:1) In scheme=dark contrast=normal. Fix: Use Colors.text"
        );
        assert_eq!(pinned_code(&text), Some("color-text-contrast"));
        assert_eq!(pinned_code("Too small for a heading"), None);
    }
}
