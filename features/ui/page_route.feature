# Sources:
#   docs/MCP.md (export, page.routes)
#   features/project/export-web.feature
#   shell/Builtin/InspectorPanel.qml (Page on the web)

@ui
Feature: A document's root says where the site shows it
  A web export makes a page of each document the project's `ljos-page.json`
  routes. The inspector of a document's root writes that document's route and
  head there, so a person makes a site of several pages without opening the
  file.

  Scenario: A route entered for a document is written to the page file
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item { }
      """
    And the file "About.qml":
      """qml
      import QtQuick

      Rectangle { }
      """
    And Studio's window shows the project
    And the person has opened "About.qml" in the documents list
    And the person has selected "Rectangle root" in the layers panel
    When the person sets "Route" to "/about" in the inspector
    Then the file "ljos-page.json" says:
      """json
      {
        "routes": [
          {
            "document": "About.qml",
            "route": "/about"
          }
        ]
      }
      """

  Scenario: A title joins the route in the order the docs write a route
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item { }
      """
    And the file "About.qml":
      """qml
      import QtQuick

      Rectangle { }
      """
    And Studio's window shows the project
    And the person has opened "About.qml" in the documents list
    And the person has selected "Rectangle root" in the layers panel
    When the person sets "Page title" to "About us" in the inspector
    And the person sets "Route" to "/about" in the inspector
    Then the file "ljos-page.json" says:
      """json
      {
        "routes": [
          {
            "document": "About.qml",
            "route": "/about",
            "title": "About us"
          }
        ]
      }
      """

  Scenario: What the page file says besides the routes stays
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item { }
      """
    And the file "About.qml":
      """qml
      import QtQuick

      Rectangle { }
      """
    And the file "ljos-page.json":
      """json
      {
        "title": "Studio site",
        "url": "https://example.org"
      }
      """
    And Studio's window shows the project
    And the person has opened "About.qml" in the documents list
    And the person has selected "Rectangle root" in the layers panel
    When the person sets "Route" to "/about" in the inspector
    Then the file "ljos-page.json" says "\"title\": \"Studio site\""
    And the file "ljos-page.json" says "\"url\": \"https://example.org\""
    And the file "ljos-page.json" says "\"route\": \"/about\""

  Scenario: The fields show the route the page file gives the document
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item { }
      """
    And the file "About.qml":
      """qml
      import QtQuick

      Rectangle { }
      """
    And the file "ljos-page.json":
      """json
      {
        "routes": [
          {
            "document": "About.qml",
            "route": "/about",
            "title": "About us"
          }
        ]
      }
      """
    And Studio's window shows the project
    And the person has opened "About.qml" in the documents list
    And the person has selected "Rectangle root" in the layers panel
    Then the inspector's "Route" holds "/about"
    And the inspector's "Page title" holds "About us"

  Scenario: Emptying the last field takes the document's route off
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item { }
      """
    And the file "About.qml":
      """qml
      import QtQuick

      Rectangle { }
      """
    And the file "ljos-page.json":
      """json
      {
        "routes": [
          {
            "document": "About.qml",
            "route": "/about"
          }
        ]
      }
      """
    And Studio's window shows the project
    And the person has opened "About.qml" in the documents list
    And the person has selected "Rectangle root" in the layers panel
    When the person sets "Route" to "" in the inspector
    Then the file "ljos-page.json" says:
      """json
      {}
      """

  Scenario: A page file that is not JSON is left for the person to mend
    Given the file "Main.qml":
      """qml
      import QtQuick

      Item { }
      """
    And the file "About.qml":
      """qml
      import QtQuick

      Rectangle { }
      """
    And the file "ljos-page.json":
      """json
      { "routes": 
      """
    And Studio's window shows the project
    And the person has opened "About.qml" in the documents list
    And the person has selected "Rectangle root" in the layers panel
    Then the window says "ljos-page.json is not a page's JSON: open it in Files to mend it"
