import QtQuick
import Quickshell
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

// G733 battery, read from the status file `lhub --pozadina` writes. The widget
// takes no room while there is nothing trustworthy to show.
BarWidget {
  id: root
  moduleName: "damir.lhub"
  // Bound to the data and not to `visible`, which also turns false whenever a
  // parent is hidden.
  visible: status !== null
  implicitWidth: status ? button.implicitWidth : 0
  implicitHeight: status ? button.implicitHeight : 0

  readonly property string runtimeDir: Quickshell.env("XDG_RUNTIME_DIR") || ""
  property string statusPath: runtimeDir ? runtimeDir + "/lhub/slusalice.json" : ""
  property real now: Date.now() / 1000
  readonly property var status: Model.parse(file.text, now)
  property bool popupOpen: false

  readonly property string headphonesGlyph: "󰋋"
  readonly property string boltGlyph: "󱐋"
  readonly property color levelColor: !status || status.level === "ok" ? "#86D993"
    : status.level === "low" ? "#D89B6A" : "#FF8A80"
  readonly property string percentText: !status ? ""
    : status.percent === null ? strings.t("charging")
    : strings.t("percent").arg(Commons.I18n.formatNumber(status.percent))

  function close() { popupOpen = false }
  onStatusChanged: if (!status) close()

  function barLabel() {
    if (!status) return ""
    var parts = [headphonesGlyph]
    if (status.percent !== null) parts.push(Commons.I18n.formatNumber(status.percent))
    if (status.charging) parts.push(boltGlyph)
    return parts.join(vertical ? "\n" : " ")
  }

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  Commons.WatchedFile {
    id: file
    path: root.statusPath
    onTextChanged: root.now = Date.now() / 1000
  }

  // The watch follows rewrites by itself. The tick ages out stale data and picks
  // up a folder that did not exist when the watch was set up.
  Timer {
    interval: 10000
    running: true
    repeat: true
    onTriggered: {
      root.now = Date.now() / 1000
      file.reread()
    }
  }

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: root.barLabel()
    foreground: root.levelColor
    tooltipText: "G733: " + root.percentText
    onPressed: function(mouseButton) { root.popupOpen = !root.popupOpen }
  }

  PopupCard {
    id: popup
    anchorItem: root
    bar: root.bar
    owner: root
    open: root.popupOpen
    contentWidth: popup.fittedContentWidth(Style.space(280))
    contentHeight: popup.fittedContentHeight(card.implicitHeight)

    StatusCard {
      id: card
      width: parent.width
      glyph: root.headphonesGlyph
      percent: root.status && root.status.percent !== null ? root.status.percent : 0
      valueText: root.percentText
      levelColor: root.levelColor
      openText: strings.t("open")
      onOpenRequested: {
        if (root.bar) root.bar.run("lhub")
        root.close()
      }
    }
  }
}
