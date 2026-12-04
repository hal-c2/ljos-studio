# Sources:
#   ljos-ui crates/ljos_quick/src/palette.rs at 9c983c1e (Basic's palette,
#   Qt 6.11.2) and features/controls/item-palette.feature (a plain item
#   reads the style's colours, not the platform's)
#   ljos-ui docs/DIALECT.md §4.12 (`palette.*` and Ljos.Design's roles)
#   hal-c2/ljos-studio#60, hal-c2/ljos-web#306 (the web side, request 38)
#
# Runs on the native runner and, as every `@preview` scenario, in Chromium
# (web/features.browser.mjs), so the canvas's colours and the web preview's
# are held to one answer.

@preview
Feature: A `.ljos` card is drawn in the same colours natively and on the web
  A plain item that reads `palette.highlight` or `palette.highlightedText`,
  with no colour set above it, gets the colours Ljós gives it: the style's
  (Basic's), not the platform's. Studio's canvas runs Ljós, so the web
  preview draws the card in the canvas's colours.

  Background:
    Given the file "Card.ljos":
      """qml
      import Ljos.Ui

      Rectangle {
          id: card
          width: 240
          height: 120
          fill: palette.highlight

          Text {
              anchors.centerIn: parent
              text: "HH"
              font.size: 64
              color: palette.highlightedText
          }
      }
      """
    And the studio tools are connected with the capabilities "inspect, run"
    # At the card's own size the picture is pixel for pixel. In the desktop's
    # 1280 by 800, the picture of 240 is shrunk five times, and the glyphs'
    # strokes are too thin to keep their colour flat anywhere.
    And the agent has called the tool "preview_open" with:
      """json
      {"doc": "Card.ljos", "size": {"width": 240, "height": 120}}
      """

  Scenario: The card's highlight and its highlighted text are the style's colours
    When the agent calls the tool "preview_screenshot" with:
      """json
      {"max_size": 240}
      """
    Then the answer's picture has some pixels of "#0066ff"
    And the answer's picture has some pixels of "#090909"
    And the answer's picture has no pixels of "#308cc6"
