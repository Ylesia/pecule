/* Small helpers of the pages. No calculation here: the server does them all. */
(function () {
  "use strict";

  function closest(event, selector) {
    return event.target.closest ? event.target.closest(selector) : null;
  }

  // "±": adds or removes the minus sign of an amount.
  document.addEventListener("click", function (event) {
    var button = closest(event, "[data-reverse]");
    if (!button) return;
    var field = document.getElementById(button.dataset.reverse);
    field.value = /^[-\u2212]/.test(field.value) ? field.value.slice(1) : "-" + field.value;
    field.focus();
  });

  // A button that shows or hides the element it names.
  document.addEventListener("click", function (event) {
    var button = closest(event, "[data-toggle]");
    if (!button) return;
    var element = document.getElementById(button.dataset.toggle);
    element.hidden = !element.hidden;
    button.setAttribute("aria-expanded", String(!element.hidden));
  });

  // Entry page: the arrows change the month field, and the list follows. It starts from the
  // field, not from the link: two quick clicks move two months, and what is typed stays.
  document.addEventListener("click", function (event) {
    var arrow = closest(event, "[data-move-month]");
    var field = document.querySelector('#entry-form input[name="month"]');
    if (!arrow || !field || event.ctrlKey || event.metaKey || event.shiftKey) return;
    var month = /^(\d{4})-(\d{2})$/.exec(field.value);
    if (!month) return; // Empty or incomplete: the link does the work.
    event.preventDefault();
    var rank = Number(month[1]) * 12 + Number(month[2]) - 1 + Number(arrow.dataset.moveMonth);
    field.value = String(Math.floor(rank / 12)).padStart(4, "0") + "-"
      + String((rank % 12) + 1).padStart(2, "0");
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });

  // New subscription: the proposed reminder follows the frequency, until someone changes it.
  document.addEventListener("change", function (event) {
    var form = event.target.form;
    if (!form || !form.hasAttribute("data-suggest-reminder")) return;
    if (event.target.name === "reminder_days") {
      form.removeAttribute("data-suggest-reminder");
    } else if (event.target.name === "frequency") {
      form.elements.reminder_days.value = event.target.selectedOptions[0].dataset.reminder;
    }
  });

  // A question added to a form must be seen.
  var question = document.querySelector("[data-show-at-once]");
  if (question) question.scrollIntoView({ block: "center" });
})();

/* What is open stays open when HTMX replaces a part of the page. The elements marked
 * data-keep-open stay so after a reload too, until the tab is closed.
 * Before the script of the hidden rows, which measures the page once everything is open again. */
(function () {
  "use strict";

  var KEY = "pecule-open";
  var opened = [];
  var focus = "";

  function saved() {
    try {
      return JSON.parse(sessionStorage.getItem(KEY)) || [];
    } catch (error) {
      return []; // Storage blocked or unreadable: everything is closed.
    }
  }

  function open(ids) {
    ids.forEach(function (id) {
      var element = document.getElementById(id);
      if (element && element.tagName === "DETAILS") element.open = true;
    });
  }

  open(saved());

  // "toggle" does not bubble: caught on its way down.
  document.addEventListener("toggle", function (event) {
    var element = event.target;
    if (!element.isConnected || !element.hasAttribute || !element.hasAttribute("data-keep-open")) return;
    var ids = saved().filter(function (id) { return id !== element.id; });
    if (element.open) ids.push(element.id);
    try {
      sessionStorage.setItem(KEY, JSON.stringify(ids));
    } catch (error) {
      /* Open until the next reload. */
    }
  }, true);

  document.addEventListener("htmx:beforeSwap", function () {
    focus = document.activeElement.id;
    opened = Array.from(document.querySelectorAll("details[id][open]")).map(function (element) {
      return element.id;
    });
  });
  document.addEventListener("htmx:afterSwap", function () {
    open(opened);
    // HTMX gives the focus back too early for an element that was still folded.
    var element = focus && document.getElementById(focus);
    if (element && element !== document.activeElement) element.focus({ preventScroll: true });
  });
})();

/* Hide a row for a moment, on the month and the subscriptions pages. This only notes which rows
 * are hidden, by enabling their field "hidden"; the server calculates again and sends the zone. */
(function () {
  "use strict";

  function fields(zone) {
    return zone.querySelectorAll('input[name="hidden"]');
  }

  function isZone(element) {
    return !!element && !!element.hasAttribute && element.hasAttribute("data-hiding-zone");
  }

  // On its way down: the field changes before HTMX prepares its request.
  document.addEventListener("click", function (event) {
    if (!event.target.closest) return;
    var eye = event.target.closest("[data-hide]");
    var all = event.target.closest("[data-show-all]");
    if (eye) {
      var field = eye.parentElement.querySelector('input[name="hidden"]');
      field.disabled = !field.disabled;
    } else if (all) {
      fields(all.closest("[data-hiding-zone]")).forEach(function (f) { f.disabled = true; });
    }
  }, true);

  // Failed: the screen did not change, so the fields go back to what it shows.
  ["htmx:responseError", "htmx:sendError"].forEach(function (name) {
    document.addEventListener(name, function (event) {
      if (!isZone(event.detail.target)) return;
      fields(event.detail.target).forEach(function (f) { f.disabled = f.dataset.counts === "yes"; });
    });
  });

  // The notice pushes the list down: the eye just touched stays at the same place on the screen.
  var mark = null;

  function top(id) {
    var element = id && document.getElementById(id);
    return element ? element.getBoundingClientRect().top : null;
  }

  document.addEventListener("htmx:beforeSwap", function (event) {
    if (!isZone(event.detail.target)) return;
    var id = event.detail.requestConfig.elt.id;
    mark = { id: id, top: top(id) };
  });
  document.addEventListener("htmx:afterSwap", function (event) {
    if (!isZone(event.detail.target) || !mark) return;
    var now = top(mark.id);
    if (now !== null && mark.top !== null) {
      // "instant": Bootstrap makes scrolling smooth, the row would slide under the finger.
      window.scrollBy({ top: now - mark.top, behavior: "instant" });
    }
    mark = null;
  });
})();

/* Year page: the summary and the categories scroll sideways together. */
(function () {
  "use strict";

  var frames = Array.from(document.querySelectorAll("[data-scroll-together]"));

  function follow(source) {
    frames.forEach(function (frame) {
      if (frame !== source && frame.scrollLeft !== source.scrollLeft) {
        frame.scrollLeft = source.scrollLeft;
      }
    });
  }

  if (frames.length < 2) return;
  frames.forEach(function (frame) {
    // A folded frame goes back to zero: it must not move the other one.
    frame.addEventListener("scroll", function () { if (frame.clientWidth) follow(frame); });
  });
  frames[0].closest("details").addEventListener("toggle", function (event) {
    if (event.target.open) follow(frames[1]);
  });
})();

/* Explanation behind an "i": under its button, or above when there is no room. */
(function () {
  "use strict";

  var MARGIN = 8;

  document.addEventListener("toggle", function (event) {
    var box = event.target;
    if (event.newState !== "open" || !box.classList.contains("info-box")) return;
    var button = document.querySelector('[popovertarget="' + box.id + '"]').getBoundingClientRect();
    var top = button.bottom + MARGIN;
    if (top + box.offsetHeight > window.innerHeight - MARGIN) {
      top = button.top - MARGIN - box.offsetHeight;
    }
    var left = Math.min(button.left, document.documentElement.clientWidth - MARGIN - box.offsetWidth);
    box.style.inset = "auto";
    box.style.margin = "0";
    box.style.top = Math.max(top, MARGIN) + "px";
    box.style.left = Math.max(left, MARGIN) + "px";
  }, true);

  // The box does not follow the page: it closes.
  window.addEventListener("scroll", function () {
    document.querySelectorAll(".info-box:popover-open").forEach(function (box) { box.hidePopover(); });
  }, { passive: true });
})();

/* Keyboard: the element reached stays visible above the tabs of the phone. Safari does not
 * follow "scroll-padding" from one field to the next. */
(function () {
  "use strict";

  document.addEventListener("focusin", function (event) {
    var element = event.target;
    if (!element.closest("main") || !element.matches(":focus-visible")) return;
    requestAnimationFrame(function () {
      element.scrollIntoView({ block: "nearest", inline: "nearest" });
    });
  });
})();
