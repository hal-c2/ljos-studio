# Sources:
#   features/edit/starter_sections.feature (what placing a starter writes)
#   docs/MCP.md (Starter sections)

@ui
Feature: A person starts a page from starter sections in the palette
  The palette offers Studio's starter sections beside the project's own
  blocks, under the category "Sections". Placing one writes it into the
  project, where it is then one of the project's blocks.

  Background:
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item {
          id: root
      }
      """
    And the file "Page.ljos":
      """qml
      import Ljos.Ui
      import Ljos.Layout

      Column {
          id: page
      }
      """
    And Studio's window shows the project

  Scenario: The palette offers the starters
    Given the person has opened "Page.ljos" in the documents list
    When the person searches the palette for "pri"
    Then the palette offers "Pricing"

  Scenario: A placed starter is a file of the project
    Given the person has opened "Page.ljos" in the documents list
    When the person places "Hero" from the palette
    Then the file "Page.ljos" says "Hero {"
    And the file "Sections/Hero.ljos" says "import Ljos.Ui"
    And the file "Sections/qmldir" says "# block Hero 1.0 Hero.ljos Sections"
