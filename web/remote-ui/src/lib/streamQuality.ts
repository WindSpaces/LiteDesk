import type {
  ConnectionProfile,
  FpsPreset,
  QualityMode,
  QualityPreset,
  StreamSettings,
} from "../types/protocol";

export interface QualityPresetMeta {
  id: QualityPreset;
  label: string;
  outcomeTitle: string;
  desc: string;
  scale: number;
  bitrateAt60Kbps: number;
}

export const QUALITY_PRESETS: QualityPresetMeta[] = [
  {
    id: "ultra",
    label: "原画",
    outcomeTitle: "原画（细节完整）",
    desc: "适合高分屏精细文字与设计",
    scale: 1.0,
    bitrateAt60Kbps: 8000,
  },
  {
    id: "hd",
    label: "清晰",
    outcomeTitle: "清晰（日常均衡）",
    desc: "兼顾清晰度与跟手响应",
    scale: 0.85,
    bitrateAt60Kbps: 4400,
  },
  {
    id: "sd",
    label: "普通",
    outcomeTitle: "普通（节省带宽）",
    desc: "适合一般外网或办公远程",
    scale: 0.65,
    bitrateAt60Kbps: 2200,
  },
  {
    id: "smooth",
    label: "流畅",
    outcomeTitle: "流畅（弱网优先）",
    desc: "优先保证操作跟手与稳定",
    scale: 0.5,
    bitrateAt60Kbps: 1100,
  },
];

export const FPS_PRESETS: FpsPreset[] = [30, 60, 90];

const QUALITY_LADDER: QualityPreset[] = ["smooth", "sd", "hd", "ultra"];
const FPS_LADDER: number[] = [20, 30, 45, 60, 90];

export function getQualityMeta(preset: QualityPreset): QualityPresetMeta {
  return (
    QUALITY_PRESETS.find((q) => q.id === preset) ?? QUALITY_PRESETS[1]
  );
}

export function normalizeQualityPreset(
  raw?: string | null,
  legacyMode?: QualityMode
): QualityPreset {
  if (raw === "ultra" || raw === "hd" || raw === "sd" || raw === "smooth") {
    return raw;
  }
  return legacyMode === "smooth_low_latency" ? "hd" : "ultra";
}

export function normalizeFpsPreset(
  raw?: number | null,
  legacyMode?: QualityMode
): FpsPreset {
  if (raw === 30 || raw === 60 || raw === 90) {
    return raw;
  }
  return legacyMode === "smooth_low_latency" ? 60 : 30;
}

export function extractStreamSettings(
  profile: Partial<ConnectionProfile>
): StreamSettings {
  return {
    qualityPreset: normalizeQualityPreset(
      profile.qualityPreset,
      profile.defaultMode
    ),
    targetFps: normalizeFpsPreset(profile.targetFps, profile.defaultMode),
    autoAdapt: profile.autoAdapt ?? true,
  };
}

export function legacyModeFromStream(settings: StreamSettings): QualityMode {
  return settings.targetFps >= 60 ? "smooth_low_latency" : "office_clarity";
}

export function computeTargetBitrateKbps(
  preset: QualityPreset,
  fps: number,
  bitrateScale = 1.0,
  isRelay = false
): number {
  const meta = getQualityMeta(preset);
  const fpsFactor =
    fps <= 24 ? 0.52 : fps <= 30 ? 0.65 : fps <= 45 ? 0.84 : fps <= 60 ? 1.0 : 1.3;
  const raw = Math.round(meta.bitrateAt60Kbps * fpsFactor * bitrateScale);
  const relayCap = isRelay ? 3000 : 16000;
  return Math.max(420, Math.min(relayCap, raw));
}

export interface NetworkSample {
  rttMs: number;
  packetLossPct: number;
  jitterMs: number;
  jitterBufferMs: number;
  isRelay: boolean;
  nowMs?: number;
}

export interface AppliedStreamPayload {
  mode: QualityMode;
  max_bitrate_kbps: number;
  max_fps: number;
  scale: number;
  auto_adapt: boolean;
}

export interface AdaptiveDecision {
  changed: boolean;
  payload: AppliedStreamPayload;
  autoAdapted: boolean;
  effectiveQuality: QualityPreset;
  effectiveFps: number;
  effectiveLabel: string;
}

/**
 * Closed-loop sub-100ms network adaptive controller.
 * Keeps user's chosen (qualityPreset, targetFps) as the ceiling and dynamically
 * trims bitrate, FPS, and resolution scale whenever RTT / jitter / packet loss
 * threaten to push interactive latency over 100ms, then smoothly restores once
 * network conditions stabilize.
 */
export class AdaptiveStreamController {
  private ceiling: StreamSettings;
  private effQualityIdx: number;
  private effFps: number;
  private bitrateScale = 1.0;
  private isRelay = false;
  private pressureStreak = 0;
  private cleanStreak = 0;
  private lastStepMs = 0;
  private lastPayloadKey = "";

  constructor(initial: StreamSettings) {
    this.ceiling = { ...initial };
    this.effQualityIdx = QUALITY_LADDER.indexOf(initial.qualityPreset);
    if (this.effQualityIdx < 0) this.effQualityIdx = 2;
    this.effFps = initial.targetFps;
  }

  setCeiling(next: StreamSettings, isRelay = this.isRelay): AdaptiveDecision {
    this.ceiling = { ...next };
    this.isRelay = isRelay;
    this.effQualityIdx = Math.max(0, QUALITY_LADDER.indexOf(next.qualityPreset));
    this.effFps = next.targetFps;
    this.bitrateScale = isRelay && next.autoAdapt ? 0.85 : 1.0;
    this.pressureStreak = 0;
    this.cleanStreak = 0;
    this.lastStepMs = Date.now();
    this.lastPayloadKey = "";
    return this.buildDecision(true);
  }

  getCeiling(): StreamSettings {
    return { ...this.ceiling };
  }

  evaluate(sample: NetworkSample): AdaptiveDecision {
    const now = sample.nowMs ?? Date.now();
    const relayChanged = sample.isRelay !== this.isRelay;
    this.isRelay = sample.isRelay;

    if (!this.ceiling.autoAdapt) {
      const targetIdx = Math.max(
        0,
        QUALITY_LADDER.indexOf(this.ceiling.qualityPreset)
      );
      this.effQualityIdx = targetIdx;
      this.effFps = this.ceiling.targetFps;
      this.bitrateScale = 1.0;
      return this.buildDecision(relayChanged);
    }

    const ceilingQualityIdx = Math.max(
      0,
      QUALITY_LADDER.indexOf(this.ceiling.qualityPreset)
    );
    const ceilingFps = this.ceiling.targetFps;

    // Effective interactive latency combines network RTT + receiver jitter buffer queue.
    const interactiveLatencyMs =
      sample.rttMs + Math.max(0, sample.jitterBufferMs * 0.7);

    const severe =
      sample.rttMs >= 85 ||
      interactiveLatencyMs >= 95 ||
      sample.packetLossPct >= 2.5 ||
      sample.jitterMs >= 32;

    const moderate =
      sample.rttMs >= 64 ||
      interactiveLatencyMs >= 74 ||
      sample.packetLossPct >= 1.0 ||
      sample.jitterMs >= 18;

    const clean =
      sample.rttMs > 0 &&
      sample.rttMs <= 46 &&
      interactiveLatencyMs <= 58 &&
      sample.packetLossPct < 0.25 &&
      sample.jitterMs < 14;

    if (severe) {
      this.cleanStreak = 0;
      this.pressureStreak += 2;
      if (now - this.lastStepMs >= 550) {
        // Emergency sub-100ms step-down: slash bitrate immediately and shed load.
        this.bitrateScale = Math.max(0.42, Number((this.bitrateScale * 0.68).toFixed(2)));
        if (this.effFps > 30) {
          this.effFps = this.stepDownFps(this.effFps);
        } else if (this.effQualityIdx > 0) {
          this.effQualityIdx -= 1;
        } else if (this.effFps > 20) {
          this.effFps = 20;
        }
        this.lastStepMs = now;
      }
    } else if (moderate) {
      this.cleanStreak = 0;
      this.pressureStreak += 1;
      if (now - this.lastStepMs >= 850) {
        // Proactive bitrate trim (0ms stutter!) before RTT crosses 100ms.
        this.bitrateScale = Math.max(0.5, Number((this.bitrateScale * 0.84).toFixed(2)));
        if (this.pressureStreak >= 2) {
          if (this.effQualityIdx > 0 && (this.effQualityIdx > 1 || this.effFps <= 30)) {
            this.effQualityIdx -= 1;
          } else if (this.effFps > 30) {
            this.effFps = this.stepDownFps(this.effFps);
          }
          this.pressureStreak = 0;
        }
        this.lastStepMs = now;
      }
    } else if (clean) {
      this.pressureStreak = 0;
      this.cleanStreak += 1;
      // Smooth hysteresis recovery after 3 seconds (6 ticks @ 500ms) of rock-solid network.
      if (this.cleanStreak >= 6 && now - this.lastStepMs >= 3000) {
        if (this.bitrateScale < 0.98) {
          this.bitrateScale = Math.min(1.0, Number((this.bitrateScale + 0.2).toFixed(2)));
        } else if (this.effQualityIdx < ceilingQualityIdx) {
          this.effQualityIdx += 1;
          this.bitrateScale = 0.85;
        } else if (this.effFps < ceilingFps) {
          this.effFps = this.stepUpFps(this.effFps, ceilingFps);
          this.bitrateScale = 0.85;
        }
        this.cleanStreak = 0;
        this.lastStepMs = now;
      }
    } else {
      // Neutral band (47..63ms): hold steady, avoid oscillation.
      this.pressureStreak = 0;
      this.cleanStreak = 0;
    }

    return this.buildDecision(relayChanged);
  }

  private stepDownFps(cur: number): number {
    for (let i = FPS_LADDER.length - 1; i >= 0; i--) {
      if (FPS_LADDER[i] < cur) return FPS_LADDER[i];
    }
    return FPS_LADDER[0];
  }

  private stepUpFps(cur: number, maxFps: number): number {
    for (const candidate of FPS_LADDER) {
      if (candidate > cur && candidate <= maxFps) return candidate;
    }
    return maxFps;
  }

  private buildDecision(forceEmit: boolean): AdaptiveDecision {
    const effQuality = QUALITY_LADDER[this.effQualityIdx] ?? "hd";
    const meta = getQualityMeta(effQuality);
    const maxBitrate = computeTargetBitrateKbps(
      effQuality,
      this.effFps,
      this.bitrateScale,
      this.isRelay
    );
    const payload: AppliedStreamPayload = {
      mode: this.effFps >= 60 ? "smooth_low_latency" : "office_clarity",
      max_bitrate_kbps: maxBitrate,
      max_fps: this.effFps,
      scale: meta.scale,
      auto_adapt: this.ceiling.autoAdapt,
    };

    const key = `${payload.max_fps}|${payload.scale}|${Math.round(payload.max_bitrate_kbps / 150)}|${payload.auto_adapt}`;
    const changed = forceEmit || key !== this.lastPayloadKey;
    if (changed) {
      this.lastPayloadKey = key;
    }

    const ceilingIdx = Math.max(
      0,
      QUALITY_LADDER.indexOf(this.ceiling.qualityPreset)
    );
    const autoAdapted =
      this.ceiling.autoAdapt &&
      (this.effQualityIdx < ceilingIdx ||
        this.effFps < this.ceiling.targetFps ||
        this.bitrateScale < 0.82);

    return {
      changed,
      payload,
      autoAdapted,
      effectiveQuality: effQuality,
      effectiveFps: this.effFps,
      effectiveLabel: `${meta.label} ${this.effFps}fps`,
    };
  }
}
