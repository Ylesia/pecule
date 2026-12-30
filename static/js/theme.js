/* Dark theme (default) or light, kept on the device.
 * Loaded in <head> without "defer", after the style sheets: the theme is set before the page shows. */
(function () {
  "use strict";

  var KEY = "pecule-theme";
  var root = document.documentElement;

  // Private browsing or blocked storage: reading and writing can fail. The dark theme remains.
  function savedTheme() {
    try {
      return localStorage.getItem(KEY);
    } catch (error) {
      return null;
    }
  }

  function save(theme) {
    try {
      localStorage.setItem(KEY, theme);
    } catch (error) {
      /* The theme still changes, until the next page. */
    }
  }

  function apply(theme) {
    root.setAttribute("data-bs-theme", theme);
    // Browser bar on a phone: same colour as the page.
    var background = getComputedStyle(root).getPropertyValue("--background").trim();
    document.querySelector('meta[name="theme-color"]').setAttribute("content", background);
  }

  apply(savedTheme() === "light" ? "light" : "dark");

  document.addEventListener("click", function (event) {
    if (!event.target.closest || !event.target.closest("[data-toggle-theme]")) return;
    var theme = root.getAttribute("data-bs-theme") === "light" ? "dark" : "light";
    apply(theme);
    save(theme);
  });
})();
