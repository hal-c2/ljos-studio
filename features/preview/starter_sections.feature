# Sources:
#   docs/MCP.md (Starter sections; every edit reloads the preview)
#   features/edit/starter_sections.feature (what placing a starter writes)

@preview @native
Feature: A placed starter section loads in the preview
  A starter is written into the project the first time it is placed, and the
  preview then compiles it with the page. Whatever the compiler finds in it
  comes back as the insert's `warnings`, placed on the starter's own file, so
  a starter that names a type its file does not import is refused by no one
  and shown to whoever placed it. Each of the six loads with nothing to say.

  Background:
    Given the file "Main.qml":
      """qml
      import QtQuick
      Item {}
      """
    And the file "Page.ljos":
      """qml
      import Ljos.Ui
      import Ljos.Layout

      Column {
          id: page
          width: 960
      }
      """
    And the studio tools are connected with the capabilities "inspect, mutate, run"
    And the agent has called the tool "preview_open" with:
      """json
      {"doc": "Page.ljos"}
      """

  Scenario Outline: The starter <name> loads with nothing for the compiler to say
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "page"}, "block": "Sections.<name>"}
      """
    Then the file "Page.ljos" contains "<name> {"
    And the answer's "/warnings" is absent

    Examples:
      | name         |
      | Nav          |
      | Hero         |
      | Features     |
      | Pricing      |
      | Testimonials |
      | Footer       |
