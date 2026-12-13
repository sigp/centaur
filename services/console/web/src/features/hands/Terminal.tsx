import { useEffect, useRef, useState } from "react";
import { Terminal as Xterm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";

export default function Terminal({ id, hand }: { id: string; hand: string }) {
  const container = useRef<HTMLDivElement>(null);
  const [status, setStatus] = useState("Connecting…");
  useEffect(() => {
    const target = container.current;
    if (!target) return;
    const term = new Xterm({
      fontFamily: '"Geist Mono Variable", Menlo, monospace',
      fontSize: 14,
      lineHeight: 1.25,
      cursorBlink: true,
      scrollback: 5000,
      theme: { background: getComputedStyle(target).backgroundColor, foreground: "#e4e4e7", cursor: "#4ade80" },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(target);
    const url = new URL(`/api/runs/${id}/pty/${hand}`, location.href);
    url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
    const ws = new WebSocket(url);
    ws.binaryType = "arraybuffer";
    function resize() {
      if (ws.readyState === WebSocket.OPEN)
        ws.send(JSON.stringify({ type: "resize", cols: term.cols, rows: term.rows }));
    }
    const observer = new ResizeObserver(() => fit.fit());
    observer.observe(target);
    term.onResize(resize);
    term.onData((text) => {
      if (ws.readyState === WebSocket.OPEN) ws.send(new TextEncoder().encode(text));
    });
    ws.onopen = () => {
      setStatus("");
      fit.fit();
      resize();
      term.focus();
    };
    ws.onmessage = ({ data }) => {
      if (data instanceof ArrayBuffer) term.write(new Uint8Array(data));
    };
    ws.onclose = () => {
      term.options.disableStdin = true;
      setStatus("Shell closed. Select Detach to return to the workspace.");
    };
    const close = () => ws.close();
    window.addEventListener("pagehide", close);
    return () => {
      window.removeEventListener("pagehide", close);
      observer.disconnect();
      ws.onmessage = ws.onopen = ws.onclose = null;
      close();
      term.dispose();
    };
  }, [id, hand]);
  return (
    <>
      <div ref={container} className="h-full overflow-hidden bg-zinc-950" />
      {status && (
        <p
          role="status"
          className="absolute inset-x-0 bottom-0 bg-zinc-900 p-3 text-center font-mono text-sm text-zinc-200"
        >
          {status}
        </p>
      )}
    </>
  );
}
