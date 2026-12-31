import { useEffect, useMemo, useState } from "react";
import { FileDown } from "lucide-react";

export const BYTES_PER_MB = 1024 * 1024;
export const MIN_TARGET_SIZE_MB = 0.1;
const TARGET_SIZE_SAFETY_FACTOR = 0.92;
const KBITS_PER_MB = (BYTES_PER_MB * 8) / 1000;

export function formatMbValue(mb: number): string {
  if (!Number.isFinite(mb) || mb <= 0) return "0";
  if (mb < 1) return mb.toFixed(2);
  if (Math.abs(mb - Math.round(mb)) < 0.005) return String(Math.round(mb));
  if (Math.abs(mb * 10 - Math.round(mb * 10)) < 0.05) return mb.toFixed(1);
  return mb.toFixed(2);
}

export function minFeasibleTargetMb(durationSecs: number, hasAudio: boolean): number {
  const dur = Math.max(1, durationSecs);
  const minTotalKbps = hasAudio ? 96 : 64;
  const rawMb = (minTotalKbps * dur) / (KBITS_PER_MB * TARGET_SIZE_SAFETY_FACTOR);
  const roundedUp = Math.ceil(rawMb * 10) / 10;
  return Math.max(MIN_TARGET_SIZE_MB, roundedUp);
}

export interface TargetSizeValidation {
  value: number | null;
  error: string | null;
  originalMb: number;
  minMb: number;
}

export function validateTargetSizeInput(
  raw: string,
  originalBytes: number,
  durationSecs: number,
  hasAudio: boolean,
  allowEmpty = false
): TargetSizeValidation {
  const originalMb = originalBytes > 0 ? originalBytes / BYTES_PER_MB : 0;
  const minMb = minFeasibleTargetMb(durationSecs, hasAudio);
  const trimmed = raw.trim().replace(",", ".");

  if (!trimmed) {
    return {
      value: null,
      error: allowEmpty ? null : "Enter a target size in MB.",
      originalMb,
      minMb,
    };
  }

  const parsed = Number(trimmed);
  if (!Number.isFinite(parsed) || parsed <= 0) {
    return {
      value: null,
      error: "Enter a positive number in MB.",
      originalMb,
      minMb,
    };
  }

  if (parsed < MIN_TARGET_SIZE_MB) {
    return {
      value: null,
      error: `Minimum target size is ${MIN_TARGET_SIZE_MB.toFixed(1)} MB.`,
      originalMb,
      minMb,
    };
  }

  if (originalBytes > 0) {
    const targetBytes = Math.round(parsed * BYTES_PER_MB);
    if (targetBytes >= originalBytes) {
      let targetLabel = formatMbValue(parsed);
      let origLabel = formatMbValue(originalMb);
      if (targetLabel === origLabel) {
        targetLabel = parsed.toFixed(2);
        origLabel = originalMb.toFixed(2);
      }
      return {
        value: null,
        error: `Must be smaller than original (${origLabel} MB).`,
        originalMb,
        minMb,
      };
    }

    if (minMb < originalMb && parsed < minMb) {
      return {
        value: null,
        error: `Too small for clip length (min ~${formatMbValue(minMb)} MB).`,
        originalMb,
        minMb,
      };
    }
  }

  return {
    value: parsed,
    error: null,
    originalMb,
    minMb,
  };
}

function defaultTargetString(originalBytes: number, durationSecs: number, hasAudio: boolean): string {
  if (originalBytes <= 0) return "";
  const originalMb = originalBytes / BYTES_PER_MB;
  const minMb = minFeasibleTargetMb(durationSecs, hasAudio);
  if (originalBytes <= Math.round(MIN_TARGET_SIZE_MB * BYTES_PER_MB) || originalMb <= minMb) {
    return "";
  }
  if (originalMb > 10.5 && 10 >= minMb) {
    return "10";
  }
  const maxStep = Math.floor(originalMb * 10) / 10;
  const half = Math.max(minMb, Math.round((originalMb * 0.5) * 10) / 10);
  const candidate = Math.min(half, Math.max(minMb, Number((maxStep - 0.1).toFixed(1))));
  if (Math.round(candidate * BYTES_PER_MB) >= originalBytes) {
    return "";
  }
  return formatMbValue(candidate);
}

interface CompressSizeControlProps {
  clipId: string;
  originalBytes: number;
  durationMs: number;
  hasAudio: boolean;
  disabled?: boolean;
  onCompress: (targetMb: number) => Promise<unknown>;
}

const PRESET_CANDIDATES = [5, 10, 25, 50, 100];

export function CompressSizeControl({
  clipId,
  originalBytes,
  durationMs,
  hasAudio,
  disabled = false,
  onCompress,
}: CompressSizeControlProps) {
  const durationSecs = Math.max(0.5, durationMs / 1000);
  const [inputValue, setInputValue] = useState(() =>
    defaultTargetString(originalBytes, durationSecs, hasAudio)
  );

  useEffect(() => {
    setInputValue(defaultTargetString(originalBytes, durationSecs, hasAudio));
  }, [clipId, originalBytes, durationSecs, hasAudio]);

  const validation = useMemo(
    () => validateTargetSizeInput(inputValue, originalBytes, durationSecs, hasAudio, false),
    [inputValue, originalBytes, durationSecs, hasAudio]
  );

  const presets = useMemo(() => {
    if (originalBytes <= 0) return [];
    const list = PRESET_CANDIDATES.filter(
      (mb) => mb >= validation.minMb && Math.round(mb * BYTES_PER_MB) < originalBytes
    );
    if (list.length > 0) return list.slice(0, 3);
    const half = Math.round(validation.originalMb * 5) / 10;
    if (half >= validation.minMb && Math.round(half * BYTES_PER_MB) < originalBytes) {
      return [half];
    }
    return [];
  }, [originalBytes, validation.minMb, validation.originalMb]);

  const tooSmallToCompress =
    originalBytes > 0 &&
    (originalBytes <= Math.round(MIN_TARGET_SIZE_MB * BYTES_PER_MB) ||
      validation.originalMb <= validation.minMb);

  const canSubmit = !disabled && !tooSmallToCompress && validation.value !== null && !validation.error;

  const submit = () => {
    if (!canSubmit || validation.value === null) return;
    void onCompress(validation.value);
  };

  const reductionPct =
    validation.value !== null && validation.originalMb > 0
      ? Math.max(1, Math.round((1 - validation.value / validation.originalMb) * 100))
      : null;

  return (
    <div className="compress-box">
      <div className="compress-box-header">
        <span>Compress to size</span>
        {originalBytes > 0 && (
          <span className="tnum">Max {formatMbValue(validation.originalMb)} MB</span>
        )}
      </div>

      <div className="compress-input-row">
        <div
          className={`input-unit-wrap ${
            inputValue.trim() && validation.error ? "has-error" : ""
          }`}
        >
          <input
            className="input input-sm"
            type="text"
            inputMode="decimal"
            value={inputValue}
            disabled={disabled || tooSmallToCompress}
            onChange={(e) => setInputValue(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                submit();
              }
            }}
            placeholder={
              originalBytes > 0 ? `< ${formatMbValue(validation.originalMb)}` : "MB"
            }
            aria-label="Target file size in MB"
          />
          <span className="input-unit">MB</span>
        </div>

        <button
          type="button"
          className="btn btn-sm"
          disabled={!canSubmit}
          onClick={submit}
          title={
            validation.value !== null
              ? `Compress under ${formatMbValue(validation.value)} MB`
              : "Enter a valid target size in MB"
          }
        >
          <FileDown size={13} />
          {disabled ? "..." : "Compress"}
        </button>
      </div>

      {presets.length > 0 && (
        <div className="compress-presets">
          {presets.map((mb) => {
            const label = formatMbValue(mb);
            const active = validation.value !== null && Math.abs(validation.value - mb) < 0.001;
            return (
              <button
                key={mb}
                type="button"
                className={`compress-preset-chip ${active ? "active" : ""}`}
                disabled={disabled}
                onClick={() => setInputValue(label)}
              >
                {label} MB
              </button>
            );
          })}
        </div>
      )}

      {tooSmallToCompress ? (
        <div className="field-hint">Clip is already near minimum size.</div>
      ) : inputValue.trim() && validation.error ? (
        <div className="field-error">{validation.error}</div>
      ) : validation.value !== null && reductionPct !== null ? (
        <div className="field-hint">
          {formatMbValue(validation.originalMb)} MB → ≤ {formatMbValue(validation.value)} MB (−
          {reductionPct}%)
        </div>
      ) : null}
    </div>
  );
}
