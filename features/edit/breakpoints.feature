# Sources:
#   docs/DESIGN.md (S4: breakpoints as width bindings)
#   docs/MCP.md (state_edit's `breakpoint`; preview targets)
#   https://doc.qt.io/qt-6/qml-qtquick-state.html#when-prop

Feature: A breakpoint is a state the root's width turns on
  A layout for phones is not a second document: it is a `State` of the
  shell whose `when` compares the root's width with a bound between the
  preview targets. Phones are narrower than 600, tablets from 600 up to
  1024, desktops from 1024. `state_edit` writes that `when` for a
  `breakpoint`, so a person sees the condition in the file and may change
  it, and a preview on that target shows the state.

  A project may have targets of its own, kept in `.studio/breakpoints.json`:
  a wide screen from 1440, say, or a tablet from 700. A project without the
  file keeps the three at 600 and 1024. A file that does not read is told
  wherever targets are listed or used, with how to mend it, and a
  preview already running keeps the three built-in frames. Moving a
  bound with `state_edit`'s `bound` keeps every document's breakpoint
  states on their targets; a `when` Studio did not write for a target is
  the app's own and stays.

  Background:
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item {
          id: root

          Text {
              id: label
              objectName: "label"
              Accessible.role: Accessible.StaticText
              text: "wide"
          }
      }
      """
    And the studio tools are connected with the capabilities "inspect, mutate, run"

  Scenario Outline: A breakpoint for the <target> writes its width bound
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "<target>", "breakpoint": "<target>"}
      """
    And the agent calls the tool "node_inspect" with:
      """json
      {"doc": "Main.qml", "node": {"id": "root"}}
      """
    Then the answer's "/states/0/when" is "<when>"

    Examples:
      | target  | when                                   |
      | phone   | root.width < 600                       |
      | tablet  | root.width >= 600 && root.width < 1024 |
      | desktop | root.width >= 1024                     |

  Scenario: A breakpoint is set on a state that has one
    Given the agent has called the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "compact", "when": "root.width < 500"}
      """
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "when", "state": "compact", "breakpoint": "phone"}
      """
    Then the file "Main.qml" is:
      """qml
      import QtQuick

      Item {
          id: root
          states: [
              State {
                  name: "compact"
                  when: root.width < 600
              }
          ]

          Text {
              id: label
              objectName: "label"
              Accessible.role: Accessible.StaticText
              text: "wide"
          }
      }
      """

  Scenario: A condition and a breakpoint together are refused
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "compact", "when": "true", "breakpoint": "phone"}
      """
    Then the agent is refused with "invalid_argument"

  Scenario: A breakpoint needs the root to have an id
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item {}
      """
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "compact", "breakpoint": "phone"}
      """
    Then the agent is refused with "invalid_argument"
    And the refusal's "/details/kind" is "no_id"

  @preview
  Scenario: The preview on a phone shows the phone's state
    Given the agent has called the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "compact", "breakpoint": "phone"}
      """
    And the agent has called the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "change", "state": "compact", "target": {"id": "label"}, "name": "text", "value": "narrow"}
      """
    When the agent calls the tool "preview_open" with:
      """json
      {"doc": "Main.qml", "target": "phone"}
      """
    Then the preview shows "narrow"
    When the agent calls the tool "preview_open" with:
      """json
      {"doc": "Main.qml", "target": "desktop"}
      """
    Then the preview shows "wide"

  @preview
  Scenario: A preview already on a phone shows the state written for it
    When the agent calls the tool "preview_open" with:
      """json
      {"doc": "Main.qml", "target": "phone"}
      """
    Then the preview shows "wide"
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "compact", "breakpoint": "phone"}
      """
    And the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "change", "state": "compact", "target": {"id": "label"}, "name": "text", "value": "narrow"}
      """
    Then the preview shows "narrow"
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "change", "state": "compact", "target": {"id": "label"}, "name": "text", "value": "tiny"}
      """
    Then the preview shows "tiny"
    When the agent calls the tool "preview_state" with:
      """json
      {"node": {"id": "root"}, "show": ""}
      """
    Then the preview shows "tiny"
    When the agent calls the tool "preview_open" with:
      """json
      {"doc": "Main.qml", "target": "desktop"}
      """
    Then the preview shows "wide"
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "remove", "state": "compact"}
      """
    And the agent calls the tool "preview_open" with:
      """json
      {"doc": "Main.qml", "target": "phone"}
      """
    Then the preview shows "wide"

  Scenario: A project without targets of its own keeps 600 and 1024
    When the agent calls the tool "project_open"
    Then the answer's "/targets/0/name" is "phone"
    And the answer's "/targets/0/from" is absent
    And the answer's "/targets/1/from" is 600
    And the answer's "/targets/2/name" is "desktop"
    And the answer's "/targets/2/from" is 1024
    And the file ".studio/breakpoints.json" does not exist

  Scenario Outline: A project defines a wide breakpoint at 1440
    Given the file ".studio/breakpoints.json":
      """json
      {"targets": [
        {"name": "phone", "width": 390, "height": 844},
        {"name": "tablet", "from": 600, "width": 820, "height": 1180},
        {"name": "desktop", "from": 1024, "width": 1280, "height": 800},
        {"name": "wide", "from": 1440, "width": 1600, "height": 1000}
      ]}
      """
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "<target>", "breakpoint": "<target>"}
      """
    And the agent calls the tool "node_inspect" with:
      """json
      {"doc": "Main.qml", "node": {"id": "root"}}
      """
    Then the answer's "/states/0/when" is "<when>"

    Examples:
      | target  | when                                    |
      | desktop | root.width >= 1024 && root.width < 1440 |
      | wide    | root.width >= 1440                      |

  Scenario: An agent adds a target at a bound
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "bound", "breakpoint": "wide", "bound": 1440}
      """
    And the agent calls the tool "project_open"
    Then the answer's "/targets/3/name" is "wide"
    And the answer's "/targets/3/from" is 1440
    And the answer's "/targets/3/width" is 1440
    And the answer's "/targets/3/height" is 800
    And the file ".studio/breakpoints.json" contains "wide"

  Scenario: Changing a bound rewrites the `when`s
    Given the file "Other.qml":
      """qml
      import QtQuick

      Item {
          id: page
          states: [
              State {
                  name: "two"
                  when: page.width >= 600 && page.width < 1024
              }
          ]
      }
      """
    And the agent has called the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "compact", "breakpoint": "phone"}
      """
    And the agent has called the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "roomy", "breakpoint": "desktop"}
      """
    And the agent has called the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "own", "when": "root.width < 500"}
      """
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "bound", "breakpoint": "tablet", "bound": 700}
      """
    Then the file "Main.qml" contains "when: root.width < 700"
    And the file "Main.qml" contains "when: root.width >= 1024"
    And the file "Main.qml" contains "when: root.width < 500"
    And the file "Other.qml" contains "when: page.width >= 700 && page.width < 1024"
    And the file ".studio/breakpoints.json" contains "700"

  Scenario: A bound past the next target's is refused, and nothing is written
    Given the agent has called the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "compact", "breakpoint": "phone"}
      """
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "bound", "breakpoint": "tablet", "bound": 1100}
      """
    Then the agent is refused with "invalid_argument"
    And the file "Main.qml" contains "when: root.width < 600"
    And the file ".studio/breakpoints.json" does not exist

  Scenario: A bound is not moved while a document does not parse
    Given the file "Other.qml":
      """qml
      import QtQuick

      Item {
          id: page
      """
    And the agent has called the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "compact", "breakpoint": "phone"}
      """
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "bound", "breakpoint": "tablet", "bound": 700}
      """
    Then the agent is refused with "syntax"
    And the refusal's message matches "Other.qml"
    And the file "Main.qml" contains "when: root.width < 600"
    And the file ".studio/breakpoints.json" does not exist

  Scenario: A target the project lacks is refused with the project's listed
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "tiny", "breakpoint": "watch"}
      """
    Then the agent is refused with "invalid_argument"
    And the refusal's "/details/kind" is "no_target"
    And the refusal's message matches "phone, tablet, desktop"

  Scenario: Targets that do not read are refused, saying how to mend them
    Given the file ".studio/breakpoints.json":
      """json
      {"targets": [{"name": "tablet", "from": 600, "width": 820, "height": 1180}]}
      """
    When the agent calls the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "compact", "breakpoint": "tablet"}
      """
    Then the agent is refused with "not_actionable"
    And the refusal's "/details/kind" is "breakpoints_unreadable"
    And the refusal's message matches "mend it or delete it"

  # Opening a project is not refused for a sidecar: the targets it lists
  # would be refused by the tools that use them, so it lists none and says
  # why, as those tools do.
  Scenario: A project whose targets do not read says so when it opens
    Given the file ".studio/breakpoints.json":
      """json
      {"targets": [{"name": "tablet", "from": 600, "width": 820, "height": 1180}]}
      """
    When the agent calls the tool "project_open"
    Then the answer's "/targets" is absent
    And the answer's "/breakpoints_unreadable" contains "mend it or delete it"

  @preview
  Scenario: A preview opens on a project's own target and shows its state
    Given the file ".studio/breakpoints.json":
      """json
      {"targets": [
        {"name": "phone", "width": 390, "height": 844},
        {"name": "tablet", "from": 600, "width": 820, "height": 1180},
        {"name": "desktop", "from": 1024, "width": 1280, "height": 800},
        {"name": "wide", "from": 1440, "width": 1600, "height": 1000}
      ]}
      """
    And the agent has called the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "add", "state": "huge", "breakpoint": "wide"}
      """
    And the agent has called the tool "state_edit" with:
      """json
      {"doc": "Main.qml", "action": "change", "state": "huge", "target": {"id": "label"}, "name": "text", "value": "huge"}
      """
    When the agent calls the tool "preview_open" with:
      """json
      {"doc": "Main.qml", "target": "wide"}
      """
    Then the answer's "/target" is "wide"
    And the answer's "/size/width" is 1600
    And the preview shows "huge"
    When the agent calls the tool "preview_open" with:
      """json
      {"doc": "Main.qml", "target": "desktop"}
      """
    Then the preview shows "wide"
