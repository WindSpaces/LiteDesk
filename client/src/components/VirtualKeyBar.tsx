import React, { useRef, useState } from "react";

interface Props {
  onKey: (code: string, pressed: boolean) => void;
  onText: (text: string) => void;
  onRightClick: () => void;
  onNotify?: (msg: string) => void;
}

export const VirtualKeyBar: React.FC<Props> = ({
  onKey,
  onText,
  onRightClick,
  onNotify,
}) => {
  const [imeOpen, setImeOpen] = useState(false);
  const [imeText, setImeText] = useState("");
  const inputRef = useRef<HTMLInputElement | null>(null);

  const tapKey = (code: string) => {
    onKey(code, true);
    window.setTimeout(() => {
      onKey(code, false);
    }, 35);
  };

  const runMacro = (codes: string[], label: string) => {
    codes.forEach((c) => onKey(c, true));
    window.setTimeout(() => {
      [...codes].reverse().forEach((c) => onKey(c, false));
    }, 45);
    onNotify?.(`已发送快捷键：${label}`);
  };

  const submitImeText = (e: React.FormEvent) => {
    e.preventDefault();
    if (imeText) {
      const preview =
        imeText.length > 14 ? `${imeText.slice(0, 14)}…` : imeText;
      onText(imeText);
      setImeText("");
      onNotify?.(`已发送文字：「${preview}」`);
    }
  };

  return (
    <div
      className="keybar-dock"
      onPointerDown={(e) => e.stopPropagation()}
      onTouchStart={(e) => e.stopPropagation()}
    >
      {imeOpen && (
        <form className="ime-row" onSubmit={submitImeText}>
          <input
            ref={inputRef}
            type="text"
            value={imeText}
            onChange={(e) => setImeText(e.target.value)}
            placeholder="输入中文或英文后点发送"
            autoFocus
          />
          <button
            type="submit"
            className="tb-btn connect-chip"
            disabled={!imeText}
          >
            发送
          </button>
          <button
            type="button"
            className="tb-btn"
            onClick={() => setImeOpen(false)}
          >
            收起键盘
          </button>
        </form>
      )}

      <div className="keybar-strip">
        <button
          type="button"
          className={`vkey ${imeOpen ? "held" : ""}`}
          onClick={() => {
            const next = !imeOpen;
            setImeOpen(next);
            if (next) {
              window.setTimeout(() => inputRef.current?.focus(), 60);
            }
          }}
        >
          {imeOpen ? "⌨️ 输入中" : "⌨️ 中文输入"}
        </button>

        <button
          type="button"
          className="vkey"
          onClick={() => runMacro(["ControlLeft", "KeyC"], "复制 (Ctrl+C)")}
        >
          复制
        </button>
        <button
          type="button"
          className="vkey"
          onClick={() => runMacro(["ControlLeft", "KeyV"], "粘贴 (Ctrl+V)")}
        >
          粘贴
        </button>
        <button
          type="button"
          className="vkey"
          onClick={() => runMacro(["ControlLeft", "KeyA"], "全选 (Ctrl+A)")}
        >
          全选
        </button>
        <button
          type="button"
          className="vkey"
          onClick={() => runMacro(["ControlLeft", "KeyZ"], "撤销 (Ctrl+Z)")}
        >
          撤销
        </button>

        <button type="button" className="vkey" onClick={onRightClick}>
          右键
        </button>
        <button
          type="button"
          className="vkey"
          onClick={() => tapKey("Enter")}
        >
          回车
        </button>
        <button
          type="button"
          className="vkey"
          onClick={() => tapKey("Backspace")}
        >
          退格
        </button>
        <button
          type="button"
          className="vkey"
          onClick={() => tapKey("Escape")}
        >
          Esc
        </button>
      </div>
    </div>
  );
};
