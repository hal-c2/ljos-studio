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

  # `compact` is what a section is told on a phone: the features that stand
  # side by side stack, one to a row, each the section's whole width. Told
  # against each other, so the theme's spacing may move without this.
  Scenario: A compact Features section lays its features out in one column
    Given the agent has called the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "page"}, "block": "Sections.Features"}
      """
    And the agent has called the tool "preview_open" with:
      """json
      {"doc": "Sections/Features.ljos", "size": {"width": 960, "height": 1200}}
      """
    When the agent calls the tool "node_arrange" with:
      """json
      {"action": "geometry", "doc": "Sections/Features.ljos", "nodes": [{"id": "first"}, {"id": "second"}, {"id": "third"}], "without_siblings": true}
      """
    Then the agent keeps the answer's "/boxes/0/window/x" as "left"
    And the agent keeps the answer's "/boxes/0/window/y" as "row"
    And the answer's "/boxes/1/window/y" is "$row"
    And the answer's "/boxes/2/window/y" is "$row"
    And the answer's "/boxes/1/window/x" is above $left
    When the agent calls the tool "property_set" with:
      """json
      {"doc": "Sections/Features.ljos", "node": {"id": "features"}, "name": "compact", "value": true}
      """
    And the agent calls the tool "node_arrange" with:
      """json
      {"action": "geometry", "doc": "Sections/Features.ljos", "nodes": [{"id": "first"}, {"id": "second"}, {"id": "third"}, {"id": "body"}], "without_siblings": true}
      """
    Then the agent keeps the answer's "/boxes/3/window/x" as "edge"
    And the agent keeps the answer's "/boxes/3/window/width" as "whole"
    And the answer's "/boxes/0/window/x" is "$edge"
    And the answer's "/boxes/1/window/x" is "$edge"
    And the answer's "/boxes/2/window/x" is "$edge"
    And the answer's "/boxes/0/window/width" is "$whole"
    And the agent keeps the answer's "/boxes/0/window/y" as "top"
    And the answer's "/boxes/1/window/y" is above $top
    And the agent keeps the answer's "/boxes/1/window/y" as "middle"
    And the answer's "/boxes/2/window/y" is above $middle
