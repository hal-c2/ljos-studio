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
}
