/* Curves, drawn with Chart.js. The server sends the points and their texts, already written.
 * Nothing is calculated here: values become numbers only to be placed.
 *
 * A curve of days has an "origin" (date of the first one) and a "label" (latest value). That of a
 * loan has instead "labels" (text of the axis for each point), "step" (points between two marks)
 * and "from_zero". "data-bars": one bar per year, interest above principal.
 *
 * The colours come from theme.css. They are read again, and the curve drawn again, when the
 * theme of the page changes. */
(function () {
  "use strict";

  var charts = [];
  var isTableOpen = false;
  var language = document.documentElement.lang === "fr" ? "fr-FR" : "en-GB";
  var largeScreen = window.matchMedia("(min-width: 768px)");

  // Day number: "23 Nov" or "Nov 2026". In UTC, so that a clock change never moves a day.
  function dateLabel(origin, day, isLong) {
    var date = new Date(origin + "T00:00:00Z");
    date.setUTCDate(date.getUTCDate() + day);
    var format = isLong ? { month: "short", year: "numeric" } : { day: "numeric", month: "short" };
    return date.toLocaleDateString(language, Object.assign({ timeZone: "UTC" }, format));
  }

  // Vertical line under the finger or the mouse.
  var marker = {
    id: "marker",
    afterDatasetsDraw: function (chart) {
      var active = chart.tooltip ? chart.tooltip.getActiveElements() : [];
      if (!active.length) return;
      var x = active[0].element.x;
      chart.ctx.save();
      chart.ctx.strokeStyle = chart.options.color;
      chart.ctx.lineWidth = 1;
      chart.ctx.beginPath();
      chart.ctx.moveTo(x, chart.chartArea.top);
      chart.ctx.lineTo(x, chart.chartArea.bottom);
      chart.ctx.stroke();
      chart.ctx.restore();
    }
  };

  // Latest value at the end of the curve, and name of the line of the average cost.
  function labels(data, style) {
    var bold = "600 12px " + style.fontFamily;

    function width(ctx) {
      ctx.save();
      ctx.font = bold;
      var measured = ctx.measureText(data.label).width + 14;
      ctx.restore();
      return measured;
    }

    return {
      id: "labels",
      width: width,
      afterDatasetsDraw: function (chart) {
        var ctx = chart.ctx;
        var area = chart.chartArea;
        ctx.save();
        ctx.textBaseline = "middle";
        ctx.textAlign = "left";
        if (data.average_cost_text) {
          var y = chart.scales.y.getPixelForValue(Number(data.average_cost));
          ctx.font = "12px " + style.fontFamily;
          ctx.fillStyle = chart.options.color;
          ctx.fillText(data.average_cost_text, area.left + 4, y - 10 < area.top ? y + 10 : y - 10);
        }
        if (largeScreen.matches) {
          var points = chart.getDatasetMeta(0).data;
          var top = Math.min(Math.max(points[points.length - 1].y, area.top + 11), area.bottom - 11);
          ctx.font = bold;
          ctx.fillStyle = style.getPropertyValue("--selected").trim();
          ctx.beginPath();
          ctx.roundRect(area.right + 8, top - 11, width(ctx), 22, 6);
          ctx.fill();
          ctx.fillStyle = style.getPropertyValue("--on-selected").trim();
          ctx.fillText(data.label, area.right + 15, top);
        }
        ctx.restore();
      }
    };
  }

  function format(data) {
    var number = new Intl.NumberFormat(language, { maximumSignificantDigits: 6 });
    return function (value) {
      var sign = value < 0 ? "\u2212" : "";
      var digits = number.format(Math.abs(value));
      return sign + (data.unit_first ? data.unit + digits : digits + "\u00a0" + data.unit);
    };
  }

  function tooltip(style, options) {
    function color(name) { return style.getPropertyValue(name).trim(); }
    return Object.assign({
      displayColors: false,
      backgroundColor: color("--recess"),
      borderColor: color("--line"),
      borderWidth: 1,
      titleColor: color("--ink"),
      bodyColor: color("--ink")
    }, options);
  }

  function dashedLine(points, color) {
    return {
      data: points,
      borderColor: color,
      borderWidth: 1.5,
      borderDash: [6, 4],
      // One point alone does not make a line: it is shown.
      pointRadius: points.length === 1 ? 3 : 0,
      pointBackgroundColor: color,
      pointHoverRadius: 0,
      pointHitRadius: 0
    };
  }

  function draw(canvas) {
    var source = document.getElementById(canvas.getAttribute("data-curve"));
    if (!source) return;
    var data = JSON.parse(source.textContent);
    var style = getComputedStyle(canvas);
    function color(name) { return style.getPropertyValue(name).trim(); }
    var line = color("--curve-line");
    var grid = color("--curve-grid");
    var text = style.color;
    var points = data.points.map(function (p) { return { x: p.day, y: Number(p.value) }; });
    var last = points[points.length - 1].x;
    var end = data.label ? labels(data, style) : null;

    var lines = [{
      data: points,
      borderColor: line,
      backgroundColor: color("--curve-fill"),
      borderWidth: 2.5,
      clip: 8, // The first and the last point stay whole at the edge.
      fill: "start",
      // Incomplete day: an empty diamond, visible while the other points are hidden.
      pointStyle: data.points.map(function (p) { return p.is_complete ? "circle" : "rectRot"; }),
      pointRadius: data.points.map(function (p, rank) {
        if (!p.is_complete) return 5;
        if (!end) return points.length <= 40 ? 2 : 0;
        return rank === points.length - 1 ? 4 : 0;
      }),
      pointBackgroundColor: data.points.map(function (p) {
        return p.is_complete ? line : "transparent";
      }),
      pointHoverRadius: 5,
      pointHitRadius: 12
    }];
    if (data.average_cost !== null) {
      var cost = Number(data.average_cost);
      lines.push(dashedLine([{ x: 0, y: cost }, { x: last, y: cost }], text));
    }
    if (data.reference) {
      var reference = [];
      data.reference.forEach(function (p, rank) {
        if (p) reference.push({ x: points[rank].x, y: Number(p.value) });
      });
      lines.push(dashedLine(reference, text));
    }

    charts.push(new Chart(canvas, {
      type: "line",
      data: { datasets: lines },
      plugins: end ? [marker, end] : [marker],
      options: {
        color: text,
        font: { family: style.fontFamily, size: 12 },
        animation: false,
        responsive: true,
        maintainAspectRatio: false,
        parsing: false,
        locale: language,
        interaction: { mode: "nearest", axis: "x", intersect: false },
        scales: {
          x: {
            type: "linear",
            min: 0,
            max: last,
            grid: { display: false },
            border: { color: grid },
            ticks: {
              color: text,
              align: end ? "inner" : "center",
              // "Dec 2025" five times is too wide for a phone: the names covered each other.
              maxTicksLimit: data.labels ? 7 : last > 300 && !largeScreen.matches ? 4 : 5,
              precision: 0,
              stepSize: data.step,
              // No forced mark on the last day: it covered the one before.
              includeBounds: false,
              maxRotation: 0,
              autoSkipPadding: 16,
              callback: function (value) {
                if (data.labels) return value % data.step === 0 ? data.labels[value] : "";
                return Number.isInteger(value) ? dateLabel(data.origin, value, last > 300) : "";
              }
            }
          },
          y: {
            position: end ? "right" : "left",
            beginAtZero: !!data.from_zero,
            // Room for the label, drawn over the scale.
            afterFit: function (axis) {
              if (end && largeScreen.matches) axis.width = Math.max(axis.width, end.width(axis.ctx) + 8);
            },
            grace: data.from_zero ? 0 : "5%", // The line of the average cost stays away from the edge.
            grid: { color: grid },
            border: { display: false },
            ticks: {
              color: text,
              maxTicksLimit: 5,
              callback: format(data)
            }
          }
        },
        plugins: {
          legend: { display: false },
          tooltip: tooltip(style, {
            // The dashed lines are told in the text of the main point.
            filter: function (item) { return item.datasetIndex === 0; },
            callbacks: {
              title: function (items) {
                return items.length ? data.points[items[0].dataIndex].date : "";
              },
              label: function (item) {
                var point = data.points[item.dataIndex];
                var main = point.text + (point.is_complete ? "" : data.incomplete_text);
                var other = data.reference && data.reference[item.dataIndex];
                return other ? [main].concat(other.text) : main;
              }
            }
          })
        }
      }
    }));
  }

  function drawBars(canvas) {
    var source = document.getElementById(canvas.getAttribute("data-bars"));
    if (!source) return;
    var data = JSON.parse(source.textContent);
    var style = getComputedStyle(canvas);
    function color(name) { return style.getPropertyValue(name).trim(); }

    charts.push(new Chart(canvas, {
      type: "bar",
      data: {
        labels: data.labels,
        datasets: [{
          data: data.principal.map(Number),
          backgroundColor: color("--cat-1"),
          // A thin line of the background colour between the two parts.
          borderColor: color("--background"),
          borderWidth: { top: 2 },
          maxBarThickness: 24
        }, {
          data: data.interest.map(Number),
          backgroundColor: color("--cat-3"),
          borderRadius: { topLeft: 3, topRight: 3 },
          maxBarThickness: 24
        }]
      },
      options: {
        color: style.color,
        font: { family: style.fontFamily, size: 12 },
        animation: false,
        responsive: true,
        maintainAspectRatio: false,
        locale: language,
        interaction: { mode: "index", intersect: false },
        scales: {
          x: {
            stacked: true,
            grid: { display: false },
            border: { color: color("--curve-grid") },
            ticks: { color: style.color, maxRotation: 0, autoSkipPadding: 12 }
          },
          y: {
            stacked: true,
            beginAtZero: true,
            grid: { color: color("--curve-grid") },
            border: { display: false },
            ticks: { color: style.color, maxTicksLimit: 5, callback: format(data) }
          }
        },
        plugins: {
          legend: { display: false },
          tooltip: tooltip(style, {
            // One entry per year: its texts describe the whole bar.
            filter: function (item) { return item.datasetIndex === 0; },
            callbacks: {
              title: function (items) { return items.length ? data.titles[items[0].dataIndex] : ""; },
              label: function (item) { return data.texts[item.dataIndex]; }
            }
          })
        }
      }
    }));
  }

  function drawAll() {
    if (!window.Chart) return;
    // The axes and the tooltips do not take the font given to the chart.
    Chart.defaults.font.family = getComputedStyle(document.body).fontFamily;
    charts.forEach(function (chart) { chart.destroy(); });
    charts = [];
    document.querySelectorAll("canvas[data-curve]").forEach(draw);
    document.querySelectorAll("canvas[data-bars]").forEach(drawBars);
    var table = document.getElementById("curve-values");
    if (table && isTableOpen) table.open = true;
  }

  // After HTMX replaced a part of the page, only when the curve is a new one.
  function drawIfReplaced() {
    var known = charts.map(function (chart) { return chart.canvas; });
    var present = Array.from(document.querySelectorAll("canvas[data-curve], canvas[data-bars]"));
    var isSame = known.length === present.length && present.every(function (canvas) {
      return known.indexOf(canvas) !== -1;
    });
    if (!isSame) drawAll();
  }

  drawAll();
  document.addEventListener("htmx:afterSwap", drawIfReplaced);
  document.addEventListener("htmx:oobAfterSwap", drawIfReplaced);

  // "toggle" does not bubble: caught on its way down.
  document.addEventListener("toggle", function (event) {
    if (event.target.id === "curve-values" && event.target.isConnected) {
      isTableOpen = event.target.open;
    }
  }, true);

  new MutationObserver(drawAll).observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["data-bs-theme"]
  });
})();
