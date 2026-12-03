//! What a component file's name says (ljos-ui's docs/DIALECT.md §4.23):
//! `.ljos` is a file of Ljós's API, `.qml` one of Qt's QML, and the name
//! without either is the file's type and its key in a project.
//!
//! This is `ljos_ir::files` of ljos-ui's main, written out here because
//! the ljos-ui Studio is pinned to predates it. When the pin moves past
//! it, this module becomes a re-export of that one plus [`left_out`] and
//! [`type_file`], which are about a project's store.

use crate::Store;

/// The extension of a file of Qt's QML, without its dot.
pub const QML: &str = "qml";
/// The extension of a file of Ljós's API, without its dot.
pub const LJOS: &str = "ljos";

/// Which API a component file is written in, as its extension says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Dialect {
    /// `.qml`: Qt's QML.
    #[default]
    Qml,
    /// `.ljos`: Ljós's API, whatever the file imports.
    Ljos,
}

impl Dialect {
    /// The extension, without its dot.
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            Self::Qml => QML,
            Self::Ljos => LJOS,
        }
    }

    /// The dialect a file name's extension says, if it is a component file.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        split(name).map(|(_, dialect)| dialect)
    }

    /// `stem` with this dialect's extension: `Page` → `Page.ljos`.
    #[must_use]
    pub fn file_name(self, stem: &str) -> String {
        format!("{stem}.{}", self.extension())
    }

    /// The text a new, empty document of this dialect starts as: a `.ljos`
    /// file imports Ljós's API, which names no `Qt` module.
    #[must_use]
    pub fn new_document(self) -> &'static str {
        match self {
            Self::Qml => "import QtQuick\n\nItem {\n}\n",
            Self::Ljos => "import Ljos.Ui\n\nItem {\n}\n",
        }
    }
}

/// A component file's name without its extension, and what the extension
/// says: `parts/Gauge.ljos` → (`parts/Gauge`, Ljós). None for any other
/// file, a bare `.ljos` (the project's generated directory) among them.
#[must_use]
pub fn split(name: &str) -> Option<(&str, Dialect)> {
    let (stem, dialect) = if let Some(stem) = name.strip_suffix(".ljos") {
        (stem, Dialect::Ljos)
    } else {
        (name.strip_suffix(".qml")?, Dialect::Qml)
    };
    // `.qml` or `dir/.ljos` names no type.
    if stem.is_empty() || stem.ends_with('/') || stem.ends_with('\\') {
        return None;
    }
    Some((stem, dialect))
}

/// Whether `name` is a component file, `.qml` or `.ljos`.
#[must_use]
pub fn is_component_file(name: &str) -> bool {
    split(name).is_some()
}

/// `name` without a component file's extension, or `name` itself.
#[must_use]
pub fn stem(name: &str) -> &str {
    split(name).map_or(name, |(stem, _)| stem)
}

/// Whether a path's extension, as [`std::path::Path::extension`] gives it,
/// is a component file's.
#[must_use]
pub fn is_component_extension(extension: &str) -> bool {
    extension == QML || extension == LJOS
}

/// Every component file of `store`, `.qml` and `.ljos`, sorted.
pub fn documents(store: &dyn Store) -> Vec<String> {
    let mut all = store.list(".qml");
    all.extend(store.list(".ljos"));
    // `list` matches on the end of a name, and a bare `.ljos` is no file
    // of a type.
    all.retain(|f| is_component_file(f));
    all.sort();
    all
}

/// The file that is the type `stem` (a path without extension, `dir/Name`)
/// in `store`: the `.ljos` one when there is one, as `ljos run` reads it,
/// else the `.qml` one.
pub fn type_file(store: &dyn Store, stem: &str) -> Option<String> {
    [Dialect::Ljos, Dialect::Qml]
        .into_iter()
        .map(|d| d.file_name(stem))
        .find(|file| store.exists(file))
}

/// The file read for `path`, a file a `qmldir` or a list of a project's
/// files names: a `.qml` file's `.ljos` namesake in the same directory when
/// there is one, as `ljos run` reads that one in its place (ljos-ui's
/// docs/DIALECT.md §4.23, "One name, one file"), else `path` itself.
pub fn read_for(store: &dyn Store, path: &str) -> String {
    match split(path) {
        Some((stem, Dialect::Qml)) => {
            let ljos = Dialect::Ljos.file_name(stem);
            if store.exists(&ljos) {
                ljos
            } else {
                path.to_owned()
            }
        }
        _ => path.to_owned(),
    }
}

/// Of `documents`, the `.qml` files a `.ljos` file of the same name in the
/// same directory is read in place of, each with why, in the words
/// ljos-web's project reader uses for it.
#[must_use]
pub fn left_out(documents: &[String]) -> Vec<String> {
    let ljos: std::collections::BTreeSet<&str> = documents
        .iter()
        .filter_map(|d| match split(d) {
            Some((stem, Dialect::Ljos)) => Some(stem),
            _ => None,
        })
        .collect();
    documents
        .iter()
        .filter_map(|d| match split(d) {
            Some((stem, Dialect::Qml)) if ljos.contains(stem) => {
                let read = Dialect::Ljos.file_name(stem);
                let read = read.rsplit('/').next().unwrap_or(&read);
                Some(format!("{d} is left out: `{read}` is read in its place"))
            }
            _ => None,
        })
        .collect()
}

/// Each Qt module whose place Ljós's API takes, and the Ljós module a
/// `.ljos` file imports instead (docs/DIALECT.md §4.1, §4.23: importing the
/// Qt one there is `ljos-qt-import`). The rows are those ljos-ui's compat
/// pass lowers, except that Qt's controls are `Ljos.Controls`: a document
/// written in Studio is written by hand, and §4.14 gives a hand-written
/// file Ljós's own controls, keeping `Ljos.Controls.Basic` for Qt's Basic
/// look asked for by name. A Qt module Ljós has nothing of yet
/// (`QtQuick3D`) is none of these, and is imported as it is.
const LJOS_IN_PLACE_OF: &[(&str, &str)] = &[
    ("QtQuick", "Ljos.Ui"),
    ("QtQuick.Shapes", "Ljos.Ui"),
    ("QtQuick.Effects", "Ljos.Ui"),
    ("QtQuick.Window", "Ljos.Ui"),
    ("QtQml", "Ljos.Core"),
    ("QtQml.Models", "Ljos.Models"),
    ("QtQuick.Layouts", "Ljos.Layout"),
    ("QtQuick.Controls", "Ljos.Controls"),
    ("QtQuick.Dialogs", "Ljos.Controls"),
    ("QtQuick.Controls.Basic", "Ljos.Controls.Basic"),
];

/// The Ljós module a `.ljos` file imports in place of the Qt module `uri`,
/// when Ljós's API takes its place; None for any other module.
#[must_use]
pub fn ljos_module_for(uri: &str) -> Option<&'static str> {
    LJOS_IN_PLACE_OF
        .iter()
        .find(|(qt, _)| *qt == uri)
        .map(|(_, ljos)| *ljos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extension_says_the_dialect() {
        assert_eq!(split("Button.ljos"), Some(("Button", Dialect::Ljos)));
        assert_eq!(split("a/Form.ui.qml"), Some(("a/Form.ui", Dialect::Qml)));
        assert_eq!(split("calc.js"), None);
        assert_eq!(split(".ljos"), None);
        assert_eq!(split("app/.ljos"), None);
        assert_eq!(stem("Page.ljos"), "Page");
        assert_eq!(stem("Page"), "Page");
        assert_eq!(Dialect::Ljos.file_name("Page"), "Page.ljos");
    }

    #[test]
    fn a_qt_module_ljos_takes_the_place_of_names_its_ljos_module() {
        assert_eq!(ljos_module_for("QtQuick"), Some("Ljos.Ui"));
        assert_eq!(ljos_module_for("QtQuick.Layouts"), Some("Ljos.Layout"));
        assert_eq!(ljos_module_for("QtQuick.Controls"), Some("Ljos.Controls"));
        assert_eq!(ljos_module_for("QtQml.Models"), Some("Ljos.Models"));
        // Ljós has nothing of it yet: imported as it is.
        assert_eq!(ljos_module_for("QtQuick3D"), None);
        assert_eq!(ljos_module_for("Ljos.Ui"), None);
        assert_eq!(ljos_module_for("App.Parts"), None);
    }

    #[test]
    fn a_qml_file_beside_a_ljos_file_of_its_name_is_left_out() {
        let docs = ["a/Badge.ljos", "a/Badge.qml", "Badge.qml", "Main.qml"].map(String::from);
        assert_eq!(
            left_out(&docs),
            ["a/Badge.qml is left out: `Badge.ljos` is read in its place"]
        );
    }
}
