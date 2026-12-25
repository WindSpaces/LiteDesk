import { invoke } from "@tauri-apps/api/core";
import type {
  ConflictPolicy,
  FileMessage,
  SharedItemInfo,
} from "../types/protocol";
import { isAndroidHostEnv, isTauriEnv } from "./signaling";

export const FILE_CHUNK_SIZE = 32 * 1024;
const MAGIC_0 = 0x4c; // 'L'
const MAGIC_1 = 0x44; // 'D'
const MAX_BUFFERED_AMOUNT = 256 * 1024;
const DOWNLOAD_ACK_INTERVAL = 128 * 1024;

export type FileTransferDirection = "upload" | "download";
export type FileTransferStatus =
  | "queued"
  | "transferring"
  | "paused"
  | "conflict"
  | "completed"
  | "failed"
  | "cancelled";

export interface FileConflictPrompt {
  existingSize: number;
  suggestedName: string;
}

export interface FileTransferTask {
  id: string;
  direction: FileTransferDirection;
  fileName: string;
  savedName?: string;
  savedPath?: string;
  totalBytes: number;
  transferredBytes: number;
  speedBps: number;
  status: FileTransferStatus;
  conflict?: FileConflictPrompt;
  errorMessage?: string;
  entryId?: string;
  relName?: string;
  conflictPolicy: ConflictPolicy;
  createdAtMs: number;
}

export interface RemoteFileScopeState {
  loading: boolean;
  allowed: boolean;
  receiveEnabled: boolean;
  receiveLabel: string;
  scopeSummary: string;
  parentEntryId: string | null;
  parentFolderName: string | null;
  entries: SharedItemInfo[];
  errorMessage: string | null;
}

export interface FileTransferSnapshot {
  channelOpen: boolean;
  scope: RemoteFileScopeState;
  tasks: FileTransferTask[];
}

interface DownloadConflictCheck {
  exists: boolean;
  existingSize: number;
  suggestedName: string;
  targetDir: string;
}

interface BeginDownloadResult {
  savedName: string;
  targetPath: string;
  existingPartBytes: number;
}

interface FinishedDownloadResult {
  savedName: string;
  savedPath: string;
  totalBytes: number;
  sha256: string;
}

interface AndroidFileBridge {
  beginFileDownload?: (transferId: string, fileName: string) => string;
  appendFileDownloadChunk?: (transferId: string, base64Data: string) => boolean;
  finishFileDownload?: (transferId: string) => string;
  abortFileDownload?: (transferId: string) => void;
}

function getAndroidFileBridge(): AndroidFileBridge | null {
  if (!isAndroidHostEnv()) return null;
  const w = window as unknown as { AndroidLiteDesk?: AndroidFileBridge };
  return w.AndroidLiteDesk ?? null;
}

function uint8ToBase64(bytes: Uint8Array): string {
  let binary = "";
  const step = 0x4000;
  for (let i = 0; i < bytes.length; i += step) {
    const slice = bytes.subarray(i, Math.min(i + step, bytes.length));
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

export function encodeFileChunk(
  transferId: string,
  offset: number,
  data: Uint8Array
): Uint8Array {
  const enc = new TextEncoder();
  const idBytes = enc.encode(transferId);
  const idLen = Math.min(idBytes.length, 255);
  const out = new Uint8Array(2 + 1 + idLen + 8 + data.byteLength);
  out[0] = MAGIC_0;
  out[1] = MAGIC_1;
  out[2] = idLen;
  out.set(idBytes.subarray(0, idLen), 3);
  const view = new DataView(out.buffer);
  const low = offset >>> 0;
  const high = Math.floor(offset / 0x100000000) >>> 0;
  view.setUint32(3 + idLen, low, true);
  view.setUint32(3 + idLen + 4, high, true);
  out.set(data, 3 + idLen + 8);
  return out;
}

export function decodeFileChunk(
  buf: ArrayBuffer
): { transferId: string; offset: number; data: Uint8Array } | null {
  const bytes = new Uint8Array(buf);
  if (bytes.byteLength < 11 || bytes[0] !== MAGIC_0 || bytes[1] !== MAGIC_1) {
    return null;
  }
  const idLen = bytes[2];
  const headerEnd = 3 + idLen + 8;
  if (bytes.byteLength < headerEnd) return null;
  const transferId = new TextDecoder().decode(bytes.subarray(3, 3 + idLen));
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const low = view.getUint32(3 + idLen, true);
  const high = view.getUint32(3 + idLen + 4, true);
  const offset = high * 0x100000000 + low;
  const data = bytes.subarray(headerEnd);
  return { transferId, offset, data };
}

async function computeFileSha256(file: File): Promise<string | null> {
  // Compute client-side SHA-256 for files up to 64 MB when SubtleCrypto is available
  if (file.size > 64 * 1024 * 1024 || !window.crypto?.subtle) {
    return null;
  }
  try {
    const ab = await file.arrayBuffer();
    const digest = await window.crypto.subtle.digest("SHA-256", ab);
    return Array.from(new Uint8Array(digest))
      .map((b) => b.toString(16).padStart(2, "0"))
      .join("");
  } catch {
    return null;
  }
}

export function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export function formatSpeed(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "";
  return `${formatFileSize(bps)}/s`;
}

interface InternalUpload {
  file: File;
  sha256: string | null;
  paused: boolean;
  cancelled: boolean;
  streaming: boolean;
  lastSpeedTs: number;
  lastSpeedBytes: number;
}

interface InternalDownload {
  sinkMode: "tauri" | "android" | "blob";
  blobChunks: Uint8Array[];
  expectedSha256: string;
  lastAckSent: number;
  lastSpeedTs: number;
  lastSpeedBytes: number;
  writeChain: Promise<void>;
}

const INITIAL_SCOPE: RemoteFileScopeState = {
  loading: false,
  allowed: false,
  receiveEnabled: false,
  receiveLabel: "",
  scopeSummary: "等待获取被控端共享目录范围...",
  parentEntryId: null,
  parentFolderName: null,
  entries: [],
  errorMessage: null,
};

export class FileTransferClient {
  private dc: RTCDataChannel | null = null;
  private scope: RemoteFileScopeState = { ...INITIAL_SCOPE };
  private tasks: FileTransferTask[] = [];
  private uploads = new Map<string, InternalUpload>();
  private downloads = new Map<string, InternalDownload>();
  private folderNameMap = new Map<string, string>();
  private listeners = new Set<(snap: FileTransferSnapshot) => void>();

  subscribe(fn: (snap: FileTransferSnapshot) => void): () => void {
    this.listeners.add(fn);
    fn(this.snapshot());
    return () => this.listeners.delete(fn);
  }

  snapshot(): FileTransferSnapshot {
    return {
      channelOpen: this.dc?.readyState === "open",
      scope: { ...this.scope, entries: [...this.scope.entries] },
      tasks: this.tasks.map((t) => ({ ...t })),
    };
  }

  private emit(): void {
    const snap = this.snapshot();
    for (const fn of this.listeners) {
      fn(snap);
    }
  }

  attachChannel(dc: RTCDataChannel): void {
    this.dc = dc;
    dc.binaryType = "arraybuffer";
    dc.onopen = () => {
      this.emit();
    };
    dc.onclose = () => {
      this.revokePending("文件传输通道已关闭，未开始的传输权限已自动撤销");
    };
    dc.onmessage = (ev) => {
      if (typeof ev.data === "string") {
        try {
          const msg = JSON.parse(ev.data) as FileMessage;
          void this.handleMessage(msg);
        } catch {
          // Ignore malformed JSON
        }
      } else if (ev.data instanceof ArrayBuffer) {
        this.handleBinaryChunk(ev.data);
      } else if (ev.data instanceof Blob) {
        void ev.data.arrayBuffer().then((ab) => this.handleBinaryChunk(ab));
      }
    };
    this.emit();
  }

  /**
   * Called when session disconnects or host revokes file permission (FILE-01 #5).
   * Preserves already-completed items clearly while revoking queued/active transfers.
   */
  revokePending(reason: string): void {
    for (const [id, up] of this.uploads.entries()) {
      up.cancelled = true;
      this.uploads.delete(id);
    }
    for (const [id, dl] of this.downloads.entries()) {
      if (dl.sinkMode === "tauri") {
        void invoke("abort_client_download", {
          transferId: id,
          deletePart: false,
        }).catch(() => {});
      } else if (dl.sinkMode === "android") {
        getAndroidFileBridge()?.abortFileDownload?.(id);
      }
      this.downloads.delete(id);
    }
    this.tasks = this.tasks.map((t) => {
      if (t.status === "completed" || t.status === "cancelled") return t;
      return {
        ...t,
        status: "cancelled",
        speedBps: 0,
        errorMessage: reason,
      };
    });
    this.dc = null;
    this.emit();
  }

  private sendJson(msg: FileMessage): boolean {
    if (!this.dc || this.dc.readyState !== "open") return false;
    this.dc.send(JSON.stringify(msg));
    return true;
  }

  refreshList(entryId: string | null = null, folderName?: string | null): void {
    if (entryId && folderName) {
      this.folderNameMap.set(entryId, folderName);
    }
    this.scope = {
      ...this.scope,
      loading: true,
      errorMessage: null,
      parentEntryId: entryId,
      parentFolderName: entryId ? (folderName ?? this.folderNameMap.get(entryId) ?? "共享目录") : null,
    };
    this.emit();
    if (!this.sendJson({ type: "list_request", entry_id: entryId })) {
      this.scope = {
        ...this.scope,
        loading: false,
        errorMessage: "文件通道尚未就绪，请稍候重试",
      };
      this.emit();
    }
  }

  enqueueUploads(files: FileList | File[]): void {
    const arr = Array.from(files);
    for (const file of arr) {
      const id = `up_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 6)}`;
      const task: FileTransferTask = {
        id,
        direction: "upload",
        fileName: file.name,
        totalBytes: file.size,
        transferredBytes: 0,
        speedBps: 0,
        status: "queued",
        conflictPolicy: "ask",
        createdAtMs: Date.now(),
      };
      this.tasks = [task, ...this.tasks];
      this.uploads.set(id, {
        file,
        sha256: null,
        paused: false,
        cancelled: false,
        streaming: false,
        lastSpeedTs: performance.now(),
        lastSpeedBytes: 0,
      });
      this.emit();
      void this.initiateUpload(id, "ask", 0);
    }
  }

  private async initiateUpload(
    id: string,
    conflictPolicy: ConflictPolicy,
    resumeOffset: number
  ): Promise<void> {
    const up = this.uploads.get(id);
    const task = this.tasks.find((t) => t.id === id);
    if (!up || !task) return;

    up.paused = false;
    up.cancelled = false;
    if (up.sha256 === null) {
      up.sha256 = await computeFileSha256(up.file);
    }
    this.patchTask(id, {
      status: "transferring",
      conflictPolicy,
      conflict: undefined,
      errorMessage: undefined,
    });
    const sent = this.sendJson({
      type: "upload_init",
      transfer_id: id,
      file_name: up.file.name,
      total_bytes: up.file.size,
      sha256: up.sha256,
      conflict_policy: conflictPolicy,
      resume_offset: resumeOffset,
    });
    if (!sent) {
      this.patchTask(id, {
        status: "failed",
        speedBps: 0,
        errorMessage: "文件传输通道未连接",
      });
    }
  }

  async startDownload(
    item: SharedItemInfo,
    conflictPolicy: ConflictPolicy = "ask"
  ): Promise<void> {
    if (item.isDir) return;
    const id = `dl_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 6)}`;
    const task: FileTransferTask = {
      id,
      direction: "download",
      fileName: item.name,
      totalBytes: item.sizeBytes,
      transferredBytes: 0,
      speedBps: 0,
      status: "queued",
      entryId: item.entryId,
      relName: item.relName || undefined,
      conflictPolicy,
      createdAtMs: Date.now(),
    };
    this.tasks = [task, ...this.tasks];
    this.emit();

    await this.initiateDownload(id, conflictPolicy, 0);
  }

  private async initiateDownload(
    id: string,
    conflictPolicy: ConflictPolicy,
    resumeOffset: number
  ): Promise<void> {
    const task = this.tasks.find((t) => t.id === id);
    if (!task || !task.entryId) return;

    // On Tauri desktop, check local destination collision before downloading (FILE-01 #3).
    const useTauriDisk = isTauriEnv() && !isAndroidHostEnv();
    const androidBridge = getAndroidFileBridge();
    let effectiveOffset = resumeOffset;

    if (useTauriDisk) {
      try {
        if (conflictPolicy === "ask" && resumeOffset === 0) {
          const check = await invoke<DownloadConflictCheck>(
            "check_client_download_conflict",
            { fileName: task.fileName }
          );
          if (check.exists) {
            this.patchTask(id, {
              status: "conflict",
              conflict: {
                existingSize: check.existingSize,
                suggestedName: check.suggestedName,
              },
            });
            return;
          }
        }
        const began = await invoke<BeginDownloadResult>("begin_client_download", {
          transferId: id,
          fileName: task.savedName || task.fileName,
          conflictPolicy: conflictPolicy === "ask" ? "auto_rename" : conflictPolicy,
          resumeOffset,
        });
        effectiveOffset = began.existingPartBytes;
        this.downloads.set(id, {
          sinkMode: "tauri",
          blobChunks: [],
          expectedSha256: "",
          lastAckSent: effectiveOffset,
          lastSpeedTs: performance.now(),
          lastSpeedBytes: effectiveOffset,
          writeChain: Promise.resolve(),
        });
        this.patchTask(id, {
          savedName: began.savedName,
          savedPath: began.targetPath,
          transferredBytes: effectiveOffset,
          conflict: undefined,
          conflictPolicy,
          errorMessage: undefined,
          status: "transferring",
        });
      } catch (err) {
        this.patchTask(id, {
          status: "failed",
          errorMessage: err instanceof Error ? err.message : String(err),
        });
        return;
      }
    } else if (androidBridge?.beginFileDownload) {
      try {
        const savedName = androidBridge.beginFileDownload(id, task.fileName);
        if (!savedName) {
          throw new Error("无法在手机下载目录创建文件");
        }
        effectiveOffset = 0;
        this.downloads.set(id, {
          sinkMode: "android",
          blobChunks: [],
          expectedSha256: "",
          lastAckSent: 0,
          lastSpeedTs: performance.now(),
          lastSpeedBytes: 0,
          writeChain: Promise.resolve(),
        });
        this.patchTask(id, {
          savedName,
          savedPath: `Downloads/LiteDesk/${savedName}`,
          transferredBytes: 0,
          conflict: undefined,
          errorMessage: undefined,
          status: "transferring",
        });
      } catch (err) {
        this.patchTask(id, {
          status: "failed",
          errorMessage: err instanceof Error ? err.message : String(err),
        });
        return;
      }
    } else {
      const existingDl = this.downloads.get(id);
      const chunks = resumeOffset > 0 && existingDl ? existingDl.blobChunks : [];
      this.downloads.set(id, {
        sinkMode: "blob",
        blobChunks: chunks,
        expectedSha256: "",
        lastAckSent: resumeOffset,
        lastSpeedTs: performance.now(),
        lastSpeedBytes: resumeOffset,
        writeChain: Promise.resolve(),
      });
      this.patchTask(id, {
        status: "transferring",
        conflict: undefined,
        errorMessage: undefined,
      });
    }

    const sent = this.sendJson({
      type: "download_init",
      transfer_id: id,
      entry_id: task.entryId,
      rel_name: task.relName ?? null,
      resume_offset: effectiveOffset,
    });
    if (!sent) {
      this.patchTask(id, {
        status: "failed",
        speedBps: 0,
        errorMessage: "文件传输通道未连接",
      });
    }
  }

  resolveConflict(
    id: string,
    choice: "auto_rename" | "overwrite" | "skip"
  ): void {
    const task = this.tasks.find((t) => t.id === id);
    if (!task) return;
    if (choice === "skip") {
      this.cancelTask(id, "已跳过同名文件");
      return;
    }
    if (task.direction === "upload") {
      void this.initiateUpload(id, choice, 0);
    } else {
      void this.initiateDownload(id, choice, 0);
    }
  }

  pauseTask(id: string): void {
    const task = this.tasks.find((t) => t.id === id);
    if (!task || task.status !== "transferring") return;
    if (task.direction === "upload") {
      const up = this.uploads.get(id);
      if (up) up.paused = true;
    }
    this.sendJson({ type: "transfer_pause", transfer_id: id });
    this.patchTask(id, { status: "paused", speedBps: 0 });
  }

  resumeOrRetryTask(id: string): void {
    const task = this.tasks.find((t) => t.id === id);
    if (!task) return;
    if (task.direction === "upload") {
      const policy =
        task.conflictPolicy === "ask" ? "ask" : task.conflictPolicy;
      void this.initiateUpload(id, policy, task.transferredBytes);
    } else {
      const dl = this.downloads.get(id);
      if (task.status === "paused" && dl) {
        this.patchTask(id, { status: "transferring", errorMessage: undefined });
        this.sendJson({
          type: "transfer_resume",
          transfer_id: id,
          offset: task.transferredBytes,
        });
      } else {
        const policy =
          task.conflictPolicy === "ask" ? "auto_rename" : task.conflictPolicy;
        void this.initiateDownload(id, policy, task.transferredBytes);
      }
    }
  }

  cancelTask(id: string, reason = "用户取消"): void {
    const up = this.uploads.get(id);
    if (up) {
      up.cancelled = true;
      this.uploads.delete(id);
    }
    const dl = this.downloads.get(id);
    if (dl) {
      if (dl.sinkMode === "tauri") {
        void invoke("abort_client_download", {
          transferId: id,
          deletePart: true,
        }).catch(() => {});
      } else if (dl.sinkMode === "android") {
        getAndroidFileBridge()?.abortFileDownload?.(id);
      }
      this.downloads.delete(id);
    }
    this.sendJson({ type: "transfer_cancel", transfer_id: id, reason });
    this.patchTask(id, {
      status: "cancelled",
      speedBps: 0,
      conflict: undefined,
      errorMessage: reason,
    });
  }

  clearFinishedTasks(): void {
    this.tasks = this.tasks.filter(
      (t) =>
        t.status === "queued" ||
        t.status === "transferring" ||
        t.status === "paused" ||
        t.status === "conflict"
    );
    this.emit();
  }

  private async handleMessage(msg: FileMessage): Promise<void> {
    switch (msg.type) {
      case "list_response": {
        this.scope = {
          ...this.scope,
          loading: false,
          allowed: msg.allowed,
          receiveEnabled: msg.receive_enabled,
          receiveLabel: msg.receive_label,
          scopeSummary: msg.scope_summary,
          parentEntryId: msg.parent_entry_id ?? null,
          entries: msg.entries,
          errorMessage: null,
        };
        this.emit();
        break;
      }

      case "upload_conflict": {
        this.patchTask(msg.transfer_id, {
          status: "conflict",
          speedBps: 0,
          conflict: {
            existingSize: msg.existing_size,
            suggestedName: msg.suggested_name,
          },
        });
        break;
      }

      case "upload_ready": {
        this.patchTask(msg.transfer_id, {
          savedName: msg.saved_name,
          transferredBytes: msg.accept_offset,
          status: "transferring",
          conflict: undefined,
        });
        void this.pumpUploadChunks(msg.transfer_id, msg.accept_offset);
        break;
      }

      case "upload_ack": {
        const up = this.uploads.get(msg.transfer_id);
        if (up) {
          const now = performance.now();
          const dt = Math.max(0.1, (now - up.lastSpeedTs) / 1000);
          const speed = Math.max(0, (msg.received_bytes - up.lastSpeedBytes) / dt);
          up.lastSpeedTs = now;
          up.lastSpeedBytes = msg.received_bytes;
          this.patchTask(msg.transfer_id, {
            transferredBytes: msg.received_bytes,
            speedBps: speed,
          });
        }
        break;
      }

      case "download_meta": {
        const dl = this.downloads.get(msg.transfer_id);
        if (dl) {
          dl.expectedSha256 = msg.sha256;
          dl.lastAckSent = msg.start_offset;
          dl.lastSpeedTs = performance.now();
          dl.lastSpeedBytes = msg.start_offset;
        }
        this.patchTask(msg.transfer_id, {
          totalBytes: msg.total_bytes,
          transferredBytes: msg.start_offset,
          status: "transferring",
        });
        break;
      }

      case "transfer_done": {
        const task = this.tasks.find((t) => t.id === msg.transfer_id);
        if (!task) break;
        if (task.direction === "upload") {
          this.uploads.delete(msg.transfer_id);
          this.patchTask(msg.transfer_id, {
            savedName: msg.saved_name,
            transferredBytes: msg.total_bytes,
            totalBytes: msg.total_bytes,
            speedBps: 0,
            status: "completed",
            errorMessage: undefined,
          });
        } else {
          await this.finalizeDownload(msg.transfer_id, msg.saved_name, msg.total_bytes, msg.sha256);
        }
        break;
      }

      case "transfer_error": {
        if (!msg.transfer_id) {
          this.scope = {
            ...this.scope,
            loading: false,
            allowed: msg.code !== "permission_denied",
            errorMessage: msg.message,
          };
          this.emit();
          break;
        }
        const dl = this.downloads.get(msg.transfer_id);
        if (dl && dl.sinkMode === "tauri") {
          // Preserve partial file on retryable errors so user can resume!
          const keepPart =
            msg.code !== "checksum_mismatch" && msg.code !== "permission_revoked";
          void invoke("abort_client_download", {
            transferId: msg.transfer_id,
            deletePart: !keepPart,
          }).catch(() => {});
          this.downloads.delete(msg.transfer_id);
        } else if (dl && dl.sinkMode === "android") {
          getAndroidFileBridge()?.abortFileDownload?.(msg.transfer_id);
          this.downloads.delete(msg.transfer_id);
        }
        const up = this.uploads.get(msg.transfer_id);
        if (up) {
          up.paused = true;
        }
        this.patchTask(msg.transfer_id, {
          status:
            msg.code === "permission_revoked" || msg.code === "conflict_skipped"
              ? "cancelled"
              : "failed",
          speedBps: 0,
          errorMessage: msg.message,
        });
        break;
      }
    }
  }

  private async pumpUploadChunks(id: string, startOffset: number): Promise<void> {
    const up = this.uploads.get(id);
    if (!up || up.streaming) return;
    up.streaming = true;
    up.lastSpeedTs = performance.now();
    up.lastSpeedBytes = startOffset;

    try {
      let offset = startOffset;
      const total = up.file.size;
      while (offset < total) {
        if (up.cancelled || up.paused || !this.dc || this.dc.readyState !== "open") {
          return;
        }
        // SCTP backpressure guard so interactive input/video never stalls
        while (this.dc.bufferedAmount > MAX_BUFFERED_AMOUNT) {
          if (up.cancelled || up.paused || this.dc.readyState !== "open") return;
          await new Promise((r) => window.setTimeout(r, 12));
        }

        const end = Math.min(offset + FILE_CHUNK_SIZE, total);
        const sliceBuf = await up.file.slice(offset, end).arrayBuffer();
        const chunkBytes = new Uint8Array(sliceBuf);
        const packet = encodeFileChunk(id, offset, chunkBytes);
        this.dc.send(packet.buffer as ArrayBuffer);
        offset = end;

        const now = performance.now();
        if (now - up.lastSpeedTs >= 250 || offset === total) {
          const dt = Math.max(0.05, (now - up.lastSpeedTs) / 1000);
          const speed = Math.max(0, (offset - up.lastSpeedBytes) / dt);
          up.lastSpeedTs = now;
          up.lastSpeedBytes = offset;
          this.patchTask(id, {
            transferredBytes: offset,
            speedBps: speed,
          });
        }
      }

      if (!up.cancelled && !up.paused) {
        this.sendJson({
          type: "upload_complete",
          transfer_id: id,
          sha256: up.sha256,
        });
      }
    } catch (err) {
      this.patchTask(id, {
        status: "failed",
        speedBps: 0,
        errorMessage: err instanceof Error ? err.message : "上传分片失败",
      });
    } finally {
      up.streaming = false;
    }
  }

  private handleBinaryChunk(buf: ArrayBuffer): void {
    const frame = decodeFileChunk(buf);
    if (!frame) return;
    const dl = this.downloads.get(frame.transferId);
    if (!dl) return;

    const endOffset = frame.offset + frame.data.byteLength;
    const copyBytes = new Uint8Array(frame.data.byteLength);
    copyBytes.set(frame.data);

    if (dl.sinkMode === "tauri") {
      const b64 = uint8ToBase64(copyBytes);
      dl.writeChain = dl.writeChain.then(async () => {
        try {
          await invoke("write_client_download_chunk", {
            transferId: frame.transferId,
            offset: frame.offset,
            dataB64: b64,
          });
        } catch (err) {
          this.patchTask(frame.transferId, {
            status: "failed",
            speedBps: 0,
            errorMessage: err instanceof Error ? err.message : "写入本机文件失败",
          });
        }
      });
    } else if (dl.sinkMode === "android") {
      const b64 = uint8ToBase64(copyBytes);
      dl.writeChain = dl.writeChain.then(() => {
        const ok = getAndroidFileBridge()?.appendFileDownloadChunk?.(
          frame.transferId,
          b64
        );
        if (ok === false) {
          this.patchTask(frame.transferId, {
            status: "failed",
            speedBps: 0,
            errorMessage: "写入手机下载文件失败",
          });
        }
      });
    } else {
      dl.blobChunks.push(copyBytes);
    }

    if (endOffset - dl.lastAckSent >= DOWNLOAD_ACK_INTERVAL) {
      dl.lastAckSent = endOffset;
      this.sendJson({
        type: "download_ack",
        transfer_id: frame.transferId,
        received_bytes: endOffset,
      });
    }

    const now = performance.now();
    const dt = (now - dl.lastSpeedTs) / 1000;
    if (dt >= 0.25) {
      const speed = Math.max(0, (endOffset - dl.lastSpeedBytes) / dt);
      dl.lastSpeedTs = now;
      dl.lastSpeedBytes = endOffset;
      this.patchTask(frame.transferId, {
        transferredBytes: endOffset,
        speedBps: speed,
      });
    } else {
      const t = this.tasks.find((x) => x.id === frame.transferId);
      if (t) {
        t.transferredBytes = endOffset;
      }
    }
  }

  private async finalizeDownload(
    id: string,
    remoteName: string,
    totalBytes: number,
    sha256: string
  ): Promise<void> {
    const dl = this.downloads.get(id);
    if (!dl) return;
    await dl.writeChain;
    this.downloads.delete(id);

    try {
      if (dl.sinkMode === "tauri") {
        const res = await invoke<FinishedDownloadResult>("finish_client_download", {
          transferId: id,
          expectedSha256: sha256 || dl.expectedSha256 || null,
        });
        this.patchTask(id, {
          savedName: res.savedName,
          savedPath: res.savedPath,
          transferredBytes: res.totalBytes,
          totalBytes: res.totalBytes,
          speedBps: 0,
          status: "completed",
          errorMessage: undefined,
        });
      } else if (dl.sinkMode === "android") {
        const finalPath = getAndroidFileBridge()?.finishFileDownload?.(id) || "";
        this.patchTask(id, {
          savedName: remoteName,
          savedPath: finalPath || `Downloads/LiteDesk/${remoteName}`,
          transferredBytes: totalBytes,
          totalBytes,
          speedBps: 0,
          status: "completed",
          errorMessage: undefined,
        });
      } else {
        const blob = new Blob(dl.blobChunks as BlobPart[]);
        const url = URL.createObjectURL(blob);
        const a = document.createElement("a");
        a.href = url;
        a.download = remoteName;
        document.body.appendChild(a);
        a.click();
        a.remove();
        window.setTimeout(() => URL.revokeObjectURL(url), 5000);
        this.patchTask(id, {
          savedName: remoteName,
          transferredBytes: totalBytes,
          totalBytes,
          speedBps: 0,
          status: "completed",
          errorMessage: undefined,
        });
      }
    } catch (err) {
      this.patchTask(id, {
        status: "failed",
        speedBps: 0,
        errorMessage: err instanceof Error ? err.message : "完成下载保存失败",
      });
    }
  }

  private patchTask(id: string, patch: Partial<FileTransferTask>): void {
    this.tasks = this.tasks.map((t) => (t.id === id ? { ...t, ...patch } : t));
    this.emit();
  }
}
