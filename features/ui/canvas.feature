# Sources:
#   docs/DESIGN.md (S3: canvas of frames; selection sync; idle 0 %)
#   features/preview/preview.feature (the preview the canvas shows)

@ui
Feature: The canvas shows the document running on a target
  The canvas is a frame per target with the preview's picture in it, the
  same preview `preview_open` starts for an agent. Clicking an object in
  the frame selects it everywhere: in the layers panel, the inspector and
  the code view. A window nobody touches does no work.

  Background:
    Given the file "Main.qml":
      """qml
      import QtQuick

      Rectangle {
          id: root
          width: 400; height: 300
          color: "white"

          Rectangle {
              id: badge
              x: 20; y: 20; width: 100; height: 60
              color: "red"
          }
      }
      """
    And Studio's window shows the project

  @preview
  Scenario: Opening a document shows it in a frame for the desktop
    When the person opens "Main.qml" in the documents list
    Then the canvas has a frame "Desktop" of 1280 by 800
    And the frame "Desktop" shows a picture of the preview

  @preview
  Scenario: Choosing a target lays the frame out for it
    Given the person has opened "Main.qml" in the documents list
    When the person chooses the target "Phone"
    Then the canvas has a frame "Phone" of 390 by 844

  # The size is not a new generation of the files, and a picture was fetched
  # once per generation: the old size's stayed, squeezed into the new frame.
  @preview
  Scenario: Choosing a target draws the picture at the target's size
    Given the person has opened "Main.qml" in the documents list
    And the person has looked at the frame "Desktop"
    When the person chooses the target "Phone"
    Then the frame "Phone" has drawn a different picture since

  # An agent's preview at a size no target has: the frame was labelled for
  # it, but stayed white while `preview_screenshot` drew the document.
  @preview
  Scenario: A preview an agent opened at a size of its own is drawn in its frame
    Given the file "Card.ljos":
      """qml
      import Ljos.Ui

      Rectangle {
          width: 240
          height: 120
          fill: palette.highlight

          Text {
              anchors.centerIn: parent
              text: "HH"
              color: palette.highlightedText
          }
      }
      """
    And an agent that may run the preview has called the tool "preview_open" with:
      """json
      {"doc": "Card.ljos", "size": {"width": 240, "height": 120}}
      """
    When the person opens "Card.ljos" in the documents list
    Then the canvas has a frame "Custom" of 240 by 120
    And the frame "Custom"'s picture is "#0066ff" at 10, 10

  @preview
  Scenario: Clicking an object in the frame selects it everywhere
    Given the person has opened "Main.qml" in the documents list
    When the person clicks the frame "Desktop" at 40, 40
    Then the layers panel has "Rectangle badge" selected
    And the inspector shows "color" as "\"red\""

  @preview
  Scenario: An edit in the inspector shows in the frame
    Given the person has opened "Main.qml" in the documents list
    And the person has selected "Rectangle badge" in the layers panel
    When the person sets "color" to "\"blue\"" in the inspector
    Then the frame "Desktop" shows the preview's generation 2

  Scenario: A window nobody touches does no work
    Given the person has opened "Main.qml" in the documents list
    When nobody touches the window for 2 seconds
    Then Studio's window ran no frames
