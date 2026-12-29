import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { AlertTriangle, CheckCircle2, Circle, Square } from "lucide-react";
import type { ToastPayload } from "../types";

function playChime(kind: ToastPayload["kind"], volume: number) {
  if (volume <= 0) return;
  try {
    const AudioCtx = window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
    const ctx = new AudioCtx();
    const now = ctx.currentTime;

    const notes =
      kind === "rec_start"
        ? [523.25, 659.25]
        : kind === "rec_stop"
          ? [659.25, 523.25]
          : [587.33, 880.0];

    notes.forEach((freq, idx) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sine";
      osc.frequency.setValueAtTime(freq, now + idx * 0.08);
      gain.gain.setValueAtTime(0.0001, now + idx * 0.08);
      gain.gain.exponentialRampToValueAtTime(Math.min(0.22, volume * 0.2), now + idx * 0.08 + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + idx * 0.08 + 0.22);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(now + idx * 0.08);
      osc.stop(now + idx * 0.08 + 0.24);
    });
    setTimeout(() => ctx.close().catch(() => {}), 600);
  } catch {
    // Ignore audio errors inside toast webview
  }
}

export default function ToastApp() {
  const [payload, setPayload] = useState<ToastPayload | null>(null);
  const [visible, setVisible] = useState(false);
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    const unlistenPromise = listen<ToastPayload>("toast:show", (event) => {
      const data = event.payload;
      setPayload(data);
      setVisible(true);
      if (data.playSound && data.kind !== "error") {
        playChime(data.kind, data.soundVolume);
      }
      if (timerRef.current) window.clearTimeout(timerRef.current);
      timerRef.current = window.setTimeout(() => {
        setVisible(false);
      }, Math.max(1200, data.durationMs));
    });

    return () => {
      if (timerRef.current) window.clearTimeout(timerRef.current);
      unlistenPromise.then((fn) => fn());
    };
  }, []);

  if (!payload) return null;

  const icon =
    payload.kind === "rec_start" ? (
      <Circle size={18} fill="currentColor" />
    ) : payload.kind === "rec_stop" ? (
      <Square size={16} fill="currentColor" />
    ) : payload.kind === "error" ? (
      <AlertTriangle size={18} />
    ) : (
      <CheckCircle2 size={20} />
    );

  return (
    <div className="corner-toast-wrap">
      <div className={`corner-toast kind-${payload.kind} ${visible ? "visible" : ""}`}>
        <div className="corner-toast-icon">{icon}</div>
        <div className="corner-toast-text">
          <div className="corner-toast-title">{payload.title}</div>
          <div className="corner-toast-sub">{payload.subtitle}</div>
        </div>
      </div>
    </div>
  );
}
