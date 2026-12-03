// A project opens on its entry: Main.qml, the document `ljos run` and the
// export panel start from, or Main.ljos, read in its place when both are there. The documents panel opens a lone document itself;
// this covers a project of several. Only the window's first look: an agent
// that switches documents later has its own plans.
import QtQuick
import Studio

QtObject {
    id: entry
    required property Workspace workspace
    property bool looked: false

    function look() {
        const docs = workspace.documents || []
        if (looked || docs.length === 0)
            return
        looked = true
        const main = docs.indexOf("Main.ljos") >= 0 ? "Main.ljos" : "Main.qml"
        if (workspace.doc !== "" || docs.length < 2 || docs.indexOf(main) < 0)
            return
        workspace.doc = main
        if (workspace.previews)
            workspace.dispatch("preview_open", {doc: main})
    }

    Component.onCompleted: look()

    property Connections watch: Connections {
        target: entry.workspace
        function onDocumentsChanged() { entry.look() }
    }
}
