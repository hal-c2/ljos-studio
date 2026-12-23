# Sources:
#   docs/MCP.md (`export` with `target: "pdf"` and `target: "pptx"`)
#   hal-c2/ljos-studio#45 (deck export of screens and declared states;
#   MP4 walkthrough encoding tracked upstream in hal-c2/ljos-ui#922)
#   hal-c2/ljos-studio#49 (a PDF handout: each slide smaller, its notes
#   beside it)
#   hal-c2/ljos-studio#48 (the answer lists the plan's screens to pick from)
#   hal-c2/ljos-studio#84 (the speaker notes' icon covers the page counter)

@disk
Feature: Exporting a design's screens and states as a deterministic PDF or PPTX deck
  `export` with `target: "pdf"` or `target: "pptx"` renders each screen and
  its declared QML `State`s offscreen through `ljos render` (bundled fonts,
  offline, fixed virtual clock) and writes a deterministic deck alongside
  `ljos-deck.json` below `build/`. Identical inputs always produce identical
  bytes and SHA-256 digests.

  Background:
    Given the file "Main.qml":
      """qml
      import QtQuick

      Rectangle {
          id: root
          width: 480
          height: 300
          color: "#ffffff"
          Text {
              id: heading
              anchors.centerIn: parent
              text: "Home"
              color: "#111111"
          }
          Rectangle {
              id: nextBtn
              width: 80
              height: 32
              TapHandler {
                  onTapped: nav.source = "Detail.qml"
              }
          }
          Loader {
              id: nav
          }
          states: [
              State {
                  name: "alert"
                  PropertyChanges {
                      target: root
                      color: "#cc2222"
                  }
                  PropertyChanges {
                      target: heading
                      text: "Alert"
                      color: "#ffffff"
                  }
              }
          ]
      }
      """
    And the file "Detail.qml":
      """qml
      import QtQuick

      Rectangle {
          width: 480
          height: 300
          color: "#1e293b"
          Text {
              anchors.centerIn: parent
              text: "Detail"
              color: "#f8fafc"
          }
      }
      """
    And the file "Store.qml":
      """qml
      import QtQuick

      QtObject {
          property string label: "data-only"
      }
      """
    And the file "theme.json":
      """json
      {"Spacing": {"md": 16}}
      """
    And the studio tools are connected with the capabilities "inspect,mutate,fs,run"

  Scenario: A dry run plans screens and states without writing files or needing run
    Given the studio tools are connected with the capabilities "inspect,fs"
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "dry_run": true}
      """
    Then the answer's "/written" is false
    And the answer's "/out" is "build/pdf"
    And the answer's "/writes" is 2
    And the answer's "/slides" is 3
    And the answer's "/manifest/format" is "ljos-deck"
    And the answer's "/manifest/viewport" is "480x300"
    And the answer's "/manifest/slides" has 3 entries
    And the answer's "/manifest/slides/0/doc" is "Main.qml"
    And the answer's "/manifest/slides/0/state" is absent
    And the answer's "/manifest/slides/1/doc" is "Main.qml"
    And the answer's "/manifest/slides/1/state" is "alert"
    And the answer's "/manifest/slides/2/doc" is "Detail.qml"
    And the answer's "/screens" has 2 entries
    And the answer's "/screens/0" is "Main.qml"
    And the answer's "/screens/1" is "Detail.qml"
    And the answer's "/manifest/left_out" has the entry:
      """json
      {"path": "Store.qml", "why": "non-visual component (not a screen)"}
      """
    And the file "build/pdf/deck.pdf" does not exist

  Scenario: A PDF deck renders all screens and states and is byte-for-byte deterministic
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "out": "build/pdf-a"}
      """
    Then the answer's "/written" is true
    And the answer's "/manifest/slides" has 3 entries
    And the file "build/pdf-a/deck.pdf" exists
    And the file "build/pdf-a/ljos-deck.json" exists
    And the PDF "build/pdf-a/deck.pdf" has 3 pages
    And the PDF "build/pdf-a/deck.pdf" pages differ visually
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "out": "build/pdf-b"}
      """
    Then the PDF "build/pdf-b/deck.pdf" has 3 pages
    And the files "build/pdf-a/deck.pdf" and "build/pdf-b/deck.pdf" have identical bytes

  Scenario: A PPTX deck includes screens, states, speaker notes, and is deterministic
    Given the agent has called the tool "review" with:
      """json
      {"action": "add", "doc": "Main.qml", "node": {"id": "heading"}, "text": "Check contrast on alert banner", "author": "Ada"}
      """
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pptx", "out": "build/pptx-a"}
      """
    Then the answer's "/written" is true
    And the answer's "/manifest/slides" has 3 entries
    And the file "build/pptx-a/deck.pptx" exists
    And the file "build/pptx-a/ljos-deck.json" exists
    And the PPTX "build/pptx-a/deck.pptx" has 3 slides
    And the PPTX "build/pptx-a/deck.pptx" slide 1 notes contain "Flow: nextBtn (tapped) -> open Detail.qml"
    And the PPTX "build/pptx-a/deck.pptx" slide 1 notes contain "Check contrast on alert banner"
    And the PPTX "build/pptx-a/deck.pptx" slide 2 notes contain "Change: root.color ="
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pptx", "out": "build/pptx-b"}
      """
    Then the PPTX "build/pptx-b/deck.pptx" has 3 slides
    And the files "build/pptx-a/deck.pptx" and "build/pptx-b/deck.pptx" have identical bytes

  Scenario: Explicit screens, states: false, notes: false, and size narrow the deck
    When the agent calls the tool "export" with:
      """json
      {
        "entry": "Main.qml",
        "target": "pdf",
        "screens": ["Detail.qml", "Main.qml"],
        "states": false,
        "notes": false,
        "size": "640x360"
      }
      """
    Then the answer's "/written" is true
    And the answer's "/manifest/viewport" is "640x360"
    And the answer's "/manifest/slides" has 2 entries
    And the answer's "/manifest/slides/0/doc" is "Detail.qml"
    And the answer's "/manifest/slides/1/doc" is "Main.qml"
    And the answer's "/screens/0" is "Detail.qml"
    And the answer's "/screens/1" is "Main.qml"
    And the answer's "/manifest/slides/0/notes" is absent
    And the PDF "build/pdf/deck.pdf" has 2 pages

  Scenario: A PDF handout shows each slide smaller with its notes beside it
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "layout": "handout", "out": "build/handout-a"}
      """
    Then the answer's "/written" is true
    And the answer's "/manifest/layout" is "handout"
    And the file "build/handout-a/ljos-deck.json" contains "\"layout\": \"handout\""
    And the PDF "build/handout-a/deck.pdf" has 3 pages
    And the PDF "build/handout-a/deck.pdf" page 1 draws its slide at most 520 pt wide
    And the PDF "build/handout-a/deck.pdf" page 1 says "Speaker notes"
    And the PDF "build/handout-a/deck.pdf" page 1 says "Flow: nextBtn (tapped) -> open Detail.qml"
    And the PDF "build/handout-a/deck.pdf" page 2 says "Change: root.color = \"#cc2222\""
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "layout": "handout", "out": "build/handout-b"}
      """
    Then the files "build/handout-a/deck.pdf" and "build/handout-b/deck.pdf" have identical bytes

  # A viewer draws the note's icon over the page, so nothing may be under it.
  Scenario Outline: The speaker notes' icon leaves the page counter readable
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "layout": "<layout>"}
      """
    Then the answer's "/written" is true
    And the PDF "build/pdf/deck.pdf" page 1 says "1 / 3"
    And the PDF "build/pdf/deck.pdf" page 1 keeps its counter clear of its note's icon
    And the PDF "build/pdf/deck.pdf" page 2 keeps its counter clear of its note's icon

    Examples:
      | layout  |
      | slides  |
      | handout |

  Scenario: A handout of a deck without notes says each slide has none
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "layout": "handout", "notes": false, "states": false}
      """
    Then the PDF "build/pdf/deck.pdf" has 2 pages
    And the PDF "build/pdf/deck.pdf" page 1 says "No speaker notes"

  Scenario: A PDF deck records its slide layout and a PPTX takes none
    Given the studio tools are connected with the capabilities "inspect,fs"
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "dry_run": true}
      """
    Then the answer's "/manifest/layout" is "slides"
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pptx", "layout": "handout", "dry_run": true}
      """
    Then the answer's "/manifest/layout" is absent
    And the answer's "/slides" is 3
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "native", "layout": "handout", "dry_run": true}
      """
    Then the agent is refused with "invalid_argument"
    And the refusal's "/details/kind" is "deck_target"

  Scenario: Re-exporting replaces an existing deck and refuses a directory holding other files
    Given the agent has called the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "states": false}
      """
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "dry_run": true}
      """
    Then the answer's "/replaces" is true
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf"}
      """
    Then the answer's "/written" is true
    And the answer's "/slides" is 3
    And the PDF "build/pdf/deck.pdf" has 3 pages
    And the file "build/pdf/ljos-deck.json" contains "\"state\": \"alert\""
    Given the file "build/other/notes.txt":
      """
      keep me
      """
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "out": "build/other"}
      """
    Then the agent is refused with "invalid_argument"
    And the refusal's "/details/kind" is "exists"

  Scenario: Writing a deck without run capability is denied
    Given the studio tools are connected with the capabilities "inspect,fs"
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf"}
      """
    Then the agent is refused with "capability_denied"

  Scenario: Deck-only options are refused on native exports and bad sizes are refused
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "native", "states": false}
      """
    Then the agent is refused with "invalid_argument"
    And the refusal's "/details/kind" is "deck_target"
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "size": "10x10", "dry_run": true}
      """
    Then the agent is refused with "invalid_argument"
    And the refusal's "/details/kind" is "bad_size"

  Scenario: Missing ljos binary is refused cleanly when writing a deck
    Given previews run the program "/no/such/ljos-binary"
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "states": false}
      """
    Then the agent is refused with "unavailable"
    And the refusal's "/details/kind" is "no_ljos"

  Scenario: A state its `when` would choose is not on the base slide
    Given the file "Auto.qml":
      """qml
      import QtQuick

      Rectangle {
          id: root
          width: 480
          height: 300
          color: "#ffffff"
          states: [
              State {
                  name: "narrow"
                  when: root.width < 600
                  PropertyChanges {
                      target: root
                      color: "#cc2222"
                  }
              }
          ]
      }
      """
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "screens": ["Auto.qml"], "out": "build/auto"}
      """
    Then the answer's "/manifest/slides/0/state" is absent
    And the answer's "/manifest/slides/1/state" is "narrow"
    And the PDF "build/auto/deck.pdf" has 2 pages
    And the PDF "build/auto/deck.pdf" page 1 is mostly "#ffffff"
    And the PDF "build/auto/deck.pdf" page 2 is mostly "#cc2222"

  Scenario: A deck being written is not written over by another export
    Given a deck is being exported to "build/pdf"
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "target": "pdf", "states": false}
      """
    Then the agent is refused with "busy"
    And the refusal's "/details/kind" is "export_running"
    When the agent calls the tool "export" with:
      """json
      {"entry": "Main.qml", "out": "build/pdf"}
      """
    Then the agent is refused with "busy"
    And the refusal's "/details/kind" is "export_running"
    And the file "build/pdf/deck.pdf" does not exist
    And the file "build/pdf/ljos-bundle.json" does not exist
