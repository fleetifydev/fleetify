// Writes down what the user picked, which only this page can read: its storage
// has another format on each system. The native app that takes this one's place
// reads it once (crates/fleetify-host/src/old_settings.rs). `names` says what.
(function (names) {
  if (window.top !== window) return;
  var last = null;
  var isBusy = false;

  function handOver() {
    var core = window.__TAURI__ && window.__TAURI__.core;
    if (isBusy || !core || !core.invoke) return;
    var values = {};
    try {
      names.forEach(function (name) {
        var value = localStorage.getItem(name);
        if (value !== null) values[name] = value;
      });
    } catch (e) {
      return;
    }
    // The page that shows while the backend starts has a storage of its own.
    if (!Object.keys(values).length) return;
    var now = JSON.stringify(values);
    if (now === last) return;
    isBusy = true;
    core.invoke("settings_hand_over", { values: values }).then(
      function () { last = now; isBusy = false; },
      function () { isBusy = false; }
    );
  }

  window.addEventListener("load", function () { setTimeout(handOver, 5000); });
  window.addEventListener("blur", handOver);
  window.addEventListener("pagehide", handOver);
  setInterval(handOver, 60000);
})
