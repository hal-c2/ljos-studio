# Sources:
#   docs/MCP.md (Starter sections; `blocks_list`, `node_insert`)
#   ljos-ui docs/adr/0003-blocks-and-shells.md (blocks, `# block` qmldir comments)
#   ljos-ui docs/DIALECT.md (`.ljos` files)

Feature: An agent builds a page from starter sections
  Studio carries six starter sections: a nav bar, a hero, features, pricing,
  testimonials and a footer. Each is an ordinary block of the module
  `Sections`, written in Ljós's dialect, that paints only with the theme's
  roles, so it follows the theme in light and dark. `blocks_list` offers the
  ones the project has not placed yet, marked `starter`. The first
  `node_insert` of one writes its file and its `# block` line into the
  project; from then on it is the project's own block, to edit like any
  other, and nothing is copied over it again.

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
      }
      """
    And the studio tools are connected

  Scenario: The starters are offered as blocks of `Sections`
    When the agent calls the tool "blocks_list" with:
      """json
      {"module": "Sections"}
      """
    Then the answer's "/blocks" has 6 entries
    And the answer's "/blocks/2/name" is "Hero"
    And the answer's "/blocks/2/starter" is true
    And the answer's "/blocks/2/category" is "Sections"
    And the answer's "/blocks/2/summary" is "A headline, the line under it and a call to action"
    And the answer's "/blocks/2/origin/kind" is "starter"
    And the answer's "/blocks/2/origin/file" is "Sections/Hero.ljos"

  Scenario: Placing a starter writes it into the project as its own block
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "page"}, "block": "Sections.Hero"}
      """
    Then the file "Sections/Hero.ljos" contains "import Ljos.Ui"
    And the file "Sections/qmldir" is:
      """text
      module Sections
      # block Hero 1.0 Hero.ljos Sections "A headline, the line under it and a call to action"
      """
    And the file "Page.ljos" contains "import Sections"
    And the file "Page.ljos" contains "Hero {"
    When the agent calls the tool "blocks_list" with:
      """json
      {"module": "Sections", "search": "hero"}
      """
    Then the answer's "/blocks" has 1 entry
    And the answer's "/blocks/0/origin/kind" is "qml"
    And the answer's "/blocks/0/starter" is absent

  Scenario: A starter placed twice is written once
    Given the agent has called the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "page"}, "block": "Sections.Hero"}
      """
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "page"}, "block": "Sections.Hero"}
      """
    Then the file "Sections/qmldir" is:
      """text
      module Sections
      # block Hero 1.0 Hero.ljos Sections "A headline, the line under it and a call to action"
      """

  Scenario: The project's own section of that name is what is placed
    Given the file "Sections/qmldir":
      """text
      module Sections
      # block Hero 1.0 Hero.ljos
      """
    And the file "Sections/Hero.ljos":
      """qml
      import Ljos.Ui

      Rectangle {
          id: mine
          property string kept: "ours"
      }
      """
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "page"}, "block": "Sections.Hero"}
      """
    Then the file "Sections/Hero.ljos" contains "kept: \"ours\""
    And the file "Page.ljos" contains "Hero {"
    When the agent calls the tool "blocks_list" with:
      """json
      {"module": "Sections"}
      """
    Then the answer's "/blocks" has 6 entries
    And the answer's "/blocks/2/name" is "Hero"
    And the answer's "/blocks/2/starter" is absent

  Scenario: A file of that name that no qmldir declares is not written over
    Given the file "Sections/Hero.ljos":
      """qml
      import Ljos.Ui

      Rectangle {
          id: draft
      }
      """
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "page"}, "block": "Sections.Hero"}
      """
    Then the agent is refused with "invalid_argument"
    And the refusal's "/details/kind" is "exists"
    And the file "Sections/Hero.ljos" contains "id: draft"
    And the file "Page.ljos" does not contain "Hero"

  Scenario: A `Sections` directory of another module is refused
    Given the file "Sections/qmldir":
      """text
      module Marketing
      """
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "page"}, "block": "Sections.Hero"}
      """
    Then the agent is refused with "invalid_argument"
    And the refusal's "/details/kind" is "starter_module"
    And the refusal's message matches "module `Marketing`"
    And the file "Sections/Hero.ljos" does not exist

  Scenario: A refused insert leaves no starter behind
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "nowhere"}, "block": "Sections.Hero"}
      """
    Then the agent is refused with "not_found"
    And the file "Sections/Hero.ljos" does not exist
    And the file "Sections/qmldir" does not exist

  Scenario: Undo takes back the insert, then the starter
    Given the agent has called the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "page"}, "block": "Sections.Hero"}
      """
    When the agent calls the tool "history" with:
      """json
      {"action": "undo"}
      """
    Then the file "Page.ljos" does not contain "Hero {"
    And the file "Sections/Hero.ljos" contains "import Ljos.Ui"
    When the agent calls the tool "history" with:
      """json
      {"action": "undo"}
      """
    Then the file "Sections/Hero.ljos" does not exist
    And the file "Sections/qmldir" does not exist

  Scenario: A dry run writes no starter
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "page"}, "block": "Sections.Hero", "dry_run": true}
      """
    Then the file "Sections/Hero.ljos" does not exist
    And the file "Sections/qmldir" does not exist
    And the file "Page.ljos" does not contain "Hero"

  # Each one paints with no colour of its own: a literal would stay the same
  # in light and dark. That each one loads where it is placed is
  # features/preview/starter_sections.feature, where a preview compiles it.
  Scenario Outline: The starter <name> loads and paints with the theme's roles
    When the agent calls the tool "node_insert" with:
      """json
      {"doc": "Page.ljos", "parent": {"id": "page"}, "block": "Sections.<name>"}
      """
    Then the file "Page.ljos" contains "<name> {"
    And the file "Sections/<name>.ljos" contains "Colors."
    And the file "Sections/<name>.ljos" does not contain "\"#"
    And the file "Sections/<name>.ljos" does not contain "import QtQuick"

    Examples:
      | name         |
      | Nav          |
      | Hero         |
      | Features     |
      | Pricing      |
      | Testimonials |
      | Footer       |
