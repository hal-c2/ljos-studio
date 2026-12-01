# Sources:
#   features/ui/review.feature (the same comments in the Comments tab)
#   features/preview/pins.feature (where a pin's box comes from)

@ui @preview
Feature: Comments are pinned on the preview in the canvas
  A numbered pin sits on each commented object in the frame shown, so a
  person sees what is left and what an agent did without leaving the
  picture. Pressing one selects its object.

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
    And an agent has called the tool "review" with:
      """json
      {"action": "add", "doc": "Main.qml", "node": {"id": "badge"}, "text": "Too loud", "author": "Sam"}
      """
    And the person has opened "Main.qml" in the documents list

  Scenario: Pressing a pin selects its object
    When the person clicks the button "Open pin c1 on Rectangle badge: Too loud"
    Then the layers panel has "Rectangle badge" selected

  Scenario: A pin an agent resolves stays on its object, saying what was done
    When an agent calls the tool "review" with:
      """json
      {"action": "resolve", "comment": "c1", "text": "Muted the red", "author": "agent"}
      """
    Then the window has a button "Resolved pin c1 on Rectangle badge: Too loud (agent: Muted the red)"
    And the window has no button "Open pin c1 on Rectangle badge: Too loud"

  Scenario: A deleted pin leaves the canvas
    Then the window has a button "Open pin c1 on Rectangle badge: Too loud"
    When an agent calls the tool "review" with:
      """json
      {"action": "delete", "comment": "c1"}
      """
    Then the window has no button "Open pin c1 on Rectangle badge: Too loud"

  Scenario: A window with pins does no work at rest
    Then the window has a button "Open pin c1 on Rectangle badge: Too loud"
    When nobody touches the window for 2 seconds
    Then Studio's window ran no frames
