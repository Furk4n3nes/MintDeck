(function () {
  "use strict";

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

  function navigateToSection(section) {
    var sectionMap = {
      "dashboard": "section-dashboard",
      "server-status": "section-server-status",
      "settings": "section-settings"
    };

    var targetId = sectionMap[section] || "section-dashboard";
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

  function renderCaInfo(caInfo) {
    if (!caInfo) {
      return;
    }
    setText("ca-algo", caInfo.algorithm);
    setText("ca-subject", caInfo.subject);
    setText("ca-sha256", caInfo.sha256_fingerprint);
    setText("ca-not-before", caInfo.not_before_utc);
    setText("ca-not-after", caInfo.not_after_utc);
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
      invoke("get_ca_certificate_info")
    ]);

    var info = results[0];
    var health = results[1];
    var settings = results[2];
    var serverStatus = results[3];
    var interfaces = results[4];
    var caInfo = results[5];

    setText("app-title", info.name);
    setText("app-phase", info.phase);
    setText("info-version", info.version);
    setText("info-os", info.os);
    setText("info-arch", info.arch);
    setText("info-desktop", info.desktop_environment);
    setText("info-session", info.session_type);

    renderServerStatus(serverStatus);
    populateInterfaces(interfaces || [], settings.network_interface);
    renderCaInfo(caInfo);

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
  }

  function wireControls(invoke) {
    var applyBtn = document.getElementById("btn-apply-iface");
    var refreshBtn = document.getElementById("btn-refresh-iface");
    var exportBtn = document.getElementById("btn-export-ca");
    var selectEl = document.getElementById("iface-select");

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

    if (exportBtn) {
      exportBtn.addEventListener("click", async function () {
        exportBtn.disabled = true;
        clearError();
        try {
          var res = await invoke("export_ca_certificate");
          if (res && res.exported) {
            setText("ca-export-status", "Exported ca.crt to: " + res.path);
            showInfo("Public Local Root CA certificate exported to " + res.path);
          } else {
            setText("ca-export-status", "CA certificate export cancelled.");
          }
        } catch (err) {
          showError("Failed to export CA certificate (" + formatError(err) + ").");
        } finally {
          exportBtn.disabled = false;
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

      await eventApi.listen("server://status-changed", function (event) {
        if (event && event.payload) {
          renderServerStatus(event.payload);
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
