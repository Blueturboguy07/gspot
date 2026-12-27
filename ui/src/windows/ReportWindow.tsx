// The page in its own small window, for the time before the sign-in. Closing the page closes the window;
// Rust only hides it while the sign-in window is there, so the text stays.
import { useEffect } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { setupReport } from "../lib/report";

export function ReportWindow() {
  useEffect(() => {
    let watch: MutationObserver | undefined;
    void setupReport().then(() => {
      PublikReport.openReport();
      watch = new MutationObserver(() => {
        if (!document.querySelector("publik-report")) void getCurrentWindow().close();
      });
      watch.observe(document.body, { childList: true });
    });
    return () => watch?.disconnect();
  }, []);
  return null;
}
