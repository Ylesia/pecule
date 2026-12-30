/* Forms of the three simulators. No calculation here: the server does them all, and ignores the
 * fields that are hidden. Without JavaScript, everything is shown. */

/* A group of buttons, each showing its panel. With data-remember, the choice is copied in the
 * hidden field of that name: it goes with each calculation, and the server shows the same panel
 * in the new results. */
(function () {
  "use strict";

  function remember(name, value) {
    var field = document.querySelector('input[type="hidden"][name="' + name + '"]');
    if (field) field.value = value;
  }

  function choose(tab) {
    tab.closest('[role="tablist"]').querySelectorAll('[role="tab"]').forEach(function (other) {
      var panel = document.getElementById(other.getAttribute("aria-controls"));
      other.setAttribute("aria-selected", String(other === tab));
      if (panel) panel.toggleAttribute("data-not-chosen", other !== tab);
    });
    if (tab.dataset.remember) remember(tab.dataset.remember, tab.dataset.value);
  }

  document.addEventListener("click", function (event) {
    var tab = event.target.closest && event.target.closest('[role="tab"]');
    if (tab) choose(tab);
  });

  document.addEventListener("keydown", function (event) {
    var tab = event.target.closest && event.target.closest('[role="tab"]');
    var move = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (!tab || !move) return;
    var tabs = Array.from(tab.closest('[role="tablist"]').querySelectorAll('[role="tab"]'));
    var next = tabs[(tabs.indexOf(tab) + move + tabs.length) % tabs.length];
    event.preventDefault();
    next.focus();
    choose(next);
  });

  // A folded section keeps its state the same way. "toggle" does not bubble: caught on its way
  // down.
  document.addEventListener("toggle", function (event) {
    var section = event.target;
    if (section.tagName !== "DETAILS" || !section.isConnected || !section.dataset.remember) return;
    remember(section.dataset.remember, section.open ? "1" : "");
  }, true);
})();

/* Fields and sections shown according to a choice.
 *
 * data-visible-if="field:value1,value2": shown only when the field has one of these values. ";"
 * joins two conditions, "|" separates two possibilities. data-child="n": shown when the
 * household has at least n young children. */
(function () {
  "use strict";

  var form = document.querySelector("form[data-conditional-fields]");
  if (!form) return;
  var children = form.elements.children_under_6;

  function isMet(condition) {
    var rule = condition.split(":");
    var field = form.elements[rule[0]];
    return !!field && rule[1].split(",").indexOf(field.value) !== -1;
  }

  function apply() {
    form.querySelectorAll("[data-visible-if]").forEach(function (element) {
      element.hidden = !element.dataset.visibleIf.split("|").some(function (group) {
        return group.split(";").every(isMet);
      });
    });
    // "(purchase)" after a title: only for a page without JavaScript.
    form.querySelectorAll(".situation-note").forEach(function (note) { note.hidden = true; });
  }

  function applyChildren() {
    var count = parseInt(children.value, 10) || 0;
    form.querySelectorAll("[data-child]").forEach(function (field) {
      field.hidden = Number(field.dataset.child) > count;
    });
  }

  apply();
  form.addEventListener("change", apply);
  if (children) {
    applyChildren();
    children.addEventListener("input", applyChildren);
  }

  // The lender requires an insurance for a mortgage, rarely for another loan. The box follows
  // the kind of loan, and can still be changed after.
  form.addEventListener("change", function (event) {
    if (event.target.name !== "loan_kind") return;
    form.elements.insurance_required.checked = event.target.value === "mortgage";
  });
})();

/* A list that opens the chosen scenario at once. */
(function () {
  "use strict";

  document.addEventListener("change", function (event) {
    if (event.target.hasAttribute("data-send-at-once")) event.target.form.submit();
  });
})();

/* What is refused is seen in the form.
 *
 * A calculation replaces only the results. They hold the refused fields (#field-mistakes): each
 * message is written under its field, and the sections around it open. Only for a NEW mistake: a
 * section that someone closed does not open again at each key. */
(function () {
  "use strict";

  var known = {};

  function places() {
    return document.querySelectorAll("[data-mistake-of]");
  }

  places().forEach(function (place) {
    if (place.textContent) known[place.dataset.mistakeOf] = true;
  });

  document.addEventListener("htmx:afterSwap", function (event) {
    if (event.detail.target.id !== "results") return;
    var data = document.getElementById("field-mistakes");
    var mistakes = data ? JSON.parse(data.textContent) : {};
    places().forEach(function (place) {
      var name = place.dataset.mistakeOf;
      var field = document.getElementById(name);
      place.textContent = mistakes[name] || "";
      if (field && mistakes[name]) field.setAttribute("aria-invalid", "true");
      else if (field) field.removeAttribute("aria-invalid");
      if (!mistakes[name] || known[name]) return;
      for (var section = place.closest("details"); section; section = section.parentElement.closest("details")) {
        section.open = true;
      }
    });
    known = mistakes;
  });
})();
