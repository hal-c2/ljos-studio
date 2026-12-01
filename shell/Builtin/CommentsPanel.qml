// The project's review comments, pinned on its objects: the open ones first.
// A row shows its object, opening its document, and has what takes a comment
// back: Resolve and Reopen undo each other, and Delete is asked about by
// whoever shows the panel. Each is the `review` call an agent makes.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ljos.Design
import Studio

Panel {
    id: panel
    required property Workspace workspace
    title: "Comments"

    signal showAsked(string doc)
    signal removeAsked(var comment)

    readonly property var rows: {
        const all = workspace.comments
        const open = []
        const done = []
        for (let i = 0; i < all.length; i++)
            (all[i].resolved ? done : open).push(all[i])
        return open.concat(done)
    }
    readonly property int open: rows.filter(c => !c.resolved).length

    // The comment whose object is to be selected. A document not read yet
    // names no objects until the window shows it.
    property string wanted: ""
    onRowsChanged: selectWanted()

    function show(comment) {
        wanted = comment.id
        showAsked(comment.doc)
        selectWanted()
    }

    function selectWanted() {
        const found = rows.find(c => c.id === wanted)
        if (found === undefined || found.node === "" || found.doc !== workspace.doc)
            return
        wanted = ""
        workspace.dispatch("node_select", {doc: found.doc, nodes: [{node: found.node}]})
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: Spacing.xxs

        Label {
            text: panel.rows.length === 0
                  ? "No comments. Select an object, then write one under Comments in Design."
                  : panel.open + " open, " + (panel.rows.length - panel.open) + " resolved"
            color: Colors.textMuted
            font.pixelSize: Typography.captionSize
            wrapMode: Text.Wrap
            Layout.fillWidth: true
            Layout.leftMargin: Spacing.sm
            Layout.rightMargin: Spacing.sm
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: panel.rows
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: ScrollBar {}
            Accessible.role: Accessible.List
            Accessible.name: "Comments"

            delegate: ColumnLayout {
                id: row
                required property var modelData
                readonly property string kind: modelData.orphaned ? "Orphaned"
                                               : modelData.resolved ? "Resolved" : "Open"
                width: ListView.view.width
                spacing: 0

                ItemDelegate {
                    id: pressed
                    Layout.fillWidth: true
                    padding: Spacing.xxs
                    leftPadding: Spacing.sm
                    rightPadding: Spacing.sm
                    hoverEnabled: true
                    // An object taken out has nothing to show.
                    enabled: !row.modelData.orphaned
                    text: row.modelData.text
                    Accessible.name: row.kind + " pin " + row.modelData.id + " on " + row.modelData.label
                                     + " in " + row.modelData.doc + ": " + row.modelData.text
                    onClicked: panel.show(row.modelData)

                    contentItem: ColumnLayout {
                        spacing: 2
                        Label {
                            text: row.modelData.id + " · " + row.kind + " · " + row.modelData.label
                                  + (row.modelData.orphaned ? " (removed)" : "") + " · " + row.modelData.doc
                            color: Colors.textMuted
                            font.pixelSize: Typography.captionSize
                            elide: Text.ElideMiddle
                            Layout.fillWidth: true
                        }
                        Label {
                            text: row.modelData.text
                            color: row.modelData.resolved ? Colors.textMuted : Colors.text
                            wrapMode: Text.Wrap
                            Layout.fillWidth: true
                        }
                    }
                    background: Rectangle {
                        color: pressed.hovered && pressed.enabled ? Colors.surfaceHover : "transparent"
                        border.width: pressed.visualFocus ? 2 : 0
                        border.color: Colors.focusRing
                    }
                }
                // What was said back: what an agent did to resolve it.
                Label {
                    visible: row.modelData.reply !== ""
                    text: row.modelData.replier + ": " + row.modelData.reply
                    color: Colors.text
                    font.pixelSize: Typography.captionSize
                    wrapMode: Text.Wrap
                    Layout.fillWidth: true
                    Layout.leftMargin: Spacing.sm
                    Layout.rightMargin: Spacing.sm
                    Accessible.role: Accessible.StaticText
                    Accessible.name: "Reply to " + row.modelData.id + " from " + text
                }
                RowLayout {
                    Layout.leftMargin: Spacing.sm
                    Layout.topMargin: Spacing.xxs
                    Layout.bottomMargin: Spacing.xs
                    spacing: Spacing.xxs

                    TextButton {
                        text: row.modelData.resolved ? "Reopen" : "Resolve"
                        Accessible.name: text + " pin " + row.modelData.id
                        onClicked: panel.workspace.dispatch("review", {
                            action: row.modelData.resolved ? "reopen" : "resolve",
                            comment: row.modelData.id
                        })
                    }
                    TextButton {
                        text: "Delete"
                        Accessible.name: "Delete pin " + row.modelData.id
                        onClicked: panel.removeAsked(row.modelData)
                    }
                }
            }
        }
    }
}
