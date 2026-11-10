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

  async function fetchFoundationData(invoke) {
    var results = await Promise.all([
      invoke("get_app_info"),
      invoke("get_foundation_health"),
      invoke("get_settings"),
      invoke("get_server_status")
    ]);

    var info = results[0];
    var health = results[1];
    var settings = results[2];
    var serverStatus = results[3];

    setText("app-title", info.name);
    setText("app-phase", info.phase);
    setText("info-version", info.version);
    setText("info-os", info.os);
    setText("info-arch", info.arch);
    setText("info-desktop", info.desktop_environment);
    setText("info-session", info.session_type);

    setText("srv-status", serverStatus.display_text);
    setText("srv-port", serverStatus.configured_port);
    setText("srv-iface", serverStatus.configured_interface);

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

  async function bootstrapFoundation() {
    if (!window.__TAURI__ || !window.__TAURI__.core || !window.__TAURI__.event) {
      showError("Tauri IPC bridge is unavailable.");
      return;
    }

    var invoke = window.__TAURI__.core.invoke;
    var eventApi = window.__TAURI__.event;
    var readyHandled = false;

    try {
      // Subscribe to tray navigation events (uses existing core:event:allow-listen).
      await eventApi.listen("app://navigate", function (event) {
        if (event && event.payload && event.payload.section) {
          navigateToSection(event.payload.section);
        }
      });

      // 1. Register app://ready listener BEFORE notifying Rust backend.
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
          var detail = err && err.message ? err.code + ": " + err.message : String(err);
          showError("Backend IPC call failed (" + detail + ").");
        }
      });

      // 2. Notify Rust backend that listeners are registered so it emits app://ready.
      var ack = await invoke("notify_frontend_ready");
      if (ack && ack.already_ready && !readyHandled) {
        readyHandled = true;
        if (typeof unlisten === "function") {
          unlisten();
        }
        await fetchFoundationData(invoke);
      }
    } catch (err) {
      var detail = err && err.message ? err.code + ": " + err.message : String(err);
      showError("Frontend readiness handshake failed (" + detail + ").");
    }
  }

  document.addEventListener("DOMContentLoaded", bootstrapFoundation);
})();
