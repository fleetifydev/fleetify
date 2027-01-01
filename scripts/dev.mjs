#!/usr/bin/env node
// Builds this system's app and runs it: the SwiftUI app on a Mac, the GPUI app on
// Windows and Linux. What follows `npm run dev --` goes to the app's own script.

await import(process.platform === "darwin" ? "./native/macos-app.mjs" : "./native/gpui-app.mjs");
