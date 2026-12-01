# Sources:
#   docs/MCP.md (#18 theme_set: DESIGN.md + tokens.css bridge)
#   features/theme.feature (the underlying token contract)

Feature: Export and import DESIGN.md and tokens.css
  `theme_set` with `action: "export"` writes a nine-section `DESIGN.md`
  contract (populated from the active `Ljos.Design` tokens with headed
  stubs for non-token guidance) beside `tokens.css` custom properties
  (light, dark and high-contrast variants). `theme_set` with
  `action: "import"` loads `DESIGN.md` and/or `tokens.css` back into
  `theme.json` losslessly for every role that maps, reports everything
  it could not map, refuses any theme Ljós refuses, and changes nothing
  when an unmodified export is imported again.

  Background:
    Given the file "app/Main.qml":
      """qml
      import QtQuick
      import Ljos.Design

      Rectangle {
          color: Colors.accent
      }
      """
    And the studio tools are connected

  Scenario: Exporting writes a nine-section DESIGN.md and tokens.css
    Given the file "app/theme.json":
      """json
      {
        "Colors": {
          "seedHue": 220,
          "accent": { "light": "#6a1b9a", "dark": "#9c4dc4" },
          "scrim": "#80000000"
        },
        "Spacing": { "md": 20 },
        "Typography": { "bodySize": 15 },
        "Motion": { "enterSmallFrequent": 120 }
      }
      """
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export"}
      """
    Then the answer's "/written" is true
    And the answer's "/files" is:
      """json
      ["app/DESIGN.md", "app/tokens.css"]
      """
    And the file "app/DESIGN.md" contains "## 1. Visual Theme & Atmosphere"
    And the file "app/DESIGN.md" contains "## 2. Color Palette & Roles"
    And the file "app/DESIGN.md" contains "## 3. Typography Rules"
    And the file "app/DESIGN.md" contains "## 4. Component Stylings"
    And the file "app/DESIGN.md" contains "## 5. Layout Principles"
    And the file "app/DESIGN.md" contains "## 6. Depth & Elevation"
    And the file "app/DESIGN.md" contains "## 7. Do's and Don'ts"
    And the file "app/DESIGN.md" contains "## 8. Responsive Behavior"
    And the file "app/DESIGN.md" contains "## 9. Agent Prompt Guide"
    And the file "app/DESIGN.md" contains "#6a1b9a"
    And the file "app/tokens.css" contains "--color-seed-hue: 220;"
    And the file "app/tokens.css" contains "--color-accent: #6a1b9a;"
    And the file "app/tokens.css" contains "--color-scrim: #00000080;"
    And the file "app/tokens.css" contains "@media (prefers-color-scheme: dark)"
    And the file "app/tokens.css" contains "--color-accent: #9c4dc4;"
    And the file "app/tokens.css" contains "--spacing-md: 20px;"
    And the file "app/tokens.css" contains "--font-size-body: 15px;"
    And the file "app/tokens.css" contains "--motion-enter-small-frequent: 120ms;"

  Scenario: Dry-run export returns the documents without writing files
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export", "dry_run": true}
      """
    Then the answer's "/written" is false
    And the answer's "/design_md" contains "## 1. Visual Theme & Atmosphere"
    And the answer's "/tokens_css" contains ":root {"
    And the file "DESIGN.md" does not exist
    And the file "tokens.css" does not exist

  Scenario: Re-importing an unmodified export changes nothing
    Given the file "app/theme.json":
      """json
      {
        "Colors": {
          "seedHue": 220,
          "accent": { "light": "#6a1b9a", "dark": "#9c4dc4" }
        },
        "Spacing": { "md": 20 }
      }
      """
    And the agent has called the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export"}
      """
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "import"}
      """
    Then the answer's "/unchanged" is true
    And the answer's "/changes" has 0 entries
    And the answer's "/history" is absent
    And the answer's "/unmapped" has 0 entries
    And the history has 0 entries
    And the file "app/theme.json" is:
      """json
      {
        "Colors": {
          "seedHue": 220,
          "accent": { "light": "#6a1b9a", "dark": "#9c4dc4" }
        },
        "Spacing": { "md": 20 }
      }
      """

  Scenario: Re-importing a default export leaves a project without theme.json clean
    Given the agent has called the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export"}
      """
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "import"}
      """
    Then the answer's "/unchanged" is true
    And the answer's "/unmapped" has 0 entries
    And the file "theme.json" does not exist
    And the history has 0 entries

  Scenario: Importing tokens.css and DESIGN.md maps tokens in one undoable step and reports what did not map
    Given the file "DESIGN.md":
      """markdown
      # Design System

      ## 3. Typography Rules
      - Font family: Inter, sans-serif

      ## 7. Do's and Don'ts
      - Keep generous breathing room around forms.
      """
    And the file "tokens.css":
      """css
      :root {
        --color-accent: #6a1b9a;
        --color-scrim: #00000080;
        --spacing-md: 20px;
        --font-size-body: 15px;
        --motion-enter-small-frequent: 120ms;
        --brand-font-family: "Inter", sans-serif;
      }

      @media (prefers-color-scheme: dark) {
        :root {
          --color-accent: #9c4dc4;
        }
      }
      """
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "import"}
      """
    Then the answer's "/unchanged" is false
    And the answer's "/history" is 1
    And the answer's "/imported" lists "Colors.accent, Colors.scrim, Motion.enterSmallFrequent, Spacing.md, Typography.bodySize"
    And the answer's "/unmapped" has 3 entries
    And the file "theme.json" contains "\"#6a1b9a\""
    And the file "theme.json" contains "\"#9c4dc4\""
    And the file "theme.json" contains "\"#80000000\""
    And the file "theme.json" contains "\"md\": 20"
    And the history has 1 entry
    When the agent calls the tool "history" with:
      """json
      {"action": "undo"}
      """
    Then the file "theme.json" does not exist

  Scenario: Importing inline tokens.css works without writing files first
    When the agent calls the tool "theme_set" with:
      """json
      {
        "doc": "app/Main.qml",
        "action": "import",
        "tokens_css": ":root { --spacing-lg: 28px; --custom-shadow: 0 4px 12px black; }"
      }
      """
    Then the answer's "/unchanged" is false
    And the answer's "/imported" lists "Spacing.lg"
    And the answer's "/unmapped" has 1 entry
    And the file "theme.json" contains "\"lg\": 28"

  Scenario: Importing a colour pair that fails contrast is refused and writes nothing
    When the agent calls the tool "theme_set" with:
      """json
      {
        "doc": "app/Main.qml",
        "action": "import",
        "tokens_css": ":root { --color-text: #f0f0f0; }"
      }
      """
    Then the agent is refused with "invalid_argument"
    And the refusal's message matches "theme.json:\d+:\d+: Colors.text on canvas is 1.\d+:1 in light"
    And the file "theme.json" does not exist

  Scenario: A dir outside the project is refused
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export", "dir": "../escape"}
      """
    Then the agent is refused with "path_denied"
    And nothing was written outside the project
