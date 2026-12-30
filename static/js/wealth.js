/* Wealth page. */

/* Asks the dashboard again every minute while the page is visible. Not under someone reading an
 * explanation: it would close. */
(function () {
  "use strict";

  setInterval(function () {
    if (document.visibilityState !== "visible" || document.querySelector(":popover-open")) return;
    var dashboard = document.getElementById("dashboard");
    if (dashboard) htmx.trigger(dashboard, "refresh");
  }, 60000);
})();

/* Detail of a holding. It is already in the page, hidden: here, it is copied. Mouse and keyboard:
 * a box next to the line. Touch: a sheet at the bottom. The last pointer used decides, not the
 * width of the screen. Without JavaScript, the line is a link to the asset. */
(function () {
  "use strict";

  var tip = document.getElementById("holding-tip");
  var sheet = document.getElementById("holding-sheet");
  if (!tip || !sheet) return;

  var MARGIN = 8;
  var link = null; // Line whose box is open.
  var timer = null;
  var isTouch = false;

  function linkOf(target) {
    var row = target.closest && target.closest(".holding-row");
    return row && row.querySelector("[data-holding]");
  }

  function copy(source) {
    var detail = document.getElementById(source.id + "-detail").cloneNode(true);
    detail.removeAttribute("id");
    detail.hidden = false;
    return detail;
  }

  // Under the line, or else above it; always inside the screen.
  function place(x) {
    var row = link.closest(".holding-row").getBoundingClientRect();
    var top = row.bottom - 4;
    if (top + tip.offsetHeight > window.innerHeight - MARGIN) top = row.top + 4 - tip.offsetHeight;
    top = Math.min(top, window.innerHeight - MARGIN - tip.offsetHeight);
    var left = Math.min(x, document.documentElement.clientWidth - MARGIN - tip.offsetWidth);
    tip.style.top = Math.max(top, MARGIN) + "px";
    tip.style.left = Math.max(left, MARGIN) + "px";
  }

  function hide() {
    clearTimeout(timer);
    if (link) link.removeAttribute("aria-describedby");
    link = null;
    tip.hidden = true;
  }

  function show(next, x) {
    clearTimeout(timer);
    if (next === link) return;
    hide();
    link = next;
    tip.replaceChildren(copy(link));
    tip.hidden = false;
    link.setAttribute("aria-describedby", "holding-tip");
    place(x === undefined ? link.getBoundingClientRect().left : x);
  }

  // A short wait: the mouse may only cross the page, or go to the box.
  function soon(action) {
    clearTimeout(timer);
    timer = setTimeout(action, 150);
  }

  document.addEventListener("pointerdown", function (event) {
    isTouch = event.pointerType !== "mouse";
    if (isTouch) hide();
  }, true);

  document.addEventListener("pointerover", function (event) {
    if (event.pointerType !== "mouse") return;
    isTouch = false;
    if (tip.contains(event.target)) {
      clearTimeout(timer);
      return;
    }
    var pointed = linkOf(event.target);
    if (pointed && pointed === link) {
      clearTimeout(timer);
    } else if (pointed) {
      soon(function () { if (pointed.isConnected) show(pointed, event.clientX + 12); });
    } else if (!link || link !== document.activeElement) {
      soon(hide);
    }
  });

  document.addEventListener("focusin", function (event) {
    if (event.target.hasAttribute("data-holding") && event.target.matches(":focus-visible")) {
      show(event.target);
    } else if (link) {
      hide();
    }
  });
  document.addEventListener("focusout", function (event) { if (event.target === link) hide(); });
  document.addEventListener("keydown", function (event) { if (event.key === "Escape") hide(); });
  window.addEventListener("scroll", hide, { passive: true });
  window.addEventListener("resize", hide);

  // The line is replaced every minute: the box follows the new one, at the same place.
  document.addEventListener("htmx:afterSwap", function () {
    if (!link || link.isConnected) return;
    var next = document.getElementById(link.id);
    var left = parseFloat(tip.style.left);
    hide();
    if (next && next.offsetParent) show(next, left);
  });

  function openSheet(source) {
    var row = source.closest(".holding-row");
    function fill(name, elements) {
      var place = sheet.querySelector("[" + name + "]");
      place.replaceChildren.apply(place, elements);
    }
    fill("data-icon", [row.querySelector(".item-icon").cloneNode(true)]);
    sheet.querySelector("#sheet-name").textContent = source.textContent;
    fill("data-value", Array.from(row.querySelector(".row-value").cloneNode(true).childNodes));
    fill("data-detail", [copy(source)]);
    sheet.querySelector("[data-asset-link]").href = source.href;
    sheet.querySelector("[data-edit-link]").href = source.dataset.edit;
    sheet.showModal();
  }

  document.addEventListener("click", function (event) {
    var touched = event.target.closest("[data-holding]");
    if (touched && isTouch && !event.ctrlKey && !event.metaKey) {
      event.preventDefault();
      openSheet(touched);
    } else if (event.target === sheet || event.target.closest("[data-close]")) {
      sheet.close(); // The dark background belongs to the dialog.
    }
  });
  document.addEventListener("keydown", function (event) {
    if (event.key === "Enter") isTouch = false; // Keyboard plugged into a tablet.
  }, true);
})();
