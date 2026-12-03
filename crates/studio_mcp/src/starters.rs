//! Studio's starter sections: a nav bar, a hero, features, pricing,
//! testimonials and a footer, written in Ljós's dialect with the theme's
//! roles, so they follow the project's theme in light and dark.
//!
//! A starter is an ordinary block. Studio offers it in `blocks_list` and the
//! palette until the project has one of that name in `Sections`, and the
//! first `node_insert` of it writes its file and its `# block` line into the
//! project, where it is the project's own to edit from then on. So there is
//! no template engine and no second kind of block: what is placed is a file
//! of the project, and every later placement is of that file.

use ljos_blocks::{BlockDecl, BlockRegistry, read_qmldir};
use serde_json::{Value as Json, json};
use studio_core::{Outcome, Session};

/// The module a starter is written into, and its directory.
pub(crate) const MODULE: &str = "Sections";

const QMLDIR: &str = include_str!("../starters/Sections/qmldir");

/// Each starter's file, as its `qmldir` line names it.
const FILES: &[(&str, &str)] = &[
    ("Nav.ljos", include_str!("../starters/Sections/Nav.ljos")),
    ("Hero.ljos", include_str!("../starters/Sections/Hero.ljos")),
    (
        "Features.ljos",
        include_str!("../starters/Sections/Features.ljos"),
    ),
    (
        "Pricing.ljos",
        include_str!("../starters/Sections/Pricing.ljos"),
    ),
    (
        "Testimonials.ljos",
        include_str!("../starters/Sections/Testimonials.ljos"),
    ),
    (
        "Footer.ljos",
        include_str!("../starters/Sections/Footer.ljos"),
    ),
];

/// One starter section.
#[derive(Clone, Debug)]
pub(crate) struct Starter {
    pub decl: BlockDecl,
    pub text: &'static str,
}

impl Starter {
    /// Where it is written in the project.
    pub fn path(&self) -> String {
        format!("{MODULE}/{}", self.decl.file)
    }

    /// What its `qmldir` line says after the file: the category and the
    /// summary, as Studio's own qmldir says them, so the palette shows the
    /// same summary once it is the project's.
    fn described(&self) -> String {
        let mut tail = self.decl.category.clone().unwrap_or_default();
        if let Some(summary) = &self.decl.summary {
            let quoted = summary.replace('\\', "\\\\").replace('"', "\\\"");
            if !tail.is_empty() {
                tail.push(' ');
            }
            tail.push_str(&format!("\"{quoted}\""));
        }
        tail
    }

    /// As `blocks_list` lists a block, marked `starter`.
    pub fn to_value(&self) -> Json {
        json!({
            "module": MODULE,
            "name": self.decl.name,
            "version": self.decl.version.to_string(),
            // Where it will be once placed: a file of the project, then.
            "origin": { "kind": "starter", "file": self.path() },
            "category": self.decl.category,
            "summary": self.decl.summary,
            "state": [],
            "inputs": [],
            "actions": [],
            "events": [],
            "slots": [],
            "starter": true,
        })
    }
}

/// Every starter, in the order Studio's qmldir lists them: the order of a
/// page from top to bottom.
pub(crate) fn all() -> Vec<Starter> {
    read_qmldir(QMLDIR)
        .blocks
        .into_iter()
        .filter_map(|(_, decl)| {
            let text = FILES.iter().find(|(f, _)| *f == decl.file)?.1;
            Some(Starter { decl, text })
        })
        .collect()
}

/// The starters the project has no block for yet. One it has, edited or
/// not, is offered as the project's own.
pub(crate) fn offered(registry: &BlockRegistry) -> Vec<Starter> {
    all()
        .into_iter()
        .filter(|s| registry.get(MODULE, &s.decl.name).is_none())
        .collect()
}

/// The starter `Sections.Name` names.
pub(crate) fn find(qualified: &str) -> Option<Starter> {
    let (module, name) = qualified.rsplit_once('.')?;
    (module == MODULE)
        .then(all)?
        .into_iter()
        .find(|s| s.decl.name == name)
}

/// Writes `starter` into the project as a block of its own: its file and
/// its line in `Sections/qmldir`, one history entry that undo takes back.
/// A `Sections/qmldir` of another module is refused, as the block would
/// then not be `Sections.Name`.
pub(crate) fn bring(
    session: &mut Session,
    starter: &Starter,
    dry_run: bool,
) -> Result<Outcome, Refused> {
    let qmldir = format!("{MODULE}/qmldir");
    if session.store().exists(&qmldir) {
        let text = session
            .store()
            .read(&qmldir)
            .map_err(|e| Refused::Core(e.into()))?;
        let module = read_qmldir(&text).module;
        if module.as_deref() != Some(MODULE) {
            return Err(Refused::Module(match module {
                Some(m) => format!(
                    "`{qmldir}` is the module `{m}`, so a starter section cannot join it as \
                     `{MODULE}.{}`: rename that directory, or place the project's own block",
                    starter.decl.name
                ),
                None => format!(
                    "`{qmldir}` names no module, so a starter section cannot join it as \
                     `{MODULE}.{}`: give it the line `module {MODULE}`",
                    starter.decl.name
                ),
            }));
        }
    }
    session
        .create_block_described(&starter.path(), starter.text, &starter.described(), dry_run)
        .map_err(Refused::Core)
}

/// Why a starter was not written.
#[derive(Debug)]
pub(crate) enum Refused {
    /// `Sections/qmldir` is some other module's.
    Module(String),
    Core(studio_core::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_starter_has_its_file_a_category_and_a_summary() {
        let read = read_qmldir(QMLDIR);
        assert!(read.errors.is_empty(), "{:?}", read.errors);
        assert_eq!(read.module.as_deref(), Some(MODULE));
        let names: Vec<String> = all().into_iter().map(|s| s.decl.name).collect();
        assert_eq!(
            names,
            [
                "Nav",
                "Hero",
                "Features",
                "Pricing",
                "Testimonials",
                "Footer"
            ]
        );
        for s in all() {
            assert_eq!(
                s.decl.category.as_deref(),
                Some("Sections"),
                "{}",
                s.decl.name
            );
            assert!(s.decl.summary.is_some(), "{}", s.decl.name);
        }
    }

    // A starter follows the theme in light and dark only if every colour it
    // paints is a role: a literal would stay the same in both.
    #[test]
    fn a_starter_paints_only_the_themes_roles() {
        for s in all() {
            for (n, line) in s.text.lines().enumerate() {
                let code = line.split("//").next().unwrap_or(line).trim();
                for key in ["color:", "fill:"] {
                    if let Some(value) = code.strip_prefix(key) {
                        assert!(
                            value.trim().starts_with("Colors."),
                            "{}:{}: {line}",
                            s.decl.file,
                            n + 1
                        );
                    }
                }
            }
        }
    }

    // Ljós's dialect: its own imports, the dialect's names and no `Qt`.
    #[test]
    fn a_starter_is_written_in_ljos_dialect() {
        for s in all() {
            assert!(s.decl.file.ends_with(".ljos"), "{}", s.decl.file);
            assert!(s.text.contains("import Ljos.Ui\n"), "{}", s.decl.file);
            for habit in [
                "import QtQuick",
                "Qt.",
                "pixelSize",
                "wrapMode",
                "horizontalAlignment",
                "anchors",
                "property var",
            ] {
                assert!(!s.text.contains(habit), "{} has {habit}", s.decl.file);
            }
            assert!(
                studio_core::outline::outline(s.text).is_some(),
                "{} does not parse",
                s.decl.file
            );
        }
    }

    #[test]
    fn a_starter_is_found_by_its_qualified_name_only() {
        assert!(find("Sections.Hero").is_some());
        assert!(find("Hero").is_none());
        assert!(find("App.Hero").is_none());
        assert!(find("Sections.Banner").is_none());
    }

    #[test]
    fn its_line_keeps_the_category_and_the_summary() {
        let hero = find("Sections.Hero").expect("Hero");
        assert_eq!(
            hero.described(),
            "Sections \"A headline, the line under it and a call to action\""
        );
        assert_eq!(hero.path(), "Sections/Hero.ljos");
    }
}
