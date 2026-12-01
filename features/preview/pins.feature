# Sources:
#   docs/MCP.md (review)
#   features/edit/review.feature (the same comments without a preview)

@preview
Feature: Pins are placed on the running preview
  A window draws each comment at its object, which only the running app
  knows the place of.

  Scenario: A pin's box is where the preview draws its object
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item {
          width: 200; height: 200

          Rectangle { id: tile; x: 20; y: 30; width: 60; height: 40; color: "red" }
      }
      """
    And the studio tools are connected with the capabilities "inspect, mutate, run"
    And the agent has called the tool "preview_open" with:
      """json
      {"doc": "Main.qml"}
      """
    And the agent has called the tool "review" with:
      """json
      {"action": "add", "doc": "Main.qml", "node": {"id": "tile"}, "text": "Use a token"}
      """
    When the agent calls the tool "review" with:
      """json
      {"action": "list", "doc": "Main.qml", "boxes": true}
      """
    Then the answer's "/comments/0/box" is {"x": 20.0, "y": 30.0, "width": 60.0, "height": 40.0}
