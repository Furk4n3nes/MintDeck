(function () {
  "use strict";

  var currentDashboardUrl = null;

  function setText(id, value) {
    var el = document.getElementById(id);
    if (el) {
      el.textContent = String(value);
    }
  }

  function showError(message) {
    var banner = document.getElementById("error-banner");
    var badge = document.getElementById("ipc-badge");
    if (banner) {
      banner.textContent = message;
      banner.classList.remove("hidden");
    }
    if (badge) {
      badge.textContent = "IPC Error";
      badge.className = "badge badge-error";
    }
  }

  function clearError() {
    var banner = document.getElementById("error-banner");
    if (banner) {
      banner.classList.add("hidden");
    }
  }

  function showInfo(message) {
    var banner = document.getElementById("info-banner");
    if (banner) {
      banner.textContent = message;
      banner.classList.remove("hidden");
    }
  }

  function setConnectedBadge(label) {
    var badge = document.getElementById("ipc-badge");
    if (badge) {
      badge.textContent = label || "IPC Connected";
      badge.className = "badge badge-ok";
    }
  }

  function applyTheme(theme) {
    document.body.className = theme === "light" ? "theme-light" : "theme-dark";
  }

  function formatError(err) {
    if (err && err.code && err.message) {
      return err.code + ": " + err.message;
    }
    if (err && err.message) {
      return err.message;
    }
    return String(err);
  }

  function formatTime(ms) {
    if (!ms) {
      return "—";
    }
    try {
      return new Date(ms).toLocaleString();
    } catch (e) {
      return String(ms);
    }
  }

  function navigateToSection(section) {
    var sectionMap = {
      "dashboard": "section-connect",
      "server-status": "section-server-status",
      "settings": "section-settings"
    };

    var targetId = sectionMap[section] || "section-connect";
    var cards = document.querySelectorAll(".card");
    for (var i = 0; i < cards.length; i++) {
      cards[i].classList.remove("card-active");
    }

    var target = document.getElementById(targetId);
    if (target) {
      target.classList.add("card-active");
      target.scrollIntoView({ behavior: "smooth", block: "start" });
    }
  }

  function renderConnectionQr(qrInfo) {
    var qrBox = document.getElementById("qr-container");
    var copyBtn = document.getElementById("btn-copy-url");
    if (!qrBox) {
      return;
    }

    if (qrInfo && qrInfo.available && qrInfo.qr_svg && qrInfo.dashboard_url) {
      currentDashboardUrl = qrInfo.dashboard_url;
      qrBox.innerHTML = qrInfo.qr_svg;
      setText("connect-url", qrInfo.dashboard_url);
      setText("qr-status-msg", "Server active. QR code and URL are synchronized.");
      if (copyBtn) {
        copyBtn.disabled = false;
      }
    } else {
      currentDashboardUrl = null;
      qrBox.innerHTML = "<span class=\"hint-text\">QR unavailable</span>";
      setText("connect-url", "Unavailable");
      setText(
        "qr-status-msg",
        (qrInfo && qrInfo.message) || "Start the server on a valid IPv4 interface to generate QR."
      );
      if (copyBtn) {
        copyBtn.disabled = true;
      }
    }
  }

  function renderServerStatus(serverStatus) {
    if (!serverStatus) {
      return;
    }
    var statusEl = document.getElementById("srv-status");
    if (statusEl) {
      statusEl.textContent = serverStatus.display_text || serverStatus.status_code;
      if (serverStatus.status_code === "running") {
        statusEl.className = "status-ok";
      } else if (
        serverStatus.status_code === "bind_failed" ||
        serverStatus.status_code === "interface_unavailable"
      ) {
        statusEl.className = "status-error";
      } else {
        statusEl.className = "status-muted";
      }
    }

    var bindText = serverStatus.bound_ip
      ? serverStatus.bound_ip + ":" + serverStatus.configured_port
      : "Not bound";
    setText("srv-bind", bindText);
    setText("srv-active-iface", serverStatus.bound_interface || "—");
    setText("srv-port", serverStatus.configured_port);
    setText("srv-url", serverStatus.dashboard_url || "Unavailable");
    setText("cfg-iface", serverStatus.configured_interface || "auto");

    var errEl = document.getElementById("srv-error");
    if (errEl) {
      if (serverStatus.last_error) {
        errEl.textContent = serverStatus.last_error;
        errEl.classList.remove("hidden");
      } else {
        errEl.textContent = "";
        errEl.classList.add("hidden");
      }
    }
  }

  function renderPendingPairings(list, invoke) {
    var container = document.getElementById("pending-pairings-list");
    if (!container) {
      return;
    }
    container.innerHTML = "";

    if (!list || list.length === 0) {
      var empty = document.createElement("p");
      empty.className = "hint-text";
      empty.textContent = "No pending pairing requests.";
      container.appendChild(empty);
      return;
    }

    for (var i = 0; i < list.length; i++) {
      (function (item) {
        var row = document.createElement("div");
        row.className = "list-item";

        var meta = document.createElement("div");
        meta.className = "list-item-meta";
        meta.innerHTML =
          "<strong>" + escapeHtml(item.device_name) + "</strong>" +
          "<span>Device ID: <code>" + escapeHtml(item.device_id) + "</code></span>" +
          "<span>Requested: " + escapeHtml(formatTime(item.created_at)) + "</span>" +
          "<span>Client: " + escapeHtml(item.remote_hint) + "</span>";

        var actions = document.createElement("div");
        actions.className = "list-item-actions";

        var roleSelect = document.createElement("select");
        roleSelect.className = "select-input";
        roleSelect.style.minWidth = "150px";
        roleSelect.innerHTML =
          "<option value=\"\">Select role...</option>" +
          "<option value=\"viewer\">Viewer (read-only)</option>" +
          "<option value=\"controller\">Controller</option>";

        var approveBtn = document.createElement("button");
        approveBtn.type = "button";
        approveBtn.className = "btn btn-primary";
        approveBtn.textContent = "Approve";
        approveBtn.disabled = true;

        roleSelect.addEventListener("change", function () {
          approveBtn.disabled = !roleSelect.value;
        });

        approveBtn.addEventListener("click", async function () {
          if (!roleSelect.value) {
            return;
          }
          approveBtn.disabled = true;
          clearError();
          try {
            await invoke("approve_pairing", {
              requestId: item.request_id,
              role: roleSelect.value
            });
            showInfo("Approved '" + item.device_name + "' as " + roleSelect.value + ".");
            await refreshPairingAndDevices(invoke);
          } catch (err) {
            showError("Approval failed (" + formatError(err) + ").");
            approveBtn.disabled = false;
          }
        });

        var rejectBtn = document.createElement("button");
        rejectBtn.type = "button";
        rejectBtn.className = "btn btn-danger";
        rejectBtn.textContent = "Reject";
        rejectBtn.addEventListener("click", async function () {
          rejectBtn.disabled = true;
          clearError();
          try {
            await invoke("reject_pairing", { requestId: item.request_id });
            showInfo("Rejected pairing request from '" + item.device_name + "'.");
            await refreshPairingAndDevices(invoke);
          } catch (err) {
            showError("Rejection failed (" + formatError(err) + ").");
            rejectBtn.disabled = false;
          }
        });

        actions.appendChild(roleSelect);
        actions.appendChild(approveBtn);
        actions.appendChild(rejectBtn);

        row.appendChild(meta);
        row.appendChild(actions);
        container.appendChild(row);
      })(list[i]);
    }
  }

  function syncDashboardDeviceSelector(list) {
    var sel = document.getElementById("dash-profile-device");
    if (!sel) { return; }
    var prev = sel.value || "";
    sel.innerHTML = "";
    var sharedOpt = document.createElement("option");
    sharedOpt.value = "";
    sharedOpt.textContent = "Ortak Profil (Tüm Cihazlar)";
    sel.appendChild(sharedOpt);

    var foundPrev = false;
    if (list && list.length > 0) {
      for (var i = 0; i < list.length; i++) {
        var dev = list[i];
        var opt = document.createElement("option");
        opt.value = dev.id;
        opt.textContent = (dev.device_name || dev.id) + " (" + dev.id + ")";
        if (dev.id === prev) {
          opt.selected = true;
          foundPrev = true;
        }
        sel.appendChild(opt);
      }
    }
    if (!foundPrev) {
      sel.value = "";
    }
  }

  function renderPairedDevices(list, invoke) {
    syncDashboardDeviceSelector(list);
    var container = document.getElementById("paired-devices-list");
    if (!container) {
      return;
    }
    container.innerHTML = "";

    if (!list || list.length === 0) {
      var empty = document.createElement("p");
      empty.className = "hint-text";
      empty.textContent = "No paired devices yet.";
      container.appendChild(empty);
      return;
    }

    for (var i = 0; i < list.length; i++) {
      (function (dev) {
        var row = document.createElement("div");
        row.className = "list-item";

        var connText = dev.connected ? "Connected (WS)" : "Offline";
        var meta = document.createElement("div");
        meta.className = "list-item-meta";
        meta.innerHTML =
          "<strong>" + escapeHtml(dev.device_name) + "</strong>" +
          "<span>ID: <code>" + escapeHtml(dev.id) + "</code> | Role: <code>" +
          escapeHtml(dev.permission_role) + "</code> | Status: <code>" +
          escapeHtml(dev.status) + "</code> | " + escapeHtml(connText) + "</span>" +
          "<span>Last seen: " + escapeHtml(formatTime(dev.last_seen_at)) + "</span>";

        var actions = document.createElement("div");
        actions.className = "list-item-actions";

        if (dev.status === "active") {
          var revokeBtn = document.createElement("button");
          revokeBtn.type = "button";
          revokeBtn.className = "btn btn-danger";
          revokeBtn.textContent = "Revoke";
          revokeBtn.addEventListener("click", async function () {
            revokeBtn.disabled = true;
            clearError();
            try {
              await invoke("revoke_device", { deviceId: dev.id });
              showInfo("Revoked device '" + dev.device_name + "'.");
              await refreshPairingAndDevices(invoke);
            } catch (err) {
              showError("Revoke failed (" + formatError(err) + ").");
              revokeBtn.disabled = false;
            }
          });
          actions.appendChild(revokeBtn);
        }

        row.appendChild(meta);
        row.appendChild(actions);
        container.appendChild(row);
      })(list[i]);
    }
  }

  function escapeHtml(str) {
    return String(str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function populateInterfaces(interfaces, selectedValue) {
    var select = document.getElementById("iface-select");
    if (!select) {
      return;
    }
    select.innerHTML = "";

    var autoOpt = document.createElement("option");
    autoOpt.value = "auto";
    autoOpt.textContent = "Auto (single physical IPv4)";
    select.appendChild(autoOpt);

    var foundSelected = selectedValue === "auto";
    for (var i = 0; i < interfaces.length; i++) {
      var item = interfaces[i];
      var opt = document.createElement("option");
      opt.value = item.name;
      var kindTag = item.kind === "physical" ? "physical" : "virtual/other";
      opt.textContent = item.name + " (" + item.ipv4 + ", " + kindTag + ")";
      select.appendChild(opt);
      if (item.name === selectedValue) {
        foundSelected = true;
      }
    }

    if (selectedValue && !foundSelected) {
      var missingOpt = document.createElement("option");
      missingOpt.value = selectedValue;
      missingOpt.textContent = selectedValue + " (currently unavailable)";
      select.appendChild(missingOpt);
    }

    select.value = selectedValue || "auto";
  }

  async function refreshQr(invoke) {
    var qrInfo = await invoke("get_connection_qr");
    renderConnectionQr(qrInfo);
  }

  async function refreshPairingAndDevices(invoke) {
    var res = await Promise.all([
      invoke("list_pending_pairings"),
      invoke("list_paired_devices")
    ]);
    renderPendingPairings(res[0], invoke);
    renderPairedDevices(res[1], invoke);
  }

  async function refreshInterfaces(invoke, configuredInterface) {
    var interfaces = await invoke("list_network_interfaces");
    populateInterfaces(interfaces || [], configuredInterface);
  }

  async function fetchFoundationData(invoke) {
    var results = await Promise.all([
      invoke("get_app_info"),
      invoke("get_foundation_health"),
      invoke("get_settings"),
      invoke("get_server_status"),
      invoke("list_network_interfaces"),
      invoke("get_connection_qr"),
      invoke("list_pending_pairings"),
      invoke("list_paired_devices")
    ]);

    var info = results[0];
    var health = results[1];
    var settings = results[2];
    var serverStatus = results[3];
    var interfaces = results[4];
    var qrInfo = results[5];
    var pending = results[6];
    var paired = results[7];

    setText("app-title", info.name);
    setText("app-phase", info.phase);
    setText("info-version", info.version);
    setText("info-os", info.os);
    setText("info-arch", info.arch);
    setText("info-desktop", info.desktop_environment);
    setText("info-session", info.session_type);

    renderServerStatus(serverStatus);
    renderConnectionQr(qrInfo);
    populateInterfaces(interfaces || [], settings.network_interface);
    renderPendingPairings(pending, invoke);
    renderPairedDevices(paired, invoke);

    setText("db-ready", health.database_ready ? "Yes" : "No");
    setText("db-journal", health.database_journal_mode.toUpperCase());
    setText("db-fk", health.database_foreign_keys ? "ON" : "OFF");
    setText("db-sync", health.database_synchronous === 2 ? "FULL (2)" : health.database_synchronous);
    setText("db-timeout", health.database_busy_timeout_ms + " ms");
    setText("db-version", "v" + health.database_schema_version);

    setText("cfg-lang", settings.application_language);
    setText("cfg-theme", settings.application_theme);
    setText("cfg-port", settings.server_port);
    setText("cfg-iface", settings.network_interface);
    setText("cfg-monitoring", settings.monitoring_enabled ? "Enabled" : "Disabled");

    applyTheme(settings.application_theme);
    setConnectedBadge("IPC Connected (app://ready)");
    startDesktopMonitoringPoll(invoke);
    initDesktopHistoryCharts(invoke, settings.application_theme);
    initDesktopActionsAndDashboards(invoke);
  }

  function formatBytes(b) {
    if (b === null || b === undefined) { return "Unavailable"; }
    if (b < 1024) { return b + " B"; }
    if (b < 1024 * 1024) { return (b / 1024).toFixed(1) + " KiB"; }
    if (b < 1024 * 1024 * 1024) { return (b / (1024 * 1024)).toFixed(1) + " MiB"; }
    return (b / (1024 * 1024 * 1024)).toFixed(2) + " GiB";
  }

  function renderMonitoringSnapshot(snap) {
    if (!snap) { return; }
    if (liveHistoryBuffer) {
      liveHistoryBuffer.pushSnapshot(snap);
      if (typeof onLiveHistoryTick === "function") {
        onLiveHistoryTick();
      }
    }
    var stEl = document.getElementById("mon-status");
    if (stEl) {
      stEl.textContent = snap.collector_running ? "Running (1s central collector)" : "Stopped";
      stEl.className = snap.collector_running ? "status-ok" : "status-muted";
    }

    var cpuModel = snap.cpu.model ? (snap.cpu.model + " | ") : "";
    var cpuUsage = snap.cpu.total_usage_percent !== null
      ? snap.cpu.total_usage_percent.toFixed(1) + "%"
      : "Sampling...";
    var cpuFreq = snap.cpu.frequency_ghz !== null
      ? snap.cpu.frequency_ghz.toFixed(2) + " GHz"
      : "Unavailable";
    var cpuTemp = snap.cpu.temperature_celsius !== null
      ? snap.cpu.temperature_celsius.toFixed(1) + " °C"
      : "Unavailable";
    setText(
      "mon-cpu",
      cpuModel + cpuUsage + " | Freq: " + cpuFreq + " | Temp: " + cpuTemp
    );

    setText(
      "mon-ram",
      formatBytes(snap.memory.used_bytes) + " / " + formatBytes(snap.memory.total_bytes) +
      " (" + snap.memory.usage_percent.toFixed(1) + "%)"
    );

    if (snap.disk && snap.disk.mounts && snap.disk.mounts.length > 0) {
      var root = snap.disk.mounts[0];
      setText(
        "mon-disk",
        root.mount_point + ": " + formatBytes(root.used_bytes) + " / " + formatBytes(root.total_bytes) +
        " (" + root.usage_percent.toFixed(1) + "%, " + formatBytes(root.available_bytes) + " free)"
      );
    } else {
      setText("mon-disk", "Unavailable");
    }

    if (snap.network && snap.network.length > 0) {
      var rx = 0;
      var tx = 0;
      var hasRates = false;
      for (var i = 0; i < snap.network.length; i++) {
        if (snap.network[i].rx_bytes_per_sec !== null) {
          rx += snap.network[i].rx_bytes_per_sec;
          hasRates = true;
        }
        if (snap.network[i].tx_bytes_per_sec !== null) {
          tx += snap.network[i].tx_bytes_per_sec;
          hasRates = true;
        }
      }
      setText("mon-net", hasRates ? ("DL " + formatBytes(rx) + "/s | UL " + formatBytes(tx) + "/s") : "Sampling...");
    } else {
      setText("mon-net", "Unavailable");
    }

    var gpuEl = document.getElementById("mon-gpu");
    if (gpuEl) {
      if (snap.gpus && snap.gpus.length > 0) {
        var gpuLines = [];
        for (var gIdx = 0; gIdx < snap.gpus.length; gIdx++) {
          var g = snap.gpus[gIdx];
          var u = g.utilization_percent !== null ? (g.utilization_percent.toFixed(0) + "%") : "Unavailable";
          var t = g.temperature_celsius !== null ? (g.temperature_celsius.toFixed(1) + " °C") : "Unavailable";
          var vram = (g.memory_used_bytes !== null && g.memory_total_bytes !== null)
            ? (formatBytes(g.memory_used_bytes) + " / " + formatBytes(g.memory_total_bytes))
            : "Unavailable";
          gpuLines.push(
            escapeHtml(g.name) + " — Usage: " + escapeHtml(u) +
            " | Temp: " + escapeHtml(t) + " | VRAM: " + escapeHtml(vram)
          );
        }
        gpuEl.innerHTML = gpuLines.join("<br />");
      } else {
        gpuEl.textContent = "Unavailable";
      }
    }

    renderDesktopProcesses(snap.processes || []);
  }

  function renderDesktopProcesses(list) {
    var container = document.getElementById("mon-procs");
    if (!container) { return; }
    var sortEl = document.getElementById("proc-sort");
    var sortMode = sortEl ? sortEl.value : "cpu";

    var sorted = list.slice(0);
    sorted.sort(function (a, b) {
      if (sortMode === "ram") {
        return (b.memory_bytes - a.memory_bytes) || ((b.cpu_percent || -1) - (a.cpu_percent || -1));
      }
      var ac = a.cpu_percent !== null && a.cpu_percent !== undefined ? a.cpu_percent : -1;
      var bc = b.cpu_percent !== null && b.cpu_percent !== undefined ? b.cpu_percent : -1;
      return (bc - ac) || (b.memory_bytes - a.memory_bytes);
    });

    var limit = Math.min(sorted.length, 10);
    if (limit === 0) {
      container.innerHTML = "<p class=\"hint-text\">No processes available.</p>";
      return;
    }

    var html = "";
    for (var i = 0; i < limit; i++) {
      var p = sorted[i];
      var cpuStr = p.cpu_percent !== null && p.cpu_percent !== undefined ? p.cpu_percent.toFixed(1) + "%" : "Sampling...";
      var ramPct = p.memory_percent !== null && p.memory_percent !== undefined ? p.memory_percent.toFixed(1) + "%" : "N/A";
      html +=
        "<div class=\"list-item\" style=\"padding:0.45rem 0.75rem;\">" +
        "<span><strong>" + escapeHtml(p.name) + "</strong> (PID " + escapeHtml(p.pid) + ")</span>" +
        "<span>CPU: <code>" + escapeHtml(cpuStr) + "</code> | RAM: <code>" +
        escapeHtml(p.memory_mb.toFixed(1)) + " MB (" + escapeHtml(ramPct) + ")</code></span>" +
        "</div>";
    }
    container.innerHTML = html;
  }

  var lastMonitoringSnapshot = null;
  var liveHistoryBuffer = window.MintDeckCharts ? window.MintDeckCharts.createLiveRingBuffer(60) : null;
  var onLiveHistoryTick = null;

  function startDesktopMonitoringPoll(invoke) {
    var sortEl = document.getElementById("proc-sort");
    if (sortEl) {
      sortEl.addEventListener("change", function () {
        if (lastMonitoringSnapshot) {
          renderDesktopProcesses(lastMonitoringSnapshot.processes || []);
        }
      });
    }

    async function poll() {
      try {
        var snap = await invoke("get_monitoring_snapshot");
        lastMonitoringSnapshot = snap;
        renderMonitoringSnapshot(snap);
      } catch (e) {
        // ignore transient poll errors
      }
    }
    poll();
    window.setInterval(poll, 1000);
  }

  function initDesktopHistoryCharts(invoke, themeName) {
    if (!window.MintDeckCharts) {
      return;
    }

    var Charts = window.MintDeckCharts;
    var isLiveMode = false;
    var activeRangeMs = 3600000; // default 1 sa
    var selectedGpuSource = null;
    var selectedNetSource = "net:total";
    var chartStates = {};
    var isRefreshing = false;
    var theme = (themeName === "light") ? "light" : "dark";

    var gpuSelect = document.getElementById("hist-gpu-source");
    var netSelect = document.getElementById("hist-net-source");
    var refreshBtn = document.getElementById("btn-history-refresh");
    var rangeButtons = document.querySelectorAll(".range-btn");

    function updateSummaryText(elId, seriesList) {
      var parts = [];
      for (var i = 0; i < seriesList.length; i++) {
        var ser = seriesList[i];
        var sum = Charts.summarizeSeries(ser);
        if (sum && sum.lastAvg !== null) {
          parts.push(
            ser.label + ": " + Charts.formatValue(sum.lastAvg, ser.unit) +
            " (min " + Charts.formatValue(sum.minVal, ser.unit) +
            " / max " + Charts.formatValue(sum.maxVal, ser.unit) + ")"
          );
        }
      }
      setText(elId, parts.length > 0 ? parts.join(" | ") : "Veri yok");
    }

    function drawCard(canvasId, summaryId, stateObj) {
      chartStates[canvasId] = stateObj;
      var canvas = document.getElementById(canvasId);
      if (!canvas) {
        return;
      }
      Charts.renderLineChart(canvas, stateObj);
      updateSummaryText(summaryId, stateObj.seriesList);
      Charts.attachHover(
        canvas,
        function () { return chartStates[canvasId]; },
        function (hoverText) {
          if (hoverText) {
            setText(summaryId, hoverText);
          } else {
            updateSummaryText(summaryId, chartStates[canvasId].seriesList);
          }
        }
      );
    }

    function populateSourceSelectors(sources) {
      var gpuSources = [];
      var netSources = ["net:total"];
      for (var i = 0; i < sources.length; i++) {
        var src = sources[i].source || "";
        if (src.indexOf("gpu:") === 0 && gpuSources.indexOf(src) === -1) {
          gpuSources.push(src);
        }
        if (src.indexOf("net:") === 0 && netSources.indexOf(src) === -1) {
          netSources.push(src);
        }
      }

      if (gpuSelect) {
        if (gpuSources.length === 0) {
          selectedGpuSource = null;
          gpuSelect.className = "select-input hidden";
        } else {
          if (!selectedGpuSource || gpuSources.indexOf(selectedGpuSource) === -1) {
            selectedGpuSource = gpuSources[0];
          }
          gpuSelect.innerHTML = "";
          for (var g = 0; g < gpuSources.length; g++) {
            var opt = document.createElement("option");
            opt.value = gpuSources[g];
            opt.textContent = gpuSources[g];
            if (gpuSources[g] === selectedGpuSource) {
              opt.selected = true;
            }
            gpuSelect.appendChild(opt);
          }
          gpuSelect.className = gpuSources.length > 1 ? "select-input" : "select-input hidden";
        }
      }

      if (netSelect) {
        if (netSources.indexOf(selectedNetSource) === -1) {
          selectedNetSource = "net:total";
        }
        netSelect.innerHTML = "";
        for (var n = 0; n < netSources.length; n++) {
          var nOpt = document.createElement("option");
          nOpt.value = netSources[n];
          nOpt.textContent = netSources[n];
          if (netSources[n] === selectedNetSource) {
            nOpt.selected = true;
          }
          netSelect.appendChild(nOpt);
        }
      }
    }

    function findSeries(resp, metricKey, source) {
      if (!resp || !resp.series) {
        return null;
      }
      for (var i = 0; i < resp.series.length; i++) {
        var s = resp.series[i];
        if (s.metric_key === metricKey && s.source === source) {
          return s;
        }
      }
      return null;
    }

    function renderAllCards(fromMs, toMs, getSer) {
      var cpuUse = getSer("cpu.usage", "");
      var cpuTemp = getSer("cpu.temperature", "");
      var cpuList = [{
        label: "CPU %",
        color: "#3b82f6",
        unit: "%",
        downsampled: !!(cpuUse && cpuUse.downsampled),
        points: cpuUse ? cpuUse.points : []
      }];
      if (cpuTemp && cpuTemp.points && cpuTemp.points.length > 0) {
        cpuList.push({
          label: "Temp",
          color: "#f59e0b",
          unit: "°C",
          downsampled: !!cpuTemp.downsampled,
          points: cpuTemp.points
        });
      }
      drawCard("chart-cpu", "hist-cpu-summary", {
        seriesList: cpuList,
        fromMs: fromMs,
        toMs: toMs,
        fixedMin: 0,
        fixedMax: 100,
        theme: theme
      });

      var ramUse = getSer("memory.usage_percent", "");
      drawCard("chart-ram", "hist-ram-summary", {
        seriesList: [{
          label: "RAM %",
          color: "#10b981",
          unit: "%",
          downsampled: !!(ramUse && ramUse.downsampled),
          points: ramUse ? ramUse.points : []
        }],
        fromMs: fromMs,
        toMs: toMs,
        fixedMin: 0,
        fixedMax: 100,
        theme: theme
      });

      var gpuWrap = document.getElementById("hist-gpu-wrap");
      var gpuEmpty = document.getElementById("hist-gpu-empty");
      if (!selectedGpuSource) {
        if (gpuWrap) { gpuWrap.className = "chart-canvas-wrap hidden"; }
        if (gpuEmpty) { gpuEmpty.className = "hint-text"; }
        setText("hist-gpu-summary", "—");
      } else {
        if (gpuWrap) { gpuWrap.className = "chart-canvas-wrap"; }
        if (gpuEmpty) { gpuEmpty.className = "hint-text hidden"; }
        var gpuUse = getSer("gpu.usage", selectedGpuSource);
        var gpuTemp = getSer("gpu.temperature", selectedGpuSource);
        var gpuList = [{
          label: "GPU %",
          color: "#a855f7",
          unit: "%",
          downsampled: !!(gpuUse && gpuUse.downsampled),
          points: gpuUse ? gpuUse.points : []
        }];
        if (gpuTemp && gpuTemp.points && gpuTemp.points.length > 0) {
          gpuList.push({
            label: "Temp",
            color: "#ef4444",
            unit: "°C",
            downsampled: !!gpuTemp.downsampled,
            points: gpuTemp.points
          });
        }
        drawCard("chart-gpu", "hist-gpu-summary", {
          seriesList: gpuList,
          fromMs: fromMs,
          toMs: toMs,
          fixedMin: 0,
          fixedMax: 100,
          theme: theme
        });
      }

      var netDl = getSer("network.download_speed", selectedNetSource);
      var netUl = getSer("network.upload_speed", selectedNetSource);
      drawCard("chart-net", "hist-net-summary", {
        seriesList: [
          {
            label: "DL",
            color: "#06b6d4",
            unit: "bytes/sec",
            downsampled: !!(netDl && netDl.downsampled),
            points: netDl ? netDl.points : []
          },
          {
            label: "UL",
            color: "#f97316",
            unit: "bytes/sec",
            downsampled: !!(netUl && netUl.downsampled),
            points: netUl ? netUl.points : []
          }
        ],
        fromMs: fromMs,
        toMs: toMs,
        fixedMin: 0,
        fixedMax: null,
        theme: theme
      });

      var diskR = getSer("disk.read_speed", "disk:total");
      var diskW = getSer("disk.write_speed", "disk:total");
      drawCard("chart-disk", "hist-disk-summary", {
        seriesList: [
          {
            label: "Read",
            color: "#22c55e",
            unit: "bytes/sec",
            downsampled: !!(diskR && diskR.downsampled),
            points: diskR ? diskR.points : []
          },
          {
            label: "Write",
            color: "#eab308",
            unit: "bytes/sec",
            downsampled: !!(diskW && diskW.downsampled),
            points: diskW ? diskW.points : []
          }
        ],
        fromMs: fromMs,
        toMs: toMs,
        fixedMin: 0,
        fixedMax: null,
        theme: theme
      });
    }

    function renderLiveFromBuffer() {
      if (!isLiveMode || !liveHistoryBuffer || document.hidden) {
        return;
      }
      var gpuSrcs = liveHistoryBuffer.getSourcesByPrefix("gpu:");
      var netSrcs = liveHistoryBuffer.getSourcesByPrefix("net:");
      var merged = [];
      for (var i = 0; i < gpuSrcs.length; i++) { merged.push({ source: gpuSrcs[i] }); }
      for (var j = 0; j < netSrcs.length; j++) { merged.push({ source: netSrcs[j] }); }
      populateSourceSelectors(merged);

      var bounds = liveHistoryBuffer.getWindowBounds();
      renderAllCards(bounds.fromMs, bounds.toMs, function (metricKey, source) {
        return liveHistoryBuffer.getSeries(metricKey, source);
      });
    }

    onLiveHistoryTick = renderLiveFromBuffer;

    async function refreshHistory() {
      if (isLiveMode) {
        renderLiveFromBuffer();
        return;
      }
      if (isRefreshing || document.hidden) {
        return;
      }
      isRefreshing = true;
      try {
        var toMs = Date.now();
        var fromMs = Math.max(0, toMs - activeRangeMs);

        var srcResp = await invoke("list_monitoring_history_sources", {
          fromMs: fromMs,
          toMs: toMs
        });
        populateSourceSelectors((srcResp && srcResp.sources) ? srcResp.sources : []);

        var batch1Series = [
          { metric_key: "cpu.usage", source: "" },
          { metric_key: "cpu.temperature", source: "" },
          { metric_key: "memory.usage_percent", source: "" },
          { metric_key: "disk.read_speed", source: "disk:total" },
          { metric_key: "disk.write_speed", source: "disk:total" }
        ];
        var batch2Series = [
          { metric_key: "network.download_speed", source: selectedNetSource },
          { metric_key: "network.upload_speed", source: selectedNetSource }
        ];
        if (selectedGpuSource) {
          batch2Series.push({ metric_key: "gpu.usage", source: selectedGpuSource });
          batch2Series.push({ metric_key: "gpu.temperature", source: selectedGpuSource });
        }

        var responses = await Promise.all([
          invoke("get_monitoring_history", { fromMs: fromMs, toMs: toMs, series: batch1Series }),
          invoke("get_monitoring_history", { fromMs: fromMs, toMs: toMs, series: batch2Series })
        ]);
        var r1 = responses[0];
        var r2 = responses[1];

        renderAllCards(fromMs, toMs, function (metricKey, source) {
          return findSeries(r1, metricKey, source) || findSeries(r2, metricKey, source);
        });
      } catch (err) {
        // Keep UI responsive if history query fails transiently.
      } finally {
        isRefreshing = false;
      }
    }

    for (var b = 0; b < rangeButtons.length; b++) {
      rangeButtons[b].addEventListener("click", function () {
        var raw = this.getAttribute("data-range-ms");
        if (raw === "live") {
          isLiveMode = true;
        } else {
          var ms = parseInt(raw, 10);
          if (!ms) { return; }
          isLiveMode = false;
          activeRangeMs = ms;
        }
        for (var j = 0; j < rangeButtons.length; j++) {
          rangeButtons[j].classList.remove("active");
        }
        this.classList.add("active");
        refreshHistory();
      });
    }

    if (refreshBtn) {
      refreshBtn.addEventListener("click", refreshHistory);
    }
    if (gpuSelect) {
      gpuSelect.addEventListener("change", function () {
        selectedGpuSource = gpuSelect.value || null;
        refreshHistory();
      });
    }
    if (netSelect) {
      netSelect.addEventListener("change", function () {
        selectedNetSource = netSelect.value || "net:total";
        refreshHistory();
      });
    }

    window.addEventListener("resize", function () {
      var ids = ["chart-cpu", "chart-ram", "chart-gpu", "chart-net", "chart-disk"];
      for (var i = 0; i < ids.length; i++) {
        var cid = ids[i];
        if (chartStates[cid]) {
          var c = document.getElementById(cid);
          if (c) {
            Charts.renderLineChart(c, chartStates[cid]);
          }
        }
      }
    });

    document.addEventListener("visibilitychange", function () {
      if (!document.hidden) {
        refreshHistory();
      }
    });

    refreshHistory();
    window.setInterval(refreshHistory, 10000);
  }

  async function refreshDesktopConfirmations(invoke) {
    var listEl = document.getElementById("pending-confirmations-list");
    if (!listEl) { return; }
    var items = await invoke("list_pending_confirmations");
    if (!items || items.length === 0) {
      listEl.innerHTML = '<p class="hint-text">No pending dangerous action confirmations.</p>';
      return;
    }

    var nowMs = Date.now();
    var html = [];
    for (var i = 0; i < items.length; i++) {
      var item = items[i];
      var remSecs = Math.max(0, Math.ceil((item.expires_at_ms - nowMs) / 1000));
      html.push(
        '<div class="list-item">' +
          '<div class="list-item-meta">' +
            '<strong>' + escapeHtml(item.action_name) + ' (' + escapeHtml(item.action_type) + ')</strong>' +
            '<span>Device: <code>' + escapeHtml(item.origin_device_id) + '</code> | Expires in: ' + remSecs + 's</span>' +
          '</div>' +
          '<div class="list-item-actions">' +
            '<button type="button" class="btn btn-primary btn-confirm-approve" data-exec-id="' + escapeHtml(item.execution_id) + '">Onayla</button>' +
            '<button type="button" class="btn btn-danger btn-confirm-reject" data-exec-id="' + escapeHtml(item.execution_id) + '">Reddet</button>' +
          '</div>' +
        '</div>'
      );
    }
    listEl.innerHTML = html.join("");

    var approveBtns = listEl.querySelectorAll(".btn-confirm-approve");
    for (var a = 0; a < approveBtns.length; a++) {
      approveBtns[a].addEventListener("click", async function () {
        var eid = this.getAttribute("data-exec-id");
        this.disabled = true;
        clearError();
        try {
          await invoke("approve_pending_action", { executionId: eid });
          showInfo("Dangerous action approved and executed.");
        } catch (err) {
          showError("Approval failed (" + formatError(err) + ").");
        }
        await refreshDesktopConfirmations(invoke);
      });
    }

    var rejectBtns = listEl.querySelectorAll(".btn-confirm-reject");
    for (var r = 0; r < rejectBtns.length; r++) {
      rejectBtns[r].addEventListener("click", async function () {
        var eid = this.getAttribute("data-exec-id");
        this.disabled = true;
        clearError();
        try {
          await invoke("reject_pending_action", { executionId: eid });
          showInfo("Dangerous action rejected.");
        } catch (err) {
          showError("Rejection failed (" + formatError(err) + ").");
        }
        await refreshDesktopConfirmations(invoke);
      });
    }
  }

  function initDesktopActionsAndDashboards(invoke) {
    var refreshConfirmBtn = document.getElementById("btn-refresh-confirmations");
    if (refreshConfirmBtn) {
      refreshConfirmBtn.addEventListener("click", function () {
        refreshDesktopConfirmations(invoke);
      });
    }
    refreshDesktopConfirmations(invoke);
    window.setInterval(function () {
      if (!document.hidden) {
        refreshDesktopConfirmations(invoke);
      }
    }, 3000);

    var dashSelect = document.getElementById("dash-select");
    var profileDeviceSelect = document.getElementById("dash-profile-device");
    var resetProfileBtn = document.getElementById("btn-dash-reset-profile");
    var gridCanvas = document.getElementById("dash-grid-canvas");
    var gridDimsEl = document.getElementById("dash-grid-dims");
    var gridWarnEl = document.getElementById("dash-grid-warning");
    var form = document.getElementById("dash-btn-form");
    var activeDashId = null;
    var activeProfileDeviceId = null;
    var currentLayoutButtons = [];
    var selectedBtnId = null;
    var draggedBtnId = null;
    var dragGrabCol = 0;
    var dragGrabRow = 0;
    var gridCols = 6;
    var gridRows = 4;

    var ACTION_PRESETS = {
      audio: [
        { label: "Ses Aç (volume_up)", title: "Ses Aç", icon: "🔊", behavior: "single", confirm: false, config: { operation: "volume_up", step_percent: 5 } },
        { label: "Ses Kıs (volume_down)", title: "Ses Kıs", icon: "🔉", behavior: "single", confirm: false, config: { operation: "volume_down", step_percent: 5 } },
        { label: "Sessiz (mute_toggle)", title: "Sessiz", icon: "🔇", behavior: "toggle", confirm: false, config: { operation: "mute_toggle" } },
        { label: "Oynat/Duraklat (play_pause)", title: "Oynat/Duraklat", icon: "⏯", behavior: "single", confirm: false, config: { operation: "play_pause" } },
        { label: "Sonraki (next)", title: "Sonraki", icon: "⏭", behavior: "single", confirm: false, config: { operation: "next" } },
        { label: "Önceki (previous)", title: "Önceki", icon: "⏮", behavior: "single", confirm: false, config: { operation: "previous" } }
      ],
      system: [
        { label: "Ekran Kilitle (lock_screen)", title: "Ekran Kilitle", icon: "🔒", behavior: "single", confirm: true, config: { operation: "lock_screen" } },
        { label: "Uyku (suspend)", title: "Uyku", icon: "🌙", behavior: "single", confirm: true, config: { operation: "suspend" } },
        { label: "Kapat (shutdown)", title: "Sistemi Kapat", icon: "⏻", behavior: "single", confirm: true, config: { operation: "shutdown" } }
      ],
      web: [
        { label: "URL Aç (open_url)", title: "Web Aç", icon: "🌐", behavior: "single", confirm: false, config: { mode: "open_url", url: "https://example.com" } }
      ],
      command: [
        { label: "Örnek Komut (echo)", title: "Komut", icon: "⌘", behavior: "single", confirm: false, config: { program: "echo", args: ["MintDeck"] } },
        { label: "Google Chrome Aç (detached)", title: "Chrome", icon: "🌐", behavior: "single", confirm: false, config: { program: "google-chrome", args: ["https://example.com"], detached: true } }
      ],
      macro: [
        { label: "Örnek Makro (hotkey)", title: "Makro", icon: "⌨", behavior: "single", confirm: false, config: { steps: [{ keys: ["ctrl", "c"], delay_ms: 50 }] } }
      ],
      monitor: [
        { label: "Bilgi Kartı (display)", title: "CPU", icon: "📊", behavior: "display", confirm: false, config: { metric: "cpu.usage" } }
      ]
    };

    function showGridWarning(msg) {
      if (!gridWarnEl) { return; }
      if (!msg) {
        gridWarnEl.textContent = "";
        gridWarnEl.classList.add("hidden");
      } else {
        gridWarnEl.textContent = msg;
        gridWarnEl.classList.remove("hidden");
      }
    }

    function parseSizeValue(val) {
      var parts = (val || "1x1").split("x");
      return {
        w: parseInt(parts[0], 10) || 1,
        h: parseInt(parts[1], 10) || 1
      };
    }

    function hasGridConflict(x, y, w, h, ignoreBtnId) {
      if (x < 0 || y < 0 || x + w > gridCols || y + h > gridRows) {
        return { valid: false, reason: "Hedef alan (" + x + "," + y + ") " + w + "x" + h + " ızgara sınırları dışında (" + gridCols + "×" + gridRows + ")." };
      }
      for (var i = 0; i < currentLayoutButtons.length; i++) {
        var b = currentLayoutButtons[i];
        if (ignoreBtnId && b.id === ignoreBtnId) { continue; }
        var bx = b.grid_x || 0;
        var by = b.grid_y || 0;
        var bw = b.width_cells || 1;
        var bh = b.height_cells || 1;
        var overlapX = (x < bx + bw) && (x + w > bx);
        var overlapY = (y < by + bh) && (y + h > by);
        if (overlapX && overlapY) {
          return { valid: false, reason: "Konum '" + b.title + "' (" + bx + "," + by + ") butonuyla çakışıyor." };
        }
      }
      return { valid: true, reason: null };
    }

    function populatePresetOptions(actionType) {
      var presetSel = document.getElementById("btn-edit-preset");
      if (!presetSel) { return; }
      var items = ACTION_PRESETS[actionType] || [];
      presetSel.innerHTML = "";
      for (var i = 0; i < items.length; i++) {
        var opt = document.createElement("option");
        opt.value = String(i);
        opt.textContent = items[i].label;
        presetSel.appendChild(opt);
      }
    }

    function applySelectedPreset() {
      var actType = document.getElementById("btn-edit-action-type").value;
      var presetSel = document.getElementById("btn-edit-preset");
      var items = ACTION_PRESETS[actType] || [];
      var idx = parseInt(presetSel ? presetSel.value : "0", 10) || 0;
      var preset = items[idx];
      if (!preset) { return; }
      var titleEl = document.getElementById("btn-edit-title");
      var iconEl = document.getElementById("btn-edit-icon");
      var behEl = document.getElementById("btn-edit-behavior");
      var cfgEl = document.getElementById("btn-edit-config");
      var confEl = document.getElementById("btn-edit-confirm");
      if (titleEl && !titleEl.value.trim()) { titleEl.value = preset.title; }
      if (iconEl) { iconEl.value = preset.icon || ""; }
      if (behEl) { behEl.value = preset.behavior || "single"; }
      if (cfgEl) { cfgEl.value = JSON.stringify(preset.config, null, 2); }
      if (confEl) { confEl.checked = !!preset.confirm; }
    }

    function validateInspectorPlacement() {
      var sz = parseSizeValue(document.getElementById("btn-edit-size").value);
      var gx = parseInt(document.getElementById("btn-edit-x").value, 10) || 0;
      var gy = parseInt(document.getElementById("btn-edit-y").value, 10) || 0;
      var editId = document.getElementById("btn-edit-id").value || null;
      var check = hasGridConflict(gx, gy, sz.w, sz.h, editId);
      showGridWarning(check.valid ? null : check.reason);
      return check;
    }

    function resetButtonForm(optX, optY) {
      selectedBtnId = null;
      var titleHdr = document.getElementById("btn-inspector-title");
      var idEl = document.getElementById("btn-edit-id");
      var titleEl = document.getElementById("btn-edit-title");
      var iconEl = document.getElementById("btn-edit-icon");
      var sizeEl = document.getElementById("btn-edit-size");
      var xEl = document.getElementById("btn-edit-x");
      var yEl = document.getElementById("btn-edit-y");
      var bgEl = document.getElementById("btn-edit-bg");
      var fgEl = document.getElementById("btn-edit-fg");
      var actEl = document.getElementById("btn-edit-action-type");
      var behEl = document.getElementById("btn-edit-behavior");
      var cfgEl = document.getElementById("btn-edit-config");
      var confEl = document.getElementById("btn-edit-confirm");
      var delBtn = document.getElementById("btn-edit-delete");

      if (titleHdr) { titleHdr.textContent = "New Button"; }
      if (idEl) { idEl.value = ""; }
      if (titleEl) { titleEl.value = ""; }
      if (iconEl) { iconEl.value = ""; }
      if (sizeEl) { sizeEl.value = "1x1"; }
      if (xEl) { xEl.value = String(typeof optX === "number" ? optX : 0); }
      if (yEl) { yEl.value = String(typeof optY === "number" ? optY : 0); }
      if (bgEl) { bgEl.value = "#1f6feb"; }
      if (fgEl) { fgEl.value = "#ffffff"; }
      if (actEl) { actEl.value = "audio"; }
      if (behEl) { behEl.value = "single"; }
      if (cfgEl) { cfgEl.value = '{"operation":"mute_toggle"}'; }
      if (confEl) { confEl.checked = false; }
      if (delBtn) { delBtn.classList.add("hidden"); }
      populatePresetOptions("audio");
      showGridWarning(null);
      updateSelectedButtonHighlight();
    }

    function loadButtonIntoForm(b) {
      selectedBtnId = b.id || null;
      var titleHdr = document.getElementById("btn-inspector-title");
      var delBtn = document.getElementById("btn-edit-delete");
      if (titleHdr) { titleHdr.textContent = "Edit Button: " + (b.title || ""); }
      document.getElementById("btn-edit-id").value = b.id || "";
      document.getElementById("btn-edit-title").value = b.title || "";
      document.getElementById("btn-edit-icon").value = b.icon_value || "";
      var sizeVal = (b.width_cells || 1) + "x" + (b.height_cells || 1);
      var sizeSel = document.getElementById("btn-edit-size");
      if (sizeSel) {
        var hasOpt = false;
        for (var oi = 0; oi < sizeSel.options.length; oi++) {
          if (sizeSel.options[oi].value === sizeVal) { hasOpt = true; break; }
        }
        if (!hasOpt) {
          var dynOpt = document.createElement("option");
          dynOpt.value = sizeVal;
          dynOpt.textContent = sizeVal;
          sizeSel.appendChild(dynOpt);
        }
        sizeSel.value = sizeVal;
      }
      document.getElementById("btn-edit-x").value = String(b.grid_x || 0);
      document.getElementById("btn-edit-y").value = String(b.grid_y || 0);
      document.getElementById("btn-edit-bg").value = b.background_color || "#1f6feb";
      document.getElementById("btn-edit-fg").value = b.text_color || "#ffffff";
      var actType = (b.action && b.action.action_type) ? b.action.action_type : "audio";
      document.getElementById("btn-edit-action-type").value = actType;
      populatePresetOptions(actType);
      if (b.action) {
        document.getElementById("btn-edit-behavior").value = b.action.behavior_type || "single";
        document.getElementById("btn-edit-config").value = b.action.configuration_json || "{}";
        document.getElementById("btn-edit-confirm").checked = !!b.action.requires_confirmation;
      }
      if (delBtn) { delBtn.classList.remove("hidden"); }
      showGridWarning(null);
      updateSelectedButtonHighlight();
    }

    function updateSelectedButtonHighlight() {
      if (!gridCanvas) { return; }
      var els = gridCanvas.querySelectorAll(".designer-btn");
      for (var i = 0; i < els.length; i++) {
        if (els[i].getAttribute("data-btn-id") === selectedBtnId) {
          els[i].classList.add("selected");
        } else {
          els[i].classList.remove("selected");
        }
      }
    }

    function clearDropHighlights() {
      if (!gridCanvas) { return; }
      var cells = gridCanvas.querySelectorAll(".designer-cell");
      for (var i = 0; i < cells.length; i++) {
        cells[i].classList.remove("drop-valid");
        cells[i].classList.remove("drop-invalid");
      }
    }

    function highlightDropTarget(tx, ty, w, h, isValid) {
      clearDropHighlights();
      if (!gridCanvas) { return; }
      var cls = isValid ? "drop-valid" : "drop-invalid";
      for (var r = ty; r < ty + h; r++) {
        for (var c = tx; c < tx + w; c++) {
          var cell = gridCanvas.querySelector('.designer-cell[data-gx="' + c + '"][data-gy="' + r + '"]');
          if (cell) {
            cell.classList.add(cls);
          }
        }
      }
    }

    function findButtonById(bid) {
      for (var i = 0; i < currentLayoutButtons.length; i++) {
        if (currentLayoutButtons[i].id === bid) { return currentLayoutButtons[i]; }
      }
      return null;
    }

    async function resizeButtonToSize(b, newW, newH) {
      if (!activeDashId || !b) { return; }
      var payload = {
        id: b.id,
        title: b.title,
        icon_type: b.icon_type || "builtin",
        icon_value: b.icon_value || null,
        background_color: b.background_color || "#1f6feb",
        text_color: b.text_color || "#ffffff",
        width_cells: newW,
        height_cells: newH,
        grid_x: b.grid_x || 0,
        grid_y: b.grid_y || 0,
        show_icon: b.show_icon !== false,
        show_text: b.show_text !== false,
        text_size: b.text_size || null,
        text_position: b.text_position || null,
        border_config: b.border_config || null,
        sort_order: b.sort_order || 0,
        action_type: b.action ? b.action.action_type : "audio",
        behavior_type: b.action ? b.action.behavior_type : "single",
        configuration_json: b.action ? b.action.configuration_json : "{}",
        requires_confirmation: b.action ? !!b.action.requires_confirmation : false,
        enabled: b.action ? b.action.enabled !== false : true
      };
      try {
        await invoke("save_dashboard_button", {
          dashboardId: activeDashId,
          deviceId: activeProfileDeviceId,
          button: payload
        });
        selectedBtnId = b.id;
        await loadDashboardLayout(activeDashId);
        var updated = findButtonById(b.id);
        if (updated) { loadButtonIntoForm(updated); }
        showInfo("Button resized to " + newW + "×" + newH + ".");
      } catch (err) {
        showError("Failed to resize button (" + formatError(err) + ").");
      }
    }

    async function moveButtonToCoords(b, newX, newY) {
      if (!activeDashId || !b) { return; }
      var payload = {
        id: b.id,
        title: b.title,
        icon_type: b.icon_type || "builtin",
        icon_value: b.icon_value || null,
        background_color: b.background_color || "#1f6feb",
        text_color: b.text_color || "#ffffff",
        width_cells: b.width_cells || 1,
        height_cells: b.height_cells || 1,
        grid_x: newX,
        grid_y: newY,
        show_icon: b.show_icon !== false,
        show_text: b.show_text !== false,
        text_size: b.text_size || null,
        text_position: b.text_position || null,
        border_config: b.border_config || null,
        sort_order: b.sort_order || 0,
        action_type: b.action ? b.action.action_type : "audio",
        behavior_type: b.action ? b.action.behavior_type : "single",
        configuration_json: b.action ? b.action.configuration_json : "{}",
        requires_confirmation: b.action ? !!b.action.requires_confirmation : false,
        enabled: b.action ? b.action.enabled !== false : true
      };
      try {
        await invoke("save_dashboard_button", {
          dashboardId: activeDashId,
          deviceId: activeProfileDeviceId,
          button: payload
        });
        selectedBtnId = b.id;
        await loadDashboardLayout(activeDashId);
        var updated = findButtonById(b.id);
        if (updated) { loadButtonIntoForm(updated); }
        showInfo("Button moved to (" + newX + ", " + newY + ").");
      } catch (err) {
        showError("Failed to move button (" + formatError(err) + ").");
      }
    }

    async function loadDashboardLayout(dashId) {
      if (!dashId || !gridCanvas) { return; }
      var layout = await invoke("get_dashboard_layout", { dashboardId: dashId, deviceId: activeProfileDeviceId });
      currentLayoutButtons = (layout && layout.buttons) ? layout.buttons : [];

      gridCols = 6;
      gridRows = 4;
      for (var m = 0; m < currentLayoutButtons.length; m++) {
        var bm = currentLayoutButtons[m];
        var right = (bm.grid_x || 0) + (bm.width_cells || 1);
        var bottom = (bm.grid_y || 0) + (bm.height_cells || 1);
        if (right > gridCols) { gridCols = right; }
        if (bottom > gridRows) { gridRows = bottom; }
      }

      gridCanvas.style.setProperty("--grid-cols", String(gridCols));
      if (gridDimsEl) {
        gridDimsEl.textContent = "Grid: " + gridCols + " × " + gridRows;
      }

      var html = [];
      for (var r = 0; r < gridRows; r++) {
        for (var c = 0; c < gridCols; c++) {
          html.push(
            '<div class="designer-cell" data-gx="' + c + '" data-gy="' + r + '" ' +
            'style="grid-column:' + (c + 1) + ';grid-row:' + (r + 1) + ';">' +
            c + ',' + r + '</div>'
          );
        }
      }

      for (var i = 0; i < currentLayoutButtons.length; i++) {
        var b = currentLayoutButtons[i];
        var gx = (b.grid_x || 0) + 1;
        var gy = (b.grid_y || 0) + 1;
        var w = b.width_cells || 1;
        var h = b.height_cells || 1;
        var atype = b.action ? b.action.action_type : "none";
        var bg = b.background_color || "#1f6feb";
        var fg = b.text_color || "#ffffff";
        var selCls = (b.id === selectedBtnId) ? " selected" : "";
        var iconHtml = "";
        if (b.icon_value) {
          if (b.icon_value.indexOf("data:image/") === 0) {
            iconHtml = '<img src="' + escapeHtml(b.icon_value) + '" class="designer-btn-icon-img" alt="">';
          } else {
            iconHtml = '<span class="designer-btn-icon">' + escapeHtml(b.icon_value) + '</span>';
          }
        }
        html.push(
          '<div class="designer-btn' + selCls + '" draggable="true" data-idx="' + i + '" data-btn-id="' + escapeHtml(b.id) + '" ' +
          'style="grid-column:' + gx + ' / span ' + w + ';grid-row:' + gy + ' / span ' + h + ';background-color:' + escapeHtml(bg) + ';color:' + escapeHtml(fg) + ';">' +
            iconHtml +
            '<span class="designer-btn-title">' + escapeHtml(b.title) + '</span>' +
            '<span class="designer-btn-meta">' + w + 'x' + h + ' · ' + escapeHtml(atype) + '</span>' +
            '<span class="resize-handle resize-handle-e" data-dir="e" title="Genişlik"></span>' +
            '<span class="resize-handle resize-handle-s" data-dir="s" title="Yükseklik"></span>' +
            '<span class="resize-handle resize-handle-se" data-dir="se" title="Boyutlandır"></span>' +
          '</div>'
        );
      }

      gridCanvas.innerHTML = html.join("");

      function computeDropTargetFromPointer(clientX, clientY, b) {
        var gap = 8;
        var gridRect = gridCanvas.getBoundingClientRect();
        var cellStepX = ((gridRect.width - (gridCols - 1) * gap) / gridCols) + gap;
        var cellStepY = 74 + gap;
        var hoverCol = Math.max(0, Math.min(gridCols - 1, Math.floor((clientX - gridRect.left) / cellStepX)));
        var hoverRow = Math.max(0, Math.min(gridRows - 1, Math.floor((clientY - gridRect.top) / cellStepY)));
        var w = b.width_cells || 1;
        var h = b.height_cells || 1;
        var targetX = Math.max(0, Math.min(gridCols - w, hoverCol - dragGrabCol));
        var targetY = Math.max(0, Math.min(gridRows - h, hoverRow - dragGrabRow));
        return { x: targetX, y: targetY, w: w, h: h };
      }

      function handleGridDragOver(ev) {
        ev.preventDefault();
        var b = findButtonById(draggedBtnId);
        if (!b) { return; }
        var t = computeDropTargetFromPointer(ev.clientX, ev.clientY, b);
        var check = hasGridConflict(t.x, t.y, t.w, t.h, b.id);
        highlightDropTarget(t.x, t.y, t.w, t.h, check.valid);
        showGridWarning(check.valid ? null : check.reason);
      }

      function handleGridDrop(ev) {
        ev.preventDefault();
        var b = findButtonById(draggedBtnId);
        clearDropHighlights();
        if (!b) { return; }
        var t = computeDropTargetFromPointer(ev.clientX, ev.clientY, b);
        var check = hasGridConflict(t.x, t.y, t.w, t.h, b.id);
        if (!check.valid) {
          showGridWarning(check.reason);
          return;
        }
        showGridWarning(null);
        if (t.x !== (b.grid_x || 0) || t.y !== (b.grid_y || 0)) {
          moveButtonToCoords(b, t.x, t.y);
        }
      }

      var cells = gridCanvas.querySelectorAll(".designer-cell");
      for (var ci = 0; ci < cells.length; ci++) {
        cells[ci].addEventListener("click", function () {
          var cx = parseInt(this.getAttribute("data-gx"), 10) || 0;
          var cy = parseInt(this.getAttribute("data-gy"), 10) || 0;
          resetButtonForm(cx, cy);
        });
        cells[ci].addEventListener("dragover", handleGridDragOver);
        cells[ci].addEventListener("drop", handleGridDrop);
      }

      var btnEls = gridCanvas.querySelectorAll(".designer-btn");
      for (var bi = 0; bi < btnEls.length; bi++) {
        btnEls[bi].addEventListener("click", function () {
          var idx = parseInt(this.getAttribute("data-idx"), 10);
          if (currentLayoutButtons[idx]) {
            loadButtonIntoForm(currentLayoutButtons[idx]);
          }
        });
        btnEls[bi].addEventListener("dragover", handleGridDragOver);
        btnEls[bi].addEventListener("drop", handleGridDrop);
        btnEls[bi].addEventListener("dragstart", function (ev) {
          draggedBtnId = this.getAttribute("data-btn-id");
          var b = findButtonById(draggedBtnId);
          var gap = 8;
          var rect = this.getBoundingClientRect();
          var gridRect = gridCanvas.getBoundingClientRect();
          var cellStepX = ((gridRect.width - (gridCols - 1) * gap) / gridCols) + gap;
          var cellStepY = 74 + gap;
          var bw = b ? (b.width_cells || 1) : 1;
          var bh = b ? (b.height_cells || 1) : 1;
          dragGrabCol = Math.min(bw - 1, Math.max(0, Math.floor((ev.clientX - rect.left) / cellStepX)));
          dragGrabRow = Math.min(bh - 1, Math.max(0, Math.floor((ev.clientY - rect.top) / cellStepY)));
          this.classList.add("dragging");
          if (ev.dataTransfer) {
            ev.dataTransfer.effectAllowed = "move";
            ev.dataTransfer.setData("text/plain", draggedBtnId);
          }
        });
        btnEls[bi].addEventListener("dragend", function () {
          draggedBtnId = null;
          this.classList.remove("dragging");
          clearDropHighlights();
        });

        var handles = btnEls[bi].querySelectorAll(".resize-handle");
        for (var hi = 0; hi < handles.length; hi++) {
          handles[hi].addEventListener("mousedown", function (ev) {
            ev.stopPropagation();
            ev.preventDefault();
            var btnEl = this.parentElement;
            var bid = btnEl.getAttribute("data-btn-id");
            var b = findButtonById(bid);
            if (!b) { return; }

            var dir = this.getAttribute("data-dir") || "se";
            btnEl.setAttribute("draggable", "false");
            btnEl.classList.add("resizing");

            var gap = 8;
            var gridRect = gridCanvas.getBoundingClientRect();
            var cellW = (gridRect.width - (gridCols - 1) * gap) / gridCols;
            var cellH = 74;
            var bx = b.grid_x || 0;
            var by = b.grid_y || 0;
            var origW = b.width_cells || 1;
            var origH = b.height_cells || 1;
            var curW = origW;
            var curH = origH;
            var curValid = true;

            var preview = document.createElement("div");
            preview.className = "designer-resize-preview resize-valid";
            preview.style.left = (bx * (cellW + gap)) + "px";
            preview.style.top = (by * (cellH + gap)) + "px";
            preview.style.width = (origW * cellW + (origW - 1) * gap) + "px";
            preview.style.height = (origH * cellH + (origH - 1) * gap) + "px";
            var badge = document.createElement("span");
            badge.className = "designer-resize-badge";
            badge.textContent = origW + "×" + origH;
            preview.appendChild(badge);
            gridCanvas.appendChild(preview);

            function clampCells(val, maxVal) {
              return val < 1 ? 1 : (val > maxVal ? maxVal : val);
            }

            function onMouseMove(moveEv) {
              var relX = moveEv.clientX - gridRect.left - bx * (cellW + gap);
              var relY = moveEv.clientY - gridRect.top - by * (cellH + gap);
              var maxW = Math.min(12, Math.max(1, gridCols - bx));
              var maxH = Math.min(12, Math.max(1, gridRows - by));
              var snapW = clampCells(Math.round((relX + gap / 2) / (cellW + gap)), maxW);
              var snapH = clampCells(Math.round((relY + gap / 2) / (cellH + gap)), maxH);

              curW = (dir === "s") ? origW : snapW;
              curH = (dir === "e") ? origH : snapH;

              preview.style.width = (curW * cellW + (curW - 1) * gap) + "px";
              preview.style.height = (curH * cellH + (curH - 1) * gap) + "px";
              badge.textContent = curW + "×" + curH;

              var check = hasGridConflict(bx, by, curW, curH, b.id);
              curValid = check.valid;
              preview.classList.toggle("resize-valid", check.valid);
              preview.classList.toggle("resize-invalid", !check.valid);
              showGridWarning(check.valid ? null : check.reason);
            }

            function onMouseUp() {
              document.removeEventListener("mousemove", onMouseMove);
              document.removeEventListener("mouseup", onMouseUp);
              btnEl.setAttribute("draggable", "true");
              btnEl.classList.remove("resizing");

              if (curValid && (curW !== origW || curH !== origH)) {
                if (preview.parentNode) { preview.parentNode.removeChild(preview); }
                showGridWarning(null);
                resizeButtonToSize(b, curW, curH);
              } else {
                preview.style.width = (origW * cellW + (origW - 1) * gap) + "px";
                preview.style.height = (origH * cellH + (origH - 1) * gap) + "px";
                badge.textContent = origW + "×" + origH;
                window.setTimeout(function () {
                  if (preview.parentNode) { preview.parentNode.removeChild(preview); }
                  showGridWarning(null);
                }, 170);
              }
            }

            document.addEventListener("mousemove", onMouseMove);
            document.addEventListener("mouseup", onMouseUp);
          });
        }
      }
    }

    async function refreshDashboardsList() {
      var list = await invoke("list_dashboards");
      if (!dashSelect) { return; }
      dashSelect.innerHTML = "";
      if (!list || list.length === 0) {
        activeDashId = null;
        return;
      }
      var stillExists = false;
      for (var i = 0; i < list.length; i++) {
        if (list[i].id === activeDashId) { stillExists = true; }
      }
      if (!stillExists) {
        activeDashId = list[0].id;
      }
      for (var j = 0; j < list.length; j++) {
        var opt = document.createElement("option");
        opt.value = list[j].id;
        opt.textContent = list[j].name + (list[j].is_default ? " (default)" : "");
        if (list[j].id === activeDashId) { opt.selected = true; }
        dashSelect.appendChild(opt);
      }
      await loadDashboardLayout(activeDashId);
    }

    if (dashSelect) {
      dashSelect.addEventListener("change", function () {
        activeDashId = dashSelect.value;
        loadDashboardLayout(activeDashId);
      });
    }

    if (profileDeviceSelect) {
      profileDeviceSelect.addEventListener("change", function () {
        activeProfileDeviceId = profileDeviceSelect.value || null;
        if (resetProfileBtn) {
          if (activeProfileDeviceId) {
            resetProfileBtn.classList.remove("hidden");
          } else {
            resetProfileBtn.classList.add("hidden");
          }
        }
        resetButtonForm();
        loadDashboardLayout(activeDashId);
      });
    }

    if (resetProfileBtn) {
      resetProfileBtn.addEventListener("click", async function () {
        if (!activeDashId || !activeProfileDeviceId) { return; }
        try {
          await invoke("reset_device_dashboard_profile", {
            dashboardId: activeDashId,
            deviceId: activeProfileDeviceId
          });
          resetButtonForm();
          await loadDashboardLayout(activeDashId);
          showInfo("Device override reset to shared profile.");
        } catch (err) {
          showError("Failed to reset device profile (" + formatError(err) + ").");
        }
      });
    }

    var btnNew = document.getElementById("btn-dash-new");
    if (btnNew) {
      btnNew.addEventListener("click", async function () {
        var name = window.prompt("New dashboard name:", "Custom Deck");
        if (!name) { return; }
        try {
          var created = await invoke("create_dashboard", { name: name, description: null, isDefault: false });
          activeDashId = created.id;
          await refreshDashboardsList();
          showInfo("Dashboard created.");
        } catch (err) {
          showError("Failed to create dashboard (" + formatError(err) + ").");
        }
      });
    }

    var btnRename = document.getElementById("btn-dash-rename");
    if (btnRename) {
      btnRename.addEventListener("click", async function () {
        if (!activeDashId) { return; }
        var name = window.prompt("Rename dashboard:", "");
        if (!name) { return; }
        try {
          await invoke("rename_dashboard", { dashboardId: activeDashId, newName: name });
          await refreshDashboardsList();
          showInfo("Dashboard renamed.");
        } catch (err) {
          showError("Failed to rename dashboard (" + formatError(err) + ").");
        }
      });
    }

    var btnClone = document.getElementById("btn-dash-clone");
    if (btnClone) {
      btnClone.addEventListener("click", async function () {
        if (!activeDashId) { return; }
        var name = window.prompt("Cloned dashboard name:", "Cloned Deck");
        if (!name) { return; }
        try {
          var cloned = await invoke("clone_dashboard", { sourceDashboardId: activeDashId, newName: name });
          activeDashId = cloned.id;
          await refreshDashboardsList();
          showInfo("Dashboard cloned.");
        } catch (err) {
          showError("Failed to clone dashboard (" + formatError(err) + ").");
        }
      });
    }

    var btnDelete = document.getElementById("btn-dash-delete");
    if (btnDelete) {
      btnDelete.addEventListener("click", async function () {
        if (!activeDashId) { return; }
        try {
          await invoke("delete_dashboard", { dashboardId: activeDashId });
          activeDashId = null;
          await refreshDashboardsList();
          showInfo("Dashboard deleted.");
        } catch (err) {
          showError("Failed to delete dashboard (" + formatError(err) + ").");
        }
      });
    }

    var btnFormReset = document.getElementById("btn-edit-reset");
    if (btnFormReset) {
      btnFormReset.addEventListener("click", function () { resetButtonForm(); });
    }

    var btnFormDelete = document.getElementById("btn-edit-delete");
    if (btnFormDelete) {
      btnFormDelete.addEventListener("click", async function () {
        var bid = document.getElementById("btn-edit-id").value;
        if (!bid) { return; }
        try {
          await invoke("delete_dashboard_button", {
            buttonId: bid,
            dashboardId: activeDashId,
            deviceId: activeProfileDeviceId
          });
          resetButtonForm();
          await loadDashboardLayout(activeDashId);
          showInfo("Button deleted.");
        } catch (err) {
          showError("Failed to delete button (" + formatError(err) + ").");
        }
      });
    }

    var actTypeEl = document.getElementById("btn-edit-action-type");
    if (actTypeEl) {
      actTypeEl.addEventListener("change", function () {
        populatePresetOptions(this.value);
      });
    }

    var applyPresetBtn = document.getElementById("btn-apply-preset");
    if (applyPresetBtn) {
      applyPresetBtn.addEventListener("click", applySelectedPreset);
    }

    var installedAppSelect = document.getElementById("btn-installed-app");
    var applyInstalledAppBtn = document.getElementById("btn-apply-installed-app");
    var installedAppsMap = {};

    async function loadInstalledAppsList() {
      if (!installedAppSelect) { return; }
      try {
        var apps = await invoke("list_installed_apps");
        installedAppsMap = {};
        installedAppSelect.innerHTML = '<option value="">Uygulama seçin...</option>';
        if (apps && apps.length > 0) {
          for (var i = 0; i < apps.length; i++) {
            var a = apps[i];
            installedAppsMap[a.desktop_id] = a;
            var opt = document.createElement("option");
            opt.value = a.desktop_id;
            opt.textContent = a.name + " (" + a.desktop_id + ")";
            installedAppSelect.appendChild(opt);
          }
        }
      } catch (err) {
        // ignore scan failures silently in UI
      }
    }

    if (applyInstalledAppBtn) {
      applyInstalledAppBtn.addEventListener("click", function () {
        if (!installedAppSelect || !installedAppSelect.value) { return; }
        var did = installedAppSelect.value;
        var appEntry = installedAppsMap[did];
        var appName = (appEntry && appEntry.name) ? appEntry.name : did;
        var actEl = document.getElementById("btn-edit-action-type");
        var titleEl = document.getElementById("btn-edit-title");
        var iconEl = document.getElementById("btn-edit-icon");
        var cfgEl = document.getElementById("btn-edit-config");
        if (actEl) {
          actEl.value = "command";
          populatePresetOptions("command");
        }
        if (titleEl && !titleEl.value.trim()) {
          titleEl.value = appName;
        }
        if (iconEl && appEntry && appEntry.icon_data_url) {
          iconEl.value = appEntry.icon_data_url;
        }
        if (cfgEl) {
          cfgEl.value = JSON.stringify({ desktop_id: did }, null, 2);
        }
      });
    }

    loadInstalledAppsList();

    var placementInputs = ["btn-edit-size", "btn-edit-x", "btn-edit-y"];
    for (var pi = 0; pi < placementInputs.length; pi++) {
      var pEl = document.getElementById(placementInputs[pi]);
      if (pEl) {
        pEl.addEventListener("change", validateInspectorPlacement);
      }
    }

    if (form) {
      form.addEventListener("submit", async function (ev) {
        ev.preventDefault();
        if (!activeDashId) { return; }
        var placement = validateInspectorPlacement();
        if (!placement.valid) {
          showError(placement.reason);
          return;
        }
        var cfgText = document.getElementById("btn-edit-config").value || "{}";
        try {
          JSON.parse(cfgText);
        } catch (jsonErr) {
          showError("Configuration JSON is invalid: " + jsonErr.message);
          return;
        }
        var sz = parseSizeValue(document.getElementById("btn-edit-size").value);
        var editId = document.getElementById("btn-edit-id").value || null;
        var iconVal = (document.getElementById("btn-edit-icon").value || "").trim() || null;
        var payload = {
          id: editId,
          title: document.getElementById("btn-edit-title").value,
          icon_type: "builtin",
          icon_value: iconVal,
          background_color: document.getElementById("btn-edit-bg").value || null,
          text_color: document.getElementById("btn-edit-fg").value || null,
          width_cells: sz.w,
          height_cells: sz.h,
          grid_x: parseInt(document.getElementById("btn-edit-x").value, 10) || 0,
          grid_y: parseInt(document.getElementById("btn-edit-y").value, 10) || 0,
          show_icon: true,
          show_text: true,
          text_size: null,
          text_position: null,
          border_config: null,
          sort_order: currentLayoutButtons.length,
          action_type: document.getElementById("btn-edit-action-type").value,
          behavior_type: document.getElementById("btn-edit-behavior").value,
          configuration_json: cfgText,
          requires_confirmation: document.getElementById("btn-edit-confirm").checked,
          enabled: true
        };
        try {
          await invoke("save_dashboard_button", {
            dashboardId: activeDashId,
            deviceId: activeProfileDeviceId,
            button: payload
          });
          resetButtonForm();
          await loadDashboardLayout(activeDashId);
          showInfo("Button saved.");
        } catch (err) {
          showError("Failed to save button (" + formatError(err) + ").");
        }
      });
    }

    populatePresetOptions("audio");
    refreshDashboardsList();
  }

  function wireControls(invoke) {
    var applyBtn = document.getElementById("btn-apply-iface");
    var refreshBtn = document.getElementById("btn-refresh-iface");
    var refreshPairingBtn = document.getElementById("btn-refresh-pairing");
    var copyBtn = document.getElementById("btn-copy-url");
    var selectEl = document.getElementById("iface-select");

    if (copyBtn) {
      copyBtn.addEventListener("click", async function () {
        if (!currentDashboardUrl) {
          return;
        }
        try {
          if (navigator.clipboard && navigator.clipboard.writeText) {
            await navigator.clipboard.writeText(currentDashboardUrl);
            showInfo("Dashboard URL copied to clipboard.");
          } else {
            showInfo("Copy URL manually: " + currentDashboardUrl);
          }
        } catch (err) {
          showInfo("Copy URL manually: " + currentDashboardUrl);
        }
      });
    }

    if (refreshPairingBtn) {
      refreshPairingBtn.addEventListener("click", async function () {
        clearError();
        try {
          await refreshPairingAndDevices(invoke);
        } catch (err) {
          showError("Failed to refresh pairing list (" + formatError(err) + ").");
        }
      });
    }

    if (applyBtn && selectEl) {
      applyBtn.addEventListener("click", async function () {
        applyBtn.disabled = true;
        clearError();
        try {
          var chosen = selectEl.value || "auto";
          var updated = await invoke("select_network_interface", {
            interfaceName: chosen
          });
          renderServerStatus(updated);
          await refreshQr(invoke);
          showInfo("Network interface updated to '" + chosen + "'.");
        } catch (err) {
          showError("Failed to apply network interface (" + formatError(err) + ").");
        } finally {
          applyBtn.disabled = false;
        }
      });
    }

    if (refreshBtn && selectEl) {
      refreshBtn.addEventListener("click", async function () {
        refreshBtn.disabled = true;
        clearError();
        try {
          await refreshInterfaces(invoke, selectEl.value || "auto");
        } catch (err) {
          showError("Failed to refresh interfaces (" + formatError(err) + ").");
        } finally {
          refreshBtn.disabled = false;
        }
      });
    }
  }

  async function bootstrapFoundation() {
    if (!window.__TAURI__ || !window.__TAURI__.core || !window.__TAURI__.event) {
      showError("Tauri IPC bridge is unavailable.");
      return;
    }

    var invoke = window.__TAURI__.core.invoke;
    var eventApi = window.__TAURI__.event;
    var readyHandled = false;

    wireControls(invoke);

    try {
      await eventApi.listen("app://navigate", function (event) {
        if (event && event.payload && event.payload.section) {
          navigateToSection(event.payload.section);
        }
      });

      await eventApi.listen("server://status-changed", async function (event) {
        if (event && event.payload) {
          renderServerStatus(event.payload);
          try {
            await refreshQr(invoke);
          } catch (e) {
            // ignore transient QR refresh errors
          }
        }
      });

      await eventApi.listen("pairing://updated", async function () {
        try {
          await refreshPairingAndDevices(invoke);
        } catch (e) {
          // ignore transient pairing refresh errors
        }
      });

      await eventApi.listen("action://confirmation-required", async function () {
        try {
          await refreshDesktopConfirmations(invoke);
        } catch (e) {
          // ignore transient confirmation refresh errors
        }
      });

      var unlisten = await eventApi.listen("app://ready", async function () {
        if (readyHandled) {
          return;
        }
        readyHandled = true;

        try {
          if (typeof unlisten === "function") {
            unlisten();
          }
          await fetchFoundationData(invoke);
        } catch (err) {
          showError("Backend IPC call failed (" + formatError(err) + ").");
        }
      });

      var ack = await invoke("notify_frontend_ready");
      if (ack && ack.already_ready && !readyHandled) {
        readyHandled = true;
        if (typeof unlisten === "function") {
          unlisten();
        }
        await fetchFoundationData(invoke);
      }
    } catch (err) {
      showError("Frontend readiness handshake failed (" + formatError(err) + ").");
    }
  }

  document.addEventListener("DOMContentLoaded", bootstrapFoundation);
})();
