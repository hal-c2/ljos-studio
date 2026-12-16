# Sources:
#   docs/DESIGN.md (S4: tokens, shells and the self-reskin)
#   features/theme.feature (the same edits over MCP; the file text is the
#   oracle for both)
#   hal-c2/ljos-studio#41 (the folder DESIGN.md goes to, per project)

@ui
Feature: A person reads and sets tokens in Studio's window
  The tokens panel lists every role of `Ljos.Design`: a colour with a
  swatch for light and one for dark, any other role with its value, the
  theme file's where it has one and the module's where it does not.
  Setting one is the `theme_set` call an agent makes, so it writes the
  theme file beside the document shown, and what Ljós refuses is
  refused in the panel with Ljós's message.

  Background:
    Given the file "Main.qml":
      """qml
      import QtQuick
      import Ljos.Design

      Rectangle {
          color: Colors.accent
      }
      """
    And Studio's window shows the project
    And the person has opened "Main.qml" in the documents list

  Scenario: The panel shows the module's values while there is no theme
    Then the tokens panel shows "Colors.accent light: #007cb7"
    And the tokens panel shows "Colors.accent dark: #007cb7"
    And the tokens panel shows "Spacing.md: 16"

  Scenario: A token set writes the theme file and shows its value
    When the person sets "Spacing.md" to "20" in the tokens panel
    Then the file "theme.json" is:
      """json
      {
        "Spacing": {
          "md": 20
        }
      }
      """
    And the tokens panel shows "Spacing.md: 20"
    And the history lists "set Spacing.md"

  Scenario: A colour's light and dark are set apart
    When the person sets "Colors.accent light" to "#6a1b9a" in the tokens panel
    And the person sets "Colors.accent dark" to "#9c4dc4" in the tokens panel
    Then the file "theme.json" is:
      """json
      {
        "Colors": {
          "accent": { "light": "#6a1b9a", "dark": "#9c4dc4" }
        }
      }
      """
    And the tokens panel shows "Colors.accent light: #6a1b9a"
    And the tokens panel shows "Colors.accent dark: #9c4dc4"

  Scenario: A token Ljós refuses is refused in the panel with Ljós's message
    When the person sets "Colors.text light" to "#f0f0f0" in the tokens panel
    Then the tokens panel says "theme.json:\d+:\d+: Colors.text on canvas is 1.\d+:1 in light"
    And the file "theme.json" does not exist
    And the tokens panel shows "Colors.text light: #242729"

  Scenario: Undo takes the token back
    Given the person has set "Spacing.md" to "20" in the tokens panel
    When the person presses "Ctrl+Z"
    Then the file "theme.json" does not exist
    And the tokens panel shows "Spacing.md: 16"

  Scenario: The seed's hue is picked from its colours
    Given the person has opened the "Tokens tab"
    When the person clicks the button "Hue 120"
    Then the file "theme.json" says "120"

  Scenario: Exporting and re-importing DESIGN.md from the tokens panel
    Given the person has set "Spacing.md" to "20" in the tokens panel
    And the person has opened the "Tokens tab"
    When the person clicks the button "Export DESIGN.md"
    Then the file "DESIGN.md" exists
    And the file "tokens.css" exists
    And the file "tokens.css" says "--spacing-md: 20px;"
    And the tokens panel says "Exported DESIGN.md, tokens.css"
    When the person clicks the button "Import DESIGN.md"
    Then the tokens panel says "Tokens already match DESIGN.md"
    And the file "theme.json" is:
      """json
      {
        "Spacing": {
          "md": 20
        }
      }
      """

  Scenario: Importing edited tokens.css from the tokens panel updates tokens and reports unmapped entries
    Given the person has opened the "Tokens tab"
    When the file "tokens.css" is written outside Studio:
      """css
      :root {
        --spacing-md: 24px;
        --brand-font: "Inter", sans-serif;
      }
      """
    And the person clicks the button "Import DESIGN.md"
    Then the tokens panel shows "Spacing.md: 24"
    And the tokens panel says "1 unmapped: --brand-font"
    And the file "theme.json" says "24"

  Scenario: A corner role shows its radius and is set like the others
    Given the person has opened the "Tokens tab"
    Then the tokens panel shows "Shape.medium: 8"
    When the person sets "Shape.medium" to "10" in the tokens panel
    Then the file "theme.json" says "\"medium\": 10"

  Scenario: Exporting and re-importing Design Tokens from the tokens panel
    Given the person has set "Shape.medium" to "10" in the tokens panel
    And the person has opened the "Tokens tab"
    When the person clicks the button "Export Design Tokens"
    Then the file "theme.tokens.json" exists
    And the file "theme.tokens.json" says "\"medium\""
    And the file "DESIGN.md" does not exist
    And the tokens panel says "Exported theme.tokens.json"
    When the person clicks the button "Import Design Tokens"
    Then the tokens panel says "Tokens already match theme.tokens.json"
    And the history does not list "import DTCG tokens"

  Scenario: The folder DESIGN.md is exported to is typed once and remembered
    Given the person has opened the "Tokens tab"
    Then the tokens panel's folder is "."
    When the person types the folder "docs" in the tokens panel
    And the person clicks the button "Export DESIGN.md"
    Then the file "docs/DESIGN.md" exists
    And the file "docs/tokens.css" exists
    And the file "DESIGN.md" does not exist
    And the tokens panel says "Exported docs/DESIGN.md, docs/tokens.css"
    And the file ".studio/design.json" says "docs"
    When the person clicks the button "Export Design Tokens"
    Then the file "docs/theme.tokens.json" exists

  Scenario: The command palette exports DESIGN.md into the folder the project remembers
    Given the person has opened the "Tokens tab"
    And the person has typed the folder "docs" in the tokens panel
    And the person has clicked the button "Export Design Tokens"
    And the person has pressed "Ctrl+K"
    And the person has typed "export design" into the command palette
    When the person presses "Return"
    Then the file "docs/DESIGN.md" exists
    And the file "DESIGN.md" does not exist

  Scenario: A folder typed is kept when the panel looks the folder up again
    Given the file "app/theme.json":
      """json
      {}
      """
    And the file "app/Other.qml":
      """qml
      import QtQuick

      Rectangle {}
      """
    And the person has opened the "Tokens tab"
    And the person has typed the folder "docs" in the tokens panel
    When the person opens "app/Other.qml" in the documents list
    Then the tokens panel's folder is "docs"
    When the person clicks the button "Export DESIGN.md"
    Then the file "docs/DESIGN.md" exists

  Scenario: A folder the project remembers anew is not put back by the panel
    Given the person has opened the "Tokens tab"
    And the tokens panel's folder is "."
    When the file ".studio/design.json" is written outside Studio:
      """json
      {"dir": "docs"}
      """
    And the person clicks the button "Export Design Tokens"
    Then the file "docs/theme.tokens.json" exists
    And the file "theme.tokens.json" does not exist
    And the tokens panel's folder is "docs"

  Scenario: A folder cleared in the panel puts the files beside theme.json again
    Given the person has opened the "Tokens tab"
    And the person has typed the folder "docs" in the tokens panel
    And the person has clicked the button "Export DESIGN.md"
    When the person clears the folder in the tokens panel
    And the person clicks the button "Export Design Tokens"
    Then the file "theme.tokens.json" exists
    And the file "docs/theme.tokens.json" does not exist
    And the tokens panel's folder is "."

  Scenario: Exporting DESIGN.md from the command palette
    Given the person has pressed "Ctrl+K"
    And the person has typed "export design" into the command palette
    When the person presses "Return"
    Then the file "DESIGN.md" exists
    And the file "tokens.css" exists
