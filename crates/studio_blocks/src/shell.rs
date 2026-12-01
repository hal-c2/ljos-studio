//! The shell Studio ships, as text: what a watched window compiles from
//! the disk beneath the person's own, and what a person's shell starts as.
//!
//! `Window.qml` shows the person's `Shell.qml` through a `ShellLoader`, or
//! `Builtin/Shell.qml` when they have none or theirs does not work. The
//! same texts are compiled ahead of time into the program (the `studio`
//! build script), so the copy written here is the shell the program runs.

use std::path::{Path, PathBuf};

/// The window, by its path from the shell's root.
pub const WINDOW: (&str, &str) = ("Window.qml", include_str!("../../../shell/Window.qml"));

/// Studio's own shell, by its path from `Builtin/`.
pub const BUILTIN: &[(&str, &str)] = &[
    (
        "AskPanel.qml",
        include_str!("../../../shell/Builtin/AskPanel.qml"),
    ),
    (
        "BlockActions.qml",
        include_str!("../../../shell/Builtin/BlockActions.qml"),
    ),
    (
        "CanvasOverlay.qml",
        include_str!("../../../shell/Builtin/CanvasOverlay.qml"),
    ),
    (
        "CanvasPanel.qml",
        include_str!("../../../shell/Builtin/CanvasPanel.qml"),
    ),
    (
        "Choice.qml",
        include_str!("../../../shell/Builtin/Choice.qml"),
    ),
    (
        "CodePanel.qml",
        include_str!("../../../shell/Builtin/CodePanel.qml"),
    ),
    (
        "CommandPalette.qml",
        include_str!("../../../shell/Builtin/CommandPalette.qml"),
    ),
    (
        "CommentPins.qml",
        include_str!("../../../shell/Builtin/CommentPins.qml"),
    ),
    (
        "CommentsPanel.qml",
        include_str!("../../../shell/Builtin/CommentsPanel.qml"),
    ),
    (
        "DocumentsPanel.qml",
        include_str!("../../../shell/Builtin/DocumentsPanel.qml"),
    ),
    (
        "ExportPanel.qml",
        include_str!("../../../shell/Builtin/ExportPanel.qml"),
    ),
    (
        "Field.qml",
        include_str!("../../../shell/Builtin/Field.qml"),
    ),
    (
        "FileEditor.qml",
        include_str!("../../../shell/Builtin/FileEditor.qml"),
    ),
    (
        "FilesPanel.qml",
        include_str!("../../../shell/Builtin/FilesPanel.qml"),
    ),
    (
        "FloatBar.qml",
        include_str!("../../../shell/Builtin/FloatBar.qml"),
    ),
    (
        "FlowPanel.qml",
        include_str!("../../../shell/Builtin/FlowPanel.qml"),
    ),
    (
        "Hairline.qml",
        include_str!("../../../shell/Builtin/Hairline.qml"),
    ),
    ("Icon.qml", include_str!("../../../shell/Builtin/Icon.qml")),
    (
        "IconButton.qml",
        include_str!("../../../shell/Builtin/IconButton.qml"),
    ),
    (
        "InspectorPanel.qml",
        include_str!("../../../shell/Builtin/InspectorPanel.qml"),
    ),
    (
        "LayersPanel.qml",
        include_str!("../../../shell/Builtin/LayersPanel.qml"),
    ),
    ("Note.qml", include_str!("../../../shell/Builtin/Note.qml")),
    (
        "PalettePanel.qml",
        include_str!("../../../shell/Builtin/PalettePanel.qml"),
    ),
    (
        "Panel.qml",
        include_str!("../../../shell/Builtin/Panel.qml"),
    ),
    (
        "PreviewProblems.qml",
        include_str!("../../../shell/Builtin/PreviewProblems.qml"),
    ),
    (
        "ProjectEntry.qml",
        include_str!("../../../shell/Builtin/ProjectEntry.qml"),
    ),
    (
        "Section.qml",
        include_str!("../../../shell/Builtin/Section.qml"),
    ),
    (
        "Shell.qml",
        include_str!("../../../shell/Builtin/Shell.qml"),
    ),
    (
        "TabStrip.qml",
        include_str!("../../../shell/Builtin/TabStrip.qml"),
    ),
    (
        "TextButton.qml",
        include_str!("../../../shell/Builtin/TextButton.qml"),
    ),
    (
        "TokensPanel.qml",
        include_str!("../../../shell/Builtin/TokensPanel.qml"),
    ),
    (
        "Toolbar.qml",
        include_str!("../../../shell/Builtin/Toolbar.qml"),
    ),
    (
        "TypeSketch.qml",
        include_str!("../../../shell/Builtin/TypeSketch.qml"),
    ),
    ("icons.js", include_str!("../../../shell/Builtin/icons.js")),
];

/// Writes the window and Studio's shell below `root`, as `shell/` is in
/// Studio's sources.
///
/// # Errors
/// A directory or file cannot be written.
pub fn write(root: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(root.join("Builtin"))?;
    std::fs::write(root.join(WINDOW.0), WINDOW.1)?;
    for (name, text) in BUILTIN {
        std::fs::write(root.join("Builtin").join(name), text)?;
    }
    Ok(())
}

/// Writes a copy of Studio's shell into `dir`, a person's own to change:
/// `dir/Shell.qml` and the panels beside it. A file already there is
/// kept.
///
/// # Errors
/// The directory or a file cannot be written.
pub fn seed(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (name, text) in BUILTIN {
        let file = dir.join(name);
        if !file.exists() {
            std::fs::write(file, text)?;
        }
    }
    Ok(())
}

/// `file` as the `file://` URL a `ShellLoader`'s source takes, absolute.
///
/// # Errors
/// The current directory, which a relative `file` is read against, is
/// unknown.
pub fn url(file: &Path) -> std::io::Result<String> {
    let file: PathBuf = std::path::absolute(file)?;
    Ok(format!("file://{}", file.display()))
}

#[cfg(test)]
mod tests {
    /// A panel added to `shell/Builtin` and not here would be missing from
    /// the copy a watched window compiles, and from a person's new shell.
    #[test]
    fn builtin_lists_every_file_of_the_shell() {
        // Cargo names the crate's directory to the running test; the
        // shared compile cache may hand a binary built in another clone.
        let crate_dir = std::env::var("CARGO_MANIFEST_DIR")
            .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_owned());
        let dir = format!("{crate_dir}/../../shell/Builtin");
        let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        on_disk.sort();
        let listed: Vec<&str> = super::BUILTIN.iter().map(|(name, _)| *name).collect();
        assert_eq!(on_disk, listed);
    }
}
