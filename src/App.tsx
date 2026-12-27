import React, { useState, useEffect, useRef } from "react";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  Upload, Sparkles, FileText, Play, Pause, Download, Save, ArrowLeft,
  FolderOpen, Cpu, Zap, Sliders, CloudDownload, Wrench,
  RefreshCw, Trash2, FileUp, FileDown, FolderInput, Languages,
} from "lucide-react";

interface SubtitleItem { id: number; start: string; end: string; original: string; translated: string; }
interface EngineStatus { ffmpeg: boolean; whisper: boolean; llama: boolean; engines_dir: string; models_dir: string; }
interface DownloadProgress { target: string; downloaded: number; total: number; percent: number; status: string; }
interface PipelineProgress { percent: number; stage: string; log: string; }
interface SubsetProgress { percent: number; current: number; total: number; stage: string; log: string; }
interface ExportProgress { percent: number; speed: string; status: string; }
interface ModelPreset {
  preset_name: string; engine_type: "normal" | "local_gguf" | "api";
  model_path: string; api_url: string; api_key: string; api_model: string;
  gpu_layers: number; context_length: number; flash_attention: boolean;
  kv_cache_type: string; batch_size: number; cpu_threads: number;
  temperature: number; top_p: number; top_k: number; min_p: number;
  repeat_penalty: number; enable_thinking: boolean;
  mode: "Fast" | "DeepThink"; system_prompt: string;
}

const DEFAULT_WHISPER_PARAMS =
  "--device cuda --compute_type int8 --beam_size 5 --vad_filter true --vad_threshold 0.25 --word_timestamps true";

const WHISPER_HELP_TEXT = `Purfview Faster Whisper XXL

[--device DEVICE]
[--compute_type COMPUTE_TYPE]
[--verbose VERBOSE]
[--language_detection_threshold LANGUAGE_DETECTION_THRESHOLD]
[--language_detection_segments LANGUAGE_DETECTION_SEGMENTS]
[--temperature TEMPERATURE] [--best_of BEST_OF]
[--beam_size BEAM_SIZE] [--patience PATIENCE]
[--length_penalty LENGTH_PENALTY]
[--repetition_penalty REPETITION_PENALTY]
[--no_repeat_ngram_size NO_REPEAT_NGRAM_SIZE]
[--suppress_blank SUPPRESS_BLANK]
[--suppress_tokens SUPPRESS_TOKENS]
[--initial_prompt INITIAL_PROMPT]
[--prefix PREFIX]
[--condition_on_previous_text CONDITION_ON_PREVIOUS_TEXT]
[--prompt_reset_on_temperature PROMPT_RESET_ON_TEMPERATURE]
[--without_timestamps WITHOUT_TIMESTAMPS]
[--max_initial_timestamp MAX_INITIAL_TIMESTAMP]
[--temperature_increment_on_fallback TEMPERATURE_INCREMENT_ON_FALLBACK]
[--compression_ratio_threshold COMPRESSION_RATIO_THRESHOLD]
[--logprob_threshold LOGPROB_THRESHOLD]
[--no_speech_threshold NO_SPEECH_THRESHOLD]
[--vad_filter VAD_FILTER] [--vad_threshold VAD_THRESHOLD]
[--word_timestamps WORD_TIMESTAMPS]`;

const DEFAULT_PRESET: ModelPreset = {
  preset_name: "LM Studio Exact", engine_type: "local_gguf", model_path: "",
  api_url: "http://127.0.0.1:1234/v1/chat/completions", api_key: "", api_model: "local-model",
  gpu_layers: 37, context_length: 4096, flash_attention: true, kv_cache_type: "q8_0",
  batch_size: 512, cpu_threads: 8, temperature: 0.1, top_p: 0.95, top_k: 40, min_p: 0.05,
  repeat_penalty: 1.1, enable_thinking: true, mode: "DeepThink",
  system_prompt: "คุณคือนักแปลซับไตเติลมืออาชีพ แปลเป็นภาษาไทยพูดที่กระชับ ลื่นไหล เป็นธรรมชาติ และตรงบริบท",
};

function parseCliArgs(input: string): string[] {
  const regex = /[^\s"']+|"([^"]*)"|'([^']*)'/g;
  const args: string[] = [];
  let m: RegExpExecArray | null;
  while ((m = regex.exec(input)) !== null) {
    args.push(m[1] ?? m[2] ?? m[0]);
  }
  return args;
}

function srtTimeToSec(t: string): number {
  const parts = t.trim().replace(",", ".").split(":");
  if (parts.length !== 3) return 0;
  const [h, m, s] = parts;
  return (Number(h) || 0) * 3600 + (Number(m) || 0) * 60 + (Number(s) || 0);
}

function formatSec(sec: number): string {
  if (!isFinite(sec) || sec < 0) return "00:00";
  const m = Math.floor(sec / 60);
  const s = Math.floor(sec % 60);
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function subtitlesToSrt(subs: SubtitleItem[]): string {
  return subs.map((s, idx) => `${idx + 1}\n${s.start} --> ${s.end}\n${s.translated}`).join("\n\n") + "\n";
}

function parseSrtText(content: string): SubtitleItem[] {
  const blocks = content.replace(/\r\n/g, "\n").split(/\n\n+/);
  const items: SubtitleItem[] = [];
  for (const b of blocks) {
    const lines = b.split("\n").map((l) => l.trim()).filter(Boolean);
    const [, timeLine, ...textLines] = lines;
    if (timeLine && timeLine.includes("-->") && textLines.length > 0) {
      const [start, end] = timeLine.split("-->").map((s) => s.trim());
      const text = textLines.join("\n");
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
  const [showWhisperHelp, setShowWhisperHelp] = useState(false);
  const [translateEnabled, setTranslateEnabled] = useState(true);

  const [engines, setEngines] = useState<EngineStatus>({ ffmpeg: false, whisper: false, llama: false, engines_dir: "", models_dir: "" });
  const [dlProgress, setDlProgress] = useState<DownloadProgress | null>(null);
  const [updateProgress, setUpdateProgress] = useState<DownloadProgress | null>(null);
  const [showUpdateModal, setShowUpdateModal] = useState(false);
  const [updateTargetVer, setUpdateTargetVer] = useState("");
  const [installingEngine, setInstallingEngine] = useState("");
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [modelUrlInput, setModelUrlInput] = useState("");
  const [localModels, setLocalModels] = useState<string[]>([]);

  const [sourceLang, setSourceLang] = useState("zh");
  const [whisperParams, setWhisperParams] = useState(() => {
    try { return localStorage.getItem("substudio_whisper_params") || DEFAULT_WHISPER_PARAMS; }
    catch { return DEFAULT_WHISPER_PARAMS; }
  });
  const [preset, setPreset] = useState<ModelPreset>(DEFAULT_PRESET);
  const [savedPresets, setSavedPresets] = useState<ModelPreset[]>([]);
  const [statusMsg, setStatusMsg] = useState("");
  const [pipelinePercent, setPipelinePercent] = useState(0);
  const [pipelineLogs, setPipelineLogs] = useState<string[]>([]);
  const [subtitles, setSubtitles] = useState<SubtitleItem[]>([]);
  const [totalWords, setTotalWords] = useState(0);

  const [selectedIds, setSelectedIds] = useState<number[]>([]);
  const [lastSelectedIdx, setLastSelectedIdx] = useState<number | null>(null);
  const [isDraggingSelect, setIsDraggingSelect] = useState(false);
  const [autoScrollSub, setAutoScrollSub] = useState(true);
  const [isTranslatingSubset, setIsTranslatingSubset] = useState(false);
  const [subsetProgress, setSubsetProgress] = useState<SubsetProgress | null>(null);
  const [subsetLogs, setSubsetLogs] = useState<string[]>([]);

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
  const [duration, setDuration] = useState(0);
  const [useGpuExport, setUseGpuExport] = useState(true);
  const [encoderPreset, setEncoderPreset] = useState("fast");
  const [exportStatus, setExportStatus] = useState("");
  const [exportProgress, setExportProgress] = useState<ExportProgress | null>(null);
  const [isExporting, setIsExporting] = useState(false);

  const videoRef = useRef<HTMLVideoElement | null>(null);
  const logEndRef = useRef<HTMLDivElement | null>(null);
  const subLogEndRef = useRef<HTMLDivElement | null>(null);
  const subRowRefs = useRef<Record<number, HTMLDivElement | null>>({});

  useEffect(() => {
    try { localStorage.setItem("substudio_whisper_params", whisperParams); } catch {}
  }, [whisperParams]);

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
    const u1 = listen<DownloadProgress>("download-progress", (e) => {
      if (e.payload.target === "update") setUpdateProgress(e.payload);
      else setDlProgress(e.payload);
    });
    const u2 = listen<PipelineProgress>("pipeline-progress", (e) => {
      setPipelinePercent(e.payload.percent);
      setStatusMsg(e.payload.stage);
      if (e.payload.log) setPipelineLogs((prev) => [...prev.slice(-100), e.payload.log]);
    });
    const u3 = listen<ExportProgress>("export-progress", (e) => {
      setExportProgress(e.payload);
      setExportStatus(e.payload.status);
    });
    const u4 = listen<SubsetProgress>("subset-progress", (e) => {
      setSubsetProgress(e.payload);
      if (e.payload.log) setSubsetLogs((prev) => [...prev.slice(-80), e.payload.log]);
    });
    return () => { u1.then((fn) => fn()); u2.then((fn) => fn()); u3.then((fn) => fn()); u4.then((fn) => fn()); };
  }, []);

  useEffect(() => { logEndRef.current?.scrollIntoView({ behavior: "smooth" }); }, [pipelineLogs]);
  useEffect(() => { subLogEndRef.current?.scrollIntoView({ behavior: "smooth" }); }, [subsetLogs]);

  const activeSub = subtitles.find((s) => currentTime >= srtTimeToSec(s.start) && currentTime <= srtTimeToSec(s.end));
  const previewSub = activeSub || subtitles[0];

  useEffect(() => {
    if (step === "editor" && autoScrollSub && activeSub) {
      subRowRefs.current[activeSub.id]?.scrollIntoView({ behavior: "smooth", block: "nearest" });
    }
  }, [activeSub?.id, step, autoScrollSub]);

  const seekVideoTo = (sec: number) => {
    const clamped = Math.max(0, Math.min(duration || 999999, sec));
    if (videoRef.current) videoRef.current.currentTime = clamped;
    setCurrentTime(clamped);
  };

  const togglePlay = () => {
    const v = videoRef.current;
    if (!v) return;
    if (v.paused) v.play().catch(() => {});
    else v.pause();
  };

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    try {
      const info: any = await invoke("check_app_update");
      if (info.has_update) {
        if (confirm(`พบเวอร์ชันใหม่ v${info.latest_version} (ปัจจุบัน v${info.current_version})\nต้องการดาวน์โหลด ติดตั้ง และรีสตาร์ตอัตโนมัติหรือไม่?`)) {
          setUpdateTargetVer(info.latest_version);
          setUpdateProgress({ target: "update", downloaded: 0, total: 0, percent: 0, status: "downloading" });
          setShowUpdateModal(true);
          try {
            await invoke("download_and_run_update", { url: info.download_url });
          } catch (err) {
            setShowUpdateModal(false);
            setUpdateProgress(null);
            alert("อัปเดตไม่สำเร็จ: " + err);
          }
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
      await invoke("save_model_preset", { preset });
      const list = await invoke<ModelPreset[]>("load_model_presets");
      setSavedPresets(list || []);
      alert(`บันทึกพรีเซ็ต "${preset.preset_name}" เรียบร้อยแล้ว`);
    } catch (e) { alert("บันทึกไม่สำเร็จ: " + e); }
  };

  const handleExportSrt = async () => {
    const path = await save({ defaultPath: videoPath ? videoPath.replace(/\.[^/.]+$/, ".srt") : "subtitles.srt", filters: [{ name: "SRT Subtitle", extensions: ["srt"] }] });
    if (!path) return;
    try { await invoke("save_text_file", { path, content: subtitlesToSrt(subtitles) }); alert("บันทึกไฟล์ .srt เรียบร้อยแล้วครับ!"); }
    catch (e) { alert("บันทึก .srt ไม่สำเร็จ: " + e); }
  };

  const handleImportSrt = async () => {
    const path = await open({ multiple: false, filters: [{ name: "SRT Subtitle", extensions: ["srt"] }] });
    if (typeof path !== "string") return;
    try {
      const text = await invoke<string>("read_text_file", { path });
      const parsed = parseSrtText(text);
      if (!parsed.length) return alert("ไม่พบข้อมูลซับในไฟล์ .srt นี้");
      setSubtitles((prev) => parsed.map((item, i) => ({ ...item, original: prev[i]?.original || item.original })));
      setSelectedIds([]);
      alert(`นำเข้าซับไตเติล ${parsed.length} ประโยค และซิงก์ตามเวลาเรียบร้อยครับ!`);
    } catch (e) { alert("นำเข้า .srt ไม่สำเร็จ: " + e); }
  };

  const handleSaveProject = async () => {
    const path = await save({ defaultPath: videoPath ? videoPath.replace(/\.[^/.]+$/, ".subproj.json") : "project.subproj.json", filters: [{ name: "SubStudio Project", extensions: ["json"] }] });
    if (!path) return;
    const payload = {
      version: "0.5.4", videoPath, subtitles, totalWords, preset, whisperParams,
      style: { fontName, fontSize, fontColor, outlineColor, subBold, subItalic, outlineWidth, subShadow, subBgBox, subAlign, marginV, marginH },
    };
    try { await invoke("save_text_file", { path, content: JSON.stringify(payload, null, 2) }); alert("บันทึกโปรเจกต์เรียบร้อยแล้วครับ!"); }
    catch (e) { alert("บันทึกโปรเจกต์ไม่สำเร็จ: " + e); }
  };

  const handleLoadProject = async () => {
    const path = await open({ multiple: false, filters: [{ name: "SubStudio Project", extensions: ["json"] }] });
    if (typeof path !== "string") return;
    try {
      const raw = await invoke<string>("read_text_file", { path });
      const data = JSON.parse(raw);
      if (data.videoPath) { setVideoPath(data.videoPath); setVideoSrc(convertFileSrc(data.videoPath)); }
      if (Array.isArray(data.subtitles)) setSubtitles(data.subtitles);
      if (typeof data.totalWords === "number") setTotalWords(data.totalWords);
      if (typeof data.whisperParams === "string") setWhisperParams(data.whisperParams);
      if (data.preset) setPreset({ ...DEFAULT_PRESET, ...data.preset });
      if (data.style) {
        setFontName(data.style.fontName ?? "Tahoma"); setFontSize(data.style.fontSize ?? 28);
        setFontColor(data.style.fontColor ?? "#FFFFFF"); setOutlineColor(data.style.outlineColor ?? "#000000");
        setSubBold(data.style.subBold ?? true); setSubItalic(data.style.subItalic ?? false);
        setOutlineWidth(data.style.outlineWidth ?? 2.5); setSubShadow(data.style.subShadow ?? 1.0);
        setSubBgBox(data.style.subBgBox ?? false); setSubAlign(data.style.subAlign ?? 2);
        setMarginV(data.style.marginV ?? 45); setMarginH(data.style.marginH ?? 80);
      }
      setSelectedIds([]); setStep("editor");
    } catch (e) { alert("โหลดโปรเจกต์ไม่สำเร็จ: " + e); }
  };

  const handleToggleSelectRow = (idx: number, id: number, shiftKey: boolean) => {
    if (shiftKey && lastSelectedIdx !== null) {
      const [a, b] = [Math.min(lastSelectedIdx, idx), Math.max(lastSelectedIdx, idx)];
      const rangeIds = subtitles.slice(a, b + 1).map((s) => s.id);
      setSelectedIds((prev) => Array.from(new Set([...prev, ...rangeIds])));
    } else {
      setSelectedIds((prev) => prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]);
    }
    setLastSelectedIdx(idx);
  };

  const handleDeleteSub = (id: number) => {
    setSubtitles((prev) => prev.filter((s) => s.id !== id));
    setSelectedIds((prev) => prev.filter((x) => x !== id));
  };

  const handleDeleteSelected = () => {
    if (!selectedIds.length) return;
    if (!confirm(`ต้องการลบซับที่เลือกไว้ ${selectedIds.length} ท่อนใช่ไหม? (ไม่กระทบเวลาของท่อนอื่น)`)) return;
    const delSet = new Set(selectedIds);
    setSubtitles((prev) => prev.filter((s) => !delSet.has(s.id)));
    setSelectedIds([]);
  };

  const handleTranslateSelected = async (targetIds: number[]) => {
    if (!targetIds.length) return alert("กรุณาเลือกประโยคที่ต้องการแปลก่อนครับ");
    setIsTranslatingSubset(true);
    setSubsetLogs([]);
    setSubsetProgress({ percent: 2, current: 0, total: targetIds.length, stage: "กำลังเริ่มต้น...", log: "" });
    try {
      const updated = await invoke<SubtitleItem[]>("translate_selected_subtitles", { subtitles, selectedIds: targetIds, preset });
      setSubtitles(updated);
      setShowQuickTransModal(false);
    } catch (e) {
      if (!String(e).includes("ผู้ใช้ยกเลิกการทำงาน")) alert("แปลเฉพาะท่อนไม่สำเร็จ: " + e);
    }
    setIsTranslatingSubset(false);
  };

  const handleStartPipeline = async () => {
    if (!videoPath) return alert("กรุณาเลือกไฟล์วิดีโอก่อน");
    setShowConfigModal(false); setStep("processing");
    setPipelinePercent(0); setPipelineLogs([]);
    setStatusMsg("กำลังเตรียมถอดเสียง (GPU)...");
    const whisperArgs = parseCliArgs(whisperParams);
    try {
      const res: any = await invoke("start_sub_and_translate", { videoPath, sourceLang, whisperArgs, preset, translate: translateEnabled });
      setSubtitles(res.subtitles || []); setTotalWords(res.total_words || 0);
      setSelectedIds([]); setStep("editor");
    } catch (err) {
      if (!String(err).includes("ผู้ใช้ยกเลิกการทำงาน")) alert("เกิดข้อผิดพลาด: " + err);
      setStep("drop");
    }
  };

  const handleCancelPipeline = async () => {
    try { await invoke("cancel_pipeline"); } catch {}
    if (step === "processing") setStep("drop");
  };

  const handleExportVideo = async () => {
    const outPath = await save({ defaultPath: videoPath.replace(/\.[^/.]+$/, "_subbed.mp4"), filters: [{ name: "MP4", extensions: ["mp4"] }] });
    if (!outPath) return;
    setIsExporting(true);
    setExportProgress({ percent: 0, speed: "-", status: "กำลังเตรียม Export..." });
    setExportStatus("กำลัง Export วิดีโอ...");
    try {
      await invoke("export_video_manual", {
        videoPath, subtitles, outputPath: outPath, useGpu: useGpuExport, encoderPreset,
        style: {
          font_name: fontName, font_size: fontSize, font_color: fontColor, outline_color: outlineColor,
          bold: subBold, italic: subItalic, outline_width: outlineWidth, shadow: subShadow,
          bg_box: subBgBox, alignment: subAlign, margin_v: marginV, margin_h: marginH,
        },
      });
      setExportStatus("Export เสร็จสมบูรณ์!");
    } catch (err) { setExportStatus("Export ผิดพลาด: " + err); }
    setIsExporting(false);
  };

  const allReady = engines.ffmpeg && engines.whisper && engines.llama;
  const vOffsetPx = Math.round(marginV * 0.35);
  const hPadPx = Math.round(marginH * 0.35);
  const previewPosStyle: React.CSSProperties =
    subAlign === 8 ? { top: `${vOffsetPx}px` } :
    subAlign === 5 ? { top: "50%", transform: "translateY(-50%)" } :
    { bottom: `${vOffsetPx}px` };

  const ow = Math.max(0, outlineWidth * 0.8);
  const sh = Math.max(0, subShadow * 1.2);
  const previewShadow = subBgBox
    ? "none"
    : `${ow}px 0 0 ${outlineColor}, -${ow}px 0 0 ${outlineColor}, 0 ${ow}px 0 ${outlineColor}, 0 -${ow}px 0 ${outlineColor}, ${sh}px ${sh}px ${sh + 1}px rgba(0,0,0,0.85)`;

  const stageSteps = translateEnabled
    ? [
        { icon: "🎙️", label: "ถอดเสียง", done: pipelinePercent >= 50, active: pipelinePercent < 50 },
        { icon: "🧹", label: "เคลียร์ VRAM", done: pipelinePercent >= 55, active: pipelinePercent >= 50 && pipelinePercent < 55 },
        { icon: "🧠", label: "แปลภาษา", done: pipelinePercent >= 100, active: pipelinePercent >= 55 && pipelinePercent < 100 },
        { icon: "✅", label: "เสร็จสิ้น", done: pipelinePercent >= 100, active: pipelinePercent >= 100 },
      ]
    : [
        { icon: "🎙️", label: "ถอดเสียง", done: pipelinePercent >= 50, active: pipelinePercent < 50 },
        { icon: "🧹", label: "เคลียร์ VRAM", done: pipelinePercent >= 95, active: pipelinePercent >= 50 && pipelinePercent < 95 },
        { icon: "✅", label: "เสร็จสิ้น", done: pipelinePercent >= 100, active: pipelinePercent >= 100 },
      ];

  const subPct = subsetProgress?.percent ?? 0;
  const subsetSteps = [
    { icon: "🧠", label: "โหลดโมเดล", done: subPct >= 20, active: subPct < 20 },
    { icon: "⚡", label: "กำลังแปล", done: subPct >= 100, active: subPct >= 20 && subPct < 100 },
    { icon: "✅", label: "เสร็จสิ้น", done: subPct >= 100, active: subPct >= 100 },
  ];

  const updateStatusLabel =
    updateProgress?.status === "restarting"
      ? "ติดตั้งเสร็จสิ้น! กำลังรีสตาร์ตโปรแกรม..."
      : updateProgress?.status === "installing"
      ? "กำลังติดตั้งเวอร์ชันใหม่ (อาจมีหน้าต่างให้ยืนยัน)..."
      : `กำลังดาวน์โหลด SubStudio v${updateTargetVer}...`;

  return (
    <div className="h-screen overflow-hidden flex flex-col text-slate-100">
      <header className="h-14 shrink-0 border-b border-white/10 px-5 flex items-center justify-between bg-slate-950/60 backdrop-blur-xl">
        <div className="flex items-center gap-3">
          {step === "editor" && (
            <button onClick={() => { videoRef.current?.pause(); setIsPlaying(false); setStep("drop"); }}
              className="px-3 py-1.5 rounded-xl text-xs font-medium bg-white/5 hover:bg-white/10 border border-white/10 flex items-center gap-1.5 transition">
              <ArrowLeft className="w-3.5 h-3.5" /> ย้อนกลับ
            </button>
          )}
          <div className="flex items-center gap-2 font-bold text-lg tracking-tight">
            <div className="p-1.5 rounded-xl bg-gradient-to-br from-indigo-500 to-violet-600 shadow-lg shadow-indigo-500/30">
              <Sparkles className="w-4 h-4 text-white" />
            </div>
            <span className="bg-gradient-to-r from-white via-indigo-200 to-violet-300 bg-clip-text text-transparent">SubStudio</span>
            <span className="text-[10px] px-2 py-0.5 rounded-full bg-indigo-500/20 border border-indigo-400/30 text-indigo-300 font-semibold">v0.5.4 PRO</span>
          </div>
        </div>
        <div className="flex items-center gap-2">
          {step === "editor" && (
            <>
              <button onClick={handleSaveProject} className="px-2.5 py-1.5 rounded-xl text-xs bg-white/5 hover:bg-white/10 border border-white/10 flex items-center gap-1 transition"><Save className="w-3.5 h-3.5 text-sky-400" /> เซฟโปรเจกต์</button>
              <button onClick={handleLoadProject} className="px-2.5 py-1.5 rounded-xl text-xs bg-white/5 hover:bg-white/10 border border-white/10 flex items-center gap-1 transition"><FolderInput className="w-3.5 h-3.5 text-amber-400" /> โหลด</button>
              <button onClick={handleExportSrt} className="px-2.5 py-1.5 rounded-xl text-xs bg-white/5 hover:bg-white/10 border border-white/10 flex items-center gap-1 transition"><FileDown className="w-3.5 h-3.5 text-emerald-400" /> .srt ออก</button>
              <button onClick={handleImportSrt} className="px-2.5 py-1.5 rounded-xl text-xs bg-white/5 hover:bg-white/10 border border-white/10 flex items-center gap-1 transition"><FileUp className="w-3.5 h-3.5 text-indigo-400" /> .srt เข้า</button>
              <button onClick={() => { setExportProgress(null); setExportStatus(""); setShowExportModal(true); }}
                className="px-3.5 py-1.5 rounded-xl bg-gradient-to-r from-emerald-500 to-teal-500 hover:from-emerald-400 hover:to-teal-400 text-slate-950 font-bold text-xs flex items-center gap-1.5 shadow-lg shadow-emerald-500/20 transition"><Download className="w-3.5 h-3.5" /> Export วิดีโอ</button>
            </>
          )}
          <button disabled={checkingUpdate || showUpdateModal} onClick={handleCheckUpdate} className="px-2.5 py-1.5 rounded-xl text-xs bg-white/5 hover:bg-white/10 disabled:opacity-50 border border-white/10 flex items-center gap-1 transition">
            <RefreshCw className={`w-3.5 h-3.5 ${checkingUpdate || showUpdateModal ? "animate-spin" : ""}`} /> อัปเดต
          </button>
          <button onClick={() => setShowEngineModal(true)} className={`px-2.5 py-1.5 rounded-xl text-xs flex items-center gap-1 border transition ${allReady ? "bg-emerald-500/10 border-emerald-500/30 text-emerald-300" : "bg-amber-500/10 border-amber-500/40 text-amber-300"}`}>
            <Wrench className="w-3.5 h-3.5" /> {allReady ? "พร้อม (3/3)" : "โหลดเครื่องมือ"}
          </button>
        </div>
      </header>

      {step === "drop" && (
        <main className="flex-1 overflow-y-auto flex flex-col items-center justify-center p-6">
          {!videoSrc ? (
            <div onClick={handleSelectVideo}
              className="w-full max-w-2xl border border-dashed border-indigo-400/40 hover:border-indigo-400 rounded-3xl p-14 flex flex-col items-center cursor-pointer bg-slate-900/50 backdrop-blur-xl shadow-2xl transition group">
              <div className="p-4 rounded-2xl bg-indigo-500/15 border border-indigo-400/20 mb-4 group-hover:scale-105 transition">
                <Upload className="w-10 h-10 text-indigo-400" />
              </div>
              <h2 className="text-xl font-semibold mb-1">คลิกเพื่อเลือกไฟล์วิดีโอ</h2>
              <p className="text-sm text-slate-400">รองรับ MP4, MKV, MOV, AVI, WEBM พร้อมจอพรีวิวเช็กคลิปทันที</p>
            </div>
          ) : (
            <div className="w-full max-w-2xl bg-slate-900/60 backdrop-blur-xl border border-white/10 rounded-3xl p-4 space-y-3 shadow-2xl">
              <div className="aspect-video bg-black rounded-2xl overflow-hidden border border-white/5"><video src={videoSrc} controls preload="metadata" className="w-full h-full object-contain" /></div>
              <div className="flex items-center justify-between gap-3 text-sm px-1">
                <span className="text-slate-200 font-medium truncate" title={videoPath}>{videoPath.split(/[\\/]/).pop()}</span>
                <button onClick={handleSelectVideo} className="px-3 py-1.5 rounded-xl bg-white/5 hover:bg-white/10 border border-white/10 text-xs shrink-0 transition">เปลี่ยนไฟล์วิดีโอ</button>
              </div>
            </div>
          )}
          <div className="mt-7 flex flex-col items-center gap-3">
            <button disabled={!videoPath} onClick={() => { setTranslateEnabled(true); setShowConfigModal(true); }}
              className="px-10 py-3.5 rounded-2xl bg-gradient-to-r from-indigo-600 via-violet-600 to-fuchsia-600 hover:brightness-110 disabled:opacity-40 font-bold text-base flex items-center gap-2 shadow-xl shadow-indigo-600/30 transition">
              <Sparkles className="w-5 h-5" /> ทำซับพร้อมแปลด้วย AI
            </button>
            <div className="flex items-center gap-3">
              <button disabled={!videoPath} onClick={() => { setTranslateEnabled(false); setShowConfigModal(true); }}
                className="px-5 py-2 rounded-xl bg-white/5 hover:bg-white/10 border border-white/10 disabled:opacity-40 text-sm text-slate-200 flex items-center gap-2 transition"><FileText className="w-4 h-4" /> ทำซับอย่างเดียว</button>
              <button onClick={handleLoadProject}
                className="px-5 py-2 rounded-xl bg-amber-500/10 hover:bg-amber-500/20 border border-amber-400/30 text-sm text-amber-300 flex items-center gap-2 transition"><FolderInput className="w-4 h-4" /> โหลดโปรเจกต์ที่เซฟไว้</button>
            </div>
          </div>
        </main>
      )}

      {step === "processing" && (
        <main className="flex-1 flex flex-col items-center justify-center p-8">
          <div className="w-full max-w-2xl bg-slate-900/70 backdrop-blur-2xl border border-white/10 rounded-3xl p-6 space-y-5 shadow-2xl">
            <div className={`grid gap-2.5 ${translateEnabled ? "grid-cols-4" : "grid-cols-3"}`}>
              {stageSteps.map((st, idx) => (
                <div key={idx} className={`flex flex-col items-center p-3 rounded-2xl border text-center transition-all ${st.done ? "bg-emerald-500/15 border-emerald-400/40 text-emerald-300" : st.active ? "bg-indigo-500/20 border-indigo-400 text-indigo-200 shadow-lg shadow-indigo-500/20 animate-pulse" : "bg-white/5 border-white/5 text-slate-500"}`}>
                  <span className="text-2xl mb-1">{st.icon}</span><span className="text-xs font-semibold">{st.label}</span>
                </div>
              ))}
            </div>
            <div className="flex items-center justify-between gap-4">
              <h2 className="text-base font-semibold text-indigo-200">{statusMsg || "กำลังทำงาน..."}</h2>
              <span className="text-lg font-bold text-emerald-400">{pipelinePercent.toFixed(0)}%</span>
            </div>
            <div className="w-full h-3 bg-slate-950 rounded-full overflow-hidden border border-white/5">
              <div className="h-full bg-gradient-to-r from-indigo-500 via-violet-500 to-fuchsia-500 transition-all duration-300" style={{ width: `${Math.min(100, pipelinePercent)}%` }} />
            </div>
            <div className="h-48 overflow-y-auto bg-slate-950/80 border border-white/10 rounded-2xl p-3 font-mono text-xs text-slate-300 space-y-1">
              {pipelineLogs.length === 0 ? <div className="text-slate-500">กำลังรอข้อมูลจากเครื่องมือ...</div>
                : pipelineLogs.map((line, i) => <div key={i} className="break-words">{line}</div>)}
              <div ref={logEndRef} />
            </div>
            <div className="flex justify-end">
              <button onClick={handleCancelPipeline} className="px-5 py-2 rounded-xl bg-rose-600/90 hover:bg-rose-500 text-sm font-semibold transition">✕ ยกเลิกการทำงาน</button>
            </div>
          </div>
        </main>
      )}

      {step === "editor" && (
        <main className="flex-1 min-h-0 grid grid-cols-12 gap-4 p-4 overflow-hidden">
          <div className="col-span-6 flex flex-col gap-3 min-h-0 overflow-y-auto pr-1">
            <div className="relative bg-black rounded-2xl overflow-hidden aspect-video shrink-0 flex items-center justify-center border border-white/10 shadow-2xl">
              <video ref={videoRef} src={videoSrc} preload="metadata"
                onLoadedMetadata={(e) => setDuration(e.currentTarget.duration || 0)}
                onTimeUpdate={(e) => setCurrentTime(e.currentTarget.currentTime)}
                onSeeked={(e) => setCurrentTime(e.currentTarget.currentTime)}
                onPlay={() => setIsPlaying(true)} onPause={() => setIsPlaying(false)}
                controls className="w-full h-full object-contain" />
              <div className="absolute left-0 right-0 flex justify-center pointer-events-none"
                style={{ ...previewPosStyle, paddingLeft: `${hPadPx}px`, paddingRight: `${hPadPx}px` }}>
                <div className="text-center whitespace-pre-wrap break-words max-w-full rounded-md px-2.5 py-0.5 transition-all"
                  style={{
                    fontFamily: fontName, fontSize: `${Math.max(12, fontSize * 0.6)}px`, color: fontColor,
                    fontWeight: subBold ? "bold" : "normal", fontStyle: subItalic ? "italic" : "normal",
                    backgroundColor: subBgBox ? "rgba(0,0,0,0.72)" : "transparent",
                    textShadow: previewShadow,
                  }}>
                  {previewSub ? previewSub.translated : "ตัวอย่างซับไตเติล (พรีวิวสด)"}
                </div>
              </div>
            </div>
            <div className="bg-slate-900/60 backdrop-blur-xl rounded-2xl p-3 border border-white/10 shrink-0 space-y-2">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-1.5">
                  <button onClick={togglePlay} className="px-3 py-1 rounded-xl bg-indigo-600 hover:bg-indigo-500 text-xs font-medium flex items-center gap-1 transition">
                    {isPlaying ? <Pause className="w-3.5 h-3.5" /> : <Play className="w-3.5 h-3.5" />}{isPlaying ? "หยุด" : "เล่น"}
                  </button>
                  <button onClick={() => seekVideoTo(currentTime - 5)} className="px-2 py-1 rounded-lg bg-white/5 hover:bg-white/10 text-[11px]">-5 วิ</button>
                  <button onClick={() => seekVideoTo(currentTime + 5)} className="px-2 py-1 rounded-lg bg-white/5 hover:bg-white/10 text-[11px]">+5 วิ</button>
                </div>
                <span className="text-xs text-slate-400 font-mono">{formatSec(currentTime)} / {formatSec(duration)} • {subtitles.length} ท่อน</span>
              </div>
              <div
                onClick={(e) => {
                  if (!duration) return;
                  const rect = e.currentTarget.getBoundingClientRect();
                  const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
                  seekVideoTo(ratio * duration);
                }}
                className="relative h-9 bg-slate-950/90 rounded-xl border border-white/10 overflow-hidden cursor-pointer"
                title="คลิกเพื่อกระโดดไปยังช่วงเวลาที่ต้องการ"
              >
                {duration > 0 && subtitles.map((s) => {
                  const left = (srtTimeToSec(s.start) / duration) * 100;
                  const width = Math.max(0.4, ((srtTimeToSec(s.end) - srtTimeToSec(s.start)) / duration) * 100);
                  const isAct = activeSub?.id === s.id;
                  return (
                    <div key={s.id} style={{ left: `${left}%`, width: `${width}%` }}
                      className={`absolute top-1.5 bottom-1.5 rounded-sm ${isAct ? "bg-fuchsia-400" : "bg-indigo-500/55"}`} />
                  );
                })}
                {duration > 0 && (
                  <div style={{ left: `${(currentTime / duration) * 100}%` }}
                    className="absolute top-0 bottom-0 w-0.5 bg-rose-500 shadow-[0_0_8px_#f43f5e]" />
                )}
              </div>
            </div>
            <div className="bg-slate-900/60 backdrop-blur-xl rounded-2xl p-3.5 border border-white/10 space-y-2.5 text-xs shrink-0">
              <div className="font-semibold text-indigo-300 flex items-center justify-between">
                <span>🎨 ตั้งค่ารูปแบบซับ (พรีวิวสด • ตัดบรรทัดไม่เลยขอบ)</span>
                <span className="text-[10px] text-slate-400">{activeSub ? "ซิงก์ตามวิดีโอ" : "แสดงท่อนแรกเป็นตัวอย่าง"}</span>
              </div>
              <div className="grid grid-cols-4 gap-2">
                <div className="col-span-2">
                  <label className="text-slate-400 block mb-1">ฟอนต์</label>
                  <select value={fontName} onChange={(e) => setFontName(e.target.value)} className="w-full border border-white/10 rounded-lg px-2 py-1.5">
                    {systemFonts.map((f) => <option key={f} value={f}>{f}</option>)}
                  </select>
                </div>
                <div><label className="text-slate-400 block mb-1">ขนาด ({fontSize})</label><input type="number" value={fontSize} onChange={(e) => setFontSize(Number(e.target.value))} className="w-full border border-white/10 rounded-lg px-2 py-1.5" /></div>
                <div>
                  <label className="text-slate-400 block mb-1">ตำแหน่ง</label>
                  <select value={subAlign} onChange={(e) => setSubAlign(Number(e.target.value))} className="w-full border border-white/10 rounded-lg px-2 py-1.5">
                    <option value={2}>ล่างกลาง</option><option value={5}>กลางจอ</option><option value={8}>บนกลาง</option>
                  </select>
                </div>
              </div>
              <div className="grid grid-cols-4 gap-2">
                <div><label className="text-slate-400 block mb-1">หนาขอบ</label><input type="number" step="0.5" value={outlineWidth} onChange={(e) => setOutlineWidth(Number(e.target.value))} className="w-full border border-white/10 rounded-lg px-2 py-1" /></div>
                <div><label className="text-slate-400 block mb-1">เงา</label><input type="number" step="0.5" value={subShadow} onChange={(e) => setSubShadow(Number(e.target.value))} className="w-full border border-white/10 rounded-lg px-2 py-1" /></div>
                <div><label className="text-slate-400 block mb-1">ขอบซ้าย-ขวา</label><input type="number" value={marginH} onChange={(e) => setMarginH(Number(e.target.value))} className="w-full border border-white/10 rounded-lg px-2 py-1" /></div>
                <div><label className="text-slate-400 block mb-1">ขอบล่าง-บน</label><input type="number" value={marginV} onChange={(e) => setMarginV(Number(e.target.value))} className="w-full border border-white/10 rounded-lg px-2 py-1" /></div>
              </div>
              <div className="flex flex-wrap items-center gap-3 pt-1">
                <label className="flex items-center gap-1"><input type="color" value={fontColor} onChange={(e) => setFontColor(e.target.value)} className="w-5 h-5 cursor-pointer rounded" /> สีซับ</label>
                <label className="flex items-center gap-1"><input type="color" value={outlineColor} onChange={(e) => setOutlineColor(e.target.value)} className="w-5 h-5 cursor-pointer rounded" /> สีขอบ</label>
                <label className="flex items-center gap-1"><input type="checkbox" checked={subBold} onChange={(e) => setSubBold(e.target.checked)} /> หนา</label>
                <label className="flex items-center gap-1"><input type="checkbox" checked={subItalic} onChange={(e) => setSubItalic(e.target.checked)} /> เอียง</label>
                <label className="flex items-center gap-1"><input type="checkbox" checked={subBgBox} onChange={(e) => setSubBgBox(e.target.checked)} /> กล่องดำ</label>
              </div>
            </div>
          </div>

          <div className="col-span-6 bg-slate-900/60 backdrop-blur-xl rounded-2xl border border-white/10 flex flex-col min-h-0 overflow-hidden shadow-2xl">
            <div className="p-2.5 border-b border-white/10 flex flex-wrap items-center justify-between gap-2 shrink-0 bg-slate-950/40">
              <div className="flex items-center gap-2 text-xs">
                <span className="font-semibold text-slate-200">รายการซับ (ลากคลุม / Shift+คลิก)</span>
                <label className="flex items-center gap-1 text-slate-400"><input type="checkbox" checked={autoScrollSub} onChange={(e) => setAutoScrollSub(e.target.checked)} /> เลื่อนตามวิดีโอ</label>
              </div>
              <div className="flex items-center gap-1.5 text-xs">
                <button onClick={() => setSelectedIds(selectedIds.length === subtitles.length ? [] : subtitles.map((s) => s.id))} className="px-2 py-1 rounded-lg bg-white/5 hover:bg-white/10 border border-white/10 transition">
                  {selectedIds.length === subtitles.length ? "ล้างที่เลือก" : "เลือกทั้งหมด"}
                </button>
                <button disabled={!selectedIds.length || isTranslatingSubset} onClick={() => { setSubsetProgress(null); setSubsetLogs([]); setShowQuickTransModal(true); }}
                  className="px-2.5 py-1 rounded-lg bg-gradient-to-r from-indigo-600 to-violet-600 hover:brightness-110 disabled:opacity-40 font-medium flex items-center gap-1 transition">
                  <Languages className="w-3.5 h-3.5" /> แปลที่เลือก ({selectedIds.length})
                </button>
                <button disabled={!selectedIds.length} onClick={handleDeleteSelected} className="px-2 py-1 rounded-lg bg-rose-600/80 hover:bg-rose-500 disabled:opacity-40 flex items-center gap-1 transition">
                  <Trash2 className="w-3.5 h-3.5" /> ลบ ({selectedIds.length})
                </button>
              </div>
            </div>
            <div className="flex-1 min-h-0 overflow-y-auto p-3 space-y-2 select-none">
              {subtitles.map((sub, idx) => {
                const isSelected = selectedIds.includes(sub.id);
                const isActive = activeSub?.id === sub.id;
                return (
                  <div key={sub.id} ref={(el) => { subRowRefs.current[sub.id] = el; }}
                    onMouseEnter={() => { if (isDraggingSelect && !isSelected) setSelectedIds((p) => [...p, sub.id]); }}
                    className={`p-2.5 rounded-xl border transition-all ${isActive ? "bg-indigo-500/20 border-indigo-400 shadow-lg shadow-indigo-500/10" : isSelected ? "bg-sky-500/15 border-sky-400/60" : "bg-slate-950/60 border-white/5 hover:border-white/15"}`}>
                    <div className="flex items-center justify-between gap-2 mb-1">
                      <div className="flex items-center gap-2"
                        onMouseDown={(e) => { if ((e.target as HTMLElement).tagName !== "BUTTON") { setIsDraggingSelect(true); handleToggleSelectRow(idx, sub.id, e.shiftKey); } }}>
                        <input type="checkbox" checked={isSelected} onChange={() => {}} className="cursor-pointer" />
                        <button onClick={() => seekVideoTo(srtTimeToSec(sub.start))}
                          className="text-xs text-indigo-300 hover:underline font-mono">#{idx + 1} | {sub.start} → {sub.end}</button>
                      </div>
                      <div className="flex items-center gap-1">
                        <button disabled={isTranslatingSubset} onClick={() => { setSelectedIds([sub.id]); setSubsetProgress(null); setSubsetLogs([]); setShowQuickTransModal(true); }}
                          className="px-2 py-0.5 rounded-lg bg-white/5 hover:bg-indigo-600 text-[11px] text-slate-300 transition">แปลท่อนนี้</button>
                        <button onClick={() => handleDeleteSub(sub.id)} className="p-1 rounded-lg bg-white/5 hover:bg-rose-600 text-slate-400 hover:text-white transition" title="ลบท่อนนี้"><Trash2 className="w-3.5 h-3.5" /></button>
                      </div>
                    </div>
                    <div className="text-xs text-slate-400 mb-1 select-text">{sub.original}</div>
                    <textarea rows={2} value={sub.translated}
                      onChange={(e) => setSubtitles((prev) => prev.map((s) => s.id === sub.id ? { ...s, translated: e.target.value } : s))}
                      className="w-full border border-white/10 rounded-lg p-2 text-sm select-text focus:border-indigo-400 outline-none" />
                  </div>
                );
              })}
            </div>
          </div>
        </main>
      )}

      {showUpdateModal && (
        <div className="fixed inset-0 bg-black/80 backdrop-blur-sm flex items-center justify-center p-4 z-50">
          <div className="bg-slate-900/95 border border-indigo-400/30 rounded-3xl w-full max-w-md p-6 space-y-4 shadow-2xl">
            <h3 className="text-lg font-bold flex items-center gap-2">
              <RefreshCw className="w-5 h-5 text-indigo-400 animate-spin" />
              กำลังอัปเดต SubStudio v{updateTargetVer}
            </h3>
            <div className="space-y-2">
              <div className="flex justify-between text-xs text-indigo-200">
                <span>{updateStatusLabel}</span>
                <span className="font-bold text-emerald-400">{(updateProgress?.percent ?? 0).toFixed(1)}%</span>
              </div>
              <div className="w-full h-3 bg-slate-950 rounded-full overflow-hidden border border-white/10">
                <div
                  className="h-full bg-gradient-to-r from-indigo-500 via-violet-500 to-emerald-400 transition-all duration-200"
                  style={{ width: `${Math.min(100, updateProgress?.percent ?? 0)}%` }}
                />
              </div>
              {updateProgress && updateProgress.total > 0 && updateProgress.status === "downloading" && (
                <div className="text-right text-[11px] text-slate-400 font-mono">
                  {(updateProgress.downloaded / 1048576).toFixed(1)} MB / {(updateProgress.total / 1048576).toFixed(1)} MB
                </div>
              )}
            </div>
            <p className="text-xs text-slate-400">กรุณาอย่าปิดโปรแกรม ระบบจะติดตั้งและรีสตาร์ตเข้าเวอร์ชันใหม่ให้อัตโนมัติครับ</p>
          </div>
        </div>
      )}

      {showQuickTransModal && (
        <div className="fixed inset-0 bg-black/75 backdrop-blur-sm flex items-center justify-center p-4 z-50">
          <div className="bg-slate-900/95 border border-white/15 rounded-3xl w-full max-w-xl p-6 space-y-4 shadow-2xl">
            <div className="flex justify-between border-b border-white/10 pb-3">
              <h3 className="font-bold flex items-center gap-2"><Languages className="w-5 h-5 text-indigo-400" /> แปลเฉพาะประโยคที่เลือก ({selectedIds.length} ท่อน)</h3>
              <button disabled={isTranslatingSubset} onClick={() => setShowQuickTransModal(false)}>✕</button>
            </div>
            {!isTranslatingSubset ? (
              <>
                <div className="grid grid-cols-3 gap-2">
                  {[{ id: "normal", label: "แปลปกติ (ฟรี)" }, { id: "local_gguf", label: "โมเดลในเครื่อง (.gguf)" }, { id: "api", label: "Local / Cloud API" }].map((o) => (
                    <button key={o.id} onClick={() => setPreset({ ...preset, engine_type: o.id as any })}
                      className={`py-2 rounded-xl text-xs border transition ${preset.engine_type === o.id ? "bg-indigo-600 border-indigo-400" : "bg-white/5 border-white/10"}`}>{o.label}</button>
                  ))}
                </div>
                {preset.engine_type === "api" && (
                  <div className="grid grid-cols-3 gap-2 text-xs">
                    <input value={preset.api_url} onChange={(e) => setPreset({ ...preset, api_url: e.target.value })} placeholder="API URL" className="border border-white/10 rounded-lg px-2.5 py-2" />
                    <input value={preset.api_model} onChange={(e) => setPreset({ ...preset, api_model: e.target.value })} placeholder="Model" className="border border-white/10 rounded-lg px-2.5 py-2" />
                    <input type="password" value={preset.api_key} onChange={(e) => setPreset({ ...preset, api_key: e.target.value })} placeholder="API Key" className="border border-white/10 rounded-lg px-2.5 py-2" />
                  </div>
                )}
                {preset.engine_type === "local_gguf" && (
                  <div className="flex gap-2 text-xs">
                    <input readOnly value={preset.model_path} placeholder="เลือกไฟล์ .gguf..." className="flex-1 border border-white/10 rounded-lg px-2.5 py-2" />
                    <button onClick={handleSelectModelFile} className="px-3 py-2 bg-white/10 hover:bg-white/15 rounded-lg">เลือกไฟล์</button>
                  </div>
                )}
                {preset.engine_type !== "normal" && (
                  <div className="flex items-center justify-between gap-4 bg-slate-950/60 px-3.5 py-2.5 rounded-xl border border-white/10 text-xs">
                    <label className="flex items-center gap-2 cursor-pointer">
                      <input type="checkbox" checked={preset.enable_thinking} onChange={(e) => setPreset({ ...preset, enable_thinking: e.target.checked })} className="accent-indigo-500 w-4 h-4" />
                      <span className="font-medium text-indigo-200">🧠 Enable Thinking (คิดก่อนแปลแบบ LM Studio)</span>
                    </label>
                    <label className="flex items-center gap-2">
                      <span className="text-slate-400">Temp:</span>
                      <input type="number" step="0.05" min="0" max="2" value={preset.temperature} onChange={(e) => setPreset({ ...preset, temperature: Number(e.target.value) })} className="w-16 border border-white/10 rounded-lg px-2 py-1 text-center" />
                    </label>
                  </div>
                )}
                <textarea rows={2} value={preset.system_prompt} onChange={(e) => setPreset({ ...preset, system_prompt: e.target.value })} className="w-full border border-white/10 rounded-xl p-2.5 text-xs" placeholder="System Prompt..." />
                <div className="flex justify-end gap-2">
                  <button onClick={() => setShowQuickTransModal(false)} className="px-4 py-2 rounded-xl bg-white/5 hover:bg-white/10 text-xs">ยกเลิก</button>
                  <button onClick={() => handleTranslateSelected(selectedIds)} className="px-5 py-2 rounded-xl bg-gradient-to-r from-indigo-600 to-violet-600 hover:brightness-110 font-semibold text-xs">
                    เริ่มแปล {selectedIds.length} ท่อนนี้
                  </button>
                </div>
              </>
            ) : (
              <div className="space-y-4">
                <div className="grid grid-cols-3 gap-2">
                  {subsetSteps.map((st, idx) => (
                    <div key={idx} className={`flex flex-col items-center p-2.5 rounded-2xl border text-center ${st.done ? "bg-emerald-500/15 border-emerald-400/40 text-emerald-300" : st.active ? "bg-indigo-500/20 border-indigo-400 text-indigo-200 animate-pulse" : "bg-white/5 border-white/5 text-slate-500"}`}>
                      <span className="text-xl mb-0.5">{st.icon}</span><span className="text-[11px] font-semibold">{st.label}</span>
                    </div>
                  ))}
                </div>
                <div className="flex items-center justify-between text-xs">
                  <span className="text-indigo-300 font-medium">{subsetProgress?.stage || "กำลังเตรียมแปล..."}</span>
                  <span className="font-bold text-emerald-400">{subPct.toFixed(0)}% ({subsetProgress?.current ?? 0}/{subsetProgress?.total ?? selectedIds.length})</span>
                </div>
                <div className="w-full h-2.5 bg-slate-950 rounded-full overflow-hidden border border-white/10">
                  <div className="h-full bg-gradient-to-r from-indigo-500 to-fuchsia-500 transition-all duration-300" style={{ width: `${Math.min(100, subPct)}%` }} />
                </div>
                <div className="h-36 overflow-y-auto bg-slate-950/90 border border-white/10 rounded-xl p-2.5 font-mono text-[11px] text-slate-300 space-y-1">
                  {subsetLogs.length === 0 ? <div className="text-slate-500">กำลังเชื่อมต่อโมเดล...</div> : subsetLogs.map((l, i) => <div key={i} className="break-words">{l}</div>)}
                  <div ref={subLogEndRef} />
                </div>
                <div className="flex justify-end">
                  <button onClick={handleCancelPipeline} className="px-4 py-1.5 rounded-xl bg-rose-600 hover:bg-rose-500 text-xs font-semibold">✕ ยกเลิก</button>
                </div>
              </div>
            )}
          </div>
        </div>
      )}

      {showEngineModal && (
        <div className="fixed inset-0 bg-black/75 backdrop-blur-sm flex items-center justify-center p-4 z-50">
          <div className="bg-slate-900/95 border border-white/15 rounded-3xl w-full max-w-lg p-6 space-y-4 shadow-2xl">
            <div className="flex justify-between border-b border-white/10 pb-3">
              <h3 className="text-lg font-bold flex items-center gap-2"><Wrench className="w-5 h-5 text-indigo-400" /> ติดตั้งเครื่องมืออัตโนมัติในแอป</h3>
              <button onClick={() => setShowEngineModal(false)}>✕</button>
            </div>
            {[
              { id: "ffmpeg", name: "FFmpeg (Export วิดีโอ GPU/CPU)", ok: engines.ffmpeg },
              { id: "whisper", name: "Faster-Whisper-XXL (ถอดเสียง large-v3)", ok: engines.whisper },
              { id: "llama", name: "llama-server (รันโมเดล .gguf บน GPU)", ok: engines.llama },
            ].map((item) => (
              <div key={item.id} className="flex items-center justify-between p-3 rounded-2xl bg-slate-950/70 border border-white/10">
                <div>
                  <div className="font-medium text-sm">{item.name}</div>
                  <div className={`text-xs ${item.ok ? "text-emerald-400" : "text-amber-400"}`}>{item.ok ? "ติดตั้งพร้อมใช้งานแล้ว" : "ยังไม่ได้ติดตั้ง"}</div>
                </div>
                <button disabled={!!installingEngine} onClick={() => handleInstallEngine(item.id)} className="px-3 py-1.5 rounded-xl bg-indigo-600 hover:bg-indigo-500 disabled:opacity-40 text-xs font-semibold">
                  {installingEngine === item.id ? "กำลังติดตั้ง..." : item.ok ? "โหลดใหม่" : "ติดตั้งอัตโนมัติ"}
                </button>
              </div>
            ))}
            {dlProgress && (
              <div className="p-3 rounded-2xl bg-slate-950 border border-indigo-500/40 space-y-1.5">
                <div className="flex justify-between text-xs">
                  <span>{dlProgress.status === "extracting" ? "กำลังแตกไฟล์..." : `กำลังดาวน์โหลด (${dlProgress.target})`}</span>
                  <span>{dlProgress.percent.toFixed(1)}% ({(dlProgress.downloaded / 1048576).toFixed(1)} MB)</span>
                </div>
                <div className="w-full h-2 bg-slate-800 rounded-full overflow-hidden"><div className="h-full bg-indigo-500 transition-all" style={{ width: `${Math.min(100, dlProgress.percent)}%` }} /></div>
              </div>
            )}
          </div>
        </div>
      )}

      {showConfigModal && (
        <div className="fixed inset-0 bg-black/75 backdrop-blur-sm flex items-center justify-center p-4 z-50">
          <div className="bg-slate-900/95 border border-white/15 rounded-3xl w-full max-w-3xl max-h-[90vh] overflow-y-auto p-6 space-y-4 shadow-2xl">
            <div className="flex justify-between border-b border-white/10 pb-3">
              <h3 className="text-lg font-bold flex items-center gap-2"><Sliders className="w-5 h-5 text-indigo-400" /> ตั้งค่าถอดซับ & โมเดล (LM Studio Style)</h3>
              <button onClick={() => setShowConfigModal(false)}>✕</button>
            </div>

            <div className="bg-slate-950/60 p-3.5 rounded-2xl border border-white/10 space-y-3 text-xs">
              <div className="flex items-center justify-between gap-3">
                <label className="flex items-center gap-2">
                  <span className="text-slate-400 font-semibold">ภาษาต้นฉบับ:</span>
                  <select value={sourceLang} onChange={(e) => setSourceLang(e.target.value)} className="border border-white/10 rounded-lg px-2.5 py-1.5 text-sm">
                    <option value="en">อังกฤษ → ไทย</option><option value="zh">จีน → ไทย</option>
                    <option value="ja">ญี่ปุ่น → ไทย</option><option value="ko">เกาหลี → ไทย</option>
                  </select>
                </label>
                <div className="flex items-center gap-2">
                  <button onClick={() => setWhisperParams(DEFAULT_WHISPER_PARAMS)} className="px-2.5 py-1 rounded-lg bg-white/5 hover:bg-white/10 border border-white/10 text-slate-300 transition">รีเซ็ตค่าเริ่มต้น</button>
                  <button onClick={() => setShowWhisperHelp(!showWhisperHelp)} className="px-2.5 py-1 rounded-lg bg-indigo-500/15 hover:bg-indigo-500/25 border border-indigo-400/30 text-indigo-300 font-semibold transition">
                    {showWhisperHelp ? "ซ่อน HELP" : "📖 HELP"}
                  </button>
                </div>
              </div>
              <div className="space-y-1">
                <div className="text-[11px] font-bold tracking-wider text-slate-400 uppercase">PARAMETERS (Purfview Faster Whisper XXL)</div>
                <input
                  value={whisperParams}
                  onChange={(e) => setWhisperParams(e.target.value)}
                  placeholder="--device cuda --compute_type int8 --beam_size 5 ..."
                  className="w-full border border-white/15 rounded-xl px-3 py-2 font-mono text-xs text-slate-100 focus:border-indigo-400 outline-none"
                />
              </div>
              {showWhisperHelp && (
                <div className="space-y-1">
                  <div className="text-[11px] font-bold tracking-wider text-slate-400 uppercase">HELP</div>
                  <pre className="h-44 overflow-y-auto bg-slate-950 border border-white/10 rounded-xl p-3 font-mono text-[11px] text-slate-300 whitespace-pre-wrap select-text leading-relaxed">
                    {WHISPER_HELP_TEXT}
                  </pre>
                </div>
              )}
            </div>

            {translateEnabled && (
              <div className="space-y-3">
                <div className="flex gap-2">
                  <select onChange={(e) => { const f = savedPresets.find((p) => p.preset_name === e.target.value); if (f) setPreset({ ...DEFAULT_PRESET, ...f }); }} className="flex-1 border border-white/10 rounded-xl px-3 py-2 text-sm">
                    <option value="">-- โหลดพรีเซ็ต --</option>
                    {savedPresets.map((p) => <option key={p.preset_name} value={p.preset_name}>{p.preset_name}</option>)}
                  </select>
                  <input value={preset.preset_name} onChange={(e) => setPreset({ ...preset, preset_name: e.target.value })} className="border border-white/10 rounded-xl px-3 py-2 text-sm w-44" />
                  <button onClick={handleSavePreset} className="px-3 py-2 rounded-xl bg-indigo-600 text-sm flex items-center gap-1"><Save className="w-4 h-4" /> เซฟ</button>
                </div>
                <div className="grid grid-cols-3 gap-2">
                  {[{ id: "normal", label: "แปลปกติ (ฟรี)" }, { id: "local_gguf", label: "โมเดลในเครื่อง (.gguf)" }, { id: "api", label: "Local / Cloud API" }].map((o) => (
                    <button key={o.id} onClick={() => setPreset({ ...preset, engine_type: o.id as any })}
                      className={`py-2 rounded-xl text-sm border transition ${preset.engine_type === o.id ? "bg-indigo-600 border-indigo-400" : "bg-white/5 border-white/10"}`}>{o.label}</button>
                  ))}
                </div>
                {preset.engine_type !== "normal" && (
                  <div className="flex items-center justify-between gap-4 bg-indigo-950/35 px-4 py-2.5 rounded-2xl border border-indigo-400/25 text-xs">
                    <label className="flex items-center gap-2 cursor-pointer">
                      <input type="checkbox" checked={preset.enable_thinking} onChange={(e) => setPreset({ ...preset, enable_thinking: e.target.checked })} className="accent-indigo-500 w-4 h-4" />
                      <span className="font-semibold text-indigo-200">🧠 Enable Thinking (เปิด/ปิดโหมดคิดก่อนตอบแบบ LM Studio)</span>
                    </label>
                    <label className="flex items-center gap-2">
                      <span className="text-slate-300 font-medium">Temperature:</span>
                      <input type="number" step="0.05" min="0" max="2" value={preset.temperature} onChange={(e) => setPreset({ ...preset, temperature: Number(e.target.value) })} className="w-20 border border-indigo-400/30 rounded-lg px-2 py-1 text-center font-mono" />
                    </label>
                  </div>
                )}
                {preset.engine_type === "local_gguf" && (
                  <div className="bg-slate-950/60 p-3.5 rounded-2xl border border-white/10 space-y-3">
                    {localModels.length > 0 && (
                      <select value={preset.model_path} onChange={(e) => setPreset({ ...preset, model_path: e.target.value })} className="w-full border border-white/10 rounded-lg px-3 py-1.5 text-sm">
                        <option value="">-- เลือกโมเดลที่ดาวน์โหลดไว้ในแอป --</option>
                        {localModels.map((m) => <option key={m} value={m}>{m.split(/[\\/]/).pop()}</option>)}
                      </select>
                    )}
                    <div className="flex gap-2">
                      <input readOnly value={preset.model_path} placeholder="หรือเลือกไฟล์ .gguf จากในเครื่อง..." className="flex-1 border border-white/10 rounded-lg px-3 py-1.5 text-sm" />
                      <button onClick={handleSelectModelFile} className="px-3 py-1.5 bg-white/10 hover:bg-white/15 rounded-lg text-sm flex items-center gap-1"><FolderOpen className="w-4 h-4" /> เลือกไฟล์</button>
                    </div>
                    <div className="flex gap-2">
                      <input value={modelUrlInput} onChange={(e) => setModelUrlInput(e.target.value)} placeholder="วางลิงก์ .gguf จาก Hugging Face (แปลง /blob/ อัตโนมัติ)..." className="flex-1 border border-white/10 rounded-lg px-3 py-1.5 text-sm" />
                      <button disabled={!!installingEngine} onClick={handleDownloadModelUrl} className="px-3 py-1.5 bg-emerald-600 hover:bg-emerald-500 disabled:opacity-40 rounded-lg text-sm flex items-center gap-1">
                        <CloudDownload className="w-4 h-4" />{installingEngine === "model" ? "กำลังโหลด..." : "โหลดลิงก์"}
                      </button>
                    </div>
                    <button onClick={() => setShowAdvancedLlm(!showAdvancedLlm)} className="text-xs text-indigo-400 hover:underline">
                      {showAdvancedLlm ? "▼ ซ่อนตั้งค่าขั้นสูง (LM Studio Parameters)" : "▶ เปิดตั้งค่าขั้นสูง (LM Studio Parameters)"}
                    </button>
                    {showAdvancedLlm && (
                      <div className="grid grid-cols-4 gap-2 text-xs pt-1">
                        <label className="space-y-1"><span className="text-slate-400">GPU Layers</span><input type="number" value={preset.gpu_layers} onChange={(e) => setPreset({ ...preset, gpu_layers: Number(e.target.value) })} className="w-full border border-white/10 rounded-lg px-2 py-1.5" /></label>
                        <label className="space-y-1"><span className="text-slate-400">Context</span><input type="number" value={preset.context_length} onChange={(e) => setPreset({ ...preset, context_length: Number(e.target.value) })} className="w-full border border-white/10 rounded-lg px-2 py-1.5" /></label>
                        <label className="space-y-1"><span className="text-slate-400">Batch Size</span><input type="number" value={preset.batch_size} onChange={(e) => setPreset({ ...preset, batch_size: Number(e.target.value) })} className="w-full border border-white/10 rounded-lg px-2 py-1.5" /></label>
                        <label className="space-y-1"><span className="text-slate-400">CPU Threads</span><input type="number" value={preset.cpu_threads} onChange={(e) => setPreset({ ...preset, cpu_threads: Number(e.target.value) })} className="w-full border border-white/10 rounded-lg px-2 py-1.5" /></label>
                        <label className="space-y-1"><span className="text-slate-400">Top-P</span><input type="number" step="0.05" value={preset.top_p} onChange={(e) => setPreset({ ...preset, top_p: Number(e.target.value) })} className="w-full border border-white/10 rounded-lg px-2 py-1.5" /></label>
                        <label className="space-y-1"><span className="text-slate-400">Top-K</span><input type="number" value={preset.top_k} onChange={(e) => setPreset({ ...preset, top_k: Number(e.target.value) })} className="w-full border border-white/10 rounded-lg px-2 py-1.5" /></label>
                        <label className="space-y-1"><span className="text-slate-400">Min-P</span><input type="number" step="0.01" value={preset.min_p} onChange={(e) => setPreset({ ...preset, min_p: Number(e.target.value) })} className="w-full border border-white/10 rounded-lg px-2 py-1.5" /></label>
                        <label className="space-y-1"><span className="text-slate-400">Repeat Penalty</span><input type="number" step="0.05" value={preset.repeat_penalty} onChange={(e) => setPreset({ ...preset, repeat_penalty: Number(e.target.value) })} className="w-full border border-white/10 rounded-lg px-2 py-1.5" /></label>
                        <label className="space-y-1"><span className="text-slate-400">KV Cache</span>
                          <select value={preset.kv_cache_type} onChange={(e) => setPreset({ ...preset, kv_cache_type: e.target.value })} className="w-full border border-white/10 rounded-lg px-2 py-1.5">
                            <option value="f16">f16</option><option value="q8_0">q8_0</option><option value="q4_0">q4_0</option>
                          </select>
                        </label>
                        <label className="col-span-3 flex items-center gap-2 pt-4"><input type="checkbox" checked={preset.flash_attention} onChange={(e) => setPreset({ ...preset, flash_attention: e.target.checked })} /> เปิด Flash Attention / KV Quant</label>
                      </div>
                    )}
                  </div>
                )}
                {preset.engine_type === "api" && (
                  <div className="grid grid-cols-3 gap-2 text-sm">
                    <input value={preset.api_url} onChange={(e) => setPreset({ ...preset, api_url: e.target.value })} placeholder="API URL" className="border border-white/10 rounded-xl px-3 py-2" />
                    <input value={preset.api_model} onChange={(e) => setPreset({ ...preset, api_model: e.target.value })} placeholder="Model" className="border border-white/10 rounded-xl px-3 py-2" />
                    <input type="password" value={preset.api_key} onChange={(e) => setPreset({ ...preset, api_key: e.target.value })} placeholder="API Key" className="border border-white/10 rounded-xl px-3 py-2" />
                  </div>
                )}
                <textarea rows={3} value={preset.system_prompt} onChange={(e) => setPreset({ ...preset, system_prompt: e.target.value })} className="w-full border border-white/10 rounded-xl p-2.5 text-sm" placeholder="System Prompt..." />
              </div>
            )}
            <div className="flex justify-end gap-2">
              <button onClick={() => setShowConfigModal(false)} className="px-4 py-2 rounded-xl bg-white/5 hover:bg-white/10 text-sm">ยกเลิก</button>
              <button onClick={handleStartPipeline} className="px-6 py-2 rounded-xl bg-gradient-to-r from-indigo-600 to-violet-600 hover:brightness-110 font-semibold text-sm">ตกลง เริ่มทำงานทันที</button>
            </div>
          </div>
        </div>
      )}

      {showExportModal && (
        <div className="fixed inset-0 bg-black/75 backdrop-blur-sm flex items-center justify-center p-4 z-50">
          <div className="bg-slate-900/95 border border-white/15 rounded-3xl w-full max-w-md p-6 space-y-4 shadow-2xl">
            <h3 className="text-lg font-bold flex items-center gap-2"><Download className="w-5 h-5 text-emerald-400" /> Export วิดีโอพร้อมซับ</h3>
            <div className="grid grid-cols-2 gap-2">
              <button disabled={isExporting} onClick={() => setUseGpuExport(true)} className={`py-2 rounded-xl text-sm border flex items-center justify-center gap-1 ${useGpuExport ? "bg-emerald-600 border-emerald-400" : "bg-white/5 border-white/10"}`}><Zap className="w-4 h-4" /> GPU</button>
              <button disabled={isExporting} onClick={() => setUseGpuExport(false)} className={`py-2 rounded-xl text-sm border flex items-center justify-center gap-1 ${!useGpuExport ? "bg-emerald-600 border-emerald-400" : "bg-white/5 border-white/10"}`}><Cpu className="w-4 h-4" /> CPU</button>
            </div>
            <select disabled={isExporting} value={encoderPreset} onChange={(e) => setEncoderPreset(e.target.value)} className="w-full border border-white/10 rounded-xl px-3 py-2 text-sm">
              <option value="ultrafast">Ultrafast</option><option value="fast">Fast (แนะนำ)</option>
              <option value="medium">Medium</option><option value="slow">Slow</option>
            </select>
            {exportProgress && (
              <div className="p-3 rounded-2xl bg-slate-950 border border-emerald-500/40 space-y-1.5">
                <div className="flex justify-between text-xs text-emerald-300">
                  <span>{exportProgress.status} ({exportProgress.speed})</span>
                  <span className="font-bold">{exportProgress.percent.toFixed(1)}%</span>
                </div>
                <div className="w-full h-2.5 bg-slate-800 rounded-full overflow-hidden"><div className="h-full bg-gradient-to-r from-emerald-500 to-teal-400 transition-all duration-300" style={{ width: `${Math.min(100, exportProgress.percent)}%` }} /></div>
              </div>
            )}
            {exportStatus && !exportProgress && <p className="text-sm text-amber-400">{exportStatus}</p>}
            <div className="flex justify-end gap-2">
              <button disabled={isExporting} onClick={() => setShowExportModal(false)} className="px-4 py-2 rounded-xl bg-white/5 hover:bg-white/10 text-sm disabled:opacity-40">ปิด</button>
              <button disabled={isExporting} onClick={handleExportVideo} className="px-5 py-2 rounded-xl bg-gradient-to-r from-emerald-500 to-teal-500 text-slate-950 font-bold text-sm disabled:opacity-40">
                {isExporting ? "กำลัง Export..." : "เริ่ม Export"}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
