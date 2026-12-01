# Sources:
#   docs/DESIGN.md (S6: review comments in the sidecar)
#   features/edit/review.feature (the same comments over MCP)

@ui
Feature: A person reviews a design in Studio's window
  A comment shows on its object's layer, and the inspector lists the
  selected object's comments: a person adds one, resolves it or reopens
  it there. The Comments tab lists the whole project's, as pins: pressing
  one shows its object, and there one is resolved, reopened or deleted.
  Each gesture is the `review` call an agent makes, so a comment an agent
  left shows as a person's does. The design's files do not change.

  Background:
    Given the file "Main.qml":
      """qml
      import QtQuick

      Column {
          id: root
          Text { id: title; text: "Hello" }
          Rectangle { color: "red" }
      }
      """
    And Studio's window shows the project
    And the person has opened "Main.qml" in the documents list

  Scenario: A comment is added to the selected object
    Given the person has selected "Text title" in the layers panel
    When the person adds the comment "Too small for a heading" in the inspector
    Then the inspector shows the open comment "Too small for a heading"
    And the layers panel shows "1 comment on Text title"
    And the file "Main.qml" is:
      """qml
      import QtQuick

      Column {
          id: root
          Text { id: title; text: "Hello" }
          Rectangle { color: "red" }
      }
      """

  Scenario: A comment is not sent once its object is gone
    Given the person has selected "Text title" in the layers panel
    And the person has typed the comment "Too small" in the inspector
    When an agent calls the tool "node_remove" with:
      """json
      {"doc": "Main.qml", "node": {"id": "title"}}
      """
    Then the inspector's button "Add comment" is disabled
    And the file ".studio/review.json" does not exist

  Scenario: A comment the sidecar did not take stays in the box
    Given the file ".studio/review.json":
      """
      {"version": 1, "comments": [
      """
    And the person has selected "Text title" in the layers panel
    When the person adds the comment "Too small" in the inspector
    Then the window shows a refusal that says "does not read"
    And the inspector says something with "does not read"
    And the inspector's comment box holds "Too small"

  Scenario: An agent's comment is resolved and reopened by a person
    Given an agent has called the tool "review" with:
      """json
      {"action": "add", "doc": "Main.qml", "node": {"id": "title"}, "text": "Too small", "author": "agent"}
      """
    And the person has selected "Text title" in the layers panel
    Then the layers panel shows "1 comment on Text title"
    When the person clicks the button "Resolve Too small"
    Then the inspector shows the resolved comment "Too small"
    And the layers panel shows no comments
    When the person clicks the button "Reopen Too small"
    Then the inspector shows the open comment "Too small"

  Scenario: A comment whose object was removed shows as orphaned
    Given an agent has called the tool "review" with:
      """json
      {"action": "add", "doc": "Main.qml", "node": {"id": "title"}, "text": "Too small"}
      """
    And the person has selected "Rectangle" in the layers panel
    When an agent calls the tool "node_remove" with:
      """json
      {"doc": "Main.qml", "node": {"id": "title"}}
      """
    Then the inspector shows the orphaned comment "Too small"
    And the layers panel shows no comments

  Rule: The Comments tab lists the project's pins

    Background:
      Given an agent has called the tool "review" with:
        """json
        {"action": "add", "doc": "Main.qml", "node": {"id": "title"}, "text": "Too small", "author": "agent"}
        """

    Scenario: A resolved pin says what was done
      Given an agent has called the tool "review" with:
        """json
        {"action": "add", "doc": "Main.qml", "node": {"id": "root"}, "text": "Too tight", "author": "Sam"}
        """
      And an agent has called the tool "review" with:
        """json
        {"action": "resolve", "comment": "c2", "text": "Spacing set to 8", "author": "agent"}
        """
      When the person opens the "Comments tab"
      Then the window says "1 open, 1 resolved"
      And the window says "Reply to c2 from agent: Spacing set to 8"
      And the window has a button "Resolve pin c1"
      And the window has a button "Reopen pin c2"

    Scenario: A pin is resolved and reopened in the list
      Given the person has opened the "Comments tab"
      When the person clicks the button "Resolve pin c1"
      Then the window says "0 open, 1 resolved"
      When the person clicks the button "Reopen pin c1"
      Then the window says "1 open, 0 resolved"

    Scenario: A pin is deleted only once the person says so
      Given the person has opened the "Comments tab"
      When the person clicks the button "Delete pin c1"
      Then the window asks "Delete comment c1?"
      When the person clicks the button "Cancel"
      Then the window asks nothing
      And the window says "1 open, 0 resolved"
      When the person clicks the button "Delete pin c1"
      And the person clicks the button "Delete"
      Then the window says "No comments. Select an object, then write one under Comments in Design."
      And the layers panel shows no comments
      And the file "Main.qml" is:
        """qml
        import QtQuick

        Column {
            id: root
            Text { id: title; text: "Hello" }
            Rectangle { color: "red" }
        }
        """

    Scenario: Pressing a pin selects its object
      Given the person has selected "Rectangle" in the layers panel
      And the person has opened the "Comments tab"
      When the person clicks "Open pin c1 on Text title in Main.qml: Too small"
      Then the layers panel has "Text title" selected

    Scenario: Pressing another document's pin opens that document
      Given the file "Card.qml":
        """qml
        import QtQuick

        Item {
            Rectangle { id: card }
        }
        """
      And an agent has called the tool "review" with:
        """json
        {"action": "add", "doc": "Card.qml", "node": {"id": "card"}, "text": "No colour", "author": "agent"}
        """
      And the person has opened the "Comments tab"
      When the person clicks "Open pin c2 on Rectangle card in Card.qml: No colour"
      Then the window shows the document "Card.qml"
      And the layers panel has "Rectangle card" selected

    Scenario: A pin whose object was removed can still be deleted
      Given the person has opened the "Comments tab"
      When an agent calls the tool "node_remove" with:
        """json
        {"doc": "Main.qml", "node": {"id": "title"}}
        """
      Then the window says "1 open, 0 resolved"
      When the person clicks the button "Delete pin c1"
      And the person clicks the button "Delete"
      Then the window says "No comments. Select an object, then write one under Comments in Design."
