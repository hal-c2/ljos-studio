# Sources:
#   docs/DOGFOOD.md (D3: a person could not start a document in the window)
#   features/edit/compose-shell.feature (`document_new`, the same tool over MCP)

@ui
Feature: A person starts a document in Studio's window
  The documents panel makes a document through `document_new`, the tool an
  agent calls. A directory with nothing in it opens with a first document,
  because a window with nothing to edit has nothing to offer; a directory
  that has other files keeps them to itself and only offers the button. A
  project opens on its entry, Main.qml, the document `ljos run` and the
  export start from.

  Scenario: The panel makes a document and opens it
    Given the file "Main.qml":
      """qml
      import QtQuick
      Item {}
      """
    And Studio's window shows the project
    When the person enters "Page" as the new document's name
    And the person clicks the button "New document"
    Then the file "Page.qml" says "import QtQuick"
    And the history lists "create"
    And the window shows the document "Page.qml"

  Scenario: A name that says `.ljos` makes a document in Ljós's API
    Given the file "Main.qml":
      """qml
      import QtQuick
      Item {}
      """
    And Studio's window shows the project
    When the person enters "Page.ljos" as the new document's name
    And the person clicks the button "New document"
    Then the file "Page.ljos" says "import Ljos.Ui"
    And the file "Page.ljos.qml" does not exist
    And the window shows the document "Page.ljos"

  Scenario: The panel makes a functional block and opens it
    Given the file "Main.qml":
      """qml
      import QtQuick
      Item {}
      """
    And Studio's window shows the project
    When the person enters "Hero" as the new document's name
    And the person clicks the button "New block"
    Then the file "Blocks/qmldir" says "Hero 1.0 Hero.qml"
    And the window shows the document "Blocks/Hero.qml"

  Scenario: A name already taken is refused where the person typed it
    Given the file "Main.qml":
      """qml
      import QtQuick
      Item {}
      """
    And Studio's window shows the project
    When the person enters "Main.qml" as the new document's name
    And the person clicks the button "New document"
    Then the documents panel says why it made no document
    And the file "Main.qml" says "Item {}"

  Scenario: An empty directory opens with a first document
    Given Studio's window shows the project
    Then the file "Main.qml" says "import QtQuick"
    And the window shows the document "Main.qml"

  Scenario: A project of one document opens on it
    Given the file "Main.qml":
      """qml
      import QtQuick

      Rectangle {
          id: root
      }
      """
    And Studio's window shows the project
    Then the window shows the document "Main.qml"

  # `mise run dev` on a fresh clone opened on Main.qml with an empty canvas
  # that said "Open a document to preview it".
  @preview
  Scenario: A project of one document opens on its preview
    Given the file "Main.qml":
      """qml
      import QtQuick

      Rectangle {
          id: root
          width: 400; height: 300
          color: "white"
      }
      """
    And Studio's window shows the project
    Then the canvas has a frame "Desktop" of 1280 by 800
    And the frame "Desktop" shows a picture of the preview

  Scenario: A project of several documents opens on its entry
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item {}
      """
    And the file "Other.qml":
      """qml
      import QtQuick

      Item {}
      """
    And Studio's window shows the project
    Then the window shows the document "Main.qml"

  Scenario: A project whose entry is a `.ljos` file opens on it
    Given the file "Main.ljos":
      """qml
      import Ljos.Ui

      Item {}
      """
    And the file "Other.qml":
      """qml
      import QtQuick

      Item {}
      """
    And Studio's window shows the project
    Then the window shows the document "Main.ljos"

  Scenario: A project of several documents and no entry waits to be told which
    Given the file "Second.qml":
      """qml
      import QtQuick

      Item {}
      """
    And the file "Third.qml":
      """qml
      import QtQuick

      Item {}
      """
    And Studio's window shows the project
    Then the window shows no document

  Scenario: A directory with other files is left as it is
    Given the file "notes.txt":
      """
      nothing to do with QML
      """
    And Studio's window shows the project
    Then the file "Main.qml" does not exist

  Scenario: An agent's document leaves the window where it is
    Given the file "Main.qml":
      """qml
      import QtQuick
      Item {}
      """
    And Studio's window shows the project
    When an agent calls the tool "document_new" with:
      """json
      {"doc": "sub/Other.qml"}
      """
    Then the file "sub/Other.qml" says "import QtQuick"
    And the file "Main.qml" says "Item {}"
