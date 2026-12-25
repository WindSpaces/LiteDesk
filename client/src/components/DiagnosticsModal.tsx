import React from "react";
import {
  buildDiagnosticChecks,
  buildSanitizedDiagnosticReport,
  type DiagnosticContext,
} from "../lib/errorGuide";
import {
  QUALITY_TIER_META,
  explainConnectionRoute,
} from "../lib/connectionQuality";

interface Props {
  context: DiagnosticContext;
  onClose: () => void;
  onCopyReport: (text: string) => void;
  onRetry?: () => void;
}

export const DiagnosticsModal: React.FC<Props> = ({
  context,
  onClose,
  onCopyReport,
  onRetry,
}) => {
  const checks = buildDiagnosticChecks(context);
  const hud = context.hud;
  const tierMeta = QUALITY_TIER_META[context.qualityTier ?? "measuring"];
  const route = hud ? explainConnectionRoute(hud.connectionType) : null;

  const handleCopy = () => {
    const report = buildSanitizedDiagnosticReport(context);
    onCopyReport(report);
  };

  return (
    <div
      className="modal-backdrop"
      onClick={onClose}
      onPointerDown={(e) => e.stopPropagation()}
      onTouchStart={(e) => e.stopPropagation()}
    >
      <div className="modal-dialog wide" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <strong>📊 连接质量与排查诊断</strong>
          {hud && context.phase === "connected" && (
            <span
              className="preset-badge"
              style={{
                borderColor: tierMeta.color,
                color: tierMeta.color,
                background: "rgba(15, 23, 42, 0.85)",
              }}
            >
              {tierMeta.label}
            </span>
          )}
        </div>

        <div className="modal-body">
          <div className="form-grid">
            {hud && context.phase === "connected" && (
              <div className="diag-metrics-box">
                <div className="diag-metrics-grid">
                  <div className="diag-metric">
                    <span>实测延迟</span>
                    <strong>{hud.rttMs} ms</strong>
                  </div>
                  <div className="diag-metric">
                    <span>实时帧率</span>
                    <strong>{Math.round(hud.fps)} fps</strong>
                  </div>
                  <div className="diag-metric">
                    <span>当前码率</span>
                    <strong>
                      {hud.bitrateKbps >= 1000
                        ? `${(hud.bitrateKbps / 1000).toFixed(1)} Mbps`
                        : `${hud.bitrateKbps} kbps`}
                    </strong>
                  </div>
                  <div className="diag-metric">
                    <span>丢包 / 抖动</span>
                    <strong>
                      {hud.packetLossPct}% / {hud.jitterMs}ms
                    </strong>
                  </div>
                </div>
                {route && (
                  <div className="diag-route-note">
                    <strong>{route.title}：</strong>
                    {route.detail}
                  </div>
                )}
                <div className="update-meta">
                  以上数值均为当前实测结果（编码器：{hud.encoderName || "检测中"} ·{" "}
                  {hud.width}×{hud.height}），会随双方网络环境动态变化。
                </div>
              </div>
            )}

            <div className="diag-checks-list">
              {checks.map((item) => (
                <div key={item.id} className={`diag-check-item ${item.status}`}>
                  <div className="diag-check-head">
                    <span>
                      {item.status === "ok"
                        ? "✅"
                        : item.status === "warn"
                          ? "⚠️"
                          : "❌"}{" "}
                      <strong>{item.label}</strong>
                    </span>
                  </div>
                  <div className="diag-check-detail">{item.detail}</div>
                  <div className="diag-check-action">建议：{item.actionHint}</div>
                </div>
              ))}
            </div>
          </div>
        </div>

        <div className="modal-footer">
          <button type="button" className="btn-secondary" onClick={handleCopy}>
            📋 复制脱敏诊断报告
          </button>
          {onRetry && (
            <button
              type="button"
              className="btn-secondary"
              onClick={() => {
                onClose();
                onRetry();
              }}
            >
              🔄 重试连接
            </button>
          )}
          <button
            type="button"
            className="btn-primary modal-save-btn"
            onClick={onClose}
          >
            关闭
          </button>
        </div>
      </div>
    </div>
  );
};
