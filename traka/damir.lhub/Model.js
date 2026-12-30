// Turns the text of the status file written by `lhub --pozadina` into what the
// bar shows. Free of QML imports so the tests can load it on its own.

var STALE_SECONDS = 180
var AHEAD_SECONDS = 60
var LOW_PERCENT = 15
var CRITICAL_PERCENT = 5

// Returns null whenever the widget must stay hidden.
function parse(text, nowSeconds) {
  var data
  try {
    data = JSON.parse(text)
  } catch (e) {
    return null
  }
  if (!data || data.version !== 1 || data.state !== "on") return null
  if (typeof data.charging !== "boolean" || typeof data.updated !== "number") return null
  // A time well ahead of the clock (it was turned back) would never age out.
  var age = nowSeconds - data.updated
  if (age > STALE_SECONDS || age < -AHEAD_SECONDS) return null

  var percent = data.percent
  if (percent === null) {
    if (!data.charging) return null
  } else {
    if (typeof percent !== "number" || !(percent >= 0 && percent <= 100)) return null
    percent = Math.round(percent)
  }

  return { percent: percent, charging: data.charging, level: level(percent) }
}

function level(percent) {
  if (percent === null || percent > LOW_PERCENT) return "ok"
  return percent > CRITICAL_PERCENT ? "low" : "critical"
}
