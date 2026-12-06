/** True when running inside the macOS build (WKWebView reports a Mac platform). */
export const IS_MAC: boolean =
  typeof navigator !== "undefined" &&
  /Mac/.test(navigator.platform || navigator.userAgent || "");
