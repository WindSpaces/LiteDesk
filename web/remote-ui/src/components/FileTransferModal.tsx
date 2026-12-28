import React, { useEffect, useRef, useState } from "react";
import {
  formatFileSize,
  formatSpeed,
  type FileTransferClient,
  type FileTransferSnapshot,
  type FileTransferTask,
} from "../lib/fileTransfer";
import { openLocalFolder } from "../lib/hostManager";
import { isAndroidHostEnv, isTauriEnv } from "../lib/signaling";
import type { SharedItemInfo } from "../types/protocol";

interface Props {
  hostName: string;
  fileAllowed: boolean;
  client: FileTransferClient;
  onClose: () => void;
}

function statusLabel(task: FileTransferTask): {
  text: string;
  tone: "ok" | "current" | "warn" | "danger" | "muted";
} {
  switch (task.status) {
    case "queued":
      return { text: "排队中", tone: "muted" };
    case "transferring":
      return { text: "传输中", tone: "current" };
    case "paused":
      return { text: "已暂停", tone: "warn" };
    case "conflict":
      return { text: "同名冲突", tone: "warn" };
    case "completed":
      return { text: "已完成 ✓", tone: "ok" };
    case "failed":
      return { text: "失败", tone: "danger" };
    case "cancelled":
      return { text: "已取消", tone: "muted" };
  }
}

export const FileTransferModal: React.FC<Props> = ({
  hostName,
  fileAllowed,
  client,
  onClose,
}) => {
  const [snap, setSnap] = useState<FileTransferSnapshot>(() => client.snapshot());
  const [tab, setTab] = useState<"browse" | "tasks">("browse");
  const [dragOver, setDragOver] = useState(false);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const isDesktopTauri = isTauriEnv() && !isAndroidHostEnv();

  useEffect(() => {
    const unsub = client.subscribe(setSnap);
    if (fileAllowed && client.snapshot().channelOpen) {
      client.refreshList(null, null);
    }
    return unsub;
  }, [client, fileAllowed]);

  useEffect(() => {
    if (fileAllowed && snap.channelOpen && !snap.scope.loading && snap.scope.entries.length === 0 && !snap.scope.allowed && !snap.scope.errorMessage) {
      client.refreshList(null, null);
    }
  }, [fileAllowed, snap.channelOpen]);

  const completedCount = snap.tasks.filter((t) => t.status === "completed").length;
  const remainingCount = snap.tasks.filter(
    (t) =>
      t.status === "queued" ||
      t.status === "transferring" ||
      t.status === "paused" ||
      t.status === "conflict"
  ).length;
  const conflictCount = snap.tasks.filter((t) => t.status === "conflict").length;

  const handleFilesSelected = (files: FileList | null) => {
    if (!files || files.length === 0) return;
    client.enqueueUploads(files);
    setTab("tasks");
  };

  const handleItemAction = (item: SharedItemInfo) => {
    if (item.isDir) {
      client.refreshList(item.entryId, item.name);
    } else {
      void client.startDownload(item, "ask");
      setTab("tasks");
    }
  };

  return (
    <div
      className="modal-backdrop"
      onClick={onClose}
      onPointerDown={(e) => e.stopPropagation()}
      onTouchStart={(e) => e.stopPropagation()}
    >
      <div
        className="modal-dialog wide file-modal"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="modal-header">
          <div className="diag-head-left">
            <strong>📁 安全文件传输 · {hostName || "远程电脑"}</strong>
            <span
              className={`preset-badge ${
                fileAllowed && snap.channelOpen ? "ok" : "warn"
              }`}
            >
              {!fileAllowed
                ? "未授权"
                : snap.channelOpen
                  ? "端到端加密通道就绪"
                  : "通道连接中"}
            </span>
          </div>
          <button type="button" className="tb-btn" onClick={onClose}>
            ✕
          </button>
        </div>

        <div className="modal-body">
          {!fileAllowed ? (
            <div className="status-banner warn">
              <strong>当前会话尚未授予「文件传输」权限</strong>
              <p className="file-perm-hint">
                文件传输属于独立权限，不会随鼠标/键盘控制自动开放。请让被控电脑在会话控制条中点击「📁 允文件」（或在连接确认弹窗中勾选「文件传输」），授权后即可立即使用。
              </p>
            </div>
          ) : (
            <div className="file-modal-stack">
              <div className="host-subtabs">
                <button
                  type="button"
                  className={`host-subtab ${tab === "browse" ? "active" : ""}`}
                  onClick={() => setTab("browse")}
                >
                  📤 发送与下载
                </button>
                <button
                  type="button"
                  className={`host-subtab ${tab === "tasks" ? "active" : ""}`}
                  onClick={() => setTab("tasks")}
                >
                  📋 传输任务
                  {snap.tasks.length > 0 && (
                    <span className={`subtab-count ${conflictCount > 0 ? "warn" : ""}`}>
                      {remainingCount > 0 ? `${remainingCount}进行` : `${completedCount}完成`}
                    </span>
                  )}
                </button>
              </div>

              {tab === "browse" && (
                <div className="file-browse-stack">
                  {/* 上传区域 */}
                  <div
                    className={`file-dropzone ${dragOver ? "drag-over" : ""}`}
                    onDragOver={(e) => {
                      e.preventDefault();
                      setDragOver(true);
                    }}
                    onDragLeave={() => setDragOver(false)}
                    onDrop={(e) => {
                      e.preventDefault();
                      setDragOver(false);
                      handleFilesSelected(e.dataTransfer.files);
                    }}
                  >
                    <input
                      ref={fileInputRef}
                      type="file"
                      multiple
                      style={{ display: "none" }}
                      onChange={(e) => {
                        handleFilesSelected(e.target.files);
                        e.target.value = "";
                      }}
                    />
                    <div className="file-dropzone-text">
                      <strong>发送文件到远程电脑</strong>
                      <span>
                        保存至对方「{snap.scope.receiveLabel || "LiteDeskReceived"}」目录 · 同名文件绝不静默覆盖
                      </span>
                    </div>
                    <button
                      type="button"
                      className="tb-btn connect-chip"
                      disabled={!snap.channelOpen}
                      onClick={() => fileInputRef.current?.click()}
                    >
                      + 选择文件上传
                    </button>
                  </div>

                  {/* 被控端明确授权的共享下载列表（不开放整盘浏览） */}
                  <div className="file-remote-box">
                    <div className="input-guard-head">
                      <div className="file-breadcrumb">
                        <strong>📥 对方已共享的文件</strong>
                        {snap.scope.parentEntryId && (
                          <button
                            type="button"
                            className="inline-link-btn"
                            onClick={() => client.refreshList(null, null)}
                          >
                            ← 返回共享根目录
                          </button>
                        )}
                      </div>
                      <button
                        type="button"
                        className="tb-btn"
                        disabled={!snap.channelOpen || snap.scope.loading}
                        onClick={() =>
                          client.refreshList(
                            snap.scope.parentEntryId,
                            snap.scope.parentFolderName
                          )
                        }
                      >
                        {snap.scope.loading ? "加载中..." : "↻ 刷新"}
                      </button>
                    </div>

                    <div className="update-meta">
                      {snap.scope.parentFolderName
                        ? `当前目录：📂 ${snap.scope.parentFolderName}（仅限该目录内文件）`
                        : snap.scope.scopeSummary}
                    </div>

                    {snap.scope.errorMessage && (
                      <div className="status-banner error">
                        {snap.scope.errorMessage}
                      </div>
                    )}

                    {snap.scope.entries.length === 0 && !snap.scope.loading ? (
                      <div className="file-empty-box">
                        {snap.scope.parentEntryId
                          ? "该共享文件夹下暂无可下载文件。"
                          : "被控端暂未添加可下载的共享文件或文件夹（默认不开放整盘浏览）。对方可在「这台电脑 → 共享设置 → 文件传输范围」中添加。"}
                      </div>
                    ) : (
                      <div className="file-entries-list">
                        {snap.scope.entries.map((item) => (
                          <div
                            key={`${item.entryId}_${item.relName || item.name}`}
                            className="file-entry-row"
                          >
                            <div className="live-session-info">
                              <div className="live-session-name-row">
                                <strong>
                                  {item.isDir ? "📂" : "📄"} {item.name}
                                </strong>
                              </div>
                              <span className="update-meta">
                                {item.isDir
                                  ? "已授权共享目录 · 点击浏览"
                                  : formatFileSize(item.sizeBytes)}
                              </span>
                            </div>
                            <button
                              type="button"
                              className={`tb-btn ${item.isDir ? "" : "connect-chip"}`}
                              onClick={() => handleItemAction(item)}
                            >
                              {item.isDir ? "打开 ▸" : "⬇ 下载"}
                            </button>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                </div>
              )}

              {tab === "tasks" && (
                <div className="file-tasks-stack">
                  <div className="file-tasks-summary">
                    <span>
                      已完成 <strong>{completedCount}</strong> / 共{" "}
                      <strong>{snap.tasks.length}</strong> 项 · 剩余{" "}
                      <strong>{remainingCount}</strong> 项
                    </span>
                    <div className="live-session-row-actions">
                      {isDesktopTauri && (
                        <button
                          type="button"
                          className="tb-btn"
                          onClick={() => void openLocalFolder("")}
                        >
                          📂 打开下载目录
                        </button>
                      )}
                      {snap.tasks.some(
                        (t) =>
                          t.status === "completed" ||
                          t.status === "cancelled" ||
                          t.status === "failed"
                      ) && (
                        <button
                          type="button"
                          className="tb-btn"
                          onClick={() => client.clearFinishedTasks()}
                        >
                          清理已结束
                        </button>
                      )}
                    </div>
                  </div>

                  {snap.tasks.length === 0 ? (
                    <div className="file-empty-box">
                      暂无传输任务。切换到「发送与下载」即可上传本机文件或取回对方已共享的文件。
                    </div>
                  ) : (
                    <div className="file-tasks-list">
                      {snap.tasks.map((task) => {
                        const pct =
                          task.totalBytes > 0
                            ? Math.min(
                                100,
                                Math.round(
                                  (task.transferredBytes / task.totalBytes) * 100
                                )
                              )
                            : task.status === "completed"
                              ? 100
                              : 0;
                        const st = statusLabel(task);
                        return (
                          <div
                            key={task.id}
                            className={`file-task-card ${task.status}`}
                          >
                            <div className="file-task-head">
                              <div className="file-task-title">
                                <span className="preset-badge muted">
                                  {task.direction === "upload" ? "⬆ 上传" : "⬇ 下载"}
                                </span>
                                <strong title={task.fileName}>
                                  {task.savedName && task.savedName !== task.fileName
                                    ? `${task.fileName} → ${task.savedName}`
                                    : task.fileName}
                                </strong>
                              </div>
                              <span className={`preset-badge ${st.tone}`}>
                                {st.text}
                              </span>
                            </div>

                            <div className="file-progress-track">
                              <div
                                className={`file-progress-fill ${task.status}`}
                                style={{ width: `${pct}%` }}
                              />
                            </div>

                            <div className="file-task-meta">
                              <span>
                                {formatFileSize(task.transferredBytes)} /{" "}
                                {formatFileSize(task.totalBytes)} ({pct}%)
                                {task.speedBps > 0 && task.status === "transferring"
                                  ? ` · ${formatSpeed(task.speedBps)}`
                                  : ""}
                              </span>
                              <div className="live-session-row-actions">
                                {task.status === "transferring" && (
                                  <>
                                    <button
                                      type="button"
                                      className="tb-btn"
                                      onClick={() => client.pauseTask(task.id)}
                                    >
                                      ⏸ 暂停
                                    </button>
                                    <button
                                      type="button"
                                      className="tb-btn danger-text"
                                      onClick={() => client.cancelTask(task.id)}
                                    >
                                      取消
                                    </button>
                                  </>
                                )}
                                {(task.status === "paused" ||
                                  task.status === "failed") && (
                                  <>
                                    <button
                                      type="button"
                                      className="tb-btn connect-chip"
                                      onClick={() =>
                                        client.resumeOrRetryTask(task.id)
                                      }
                                    >
                                      {task.status === "paused"
                                        ? "▶ 续传"
                                        : "↻ 重试/续传"}
                                    </button>
                                    <button
                                      type="button"
                                      className="tb-btn danger-text"
                                      onClick={() => client.cancelTask(task.id)}
                                    >
                                      取消
                                    </button>
                                  </>
                                )}
                              </div>
                            </div>

                            {task.status === "completed" && task.savedPath && (
                              <div className="update-meta">
                                已保存：{task.savedPath}
                              </div>
                            )}

                            {task.errorMessage && (
                              <div className="file-task-error">
                                {task.errorMessage}
                              </div>
                            )}

                            {/* FILE-01 #3: Explicit conflict prompt (never silent overwrite) */}
                            {task.status === "conflict" && task.conflict && (
                              <div className="file-conflict-box">
                                <div>
                                  ⚠️ 目标目录已存在同名文件（大小{" "}
                                  {formatFileSize(task.conflict.existingSize)}），不会自动覆盖，请选择：
                                </div>
                                <div className="file-conflict-actions">
                                  <button
                                    type="button"
                                    className="tb-btn connect-chip"
                                    onClick={() =>
                                      client.resolveConflict(task.id, "auto_rename")
                                    }
                                  >
                                    保留两者（存为 {task.conflict.suggestedName}）
                                  </button>
                                  <button
                                    type="button"
                                    className="tb-btn danger-chip"
                                    onClick={() =>
                                      client.resolveConflict(task.id, "overwrite")
                                    }
                                  >
                                    确认覆盖
                                  </button>
                                  <button
                                    type="button"
                                    className="tb-btn"
                                    onClick={() =>
                                      client.resolveConflict(task.id, "skip")
                                    }
                                  >
                                    跳过
                                  </button>
                                </div>
                              </div>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              )}
            </div>
          )}
        </div>

        <div className="modal-footer">
          <div className="update-meta" style={{ marginRight: "auto" }}>
            会话结束或被控端关闭文件权限时，未开始的传输将自动撤销。
          </div>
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
