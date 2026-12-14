(() => {
  const state = {
    csrfToken: "",
    oauthVerified: false,
    oauthEmail: "",
    oauthSub: "",
    folderVerified: null,
    logoReady: false,
    calYear: 1995,
    calMonth: 0,
  };

  const $ = (id) => document.getElementById(id);
  const setErr = (field, msg) => {
    const el = $("err-" + field);
    if (el) el.textContent = msg || "";
  };

  async function api(method, path, bodyObj) {
    const opts = {
      method,
      headers: {
        "Content-Type": "application/json",
        "X-Cuprum-CSRF": state.csrfToken,
      },
    };
    if (bodyObj !== undefined) {
      opts.body = JSON.stringify(bodyObj);
    }
    const resp = await fetch(path, opts);
    const data = await resp.json().catch(() => ({}));
    if (!resp.ok) {
      throw new Error(data.error || data.message || `HTTP ${resp.status}`);
    }
    return data;
  }

  function renderCalendar() {
    const today = new Date();
    const daysEl = $("cal-days");
    daysEl.innerHTML = "";
    const firstDay = new Date(state.calYear, state.calMonth, 1).getDay();
    const totalDays = new Date(state.calYear, state.calMonth + 1, 0).getDate();
    for (let i = 0; i < firstDay; i += 1) {
      daysEl.appendChild(document.createElement("span"));
    }
    const currentVal = $("date_of_birth").value.trim();
    for (let d = 1; d <= totalDays; d += 1) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "cal-day-btn";
      btn.textContent = String(d);
      const iso = `${state.calYear}-${String(state.calMonth + 1).padStart(2, "0")}-${String(d).padStart(2, "0")}`;
      const cellDate = new Date(state.calYear, state.calMonth, d);
      if (cellDate > today) {
        btn.disabled = true;
      }
      if (currentVal === iso) {
        btn.classList.add("selected");
      }
      btn.addEventListener("click", () => {
        $("date_of_birth").value = iso;
        setErr("date_of_birth", "");
        renderCalendar();
      });
      daysEl.appendChild(btn);
    }
  }

  function initCalendar() {
    const months = [
      "January", "February", "March", "April", "May", "June",
      "July", "August", "September", "October", "November", "December"
    ];
    const mSel = $("cal-month");
    months.forEach((m, idx) => {
      const opt = document.createElement("option");
      opt.value = String(idx);
      opt.textContent = m;
      mSel.appendChild(opt);
    });
    const ySel = $("cal-year");
    const thisYear = new Date().getFullYear();
    for (let y = thisYear; y >= 1900; y -= 1) {
      const opt = document.createElement("option");
      opt.value = String(y);
      opt.textContent = String(y);
      ySel.appendChild(opt);
    }
    mSel.value = String(state.calMonth);
    ySel.value = String(state.calYear);

    mSel.addEventListener("change", () => {
      state.calMonth = Number(mSel.value);
      renderCalendar();
    });
    ySel.addEventListener("change", () => {
      state.calYear = Number(ySel.value);
      renderCalendar();
    });
    $("cal-prev-month").addEventListener("click", () => {
      state.calMonth -= 1;
      if (state.calMonth < 0) { state.calMonth = 11; state.calYear -= 1; }
      mSel.value = String(state.calMonth);
      ySel.value = String(state.calYear);
      renderCalendar();
    });
    $("cal-next-month").addEventListener("click", () => {
      state.calMonth += 1;
      if (state.calMonth > 11) { state.calMonth = 0; state.calYear += 1; }
      mSel.value = String(state.calMonth);
      ySel.value = String(state.calYear);
      renderCalendar();
    });
    $("toggle-calendar-btn").addEventListener("click", () => {
      const box = $("dob-calendar-dialog");
      const open = box.classList.toggle("hidden");
      $("toggle-calendar-btn").setAttribute("aria-expanded", String(!open));
      renderCalendar();
    });
    $("cal-clear").addEventListener("click", () => {
      $("date_of_birth").value = "";
      renderCalendar();
    });
    $("cal-close").addEventListener("click", () => {
      $("dob-calendar-dialog").classList.add("hidden");
      $("toggle-calendar-btn").setAttribute("aria-expanded", "false");
    });
    renderCalendar();
  }

  async function refreshStatus() {
    const data = await api("GET", "/api/status");
    state.csrfToken = data.csrf_token || "";
    $("session-ttl-pill").textContent = `Session TTL: ${data.session_remaining_seconds}s`;
    $("keystore-pill").textContent = `Keystore: ${data.key_backend || "unknown"}`;
    $("summary-local-path").textContent = data.local_config_path || "-";
    if (data.oauth && data.oauth.authenticated) {
      state.oauthVerified = true;
      state.oauthEmail = data.oauth.account_email || "";
      state.oauthSub = data.oauth.provider_subject || "";
      const badge = $("oauth-status-badge");
      badge.textContent = `Verified: ${state.oauthEmail}`;
      badge.classList.add("ok");
      $("summary-account").textContent = state.oauthEmail;
    }
  }

  ["full_name", "username", "email", "date_of_birth", "oauth_client_id", "picker_project_number"].forEach((id) => {
    $(id).addEventListener("blur", async () => {
      const val = $(id).value;
      if (!val.trim() && (id === "date_of_birth" || id === "picker_project_number")) {
        setErr(id, "");
        return;
      }
      try {
        await api("POST", "/api/validate-field", { field: id, value: val });
        setErr(id, "");
      } catch (e) {
        setErr(id, e.message);
      }
    });
  });

  $("profile_logo_input").addEventListener("change", async (ev) => {
    setErr("profile_logo", "");
    const file = ev.target.files && ev.target.files[0];
    if (!file) return;
    if (file.size > 2 * 1024 * 1024) {
      setErr("profile_logo", "Logo exceeds 2 MiB maximum upload size.");
      return;
    }
    const buf = await file.arrayBuffer();
    const bytes = new Uint8Array(buf);
    let bin = "";
    for (let i = 0; i < bytes.length; i += 1) bin += String.fromCharCode(bytes[i]);
    const contentBase64 = btoa(bin);
    try {
      const res = await api("POST", "/api/upload-logo", { filename: file.name, content_base64: contentBase64 });
      state.logoReady = true;
      $("logo-preview-img").src = `/api/logo-preview?t=${Date.now()}`;
      $("logo-preview-img").classList.remove("hidden");
      $("logo-preview-placeholder").textContent = `${res.format.toUpperCase()} (${res.size_bytes} bytes)`;
    } catch (e) {
      state.logoReady = false;
      setErr("profile_logo", e.message);
    }
  });

  $("test-google-cfg-btn").addEventListener("click", async () => {
    setErr("google_section", "");
    try {
      const res = await api("POST", "/api/google/test-config", {
        oauth_client_id: $("oauth_client_id").value,
        picker_project_number: $("picker_project_number").value || null,
        picker_api_key: $("picker_api_key").value,
        google_api_key: $("google_api_key").value || null,
        drive_api_enabled: $("drive_api_enabled").checked,
        picker_api_enabled: $("picker_api_enabled").checked,
      });
      $("oauth-status-badge").textContent = res.message || "Config valid (OAuth sign-in required)";
    } catch (e) {
      setErr("google_section", e.message);
    }
  });

  $("oauth-signin-btn").addEventListener("click", async () => {
    setErr("google_section", "");
    try {
      const res = await api("POST", "/api/google/oauth/start", {
        oauth_client_id: $("oauth_client_id").value,
        picker_project_number: $("picker_project_number").value || null,
        picker_api_key: $("picker_api_key").value,
        email_hint: $("email").value || null,
      });
      state.oauthVerified = Boolean(res.authenticated);
      state.oauthEmail = res.account_email || "";
      state.oauthSub = res.provider_subject || "";
      const badge = $("oauth-status-badge");
      badge.textContent = `Verified: ${state.oauthEmail}`;
      badge.classList.add("ok");
      $("summary-account").textContent = state.oauthEmail;
      if (!$("email").value.trim() && state.oauthEmail) {
        $("email").value = state.oauthEmail;
      }
    } catch (e) {
      setErr("google_section", e.message);
    }
  });

  function renderFolderVerified(res) {
    state.folderVerified = res;
    $("verified-folder-name").textContent = res.folder_name || "Cuprum";
    $("verified-folder-id").textContent = res.folder_id;
    $("verified-folder-account").textContent = res.account_email || state.oauthEmail;
    const p = res.permissions || {};
    $("verified-folder-perms").textContent = `read=${!!p.can_read}, create=${!!p.can_create}, update=${!!p.can_update}, delete=${!!p.can_delete}`;
    $("folder-verified-box").classList.remove("hidden");
    $("drive_folder_url").value = res.folder_url;
    $("summary-drive-dest").textContent = `${res.folder_name || "Folder"} (${res.folder_id})`;
  }

  $("verify-folder-btn").addEventListener("click", async () => {
    setErr("drive_folder_url", "");
    try {
      const res = await api("POST", "/api/google/folder/verify", {
        folder_url: $("drive_folder_url").value,
        account_email: state.oauthEmail,
        provider_subject: state.oauthSub,
      });
      renderFolderVerified(res);
    } catch (e) {
      setErr("drive_folder_url", e.message);
    }
  });

  $("open-picker-btn").addEventListener("click", async () => {
    setErr("drive_folder_url", "");
    try {
      const res = await api("POST", "/api/google/picker", {
        oauth_client_id: $("oauth_client_id").value,
        picker_project_number: $("picker_project_number").value || null,
        picker_api_key: $("picker_api_key").value,
        account_email: state.oauthEmail,
        provider_subject: state.oauthSub,
      });
      renderFolderVerified(res);
    } catch (e) {
      setErr("drive_folder_url", e.message);
    }
  });

  $("cancel-btn").addEventListener("click", async () => {
    try { await api("POST", "/api/registration/cancel", {}); } catch (_) {}
    $("registration-form").classList.add("hidden");
    $("completion-title").textContent = "Registration Cancelled";
    $("completion-message").textContent = "No partial profile or credentials were saved. You may close this tab.";
    $("completion-panel").classList.remove("hidden");
  });

  $("registration-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    setErr("submit", "");
    try {
      const res = await api("POST", "/api/registration/submit", {
        full_name: $("full_name").value,
        username: $("username").value,
        email: $("email").value,
        date_of_birth: $("date_of_birth").value.trim() || null,
        appearance: {
          theme: $("appearance_theme").value,
          accent: $("appearance_accent").value,
        },
        oauth_client_id: $("oauth_client_id").value,
        picker_project_number: $("picker_project_number").value.trim() || null,
        picker_api_key: $("picker_api_key").value,
        google_api_key: $("google_api_key").value.trim() || null,
        drive_api_enabled: $("drive_api_enabled").checked,
        picker_api_enabled: $("picker_api_enabled").checked,
        folder_url: $("drive_folder_url").value,
        folder_confirmed: $("folder_confirmed").checked,
        drive_synchronization: $("drive_synchronization").checked,
        synchronize_date_of_birth: $("synchronize_date_of_birth").checked,
        synchronize_profile_logo: $("synchronize_profile_logo").checked,
      });
      $("registration-form").classList.add("hidden");
      $("completion-panel").classList.remove("hidden");
      $("completion-title").textContent = res.sync_status === "synced"
        ? "Registration Complete & Synced"
        : "Saved Locally (Drive Sync Pending)";
      $("completion-message").textContent = res.message || "Cuprum profile saved.";
      if (res.sync_status !== "synced" && $("drive_synchronization").checked) {
        $("retry-sync-btn").classList.remove("hidden");
      }
    } catch (e) {
      setErr("submit", e.message);
    }
  });

  $("retry-sync-btn").addEventListener("click", async () => {
    try {
      const res = await api("POST", "/api/registration/retry-sync", {});
      $("completion-title").textContent = "Registration Complete & Synced";
      $("completion-message").textContent = res.message || "Google Drive synchronization succeeded.";
      $("retry-sync-btn").classList.add("hidden");
    } catch (e) {
      $("completion-message").textContent = `Retry failed: ${e.message}`;
    }
  });

  initCalendar();
  refreshStatus().catch((e) => setErr("submit", e.message));
})();
