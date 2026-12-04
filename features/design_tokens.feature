# Sources:
#   docs/MCP.md (#18 theme_set: Design Tokens JSON)
#   features/theme.feature (the underlying token contract)
#   features/design_md.feature (the DESIGN.md bridge this one sits beside)
#   ljos-ui features/design/theme.feature (shape roles; what a theme may say)

Feature: Shape roles, and themes traded with design tools as Design Tokens
  `Ljos.Design` has corner roles beside its spacing: `Shape.small`,
  `Shape.medium`, `Shape.large` and `Shape.full`, in pixels, read and set
  like every other role. `theme_set` with `format: "dtcg"` trades the theme
  with design tools in the Design Tokens Community Group's JSON format:
  `action: "export"` writes `theme.tokens.json` and `action: "import"`
  reads it (or `tokens_json` given inline) back. Ljós's own adapter reads
  and writes the format, so a file Ljós cannot read is refused with Ljós's
  message. An import sets the roles the file gives in one undoable step and
  keeps every other role, and an unmodified export imported again changes
  nothing.

  Background:
    Given the file "app/Main.qml":
      """qml
      import QtQuick
      import Ljos.Design

      Rectangle {
          radius: Shape.medium
          color: Colors.accent
      }
      """
    And the studio tools are connected with the capabilities "inspect, mutate, fs"

  Rule: Shape roles are corners in pixels

    Scenario: A shape role reads the module's radius
      When the agent calls the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "token": "Shape"}
        """
      Then the answer's "/tokens" has 4 entries
      And the answer's "/tokens/0/token" is "Shape.small"
      And the answer's "/tokens/0/kind" is "int"
      And the answer's "/tokens/0/module" is 4
      And the answer's "/tokens/1/module" is 8
      And the answer's "/tokens/2/module" is 12
      And the answer's "/tokens/3/token" is "Shape.full"

    Scenario: A shape role is set in the theme file
      When the agent calls the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "token": "Shape.medium", "value": 10}
        """
      Then the file "theme.json" is:
        """json
        {
          "Shape": {
            "medium": 10
          }
        }
        """

    Scenario: DESIGN.md and tokens.css carry the corners as radii
      Given the file "app/theme.json":
        """json
        { "Shape": { "large": 16 } }
        """
      When the agent calls the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "export"}
        """
      Then the file "app/tokens.css" contains "--radius-large: 16px;"
      And the file "app/tokens.css" contains "--radius-small: 4px;"
      And the file "app/DESIGN.md" contains "### Shape Tokens"
      And the file "app/DESIGN.md" contains "`--radius-large`"

  Rule: Design Tokens JSON goes out and comes back

    Scenario: Exporting writes theme.tokens.json
      Given the file "app/theme.json":
        """json
        {
          "Colors": { "accent": { "light": "#6a1b9a", "dark": "#9c4dc4" } },
          "Spacing": { "md": 20 },
          "Shape": { "medium": 10 }
        }
        """
      When the agent calls the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "export", "format": "dtcg"}
        """
      Then the answer's "/written" is true
      And the answer's "/files" is:
        """json
        ["app/theme.tokens.json"]
        """
      And the file "app/theme.tokens.json" contains "\"$type\": \"dimension\""
      And the file "app/theme.tokens.json" contains "\"medium\""
      And the file "app/theme.tokens.json" contains "\"$type\": \"color\""
      And the file "DESIGN.md" does not exist
      And the file "app/DESIGN.md" does not exist

    Scenario: A dry run answers the tokens and writes nothing
      Given the file "app/theme.json":
        """json
        { "Shape": { "large": 20 } }
        """
      When the agent calls the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "export", "format": "dtcg", "dry_run": true}
        """
      Then the answer's "/written" is false
      And the answer's "/tokens_json" contains "Shape"
      And the file "app/theme.tokens.json" does not exist

    Scenario: Re-importing an unmodified export changes nothing
      Given the file "app/theme.json":
        """json
        {
          "Spacing": { "md": 20 },
          "Shape": { "medium": 10 }
        }
        """
      And the agent has called the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "export", "format": "dtcg"}
        """
      When the agent calls the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "import", "format": "dtcg"}
        """
      Then the answer's "/unchanged" is true
      And the answer's "/history" is absent
      And the history has 0 entries
      And the file "app/theme.json" is:
        """json
        {
          "Spacing": { "md": 20 },
          "Shape": { "medium": 10 }
        }
        """

    Scenario: Inline tokens set the roles they give in one undoable step and keep the rest
      Given the file "app/theme.json":
        """json
        { "Spacing": { "md": 20 } }
        """
      When the agent calls the tool "theme_set" with:
        """json
        {
          "doc": "app/Main.qml",
          "action": "import",
          "tokens_json": "{\"Shape\": {\"large\": {\"$type\": \"dimension\", \"$value\": {\"value\": 16, \"unit\": \"px\"}}}}"
        }
        """
      Then the answer's "/unchanged" is false
      And the answer's "/imported" lists "Shape.large"
      And the history has 1 entry
      And the file "app/theme.json" contains "\"md\": 20"
      And the file "app/theme.json" contains "\"large\": 16"
      When the agent calls the tool "history" with:
        """json
        {"action": "undo"}
        """
      Then the file "app/theme.json" is:
        """json
        { "Spacing": { "md": 20 } }
        """

    Scenario: A unit a theme does not take is refused with Ljós's message
      When the agent calls the tool "theme_set" with:
        """json
        {
          "doc": "app/Main.qml",
          "action": "import",
          "tokens_json": "{\"Spacing\": {\"md\": {\"$type\": \"dimension\", \"$value\": \"1.25rem\"}}}"
        }
        """
      Then the agent is refused with "invalid_argument"
      And the refusal's message matches "theme.tokens.json:\d+:\d+: .*rem. is not a unit a theme takes"
      And the file "theme.json" does not exist

    Scenario: A role goes back to the module through theme_set, not through the file
      # Design Tokens have no null: a design tool never writes one, so a
      # null `$value` is refused like any value Ljós cannot read, and a role
      # the file leaves out is kept. `value: null` on theme_set resets it.
      Given the file "app/theme.json":
        """json
        { "Spacing": { "md": 20 } }
        """
      When the agent calls the tool "theme_set" with:
        """json
        {
          "doc": "app/Main.qml",
          "action": "import",
          "tokens_json": "{\"Spacing\": {\"md\": {\"$type\": \"dimension\", \"$value\": null}}}"
        }
        """
      Then the agent is refused with "invalid_argument"
      And the refusal's message matches "theme.tokens.json:\d+:\d+: "
      And the file "app/theme.json" contains "\"md\": 20"
      When the agent calls the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "token": "Spacing.md", "value": null}
        """
      Then the file "app/theme.json" does not contain "\"md\""

    Scenario: A role Ljos.Design does not have is refused with its name
      When the agent calls the tool "theme_set" with:
        """json
        {
          "doc": "app/Main.qml",
          "action": "import",
          "tokens_json": "{\"Colors\": {\"acent\": {\"$type\": \"color\", \"$value\": \"#6a1b9a\"}}}"
        }
        """
      Then the agent is refused with "invalid_argument"
      And the refusal's message matches "theme.tokens.json:\d+:\d+: Colors has no role .acent."
      And the file "theme.json" does not exist

    Scenario: DESIGN.md goes out as Design Tokens and back without losing a role
      Given the file "app/theme.json":
        """json
        {
          "Colors": { "accent": { "light": "#6a1b9a", "dark": "#9c4dc4" } },
          "Spacing": { "md": 20 },
          "Shape": { "large": 16 },
          "Typography": { "bodySize": 15 },
          "Motion": { "enterSmallFrequent": 120 }
        }
        """
      And the agent has called the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "export"}
        """
      And the agent has called the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "import"}
        """
      And the agent has called the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "export", "format": "dtcg"}
        """
      When the agent calls the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "import", "format": "dtcg"}
        """
      Then the answer's "/unchanged" is true
      And the history has 0 entries
      And the file "app/theme.json" is:
        """json
        {
          "Colors": { "accent": { "light": "#6a1b9a", "dark": "#9c4dc4" } },
          "Spacing": { "md": 20 },
          "Shape": { "large": 16 },
          "Typography": { "bodySize": 15 },
          "Motion": { "enterSmallFrequent": 120 }
        }
        """

    Scenario: Importing a file that is not there is said so
      When the agent calls the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "import", "format": "dtcg"}
        """
      Then the agent is refused with "not_found"
      And the file "theme.json" does not exist

    Scenario: File export and import need fs while a dry run and inline tokens stay under mutate
      Given the studio tools are connected with the capabilities "inspect, mutate"
      When the agent calls the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "export", "format": "dtcg"}
        """
      Then the agent is refused with "capability_denied"
      And the refusal's "/details/required" is "fs"
      When the agent calls the tool "theme_set" with:
        """json
        {"doc": "app/Main.qml", "action": "export", "format": "dtcg", "dry_run": true}
        """
      Then the answer's "/written" is false
      When the agent calls the tool "theme_set" with:
        """json
        {
          "doc": "app/Main.qml",
          "action": "import",
          "tokens_json": "{\"Spacing\": {\"lg\": {\"$type\": \"dimension\", \"$value\": \"28px\"}}}"
        }
        """
      Then the answer's "/imported" lists "Spacing.lg"
      And the file "theme.json" contains "\"lg\": 28"

  Rule: Arguments that belong to the other format are refused

    Scenario Outline: <case> is refused and writes nothing
      When the agent calls the tool "theme_set" with:
        """json
        <args>
        """
      Then the agent is refused with "invalid_argument"
      And the refusal's message matches "<says>"
      And the file "theme.json" does not exist

      Examples:
        | case                              | args                                                                                         | says                              |
        | tokens_json with format design_md | {"doc": "app/Main.qml", "action": "import", "format": "design_md", "tokens_json": "{}"}      | `tokens_json` goes with           |
        | tokens_css with format dtcg       | {"doc": "app/Main.qml", "action": "import", "format": "dtcg", "tokens_css": ":root {}"}      | go with `format: "design_md"`     |
        | tokens_json with a dir            | {"doc": "app/Main.qml", "action": "import", "dir": "app", "tokens_json": "{}"}               | dir                               |
        | format without an action          | {"doc": "app/Main.qml", "format": "dtcg"}                                                    | go with `action`                  |
