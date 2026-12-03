# Sources:
#   ljos-ui docs/DIALECT.md §4.23 (Files: `.ljos` and `.qml`)
#   ljos-web site-ljos/features/ljos-files.feature (the same files on the web)
#   docs/MCP.md (project_open, document_new, node_arrange, state_edit, export)

Feature: A project's `.ljos` files are documents beside its `.qml` files
  A file of Ljós's API ends in `.ljos` (ljos-ui's docs/DIALECT.md §4.23),
  and a project moves to it a file at a time. So Studio finds a `.ljos`
  file everywhere it finds a `.qml` one: in the documents a project lists,
  as a type beside a document or in a module's `qmldir`, as the document a
  flow opens and an export starts at, and in what a new document, a block
  or an extracted component is written as. A file's type is its name
  without the extension. Of two files of one name in one directory the
  `.ljos` one is read, as `ljos run` reads them, and `project_open` says
  the `.qml` one is left out and why. What Studio writes into a `.ljos`
  file imports Ljós's modules, never the Qt ones they take the place of.

  Background:
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item {
          id: root
      }
      """
    And the file "Badge.ljos":
      """qml
      import Ljos.Ui

      Rectangle {
          id: badge
          property string label: "New"
          signal chosen(int index)
      }
      """
    And the studio tools are connected

  Scenario: The project's documents are its `.qml` and its `.ljos` files
    When the agent calls the tool "project_open"
    Then the answer's "/documents" lists "Badge.ljos, Main.qml"
    And the answer's "/left_out" is absent

  Scenario: A `.ljos` document is read and edited as it is written
    When the agent calls the tool "document_tree" with:
      """json
      {"doc": "Badge.ljos"}
      """
    Then the answer's "/nodes/0/type" is "Rectangle"
    When the agent calls the tool "binding_set" with:
      """json
      {"doc": "Badge.ljos", "node": {"id": "badge"}, "name": "width", "value": "40"}
      """
    Then the file "Badge.ljos" is:
      """qml
      import Ljos.Ui

      Rectangle {
          id: badge
          property string label: "New"
          width: 40
          signal chosen(int index)
      }
      """

  Scenario: A `.qml` file uses a `.ljos` file beside it by name
    Given the agent has called the tool "node_insert" with:
      """json
      {"doc": "Main.qml", "parent": {"id": "root"}, "text": "Badge { id: picked }", "id": false}
      """
    When the agent calls the tool "node_inspect" with:
      """json
      {"doc": "Main.qml", "node": {"id": "picked"}}
      """
    Then the answer's "/signals/0" is {"name": "chosen", "arguments": [{"name": "index", "type": "int"}], "change": false}

  Scenario: A qmldir entry names a `.ljos` file
    Given the file "Parts/qmldir":
      """text
      module Parts
      Tool 1.0 Tool.ljos
      """
    And the file "Parts/Tool.ljos":
      """qml
      import Ljos.Ui

      Item {
          signal used(string how)
      }
      """
    And the file "Main.qml":
      """qml
      import QtQuick
      import Parts

      Item {
          id: root
          Tool { id: tool }
      }
      """
    When the agent calls the tool "node_inspect" with:
      """json
      {"doc": "Main.qml", "node": {"id": "tool"}}
      """
    Then the answer's "/signals/0" is {"name": "used", "arguments": [{"name": "how", "type": "string"}], "change": false}

  Scenario: A qmldir entry naming a `.qml` file with a `.ljos` namesake is the `.ljos` file
    Given the file "Parts/qmldir":
      """text
      module Parts
      Tool 1.0 Tool.qml
      """
    And the file "Parts/Tool.qml":
      """qml
      import QtQuick

      Item {
          signal dropped()
      }
      """
    And the file "Parts/Tool.ljos":
      """qml
      import Ljos.Ui

      Item {
          signal used(string how)
      }
      """
    And the file "Main.qml":
      """qml
      import QtQuick
      import Parts

      Item {
          id: root
          Tool { id: tool }
      }
      """
    When the agent calls the tool "node_inspect" with:
      """json
      {"doc": "Main.qml", "node": {"id": "tool"}}
      """
    Then the answer's "/signals/0/name" is "used"

  Scenario: The `.ljos` file of a name is read in place of the `.qml` one
    Given the file "Badge.qml":
      """qml
      import QtQuick

      Rectangle {
          signal dropped()
      }
      """
    And the agent has called the tool "node_insert" with:
      """json
      {"doc": "Main.qml", "parent": {"id": "root"}, "text": "Badge { id: picked }", "id": false}
      """
    When the agent calls the tool "node_inspect" with:
      """json
      {"doc": "Main.qml", "node": {"id": "picked"}}
      """
    Then the answer's "/signals/0/name" is "chosen"
    When the agent calls the tool "project_open"
    Then the answer's "/documents" lists "Badge.ljos, Badge.qml, Main.qml"
    And the answer's "/left_out" is ["Badge.qml is left out: `Badge.ljos` is read in its place"]

  Scenario: A new `.ljos` document is written in Ljós's API
    When the agent calls the tool "document_new" with:
      """json
      {"doc": "pages/Page.ljos"}
      """
    Then the file "pages/Page.ljos" is:
      """qml
      import Ljos.Ui

      Item {
      }
      """
    When the agent calls the tool "project_open"
    Then the answer's "/documents" lists "Badge.ljos, Main.qml, pages/Page.ljos"

  Scenario: A new block in a `.ljos` file is declared by its file
    When the agent calls the tool "document_new" with:
      """json
      {"doc": "App/Timer/Countdown.ljos", "block": true, "text": "import Ljos.Ui\nItem {\n    property int seconds: 300\n}\n"}
      """
    Then the file "App/Timer/qmldir" is:
      """text
      module App.Timer
      # block Countdown 1.0 Countdown.ljos
      """
    When the agent calls the tool "blocks_list" with:
      """json
      {"search": "Countdown"}
      """
    Then the answer's "/blocks/0/name" is "Countdown"
    And the answer's "/blocks/0/module" is "App.Timer"
    And the answer's "/blocks/0/inputs/0/name" is "seconds"

  Scenario: A component taken out of a `.ljos` document is a `.ljos` file
    Given the file "Panel.ljos":
      """qml
      import Ljos.Ui

      Item {
          id: root

          Rectangle {
              id: card
              width: 100
          }
      }
      """
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "component_extract", "doc": "Panel.ljos", "nodes": [{"id": "card"}], "name": "Card"}
      """
    Then the answer's "/component" is "Card.ljos"
    And the file "Card.ljos" is:
      """qml
      import Ljos.Ui

      Rectangle {
          id: card
          width: 100
      }
      """
    And the file "Card.qml" does not exist

  Scenario: A tap opens a `.ljos` document
    Given the agent has called the tool "node_insert" with:
      """json
      {"doc": "Main.qml", "parent": {"id": "root"}, "text": "Loader { id: page }", "id": false}
      """
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "interaction", "trigger": {"id": "root"}, "open": "Badge.ljos", "navigator": {"id": "page"}}
      """
    Then the file "Main.qml" contains "onTapped: page.source = \"Badge.ljos\""

  @disk
  Scenario: An export starts at a `.ljos` document
    Given the file "App.ljos":
      """qml
      import Ljos.Ui

      Item {
          Badge {}
      }
      """
    And the studio tools are connected with the capabilities "inspect, mutate, fs"
    When the agent calls the tool "export" with:
      """json
      {"entry": "App.ljos", "dry_run": true}
      """
    Then the answer's "/manifest/entry" is "App.ljos"
    And the answer's "/manifest/run" is ["ljos", "run", "App.ljos", "--project", "."]

  @disk
  Scenario: An export refuses a `.ljos` file that does not parse
    Given the file "Broken.ljos":
      """qml
      import Ljos.Ui

      Item {
      """
    And the studio tools are connected with the capabilities "inspect, mutate, fs"
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "dry_run": true}
      """
    Then the agent is refused with "syntax"
    And the refusal's message matches "`Broken.ljos` does not parse"

  Scenario: A list copied from data into a `.ljos` file is Ljós's ListModel
    Given the file "data/contacts.json":
      """json
      [{"name": "Ada", "age": 36}]
      """
    When the agent calls the tool "document_new" with:
      """json
      {"doc": "People.ljos", "data": "data/contacts.json", "model": "list"}
      """
    Then the file "People.ljos" is:
      """qml
      import Ljos.Models

      ListModel {
          ListElement {
              name: "Ada"
              age: 36
          }
      }
      """

  Scenario: A `.ljos` file reading data names its file with `url`, not the `Qt` global
    Given the file "data/contacts.json":
      """json
      [{"name": "Ada"}]
      """
    When the agent calls the tool "document_new" with:
      """json
      {"doc": "Contacts.ljos", "data": "data/contacts.json"}
      """
    Then the file "Contacts.ljos" is:
      """qml
      import Ljos.Core
      import Ljos.Models

      JsonListModel {
          source: url("data/contacts.json")
      }
      """

  Scenario: A type placed in a `.ljos` document brings its Ljós module
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Badge.ljos", "parent": {"id": "badge"}, "text": "Row { spacing: 4 }"}
      """
    Then the file "Badge.ljos" contains "import Ljos.Layout"
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Badge.ljos", "parent": {"id": "badge"}, "text": "Button { text: \"Go\" }"}
      """
    Then the file "Badge.ljos" contains "import Ljos.Controls"
    And the file "Badge.ljos" does not contain "QtQuick"

  Scenario: A `.ljos` document is refused a Qt module Ljós takes the place of
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Badge.ljos", "parent": {"id": "badge"}, "text": "Item {}", "import": "QtQuick"}
      """
    Then the agent is refused with "invalid_argument"
    And the refusal's message matches "imports `Ljos.Ui` in place of Qt's `QtQuick`"
    And the file "Badge.ljos" does not contain "QtQuick"

  Scenario: A `.ljos` document is offered Ljós's modules to place from
    When the agent calls the tool "blocks_list" with:
      """json
      {"doc": "Badge.ljos", "search": "row"}
      """
    Then the answer's "/types" has 2 entries
    And the answer's "/types/0/module" is "Ljos.Layout"
    And the answer's "/types/0/imported" is false
    And the answer's "/types/0/types/0" is "Row"
    And the answer's "/types/1/module" is "Ljos.Controls"
    And the answer's "/types/1/types/0" is "DayOfWeekRow"

  Scenario: Items wrapped in a `.ljos` document are arranged by Ljós's Row
    Given the file "Card.ljos":
      """qml
      import Ljos.Ui

      Item {
          id: card
          Text { id: a; text: "One" }
          Text { id: b; text: "Two" }
      }
      """
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "wrap", "doc": "Card.ljos", "nodes": [{"id": "a"}, {"id": "b"}], "in": "Row"}
      """
    Then the file "Card.ljos" contains "import Ljos.Layout"
    And the file "Card.ljos" contains "Row {"
    And the file "Card.ljos" does not contain "QtQuick"

  @disk
  Scenario: A deck shows the `.ljos` screen of a name, not the `.qml` one it is read in place of
    Given the file "Badge.qml":
      """qml
      import QtQuick

      Rectangle {
          id: old
      }
      """
    And the studio tools are connected with the capabilities "inspect, fs"
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "dry_run": true}
      """
    Then the answer's "/manifest/slides" has 2 entries
    And the answer's "/manifest/slides/0/doc" is "Main.qml"
    And the answer's "/manifest/slides/1/doc" is "Badge.ljos"
    And the answer's "/manifest/left_out" has the entry:
      """json
      {"path": "Badge.qml", "why": "`Badge.ljos` is read in its place"}
      """

  @disk
  Scenario: A web export holds every `.ljos` file and imports Ljós's modules from ljos-web
    A site holds all of a project's code, a file no document uses as well
    (`Main.qml` here uses no `Badge`), so each file's modules must be on the
    web, whether or not the site is built; ljos-web has `Ljos.Ui`.
    Given the studio tools are connected with the capabilities "inspect, mutate, fs"
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "web", "dry_run": true, "build": false}
      """
    Then the answer's "/manifest/imports" is ["Ljos.Ui", "QtQuick"]
    And the answer's "/manifest/files" has the entry:
      """json
      {"path": "Badge.ljos", "bytes": 106}
      """
