// Tests for the bar widget's status file parsing. Run from the repository root:
//   QT_QPA_PLATFORM=offscreen /usr/lib/qt6/bin/qmltestrunner -input traka/test
import QtQuick
import QtTest
import "../damir.lhub/Model.js" as Model

TestCase {
  name: "Model"

  readonly property real now: 1000000

  function doc(over) {
    var base = { version: 1, state: "on", percent: 64, charging: false, updated: now }
    for (var key in over) base[key] = over[key]
    return JSON.stringify(base)
  }

  function parse(over) { return Model.parse(doc(over), now) }

  function test_shows_the_percent() {
    var s = parse({})
    compare(s.percent, 64)
    compare(s.charging, false)
    compare(s.level, "ok")
  }

  function test_thresholds_data() {
    return [
      { tag: "100", percent: 100, level: "ok" },
      { tag: "16", percent: 16, level: "ok" },
      { tag: "15", percent: 15, level: "low" },
      { tag: "6", percent: 6, level: "low" },
      { tag: "5", percent: 5, level: "critical" },
      { tag: "0", percent: 0, level: "critical" }
    ]
  }

  function test_thresholds(data) {
    compare(parse({ percent: data.percent }).level, data.level)
  }

  function test_charging_keeps_the_mark() {
    compare(parse({ charging: true }).charging, true)
    var unknown = parse({ percent: null, charging: true })
    compare(unknown.percent, null)
    compare(unknown.level, "ok")
  }

  function test_stale_after_180_seconds() {
    verify(parse({ updated: now - 180 }) !== null)
    compare(parse({ updated: now - 181 }), null)
  }

  function test_time_ahead_of_the_clock() {
    verify(parse({ updated: now + 60 }) !== null)
    compare(parse({ updated: now + 61 }), null)
  }

  function test_hidden_data() {
    return [
      { tag: "off", over: { state: "off" } },
      { tag: "unknown", over: { state: "unknown" } },
      { tag: "null percent", over: { percent: null } },
      { tag: "no percent", over: { percent: undefined } },
      { tag: "below 0", over: { percent: -1 } },
      { tag: "above 100", over: { percent: 101 } },
      { tag: "above 100 charging", over: { percent: 101, charging: true } },
      { tag: "markup percent", over: { percent: "<img src=x>" } },
      { tag: "charging not boolean", over: { charging: "true" } },
      { tag: "wrong version", over: { version: 2 } },
      { tag: "no updated", over: { updated: undefined } }
    ]
  }

  function test_hidden(data) {
    compare(parse(data.over), null)
  }

  function test_invalid_text_data() {
    return [
      { tag: "missing file", text: "" },
      { tag: "half written", text: "{\"version\":1," },
      { tag: "not an object", text: "[1]" },
      { tag: "null", text: "null" }
    ]
  }

  function test_invalid_text(data) {
    compare(Model.parse(data.text, now), null)
  }
}
