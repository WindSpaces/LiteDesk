export type ConnectionQualityTier = "measuring" | "good" | "fair" | "poor";

export interface QualityTierMeta {
  tier: ConnectionQualityTier;
  label: string;
  shortLabel: string;
  color: string;
  summary: string;
}

export const QUALITY_TIER_META: Record<ConnectionQualityTier, QualityTierMeta> = {
  measuring: {
    tier: "measuring",
    label: "连接检测中",
    shortLabel: "检测中",
    color: "#94a3b8",
    summary: "正在采集当前链路的延迟与丢包实测值",
  },
  good: {
    tier: "good",
    label: "连接良好",
    shortLabel: "良好",
    color: "#4ade80",
    summary: "当前实测延迟较低、画面流畅稳定",
  },
  fair: {
    tier: "fair",
    label: "连接一般",
    shortLabel: "一般",
    color: "#facc15",
    summary: "当前网络存在一定波动，可开启「优先保持低延迟」平滑体验",
  },
  poor: {
    tier: "poor",
    label: "连接较差",
    shortLabel: "较差",
    color: "#f87171",
    summary: "当前延迟或丢包偏高，建议调低画质/帧率或切换更稳定网络",
  },
};

export interface RouteExplanation {
  title: string;
  detail: string;
}

/**
 * Neutral, accurate route description (INFO-01 #2: never claims relay is always slow
 * or P2P is always stable).
 */
export function explainConnectionRoute(
  connectionType: "P2P直连" | "服务器中继" | "探测中"
): RouteExplanation {
  if (connectionType === "P2P直连") {
    return {
      title: "P2P 直连",
      detail:
        "设备之间直接传输加密画面，通常往返路径更短；实际体验仍受双方当前网络质量影响。",
    };
  }
  if (connectionType === "服务器中继") {
    return {
      title: "服务器中继",
      detail:
        "经云端加密转发以穿透复杂路由或防火墙；中继并不必然卡顿，实际流畅度以当前实测为准。",
    };
  }
  return {
    title: "路径探测中",
    detail: "正在协商可用的直连或中继加密路径。",
  };
}

/**
 * Tiered connection quality classifier with hysteresis (INFO-01 #1) so the indicator
 * never rapidly flickers between levels near boundary values.
 */
export class ConnectionQualityTracker {
  private current: ConnectionQualityTier = "measuring";
  private degradeStreak = 0;
  private recoverStreak = 0;

  reset(): void {
    this.current = "measuring";
    this.degradeStreak = 0;
    this.recoverStreak = 0;
  }

  getCurrent(): ConnectionQualityTier {
    return this.current;
  }

  update(rttMs: number, packetLossPct: number, jitterMs: number): ConnectionQualityTier {
    if (rttMs <= 0) {
      return this.current;
    }

    const isPoor = rttMs >= 150 || packetLossPct >= 4.0 || jitterMs >= 45;
    const isFair = rttMs >= 75 || packetLossPct >= 1.2 || jitterMs >= 24;
    const isCleanGood = rttMs <= 58 && packetLossPct <= 0.6 && jitterMs <= 16;
    const isCleanFair = rttMs <= 125 && packetLossPct <= 2.5 && jitterMs <= 35;

    if (this.current === "measuring") {
      this.current = isPoor ? "poor" : isFair ? "fair" : "good";
      this.degradeStreak = 0;
      this.recoverStreak = 0;
      return this.current;
    }

    if (this.current === "good") {
      if (isPoor || isFair) {
        this.degradeStreak += isPoor ? 2 : 1;
        this.recoverStreak = 0;
        if (this.degradeStreak >= 2) {
          this.current = isPoor ? "poor" : "fair";
          this.degradeStreak = 0;
        }
      } else {
        this.degradeStreak = 0;
      }
      return this.current;
    }

    if (this.current === "fair") {
      if (isPoor) {
        this.degradeStreak += 1;
        this.recoverStreak = 0;
        if (this.degradeStreak >= 2) {
          this.current = "poor";
          this.degradeStreak = 0;
        }
      } else if (isCleanGood) {
        this.recoverStreak += 1;
        this.degradeStreak = 0;
        if (this.recoverStreak >= 4) {
          this.current = "good";
          this.recoverStreak = 0;
        }
      } else {
        this.degradeStreak = 0;
        this.recoverStreak = 0;
      }
      return this.current;
    }

    // current === "poor"
    if (isCleanGood || isCleanFair) {
      this.recoverStreak += 1;
      if (this.recoverStreak >= 4) {
        this.current = isCleanGood ? "good" : "fair";
        this.recoverStreak = 0;
      }
    } else {
      this.recoverStreak = 0;
    }
    return this.current;
  }
}
