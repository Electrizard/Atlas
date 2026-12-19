import { isTauri } from "@tauri-apps/api/core";

// Keep the browser demo separate from the desktop workspace and its IPC.
if (isTauri()) {
  void import("./main");
} else {
  window.location.replace(new URL("./site/index.html", document.baseURI));
}
