import React, { useState, useEffect, useRef } from "react";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import WaveSurfer from "wavesurfer.js";
import {
  Upload,
  Sparkles,
  FileText,
  Play,
  Pause,
  Download,
  Save,
  FolderOpen,
  Cpu,
  Zap,
  Sliders,
  CheckCircle2,
  CloudDownload,
  Wrench,
  RefreshCw,
} from "lucide-react";

interface SubtitleItem {
  id: number;
  start: string;
  end: string;
  original: string;
  translated: string;
}
interface EngineStatus {
  ffmpeg: boolean;
  whisper: boolean;
  llama: boolean;
  engines_dir: string;
  models_dir: string;
}
interface DownloadProgress {
  target: string;
  downloaded: number;
  total: number;
  percent: number;
  status: string;
}
interface ModelPreset {
  preset_name: string;
  engine_type: "normal" | "local_gguf" | "api";
  model_path: string;
  api_url: string;
  api_key: string;
  api_model: string;
  gpu_layers: number;
  context_length: number;
  flash_attention: boolean;
  kv_cache_type: string;
  batch_size: number;
  cpu_threads: number;
  temperature: number;
  top_p: number;
  top_k: number;
  min_p: number;
  repeat_penalty: number;
  mode: "Fast" | "DeepThink";
  system_prompt: string;
}

const DEFAULT_PRESET: ModelPreset = {
  preset_name: "Default Thai Natural",
  engine_type: "local_gguf",
  model_path: "",
  api_url: "http://localhost:11434/v1/chat/completions",
  api_key: "",
  api_model: "qwen2.5:7b",
  gpu_layers: 999,
  context_length: 8192,
  flash_attention: true,
  kv_cache_type: "q8_0",
  batch_size: 512,
  cpu_threads: 8,
  temperature: 0.3,
  top_p: 0.9,
  top_k: 40,
  min_p: 0.05,
  repeat_penalty: 1.1,
  mode: "DeepThink",
  system_prompt:
    "คุณคือนักแปลซับไตเติลมืออาชีพ แปลเป็นภาษาไทยที่ลื่นไหล เป็นธรรมชาติ เข้าใจบริบท",
};

export default function App() {
  const [step, setStep] = useState<"drop" | "processing" | "editor">("drop");
  const [videoPath, setVideoPath] = useState("");
  const [videoSrc, setVideoSrc] = useState("");
  const [showConfigModal, setShowConfigModal] = useState(false);
  const [showExportModal, setShowExportModal] = useState(false);
  const [showEngineModal, setShowEngineModal] = useState(false);
  const [translateEnabled, setTranslateEnabled] = useState(true);

  const [engines, setEngines] = useState<EngineStatus>({
    ffmpeg: false,
    whisper: false,
    llama: false,
    engines_dir: "",
    models_dir: "",
  });
  const [dlProgress, setDlProgress] = useState<DownloadProgress | null>(null);
  const [installingEngine, setInstallingEngine] = useState<string>("");
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [modelUrlInput, setModelUrlInput] = useState("");
  const [localModels, setLocalModels] = useState<string[]>([]);

  const [sourceLang, setSourceLang] = useState("en");
  const [whisperVad, setWhisperVad] = useState(true);
  const [whisperBeamSize, setWhisperBeamSize] = useState(5);
  const [preset, setPreset] = useState<ModelPreset>(DEFAULT_PRESET);
  const [savedPresets, setSavedPresets] = useState<ModelPreset[]>([]);
  const [statusMsg, setStatusMsg] = useState("");
  const [subtitles, setSubtitles] = useState<SubtitleItem[]>([]);
  const [totalWords, setTotalWords] = useState(0);
  const [systemFonts, setSystemFonts] = useState<string[]>([
    "Tahoma",
    "Arial",
    "Sarabun",
  ]);
  const [fontName, setFontName] = useState("Tahoma");
  const [fontSize, setFontSize] = useState(32);
  const [fontColor, setFontColor] = useState("#FFFFFF");
  const [outlineColor, setOutlineColor] = useState("#000000");
  const [isPlaying, setIsPlaying] = useState(false);
  const [currentTime, setCurrentTime] = useState(0);
  const [useGpuExport, setUseGpuExport] = useState(true);
  const [encoderPreset, setEncoderPreset] = useState("fast");
  const [exportStatus, setExportStatus] = useState("");

  const videoRef = useRef<HTMLVideoElement | null>(null);
  const waveformRef = useRef<HTMLDivElement | null>(null);
  const wavesurferRef = useRef<WaveSurfer | null>(null);

  const refreshEnginesAndModels = () => {
    invoke<EngineStatus>("check_engines_status").then(setEngines).catch(() => {});
    invoke<string[]>("list_local_models")
      .then((l) => setLocalModels(l || []))
      .catch(() => {});
  };

  useEffect(() => {
    refreshEnginesAndModels();
    invoke<string[]>("list_system_fonts")
      .then((f) => {
        if (f?.length) setSystemFonts(f);
      })
      .catch(() => {});
    invoke<ModelPreset[]>("load_model_presets")
      .then((l) => setSavedPresets(l || []))
      .catch(() => {});
    const unlisten = listen<DownloadProgress>("download-progress", (e) =>
      setDlProgress(e.payload)
    );
    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  useEffect(() => {
    if (step === "editor" && waveformRef.current && videoSrc) {
      wavesurferRef.current?.destroy();
      const ws = WaveSurfer.create({
        container: waveformRef.current,
        waveColor: "#6366f1",
        progressColor: "#a5b4fc",
        cursorColor: "#f43f5e",
        height: 80,
        barWidth: 2,
        media: videoRef.current || undefined,
      });
      ws.load(videoSrc);
      wavesurferRef.current = ws;
      return () => ws.destroy();
    }
  }, [step, videoSrc]);

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    try {
      const info: any = await invoke("check_app_update");
      if (info.has_update) {
        if (
          confirm(
            `พบเวอร์ชันใหม่ v${info.latest_version} (ปัจจุบัน v${info.current_version})\nต้องการดาวน์โหลดและอัปเดตทันทีหรือไม่?`
          )
        ) {
          await invoke("download_and_run_update", { url: info.download_url });
          alert("ดาวน์โหลดตัวติดตั้งเวอร์ชันใหม่เสร็จแล้ว ระบบกำลังเปิดหน้าต่างติดตั้งให้ครับ");
        }
      } else {
        alert(`คุณใช้เวอร์ชันล่าสุดอยู่แล้ว (v${info.current_version})`);
      }
    } catch (e) {
      alert("เช็กอัปเดตไม่สำเร็จ: " + e);
    }
    setCheckingUpdate(false);
  };

  const handleInstallEngine = async (name: string) => {
    setInstallingEngine(name);
    setDlProgress({
      target: name,
      downloaded: 0,
      total: 0,
      percent: 0,
      status: "starting",
    });
    try {
      await invoke("install_engine", { engine: name });
      refreshEnginesAndModels();
    } catch (e) {
      alert("ติดตั้งไม่สำเร็จ: " + e);
    }
    setInstallingEngine("");
    setDlProgress(null);
  };

  const handleDownloadModelUrl = async () => {
    if (!modelUrlInput.trim()) return alert("กรุณาวางลิงก์ไฟล์โมเดล .gguf ก่อน");
    setInstallingEngine("model");
    setDlProgress({
      target: "model",
      downloaded: 0,
      total: 0,
      percent: 0,
      status: "starting",
    });
    try {
      const savedPath = await invoke<string>("download_model_from_url", {
        url: modelUrlInput.trim(),
      });
      setPreset({ ...preset, model_path: savedPath });
      setModelUrlInput("");
      refreshEnginesAndModels();
      alert("ดาวน์โหลดโมเดลเสร็จเรียบร้อยและเลือกใช้งานให้แล้วครับ!");
    } catch (e) {
      alert("ดาวน์โหลดโมเดลไม่สำเร็จ: " + e);
    }
    setInstallingEngine("");
    setDlProgress(null);
  };

  const handleSelectVideo = async () => {
    const selected = await open({
      multiple: false,
      filters: [{ name: "Video", extensions: ["mp4", "mkv", "mov", "avi", "webm"] }],
    });
    if (typeof selected === "string") {
      setVideoPath(selected);
      setVideoSrc(convertFileSrc(selected));
    }
  };

  const handleSelectModelFile = async () => {
    const selected = await open({
      multiple: false,
      filters: [{ name: "GGUF Model", extensions: ["gguf"] }],
    });
    if (typeof selected === "string") {
      setPreset({ ...preset, model_path: selected });
    }
  };

  const handleSavePreset = async () => {
    try {
      await invoke("save_model_preset", { preset });
      const list = await invoke<ModelPreset[]>("load_model_presets");
      setSavedPresets(list || []);
      alert(`บันทึกพรีเซ็ต "${preset.preset_name}" เรียบร้อยแล้ว`);
    } catch (e) {
      alert("บันทึกไม่สำเร็จ: " + e);
    }
  };

  const handleStartPipeline = async () => {
    if (!videoPath) return alert("กรุณาเลือกไฟล์วิดีโอก่อน");
    setShowConfigModal(false);
    setStep("processing");
    setStatusMsg("กำลังถอดเสียง (GPU) → เคลียร์ VRAM → แปลภาษาตามลำดับ...");
    const whisperArgs = ["--beam_size", String(whisperBeamSize)];
    if (whisperVad) whisperArgs.push("--vad_filter");
    try {
      const res: any = await invoke("start_sub_and_translate", {
        videoPath,
        sourceLang,
        whisperArgs,
        preset,
        translate: translateEnabled,
      });
      setSubtitles(res.subtitles || []);
      setTotalWords(res.total_words || 0);
      setStep("editor");
    } catch (err) {
      alert("เกิดข้อผิดพลาด: " + err);
      setStep("drop");
    }
  };

  const handleExportVideo = async () => {
    const outPath = await save({
      defaultPath: videoPath.replace(/\.[^/.]+$/, "_subbed.mp4"),
      filters: [{ name: "MP4", extensions: ["mp4"] }],
    });
    if (!outPath) return;
    setExportStatus("กำลัง Export วิดีโอ...");
    try {
      await invoke("export_video_manual", {
        videoPath,
        subtitles,
        outputPath: outPath,
        useGpu: useGpuExport,
        encoderPreset,
        style: {
          font_name: fontName,
          font_size: fontSize,
          font_color: fontColor,
          outline_color: outlineColor,
        },
      });
      setExportStatus("Export เสร็จสมบูรณ์!");
    } catch (err) {
      setExportStatus("Export ผิดพลาด: " + err);
    }
  };

  const allReady = engines.ffmpeg && engines.whisper && engines.llama;

  return (
    <div className="min-h-screen flex flex-col bg-slate-950 text-slate-100">
      <header className="h-14 border-b border-slate-800 px-6 flex items-center justify-between bg-slate-900/70">
        <div className="flex items-center gap-2 font-bold text-lg text-indigo-400">
          <Sparkles className="w-5 h-5" />
          <span>SubStudio v0.2.3a1</span>
        </div>
        <div className="flex items-center gap-3">
          <button
            disabled={checkingUpdate}
            onClick={handleCheckUpdate}
            className="px-3 py-1.5 rounded-lg text-xs font-medium bg-slate-800 hover:bg-slate-700 disabled:opacity-50 border border-slate-700 text-slate-200 flex items-center gap-1.5"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${checkingUpdate ? "animate-spin" : ""}`} />
            {checkingUpdate ? "กำลังเช็ก..." : "เช็กอัปเดต"}
          </button>
          <button
            onClick={() => setShowEngineModal(true)}
            className={`px-3 py-1.5 rounded-lg text-xs font-medium flex items-center gap-1.5 border ${
              allReady
                ? "bg-emerald-950/60 border-emerald-700 text-emerald-300"
                : "bg-amber-950/60 border-amber-600 text-amber-300"
            }`}
          >
            <Wrench className="w-3.5 h-3.5" />
            {allReady ? "เครื่องมือพร้อมใช้งาน (3/3)" : "ตั้งค่า/โหลดเครื่องมืออัตโนมัติ"}
          </button>
          {step === "editor" && (
            <>
              <span className="text-sm text-emerald-400 flex items-center gap-1">
                <CheckCircle2 className="w-4 h-4" /> แปลแล้ว {totalWords} คำ ({subtitles.length} ประโยค)
              </span>
              <button
                onClick={() => setShowExportModal(true)}
                className="px-4 py-1.5 rounded-lg bg-emerald-600 hover:bg-emerald-500 font-semibold text-sm flex items-center gap-2"
              >
                <Download className="w-4 h-4" /> Export วิดีโอ
              </button>
            </>
          )}
        </div>
      </header>

      {step === "drop" && (
        <main className="flex-1 flex flex-col items-center justify-center p-8">
          <div
            onClick={handleSelectVideo}
            className="w-full max-w-2xl border-2 border-dashed border-slate-700 hover:border-indigo-500 rounded-2xl p-12 flex flex-col items-center cursor-pointer bg-slate-900/40"
          >
            <Upload className="w-14 h-14 text-indigo-400 mb-4" />
            <h2 className="text-xl font-semibold mb-1">
              {videoPath ? "เลือกวิดีโอแล้ว:" : "คลิกเพื่อเลือกไฟล์วิดีโอ"}
            </h2>
            <p className="text-sm text-slate-400 break-all">
              {videoPath || "รองรับ MP4, MKV, MOV, AVI, WEBM"}
            </p>
          </div>
          <div className="mt-8 flex flex-col items-center gap-3">
            <button
              disabled={!videoPath}
              onClick={() => {
                setTranslateEnabled(true);
                setShowConfigModal(true);
              }}
              className="px-10 py-4 rounded-xl bg-indigo-600 hover:bg-indigo-500 disabled:opacity-40 font-bold text-lg flex items-center gap-2"
            >
              <Sparkles className="w-5 h-5" /> ทำซับพร้อมแปล
            </button>
            <button
              disabled={!videoPath}
              onClick={() => {
                setTranslateEnabled(false);
                setShowConfigModal(true);
              }}
              className="px-5 py-2 rounded-lg bg-slate-800 hover:bg-slate-700 disabled:opacity-40 text-sm text-slate-300 flex items-center gap-2"
            >
              <FileText className="w-4 h-4" /> ทำซับอย่างเดียว
            </button>
          </div>
        </main>
      )}

      {step === "processing" && (
        <main className="flex-1 flex flex-col items-center justify-center p-8">
          <div className="w-14 h-14 border-4 border-indigo-500 border-t-transparent rounded-full animate-spin mb-6" />
          <h2 className="text-xl font-semibold">{statusMsg}</h2>
        </main>
      )}

      {step === "editor" && (
        <main className="flex-1 grid grid-cols-12 gap-4 p-4 overflow-hidden">
          <div className="col-span-6 flex flex-col gap-3">
            <div className="relative bg-black rounded-xl overflow-hidden aspect-video flex items-center justify-center">
              <video
                ref={videoRef}
                src={videoSrc}
                onTimeUpdate={(e) => setCurrentTime(e.currentTarget.currentTime)}
                className="w-full h-full object-contain"
              />
              <div
                className="absolute bottom-6 px-4 text-center pointer-events-none"
                style={{
                  fontFamily: fontName,
                  fontSize: `${Math.max(14, fontSize * 0.65)}px`,
                  color: fontColor,
                  textShadow: `2px 2px 3px ${outlineColor}`,
                }}
              >
                {subtitles[0]?.translated || "ตัวอย่างซับไตเติล"}
              </div>
            </div>
            <div className="bg-slate-900 rounded-xl p-3 border border-slate-800">
              <div className="flex items-center justify-between mb-2">
                <button
                  onClick={() => {
                    if (!videoRef.current) return;
                    if (videoRef.current.paused) {
                      videoRef.current.play();
                      setIsPlaying(true);
                    } else {
                      videoRef.current.pause();
                      setIsPlaying(false);
                    }
                  }}
                  className="px-3 py-1 rounded bg-indigo-600 text-xs flex items-center gap-1"
                >
                  {isPlaying ? <Pause className="w-3.5 h-3.5" /> : <Play className="w-3.5 h-3.5" />}
                  {isPlaying ? "หยุด" : "เล่น"}
                </button>
                <span className="text-xs text-slate-400">เวลา: {currentTime.toFixed(2)}s</span>
              </div>
              <div ref={waveformRef} className="w-full" />
            </div>
            <div className="bg-slate-900 rounded-xl p-4 border border-slate-800 grid grid-cols-4 gap-3 text-sm">
              <div className="col-span-2">
                <label className="text-xs text-slate-400 block mb-1">ฟอนต์ในเครื่อง</label>
                <select
                  value={fontName}
                  onChange={(e) => setFontName(e.target.value)}
                  className="w-full bg-slate-800 border border-slate-700 rounded px-2 py-1.5"
                >
                  {systemFonts.map((f) => (
                    <option key={f} value={f}>{f}</option>
                  ))}
                </select>
              </div>
              <div>
                <label className="text-xs text-slate-400 block mb-1">ขนาด ({fontSize}px)</label>
                <input
                  type="number"
                  value={fontSize}
                  onChange={(e) => setFontSize(Number(e.target.value))}
                  className="w-full bg-slate-800 border border-slate-700 rounded px-2 py-1.5"
                />
              </div>
              <div className="flex gap-2">
                <input
                  type="color"
                  value={fontColor}
                  onChange={(e) => setFontColor(e.target.value)}
                  className="w-full h-8 cursor-pointer"
                  title="สีตัวอักษร"
                />
                <input
                  type="color"
                  value={outlineColor}
                  onChange={(e) => setOutlineColor(e.target.value)}
                  className="w-full h-8 cursor-pointer"
                  title="สีขอบ"
                />
              </div>
            </div>
          </div>
          <div className="col-span-6 bg-slate-900 rounded-xl border border-slate-800 flex flex-col overflow-hidden">
            <div className="p-3 border-b border-slate-800 font-semibold text-sm">
              รายการซับไตเติล (แก้ไขได้ทันที)
            </div>
            <div className="flex-1 overflow-y-auto p-3 space-y-2">
              {subtitles.map((sub) => (
                <div key={sub.id} className="p-3 rounded-lg bg-slate-950/70 border border-slate-800">
                  <div className="text-xs text-indigo-400 mb-1">
                    #{sub.id} | {sub.start} → {sub.end}
                  </div>
                  <div className="text-xs text-slate-500 mb-1">{sub.original}</div>
                  <textarea
                    rows={2}
                    value={sub.translated}
                    onChange={(e) =>
                      setSubtitles((prev) =>
                        prev.map((s) =>
                          s.id === sub.id ? { ...s, translated: e.target.value } : s
                        )
                      )
                    }
                    className="w-full bg-slate-900 border border-slate-700 rounded p-2 text-sm"
                  />
                </div>
              ))}
            </div>
          </div>
        </main>
      )}

      {/* ENGINE 1-CLICK INSTALLER MODAL */}
      {showEngineModal && (
        <div className="fixed inset-0 bg-black/70 flex items-center justify-center p-4 z-50">
          <div className="bg-slate-900 border border-slate-700 rounded-2xl w-full max-w-lg p-6 space-y-4">
            <div className="flex justify-between border-b border-slate-800 pb-3">
              <h3 className="text-lg font-bold flex items-center gap-2">
                <Wrench className="w-5 h-5 text-indigo-400" /> ติดตั้งเครื่องมืออัตโนมัติในแอป
              </h3>
              <button onClick={() => setShowEngineModal(false)}>✕</button>
            </div>
            {[
              { id: "ffmpeg", name: "FFmpeg (Export วิดีโอ GPU/CPU)", ok: engines.ffmpeg },
              { id: "whisper", name: "Faster-Whisper-XXL (ถอดเสียง large-v3)", ok: engines.whisper },
              { id: "llama", name: "llama-server (รันโมเดล .gguf บน GPU)", ok: engines.llama },
            ].map((item) => (
              <div
                key={item.id}
                className="flex items-center justify-between p-3 rounded-xl bg-slate-950/70 border border-slate-800"
              >
                <div>
                  <div className="font-medium text-sm">{item.name}</div>
                  <div className={`text-xs ${item.ok ? "text-emerald-400" : "text-amber-400"}`}>
                    {item.ok ? "ติดตั้งพร้อมใช้งานแล้ว" : "ยังไม่ได้ติดตั้ง"}
                  </div>
                </div>
                <button
                  disabled={!!installingEngine}
                  onClick={() => handleInstallEngine(item.id)}
                  className="px-3 py-1.5 rounded-lg bg-indigo-600 hover:bg-indigo-500 disabled:opacity-40 text-xs font-semibold"
                >
                  {installingEngine === item.id ? "กำลังติดตั้ง..." : item.ok ? "โหลดใหม่" : "ติดตั้งอัตโนมัติ"}
                </button>
              </div>
            ))}
            {dlProgress && (
              <div className="p-3 rounded-xl bg-slate-950 border border-indigo-500/40 space-y-1.5">
                <div className="flex justify-between text-xs">
                  <span>
                    {dlProgress.status === "extracting"
                      ? "กำลังแตกไฟล์..."
                      : `กำลังดาวน์โหลด (${dlProgress.target})`}
                  </span>
                  <span>
                    {dlProgress.percent.toFixed(1)}% ({(dlProgress.downloaded / 1048576).toFixed(1)} MB)
                  </span>
                </div>
                <div className="w-full h-2 bg-slate-800 rounded-full overflow-hidden">
                  <div
                    className="h-full bg-indigo-500 transition-all"
                    style={{ width: `${Math.min(100, dlProgress.percent)}%` }}
                  />
                </div>
              </div>
            )}
          </div>
        </div>
      )}

      {/* CONFIG & MODEL DOWNLOADER MODAL */}
      {showConfigModal && (
        <div className="fixed inset-0 bg-black/70 flex items-center justify-center p-4 z-50">
          <div className="bg-slate-900 border border-slate-700 rounded-2xl w-full max-w-3xl max-h-[90vh] overflow-y-auto p-6 space-y-4">
            <div className="flex justify-between border-b border-slate-800 pb-3">
              <h3 className="text-lg font-bold flex items-center gap-2">
                <Sliders className="w-5 h-5 text-indigo-400" /> ตั้งค่าถอดซับ & โมเดล (LM Studio Style)
              </h3>
              <button onClick={() => setShowConfigModal(false)}>✕</button>
            </div>
            <div className="grid grid-cols-3 gap-3 bg-slate-950/60 p-3 rounded-xl border border-slate-800">
              <select
                value={sourceLang}
                onChange={(e) => setSourceLang(e.target.value)}
                className="bg-slate-800 border border-slate-700 rounded px-3 py-2 text-sm"
              >
                <option value="en">อังกฤษ → ไทย</option>
                <option value="zh">จีน → ไทย</option>
                <option value="ja">ญี่ปุ่น → ไทย</option>
                <option value="ko">เกาหลี → ไทย</option>
              </select>
              <input
                type="number"
                value={whisperBeamSize}
                onChange={(e) => setWhisperBeamSize(Number(e.target.value))}
                className="bg-slate-800 border border-slate-700 rounded px-3 py-2 text-sm"
                placeholder="Beam Size"
              />
              <label className="flex items-center gap-2 text-sm">
                <input
                  type="checkbox"
                  checked={whisperVad}
                  onChange={(e) => setWhisperVad(e.target.checked)}
                />
                เปิด VAD Filter
              </label>
            </div>
            {translateEnabled && (
              <div className="space-y-3">
                <div className="flex gap-2">
                  <select
                    onChange={(e) => {
                      const f = savedPresets.find((p) => p.preset_name === e.target.value);
                      if (f) setPreset(f);
                    }}
                    className="flex-1 bg-slate-800 border border-slate-700 rounded px-3 py-2 text-sm"
                  >
                    <option value="">-- โหลดพรีเซ็ต --</option>
                    {savedPresets.map((p) => (
                      <option key={p.preset_name} value={p.preset_name}>{p.preset_name}</option>
                    ))}
                  </select>
                  <input
                    value={preset.preset_name}
                    onChange={(e) => setPreset({ ...preset, preset_name: e.target.value })}
                    className="bg-slate-800 border border-slate-700 rounded px-3 py-2 text-sm w-44"
                  />
                  <button
                    onClick={handleSavePreset}
                    className="px-3 py-2 rounded bg-indigo-600 text-sm flex items-center gap-1"
                  >
                    <Save className="w-4 h-4" /> เซฟพรีเซ็ต
                  </button>
                </div>
                <div className="grid grid-cols-3 gap-2">
                  {[
                    { id: "normal", label: "แปลปกติ" },
                    { id: "local_gguf", label: "โมเดลในเครื่อง (.gguf)" },
                    { id: "api", label: "Local / Cloud API" },
                  ].map((o) => (
                    <button
                      key={o.id}
                      onClick={() => setPreset({ ...preset, engine_type: o.id as any })}
                      className={`py-2 rounded text-sm border ${
                        preset.engine_type === o.id
                          ? "bg-indigo-600 border-indigo-400"
                          : "bg-slate-800 border-slate-700"
                      }`}
                    >
                      {o.label}
                    </button>
                  ))}
                </div>
                {preset.engine_type === "local_gguf" && (
                  <div className="bg-slate-950/60 p-3 rounded-xl border border-slate-800 space-y-3">
                    {localModels.length > 0 && (
                      <select
                        value={preset.model_path}
                        onChange={(e) => setPreset({ ...preset, model_path: e.target.value })}
                        className="w-full bg-slate-800 border border-slate-700 rounded px-3 py-1.5 text-sm"
                      >
                        <option value="">-- เลือกโมเดลที่ดาวน์โหลดไว้ในแอป --</option>
                        {localModels.map((m) => (
                          <option key={m} value={m}>{m.split(/[\\/]/).pop()}</option>
                        ))}
                      </select>
                    )}
                    <div className="flex gap-2">
                      <input
                        readOnly
                        value={preset.model_path}
                        placeholder="หรือเลือกไฟล์ .gguf จากในเครื่อง..."
                        className="flex-1 bg-slate-800 border border-slate-700 rounded px-3 py-1.5 text-sm"
                      />
                      <button
                        onClick={handleSelectModelFile}
                        className="px-3 py-1.5 bg-slate-700 hover:bg-slate-600 rounded text-sm flex items-center gap-1"
                      >
                        <FolderOpen className="w-4 h-4" /> เลือกไฟล์เอง
                      </button>
                    </div>
                    <div className="flex gap-2">
                      <input
                        value={modelUrlInput}
                        onChange={(e) => setModelUrlInput(e.target.value)}
                        placeholder="หรือวางลิงก์ดาวน์โหลดตรง (.gguf จาก Hugging Face)..."
                        className="flex-1 bg-slate-800 border border-slate-700 rounded px-3 py-1.5 text-sm"
                      />
                      <button
                        disabled={!!installingEngine}
                        onClick={handleDownloadModelUrl}
                        className="px-3 py-1.5 bg-emerald-600 hover:bg-emerald-500 disabled:opacity-40 rounded text-sm flex items-center gap-1"
                      >
                        <CloudDownload className="w-4 h-4" />
                        {installingEngine === "model" ? "กำลังโหลด..." : "โหลดจากลิงก์"}
                      </button>
                    </div>
                    {dlProgress && dlProgress.target === "model" && (
                      <div className="space-y-1">
                        <div className="flex justify-between text-xs text-emerald-400">
                          <span>กำลังดาวน์โหลดโมเดล...</span>
                          <span>
                            {dlProgress.percent.toFixed(1)}% ({(dlProgress.downloaded / 1048576).toFixed(1)} MB)
                          </span>
                        </div>
                        <div className="w-full h-2 bg-slate-800 rounded-full overflow-hidden">
                          <div
                            className="h-full bg-emerald-500 transition-all"
                            style={{ width: `${Math.min(100, dlProgress.percent)}%` }}
                          />
                        </div>
                      </div>
                    )}
                    <div className="grid grid-cols-4 gap-2 text-xs">
                      <input
                        type="number"
                        value={preset.gpu_layers}
                        onChange={(e) => setPreset({ ...preset, gpu_layers: Number(e.target.value) })}
                        className="bg-slate-800 rounded px-2 py-1.5"
                        placeholder="GPU Layers"
                      />
                      <input
                        type="number"
                        value={preset.context_length}
                        onChange={(e) => setPreset({ ...preset, context_length: Number(e.target.value) })}
                        className="bg-slate-800 rounded px-2 py-1.5"
                        placeholder="Context"
                      />
                      <select
                        value={preset.kv_cache_type}
                        onChange={(e) => setPreset({ ...preset, kv_cache_type: e.target.value })}
                        className="bg-slate-800 rounded px-2 py-1.5"
                      >
                        <option value="f16">f16</option>
                        <option value="q8_0">q8_0</option>
                        <option value="q4_0">q4_0</option>
                      </select>
                      <input
                        type="number"
                        step="0.05"
                        value={preset.temperature}
                        onChange={(e) => setPreset({ ...preset, temperature: Number(e.target.value) })}
                        className="bg-slate-800 rounded px-2 py-1.5"
                        placeholder="Temp"
                      />
                    </div>
                  </div>
                )}
                {preset.engine_type === "api" && (
                  <div className="grid grid-cols-3 gap-2 text-sm">
                    <input
                      value={preset.api_url}
                      onChange={(e) => setPreset({ ...preset, api_url: e.target.value })}
                      placeholder="API URL"
                      className="bg-slate-800 rounded px-3 py-2"
                    />
                    <input
                      value={preset.api_model}
                      onChange={(e) => setPreset({ ...preset, api_model: e.target.value })}
                      placeholder="Model"
                      className="bg-slate-800 rounded px-3 py-2"
                    />
                    <input
                      type="password"
                      value={preset.api_key}
                      onChange={(e) => setPreset({ ...preset, api_key: e.target.value })}
                      placeholder="API Key"
                      className="bg-slate-800 rounded px-3 py-2"
                    />
                  </div>
                )}
                <div className="flex gap-2">
                  <button
                    onClick={() => setPreset({ ...preset, mode: "Fast" })}
                    className={`flex-1 py-2 rounded text-sm border ${
                      preset.mode === "Fast"
                        ? "bg-amber-600 border-amber-400"
                        : "bg-slate-800 border-slate-700"
                    }`}
                  >
                    ⚡ โหมดเร็ว
                  </button>
                  <button
                    onClick={() => setPreset({ ...preset, mode: "DeepThink" })}
                    className={`flex-1 py-2 rounded text-sm border ${
                      preset.mode === "DeepThink"
                        ? "bg-indigo-600 border-indigo-400"
                        : "bg-slate-800 border-slate-700"
                    }`}
                  >
                    🧠 โหมดคิดเยอะ
                  </button>
                </div>
                <textarea
                  rows={3}
                  value={preset.system_prompt}
                  onChange={(e) => setPreset({ ...preset, system_prompt: e.target.value })}
                  className="w-full bg-slate-800 border border-slate-700 rounded p-2 text-sm"
                />
              </div>
            )}
            <div className="flex justify-end gap-2">
              <button
                onClick={() => setShowConfigModal(false)}
                className="px-4 py-2 rounded bg-slate-800 text-sm"
              >
                ยกเลิก
              </button>
              <button
                onClick={handleStartPipeline}
                className="px-6 py-2 rounded bg-indigo-600 font-semibold text-sm"
              >
                ตกลง เริ่มทำงานทันที
              </button>
            </div>
          </div>
        </div>
      )}

      {showExportModal && (
        <div className="fixed inset-0 bg-black/70 flex items-center justify-center p-4 z-50">
          <div className="bg-slate-900 border border-slate-700 rounded-2xl w-full max-w-md p-6 space-y-4">
            <h3 className="text-lg font-bold flex items-center gap-2">
              <Download className="w-5 h-5 text-emerald-400" /> Export วิดีโอพร้อมซับ
            </h3>
            <div className="grid grid-cols-2 gap-2">
              <button
                onClick={() => setUseGpuExport(true)}
                className={`py-2 rounded text-sm border flex items-center justify-center gap-1 ${
                  useGpuExport ? "bg-emerald-600 border-emerald-400" : "bg-slate-800 border-slate-700"
                }`}
              >
                <Zap className="w-4 h-4" /> GPU
              </button>
              <button
                onClick={() => setUseGpuExport(false)}
                className={`py-2 rounded text-sm border flex items-center justify-center gap-1 ${
                  !useGpuExport ? "bg-emerald-600 border-emerald-400" : "bg-slate-800 border-slate-700"
                }`}
              >
                <Cpu className="w-4 h-4" /> CPU
              </button>
            </div>
            <select
              value={encoderPreset}
              onChange={(e) => setEncoderPreset(e.target.value)}
              className="w-full bg-slate-800 border border-slate-700 rounded px-3 py-2 text-sm"
            >
              <option value="ultrafast">Ultrafast</option>
              <option value="fast">Fast (แนะนำ)</option>
              <option value="medium">Medium</option>
              <option value="slow">Slow</option>
            </select>
            {exportStatus && <p className="text-sm text-amber-400">{exportStatus}</p>}
            <div className="flex justify-end gap-2">
              <button
                onClick={() => setShowExportModal(false)}
                className="px-4 py-2 rounded bg-slate-800 text-sm"
              >
                ปิด
              </button>
              <button
                onClick={handleExportVideo}
                className="px-5 py-2 rounded bg-emerald-600 font-semibold text-sm"
              >
                เริ่ม Export
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
