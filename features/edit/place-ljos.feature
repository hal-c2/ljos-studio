# Sources:
#   ljos-ui docs/DIALECT.md §4.6 (Layout: one model; Box, Row, Column, Grid,
#   Flow and Pages in Ljos.Layout, and the one size rule)
#   docs/DOGFOOD.md (D1: a Layout or anchored parent says what a drag does)
#   docs/MCP.md (node_arrange)

Feature: The canvas tools place the children of Ljós's own layouts by Ljós's rules
  `Ljos.Layout`'s `Row`, `Column`, `Box` and `Grid` are one arrangement
  with one size rule: a child's `Layout.preferredWidth` if it sets one,
  else the `width` it sets, else its own; a child that fills takes what is
  left. So a drag never writes x or y there, a resize writes what the rule
  reads, and a size the arrangement fills is refused. `Pages` shows one
  child at a time at its own size, so its pages are neither moved nor
  resized by hand. Which `Row` a file means is what its imports say: the
  same name in a file that imports only `QtQuick` is Qt's positioner.

  Background:
    Given the file "Main.ljos":
      """qml
      import Ljos.Ui
      import Ljos.Layout

      Rectangle {
          id: root
          width: 400; height: 300

          Row {
              id: row
              Rectangle { id: sized; width: 20; height: 20 }
              Rectangle { id: asked; Layout.preferredWidth: 20; height: 20 }
              Rectangle { id: wide; Layout.fillWidth: true; height: 20 }
          }
          Box {
              id: box
              y: 100
              direction: Box.Column
              Rectangle { id: boxed; width: 30; height: 30 }
          }
          Pages {
              id: pages
              y: 200
              width: 100; height: 80
              currentIndex: 1
              Rectangle { id: first; color: "red" }
              Rectangle { id: second; color: "green" }
          }
      }
      """
    And the studio tools are connected

  Scenario: Resizing a child of a Ljós Row writes the width the Row reads
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "place", "doc": "Main.ljos", "places": [{"node": {"id": "sized"}, "width": 33}]}
      """
    Then the file "Main.ljos" contains "id: sized; width: 33; height: 20"
    And the file "Main.ljos" does not contain "Layout.preferredWidth: 33"

  Scenario: A child that asks for a preferred width is resized by it
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "place", "doc": "Main.ljos", "places": [{"node": {"id": "asked"}, "width": 33}]}
      """
    Then the file "Main.ljos" contains "id: asked; Layout.preferredWidth: 33; height: 20"
    And the file "Main.ljos" does not contain "width: 33;"

  Scenario: A size a Ljós Row fills is refused and writes nothing
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "place", "doc": "Main.ljos", "places": [{"node": {"id": "wide"}, "width": 33}]}
      """
    Then the agent is refused with "not_actionable"
    And the refusal's "/details/kind" is "arranged"
    And the file "Main.ljos" contains "id: wide; Layout.fillWidth: true; height: 20"

  Scenario: A child of a Box is placed by the Box, not by its x and y
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "place", "doc": "Main.ljos", "places": [{"node": {"id": "boxed"}, "x": 5, "y": 5}]}
      """
    Then the agent is refused with "not_actionable"
    And the refusal's "/details/kind" is "arranged"
    And the refusal's message matches "Box"
    And the file "Main.ljos" contains "id: boxed; width: 30; height: 30"

  Scenario Outline: A page of Pages is neither moved nor resized by hand
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "place", "doc": "Main.ljos", "places": [{"node": {"id": "second"}, <asked>}]}
      """
    Then the agent is refused with "not_actionable"
    And the refusal's "/details/kind" is "arranged"
    And the refusal's message matches "Pages"
    And the file "Main.ljos" does not contain "x: 5"
    And the file "Main.ljos" does not contain "width: 50"

    Examples:
      | asked                    |
      | "x": 5                   |
      | "width": 50              |

  Scenario: Anchoring a child of a Ljós Row points at its alignment
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "anchor", "doc": "Main.ljos", "nodes": [{"id": "sized"}], "sides": {"left": 0}, "target": "parent"}
      """
    Then the agent is refused with "not_actionable"
    And the refusal's "/details/kind" is "arranged"
    And the refusal's message matches "Layout.alignment"
    And the file "Main.ljos" does not contain "anchors"

  Scenario: A Row imported under a name is still Ljós's
    Given the file "Named.ljos":
      """qml
      import Ljos.Ui
      import Ljos.Layout as L

      Rectangle {
          id: root
          L.Row {
              Rectangle { id: wide; Layout.fillWidth: true; height: 20 }
          }
      }
      """
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "place", "doc": "Named.ljos", "places": [{"node": {"id": "wide"}, "width": 33}]}
      """
    Then the agent is refused with "not_actionable"
    And the refusal's "/details/kind" is "arranged"

  # Box and Pages are Ljos.Layout's alone, and its Arrangement is the base
  # they share: in a file without the import each is the project's own
  # type, and what it holds is placed by its own x and y.
  Scenario Outline: A project's own <type> places nothing
    Given the file "<type>.qml":
      """qml
      import QtQuick
      Item {}
      """
    And the file "Own.qml":
      """qml
      import QtQuick

      Rectangle {
          id: root
          <type> {
              Rectangle { id: inner; width: 20; height: 20 }
          }
      }
      """
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "place", "doc": "Own.qml", "places": [{"node": {"id": "inner"}, "x": 5, "width": 33}]}
      """
    Then the file "Own.qml" contains "x: 5"
    And the file "Own.qml" contains "width: 33"

    Examples:
      | type        |
      | Pages       |
      | Box         |
      | Arrangement |

  Scenario: Qt's Row in a file that imports only QtQuick stays a positioner
    Given the file "Qt.qml":
      """qml
      import QtQuick

      Rectangle {
          id: root
          Row {
              Rectangle { id: wide; Layout.fillWidth: true; height: 20 }
          }
      }
      """
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "place", "doc": "Qt.qml", "places": [{"node": {"id": "wide"}, "width": 33}]}
      """
    Then the file "Qt.qml" contains "width: 33"
