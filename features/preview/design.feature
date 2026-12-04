# Sources:
#   docs/MCP.md (preview_events' `audit`, export's `design`)
#   ljos-ui docs/design/ (the rules `ljos_design::RULES` names, run by the
#   app's `app_audit`)
#   $S/leads/STUDIO-GAPS.md section 3 (design lints and the runtime audit)

@preview @native
Feature: Ljós's design audit finds what a design gets wrong, where it is written
  A design can run and still be wrong: a button too small to hit, text too
  faint to read in the dark. Ljós checks those in the running app, with the
  rules its docs give, in every look the app has. Studio asks it when asked,
  never by itself, and lists what it found with the preview's other
  problems, each on the object written there, with what to write instead.
  The next reload forgets them: what was edited may have mended them, and
  the person or the agent checks again. A web export checks before it
  writes, and stops at an error unless the project says it ships anyway.

  Background:
    Given the file "Main.qml":
      """qml
      import QtQuick

      Rectangle {
          id: root
          width: 240; height: 160
          color: "#ffffff"

          MouseArea {
              id: close
              x: 8; y: 8
              width: 12; height: 12
              Accessible.role: Accessible.Button
              Accessible.name: "Close"
              activeFocusOnTab: true
          }

          Text {
              id: faint
              x: 8; y: 60
              text: "Read me if you can"
              color: "#d0d0d0"
          }
      }
      """
    And the studio tools are connected with the capabilities "inspect, mutate, run, fs"
    And the agent has called the tool "preview_open" with:
      """json
      {"doc": "Main.qml"}
      """
    And the agent has called the tool "node_inspect" with:
      """json
      {"doc": "Main.qml", "node": {"id": "close"}}
      """
    And the agent keeps the answer's "/node" as "close"
    And the agent has called the tool "node_inspect" with:
      """json
      {"doc": "Main.qml", "node": {"id": "faint"}}
      """
    And the agent keeps the answer's "/node" as "faint"

  Scenario: Nothing is audited until it is asked for
    When the agent calls the tool "preview_events" with:
      """json
      {}
      """
    Then the answer's "/audit" is absent
    And the answer's "/problems" is absent

  Scenario: A target too small to hit is a problem on the object written there
    When the agent calls the tool "preview_events" with:
      """json
      {"audit": "current"}
      """
    Then the answer's "/audit/matrix" is "current"
    And the answer's "/problems" has an entry with:
      """json
      {"code": "a11y-target-size", "severity": "error", "file": "Main.qml", "line": 8, "node": "$close"}
      """

  Scenario: Text too faint to read is a problem on its Text
    When the agent calls the tool "preview_events" with:
      """json
      {"audit": "current"}
      """
    Then the answer's "/problems" has an entry with:
      """json
      {"code": "color-text-contrast", "severity": "error", "file": "Main.qml", "line": 17, "node": "$faint"}
      """

  Scenario: A finding says what to write instead
    When the agent calls the tool "preview_events" with:
      """json
      {"audit": "current"}
      """
    Then the answer's "/audit/errors" is above 1
    And the answer's "/problems/0/code" contains "-"
    And the answer's "/problems/0/fix" contains " "
    And the answer's "/problems/1/fix" contains " "

  Scenario: Every look is checked when the full matrix is asked for
    When the agent calls the tool "preview_events" with:
      """json
      {"audit": "full"}
      """
    Then the answer's "/audit/matrix" is "full"
    And the answer's "/problems" has an entry with:
      """json
      {"code": "color-text-contrast", "node": "$faint"}
      """

  Scenario: The findings stay listed until the next reload
    Given the agent has called the tool "preview_events" with:
      """json
      {"audit": "current"}
      """
    When the agent calls the tool "preview_events" with:
      """json
      {}
      """
    Then the answer's "/problems" has an entry with:
      """json
      {"code": "a11y-target-size", "node": "$close"}
      """
    When the agent calls the tool "binding_set" with:
      """json
      {"doc": "Main.qml", "node": {"id": "close"}, "name": "width", "value": "48"}
      """
    And the agent calls the tool "preview_events" with:
      """json
      {}
      """
    Then the answer's "/problems" is absent

  Scenario: Mended, the next audit no longer finds it
    Given the agent has called the tool "binding_set" with:
      """json
      {"doc": "Main.qml", "node": {"id": "close"}, "name": "width", "value": "48"}
      """
    And the agent has called the tool "binding_set" with:
      """json
      {"doc": "Main.qml", "node": {"id": "close"}, "name": "height", "value": "48"}
      """
    When the agent calls the tool "preview_events" with:
      """json
      {"audit": "current"}
      """
    Then the answer's "/problems" has an entry with:
      """json
      {"code": "color-text-contrast", "node": "$faint"}
      """
    And the answer's "/audit/errors" is 1

  Scenario: An empty matrix is refused
    When the agent calls the tool "preview_events" with:
      """json
      {"audit": " "}
      """
    Then the agent is refused with "invalid_argument"

  @disk
  Scenario: A web export stops at the audit's errors and lists them
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "web"}
      """
    Then the agent is refused with "not_actionable"
    And the refusal's "/details/kind" is "design_errors"
    And the refusal's "/details/design/gate" is "block"
    And the refusal's "/details/design/matrix" is "full"
    And the refusal's "/details/design/findings" has an entry with:
      """json
      {"code": "a11y-target-size", "file": "Main.qml", "line": 8}
      """
    And the refusal's message matches "design audit found \d+ errors in `Main.qml`"
    And the refusal's message matches "\"audit\": \"warn\""

  @disk
  Scenario: A dry run says what the export would stop at
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "web", "dry_run": true}
      """
    Then the agent is refused with "not_actionable"
    And the refusal's "/details/kind" is "design_errors"

  @disk
  Scenario: A project that ships anyway says so in its page, and is told what was found
    Given the file "ljos-page.json":
      """json
      {"title": "Main", "audit": "warn"}
      """
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "web"}
      """
    Then the answer's "/written" is true
    And the answer's "/design/checked" is true
    And the answer's "/design/gate" is "warn"
    And the answer's "/design/findings" has an entry with:
      """json
      {"code": "a11y-target-size", "severity": "error"}
      """
    And the answer's "/manifest/page" is {"title": "Main"}

  @disk
  Scenario: A page written by the export keeps the project's gate
    Given the file "ljos-page.json":
      """json
      {"audit": "warn"}
      """
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "web", "page": {"title": "Main"}}
      """
    Then the answer's "/written" is true
    And the file "ljos-page.json" contains "\"audit\": \"warn\""
    And the file "ljos-page.json" contains "\"title\": \"Main\""

  @disk
  Scenario: Warnings and hints never stop an export
    Given the agent has called the tool "binding_set" with:
      """json
      {"doc": "Main.qml", "node": {"id": "close"}, "name": "width", "value": "48"}
      """
    And the agent has called the tool "binding_set" with:
      """json
      {"doc": "Main.qml", "node": {"id": "close"}, "name": "height", "value": "48"}
      """
    And the agent has called the tool "binding_set" with:
      """json
      {"doc": "Main.qml", "node": {"id": "faint"}, "name": "color", "value": "\"#202020\""}
      """
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "web"}
      """
    Then the answer's "/written" is true
    And the answer's "/design/errors" is 0

  # A link to the entry leads to the same file: its preview is the entry's,
  # and the export is checked by it.
  @disk
  Scenario: A preview opened through a link to the entry checks the export
    Given the link "Link.qml" leads to "Main.qml"
    And the agent has called the tool "preview_open" with:
      """json
      {"doc": "Link.qml"}
      """
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "web"}
      """
    Then the agent is refused with "not_actionable"
    And the refusal's "/details/kind" is "design_errors"

  @disk
  Scenario: An export with no preview of its entry goes on, saying it was not checked
    Given the file "Other.qml":
      """qml
      import QtQuick

      Item { width: 40; height: 40 }
      """
    And the agent has called the tool "preview_open" with:
      """json
      {"doc": "Other.qml"}
      """
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "web"}
      """
    Then the answer's "/written" is true
    And the answer's "/design/checked" is false
    And the answer's "/design/why" contains "no preview of `Main.qml` is open"

  # A site of several pages ships every route: the gate checks each route's
  # document whose preview is open, and stops at any of them, not only at
  # the entry's.
  @disk
  Scenario: A web export stops at the errors of any of its routes
    Given the file "Home.qml":
      """qml
      import QtQuick

      Item { width: 40; height: 40 }
      """
    And the file "ljos-page.json":
      """json
      {"title": "Home", "routes": [{"document": "Main.qml", "route": "/check"}]}
      """
    When the agent calls the tool "export" with:
      """json
      {"entry": "Home.qml", "target": "web"}
      """
    Then the agent is refused with "not_actionable"
    And the refusal's "/details/kind" is "design_errors"
    And the refusal's "/details/design/document" is "Main.qml"
    And the refusal's "/details/design/route" is "/check"
    And the refusal's "/details/design/findings" has an entry with:
      """json
      {"code": "a11y-target-size", "file": "Main.qml", "line": 8}
      """
    And the refusal's message matches "design audit found \d+ errors in `Main.qml`, the route `/check`"

  @disk
  Scenario: A site that ships anyway is told what each route's audit found
    Given the file "Home.qml":
      """qml
      import QtQuick

      Item { width: 40; height: 40 }
      """
    And the file "ljos-page.json":
      """json
      {"title": "Home", "audit": "warn", "routes": [{"document": "Main.qml", "route": "/check"}]}
      """
    When the agent calls the tool "export" with:
      """json
      {"entry": "Home.qml", "target": "web"}
      """
    Then the answer's "/written" is true
    And the answer's "/design/checked" is false
    And the answer's "/design/routes" has an entry with:
      """json
      {"route": "/", "document": "Home.qml", "checked": false}
      """
    And the answer's "/design/routes" has an entry with:
      """json
      {"route": "/check", "document": "Main.qml", "checked": true, "gate": "warn"}
      """
