# Sources:
#   docs/DESIGN.md (section 6: the drag is drawn by Studio, one edit on drop)
#   docs/DOGFOOD.md (D1: direct manipulation)
#   features/edit/place.feature (distributing through `node_arrange`)

@ui @preview
Feature: The canvas measures and spaces objects
  Alt held over the canvas shows how far the selection is from the sibling
  under the pointer, or from the edges of what holds it. A drag snaps to the
  gap two siblings in line with it leave and shows both gaps. A selection of
  three or more is spaced evenly from the bar above the canvas. Nothing is
  measured while the pointer rests without Alt.

  Background:
    Given the file "Main.qml":
      """qml
      import QtQuick

      Rectangle {
          id: root
          width: 400; height: 300
          color: "white"

          Rectangle { id: a; x: 20; y: 20; width: 50; height: 50; color: "red" }
          Rectangle { id: b; x: 200; y: 20; width: 50; height: 50; color: "blue" }
          Rectangle { id: c; x: 100; y: 150; width: 40; height: 40; color: "green" }
      }
      """
    And Studio's window shows the project
    And the person has opened "Main.qml" in the documents list
    And the person has pressed "Ctrl+1"
    And the canvas has finished moving

  Scenario: Holding Alt over a sibling shows the distance in px
    Given the person has clicked the frame "Desktop" at 40, 40
    When the person holds Alt over the frame "Desktop" at 220, 40
    Then the canvas shows the distances "130"

  Scenario: A sibling off to the side and below shows both distances
    Given the person has clicked the frame "Desktop" at 40, 40
    When the person holds Alt over the frame "Desktop" at 120, 170
    Then the canvas shows the distances "30, 80"

  Scenario: Holding Alt over the background measures to the edges of the parent
    Given the person has clicked the frame "Desktop" at 40, 40
    When the person holds Alt over the frame "Desktop" at 350, 250
    Then the canvas shows the distances "20, 1210, 20, 730"

  Scenario: A pointer without Alt measures nothing
    Given the person has clicked the frame "Desktop" at 40, 40
    When the person moves the pointer over the frame "Desktop" at 220, 40
    Then the canvas shows no distances

  Scenario: The distances go when Alt is let go
    Given the person has clicked the frame "Desktop" at 40, 40
    And the person has held Alt over the frame "Desktop" at 220, 40
    When the person moves the pointer over the frame "Desktop" at 220, 40
    Then the canvas shows no distances

  Scenario: Dragging between two siblings snaps to an equal gap and shows both gaps
    Given the person has clicked the frame "Desktop" at 120, 170
    When the person presses in the frame "Desktop" at 120, 170 and holds it at 137, 45
    Then the canvas shows the gaps "45, 45"

  Scenario: The equal gap is what the drop writes, and the gaps go with the drag
    Given the person has clicked the frame "Desktop" at 120, 170
    When the person drags in the frame "Desktop" from 120, 170 to 137, 45
    Then the file "Main.qml" says "id: c; x: 115; y: 25;"
    And the canvas shows no gaps

  Scenario: Distribute horizontally
    Given an agent has called the tool "node_select" with:
      """json
      {"doc": "Main.qml", "nodes": [{"id": "a"}, {"id": "b"}, {"id": "c"}]}
      """
    When the person clicks the button "Align Even across"
    Then the file "Main.qml" says "id: c; x: 115; y: 150;"
    And the history lists "align"
