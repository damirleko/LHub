import QtQuick
import qs.Commons
import qs.Commons as Commons

// What the popup shows: headset name, battery and the button to open LHub.
Column {
  id: root

  property string glyph: ""
  property int percent: 0
  property string valueText: ""
  property color levelColor: Commons.Color.popups.text
  property string openText: ""
  signal openRequested()

  spacing: Style.space(12)

  component PlainText: Text {
    textFormat: Text.PlainText
    color: Commons.Color.popups.text
    font.family: Style.font.family
    font.pixelSize: Style.font.subtitle
    font.bold: true
  }

  Item {
    width: parent.width
    height: value.implicitHeight

    PlainText {
      id: icon
      anchors.left: parent.left
      anchors.verticalCenter: parent.verticalCenter
      text: root.glyph
      color: Commons.Color.accent
      font.pixelSize: Style.font.heading
    }
    PlainText {
      anchors.left: icon.right
      anchors.leftMargin: Style.space(10)
      anchors.verticalCenter: parent.verticalCenter
      text: "G733"
    }
    PlainText {
      id: value
      anchors.right: parent.right
      anchors.verticalCenter: parent.verticalCenter
      text: root.valueText
      color: root.levelColor
      font.pixelSize: Style.font.heading
    }
  }

  Rectangle {
    width: parent.width
    height: Style.space(6)
    radius: height / 2
    color: Util.alpha(Commons.Color.popups.text, 0.15)

    Rectangle {
      width: parent.width * root.percent / 100
      height: parent.height
      radius: parent.radius
      color: root.levelColor
    }
  }

  // Solid accent, which the kit's Button drops while hovered.
  Rectangle {
    width: parent.width
    height: label.implicitHeight + Style.space(16)
    radius: Style.cornerRadius
    color: mouse.containsMouse ? Qt.lighter(Commons.Color.accent, 1.12) : Commons.Color.accent
    scale: mouse.pressed ? 0.97 : 1
    Behavior on scale {
      NumberAnimation { duration: Style.duration(160); easing.type: Easing.Bezier; easing.bezierCurve: Style.easeOut }
    }

    PlainText {
      id: label
      anchors.centerIn: parent
      text: root.openText
      color: Commons.Color.background
      font.pixelSize: Style.font.body
    }

    MouseArea {
      id: mouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: root.openRequested()
    }
  }
}
