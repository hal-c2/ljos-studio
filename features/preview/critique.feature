# Sources:
#   hal-c2/ljos-studio#42 (a critique that files its findings as pins)
#   hal-c2/ljos-studio#86 (a mended component's pins stay open)
#   docs/MCP.md (review's `critique`)
#   ljos-ui docs/design/ (the rules `ljos_design::RULES` names, run by the
#   app's `app_audit`; each rule's area is the dimension it scores)

@preview @native
Feature: A critique scores a design and pins what it finds on its objects
  A design review reads a design along a few dimensions: what stands out
  first, the spacing, contrast, the theme's tokens kept to, and whether
  everyone can use it. A critique asks Ljós's design audit, in every look
  the app has, scores each dimension in bands, and pins each finding on
  the object written where it was made, as a comment by "critique". A
  person sees the pins on the canvas; an agent works through them like any
  other comment. The next critique keeps its pins that still hold, files
  only what is new, and resolves what was mended.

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

  Rule: A critique scores each dimension in bands

    Scenario: What it found decides each dimension's band
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Main.qml"}
        """
      Then the answer's "/critique/matrix" is "full"
      And the answer's "/critique/dimensions" has an entry with:
        """json
        {"name": "accessibility", "band": "poor"}
        """
      And the answer's "/critique/dimensions" has an entry with:
        """json
        {"name": "contrast", "band": "poor"}
        """
      And the answer's "/critique/dimensions/0/name" is "hierarchy"
      And the answer's "/critique/dimensions/4/name" is "accessibility"

  Rule: Each finding is a pin on its object

    Scenario: A target too small to hit is pinned on the object written there
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Main.qml"}
        """
      Then the answer's "/comments" has an entry with:
        """json
        {"doc": "Main.qml", "node": "$close", "resolved": false}
        """
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Main.qml", "node": {"id": "close"}}
        """
      Then the answer's "/comments/0/thread/0/author" is "critique"
      And the answer's "/comments/0/thread/0/text" contains "[a11y-target-size]"
      And the answer's "/comments/0/thread/0/text" contains "Fix: "

    Scenario: Text too faint to read is pinned on its Text
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Main.qml"}
        """
      Then the answer's "/comments" has an entry with:
        """json
        {"node": "$faint", "resolved": false}
        """
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Main.qml", "node": {"id": "faint"}}
        """
      Then the answer's "/comments/0/thread/0/text" contains "[color-text-contrast]"

    Scenario: A critique changes no document
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Main.qml"}
        """
      Then the answer's "/critique/filed" is above 1
      And the file "Main.qml" contains "width: 12; height: 12"
      And the file "Main.qml" contains "color: \"#d0d0d0\""

  Rule: The next critique keeps what holds and resolves what was mended

    Scenario: A second critique files nothing it filed already
      Given the agent has called the tool "review" with:
        """json
        {"action": "critique", "doc": "Main.qml"}
        """
      And the agent keeps the answer's "/critique/filed" as "first"
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Main.qml"}
        """
      Then the answer's "/critique/filed" is 0
      And the answer's "/critique/kept" is "$first"
      And the answer's "/critique/resolved" is 0

    # The findings name files with links followed; a critique asked under a
    # link's name must find its own pins there, not resolve them and file
    # them again.
    @disk
    Scenario: A second critique through a link keeps what the first filed
      Given the link "Link.qml" leads to "Main.qml"
      And the agent has called the tool "preview_open" with:
        """json
        {"doc": "Link.qml"}
        """
      And the agent has called the tool "review" with:
        """json
        {"action": "critique", "doc": "Link.qml"}
        """
      And the agent keeps the answer's "/critique/filed" as "first"
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Link.qml"}
        """
      Then the answer's "/critique/filed" is 0
      And the answer's "/critique/kept" is "$first"
      And the answer's "/critique/resolved" is 0

    Scenario: What was mended is resolved by the next critique
      Given the agent has called the tool "review" with:
        """json
        {"action": "critique", "doc": "Main.qml"}
        """
      And the agent has called the tool "binding_set" with:
        """json
        {"doc": "Main.qml", "node": {"id": "close"}, "name": "width", "value": "48"}
        """
      And the agent has called the tool "binding_set" with:
        """json
        {"doc": "Main.qml", "node": {"id": "close"}, "name": "height", "value": "48"}
        """
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Main.qml"}
        """
      Then the answer's "/critique/filed" is 0
      And the answer's "/critique/resolved" is 1
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Main.qml", "node": {"id": "close"}}
        """
      Then the answer's "/comments/0/resolved" is true
      And the answer's "/comments/0/thread/1/author" is "critique"

    Scenario: A person's comment is never resolved by a critique
      Given the agent has called the tool "review" with:
        """json
        {"action": "add", "doc": "Main.qml", "node": {"id": "close"}, "text": "Make it a real Button", "author": "reviewer"}
        """
      And the agent has called the tool "binding_set" with:
        """json
        {"doc": "Main.qml", "node": {"id": "close"}, "name": "width", "value": "48"}
        """
      And the agent has called the tool "binding_set" with:
        """json
        {"doc": "Main.qml", "node": {"id": "close"}, "name": "height", "value": "48"}
        """
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Main.qml"}
        """
      Then the answer's "/critique/resolved" is 0
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Main.qml", "node": {"id": "close"}, "open": true}
        """
      Then the answer's "/comments/0/thread/0/author" is "reviewer"

  # A critique pins what it finds where it is written, which may be a
  # component's file; and one component is in many documents.
  Rule: A pin is of the documents whose critiques find it

    Background:
      Given the file "Closer.qml":
        """qml
        import QtQuick

        Item {
            id: closer
            property bool roomy: false
            width: 160; height: 100

            MouseArea {
                id: hit
                width: closer.roomy ? 48 : 12
                height: closer.roomy ? 48 : 12
                Accessible.role: Accessible.Button
                Accessible.name: "Close"
                activeFocusOnTab: true
            }

            Text {
                id: hint
                y: 60
                text: "Read me if you can"
                color: "#d0d0d0"
            }
        }
        """
      And the file "Dialog.qml":
        """qml
        import QtQuick

        Rectangle {
            width: 240; height: 160
            color: "#ffffff"

            Closer { x: 8; y: 8 }
        }
        """
      And the file "Panel.qml":
        """qml
        import QtQuick

        Rectangle {
            width: 240; height: 160
            color: "#ffffff"

            Closer { x: 8; y: 8; roomy: true }
        }
        """
      And the agent has called the tool "preview_open" with:
        """json
        {"doc": "Dialog.qml"}
        """
      And the agent has called the tool "review" with:
        """json
        {"action": "critique", "doc": "Dialog.qml"}
        """

    Scenario: A component with no finding left has its pins resolved
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Closer.qml", "open": true}
        """
      Then the answer's "/comments" has 2 entries
      Given the agent has called the tool "binding_set" with:
        """json
        {"doc": "Closer.qml", "node": {"id": "closer"}, "name": "roomy", "value": "true"}
        """
      And the agent has called the tool "binding_set" with:
        """json
        {"doc": "Closer.qml", "node": {"id": "hint"}, "name": "color", "value": "\"#202020\""}
        """
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Dialog.qml"}
        """
      Then the answer's "/critique/resolved" is 2
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Closer.qml"}
        """
      Then the answer's "/comments" has 2 entries
      And the answer's "/comments/0/resolved" is true
      And the answer's "/comments/0/thread/1/author" is "critique"
      And the answer's "/comments/1/resolved" is true

    # Panel's critique pins the hint in the component too, but not the
    # target, which is large enough there.
    Scenario: Another document's critique leaves a component's pin open
      Given the agent has called the tool "preview_open" with:
        """json
        {"doc": "Panel.qml"}
        """
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Panel.qml"}
        """
      Then the answer's "/critique/resolved" is 0
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Closer.qml", "node": {"id": "hit"}, "open": true}
        """
      Then the answer's "/comments" has 1 entries
      And the answer's "/comments/0/critiqued" is ["Dialog.qml"]

    Scenario: What two documents' critiques find is one pin, open until neither does
      Given the agent has called the tool "preview_open" with:
        """json
        {"doc": "Panel.qml"}
        """
      And the agent has called the tool "review" with:
        """json
        {"action": "critique", "doc": "Panel.qml"}
        """
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Closer.qml", "node": {"id": "hint"}, "open": true}
        """
      Then the answer's "/comments" has 1 entries
      And the answer's "/comments/0/critiqued" is ["Dialog.qml", "Panel.qml"]
      Given the agent has called the tool "binding_set" with:
        """json
        {"doc": "Closer.qml", "node": {"id": "hint"}, "name": "color", "value": "\"#202020\""}
        """
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Panel.qml"}
        """
      Then the answer's "/critique/resolved" is 0
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Closer.qml", "node": {"id": "hint"}, "open": true}
        """
      Then the answer's "/comments/0/critiqued" is ["Dialog.qml"]
      Given the agent has called the tool "preview_open" with:
        """json
        {"doc": "Dialog.qml"}
        """
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Dialog.qml"}
        """
      Then the answer's "/critique/resolved" is 1
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Closer.qml", "node": {"id": "hint"}, "open": true}
        """
      Then the answer's "/comments" has 0 entries

    # Studios before this wrote no document on a pin. Whose it is cannot be
    # told, so only a critique of the file it is in resolves it.
    Scenario: A pin that names no document is of the file it is in
      Given the file ".studio/review.json":
        """json
        {"version": 1, "comments": [
          {"id": "c1", "doc": "Dialog.qml", "anchor": {"key": [], "path": "root", "line": 3, "type": "Rectangle"}, "thread": [{"author": "critique", "text": "[a11y-target-size] mended since", "at": 1}]},
          {"id": "c2", "doc": "Closer.qml", "anchor": {"key": [], "path": "root", "line": 3, "type": "Item"}, "thread": [{"author": "critique", "text": "[a11y-target-size] mended since", "at": 1}]}
        ]}
        """
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Dialog.qml"}
        """
      Then the answer's "/critique/resolved" is 1
      When the agent calls the tool "review" with:
        """json
        {"action": "list"}
        """
      Then the answer's "/comments/0/resolved" is true
      And the answer's "/comments/1/resolved" is false

  Rule: A critique needs a preview of its document, and leave to write

    Scenario: A document no preview shows is refused
      Given the file "Other.qml":
        """qml
        import QtQuick

        Item {}
        """
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Other.qml"}
        """
      Then the agent is refused with "not_actionable"
      And the refusal's message matches "preview of `Other.qml`"

    Scenario: A preview whose last reload failed is not critiqued
      When a person types in the code view of "Main.qml", replacing "Rectangle {" with "Rectangle {{"
      And the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Main.qml"}
        """
      Then the agent is refused with "not_actionable"
      And the refusal's "/details/kind" is "preview_behind"
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Main.qml"}
        """
      Then the answer's "/comments" has 0 entries

    Scenario: A critique needs a document
      When the agent calls the tool "review" with:
        """json
        {"action": "critique"}
        """
      Then the agent is refused with "invalid_argument"

    Scenario: A reader cannot critique, which writes pins
      Given the studio tools are connected with the capabilities "inspect"
      When the agent calls the tool "review" with:
        """json
        {"action": "critique", "doc": "Main.qml"}
        """
      Then the agent is refused with "capability_denied"
      And the refusal's "/details/required" is "mutate"
      When the agent calls the tool "review" with:
        """json
        {"action": "list", "doc": "Main.qml"}
        """
      Then the answer's "/comments" has 0 entries
