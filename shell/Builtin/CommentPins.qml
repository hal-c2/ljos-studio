// The shown document's comments as numbered pins on the preview, each at its
// object's top right: open ones in the accent, resolved ones marked with a
// check. A press selects the object. Where the objects are is `review` `list`
// with `boxes`, read when the picture or the comments change and never
// otherwise.
import QtQuick
import QtQuick.Controls
import Ljos.Design
import Studio

Item {
    id: pins
    required property Workspace workspace
    required property real zoom

    // The boxes the last read answered, by comment id.
    property var boxes: ({})

    readonly property var mine: {
        const all = workspace.comments
        const out = []
        for (let i = 0; i < all.length; i++) {
            if (all[i].doc === workspace.doc && !all[i].orphaned)
                out.push(all[i])
        }
        return out
    }
    // What the boxes are read of; empty when no pin is to be drawn.
    readonly property string readOf: {
        const shown = workspace.preview
        if (!visible || mine.length === 0 || shown === null)
            return ""
        return JSON.stringify([workspace.doc, shown.target, shown.width, shown.height, shown.state,
                               shown.generation, shown.picture, mine.map(c => c.id + " " + c.node)])
    }
    onReadOfChanged: Qt.callLater(read)
    Component.onCompleted: Qt.callLater(read)

    function read() {
        if (readOf !== "")
            workspace.follow("review", {action: "list", doc: workspace.doc, boxes: true})
    }

    Connections {
        target: pins.workspace
        function onAnswered(tool, answer, asked) {
            if (tool !== "review" || asked.boxes !== true || asked.doc !== pins.workspace.doc)
                return
            const found = {}
            for (const c of answer.comments) {
                if (c.box)
                    found[c.id] = c.box
            }
            pins.boxes = found
        }
    }

    Repeater {
        model: pins.mine
        delegate: AbstractButton {
            id: pin
            required property var modelData
            required property int index
            readonly property var box: pins.boxes[modelData.id]
            // The pins of one object stand side by side.
            readonly property int beside: pins.mine.slice(0, index).filter(c => c.node === modelData.node).length
            readonly property string says: modelData.reply === ""
                ? modelData.text
                : modelData.text + " (" + modelData.replier + ": " + modelData.reply + ")"
            objectName: "pin " + modelData.id
            visible: box !== undefined
            width: 22
            height: 22
            x: box === undefined ? 0 : Math.max(0, Math.min(pins.width - width,
                (box.x + box.width) * pins.zoom - width / 2 - beside * (width + 2)))
            y: box === undefined ? 0 : Math.max(0, Math.min(pins.height - height,
                box.y * pins.zoom - height / 2))
            hoverEnabled: true
            // A press leaves the keys with the canvas.
            focusPolicy: Qt.TabFocus
            Accessible.name: (modelData.resolved ? "Resolved" : "Open") + " pin " + modelData.id + " on "
                             + modelData.label + ": " + says
            onClicked: pins.workspace.dispatch("node_select", {
                doc: modelData.doc,
                nodes: [{node: modelData.node}]
            })
            ToolTip.visible: hovered
            ToolTip.text: says
            ToolTip.delay: 300

            background: Rectangle {
                radius: width / 2
                color: pin.modelData.resolved ? Colors.surfaceRaised : Colors.accent
                border.width: 2
                border.color: pin.visualFocus ? Colors.focusRing
                    : pin.modelData.resolved ? Colors.border : Colors.textOnAccent
            }
            contentItem: Item {
                Text {
                    anchors.centerIn: parent
                    visible: !pin.modelData.resolved
                    text: pin.modelData.id.replace(/^c/, "")
                    color: Colors.textOnAccent
                    font.pixelSize: Typography.captionSize
                    font.weight: Typography.bodyStrongWeight
                }
                Icon {
                    anchors.centerIn: parent
                    visible: pin.modelData.resolved
                    name: "check"
                    size: 14
                    color: Colors.text
                }
            }
        }
    }
}
