/* Pure ES5 2D Canvas line chart engine for MintDeck (compatible with iOS 9 Safari & WebKitGTK). */
(function (global) {
  "use strict";

  function formatValue(val, unit) {
    if (val === null || val === undefined || isNaN(val)) {
      return "—";
    }
    if (unit === "%") {
      return val.toFixed(1) + "%";
    }
    if (unit === "°C" || unit === "C") {
      return val.toFixed(1) + " °C";
    }
    if (unit === "GHz") {
      return val.toFixed(2) + " GHz";
    }
    if (unit === "bytes/sec" || unit === "bytes") {
      var suffix = unit === "bytes/sec" ? "/s" : "";
      if (val < 1024) {
        return Math.round(val) + " B" + suffix;
      }
      if (val < 1048576) {
        return (val / 1024).toFixed(1) + " KB" + suffix;
      }
      if (val < 1073741824) {
        return (val / 1048576).toFixed(1) + " MB" + suffix;
      }
      return (val / 1073741824).toFixed(2) + " GB" + suffix;
    }
    return val.toFixed(1) + (unit ? (" " + unit) : "");
  }

  function pad2(n) {
    return n < 10 ? ("0" + n) : String(n);
  }

  function formatTimeLabel(tsMs, rangeMs) {
    var d = new Date(tsMs);
    var hhmm = pad2(d.getHours()) + ":" + pad2(d.getMinutes());
    if (rangeMs <= 120000) {
      return hhmm + ":" + pad2(d.getSeconds());
    }
    if (rangeMs > 86400000) {
      return pad2(d.getDate()) + "/" + pad2(d.getMonth() + 1) + " " + hhmm;
    }
    return hhmm;
  }

  function summarizeSeries(series) {
    if (!series || !series.points || series.points.length === 0) {
      return null;
    }
    var lastAvg = null;
    var minVal = null;
    var maxVal = null;
    var pts = series.points;
    for (var i = 0; i < pts.length; i++) {
      var p = pts[i];
      if (p.avg_value !== null && p.avg_value !== undefined && !isNaN(p.avg_value)) {
        lastAvg = p.avg_value;
      }
      var mn = (p.min_value !== null && p.min_value !== undefined) ? p.min_value : p.avg_value;
      var mx = (p.max_value !== null && p.max_value !== undefined) ? p.max_value : p.avg_value;
      if (mn !== null && mn !== undefined && !isNaN(mn)) {
        minVal = minVal === null ? mn : Math.min(minVal, mn);
      }
      if (mx !== null && mx !== undefined && !isNaN(mx)) {
        maxVal = maxVal === null ? mx : Math.max(maxVal, mx);
      }
    }
    if (lastAvg === null && minVal === null && maxVal === null) {
      return null;
    }
    return {
      lastAvg: lastAvg,
      minVal: minVal,
      maxVal: maxVal,
      unit: series.unit || "",
      downsampled: !!series.downsampled
    };
  }

  function computeBounds(seriesList, fixedMin, fixedMax) {
    var minY = fixedMin !== null && fixedMin !== undefined ? fixedMin : null;
    var maxY = fixedMax !== null && fixedMax !== undefined ? fixedMax : null;
    var hasData = false;

    for (var s = 0; s < seriesList.length; s++) {
      var pts = seriesList[s].points || [];
      for (var i = 0; i < pts.length; i++) {
        var v = pts[i].avg_value;
        if (v !== null && v !== undefined && !isNaN(v)) {
          hasData = true;
          if (fixedMin === null || fixedMin === undefined) {
            minY = minY === null ? v : Math.min(minY, v);
          }
          if (fixedMax === null || fixedMax === undefined) {
            maxY = maxY === null ? v : Math.max(maxY, v);
          }
        }
      }
    }

    if (!hasData) {
      return { hasData: false, minY: 0, maxY: 100 };
    }

    if (minY === maxY) {
      if (minY === 0) {
        maxY = 1;
      } else {
        minY = Math.max(0, minY * 0.9);
        maxY = maxY * 1.1;
      }
    } else if (fixedMax === null || fixedMax === undefined) {
      var pad = (maxY - minY) * 0.08;
      if (fixedMin === null || fixedMin === undefined) {
        minY = Math.max(0, minY - pad);
      }
      maxY = maxY + pad;
    }

    return { hasData: true, minY: minY, maxY: maxY };
  }

  function renderLineChart(canvas, opts) {
    if (!canvas || !canvas.getContext) {
      return;
    }
    var ctx = canvas.getContext("2d");
    if (!ctx) {
      return;
    }

    var cssW = canvas.clientWidth || 320;
    var cssH = canvas.clientHeight || 160;
    var dpr = global.devicePixelRatio || 1;
    if (dpr < 1) { dpr = 1; }
    if (dpr > 3) { dpr = 3; }

    var targetW = Math.round(cssW * dpr);
    var targetH = Math.round(cssH * dpr);
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, cssW, cssH);

    var isLight = opts.theme === "light";
    var gridColor = isLight ? "#e1e7ef" : "#252c36";
    var textColor = isLight ? "#526071" : "#9aa5b5";
    var emptyColor = isLight ? "#6c7a89" : "#8b949e";

    var seriesList = opts.seriesList || [];
    var bounds = computeBounds(seriesList, opts.fixedMin, opts.fixedMax);
    var padLeft = 52;
    var padRight = 12;
    var padTop = 18;
    var padBottom = 24;
    var plotW = Math.max(40, cssW - padLeft - padRight);
    var plotH = Math.max(30, cssH - padTop - padBottom);

    ctx.font = "11px sans-serif";
    ctx.textBaseline = "middle";

    if (!bounds.hasData) {
      ctx.strokeStyle = gridColor;
      ctx.lineWidth = 1;
      ctx.strokeRect(padLeft, padTop, plotW, plotH);
      ctx.fillStyle = emptyColor;
      ctx.textAlign = "center";
      ctx.fillText(opts.emptyText || "Veri yok", padLeft + plotW / 2, padTop + plotH / 2);
      return;
    }

    // Horizontal gridlines & Y labels (3 lines: top, mid, bottom)
    var yUnit = seriesList[0] && seriesList[0].unit ? seriesList[0].unit : "";
    ctx.lineWidth = 1;
    for (var g = 0; g <= 2; g++) {
      var frac = g / 2;
      var yPos = padTop + plotH * (1 - frac);
      var valAtY = bounds.minY + (bounds.maxY - bounds.minY) * frac;

      ctx.strokeStyle = gridColor;
      ctx.beginPath();
      ctx.moveTo(padLeft, yPos);
      ctx.lineTo(padLeft + plotW, yPos);
      ctx.stroke();

      ctx.fillStyle = textColor;
      ctx.textAlign = "right";
      ctx.fillText(formatValue(valAtY, yUnit), padLeft - 6, yPos);
    }

    // X-axis time labels
    var fromMs = opts.fromMs;
    var toMs = opts.toMs;
    var spanMs = Math.max(1, toMs - fromMs);
    ctx.fillStyle = textColor;
    ctx.textBaseline = "top";
    ctx.textAlign = "left";
    ctx.fillText(formatTimeLabel(fromMs, spanMs), padLeft, padTop + plotH + 6);
    ctx.textAlign = "center";
    ctx.fillText(formatTimeLabel(fromMs + spanMs / 2, spanMs), padLeft + plotW / 2, padTop + plotH + 6);
    ctx.textAlign = "right";
    ctx.fillText(formatTimeLabel(toMs, spanMs), padLeft + plotW, padTop + plotH + 6);

    // Draw each series with smooth curves, gradient fill, and live endpoint dot
    var anyDownsampled = false;
    var ySpan = Math.max(1e-9, bounds.maxY - bounds.minY);
    for (var s = 0; s < seriesList.length; s++) {
      var ser = seriesList[s];
      if (ser.downsampled) {
        anyDownsampled = true;
      }
      var pts = ser.points || [];
      if (pts.length === 0) {
        continue;
      }

      var color = ser.color || "#34d399";
      var segments = [];
      var currentSeg = [];
      for (var i = 0; i < pts.length; i++) {
        var pt = pts[i];
        var v = pt.avg_value;
        if (v === null || v === undefined || isNaN(v)) {
          if (currentSeg.length > 0) {
            segments.push(currentSeg);
            currentSeg = [];
          }
          continue;
        }
        var xRatio = (pt.recorded_at - fromMs) / spanMs;
        if (xRatio < 0) { xRatio = 0; }
        if (xRatio > 1) { xRatio = 1; }
        var x = padLeft + xRatio * plotW;
        var yRatio = (v - bounds.minY) / ySpan;
        if (yRatio < 0) { yRatio = 0; }
        if (yRatio > 1) { yRatio = 1; }
        var y = padTop + plotH * (1 - yRatio);
        currentSeg.push({ x: x, y: y });
      }
      if (currentSeg.length > 0) {
        segments.push(currentSeg);
      }

      var lastValidPt = null;
      for (var segIdx = 0; segIdx < segments.length; segIdx++) {
        var seg = segments[segIdx];
        if (seg.length === 0) { continue; }
        lastValidPt = seg[seg.length - 1];

        // Soft gradient area fill
        if (seg.length >= 2) {
          var grad = ctx.createLinearGradient(0, padTop, 0, padTop + plotH);
          grad.addColorStop(0, color + "44");
          grad.addColorStop(1, color + "00");
          ctx.save();
          ctx.beginPath();
          ctx.moveTo(seg[0].x, padTop + plotH);
          ctx.lineTo(seg[0].x, seg[0].y);
          for (var j = 1; j < seg.length - 1; j++) {
            var midX = (seg[j].x + seg[j + 1].x) / 2;
            var midY = (seg[j].y + seg[j + 1].y) / 2;
            ctx.quadraticCurveTo(seg[j].x, seg[j].y, midX, midY);
          }
          ctx.lineTo(seg[seg.length - 1].x, seg[seg.length - 1].y);
          ctx.lineTo(seg[seg.length - 1].x, padTop + plotH);
          ctx.closePath();
          ctx.fillStyle = grad;
          ctx.fill();
          ctx.restore();
        }

        // Smooth glowing stroke
        ctx.save();
        ctx.strokeStyle = color;
        ctx.lineWidth = 2.2;
        ctx.lineCap = "round";
        ctx.lineJoin = "round";
        ctx.shadowColor = color;
        ctx.shadowBlur = 8;
        ctx.beginPath();
        ctx.moveTo(seg[0].x, seg[0].y);
        for (var k = 1; k < seg.length - 1; k++) {
          var mX = (seg[k].x + seg[k + 1].x) / 2;
          var mY = (seg[k].y + seg[k + 1].y) / 2;
          ctx.quadraticCurveTo(seg[k].x, seg[k].y, mX, mY);
        }
        if (seg.length > 1) {
          ctx.lineTo(seg[seg.length - 1].x, seg[seg.length - 1].y);
        }
        ctx.stroke();
        ctx.restore();
      }

      if (lastValidPt) {
        ctx.save();
        ctx.fillStyle = color;
        ctx.shadowColor = color;
        ctx.shadowBlur = 10;
        ctx.beginPath();
        ctx.arc(lastValidPt.x, lastValidPt.y, 3.5, 0, Math.PI * 2);
        ctx.fill();
        ctx.restore();
      }
    }

    if (anyDownsampled) {
      ctx.fillStyle = textColor;
      ctx.textAlign = "right";
      ctx.textBaseline = "top";
      ctx.fillText("Downsampled (<=500)", padLeft + plotW, 2);
    }

    // Hover indicator line if hoverRatio is provided
    if (opts.hoverRatio !== null && opts.hoverRatio !== undefined) {
      var hx = padLeft + opts.hoverRatio * plotW;
      ctx.strokeStyle = textColor;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(hx, padTop);
      ctx.lineTo(hx, padTop + plotH);
      ctx.stroke();
    }
  }

  function attachHover(canvas, getState, onHoverText) {
    if (!canvas || canvas._mintdeckHoverAttached) {
      return;
    }
    canvas._mintdeckHoverAttached = true;

    canvas.onmousemove = function (ev) {
      var st = getState();
      if (!st || !st.seriesList || st.seriesList.length === 0) {
        return;
      }
      var rect = canvas.getBoundingClientRect();
      var cssW = rect.width || canvas.clientWidth || 320;
      var padLeft = 52;
      var padRight = 12;
      var plotW = Math.max(40, cssW - padLeft - padRight);
      var x = ev.clientX - rect.left;
      var ratio = (x - padLeft) / plotW;
      if (ratio < 0) { ratio = 0; }
      if (ratio > 1) { ratio = 1; }

      var targetTs = st.fromMs + ratio * Math.max(1, st.toMs - st.fromMs);
      var parts = [];
      var nearestTs = null;

      for (var s = 0; s < st.seriesList.length; s++) {
        var ser = st.seriesList[s];
        var pts = ser.points || [];
        var best = null;
        var bestDiff = null;
        for (var i = 0; i < pts.length; i++) {
          var d = Math.abs(pts[i].recorded_at - targetTs);
          if (bestDiff === null || d < bestDiff) {
            bestDiff = d;
            best = pts[i];
          }
        }
        if (best) {
          if (nearestTs === null) {
            nearestTs = best.recorded_at;
          }
          parts.push(ser.label + ": " + formatValue(best.avg_value, ser.unit));
        }
      }

      st.hoverRatio = ratio;
      renderLineChart(canvas, st);
      if (onHoverText && nearestTs !== null) {
        onHoverText(formatTimeLabel(nearestTs, st.toMs - st.fromMs) + " — " + parts.join(" | "));
      }
    };

    canvas.onmouseleave = function () {
      var st = getState();
      if (!st) {
        return;
      }
      st.hoverRatio = null;
      renderLineChart(canvas, st);
      if (onHoverText) {
        onHoverText(null);
      }
    };
  }

  function createLiveRingBuffer(maxPoints) {
    var limit = maxPoints || 60;
    var seriesMap = {};
    var lastState = {
      cpu: null,
      memory: null,
      disk: null,
      network: null,
      gpus: null
    };
    var minTs = null;
    var maxTs = null;

    function pushPoint(metricKey, source, unit, ts, val) {
      var key = metricKey + "|" + (source || "");
      if (!seriesMap[key]) {
        seriesMap[key] = {
          metric_key: metricKey,
          source: source || "",
          unit: unit,
          downsampled: false,
          points: []
        };
      }
      var numericVal = (val !== null && val !== undefined && !isNaN(val)) ? Number(val) : null;
      var pts = seriesMap[key].points;
      pts.push({
        recorded_at: ts,
        avg_value: numericVal,
        min_value: numericVal,
        max_value: numericVal
      });
      while (pts.length > limit) {
        pts.shift();
      }
    }

    function pushSnapshot(snap) {
      if (!snap) {
        return;
      }
      if (snap.cpu !== undefined && snap.cpu !== null) { lastState.cpu = snap.cpu; }
      if (snap.memory !== undefined && snap.memory !== null) { lastState.memory = snap.memory; }
      if (snap.disk !== undefined && snap.disk !== null) { lastState.disk = snap.disk; }
      if (snap.network !== undefined && snap.network !== null) { lastState.network = snap.network; }
      if (snap.gpus !== undefined && snap.gpus !== null) { lastState.gpus = snap.gpus; }

      var ts = snap.timestamp_ms || (new Date()).getTime();
      maxTs = ts;
      if (minTs === null) {
        minTs = ts;
      }

      if (lastState.cpu) {
        pushPoint("cpu.usage", "", "%", ts, lastState.cpu.total_usage_percent);
        pushPoint("cpu.temperature", "", "°C", ts, lastState.cpu.temperature_celsius);
      }
      if (lastState.memory) {
        pushPoint("memory.usage_percent", "", "%", ts, lastState.memory.usage_percent);
      }
      if (lastState.disk) {
        pushPoint("disk.read_speed", "disk:total", "bytes/sec", ts, lastState.disk.read_bytes_per_sec);
        pushPoint("disk.write_speed", "disk:total", "bytes/sec", ts, lastState.disk.write_bytes_per_sec);
      }
      if (lastState.network) {
        var totalRx = 0;
        var totalTx = 0;
        var hasRx = false;
        var hasTx = false;
        for (var i = 0; i < lastState.network.length; i++) {
          var iface = lastState.network[i];
          var netSrc = "net:" + iface.name;
          pushPoint("network.download_speed", netSrc, "bytes/sec", ts, iface.rx_bytes_per_sec);
          pushPoint("network.upload_speed", netSrc, "bytes/sec", ts, iface.tx_bytes_per_sec);
          if (iface.rx_bytes_per_sec !== null && iface.rx_bytes_per_sec !== undefined) {
            totalRx += iface.rx_bytes_per_sec;
            hasRx = true;
          }
          if (iface.tx_bytes_per_sec !== null && iface.tx_bytes_per_sec !== undefined) {
            totalTx += iface.tx_bytes_per_sec;
            hasTx = true;
          }
        }
        pushPoint("network.download_speed", "net:total", "bytes/sec", ts, hasRx ? totalRx : null);
        pushPoint("network.upload_speed", "net:total", "bytes/sec", ts, hasTx ? totalTx : null);
      }
      if (lastState.gpus) {
        for (var g = 0; g < lastState.gpus.length; g++) {
          var gpu = lastState.gpus[g];
          var gpuSrc = "gpu:" + gpu.id;
          pushPoint("gpu.usage", gpuSrc, "%", ts, gpu.utilization_percent);
          pushPoint("gpu.temperature", gpuSrc, "°C", ts, gpu.temperature_celsius);
        }
      }
    }

    function getSeries(metricKey, source) {
      var key = metricKey + "|" + (source || "");
      return seriesMap[key] || null;
    }

    function getSourcesByPrefix(prefix) {
      var out = [];
      for (var k in seriesMap) {
        if (Object.prototype.hasOwnProperty.call(seriesMap, k)) {
          var src = seriesMap[k].source;
          if (src && src.indexOf(prefix) === 0 && out.indexOf(src) === -1) {
            out.push(src);
          }
        }
      }
      return out;
    }

    function getWindowBounds() {
      var to = maxTs || (new Date()).getTime();
      var from = to - (limit * 1000);
      return { fromMs: from, toMs: to };
    }

    return {
      pushSnapshot: pushSnapshot,
      getSeries: getSeries,
      getSourcesByPrefix: getSourcesByPrefix,
      getWindowBounds: getWindowBounds
    };
  }

  global.MintDeckCharts = {
    formatValue: formatValue,
    formatTimeLabel: formatTimeLabel,
    summarizeSeries: summarizeSeries,
    renderLineChart: renderLineChart,
    attachHover: attachHover,
    createLiveRingBuffer: createLiveRingBuffer
  };
})(window);
