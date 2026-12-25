import React, { useState, useEffect, useRef } from "react";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import WaveSurfer from "wavesurfer.js";
import {
  Upload, Sparkles, FileText, Play, Pause, Download, Save, ArrowLeft,
  FolderOpen, Cpu, Zap, Sliders, CheckCircle2, CloudDownload, Wrench,
  RefreshCw, Trash2, FileUp, FileDown, FolderInput, Languages,
} from "lucide-react";

interface SubtitleItem { id: number; start: string; end: string; original: string; translated: string; }
interface EngineStatus { ffmpeg: boolean; whisper: boolean; llama: boolean; engines_dir: string; models_dir: string; }
interface DownloadProgress { target: string; downloaded: number; total: number; percent: number; status: string; }
interface PipelineProgress { percent: number; stage: string; log: string; }
interface ExportProgress { percent: number; speed: string; status: string; }
interface ModelPreset {
  preset_name: string; engine_type: "normal" | "local_gguf" | "api";
  model_path: string; api_url: string; api_key: string; api_model: string;
  gpu_layers: number; context_length: number; flash_attention: boolean;
  kv_cache_type: string; batch_size: number; cpu_threads: number;
  temperature: number; top_p: number; top_k: number; min_p: number;
  repeat_penalty: number; mode: "Fast" | "DeepThink"; system_prompt: string;
}

const DEFAULT_PRESET: ModelPreset = {
  preset_name: "Default Thai Natural", engine_type: "local_gguf", model_path: "",
  api_url: "http://127.0.0.1:1234/v1/chat/completions", api_key: "", api_model: "local-model",
  gpu_layers: 37, context_length: 4096, flash_attention: true, kv_cache_type: "q8_0",
  batch_size: 512, cpu_threads: 8, temperature: 0.3, top_p: 0.9, top_k: 40, min_p: 0.05,
  repeat_penalty: 1.1, mode: "DeepThink",
  system_prompt: "คุณคือนักแปลซับไตเติลมืออาชีพ แปลเป็นภาษาไทยที่ลื่นไหล เป็นธรรมชาติ เข้าใจบริบทและอารมณ์ของคนพูด",
};

function srtTimeToSec(t: string): number {
  const p = t.trim().replace(",", ".").split(":");
  if (p.length !== 3) return 0;
  return (Number(p[0]) || 0) * 3600 + (Number(p) || 0) * 60 + (Number(p[2]) || 0);
}

function subtitlesToSrt(subs: SubtitleItem[]): string {
  return subs.map((s, idx) => `${idx + 1}\n${s.start} --> ${s.end}\n${s.translated}`).join("\n\n") + "\n";
}

function parseSrtText(content: string): SubtitleItem[] {
  const blocks = content.replace(/\r\n/g, "\n").split(/\n\n+/);
  const items: SubtitleItem[] = [];
  for (const b of blocks) {
    const lines = b.split("\n").map((l) => l.trim()).filter(Boolean);
    if (lines.length >= 3 && lines.includes("-->")) {
      const [start, end] = lines.split("-->").map((s) => s.trim());
      const text = lines.slice(2).join("\n");
      items.push({ id: items.length + 1, start, end, original: text, translated: text });
    }
  }
  return items;
}

export default function App() {
  const [step, setStep] = useState<"drop" | "processing" | "editor">("drop");
  const [videoPath, setVideoPath] = useState("");
  const [videoSrc, setVideoSrc] = useState("");
  const [showConfigModal, setShowConfigModal] = useState(false);
  const [showExportModal, setShowExportModal] = useState(false);
  const [showEngineModal, setShowEngineModal] = useState(false);
  const [showQuickTransModal, setShowQuickTransModal] = useState(false);
  const [showAdvancedLlm, setShowAdvancedLlm] = useState(true);
  const [translateEnabled, setTranslateEnabled] = useState(true);

  const [engines, setEngines] = useState<EngineStatus>({ ffmpeg: false, whisper: false, llama: false, engines_dir: "", models_dir: "" });
  const [dlProgress, setDlProgress] = useState<DownloadProgress | null>(null);
  const [installingEngine, setInstallingEngine] = useState("");
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [modelUrlInput, setModelUrlInput] = useState("");
  const [localModels, setLocalModels] = useState<string[]>([]);

  const [sourceLang, setSourceLang] = useState("zh");
  const [whisperVad, setWhisperVad] = useState(true);
  const [whisperBeamSize, setWhisperBeamSize] = useState(5);
  const [preset, setPreset] = useState<ModelPreset>(DEFAULT_PRESET);
  const [savedPresets, setSavedPresets] = useState<ModelPreset[]>([]);
  const [statusMsg, setStatusMsg] = useState("");
  const [pipelinePercent, setPipelinePercent] = useState(0);
  const [pipelineLogs, setPipelineLogs] = useState<string[]>([]);
  const [subtitles, setSubtitles] = useState<SubtitleItem[]>([]);
  const [totalWords, setTotalWords] = useState(0);

  // Selection & Editor features
  const [selectedIds, setSelectedIds] = useState<number[]>([]);
  const [lastSelectedIdx, setLastSelectedIdx] = useState<number | null>(null);
  const [isDraggingSelect, setIsDraggingSelect] = useState(false);
  const [autoScrollSub, setAutoScrollSub] = useState(true);
  const [isTranslatingSubset, setIsTranslatingSubset] = useState(false);

  // Subtitle Edit style states
  const [systemFonts, setSystemFonts] = useState<string[]>(["Tahoma", "Arial", "Sarabun", "Noto Sans Thai"]);
  const [fontName, setFontName] = useState("Tahoma");
  const [fontSize, setFontSize] = useState(28);
  const [fontColor, setFontColor] = useState("#FFFFFF");
  const [outlineColor, setOutlineColor] = useState("#000000");
  const [subBold, setSubBold] = useState(true);
  const [subItalic, setSubItalic] = useState(false);
  const [outlineWidth, setOutlineWidth] = useState(2.5);
  const [subShadow, setSubShadow] = useState(1.0);
  const [subBgBox, setSubBgBox] = useState(false);
  const [subAlign, setSubAlign] = useState(2);
  const [marginV, setMarginV] = useState(45);
  const [marginH, setMarginH] = useState(80);

  const [isPlaying, setIsPlaying] = useState(false);
  const [currentTime, setCurrentTime] = useState(0);
  const [useGpuExport, setUseGpuExport] = useState(true);
  const [encoderPreset, setEncoderPreset] = useState("fast");
  const [exportStatus, setExportStatus] = useState("");
  const [exportProgress, setExportProgress] = useState<ExportProgress | null>(null);
  const [isExporting, setIsExporting] = useState(false);

  const videoRef = useRef<HTMLVideoElement | null>(null);
  const waveformRef = useRef<HTMLDivElement | null>(null);
  const wavesurferRef = useRef<WaveSurfer | null>(null);
  const logEndRef = useRef<HTMLDivElement | null>(null);
  const subRowRefs = useRef<Record<number, HTMLDivElement | null>>({});

  const refreshEnginesAndModels = () => {
    invoke<EngineStatus>("check_engines_status").then(setEngines).catch(() => {});
    invoke<string[]>("list_local_models").then((l) => setLocalModels(l || [])).catch(() => {});
  };

  useEffect(() => {
    const onUp = () => setIsDraggingSelect(false);
    window.addEventListener("mouseup", onUp);
    return () => window.removeEventListener("mouseup", onUp);
  }, []);

  useEffect(() => {
    refreshEnginesAndModels();
    invoke<string[]>("list_system_fonts").then((f) => { if (f?.length) setSystemFonts(f); }).catch(() => {});
    invoke<ModelPreset[]>("load_model_presets").then((l) => setSavedPresets(l || [])).catch(() => {});
    const u1 = listen<DownloadProgress>("download-progress", (e) => setDlProgress(e.payload));
    const u2 = listen<PipelineProgress>("pipeline-progress", (e) => {
      setPipelinePercent(e.payload.percent);
      setStatusMsg(e.payload.stage);
      if (e.payload.log) setPipelineLogs((prev) => [...prev.slice(-100), e.payload.log]);
    });
    const u3 = listen<ExportProgress>("export-progress", (e) => {
      setExportProgress(e.payload);
      setExportStatus(e.payload.status);
    });
    return () => { u1.then((fn) => fn()); u2.then((fn) => fn()); u3.then((fn) => fn()); };
  }, []);

  useEffect(() => { logEndRef.current?.scrollIntoView({ behavior: "smooth" }); }, [pipelineLogs]);

  useEffect(() => {
    if (step === "editor" && waveformRef.current && videoSrc) {
      wavesurferRef.current?.destroy();
      const ws = WaveSurfer.create({
        container: waveformRef.current, waveColor: "#6366f1", progressColor: "#a5b4fc",
        cursorColor: "#f43f5e", height: 64, barWidth: 2, media: videoRef.current || undefined,
      });
      ws.load(videoSrc);
      wavesurferRef.current = ws;
      return () => ws.destroy();
    }
  }, [step, videoSrc]);

  const activeSub = subtitles.find((s) => currentTime >= srtTimeToSec(s.start) && currentTime <= srtTimeToSec(s.end));

  useEffect(() => {
    if (step === "editor" && autoScrollSub && activeSub) {
      subRowRefs.current[activeSub.id]?.scrollIntoView({ behavior: "smooth", block: "nearest" });
    }
  }, [activeSub?.id, step, autoScrollSub]);

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    try {
      const info: any = await invoke("check_app_update");
      if (info.has_update) {
        if (confirm(`พบเวอร์ชันใหม่ v${info.latest_version} (ปัจจุบัน v${info.current_version})\nต้องการดาวน์โหลดและอัปเดตทันทีหรือไม่?`)) {
          await invoke("download_and_run_update", { url: info.download_url });
          alert("ดาวน์โหลดตัวติดตั้งเวอร์ชันใหม่เสร็จแล้ว ระบบกำลังเปิดหน้าต่างติดตั้งให้ครับ");
        }
      } else alert(`คุณใช้เวอร์ชันล่าสุดอยู่แล้ว (v${info.current_version})`);
    } catch (e) { alert("เช็กอัปเดตไม่สำเร็จ: " + e); }
    setCheckingUpdate(false);
  };

  const handleInstallEngine = async (name: string) => {
    setInstallingEngine(name);
    setDlProgress({ target: name, downloaded: 0, total: 0, percent: 0, status: "starting" });
    try { await invoke("install_engine", { engine: name }); refreshEnginesAndModels(); }
    catch (e) { alert("ติดตั้งไม่สำเร็จ: " + e); }
    setInstallingEngine(""); setDlProgress(null);
  };

  const handleDownloadModelUrl = async () => {
    let url = modelUrlInput.trim();
    if (!url) return alert("กรุณาวางลิงก์ไฟล์โมเดล .gguf ก่อน");
    if (url.includes("huggingface.co") && url.includes("/blob/")) url = url.replace("/blob/", "/resolve/");
    setInstallingEngine("model");
    setDlProgress({ target: "model", downloaded: 0, total: 0, percent: 0, status: "starting" });
    try {
      const savedPath = await invoke<string>("download_model_from_url", { url });
      setPreset({ ...preset, model_path: savedPath });
      setModelUrlInput(""); refreshEnginesAndModels();
      alert("ดาวน์โหลดโมเดลเสร็จเรียบร้อยและเลือกใช้งานให้แล้วครับ!");
    } catch (e) { alert("ดาวน์โหลดโมเดลไม่สำเร็จ: " + e); }
    setInstallingEngine(""); setDlProgress(null);
  };

  const handleSelectVideo = async () => {
    const selected = await open({ multiple: false, filters: [{ name: "Video", extensions: ["mp4", "mkv", "mov", "avi", "webm"] }] });
    if (typeof selected === "string") { setVideoPath(selected); setVideoSrc(convertFileSrc(selected)); }
  };

  const handleSelectModelFile = async () => {
    const selected = await open({ multiple: false, filters: [{ name: "GGUF Model", extensions: ["gguf"] }] });
    if (typeof selected === "string") setPreset({ ...preset, model_path: selected });
  };

  const handleSavePreset = async () => {
    try {
