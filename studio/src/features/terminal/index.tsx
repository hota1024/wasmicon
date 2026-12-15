// Serial terminals: the board's USB console and a UART adapter, over Web Serial.
//
// The terminals show only bytes received from a real port; nothing is
// simulated here.

import { FitAddon } from "@xterm/addon-fit";
import { type ITheme, Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { Eraser, Plug, Unplug } from "lucide-react";
import { type FormEvent, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Command } from "../../core/commands";
import { hasWebSerial } from "../../core/device/types";
import { useWorkbench } from "../../state/workbench";
import { readToken } from "../../ui/theme";
import { Button, IconButton, Select, inputClass } from "../../ui/primitives";
import {
  BAUD_RATES,
  type LineId,
  clearers,
  connectLine,
  disconnectLine,
  lines,
  sendLine,
  setLineBaud,
  useSerial,
} from "./lines";
import s from "./terminal.module.css";

export { attachConsole, borrowConsolePort, lines as serialLines, returnConsolePort, useSerial } from "./lines";
export type { LineId, LineState } from "./lines";
export { type WebSerialPort, webSerial } from "./serial";

function xtermTheme(): ITheme {
  return {
    background: readToken("--bg-surface"),
    foreground: readToken("--fg-default"),
    cursor: readToken("--fg-muted"),
    cursorAccent: readToken("--bg-surface"),
    selectionBackground: readToken("--bg-selected"),
    black: readToken("--bg-overlay"),
    red: readToken("--danger"),
    green: readToken("--success"),
    yellow: readToken("--warning"),
    blue: readToken("--accent"),
    magenta: readToken("--accent-hover"),
    cyan: readToken("--info"),
    white: readToken("--fg-default"),
    brightBlack: readToken("--fg-subtle"),
    brightRed: readToken("--danger"),
    brightGreen: readToken("--success"),
    brightYellow: readToken("--warning"),
    brightBlue: readToken("--accent-hover"),
    brightMagenta: readToken("--accent-hover"),
    brightCyan: readToken("--info"),
    brightWhite: readToken("--fg-default"),
  };
}

/** The xterm view of one line. Received bytes go straight to xterm, which decodes UTF-8 itself. */
function TerminalView({ id }: { id: LineId }) {
  const host = useRef<HTMLDivElement>(null);
  const term = useRef<Terminal | null>(null);
  const theme = useWorkbench((st) => st.theme);

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const t = new Terminal({
      convertEol: true,
      disableStdin: true,
      cursorBlink: false,
      fontFamily: readToken("--font-mono") || "monospace",
      fontSize: 12,
      scrollback: 5000,
      theme: xtermTheme(),
    });
    const fit = new FitAddon();
    t.loadAddon(fit);
    t.open(el);
    term.current = t;
    // The panel is 0x0 while hidden; fitting then would shrink the terminal to nothing.
    const refit = () => {
      if (el.clientWidth > 0 && el.clientHeight > 0) fit.fit();
    };
    const ro = new ResizeObserver(refit);
    ro.observe(el);
    refit();
    const offData = lines[id].onData((d) => t.write(d));
    clearers.set(id, () => t.clear());
    return () => {
      offData();
      clearers.delete(id);
      ro.disconnect();
      t.dispose();
      term.current = null;
    };
  }, [id]);

  useEffect(() => {
    // The theme effect in App runs after this child effect, so the tokens are
    // read one frame later, once `data-theme` on <html> has changed.
    const raf = requestAnimationFrame(() => {
      if (term.current) term.current.options.theme = xtermTheme();
    });
    return () => cancelAnimationFrame(raf);
  }, [theme]);

  return <div ref={host} className={s.xterm} />;
}

function SerialPanel({ id }: { id: LineId }) {
  const { t } = useTranslation();
  const state = useSerial((st) => st.lines[id]);
  const [text, setText] = useState("");

  if (!hasWebSerial()) {
    return (
      <div className={s.unsupported} role="note">
        <strong>{t("terminal:unsupported.title")}</strong>
        <span>{t("terminal:unsupported.body")}</span>
      </div>
    );
  }

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!state.connected) return;
    void sendLine(id, text);
    setText("");
  };

  return (
    <div className={s.root}>
      <div className={s.toolbar}>
        <span className={s.status} data-connected={state.connected}>
          <span className={s.dot} aria-hidden />
          {state.connected
            ? t("terminal:status.connected")
            : state.lent
              ? t("terminal:status.lent")
              : t("terminal:status.disconnected")}
        </span>
        {state.connected && state.identity !== "none" ? (
          <span className={s.hint} data-identity={state.identity} role="status" title={t(`terminal:identity.${state.identity}`)}>
            {t(`terminal:identity.${state.identity}`)}
          </span>
        ) : (
          <span className={s.hint}>{t(`terminal:hint.${id}`)}</span>
        )}
        <span className={s.spacer} />
        {state.error && (
          <span className={s.error} title={state.error.detail}>
            {t(`terminal:${state.error.key}`, { detail: state.error.detail ?? "" })}
          </span>
        )}
        <Select
          ariaLabel={t("terminal:baud")}
          value={String(state.baud)}
          onChange={(v) => void setLineBaud(id, Number(v))}
          options={BAUD_RATES.map((b) => ({ value: String(b), label: t("terminal:baudValue", { baud: b }) }))}
        />
        {state.connected ? (
          <Button onClick={() => void disconnectLine(id)} disabled={state.busy}>
            <Unplug size={13} />
            {t("terminal:disconnect")}
          </Button>
        ) : (
          <Button variant="primary" onClick={() => void connectLine(id)} disabled={state.busy}>
            <Plug size={13} />
            {t("terminal:connect")}
          </Button>
        )}
        <IconButton label={t("terminal:clear")} onClick={() => clearers.get(id)?.()}>
          <Eraser size={14} />
        </IconButton>
      </div>
      <TerminalView id={id} />
      <form className={s.inputRow} onSubmit={submit}>
        <input
          className={inputClass}
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder={state.connected ? t("terminal:input.placeholder") : t("terminal:input.disconnected")}
          aria-label={t("terminal:input.label")}
          disabled={!state.connected}
          spellCheck={false}
          autoComplete="off"
        />
        <Button type="submit" disabled={!state.connected}>
          {t("terminal:send")}
        </Button>
      </form>
    </div>
  );
}

/** The board's own USB console (`wasmicon:hal/console` output and the firmware log). */
export function ConsolePanel() {
  return <SerialPanel id="console" />;
}

/** A USB-serial adapter wired to the guest's UART index 1. */
export function UartPanel() {
  return <SerialPanel id="uart" />;
}

const isConnected = (id: LineId) => useSerial.getState().lines[id].connected;

export function commands(): Command[] {
  const show = (id: LineId) => useWorkbench.getState().showPanel(id);
  return [
    {
      id: "terminal.connectConsole",
      title: "terminal:command.connectConsole",
      category: "device",
      when: () => hasWebSerial() && !isConnected("console"),
      run: async () => {
        show("console");
        await connectLine("console");
      },
    },
    {
      id: "terminal.disconnectConsole",
      title: "terminal:command.disconnectConsole",
      category: "device",
      when: () => isConnected("console"),
      run: () => disconnectLine("console"),
    },
    {
      id: "terminal.connectUart",
      title: "terminal:command.connectUart",
      category: "device",
      when: () => hasWebSerial() && !isConnected("uart"),
      run: async () => {
        show("uart");
        await connectLine("uart");
      },
    },
    {
      id: "terminal.disconnectUart",
      title: "terminal:command.disconnectUart",
      category: "device",
      when: () => isConnected("uart"),
      run: () => disconnectLine("uart"),
    },
    {
      id: "terminal.clear",
      title: "terminal:command.clear",
      category: "view",
      when: hasWebSerial,
      run: () => {
        const tab = useWorkbench.getState().panelTab;
        clearers.get(tab === "uart" ? "uart" : "console")?.();
      },
    },
  ];
}
