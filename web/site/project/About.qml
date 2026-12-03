import QtQuick
import Ljos.Design
import Site

// A second page of the site (`ljos-page.json` routes it at `/about`), with
// a link back to the entry by its document's name.
Item {
    width: 800
    height: 600

    Column {
        Text { color: Colors.text; text: "About this site" }
        Link { text: "Home"; href: "Shell.qml" }
    }
}
