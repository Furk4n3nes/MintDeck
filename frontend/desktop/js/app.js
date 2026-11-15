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

  function renderPairedDevices(list, invoke) {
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
      cpuModel + cpuUsage + " (" + snap.cpu.logical_cores + " cores) | Freq: " + cpuFreq + " | Temp: " + cpuTemp
    );

    if (snap.cpu.per_core_frequency_ghz && snap.cpu.per_core_frequency_ghz.length > 0) {
      var coreParts = [];
      for (var c = 0; c < snap.cpu.per_core_frequency_ghz.length; c++) {
        var f = snap.cpu.per_core_frequency_ghz[c];
        coreParts.push("C" + c + ": " + (f !== null ? f.toFixed(2) + "G" : "N/A"));
      }
      setText("mon-cpu-cores", coreParts.join(" | "));
    } else {
      setText("mon-cpu-cores", "Unavailable");
    }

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
    window.setInterval(poll, 1500);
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
