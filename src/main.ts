import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { getLang, setLang, t, Lang } from "./i18n";

interface DeviceDescriptor {
  id: string;
  name: string;
  is_default: boolean;
  is_loopback: boolean;
}

interface DeviceList {
  microphones: DeviceDescriptor[];
  system_audio: DeviceDescriptor[];
  default_microphone?: string;
  default_system_audio?: string;
}

interface AudioLevels {
  mic: number;
  system: number;
  mic_db: number;
  system_db: number;
}

interface RecordingResult {
  session_dir: string;
  mixed_file?: string | null;
  mic_file?: string | null;
  system_file?: string | null;
  duration_seconds: number;
  format: string;
  track_mode: "separate" | "mixed" | "all";
}

// State
let isRecording = false;
let isPaused = false;
let isMicMuted = false;
let currentFormat = "mp3";
let currentTrackMode: "all" | "separate" | "mixed" = "all";
let micGainDb = 0.0;
let sysGainDb = 0.0;
let selectedSaveDir = "";
let recordingSeconds = 0;
let timerInterval: number | null = null;
let meterInterval: number | null = null;
let lastSessionDir = "";
let lastResult: RecordingResult | null = null;

// DOM Elements
let micSelect: HTMLSelectElement;
let sysSelect: HTMLSelectElement;
let refreshBtn: HTMLButtonElement;
let recordBtn: HTMLButtonElement;
let recordBtnText: HTMLElement;
let pauseBtn: HTMLButtonElement;
let muteBtn: HTMLButtonElement;
let statusIndicator: HTMLElement;
let statusText: HTMLElement;
let timerEl: HTMLElement;
let micMeterBar: HTMLElement;
let sysMeterBar: HTMLElement;
let micDbEl: HTMLElement;
let sysDbEl: HTMLElement;
let saveDirInput: HTMLInputElement;
let browseDirBtn: HTMLButtonElement;
let modeChips: NodeListOf<HTMLButtonElement>;
let formatChips: NodeListOf<HTMLButtonElement>;
let micGainSlider: HTMLInputElement;
let sysGainSlider: HTMLInputElement;
let micGainVal: HTMLElement;
let sysGainVal: HTMLElement;
let resetGainBtn: HTMLButtonElement;
let resultCard: HTMLElement;
let fileListEl: HTMLElement;
let openFolderBtn: HTMLButtonElement;
let langBtns: NodeListOf<HTMLButtonElement>;
let permissionBanner: HTMLElement;
let grantPermissionBtn: HTMLButtonElement;

function formatDbString(val: number): string {
  const prefix = val > 0 ? "+" : "";
  return `${prefix}${val.toFixed(1)} dB`;
}

function applyTranslations() {
  document.querySelectorAll("[data-i18n]").forEach((el) => {
    const key = el.getAttribute("data-i18n") as any;
    if (key && (el as HTMLElement).tagName !== "INPUT") {
      el.textContent = t(key);
    }
  });

  if (refreshBtn) {
    refreshBtn.title = t("refreshTooltip");
  }

  if (muteBtn) {
    muteBtn.textContent = isMicMuted ? t("btnUnmuteMic") : t("btnMuteMic");
  }

  if (statusText && recordBtnText) {
    if (!isRecording) {
      statusText.textContent = t("statusReady");
      recordBtnText.textContent = t("btnStartRecord");
    } else if (isPaused) {
      statusText.textContent = t("statusPaused");
      recordBtnText.textContent = t("btnStopRecord");
      if (pauseBtn) pauseBtn.textContent = t("btnResumeRecord");
    } else {
      statusText.textContent = t("statusRecording");
      recordBtnText.textContent = t("btnStopRecord");
      if (pauseBtn) pauseBtn.textContent = t("btnPauseRecord");
    }
  }

  const current = getLang();
  if (langBtns) {
    langBtns.forEach((btn) => {
      if (btn.dataset.lang === current) {
        btn.classList.add("active");
      } else {
        btn.classList.remove("active");
      }
    });
  }

  if (lastResult) {
    renderResultCard(lastResult);
  }
}

function formatTime(totalSeconds: number): string {
  const h = Math.floor(totalSeconds / 3600);
  const m = Math.floor((totalSeconds % 3600) / 60);
  const s = totalSeconds % 60;
  return `${h.toString().padStart(2, "0")}:${m.toString().padStart(2, "0")}:${s.toString().padStart(2, "0")}`;
}

async function checkPermissions() {
  try {
    const hasPerm = await invoke<boolean>("check_system_audio_permission");
    if (!hasPerm && permissionBanner) {
      permissionBanner.style.display = "flex";
    } else if (permissionBanner) {
      permissionBanner.style.display = "none";
    }
  } catch (err) {
    console.error("Permission check error:", err);
  }
}

async function loadDevices() {
  if (!micSelect || !sysSelect) return;
  try {
    const list = await invoke<DeviceList>("get_audio_devices");

    // Microphones
    micSelect.innerHTML = "";
    if (!list.microphones || list.microphones.length === 0) {
      micSelect.innerHTML = `<option value="">${t("noMicsFound")}</option>`;
    } else {
      list.microphones.forEach((dev) => {
        const opt = document.createElement("option");
        opt.value = dev.id;
        opt.textContent = `${dev.is_default ? "★ " : ""}${dev.name}`;
        if (dev.id === list.default_microphone) {
          opt.selected = true;
        }
        micSelect.appendChild(opt);
      });
    }

    // System Audio
    sysSelect.innerHTML = "";
    if (!list.system_audio || list.system_audio.length === 0) {
      sysSelect.innerHTML = `<option value="">${t("noSysFound")}</option>`;
    } else {
      list.system_audio.forEach((dev) => {
        const opt = document.createElement("option");
        opt.value = dev.id;
        if (dev.id === "__macos_sck__") {
          opt.textContent = `★ ${t("sckDeviceName")}`;
        } else {
          opt.textContent = `${dev.is_default ? "★ " : ""}${dev.name}`;
        }
        if (dev.id === list.default_system_audio || dev.id === "__macos_sck__") {
          opt.selected = true;
        }
        sysSelect.appendChild(opt);
      });
    }
  } catch (err) {
    console.error("Failed to load audio devices:", err);
  }
}

async function initSaveDir() {
  if (!saveDirInput) return;
  try {
    const defaultDir = await invoke<string>("get_default_save_dir");
    selectedSaveDir = defaultDir;
    saveDirInput.value = defaultDir;
  } catch (err) {
    console.error("Failed to get default directory:", err);
  }
}

async function pickFolder() {
  try {
    const selected = await open({
      directory: true,
      multiple: false,
      defaultPath: selectedSaveDir || undefined,
    });
    if (selected && typeof selected === "string") {
      selectedSaveDir = selected;
      if (saveDirInput) {
        saveDirInput.value = selected;
      }
    }
  } catch (err) {
    console.error("Failed to pick folder:", err);
  }
}

function startMeterPolling() {
  meterInterval = window.setInterval(async () => {
    try {
      const levels = await invoke<AudioLevels>("get_audio_levels");
      
      if (micMeterBar && micDbEl) {
        const micPct = Math.min(100, Math.round(levels.mic * 100));
        micMeterBar.style.width = `${micPct}%`;
        micDbEl.textContent = levels.mic > 0.001 ? `${levels.mic_db.toFixed(1)} dB` : "-60 dB";
      }

      if (sysMeterBar && sysDbEl) {
        const sysPct = Math.min(100, Math.round(levels.system * 100));
        sysMeterBar.style.width = `${sysPct}%`;
        sysDbEl.textContent = levels.system > 0.001 ? `${levels.system_db.toFixed(1)} dB` : "-60 dB";
      }
    } catch {
      // ignore
    }
  }, 50);
}

function stopMeterPolling() {
  if (meterInterval !== null) {
    clearInterval(meterInterval);
    meterInterval = null;
  }
  if (micMeterBar) micMeterBar.style.width = "0%";
  if (sysMeterBar) sysMeterBar.style.width = "0%";
  if (micDbEl) micDbEl.textContent = "-60 dB";
  if (sysDbEl) sysDbEl.textContent = "-60 dB";
}

async function startRecording() {
  if (!selectedSaveDir) {
    alert(t("errNoDir"));
    return;
  }

  const micId = micSelect?.value || null;
  const sysId = sysSelect?.value || null;

  try {
    await invoke("start_recording", {
      options: {
        microphone_id: micId,
        system_audio_id: sysId,
        format: currentFormat,
        track_mode: currentTrackMode,
        mic_gain_db: micGainDb,
        system_gain_db: sysGainDb,
        output_dir: selectedSaveDir,
      },
    });

    isRecording = true;
    isPaused = false;
    recordingSeconds = 0;
    if (timerEl) timerEl.textContent = "00:00:00";
    if (recordBtnText) recordBtnText.textContent = t("btnStopRecord");
    recordBtn?.classList.add("recording");
    statusIndicator?.classList.add("active");
    statusIndicator?.classList.remove("paused");
    if (statusText) {
      statusText.textContent = t("statusRecording");
      statusText.classList.add("recording");
      statusText.classList.remove("paused");
    }

    if (pauseBtn) {
      pauseBtn.style.display = "flex";
      pauseBtn.textContent = t("btnPauseRecord");
      pauseBtn.classList.remove("paused");
    }

    if (micSelect) micSelect.disabled = true;
    if (sysSelect) sysSelect.disabled = true;
    if (browseDirBtn) browseDirBtn.disabled = true;
    formatChips?.forEach((c) => (c.disabled = true));
    modeChips?.forEach((c) => (c.disabled = true));
    if (micGainSlider) micGainSlider.disabled = true;
    if (sysGainSlider) sysGainSlider.disabled = true;
    if (resetGainBtn) resetGainBtn.disabled = true;
    if (resultCard) resultCard.style.display = "none";

    // Timer interval
    timerInterval = window.setInterval(() => {
      if (!isPaused) {
        recordingSeconds += 1;
        if (timerEl) timerEl.textContent = formatTime(recordingSeconds);
      }
    }, 1000);

    startMeterPolling();
  } catch (err) {
    alert(`${t("errStartRecord")}: ${err}`);
  }
}

async function togglePause() {
  if (!isRecording) return;
  try {
    const paused = await invoke<boolean>("toggle_pause_recording");
    isPaused = paused;

    if (isPaused) {
      if (pauseBtn) {
        pauseBtn.textContent = t("btnResumeRecord");
        pauseBtn.classList.add("paused");
      }
      statusIndicator?.classList.add("paused");
      if (statusText) {
        statusText.textContent = t("statusPaused");
        statusText.classList.add("paused");
      }
    } else {
      if (pauseBtn) {
        pauseBtn.textContent = t("btnPauseRecord");
        pauseBtn.classList.remove("paused");
      }
      statusIndicator?.classList.remove("paused");
      if (statusText) {
        statusText.textContent = t("statusRecording");
        statusText.classList.remove("paused");
      }
    }
  } catch (err) {
    console.error("Failed to toggle pause:", err);
  }
}

function renderResultCard(res: RecordingResult) {
  lastSessionDir = res.session_dir;
  lastResult = res;
  if (!resultCard || !fileListEl) return;
  resultCard.style.display = "flex";

  let filesHtml = `<li class="file-item">📁 <strong>${t("resFolder")}:</strong> ${res.session_dir}</li>`;
  if (res.mixed_file) {
    filesHtml += `<li class="file-item">🎧 <strong>${t("resMixed")}:</strong> ${res.mixed_file.split("/").pop()}</li>`;
  }
  if (res.mic_file) {
    filesHtml += `<li class="file-item">🎙️ <strong>${t("resMic")}:</strong> ${res.mic_file.split("/").pop()}</li>`;
  }
  if (res.system_file) {
    filesHtml += `<li class="file-item">💻 <strong>${t("resSys")}:</strong> ${res.system_file.split("/").pop()}</li>`;
  }
  filesHtml += `<li class="file-item">⏱️ <strong>${t("resDuration")}:</strong> ${res.duration_seconds.toFixed(1)} ${t("secondsShort")}</li>`;

  fileListEl.innerHTML = filesHtml;
}

async function stopRecording() {
  try {
    if (statusText) statusText.textContent = t("statusFinalizing");
    const res = await invoke<RecordingResult>("stop_recording");

    isRecording = false;
    isPaused = false;
    if (recordBtnText) recordBtnText.textContent = t("btnStartRecord");
    recordBtn?.classList.remove("recording");
    statusIndicator?.classList.remove("active");
    statusIndicator?.classList.remove("paused");
    if (statusText) {
      statusText.textContent = t("statusCompleted");
      statusText.classList.remove("recording");
      statusText.classList.remove("paused");
    }

    if (pauseBtn) {
      pauseBtn.style.display = "none";
      pauseBtn.classList.remove("paused");
    }

    // Stop and reset timer
    if (timerInterval !== null) {
      clearInterval(timerInterval);
      timerInterval = null;
    }
    recordingSeconds = 0;
    if (timerEl) timerEl.textContent = "00:00:00";

    stopMeterPolling();

    if (micSelect) micSelect.disabled = false;
    if (sysSelect) sysSelect.disabled = false;
    if (browseDirBtn) browseDirBtn.disabled = false;
    formatChips?.forEach((c) => (c.disabled = false));
    modeChips?.forEach((c) => (c.disabled = false));
    if (micGainSlider) micGainSlider.disabled = false;
    if (sysGainSlider) sysGainSlider.disabled = false;
    if (resetGainBtn) resetGainBtn.disabled = false;

    renderResultCard(res);

    // Resume monitoring after recording
    try {
      await invoke("start_monitoring");
      startMeterPolling();
    } catch (e) {
      console.error("Failed to restart monitoring:", e);
    }
  } catch (err) {
    alert(`${t("errStopRecord")}: ${err}`);
  }
}

function initApp() {
  micSelect = document.getElementById("mic-select") as HTMLSelectElement;
  sysSelect = document.getElementById("sys-select") as HTMLSelectElement;
  refreshBtn = document.getElementById("refresh-devices-btn") as HTMLButtonElement;
  recordBtn = document.getElementById("record-toggle-btn") as HTMLButtonElement;
  recordBtnText = document.getElementById("record-btn-text") as HTMLElement;
  pauseBtn = document.getElementById("pause-toggle-btn") as HTMLButtonElement;
  muteBtn = document.getElementById("mute-toggle-btn") as HTMLButtonElement;
  statusIndicator = document.getElementById("status-indicator") as HTMLElement;
  statusText = document.getElementById("status-text") as HTMLElement;
  timerEl = document.getElementById("recording-timer") as HTMLElement;
  micMeterBar = document.getElementById("mic-meter-bar") as HTMLElement;
  sysMeterBar = document.getElementById("sys-meter-bar") as HTMLElement;
  micDbEl = document.getElementById("mic-db") as HTMLElement;
  sysDbEl = document.getElementById("sys-db") as HTMLElement;
  saveDirInput = document.getElementById("save-dir-input") as HTMLInputElement;
  browseDirBtn = document.getElementById("browse-dir-btn") as HTMLButtonElement;
  modeChips = document.querySelectorAll(".mode-chips .chip") as NodeListOf<HTMLButtonElement>;
  formatChips = document.querySelectorAll(".format-chips .chip") as NodeListOf<HTMLButtonElement>;
  micGainSlider = document.getElementById("mic-gain-slider") as HTMLInputElement;
  sysGainSlider = document.getElementById("sys-gain-slider") as HTMLInputElement;
  micGainVal = document.getElementById("mic-gain-val") as HTMLElement;
  sysGainVal = document.getElementById("sys-gain-val") as HTMLElement;
  resetGainBtn = document.getElementById("reset-gain-btn") as HTMLButtonElement;
  resultCard = document.getElementById("result-card") as HTMLElement;
  fileListEl = document.getElementById("file-list") as HTMLElement;
  openFolderBtn = document.getElementById("open-folder-btn") as HTMLButtonElement;
  langBtns = document.querySelectorAll(".lang-btn") as NodeListOf<HTMLButtonElement>;
  permissionBanner = document.getElementById("permission-banner") as HTMLElement;
  grantPermissionBtn = document.getElementById("grant-permission-btn") as HTMLButtonElement;

  applyTranslations();
  loadDevices();
  initSaveDir();
  checkPermissions();

  // Start continuous VU meter monitoring on startup
  try {
    invoke("start_monitoring");
    startMeterPolling();
  } catch (e) {
    console.error("Failed to start monitoring:", e);
  }

  // Language switch
  langBtns.forEach((btn) => {
    btn.addEventListener("click", () => {
      const lang = btn.dataset.lang as Lang;
      if (lang) {
        setLang(lang);
        applyTranslations();
        loadDevices();
      }
    });
  });

  refreshBtn?.addEventListener("click", () => {
    loadDevices();
    checkPermissions();
  });

  browseDirBtn?.addEventListener("click", () => {
    pickFolder();
  });

  recordBtn?.addEventListener("click", () => {
    if (!isRecording) {
      startRecording();
    } else {
      stopRecording();
    }
  });

  pauseBtn?.addEventListener("click", () => {
    togglePause();
  });

  muteBtn?.addEventListener("click", async () => {
    try {
      isMicMuted = await invoke<boolean>("toggle_mic_mute");
      if (muteBtn) {
        muteBtn.textContent = isMicMuted ? t("btnUnmuteMic") : t("btnMuteMic");
        if (isMicMuted) {
          muteBtn.classList.add("muted");
        } else {
          muteBtn.classList.remove("muted");
        }
      }
    } catch (e) {
      console.error("Failed to toggle mic mute:", e);
    }
  });

  grantPermissionBtn?.addEventListener("click", async () => {
    try {
      await invoke("request_system_audio_permission");
      await invoke("open_privacy_settings");
    } catch (e) {
      console.error(e);
    }
  });

  // Track Mode Selector
  modeChips.forEach((chip) => {
    chip.addEventListener("click", () => {
      if (isRecording) return;
      modeChips.forEach((c) => c.classList.remove("active"));
      chip.classList.add("active");
      currentTrackMode = (chip.dataset.mode || "all") as any;
    });
  });

  // Audio Format Selector
  formatChips.forEach((chip) => {
    chip.addEventListener("click", () => {
      if (isRecording) return;
      formatChips.forEach((c) => c.classList.remove("active"));
      chip.classList.add("active");
      currentFormat = chip.dataset.format || "mp3";
    });
  });

  // Gain Sliders (dB)
  micGainSlider?.addEventListener("input", () => {
    micGainDb = parseFloat(micGainSlider.value) || 0.0;
    if (micGainVal) micGainVal.textContent = formatDbString(micGainDb);
  });

  sysGainSlider?.addEventListener("input", () => {
    sysGainDb = parseFloat(sysGainSlider.value) || 0.0;
    if (sysGainVal) sysGainVal.textContent = formatDbString(sysGainDb);
  });

  resetGainBtn?.addEventListener("click", () => {
    if (isRecording) return;
    micGainDb = 0.0;
    sysGainDb = 0.0;
    if (micGainSlider) micGainSlider.value = "0";
    if (sysGainSlider) sysGainSlider.value = "0";
    if (micGainVal) micGainVal.textContent = "0.0 dB";
    if (sysGainVal) sysGainVal.textContent = "0.0 dB";
  });

  openFolderBtn?.addEventListener("click", async () => {
    if (lastSessionDir) {
      try {
        await invoke("open_folder", { path: lastSessionDir });
      } catch (err) {
        alert(`${t("errOpenFolder")}: ${err}`);
      }
    }
  });
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", initApp);
} else {
  initApp();
}
