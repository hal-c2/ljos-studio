# Sources:
#   docs/MCP.md (#18 theme_set: DESIGN.md + tokens.css bridge)
#   features/theme.feature (the underlying token contract)
#   hal-c2/ljos-studio#41 (the folder the files go to, remembered per project)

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
    And the studio tools are connected with the capabilities "inspect, mutate, fs"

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

  Scenario: A token written as var() of another takes the value it points to, in each variant
    When the agent calls the tool "theme_set" with:
      """json
      {
        "doc": "app/Main.qml",
        "action": "import",
        "tokens_css": ":root { --brand: #6a1b9a; --color-accent: var(--brand); --gap: 20px; --spacing-md: var(--gap); } @media (prefers-color-scheme: dark) { :root { --brand: #9c4dc4; } }"
      }
      """
    Then the answer's "/imported" lists "Colors.accent, Spacing.md"
    And the file "theme.json" contains "\"#6a1b9a\""
    And the file "theme.json" contains "\"#9c4dc4\""
    And the file "theme.json" contains "\"md\": 20"
    And the file "theme.json" does not contain "var("

  Scenario: Tokens whose var()s point at each other are refused, naming them, and nothing is written
    When the agent calls the tool "theme_set" with:
      """json
      {
        "doc": "app/Main.qml",
        "action": "import",
        "tokens_css": ":root { --spacing-md: var(--a); --a: var(--b); --b: var(--a); }"
      }
      """
    Then the agent is refused with "invalid_argument"
    And the refusal's message matches "tokens.css: `--a` → `--b` → `--a` point at each other through var\(\)"
    And the file "theme.json" does not exist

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

  Scenario: The folder a call names is remembered for the project's next export and import
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export", "dir": "docs"}
      """
    Then the answer's "/files" is:
      """json
      ["docs/DESIGN.md", "docs/tokens.css"]
      """
    And the answer's "/dir" is "docs"
    And the file ".studio/design.json" contains "\"dir\":\"docs\""
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export"}
      """
    Then the answer's "/dir" is "docs"
    And the file "app/DESIGN.md" does not exist
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "import"}
      """
    Then the answer's "/files" is:
      """json
      ["docs/DESIGN.md", "docs/tokens.css"]
      """
    And the answer's "/dir" is "docs"
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export", "format": "dtcg"}
      """
    Then the answer's "/files" is:
      """json
      ["docs/theme.tokens.json"]
      """

  Scenario: Without a folder named or remembered the files are beside the theme, and the project's top is "."
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export", "dry_run": true}
      """
    Then the answer's "/dir" is "."
    And the file ".studio/design.json" does not exist
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export", "dir": "app", "dry_run": true}
      """
    Then the answer's "/dir" is "app"
    And the file ".studio/design.json" does not exist

  Scenario: A remembered folder no longer inside the project is forgotten, not refused
    Given the file ".studio/design.json":
      """json
      {"dir": "../escape"}
      """
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export"}
      """
    Then the answer's "/dir" is "."
    And nothing was written outside the project

  Scenario: A remembered folder that links out of the project is forgotten, not refused
    Given "docs" links to a directory outside the project that holds the file "keep.txt"
    And the file ".studio/design.json":
      """json
      {"dir": "docs"}
      """
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export"}
      """
    Then the answer's "/dir" is "."
    And the file "DESIGN.md" exists
    And nothing was written outside the project
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export", "dir": "docs"}
      """
    Then the agent is refused with "path_denied"
    And nothing was written outside the project

  Scenario: A dir outside the project is refused
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export", "dir": "../escape"}
      """
    Then the agent is refused with "path_denied"
    And nothing was written outside the project

  Scenario: File export and file import require fs while dry-run export and inline import stay under mutate
    Given the file "DESIGN.md":
      """markdown
      # Design System
      """
    And the file "tokens.css":
      """css
      :root { --spacing-lg: 28px; }
      """
    And the studio tools are connected with the capabilities "inspect, mutate"
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export"}
      """
    Then the agent is refused with "capability_denied"
    And the refusal's "/details/required" is "fs"
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "import"}
      """
    Then the agent is refused with "capability_denied"
    And the refusal's "/details/required" is "fs"
    And the file "theme.json" does not exist
    When the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export", "dry_run": true}
      """
    Then the answer's "/written" is false
    And the answer's "/design_md" contains "## 2. Color Palette & Roles"
    When the agent calls the tool "theme_set" with:
      """json
      {
        "doc": "app/Main.qml",
        "action": "import",
        "tokens_css": ":root { --spacing-lg: 28px; }"
      }
      """
    Then the answer's "/unchanged" is false
    And the answer's "/imported" lists "Spacing.lg"
    And the file "theme.json" contains "\"lg\": 28"

  Scenario: Combining dir with inline design_md or tokens_css is refused
    When the agent calls the tool "theme_set" with:
      """json
      {
        "doc": "app/Main.qml",
        "action": "import",
        "dir": "app",
        "tokens_css": ":root { --spacing-lg: 28px; }"
      }
      """
    Then the agent is refused with "invalid_argument"
    And the file "theme.json" does not exist
    When the agent calls the tool "theme_set" with:
      """json
      {
        "doc": "app/Main.qml",
        "action": "import",
        "dir": "app",
        "design_md": "# Design System\n"
      }
      """
    Then the agent is refused with "invalid_argument"
    And the file "theme.json" does not exist

  Scenario: Re-exporting DESIGN.md merges into existing prose and updates only token tables
    Given the file "app/theme.json":
      """json
      {
        "Colors": {
          "accent": { "light": "#6a1b9a", "dark": "#9c4dc4" }
        },
        "Spacing": { "md": 20 }
      }
      """
    And the agent has called the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export"}
      """
    When the file "app/DESIGN.md" is rewritten outside Studio:
      """text
      # Design System

      > Portable design contract exported by Ljós Studio from `app/theme.json`.
      > Machine-readable custom properties live in `tokens.css`.

      ## 1. Visual Theme & Atmosphere

      - **Source theme**: `app/theme.json` (2 overridden tokens)
      - **Seed hue**: `210` (`Colors.seedHue` / `--color-seed-hue`)

      Quiet editorial clarity with warm paper tones.

      ## 2. Color Palette & Roles

      | Token | CSS Variable | Light | Dark | Light High | Dark High | Source |
      | --- | --- | --- | --- | --- | --- | --- |
      | `Colors.accent` | `--color-accent` | `#6a1b9a` | `#9c4dc4` | `#52127a` | `#d896ff` | theme |

      ## 3. Typography Rules

      | Step | Size | Line Height | Weight | CSS Variables | Source |
      | --- | --- | --- | --- | --- | --- |
      | `body` | `14px` | `20px` | `400` | `--font-size-body`, `--line-height-body`, `--font-weight-body` | module |

      Use Inter for UI copy and JetBrains Mono for metrics.

      ## 4. Component Stylings

      ### Motion & Interaction Tokens

      | Token | CSS Variable | Value | Source |
      | --- | --- | --- | --- |
      | `Motion.enterSmallFrequent` | `--motion-enter-small-frequent` | `100ms` | module |

      Primary buttons use 8px corners and bold labels.

      ## 5. Layout Principles

      | Token | CSS Variable | Value | Source |
      | --- | --- | --- | --- |
      | `Spacing.md` | `--spacing-md` | `20px` | theme |

      12-column grid capped at 1200px.

      ## 6. Depth & Elevation

      | Role | Token | Light | Dark |
      | --- | --- | --- | --- |
      | Canvas | `Colors.canvas` | `#ffffff` | `#121212` |

      Dialogs sit above sticky toolbars.

      ## 7. Do's and Don'ts

      - Do keep copy under 65 characters per line.

      ## 8. Responsive Behavior

      Collapse navigation into a drawer on phone widths.

      ## 9. Agent Prompt Guide

      Reference Ljos.Design singletons instead of literal hex values.

      ## 10. Iconography

      Use 1.5px stroke icons sized at 16px and 20px.
      """
    And the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "token": "Spacing.md", "value": 24}
      """
    And the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "token": "Colors.accent", "variant": "light", "value": "#1b5e20"}
      """
    And the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "token": "Colors.accent", "variant": "dark", "value": "#2e7d32"}
      """
    And the agent calls the tool "theme_set" with:
      """json
      {"doc": "app/Main.qml", "action": "export"}
      """
    Then the answer's "/written" is true
    And the file "app/DESIGN.md" contains "Quiet editorial clarity with warm paper tones."
    And the file "app/DESIGN.md" contains "Use Inter for UI copy and JetBrains Mono for metrics."
    And the file "app/DESIGN.md" contains "Primary buttons use 8px corners and bold labels."
    And the file "app/DESIGN.md" contains "12-column grid capped at 1200px."
    And the file "app/DESIGN.md" contains "Dialogs sit above sticky toolbars."
    And the file "app/DESIGN.md" contains "- Do keep copy under 65 characters per line."
    And the file "app/DESIGN.md" contains "Collapse navigation into a drawer on phone widths."
    And the file "app/DESIGN.md" contains "Reference Ljos.Design singletons instead of literal hex values."
    And the file "app/DESIGN.md" contains "## 10. Iconography"
    And the file "app/DESIGN.md" contains "Use 1.5px stroke icons sized at 16px and 20px."
    And the file "app/DESIGN.md" contains "#1b5e20"
    And the file "app/DESIGN.md" contains "#2e7d32"
    And the file "app/DESIGN.md" contains "`24px`"
    And the file "app/DESIGN.md" does not contain "#6a1b9a"
